// SPDX-License-Identifier: Apache-2.0
// sr2chr41: new file - Saints Row 2 PC character meshes (work in progress).
// sr2chr42: parse_sr2_charmesh (cmesh_pc v33 + g_cmesh_pc) port of py walk.py/walk2.py/w5.py.
//! SR2 PC character mesh reader (`.cmesh_pc` CPU header + `.g_cmesh_pc` GPU buffers), little-endian.
//!
//! VERIFIED on 3028/3028 retail meshes.vpp_pc cmesh (walk to the mesh object, LOD0 g size):
//! header 0x00 magic 0x424BD00D, 0x04 u16 version 33, 0x0C u16 textures, 0x0E u16 96-byte records,
//! 0x24 u32 bone count; texture slots + names; bone list = sr2_main_rig indices; material block;
//! mesh object 60 B (aabb, +0x1C submesh(LOD) count, +0x24 shadow flag); per LOD 16 B record
//! (u16 at +2 batch count) + 16 B shadow record; batches 16 B (u32 0, u32 first index, u32 0,
//! u16 index count, u16 VID); then per LOD: index-buffer record (u16 vb count, u32 index count),
//! vertex-buffer records (u8 format, u8 uv sets, u16 stride, u32 count), shadow IB/VB records +
//! inline shadow verts/indices. g_cmesh: VB then align16 u16 TRIANGLE STRIPS, per LOD.
//! Batch VID = `<c>.xtbl` Variant VID_list id (values match 0..40 on npc_business_male) - an
//! outfit = the batches whose vid is in Sr2Variant::pick_vids() (VID 0 = base body, GUESSED always on).

use crate::bytes::{ParseError, Result};

pub const SR2_CMESH_MAGIC: u32 = 0x424B_D00D; // sr2chr42

fn bad(s: String) -> ParseError {
    ParseError::Invalid(s)
}
fn al(c: usize, n: usize) -> usize {
    (c + n - 1) / n * n
}
struct Le<'a>(&'a [u8]);
impl Le<'_> {
    fn u8(&self, a: usize) -> Result<u8> {
        self.0.get(a).copied().ok_or_else(|| bad(format!("sr2 cmesh: eof at {a:#x}")))
    }
    fn u16(&self, a: usize) -> Result<u16> {
        Ok(u16::from_le_bytes([self.u8(a)?, self.u8(a + 1)?]))
    }
    fn i16(&self, a: usize) -> Result<i16> {
        Ok(self.u16(a)? as i16)
    }
    fn u32(&self, a: usize) -> Result<u32> {
        Ok(u32::from_le_bytes([self.u8(a)?, self.u8(a + 1)?, self.u8(a + 2)?, self.u8(a + 3)?]))
    }
    fn f32(&self, a: usize) -> Result<f32> {
        Ok(f32::from_bits(self.u32(a)?))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Sr2CharVertex {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// sr2peds45: TEXCOORD1 (i16/1024 at vertex+32 when stride >= 36, else = uv). Retail cloth pattern mask UV set.
    pub uv1: [f32; 2],
    /// chmat86e: TEXCOORD2 / TEXCOORD3 (i16/1024 at +36 / +40 when stride >= 40 / 44; else [-8, -8] = absent).
    /// Retail bb-cloth2 Decal_Map_2 (TEXCOORD2 x VS c25.xy) / Decal_Map_3 (TEXCOORD3 x c25.zw), cloth_vs VERIFIED.
    pub uv2: [f32; 2],
    pub uv3: [f32; 2],
    /// Normalised (sum 1).
    pub weights: [f32; 4],
    /// sr2_main_rig bone ids (already mapped through `Sr2CharMesh::bones`).
    pub joints: [u16; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sr2CharSubmesh {
    /// First VID of `vids` (0 when the batch is in no VID = always drawn).
    pub vid: u16,
    /// Variant ids (`<c>.xtbl` VID_list) that switch this batch on (LOD0, from the VID table). Empty = always on.
    pub vids: Vec<u32>,
    /// Default material (index into `Sr2CharMesh::materials`) = batch u16 at +14.
    pub material: u16,
    /// Alternative materials the VID table lists for this batch (skin tones / colour variants).
    pub alt_materials: Vec<u16>,
    /// Into `Sr2CharLod::indices` (triangle list).
    pub first_index: u32,
    pub index_count: u32,
    /// Raw strip range in the g_cmesh index buffer.
    pub strip_first: u32,
    pub strip_count: u32,
}

#[derive(Debug, Clone, Default)]
pub struct Sr2CharLod {
    pub vertices: Vec<Sr2CharVertex>,
    /// TRIANGLE LIST (strips converted, degenerates dropped).
    pub indices: Vec<u32>,
    pub submeshes: Vec<Sr2CharSubmesh>,
    pub vertex_format: u8,
    pub stride: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sr2CharMaterial {
    pub shader: u32,
    pub name_crc: u32,
    pub flags: u32,
    /// Up to 16 indices into `texture_names` (0xFFFF dropped).
    pub textures: Vec<u16>,
}

#[derive(Debug, Clone, Default)]
pub struct Sr2CharMesh {
    pub version: u16,
    pub texture_names: Vec<String>,
    /// sr2_main_rig bone index per local bone slot.
    pub bones: Vec<u32>,
    pub materials: Vec<Sr2CharMaterial>,
    pub aabb: ([f32; 3], [f32; 3]),
    /// LOD0 first. Only LODs whose records walked cleanly are kept (always LOD0).
    pub lods: Vec<Sr2CharLod>,
    /// Declared LOD (submesh) count in the file.
    pub lod_count_declared: u32,
    /// VID table: (vid, [(LOD0 batch index, material)]). Empty when the file has none.
    pub vid_table: Vec<(u32, Vec<(usize, u16)>)>,
}

impl Sr2CharMesh {
    /// All VIDs of the VID table.
    pub fn vids(&self) -> Vec<u32> {
        self.vid_table.iter().map(|v| v.0).collect()
    }
    /// Is batch `s` drawn for outfit `vids` (batches in no VID are always drawn).
    pub fn submesh_on(s: &Sr2CharSubmesh, vids: &[u32]) -> bool {
        s.vids.is_empty() || s.vids.iter().any(|v| vids.contains(v))
    }
    /// Triangle-list indices of only the batches switched on by `vids` (one outfit, e.g.
    /// `Sr2Variant::pick_vids`). LOD>0 has no VID table: all of its batches are returned.
    pub fn indices_for_vids(&self, lod: usize, vids: &[u32]) -> Vec<u32> {
        let Some(l) = self.lods.get(lod) else { return Vec::new() };
        let mut out = Vec::new();
        for s in &l.submeshes {
            if Self::submesh_on(s, vids) {
                out.extend_from_slice(&l.indices[s.first_index as usize..(s.first_index + s.index_count) as usize]);
            }
        }
        out
    }
}

// sr2chr42: material names. VERIFIED npc_business_male 73/74: material name_crc = volition_crc(name)
// (lowercase CRC-32, poly 0xEDB88320, init 0, no final xor) of the xtbl <Material_chance><Name>.
pub fn sr2_name_crc(s: &str) -> u32 {
    s.bytes().fold(0u32, |mut h, b| {
        h ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 {
            h = if h & 1 != 0 { (h >> 1) ^ 0xEDB8_8320 } else { h >> 1 };
        }
        h
    })
}

/// Material names one `<Variant>` picks: per `<Materials><Material_group>` the `<Material_chance>`
/// where `roll(group)` in 0..100 falls (as Sr2Variant::pick_vids). Returns their name crcs.
pub fn variant_material_crcs(variant_raw: &crate::sr2_tables::XElem, mut roll: impl FnMut(usize) -> f32) -> Vec<u32> {
    let mut out = Vec::new();
    let Some(ms) = variant_raw.at("Materials") else { return out };
    for (gi, g) in ms.children_named("Material_group").enumerate() {
        let Some(ch) = g.at("Material_chances") else { continue };
        let all: Vec<_> = ch.children_named("Material_chance").collect();
        let r = roll(gi);
        let mut acc = 0.0;
        let mut pick = None;
        for c in &all {
            acc += c.f32("Chance").unwrap_or(0.0);
            if r < acc {
                pick = Some(c);
                break;
            }
        }
        if let Some(n) = pick.or(all.first()).and_then(|c| c.get("Name")) {
            out.push(sr2_name_crc(n));
        }
    }
    out
}

// sr2chr42: variant colour schemes (VERIFIED names: npc_business_male 'skin A1' -> skin_color_pool
// R185 G161 B158; hair 'Brunette_1' -> hair_color_pool). Each <Material_group> may hold
// <Color_Scheme_Chances>; the picked scheme's <Color_Values> map a shader variable to a pool colour.
/// Colour name -> RGB (0..1) from every SR2 *_color_pool.xtbl (first pool wins on duplicates).
#[derive(Debug, Clone, Default)]
pub struct Sr2ColorPools {
    pub colors: std::collections::HashMap<String, [f32; 3]>,
}

impl Sr2ColorPools {
    pub const POOLS: [&'static str; 6] = ["skin_color_pool", "hair_color_pool", "character_color_pool", "items_color_pool", "makeup_color_pool", "player_creation_skin_colors"];
    pub fn load(inst: &crate::sr2_tables::Sr2Install) -> Sr2ColorPools {
        let mut p = Sr2ColorPools::default();
        for n in Self::POOLS {
            if let Ok(x) = inst.xtbl(n) {
                for r in x.records() {
                    let (Some(name), Some(rr), Some(g), Some(b)) = (r.get("Name"), r.f32("Color/R"), r.f32("Color/G"), r.f32("Color/B")) else { continue };
                    p.colors.entry(name.trim().to_ascii_lowercase()).or_insert([rr / 255.0, g / 255.0, b / 255.0]);
                }
            }
        }
        p
    }
    pub fn get(&self, name: &str) -> Option<[f32; 3]> {
        self.colors.get(&name.trim().to_ascii_lowercase()).copied()
    }
}

/// Picked colours of one material group of a variant.
#[derive(Debug, Clone, PartialEq)]
pub struct Sr2MatColors {
    /// `<Material_group><Name>` (e.g. "body", "male eyebrows 2").
    pub group: String,
    /// volition_crc of the picked `<Material_chance><Name>` (matches Sr2CharMaterial::name_crc).
    pub material_crc: u32,
    /// (shader variable, RGB 0..1); colours not found in the pools are skipped.
    pub values: Vec<(String, [f32; 3])>,
}

/// Colours of every material group of `<Variant>` `raw`; `roll(i)` in 0..100 per draw (2 draws per
/// group: material then colour scheme), same convention as pick_vids.
pub fn variant_colors(variant_raw: &crate::sr2_tables::XElem, pools: &Sr2ColorPools, mut roll: impl FnMut(usize) -> f32) -> Vec<Sr2MatColors> {
    fn pick<'a>(items: &[&'a crate::sr2_tables::XElem], r: f32) -> Option<&'a crate::sr2_tables::XElem> {
        let mut acc = 0.0;
        for c in items {
            acc += c.f32("Chance").unwrap_or(0.0);
            if r < acc {
                return Some(c);
            }
        }
        items.first().copied()
    }
    let mut out = Vec::new();
    let Some(ms) = variant_raw.at("Materials") else { return out };
    for (gi, g) in ms.children_named("Material_group").enumerate() {
        let mats: Vec<_> = g.at("Material_chances").map(|c| c.children_named("Material_chance").collect()).unwrap_or_default();
        let material_crc = pick(&mats, roll(2 * gi)).and_then(|c| c.get("Name")).map(sr2_name_crc).unwrap_or(0);
        let schemes: Vec<_> = g.at("Color_Scheme_Chances").map(|c| c.children_named("Color_Scheme_Chance").collect()).unwrap_or_default();
        let mut values = Vec::new();
        if let Some(sc) = pick(&schemes, roll(2 * gi + 1)) {
            if let Some(cv) = sc.at("Color_Values") {
                for v in cv.children_named("Color_Value") {
                    if let (Some(var), Some(col)) = (v.get("Variable_Name"), v.get("Color").and_then(|c| pools.get(c))) {
                        values.push((var.to_string(), col));
                    }
                }
            }
        }
        out.push(Sr2MatColors { group: g.get("Name").unwrap_or("").to_string(), material_crc, values });
    }
    out
}

impl Sr2CharMesh {
    /// Material for batch `s` given the variant's chosen material name crcs (default when none match).
    pub fn pick_material(&self, s: &Sr2CharSubmesh, chosen: &[u32]) -> u16 {
        std::iter::once(s.material)
            .chain(s.alt_materials.iter().copied())
            .find(|&i| self.materials.get(i as usize).map_or(false, |m| chosen.contains(&m.name_crc)))
            .unwrap_or(s.material)
    }
    /// Index of the material whose name hashes like `name`.
    pub fn material_by_name(&self, name: &str) -> Option<u16> {
        let h = sr2_name_crc(name);
        self.materials.iter().position(|m| m.name_crc == h).map(|i| i as u16)
    }
}

/// Offset of the mesh object (end of header/textures/bones/material block) + parsed header parts.
fn walk_header(d: &Le, m: &mut Sr2CharMesh) -> Result<usize> {
    if d.u32(0)? != SR2_CMESH_MAGIC {
        return Err(ParseError::Magic { found: d.u32(0)?, expected: SR2_CMESH_MAGIC });
    }
    m.version = d.u16(4)?;
    if m.version != 33 {
        return Err(ParseError::Version(m.version as u32));
    }
    let tc = d.u16(0xC)? as usize;
    let r96 = d.u16(0xE)? as usize;
    let bc = d.u32(0x24)? as usize;
    if bc > 1024 || tc > 4096 {
        return Err(bad(format!("sr2 cmesh: silly counts tc {tc} bc {bc}")));
    }
    let mut c = al(al(0x38, 16) + 4 * tc, 16) + 1;
    for _ in 0..tc {
        let s = c;
        while d.u8(c)? != 0 {
            c += 1;
        }
        m.texture_names.push(String::from_utf8_lossy(&d.0[s..c]).into_owned());
        c += 1;
    }
    if r96 > 0 {
        c = al(c, 16) + 96 * r96;
    }
    if bc > 0 {
        c = al(c, 16);
        for i in 0..bc {
            m.bones.push(d.u32(c + 4 * i)?);
        }
        c += 4 * bc;
    }
    // material block
    let p = c;
    let nm = d.u32(p)? as usize;
    let nf = d.u32(p + 0x10)? as usize;
    let nu = d.u32(p + 0x1C)? as usize;
    if nm > 4096 || nf > 1 << 20 || nu > 1 << 20 {
        return Err(bad(format!("sr2 cmesh: silly material counts {nm} {nf} {nu}")));
    }
    let mats = p + 0x24;
    c = mats + 24 * nm;
    for i in 0..nm {
        c += al(6 * d.u16(mats + 24 * i + 12)? as usize, 4);
    }
    c += 16 * nm;
    c = al(c, 16) + 4 * nf;
    let texslots = c;
    for i in 0..nm {
        let r = mats + 24 * i;
        let mut textures = Vec::new();
        for k in 0..16 {
            let t = d.u16(texslots + 64 * i + 4 * k)?;
            if t != 0xFFFF {
                textures.push(t);
            }
        }
        m.materials.push(Sr2CharMaterial { shader: d.u32(r)?, name_crc: d.u32(r + 4)?, flags: d.u32(r + 8)?, textures });
    }
    c += 64 * nm;
    let u = c;
    c += 16 * nu;
    for i in 0..nu {
        c += 4 * d.u16(u + 16 * i + 8)? as usize;
    }
    Ok(al(c, 4))
}

/// Decode one vertex of format `fmt` (5 = skinned 28+4*uv; 3 = static 28 GUESSED pos,n,t,?,uv).
fn vertex(g: &Le, b: usize, fmt: u8, bones: &[u32], stride: usize) -> Result<Sr2CharVertex> { // sr2peds45 stride
    let mut v = Sr2CharVertex::default();
    for k in 0..3 {
        v.pos[k] = g.f32(b + 4 * k)?;
    }
    let n = |o: usize| -> Result<[f32; 3]> {
        Ok([(g.u8(o)? as f32 - 127.5) / 127.5, (g.u8(o + 1)? as f32 - 127.5) / 127.5, (g.u8(o + 2)? as f32 - 127.5) / 127.5])
    };
    let map = |j: u8| -> u16 { bones.get(j as usize).map(|&x| x as u16).unwrap_or(j as u16) };
    match fmt {
        5 => {
            let mut sum = 0.0;
            for k in 0..4 {
                v.weights[k] = g.u8(b + 12 + k)? as f32;
                sum += v.weights[k];
                v.joints[k] = map(g.u8(b + 16 + k)?);
            }
            if sum > 0.0 {
                for w in &mut v.weights {
                    *w /= sum;
                }
            } else {
                v.weights = [1.0, 0.0, 0.0, 0.0];
            }
            v.normal = n(b + 20)?;
            v.uv = [g.i16(b + 28)? as f32 / 1024.0, g.i16(b + 30)? as f32 / 1024.0];
            // sr2peds45: uv set 1 (pattern mask) at +32
            v.uv1 = if stride >= 36 { [g.i16(b + 32)? as f32 / 1024.0, g.i16(b + 34)? as f32 / 1024.0] } else { v.uv };
            v.uv2 = if stride >= 40 { [g.i16(b + 36)? as f32 / 1024.0, g.i16(b + 38)? as f32 / 1024.0] } else { [-8.0, -8.0] }; // chmat86e
            v.uv3 = if stride >= 44 { [g.i16(b + 40)? as f32 / 1024.0, g.i16(b + 42)? as f32 / 1024.0] } else { [-8.0, -8.0] }; // chmat86e
        }
        _ => {
            // GUESSED static layouts: rigid on local bone 0.
            v.weights = [1.0, 0.0, 0.0, 0.0];
            v.joints = [map(0); 4];
            v.normal = n(b + 12)?;
            if fmt == 3 {
                v.uv = [g.i16(b + 24)? as f32 / 1024.0, g.i16(b + 26)? as f32 / 1024.0];
            }
            v.uv1 = v.uv; // sr2peds45
            v.uv2 = [-8.0, -8.0]; // chmat86e
            v.uv3 = [-8.0, -8.0];
        }
    }
    Ok(v)
}

fn strip_to_list(ix: &[u16], out: &mut Vec<u32>) {
    for k in 0..ix.len().saturating_sub(2) {
        let (mut a, mut b, c) = (ix[k], ix[k + 1], ix[k + 2]);
        if a == b || b == c || a == c {
            continue;
        }
        if k % 2 == 1 {
            std::mem::swap(&mut a, &mut b);
        }
        out.extend_from_slice(&[a as u32, b as u32, c as u32]);
    }
}

/// Parse an SR2 PC character mesh. `gpu` may be empty (header/materials/batches only, no LODs).
pub fn parse_sr2_charmesh(cpu: &[u8], gpu: &[u8]) -> Result<Sr2CharMesh> {
    parse_inner97(cpu, gpu, false)
}

/// cut97: SR2 PC static item mesh (`.smesh_pc` + `.g_smesh_pc`, items_3d.xtbl props: mic_no6_cut, p_beretta ...).
/// Same header/material block as cmesh, but (VERIFIED by hand on retail p_beretta.smesh_pc bytes) the mesh object is
/// 48 B: the per-LOD records (u16 flags, u16 batch count, -1, -1, 0) start at mesh object +0x30, followed by one
/// shadow record per LOD (flag 8), then the batches interleaved per LOD (render batches material 0.., then the
/// stencilshadow batch). Vertex format 4 (stride 24) = pos f32x3, normal u8x4 @12, tangent u8x4 @16, uv i16x2/1024 @20.
pub fn parse_sr2_smesh(cpu: &[u8], gpu: &[u8]) -> Result<Sr2CharMesh> {
    parse_inner97(cpu, gpu, true)
}

fn parse_inner97(cpu: &[u8], gpu: &[u8], smesh: bool) -> Result<Sr2CharMesh> { // cut97: smesh layout flag
    let d = Le(cpu);
    let g = Le(gpu);
    let mut m = Sr2CharMesh::default();
    let mh = walk_header(&d, &mut m)?;
    m.aabb = ([d.f32(mh)?, d.f32(mh + 4)?, d.f32(mh + 8)?], [d.f32(mh + 12)?, d.f32(mh + 16)?, d.f32(mh + 20)?]);
    let ns = d.u32(mh + 0x1C)? as usize;
    let mic98 = std::env::var("STILWATER_MIC98").map_or(true, |v| v.trim() != "0"); // mic98 (session 98)
    // mic98: smesh shadow table only when mesh object +0x24 != 0 like cmesh (retail bottlewine.smesh_pc: 0 = no shadow records/data;
    // beretta/mic/ak47/sword/cellphone: -1). cut97 forced it on -> winebottle 'ib past g' / 'vb past g'.
    let aux = (smesh && !mic98) || d.u32(mh + 0x24)? != 0; // cut97: smesh always has the shadow record table
    m.lod_count_declared = ns as u32;
    if ns == 0 || ns > 16 {
        return Err(bad(format!("sr2 cmesh: lod count {ns}")));
    }
    // mic98: smesh mesh object = 40 B, LOD records at align16(mh + 0x28) (VERIFIED retail bytes: p_samurai_sword mh 0x4a8 ->
    // first LOD record 0x4d0; +0x30 skipped it and LOD0 got the shadow batch; same address as +0x30 on beretta/ak47/mic/cellphone).
    // STILWATER_MIC98=0 = cut97 +0x30.
    let mut c = if smesh { al(mh + if mic98 { 0x28 } else { 0x30 }, 16) } else { al(mh + 60, 16) }; // cut97: smesh mesh object = 48 B
    if smesh && (d.u32(c + 4)? != 0xFFFF_FFFF || d.u32(c + 8)? != 0xFFFF_FFFF) {
        return Err(bad(format!("sr2 smesh: no LOD record at {c:#x}")));
    }
    let subs = c;
    c += 16 * ns;
    let mut auxt = 0;
    if aux {
        c = al(c, 16);
        auxt = c;
        c += 16 * ns;
    }
    let mut batches: Vec<Vec<(u32, u16, u16)>> = Vec::new();
    for j in 0..ns {
        let nb = d.u16(subs + 16 * j + 2)? as usize;
        let mut bs = Vec::new();
        if nb > 0 {
            c = al(c, 16);
            for i in 0..nb {
                let r = c + 16 * i;
                bs.push((d.u32(r + 4)?, d.u16(r + 12)?, d.u16(r + 14)?));
            }
            c += 16 * nb;
        }
        if aux {
            let na = d.u16(auxt + 16 * j + 2)? as usize;
            if na > 0 {
                c = al(c, 16) + 16 * na;
            }
        }
        batches.push(bs);
    }
    if gpu.is_empty() {
        return Ok(m);
    }
    let mut gsz = 0usize;
    for (j, bs) in batches.iter().enumerate() {
        // Per-LOD record walk; LOD>0 failures keep what parsed so far.
        let lod = (|| -> Result<(Sr2CharLod, usize, usize)> {
            let mut c = if j == 0 { al(c, 16) } else { al(c + 2, 4) };
            if j > 0 {
                // sr2chr42: the shadow data before LOD j>0 has a variable tail (-4..+12 B seen on 200
                // cs_* props): find the index-buffer record {u16 0, u16 nvb, u32 n, -1, -1, VB rec}.
                let is_ib = |p: usize| -> bool {
                    d.u16(p).ok() == Some(0)
                        && matches!(d.u16(p + 2), Ok(1..=2))
                        && d.u32(p + 8).ok() == Some(0xFFFF_FFFF)
                        && d.u32(p + 12).ok() == Some(0xFFFF_FFFF)
                        && d.u32(p + 16).ok() == Some(0)
                        && (matches!(d.u8(p + 20), Ok(1 | 2 | 3 | 5)) || (smesh && d.u8(p + 20).ok() == Some(4))) // cut97
                };
                c = (0..24).map(|k| (c + 2 * k).wrapping_sub(8)).find(|&p| is_ib(p)).ok_or_else(|| bad(format!("sr2 cmesh: lod {j} ib record not found")))?;
            }
            let nvb = d.u16(c + 2)? as usize;
            let ni = d.u32(c + 4)? as usize;
            c += 16;
            let mut l = Sr2CharLod::default();
            let mut gs = gsz;
            for k in 0..nvb {
                let fmt = d.u8(c + 4)?;
                let stride = d.u16(c + 6)? as usize;
                let nv = d.u32(c + 8)? as usize;
                c += 16;
                gs = al(gs, 16);
                if k == 0 {
                    if gs + stride * nv > gpu.len() || stride < 12 {
                        return Err(bad(format!("sr2 cmesh: lod {j} vb past g ({gs:#x}+{stride}*{nv})")));
                    }
                    l.vertex_format = fmt;
                    l.stride = stride as u16;
                    l.vertices.reserve(nv);
                    for i in 0..nv {
                        l.vertices.push(vertex(&g, gs + stride * i, fmt, &m.bones, stride)?); // sr2peds45
                        if smesh && fmt == 4 && stride >= 24 { let b = gs + stride * i; let v = l.vertices.last_mut().unwrap(); v.uv = [g.i16(b + 20)? as f32 / 1024.0, g.i16(b + 22)? as f32 / 1024.0]; v.uv1 = v.uv; } // cut97: fmt 4 uv @20
                        if smesh && mic98 && fmt == 2 && stride >= 20 { let b = gs + stride * i; let v = l.vertices.last_mut().unwrap(); v.uv = [g.i16(b + 16)? as f32 / 1024.0, g.i16(b + 18)? as f32 / 1024.0]; v.uv1 = v.uv; } // mic98: fmt 2 (stride 20, no tangent) uv @16 (bottlewine bytes)
                    }
                }
                gs += stride * nv;
            }
            let ibo = al(gs, 16);
            if ibo + 2 * ni > gpu.len() {
                return Err(bad(format!("sr2 cmesh: lod {j} ib past g")));
            }
            let strip: Vec<u16> = (0..ni).map(|i| u16::from_le_bytes([gpu[ibo + 2 * i], gpu[ibo + 2 * i + 1]])).collect();
            for &(first, count, material) in bs {
                let (f, n) = (first as usize, count as usize);
                if f + n > ni {
                    return Err(bad(format!("sr2 cmesh: lod {j} batch {f}+{n} > {ni}")));
                }
                let start = l.indices.len();
                strip_to_list(&strip[f..f + n], &mut l.indices);
                l.submeshes.push(Sr2CharSubmesh {
                    vid: 0,
                    vids: Vec::new(),
                    material,
                    alt_materials: Vec::new(),
                    first_index: start as u32,
                    index_count: (l.indices.len() - start) as u32,
                    strip_first: first,
                    strip_count: count as u32,
                });
            }
            let nvx = l.vertices.len() as u32;
            if l.indices.iter().any(|&i| i >= nvx) {
                return Err(bad(format!("sr2 cmesh: lod {j} index >= {nvx}")));
            }
            if aux {
                c += 4;
                let snvb = d.u16(c + 2)? as usize;
                let sni = d.u32(c + 4)? as usize;
                c += 16;
                let mut sv = 0usize;
                for _ in 0..snvb {
                    sv += d.u16(c + 6)? as usize * d.u32(c + 8)? as usize;
                    c += 16;
                }
                c = al(c + 4, 16) + sv + 2 * sni;
                if c > cpu.len() {
                    return Err(bad(format!("sr2 cmesh: lod {j} shadow past eof")));
                }
            }
            Ok((l, c, ibo + 2 * ni))
        })();
        match lod {
            Ok((l, nc, ng)) => {
                m.lods.push(l);
                c = nc;
                gsz = ng;
            }
            Err(e) if j == 0 => return Err(e),
            Err(_) => break,
        }
    }
    // sr2chr42: VID table (VERIFIED 439/439 npc meshes, 2636/3028 all): mesh object +0x30 u16 = VID
    // count; somewhere after the shadow data: count x 12 B (u32 vid, i32 -1, u16 n, u16 ?), then
    // sum(n) x 16 B (u32 0, u32 strip first, u32 0, u16 strip count, u16 material) naming LOD0 batches.
    let nvid = if smesh { 0 } else { d.u16(mh + 0x30)? as usize }; // cut97: no VID table in smesh
    if nvid > 0 && nvid < 4096 && !m.lods.is_empty() {
        if let Some(t) = find_vid_table(&d, c, nvid, &batches[0], m.materials.len()) {
            for (vid, recs) in &t {
                for &(bi, mat) in recs {
                    let s = &mut m.lods[0].submeshes[bi];
                    if !s.vids.contains(vid) {
                        s.vids.push(*vid);
                    }
                    if mat != s.material && !s.alt_materials.contains(&mat) {
                        s.alt_materials.push(mat);
                    }
                }
            }
            for s in &mut m.lods[0].submeshes {
                s.vid = s.vids.first().map(|&v| v.min(0xFFFF) as u16).unwrap_or(0);
            }
            m.vid_table = t;
        }
    }
    Ok(m)
}

/// Search the VID table near `c` (end of the walked LOD/shadow data; its exact start varies).
fn find_vid_table(d: &Le, c: usize, nvid: usize, batches: &[(u32, u16, u16)], nmat: usize) -> Option<Vec<(u32, Vec<(usize, u16)>)>> {
    let len = d.0.len();
    let mut p = c.saturating_sub(64) & !1;
    while p + 12 * nvid <= len && p < c + 1024 {
        let ok = (0..nvid).all(|k| d.u32(p + 4 + 12 * k).ok() == Some(0xFFFF_FFFF));
        if ok {
            let recs: Vec<(u32, usize)> = (0..nvid).map(|k| (d.u32(p + 12 * k).unwrap_or(0), d.u16(p + 12 * k + 8).unwrap_or(0) as usize)).collect();
            let tot: usize = recs.iter().map(|r| r.1).sum();
            let asc = recs.windows(2).all(|w| w[0].0 < w[1].0) && recs.iter().all(|r| r.0 < 4096);
            if tot > 0 && asc {
                let q0 = p + 12 * nvid;
                for q in [q0, q0 + 16, q0 + 4, q0 + 8, q0 + 12] {
                    if q + 16 * tot > len {
                        continue;
                    }
                    let mut rr = Vec::with_capacity(tot);
                    for i in 0..tot {
                        let r = q + 16 * i;
                        let (z0, f, z2, n, mat) = (d.u32(r).ok()?, d.u32(r + 4).ok()?, d.u32(r + 8).ok()?, d.u16(r + 12).ok()?, d.u16(r + 14).ok()?);
                        let bi = batches.iter().position(|b| b.0 == f && b.1 == n);
                        match bi {
                            Some(bi) if z0 == 0 && z2 == 0 && (mat as usize) < nmat => rr.push((bi, mat)),
                            _ => break,
                        }
                    }
                    if rr.len() == tot {
                        let mut out = Vec::new();
                        let mut k = 0;
                        for (vid, n) in recs {
                            out.push((vid, rr[k..k + n].to_vec()));
                            k += n;
                        }
                        return Some(out);
                    }
                }
            }
        }
        p += 2;
    }
    None
}

/// Load `<name>.cmesh_pc` + `.g_cmesh_pc` from the SR2 install (meshes.vpp_pc, patch wins).
pub fn load_sr2_charmesh(inst: &crate::sr2_tables::Sr2Install, name: &str) -> Result<Sr2CharMesh> {
    let stem = name.trim_end_matches(".cmesh_pc");
    let cpu = inst.read(&format!("{stem}.cmesh_pc")).ok_or_else(|| bad(format!("{stem}.cmesh_pc not found")))?;
    let gpu = inst.read(&format!("{stem}.g_cmesh_pc")).ok_or_else(|| bad(format!("{stem}.g_cmesh_pc not found")))?;
    parse_sr2_charmesh(&cpu, &gpu)
}


// sr2chr43: SR2 law/gang characters by spawn-group team (VERIFIED retail spawn_info groups:
// 'City - Law - Regular' Police [npc_cop], 'City - Gang - Brotherhood' [npc_tribal_*],
// 'City - Gang - Ronin' [npc_ronin_*], 'City - Gang - Samedi' [npc_samedi_*],
// 'City - Gang - Saints' team Playas [npc_saint_*], Ultor [npc_ultor_goon / npc_security]).
/// SR2 spawn-group teams usable for police / gangs (`Sr2SpawnGroup::team`).
pub const SR2_ROLE_TEAMS: [&str; 6] = ["Police", "Brotherhood", "Ronin", "Samedi", "Playas", "Ultor"];
/// Heat-escalation law characters that are in meshes.vpp_pc but in NO spawn group (GUESSED use: SWAT at
/// notoriety 3+, FBI at 5).
pub const SR2_LAW_EXTRAS: [&str; 2] = ["npc_swat", "npc_fbi"];

/// Character names (resolved through presets, deduped, sorted) of every 'City - ...' spawn group of
/// `team` (case-insensitive). Only characters whose `<c>_cha.xtbl` loaded are returned; use
/// `Sr2Character::cmesh_pc()` / load_sr2_charmesh(name) + sr2_tables::load_variants(name) to build them.
pub fn sr2_role_characters(t: &crate::sr2_tables::Sr2Tables, team: &str) -> Vec<String> {
    let mut out: Vec<String> = t
        .groups
        .iter()
        .filter(|g| g.team.eq_ignore_ascii_case(team) && g.name.starts_with("City - "))
        .flat_map(|g| g.characters.iter())
        .filter_map(|p| t.character(p).map(|c| c.name.clone()))
        .collect();
    out.sort_by_key(|s| s.to_ascii_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// GUESSED SR1 -> SR2 stand-in (SR1 gangs are not in SR2): Vice Kings -> Brotherhood,
/// Los Carnales -> Samedi, Westside Rollerz -> Ronin, Saints -> Playas, police -> Police.
pub fn sr2_team_for_sr1(sr1: &str) -> &'static str {
    let s = sr1.to_ascii_lowercase();
    if s.contains("king") || s.contains("vk") {
        "Brotherhood"
    } else if s.contains("carnal") || s.contains("lc") {
        "Samedi"
    } else if s.contains("roll") || s.contains("wr") {
        "Ronin"
    } else if s.contains("saint") || s.contains("3rd") || s.contains("playa") {
        "Playas"
    } else {
        "Police"
    }
}


#[cfg(test)]
mod scan {
    use crate::sr2_vpp::{find_sr2_install, Sr2Vpp};
    use std::collections::BTreeMap;
    use std::fmt::Write as _;

    fn out_dir() -> std::path::PathBuf {
        std::env::var_os("SR2CHR41_OUT").map(Into::into).unwrap_or_else(|| std::env::temp_dir().join("sr2chr41"))
    }

    /// Step 1: every top-level vpp_pc, its flags and member extension counts.
    #[test]
    #[ignore]
    fn sr2chr41_scan_top() {
        let Some(dir) = find_sr2_install() else { eprintln!("no SR2 install"); return };
        let out = out_dir();
        std::fs::create_dir_all(&out).unwrap();
        let mut s = String::new();
        let mut files: Vec<_> = walk(&dir);
        files.sort();
        for p in files {
            let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
            let rel = p.strip_prefix(&dir).unwrap_or(&p).display().to_string();
            if !rel.to_ascii_lowercase().ends_with(".vpp_pc") {
                writeln!(s, "FILE {rel} {len}").ok();
                continue;
            }
            match Sr2Vpp::open(&p) {
                Ok(v) => {
                    let mut ext: BTreeMap<String, (usize, u64)> = BTreeMap::new();
                    for e in &v.entries {
                        let x = ext.entry(e.extension().to_ascii_lowercase()).or_default();
                        x.0 += 1;
                        x.1 += e.size as u64;
                    }
                    writeln!(s, "VPP {rel} {len} magic {:#x} ver {} flags {:#x} n {}", v.magic, v.version, v.flags, v.entries.len()).ok();
                    for (k, (n, b)) in ext {
                        writeln!(s, "   .{k} {n} files {b} bytes").ok();
                    }
                    for e in v.entries.iter().take(3) {
                        writeln!(s, "   e {} off {} size {} stored {:#x}", e.name, e.offset, e.size, e.stored_size).ok();
                    }
                }
                Err(e) => {
                    writeln!(s, "VPP {rel} {len} ERR {e}").ok();
                }
            }
        }
        std::fs::write(out.join("scan_top.txt"), s).unwrap();
    }

    /// Step 2: extract character mesh members of meshes.vpp_pc for byte analysis.
    #[test]
    #[ignore]
    fn sr2chr41_extract() {
        let Some(dir) = find_sr2_install() else { eprintln!("no SR2 install"); return };
        let out = out_dir().join("meshes");
        std::fs::create_dir_all(&out).unwrap();
        let v = Sr2Vpp::open(dir.join("meshes.vpp_pc")).unwrap();
        let mut list = String::new();
        let keep = ["cmesh_pc", "g_cmesh_pc", "rig_pc", "cvtf", "cpose", "sim_pc"];
        let mut n = 0;
        for e in &v.entries {
            let x = e.extension().to_ascii_lowercase();
            writeln!(list, "{} {} {}", e.name, e.size, e.offset).ok();
            let morph_sample = x == "morph_pc" && n < 40000 && e.size < 400_000 && (e.name.starts_with("cm_") || e.name.starts_with("npc"));
            if keep.contains(&x.as_str()) || morph_sample {
                let b = v.read(e).unwrap();
                std::fs::write(out.join(&e.name), b).unwrap();
                n += 1;
            }
        }
        std::fs::write(out_dir().join("meshes_list.txt"), list).unwrap();
        eprintln!("extracted {n}");
    }

    fn walk(d: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut v = Vec::new();
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    v.extend(walk(&p));
                } else {
                    v.push(p);
                }
            }
        }
        v
    }
}

// sr2chr42: retail tests (read the SR2 install; output to $SR2CHR42_OUT).
#[cfg(test)]
mod retail42 {
    use super::*;
    use crate::sr2_vpp::{find_sr2_install, Sr2Vpp};
    use std::fmt::Write as _;

    fn out_dir() -> std::path::PathBuf {
        let p = std::env::var_os("SR2CHR42_OUT").map(Into::into).unwrap_or_else(|| std::env::temp_dir().join("sr2chr42"));
        std::fs::create_dir_all(&p).ok();
        p
    }

    #[test]
    fn strip_conversion() {
        let mut o = Vec::new();
        strip_to_list(&[0, 1, 2, 3, 3, 4, 4, 5, 6], &mut o);
        assert_eq!(o, vec![0, 1, 2, 2, 1, 3, 4, 5, 6]);
    }

    /// Every retail cmesh_pc parses (LOD0 always), report counts.
    #[test]
    #[ignore]
    fn sr2chr42_parse_all() {
        let Some(dir) = find_sr2_install() else { eprintln!("no SR2 install"); return };
        let v = Sr2Vpp::open(dir.join("meshes.vpp_pc")).unwrap();
        let (mut ok, mut fail, mut all_lods, mut tris, mut skinned) = (0, 0, 0, 0usize, 0);
        let (mut vidt, mut npc, mut npc_vidt) = (0, 0, 0);
        let mut rep = String::new();
        for e in v.entries.iter().filter(|e| e.name.to_ascii_lowercase().ends_with(".cmesh_pc")) {
            let gname = e.name.replace(".cmesh_pc", ".g_cmesh_pc");
            let cpu = v.read(e).unwrap();
            let gpu = v.find(&gname).map(|g| v.read(g).unwrap()).unwrap_or_default();
            match parse_sr2_charmesh(&cpu, &gpu) {
                Ok(m) => {
                    ok += 1;
                    if m.lods.len() as u32 == m.lod_count_declared {
                        all_lods += 1;
                    } else {
                        writeln!(rep, "LODS {} {}/{}", e.name, m.lods.len(), m.lod_count_declared).ok();
                    }
                    let is_npc = e.name.contains("npc_");
                    npc += is_npc as usize;
                    if !m.vid_table.is_empty() {
                        vidt += 1;
                        npc_vidt += is_npc as usize;
                    }
                    let l = &m.lods[0];
                    tris += l.indices.len() / 3;
                    if l.vertex_format == 5 {
                        skinned += 1;
                    }
                    if l.vertices.iter().any(|v| v.joints.iter().any(|&j| j > 126)) {
                        writeln!(rep, "JOINT>126 {}", e.name).ok();
                    }
                }
                Err(err) => {
                    fail += 1;
                    writeln!(rep, "FAIL {} {err}", e.name).ok();
                }
            }
        }
        let s = format!("sr2chr42 parse_all: ok {ok} fail {fail} all_lods {all_lods} skinned_lod0 {skinned} lod0_tris {tris} vid_table {vidt} npc {npc} npc_vid_table {npc_vidt}\n");
        std::fs::write(out_dir().join("parse_all.txt"), s.clone() + &rep).unwrap();
        eprint!("{s}");
        assert_eq!(fail, 0);
    }

    /// npc_business_male: one outfit (variant 0, first choice per group) -> OBJ + vid list.
    #[test]
    #[ignore]
    fn sr2chr42_dump_business_male() {
        let Some(inst) = crate::sr2_tables::Sr2Install::find_default() else { return };
        let name = std::env::var("SR2CHR42_NAME").unwrap_or_else(|_| "npc_business_male".into());
        let m = load_sr2_charmesh(&inst, &name).unwrap();
        let vars = crate::sr2_tables::load_variants(&inst, &name).unwrap_or_default();
        let mut info = format!("{name}: lods {} verts {} tris {} mats {} vids {:?}\n", m.lods.len(), m.lods[0].vertices.len(), m.lods[0].indices.len() / 3, m.materials.len(), m.vids());
        for (i, v) in vars.iter().enumerate().take(20) {
            let pick = v.pick_vids(|_| 0.0);
            writeln!(info, "variant {i} '{}' w {} pick {:?}", v.name, v.weight, pick).ok();
        }
        let pick: Vec<u32> = vars.first().map(|v| v.pick_vids(|_| 0.0)).unwrap_or_default();
        if let Some(v) = vars.first() {
            let pools = Sr2ColorPools::load(&inst);
            let cols = variant_colors(&v.raw, &pools, |_| 0.0);
            writeln!(info, "pools {} colours; variant0 colours {:?}", pools.colors.len(), cols).ok();
        }
        if let Some(v) = vars.get(1) {
            let crcs = variant_material_crcs(&v.raw, |_| 0.0);
            let on: Vec<_> = m.lods[0].submeshes.iter().filter(|s| Sr2CharMesh::submesh_on(s, &pick)).map(|s| (s.material, m.pick_material(s, &crcs))).collect();
            writeln!(info, "variant1 materials picked {} crcs, (default,picked) {:?}", crcs.len(), on).ok();
        }
        let ix = m.indices_for_vids(0, &pick);
        let mut obj = String::new();
        for v in &m.lods[0].vertices {
            writeln!(obj, "v {} {} {}", v.pos[0], v.pos[1], v.pos[2]).ok();
        }
        for t in ix.chunks(3) {
            writeln!(obj, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1).ok();
        }
        // all batches by vid for comparison
        let mut all = String::new();
        for s in &m.lods[0].submeshes {
            writeln!(all, "g vid{}", s.vid).ok();
            for t in m.lods[0].indices[s.first_index as usize..(s.first_index + s.index_count) as usize].chunks(3) {
                writeln!(all, "f {} {} {}", t[0] + 1, t[1] + 1, t[2] + 1).ok();
            }
        }
        std::fs::write(out_dir().join(format!("{name}_v0.obj")), obj.clone()).unwrap();
        let verts: String = obj.lines().filter(|l| l.starts_with("v ")).map(|l| format!("{l}\n")).collect();
        std::fs::write(out_dir().join(format!("{name}_byvid.obj")), verts + &all).unwrap();
        std::fs::write(out_dir().join(format!("{name}_info.txt")), info.clone()).unwrap();
        eprint!("{info}");
    }

    /// sr2chr43: colour check. For each NPC in SR2CHR43_NAMES (default 6 ambient bodies) and
    /// variants 0/1 at rolls 0 and 60: per drawn batch the picked material, the variant
    /// Material_group whose picked material crc matches it, and the colour that group gives.
    /// Writes <name>_v<k>_r<roll>.cobj ('v x y z' + 'f a b c r g b') + colours_info.txt.
    #[test]
    #[ignore]
    fn sr2chr43_colour_dump() {
        let Some(inst) = crate::sr2_tables::Sr2Install::find_default() else { return };
        let names = std::env::var("SR2CHR43_NAMES").unwrap_or_else(|_| "npc_business_male,npc_business_female,npc_young_male_generic,npc_young_female_generic,npc_elderly_male,npc_punk_female".into());
        let pools = Sr2ColorPools::load(&inst);
        let mut info = String::new();
        let (mut tot, mut matched) = (0usize, 0usize);
        for name in names.split(',') {
            let Ok(m) = load_sr2_charmesh(&inst, name) else { writeln!(info, "{name}: LOAD FAIL").ok(); continue };
            let vars = crate::sr2_tables::load_variants(&inst, name).unwrap_or_default();
            for k in 0..vars.len().min(2) {
                for roll in [0.0f32, 60.0] {
                    let v = &vars[k];
                    let vids = v.pick_vids(|_| roll);
                    let crcs = variant_material_crcs(&v.raw, |_| roll);
                    let cols = variant_colors(&v.raw, &pools, |_| roll);
                    writeln!(info, "== {name} v{k} '{}' roll {roll}: groups {}", v.name, cols.len()).ok();
                    let mut obj = String::new();
                    for p in &m.lods[0].vertices {
                        writeln!(obj, "v {} {} {}", p.pos[0], p.pos[1], p.pos[2]).ok();
                    }
                    for s in &m.lods[0].submeshes {
                        if !Sr2CharMesh::submesh_on(s, &vids) {
                            continue;
                        }
                        let mi = m.pick_material(s, &crcs);
                        let mat = &m.materials[mi as usize];
                        tot += 1;
                        let g = cols.iter().find(|c| c.material_crc == mat.name_crc);
                        let mut rgb = [0.5f32, 0.5, 0.5];
                        let mut how = "nogroup".to_string();
                        if let Some(g) = g {
                            matched += 1;
                            let pref = ["Pigment_Color", "Primary_Gradient_Color_C", "Primary_Color", "Primary_Gradient_Color_B"];
                            let hit = pref.iter().find_map(|p| g.values.iter().find(|(n, _)| n == p)).or(g.values.first());
                            how = format!("'{}'", g.group);
                            if let Some((n, c)) = hit {
                                rgb = *c;
                                how = format!("'{}' {n}", g.group);
                            }
                        }
                        let tex: Vec<&str> = mat.textures.iter().filter_map(|&t| m.texture_names.get(t as usize).map(|s| s.as_str())).collect();
                        writeln!(info, "  vid {:>2} mat {:>2}->{:>2} shader {:08x} crc {:08x} {} rgb {:.2},{:.2},{:.2} tris {} tex {:?}", s.vid, s.material, mi, mat.shader, mat.name_crc, how, rgb[0], rgb[1], rgb[2], s.index_count / 3, tex).ok();
                        for t in m.lods[0].indices[s.first_index as usize..(s.first_index + s.index_count) as usize].chunks(3) {
                            writeln!(obj, "f {} {} {} {:.3} {:.3} {:.3}", t[0], t[1], t[2], rgb[0], rgb[1], rgb[2]).ok();
                        }
                    }
                    std::fs::write(out_dir().join(format!("{name}_v{k}_r{}.cobj", roll as u32)), obj).unwrap();
                }
            }
        }
        writeln!(info, "TOTAL drawn batches {tot}, with a colour group {matched}").ok();
        std::fs::write(out_dir().join("colours_info.txt"), &info).unwrap();
        eprintln!("TOTAL drawn batches {tot}, with a colour group {matched}");
    }

    /// sr2chr43: spawn groups (team, characters) + categories (law group) -> groups_info.txt.
    #[test]
    #[ignore]
    fn sr2chr43_groups_dump() {
        let Some(t) = crate::sr2_tables::Sr2Tables::load_default() else { return };
        let mut info = String::new();
        for g in &t.groups {
            writeln!(info, "G '{}' team '{}' spline '{}' flags {:?} chars {:?}", g.name, g.team, g.spline_type, g.flags, g.characters).ok();
        }
        for c in &t.categories {
            writeln!(info, "C '{}' law '{}' cap {:?} groups {:?}", c.name, c.law_spawn_group, c.law_cap, c.groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>()).ok();
        }
        let mut ch: Vec<_> = t.characters.values().map(|c| format!("{} {} {}", c.name, c.model, c.morph)).collect();
        ch.sort();
        writeln!(info, "characters {}: {:?}", ch.len(), ch).ok();
        std::fs::write(out_dir().join("groups_info.txt"), &info).unwrap();
        eprintln!("groups {} categories {} characters {}", t.groups.len(), t.categories.len(), t.characters.len());
    }

    /// sr2chr43: every role character loads (mesh + variants) -> roles_info.txt + v0 colour .cobj.
    #[test]
    #[ignore]
    fn sr2chr43_roles() {
        let Some(inst) = crate::sr2_tables::Sr2Install::find_default() else { return };
        let Some(t) = crate::sr2_tables::Sr2Tables::load_default() else { return };
        let pools = Sr2ColorPools::load(&inst);
        let mut info = String::new();
        let (mut n, mut ok) = (0, 0);
        for team in SR2_ROLE_TEAMS.iter().copied().chain(["extras"]) {
            let names: Vec<String> = if team == "extras" { SR2_LAW_EXTRAS.iter().map(|s| s.to_string()).collect() } else { sr2_role_characters(&t, team) };
            for name in names {
                n += 1;
                let mesh = t.character(&name).map(|c| c.cmesh_pc()).unwrap_or_else(|| format!("{name}.cmesh_pc"));
                let m = match load_sr2_charmesh(&inst, &mesh) {
                    Ok(m) => m,
                    Err(e) => {
                        writeln!(info, "{team} {name}: MESH FAIL {e:?}").ok();
                        continue;
                    }
                };
                let vars = crate::sr2_tables::load_variants(&inst, &name).unwrap_or_default();
                let Some(v) = vars.first() else {
                    writeln!(info, "{team} {name}: no variants, verts {}", m.lods[0].vertices.len()).ok();
                    continue;
                };
                ok += 1;
                let vids = v.pick_vids(|_| 30.0);
                let crcs = variant_material_crcs(&v.raw, |_| 30.0);
                let cols = variant_colors(&v.raw, &pools, |_| 30.0);
                let mut obj = String::new();
                for p in &m.lods[0].vertices {
                    writeln!(obj, "v {} {} {}", p.pos[0], p.pos[1], p.pos[2]).ok();
                }
                let (mut on, mut col) = (0, 0);
                for s in &m.lods[0].submeshes {
                    if !Sr2CharMesh::submesh_on(s, &vids) {
                        continue;
                    }
                    on += 1;
                    let mat = &m.materials[m.pick_material(s, &crcs) as usize];
                    let mut rgb = [0.5f32; 3];
                    if let Some(g) = cols.iter().find(|c| c.material_crc == mat.name_crc) {
                        col += 1;
                        let pref = ["Pigment_Color", "Diffuse_Color_R", "Primary_Gradient_Color_C", "Primary_Color"];
                        if let Some((_, c)) = pref.iter().find_map(|p| g.values.iter().find(|(n, _)| n == p)).or(g.values.first()) {
                            rgb = *c;
                        }
                    }
                    for tr in m.lods[0].indices[s.first_index as usize..(s.first_index + s.index_count) as usize].chunks(3) {
                        writeln!(obj, "f {} {} {} {:.3} {:.3} {:.3}", tr[0], tr[1], tr[2], rgb[0], rgb[1], rgb[2]).ok();
                    }
                }
                writeln!(info, "{team} {name}: verts {} lods {} variants {} ('{}') batches on {on} coloured {col} morph {:?}", m.lods[0].vertices.len(), m.lods.len(), vars.len(), v.name, t.character(&name).map(|c| c.morph.clone())).ok();
                std::fs::write(out_dir().join(format!("role_{name}.cobj")), obj).unwrap();
            }
        }
        writeln!(info, "ROLES {ok}/{n} load with variants").ok();
        std::fs::write(out_dir().join("roles_info.txt"), &info).unwrap();
        eprint!("{info}");
    }
}
