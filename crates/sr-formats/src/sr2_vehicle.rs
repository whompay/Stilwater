// SPDX-License-Identifier: Apache-2.0
// sr2veh42: new file - SR2 PC vehicle models (<name>.car_pc CPU data + <name>.g_car_pc GPU data,
// top level of meshes.vpp_pc). Port of the sr2veh41 python decoder (scan/tile/blk/asm.py),
// layout notes in docs/agent_notes/sr2veh41.md. Coordinates as in the file: x right
// (driver side = -x), y up, z forward, metres.
//
// VERIFIED on retail bytes (sr2veh41 python, re-checked by test sr2veh42_all): model headers,
// 0x424BD00D mesh blocks, LOD headers + submeshes (back-solved), GPU tiling (64/16 align),
// u16 strips with degenerate joins, vertex pos f32 + normal u8 + uv i16/1024, part records.
// GUESSED: tangent bytes (n2 == 4), meaning of part kind (+4) beyond the wheel mapping.

use crate::bytes::{ParseError, Result};
use crate::sr2_tables::Sr2Install;
use std::sync::OnceLock;

pub const SR2_MESH_BLOCK_MAGIC: u32 = 0x424B_D00D;

fn bad(s: impl Into<String>) -> ParseError {
    ParseError::Invalid(s.into())
}
fn need(d: &[u8], at: usize, n: usize) -> Result<()> {
    if at.checked_add(n).is_none_or(|e| e > d.len()) {
        return Err(ParseError::Eof { offset: at, wanted: n, len: d.len() });
    }
    Ok(())
}
fn u16_at(d: &[u8], at: usize) -> Result<u16> {
    need(d, at, 2)?;
    Ok(u16::from_le_bytes([d[at], d[at + 1]]))
}
fn u32_at(d: &[u8], at: usize) -> Result<u32> {
    need(d, at, 4)?;
    Ok(u32::from_le_bytes(d[at..at + 4].try_into().unwrap()))
}
fn f32_at(d: &[u8], at: usize) -> Result<f32> {
    Ok(f32::from_bits(u32_at(d, at)?))
}
fn cstr(d: &[u8], at: usize) -> Result<String> {
    need(d, at, 1)?;
    let end = d[at..].iter().position(|&b| b == 0).map(|p| at + p).unwrap_or(d.len());
    Ok(d[at..end].iter().map(|&b| b as char).collect())
}
fn align(x: usize, n: usize) -> usize {
    x.div_ceil(n) * n
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Vertex {
    pub pos: [f32; 3],
    /// Unit normal (zero when the vertex buffer has none).
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub uv1: [f32; 2],
    /// car73: TEXCOORD2 (nuv >= 3; zero otherwise) - retail Decal_map_2 UV set. // car73
    pub uv2: [f32; 2],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Submesh {
    /// Range in `Sr2Lod::indices` (triangle list).
    pub first_index: u32,
    pub index_count: u32,
    /// Material index into `Sr2Vehicle::materials`.
    pub material: u16,
}

/// One render LOD of a mesh block: TRIANGLE LIST (strips already converted).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Lod {
    pub vertices: Vec<Sr2Vertex>,
    pub indices: Vec<u32>,
    pub submeshes: Vec<Sr2Submesh>,
}

impl Sr2Lod {
    /// (min, max) of the vertex positions.
    pub fn bbox(&self) -> Option<([f32; 3], [f32; 3])> {
        let mut it = self.vertices.iter();
        let f = it.next()?;
        let (mut lo, mut hi) = (f.pos, f.pos);
        for v in it {
            for k in 0..3 {
                lo[k] = lo[k].min(v.pos[k]);
                hi[k] = hi[k].max(v.pos[k]);
            }
        }
        Some((lo, hi))
    }
    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
    /// Wavefront OBJ text (positions, uvs, normals; one `g` per submesh).
    pub fn to_obj(&self, name: &str) -> String {
        use std::fmt::Write as _;
        let mut s = format!("o {name}\n");
        for v in &self.vertices {
            let _ = writeln!(s, "v {} {} {}", v.pos[0], v.pos[1], v.pos[2]);
        }
        for v in &self.vertices {
            let _ = writeln!(s, "vt {} {}", v.uv[0], 1.0 - v.uv[1]);
        }
        for v in &self.vertices {
            let _ = writeln!(s, "vn {} {} {}", v.normal[0], v.normal[1], v.normal[2]);
        }
        for (i, sm) in self.submeshes.iter().enumerate() {
            let _ = writeln!(s, "g sub{i}_mat{}", sm.material);
            let r = sm.first_index as usize..(sm.first_index + sm.index_count) as usize;
            for t in self.indices[r].chunks_exact(3) {
                let (a, b, c) = (t[0] + 1, t[1] + 1, t[2] + 1);
                let _ = writeln!(s, "f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}");
            }
        }
        s
    }
    fn append(&mut self, o: &Sr2Lod, rot: &[f32; 9], pos: &[f32; 3]) {
        let base = self.vertices.len() as u32;
        let ib = self.indices.len() as u32;
        for v in &o.vertices {
            let mut nv = v.clone();
            nv.pos = add(mat_mul(rot, &v.pos), pos);
            nv.normal = mat_mul(rot, &v.normal);
            self.vertices.push(nv);
        }
        self.indices.extend(o.indices.iter().map(|i| i + base));
        for s in &o.submeshes {
            self.submeshes.push(Sr2Submesh { first_index: s.first_index + ib, ..s.clone() });
        }
    }
}

fn mat_mul(r: &[f32; 9], v: &[f32; 3]) -> [f32; 3] {
    [
        r[0] * v[0] + r[1] * v[1] + r[2] * v[2],
        r[3] * v[0] + r[4] * v[1] + r[5] * v[2],
        r[6] * v[0] + r[7] * v[1] + r[8] * v[2],
    ]
}
fn mat_mat(a: &[f32; 9], b: &[f32; 9]) -> [f32; 9] {
    let mut o = [0.0; 9];
    for i in 0..3 {
        for j in 0..3 {
            o[i * 3 + j] = (0..3).map(|k| a[i * 3 + k] * b[k * 3 + j]).sum();
        }
    }
    o
}
fn add(a: [f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub const IDENTITY: [f32; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// Named point of a mesh block (driver, passenger_1, engine, headlight*, ...).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2VehPoint {
    pub name: String,
    pub pos: [f32; 3],
    /// xyzw.
    pub quat: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2MeshBlock {
    /// CPU file offset of the 0x424BD00D header.
    pub offset: usize,
    /// Render LODs (model type 0), most detailed first.
    pub lods: Vec<Sr2Lod>,
    pub points: Vec<Sr2VehPoint>,
    /// Bounding sphere xyz r (+0x14).
    pub sphere: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2VehPart {
    pub name: String,
    /// +4 (wheel children: index into externalized_components.vcomp_pc, see sr2_vcomp).
    pub kind: u32,
    pub flags: u32,
    /// Parent part index or -1; transform is local to the parent.
    pub parent: i32,
    /// Row-major 3x3, applied as R*v (already transposed from the file's layout).
    pub rot: [f32; 9],
    pub pos: [f32; 3],
    /// Index into `Sr2Vehicle::blocks`.
    pub block: Option<usize>,
    /// sr2veh42: variant ids (+0x78 count, +0x7c offset of u32s). 0 = always drawn; others are
    /// switched by <car>_cust.xtbl VID_list (taxi TopperV1 110, TopperV1_On 111, Antenna 90,
    /// Ariel01-03 91-93, exhausts 40-44, bumpers 10-13). VERIFIED taxi bytes vs cust.xtbl.
    pub vids: Vec<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2VehMaterial {
    pub shader_hash: u32,
    pub name_hash: u32,
    pub flags: u32,
    /// Full record from sr2_material (texture slots, constants) when that parser accepts the file.
    pub full: Option<crate::sr2_material::Sr2Material>,
}

/// Wheel anchor (PD_wheel_FL/FR/BL/BR...): centre in car space.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Wheel {
    pub name: String,
    pub pos: [f32; 3],
    pub part: usize,
    /// Car-space rotation of the anchor (FR/BR are 180 deg about y).
    pub rot: [f32; 9],
    /// Part kind 2 = front (steered), 3 = rear. VERIFIED cars (PD_wheel_FL/FR=2, BL/BR=3) + bikes.
    pub front: bool,
    /// Radius from the wheel's own mesh (bikes: Wheel_Front/Wheel_Rear carry the mesh) or 0 when
    /// the mesh lives in externalized_components.vcomp_pc (cars). // sr2veh42
    pub radius: f32,
}

/// See Sr2Vehicle::bike_split. // sr2veh42
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2BikeMeshes {
    pub body: Sr2Lod,
    pub steer: Sr2Lod,
    pub front_wheel: Sr2Lod,
    pub rear_wheel: Sr2Lod,
    pub steer_pivot: [f32; 3],
    pub steer_axis: [f32; 3],
    pub front: Sr2Wheel,
    pub rear: Sr2Wheel,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sr2Vehicle {
    pub name: String,
    /// Texture names (".tga" -> peg entries).
    pub textures: Vec<String>,
    pub materials: Vec<Sr2VehMaterial>,
    pub parts: Vec<Sr2VehPart>,
    pub blocks: Vec<Sr2MeshBlock>,
    /// Block index of the body.
    pub body: usize,
    pub lod_body: Option<usize>,
    /// Points of the body block.
    pub points: Vec<Sr2VehPoint>,
    pub wheels: Vec<Sr2Wheel>,
    /// sr2veh42: end of the GPU tiling and header +0x88 (tail start, 0xffffffff when none);
    /// align64(gpu_end) == gpu_tail is the tiling cross-check.
    pub gpu_end: usize,
    pub gpu_tail: u32,
    /// sr2veh42: stock variant ids = 0 + VID_list of the FIRST component of every slot in
    /// <name>_cust.xtbl (GUESSED: first = stock). None when there is no cust table.
    pub default_vids: Option<Vec<u32>>,
}

impl Sr2Vehicle {
    /// Bike = its front wheel part carries a mesh (all 9 retail bike_*). // sr2veh42
    pub fn is_bike(&self) -> bool {
        self.wheels.iter().any(|w| w.front && self.parts.get(w.part).is_some_and(|p| p.block.is_some()))
    }
    /// Car-space transform of a part (parent chain of R*v + pos).
    pub fn part_world(&self, i: usize) -> ([f32; 9], [f32; 3]) {
        let (mut r, mut t) = (IDENTITY, [0.0f32; 3]);
        let mut cur = i as i32;
        let mut guard = 0;
        while cur >= 0 && (cur as usize) < self.parts.len() && guard < 64 {
            let p = &self.parts[cur as usize];
            // world = P * (r*v + t) + pp
            t = add(mat_mul(&p.rot, &t), &p.pos);
            r = mat_mat(&p.rot, &r);
            cur = p.parent;
            guard += 1;
        }
        (r, t)
    }
    /// Part drawn for this variant set (no vids or vid 0 = always).
    pub fn part_visible(&self, i: usize, vids: &[u32]) -> bool {
        let p = &self.parts[i];
        p.vids.is_empty() || p.vids.iter().any(|v| *v == 0 || vids.contains(v))
    }
    /// assemble() with the stock variant parts only (all parts when default_vids is None).
    pub fn assemble_default(&self, lod: usize) -> Sr2Lod {
        let Some(vids) = &self.default_vids else { return self.assemble(lod, &|_| true) };
        let hide: Vec<&str> = (0..self.parts.len()).filter(|&i| !self.part_visible(i, vids)).map(|i| self.parts[i].name.as_str()).collect();
        self.assemble(lod, &|n| !hide.contains(&n))
    }
    /// True when part `i` is `root` or below it. // sr2veh42
    pub fn is_under(&self, i: usize, root: usize) -> bool {
        let mut cur = i as i32;
        for _ in 0..64 {
            if cur < 0 {
                return false;
            }
            if cur as usize == root {
                return true;
            }
            cur = self.parts.get(cur as usize).map(|p| p.parent).unwrap_or(-1);
        }
        false
    }
    /// Car-space mesh of the parts `pick` accepts (stock variants only), optionally the body,
    /// translated by -`origin`. // sr2veh42
    pub fn assemble_where(&self, lod: usize, body: bool, pick: &dyn Fn(usize) -> bool, origin: [f32; 3]) -> Sr2Lod {
        let mut out = Sr2Lod::default();
        let vids = self.default_vids.clone();
        let sel = |b: &Sr2MeshBlock| b.lods.get(lod.min(b.lods.len().saturating_sub(1))).cloned();
        let o = [-origin[0], -origin[1], -origin[2]];
        if body {
            if let Some(l) = self.blocks.get(self.body).and_then(sel) {
                out.append(&l, &IDENTITY, &o);
            }
        }
        for i in 0..self.parts.len() {
            let Some(b) = self.parts[i].block else { continue };
            if !pick(i) || vids.as_ref().is_some_and(|v| !self.part_visible(i, v)) {
                continue;
            }
            if let Some(l) = self.blocks.get(b).and_then(sel) {
                let (r, t) = self.part_world(i);
                out.append(&l, &r, &add(t, &o));
            }
        }
        out
    }
    /// Motorbike split for animation (None for non-bikes). // sr2veh42
    /// - body: frame + everything not steered (car space)
    /// - steer: the steering part (kind 23, e.g. Handlebars / Handle_bars121) and everything under
    ///   it except the front wheel's own mesh, relative to `steer_pivot` (the steering part's
    ///   origin); rotate it about `steer_axis` (its local y in car space, raked on choppers).
    /// - front_wheel / rear_wheel: the wheel part's own mesh relative to its centre; spin about x.
    /// VERIFIED: hierarchy on all 9 retail bikes (moped/chopper looked at). Steer axis = local y GUESSED.
    pub fn bike_split(&self, lod: usize) -> Option<Sr2BikeMeshes> {
        let fw = self.wheels.iter().find(|w| w.front && self.parts.get(w.part).is_some_and(|p| p.block.is_some()))?.clone();
        let rw = self.wheels.iter().find(|w| !w.front)?.clone();
        let steer = self.parts.iter().position(|p| p.kind == 23).or_else(|| (fw.part < self.parts.len()).then_some(self.parts[fw.part].parent).filter(|&p| p >= 0).map(|p| p as usize));
        let (sr, st) = steer.map(|s| self.part_world(s)).unwrap_or((IDENTITY, fw.pos));
        let under = |i: usize| steer.is_some_and(|s| self.is_under(i, s));
        Some(Sr2BikeMeshes {
            body: self.assemble_where(lod, true, &|i| !under(i) && i != rw.part, [0.0; 3]),
            steer: self.assemble_where(lod, false, &|i| under(i) && i != fw.part, st),
            front_wheel: self.assemble_where(lod, false, &|i| i == fw.part, fw.pos),
            rear_wheel: self.assemble_where(lod, false, &|i| i == rw.part, rw.pos),
            steer_pivot: st,
            steer_axis: [sr[1], sr[4], sr[7]],
            front: fw,
            rear: rw,
        })
    }
    pub fn point(&self, name: &str) -> Option<&Sr2VehPoint> {
        self.points.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }
    /// Whole vehicle in car space: the body block plus every part with a block whose name
    /// passes `filter` ("Body" is offered to the filter too). `lod` is clamped per block.
    pub fn assemble(&self, lod: usize, filter: &dyn Fn(&str) -> bool) -> Sr2Lod {
        let mut out = Sr2Lod::default();
        let pick = |b: &Sr2MeshBlock| b.lods.get(lod.min(b.lods.len().saturating_sub(1))).cloned();
        if filter("Body") {
            if let Some(l) = self.blocks.get(self.body).and_then(pick) {
                out.append(&l, &IDENTITY, &[0.0; 3]);
            }
        }
        for (i, p) in self.parts.iter().enumerate() {
            let Some(b) = p.block else { continue };
            if !filter(&p.name) {
                continue;
            }
            if let Some(l) = self.blocks.get(b).and_then(pick) {
                let (r, t) = self.part_world(i);
                out.append(&l, &r, &t);
            }
        }
        out
    }
}

// ---------------------------------------------------------------- raw structure

#[derive(Clone, Debug)]
pub(crate) struct VbHdr {
    pub n2: u8,
    pub nuv: u8,
    pub stride: u16,
    pub count: u32,
}
#[derive(Clone, Debug)]
pub(crate) struct ModelHdr {
    pub off: usize,
    pub kind: u16,
    pub nidx: u32,
    pub vbs: Vec<VbHdr>,
}
#[derive(Clone, Debug)]
pub(crate) struct RawSub {
    pub vb: u32,
    pub first_index: u32,
    pub first_vertex: u32,
    pub count: u16,
    pub material: u16,
}
#[derive(Clone, Debug)]
pub(crate) struct RawBlock {
    pub off: usize,
    /// (flags, nsub) per model.
    pub lod_hdrs: Vec<(u16, u16)>,
    pub subs: Vec<RawSub>,
    /// Indices into the model list.
    pub models: Vec<usize>,
}
#[derive(Clone, Debug)]
pub(crate) struct GpuModel {
    pub vb_offs: Vec<usize>,
    pub ib_off: usize,
}

/// Model headers (scan.py): u16 type (0 render / 7 phys), u16 vb count, u32 index count,
/// ffffffff, ffffffff, 0; then vb headers {u8 n2, u8 nuv, u16 stride = 12+2*n2+4*nuv, u32 n, ffffffff, 0}.
pub(crate) fn scan_models(d: &[u8]) -> Vec<ModelHdr> {
    let mut out = Vec::new();
    let mut o = 0usize;
    let rd = |at: usize| u32::from_le_bytes(d[at..at + 4].try_into().unwrap());
    while o + 20 < d.len() {
        let t = u16::from_le_bytes([d[o], d[o + 1]]);
        let vh = u16::from_le_bytes([d[o + 2], d[o + 3]]) as usize;
        let ni = rd(o + 4);
        if rd(o + 8) == 0xffff_ffff && rd(o + 12) == 0xffff_ffff && rd(o + 16) == 0 && (t == 0 || t == 7) && (1..=8).contains(&vh) && ni < 400_000 && o + 20 + 16 * vh <= d.len() {
            let mut vbs = Vec::new();
            let mut ok = true;
            for k in 0..vh {
                let b = o + 20 + 16 * k;
                let (a, uv) = (d[b], d[b + 1]);
                let s = u16::from_le_bytes([d[b + 2], d[b + 3]]);
                if !(rd(b + 8) == 0xffff_ffff && rd(b + 12) == 0 && s as u32 == 12 + 2 * a as u32 + 4 * uv as u32) {
                    ok = false;
                    break;
                }
                vbs.push(VbHdr { n2: a, nuv: uv, stride: s, count: rd(b + 4) });
            }
            if ok {
                out.push(ModelHdr { off: o, kind: t, nidx: ni, vbs });
                o += 20 + 16 * vh;
                continue;
            }
        }
        o += 4;
    }
    out
}

/// Mesh blocks (blk.py): magic every 16 bytes, LOD headers + submeshes back-solved in front of
/// the first model header. Returns (blocks, number of magics that did not resolve).
pub(crate) fn scan_blocks(d: &[u8], ms: &[ModelHdr]) -> (Vec<RawBlock>, usize) {
    let magic = SR2_MESH_BLOCK_MAGIC.to_le_bytes();
    let mg: Vec<usize> = (0..d.len().saturating_sub(4)).step_by(16).filter(|&o| d[o..o + 4] == magic).collect();
    let mut res = Vec::new();
    let mut badn = 0;
    for (i, &o) in mg.iter().enumerate() {
        let nx = mg.get(i + 1).copied().unwrap_or(d.len());
        let mm: Vec<usize> = (0..ms.len()).filter(|&k| ms[k].off > o && ms[k].off < nx).collect();
        if mm.is_empty() {
            badn += 1;
            continue;
        }
        let m = mm.len();
        let f = ms[mm[0]].off;
        let mut found = None;
        for s in 1..400usize {
            let Some(st) = f.checked_sub(16 * s + 16 * m) else { break };
            if st < o {
                break;
            }
            let mut ns = Vec::new();
            let mut good = true;
            for k in 0..m {
                let b = st + 16 * k;
                let (Ok(a), Ok(n), Ok(x), Ok(y), Ok(z)) = (u16_at(d, b), u16_at(d, b + 2), u32_at(d, b + 4), u32_at(d, b + 8), u32_at(d, b + 12)) else {
                    good = false;
                    break;
                };
                if !(x == 0xffff_ffff && y == 0xffff_ffff && z == 0) {
                    good = false;
                    break;
                }
                ns.push((a, n));
            }
            if good && ns.iter().map(|x| x.1 as usize).sum::<usize>() == s {
                found = Some((st, ns, s));
                break;
            }
        }
        let Some((st, ns, s)) = found else {
            badn += 1;
            continue;
        };
        let mut subs = Vec::new();
        for j in 0..s {
            let b = st + 16 * m + 16 * j;
            subs.push(RawSub {
                vb: u32_at(d, b).unwrap_or(0),
                first_index: u32_at(d, b + 4).unwrap_or(0),
                first_vertex: u32_at(d, b + 8).unwrap_or(0),
                count: u16_at(d, b + 12).unwrap_or(0),
                material: u16_at(d, b + 14).unwrap_or(0),
            });
        }
        res.push(RawBlock { off: o, lod_hdrs: ns, subs, models: mm });
    }
    (res, badn)
}

/// GPU tiling (tile.py): render models in file order; first model of a run aligned to 64,
/// a model whose header directly follows the previous one aligned to 16; vbs 16-aligned, then
/// the u16 index buffer 16-aligned. Returns per-model placement and the end offset.
pub(crate) fn tile_gpu(ms: &[ModelHdr], raw: &[RawBlock]) -> (Vec<Option<GpuModel>>, usize) {
    // sr2veh42: 16-align when the previous render model is in the same block (phys models can
    // sit between them, buggy01/sports07), else 64. VERIFIED: all retail vehicles tile.
    let mut blk_of = vec![usize::MAX; ms.len()];
    for (bi, b) in raw.iter().enumerate() {
        for &m in &b.models {
            blk_of[m] = bi;
        }
    }
    let mut go = 0usize;
    let mut prev_blk: Option<usize> = None;
    let mut out = Vec::new();
    for (mi, m) in ms.iter().enumerate() {
        if m.kind != 0 {
            out.push(None);
            continue;
        }
        let b = blk_of[mi];
        let adj = b != usize::MAX && prev_blk == Some(b);
        prev_blk = Some(b);
        go = align(go, if adj { 16 } else { 64 });
        let mut vs = Vec::new();
        for v in &m.vbs {
            go = align(go, 16);
            vs.push(go);
            go += v.stride as usize * v.count as usize;
        }
        go = align(go, 16);
        let io = go;
        go += m.nidx as usize * 2;
        out.push(Some(GpuModel { vb_offs: vs, ib_off: io }));
    }
    (out, go)
}

fn read_vertex(g: &[u8], at: usize, vb: &VbHdr) -> Result<Sr2Vertex> {
    need(g, at, vb.stride as usize)?;
    let mut v = Sr2Vertex { pos: [f32_at(g, at)?, f32_at(g, at + 4)?, f32_at(g, at + 8)?], ..Default::default() };
    if vb.n2 >= 2 {
        let n = |k: usize| (g[at + 12 + k] as f32 - 127.5) / 127.5;
        v.normal = [n(0), n(1), n(2)];
    }
    let uvo = at + 12 + 2 * vb.n2 as usize;
    let uv = |k: usize| -> [f32; 2] {
        let b = uvo + 4 * k;
        [i16::from_le_bytes([g[b], g[b + 1]]) as f32 / 1024.0, i16::from_le_bytes([g[b + 2], g[b + 3]]) as f32 / 1024.0]
    };
    if vb.nuv >= 1 {
        v.uv = uv(0);
    }
    if vb.nuv >= 2 {
        v.uv1 = uv(1);
    }
    if vb.nuv >= 3 {
        v.uv2 = uv(2); // car73
    }
    Ok(v)
}

/// Strip -> list (degenerate joins skipped, odd triangles flipped; parity counted from the
/// start of the model's index buffer as in asm.py).
fn strip_to_list(ix: &[u16], start: usize, base: u32, out: &mut Vec<u32>) {
    for k in 0..ix.len().saturating_sub(2) {
        let (mut a, mut b, c) = (ix[k], ix[k + 1], ix[k + 2]);
        if a == b || b == c || a == c {
            continue;
        }
        if (start + k) & 1 == 1 {
            std::mem::swap(&mut a, &mut b);
        }
        out.extend([a as u32 + base, b as u32 + base, c as u32 + base]);
    }
}

/// Decode one render model into an Sr2Lod using the submesh records of its LOD header.
pub(crate) fn decode_lod(g: &[u8], m: &ModelHdr, gm: &GpuModel, subs: &[RawSub]) -> Result<Sr2Lod> {
    let mut lod = Sr2Lod::default();
    let mut bases = Vec::new();
    for (vb, &vo) in m.vbs.iter().zip(&gm.vb_offs) {
        bases.push(lod.vertices.len() as u32);
        need(g, vo, vb.stride as usize * vb.count as usize)?;
        for k in 0..vb.count as usize {
            lod.vertices.push(read_vertex(g, vo + k * vb.stride as usize, vb)?);
        }
    }
    need(g, gm.ib_off, m.nidx as usize * 2)?;
    let ix: Vec<u16> = (0..m.nidx as usize).map(|k| u16::from_le_bytes([g[gm.ib_off + 2 * k], g[gm.ib_off + 2 * k + 1]])).collect();
    for s in subs {
        let a = s.first_index as usize;
        let e = a + s.count as usize;
        if e > ix.len() {
            return Err(bad(format!("submesh index range {a}..{e} > {}", ix.len())));
        }
        let base = *bases.get(s.vb as usize).ok_or_else(|| bad(format!("submesh vb {} of {}", s.vb, bases.len())))?;
        let first = lod.indices.len() as u32;
        strip_to_list(&ix[a..e], a, base, &mut lod.indices);
        lod.submeshes.push(Sr2Submesh { first_index: first, index_count: lod.indices.len() as u32 - first, material: s.material });
    }
    let nv = lod.vertices.len() as u32;
    if let Some(&mx) = lod.indices.iter().max() {
        if mx >= nv {
            return Err(bad(format!("index {mx} >= {nv} vertices")));
        }
    }
    Ok(lod)
}

/// sr2veh42: pair LOD headers (+ their submesh ranges) with model headers. Two layouts exist in
/// retail: header k <-> model k (cars: buggy01 render/phys interleaved in both lists), and
/// render headers (flag 0x10) <-> render models in order, phys headers <-> phys models
/// (externalized_components.vcomp_pc: headers r,r,r,p,p,p but models r,p,r,p,r,p).
/// VERIFIED by index sums: the layout whose render submesh index counts add up to each
/// render model's index count wins (order first). Returns (header k, model index, sub range).
pub(crate) fn pair_lods(rb: &RawBlock, ms: &[ModelHdr]) -> Vec<(usize, usize, (usize, usize))> {
    let mut ranges = Vec::new();
    let mut j = 0usize;
    for &(_, n) in &rb.lod_hdrs {
        ranges.push((j, j + n as usize));
        j += n as usize;
    }
    let sum = |r: (usize, usize)| rb.subs[r.0..r.1].iter().map(|s| s.count as u32).sum::<u32>();
    let ordered: Vec<usize> = rb.models.clone();
    let render: Vec<usize> = rb.models.iter().copied().filter(|&m| ms[m].kind == 0).collect();
    let phys: Vec<usize> = rb.models.iter().copied().filter(|&m| ms[m].kind != 0).collect();
    let (mut ri, mut pi) = (0, 0);
    let mut by_flag = Vec::new();
    for &(f, _) in &rb.lod_hdrs {
        let m = if f & 0x10 != 0 {
            ri += 1;
            render.get(ri - 1)
        } else {
            pi += 1;
            phys.get(pi - 1)
        };
        by_flag.push(m.copied().unwrap_or(usize::MAX));
    }
    let ok = |map: &Vec<usize>| map.iter().zip(&ranges).all(|(&m, &r)| m != usize::MAX && (ms[m].kind != 0 || sum(r) == ms[m].nidx));
    let map = if ok(&ordered) || !ok(&by_flag) { ordered } else { by_flag };
    map.into_iter().zip(ranges).enumerate().filter(|(_, (m, _))| *m != usize::MAX).map(|(k, (m, r))| (k, m, r)).collect()
}

/// Decode all resolvable blocks of a CPU/GPU pair. Returns (blocks, bad block count, gpu end).
pub(crate) fn decode_blocks(d: &[u8], g: &[u8]) -> Result<(Vec<Sr2MeshBlock>, usize, usize)> {
    let ms = scan_models(d);
    let (raw, badn) = scan_blocks(d, &ms);
    let (gpu, gend) = tile_gpu(&ms, &raw);
    if gend > g.len() {
        return Err(bad(format!("gpu tiling ends at {gend:#x} > {:#x}", g.len())));
    }
    let mut out = Vec::new();
    for rb in &raw {
        let mut blk = Sr2MeshBlock { offset: rb.off, ..Default::default() };
        for k in 0..4 {
            blk.sphere[k] = f32_at(d, rb.off + 0x14 + 4 * k)?;
        }
        let np = u16_at(d, rb.off + 0x0e)? as usize;
        for i in 0..np {
            let p = rb.off + 0x50 + 0x60 * i;
            need(d, p, 0x60)?;
            let name: String = d[p..p + 0x40].iter().take_while(|&&b| b != 0).map(|&b| b as char).collect();
            blk.points.push(Sr2VehPoint {
                name,
                pos: [f32_at(d, p + 0x44)?, f32_at(d, p + 0x48)?, f32_at(d, p + 0x4c)?],
                quat: [f32_at(d, p + 0x50)?, f32_at(d, p + 0x54)?, f32_at(d, p + 0x58)?, f32_at(d, p + 0x5c)?],
            });
        }
        for (k, mi, (a, e)) in pair_lods(rb, &ms) {
            let subs = &rb.subs[a..e];
            if let Some(gm) = &gpu[mi] {
                blk.lods.push(decode_lod(g, &ms[mi], gm, subs).map_err(|e| bad(format!("block {:#x} lod {k}: {e}", rb.off)))?);
            }
        }
        out.push(blk);
    }
    Ok((out, badn, gend))
}

// ---------------------------------------------------------------- vehicle

/// Parse a vehicle from its `.car_pc` (CPU) and `.g_car_pc` (GPU) bytes.
pub fn parse_sr2_vehicle(name: &str, cpu: &[u8], gpu: &[u8]) -> Result<Sr2Vehicle> {
    let d = cpu;
    let (blocks, badn, gend) = decode_blocks(d, gpu)?;
    if badn > 0 {
        return Err(bad(format!("{name}: {badn} mesh blocks did not resolve")));
    }
    let blk_of = |off: u32| blocks.iter().position(|b| b.offset == off as usize);
    // textures + materials
    let ntex = u32_at(d, 0x24)? as usize;
    let ttab = u32_at(d, 0x28)? as usize;
    let mut textures = Vec::with_capacity(ntex);
    for i in 0..ntex {
        textures.push(cstr(d, u32_at(d, ttab + 4 * i)? as usize)?);
    }
    let moff = u32_at(d, 0x30)? as usize;
    let nmat = u32_at(d, moff)? as usize;
    if nmat > 4096 {
        return Err(bad(format!("{name}: {nmat} materials")));
    }
    let full = crate::sr2_material::parse_car_pc_materials(d).ok();
    let mut materials = Vec::with_capacity(nmat);
    for i in 0..nmat {
        let r = moff + 0x24 + 24 * i;
        materials.push(Sr2VehMaterial {
            shader_hash: u32_at(d, r)?,
            name_hash: u32_at(d, r + 4)?,
            flags: u32_at(d, r + 8)?,
            full: full.as_ref().and_then(|f| f.block.materials.get(i).cloned()),
        });
    }
    // parts
    let np = u32_at(d, 0x120)? as usize;
    if np > 1024 {
        return Err(bad(format!("{name}: {np} parts")));
    }
    let mut parts = Vec::with_capacity(np);
    for i in 0..np {
        let r = 0x124 + 584 * i;
        need(d, r, 584)?;
        let mut rot = [0.0; 9];
        // sr2veh42: the file stores the 3x3 column-major (rows = basis vectors); `rot` is kept
        // row-major as applied R*v. VERIFIED: bike_chopper01 raked fork + front wheel only land
        // in front with this (asm.py's R*v on the raw values put it under the engine).
        for (k, x) in rot.iter_mut().enumerate() {
            *x = f32_at(d, r + 0x18 + 4 * ((k % 3) * 3 + k / 3))?;
        }
        let bo = u32_at(d, r + 0x48)?;
        let block = if bo == 0xffff_ffff { None } else { Some(blk_of(bo).ok_or_else(|| bad(format!("{name}: part {i} block {bo:#x} not found")))?) };
        parts.push(Sr2VehPart {
            name: cstr(d, u32_at(d, r)? as usize)?,
            kind: u32_at(d, r + 4)?,
            flags: u32_at(d, r + 8)?,
            parent: u32_at(d, r + 0xc)? as i32,
            rot,
            pos: [f32_at(d, r + 0x3c)?, f32_at(d, r + 0x40)?, f32_at(d, r + 0x44)?],
            block,
            vids: {
                let (c, o) = (u32_at(d, r + 0x78)? as usize, u32_at(d, r + 0x7c)? as usize);
                if c == 0 || c > 64 { Vec::new() } else { (0..c).map(|k| u32_at(d, o + 4 * k)).collect::<Result<Vec<_>>>()? }
            },
        });
    }
    let body_off = u32_at(d, 0x3c)?;
    let body = blk_of(body_off).ok_or_else(|| bad(format!("{name}: body block {body_off:#x} not found")))?;
    let lod_body = u32_at(d, 0x9c).ok().and_then(blk_of).filter(|&b| b != body);
    let mut v = Sr2Vehicle { name: name.to_string(), textures, materials, parts, points: blocks[body].points.clone(), blocks, body, lod_body, wheels: Vec::new(), gpu_end: gend, gpu_tail: u32_at(d, 0x88).unwrap_or(0xffff_ffff), default_vids: None };
    for i in 0..v.parts.len() {
        let n = &v.parts[i].name;
        let is_anchor = n.len() >= 10 && n[..9].eq_ignore_ascii_case("PD_wheel_") && !n.ends_with(|c: char| c.is_ascii_digit());
        // bikes: the wheel part carries its own mesh; kind 2 front / 3 rear (Wheel_Front, wheel_F,
        // Wheel_rear, wheel_B ... VERIFIED all 9 retail bikes). // sr2veh42
        let p0 = &v.parts[i];
        let is_bike_wheel = !is_anchor && p0.block.is_some() && (p0.kind == 2 || p0.kind == 3) && n.to_ascii_lowercase().contains("wheel");
        if is_anchor || is_bike_wheel {
            let (rot, pos) = v.part_world(i);
            let p = &v.parts[i];
            let front = p.kind == 2;
            // wheel spins about x: radius = half the larger of the y/z extents of LOD0
            let radius = p
                .block
                .and_then(|b| v.blocks[b].lods.first())
                .and_then(|l| l.bbox())
                .map(|(lo, hi)| 0.5 * (hi[1] - lo[1]).max(hi[2] - lo[2]))
                .unwrap_or(0.0);
            v.wheels.push(Sr2Wheel { name: n.clone(), pos, part: i, rot, front, radius });
        }
    }
    Ok(v)
}

pub(crate) fn install() -> Option<&'static Sr2Install> { // sr2veh42: shared with sr2_vcomp
    static I: OnceLock<Option<Sr2Install>> = OnceLock::new();
    I.get_or_init(Sr2Install::find_default).as_ref()
}

/// Names (without extension) of every `.car_pc` in the install (130 on retail), sorted.
pub fn list_sr2_vehicles() -> Result<Vec<String>> {
    let inst = install().ok_or_else(|| bad("SR2 install not found"))?;
    let mut v: Vec<String> = inst
        .vpps
        .iter()
        .flat_map(|p| p.entries.iter())
        .filter_map(|e| e.name.to_ascii_lowercase().strip_suffix(".car_pc").map(str::to_string))
        .collect();
    v.sort();
    v.dedup();
    Ok(v)
}

/// Load `<name>.car_pc` + `<name>.g_car_pc` from the install (patch archives win).
pub fn load_sr2_vehicle(name: &str) -> Result<Sr2Vehicle> {
    let inst = install().ok_or_else(|| bad("SR2 install not found"))?;
    load_sr2_vehicle_from(inst, name)
}

pub fn load_sr2_vehicle_from(inst: &Sr2Install, name: &str) -> Result<Sr2Vehicle> {
    let name = name.trim_end_matches(".car_pc");
    let cpu = inst.read(&format!("{name}.car_pc")).ok_or_else(|| bad(format!("{name}.car_pc not found")))?;
    let gpu = inst.read(&format!("{name}.g_car_pc")).ok_or_else(|| bad(format!("{name}.g_car_pc not found")))?;
    let mut v = parse_sr2_vehicle(name, &cpu, &gpu)?;
    if let Ok(x) = inst.xtbl(&format!("{name}_cust")) {
        v.default_vids = Some(default_vids_from_cust(&x));
    }
    Ok(v)
}

/// Stock VIDs from a <car>_cust.xtbl: 0 + VID_list of the first Component of each Slot. // sr2veh42
pub fn default_vids_from_cust(x: &crate::sr2_tables::Xtbl) -> Vec<u32> {
    use crate::sr2_tables::XElem;
    fn slots<'a>(e: &'a XElem, out: &mut Vec<&'a XElem>) {
        if e.name == "Slot" {
            out.push(e);
        }
        for c in &e.children {
            slots(c, out);
        }
    }
    let mut ss = Vec::new();
    slots(&x.root, &mut ss);
    let mut v = vec![0u32];
    for s in ss {
        let Some(first) = s.child("Components").and_then(|c| c.children.iter().find(|c| c.name == "Component")) else { continue };
        first.walk(&mut |e, _| {
            if e.name == "VID_list" {
                v.extend(e.text().split(',').filter_map(|t| t.trim().parse::<u32>().ok()));
            }
        });
    }
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strip_list_basic() {
        let mut o = Vec::new();
        strip_to_list(&[0, 1, 2, 3, 3, 4, 4, 5, 6], 0, 0, &mut o);
        assert_eq!(&o[..6], &[0, 1, 2, 2, 1, 3]);
    }
    #[test]
    fn align_ok() {
        assert_eq!(align(65, 64), 128);
        assert_eq!(align(64, 16), 64);
    }
}

/// Debug text of the raw layout (model headers, blocks, GPU placement). // sr2veh42
#[doc(hidden)]
pub fn debug_layout(cpu: &[u8]) -> String {
    use std::fmt::Write as _;
    let ms = scan_models(cpu);
    let (raw, badn) = scan_blocks(cpu, &ms);
    let (gpu, gend) = tile_gpu(&ms, &raw);
    let mut s = format!("models {} blocks {} bad {} gend {:#x} hdr88 {:#x}\n", ms.len(), raw.len(), badn, gend, u32_at(cpu, 0x88).unwrap_or(0));
    for (i, m) in ms.iter().enumerate() {
        let g = gpu[i].as_ref().map(|g| format!("vb {:x?} ib {:#x}", g.vb_offs, g.ib_off)).unwrap_or_default();
        let _ = writeln!(s, "M{i} off {:#x} kind {} nidx {} vbs {:?} {g}", m.off, m.kind, m.nidx, m.vbs.iter().map(|v| (v.n2, v.nuv, v.stride, v.count)).collect::<Vec<_>>());
    }
    for b in &raw {
        let _ = writeln!(s, "B {:#x} lods {:?} models {:?}", b.off, b.lod_hdrs, b.models);
        for r in &b.subs {
            let _ = writeln!(s, "   sub vb {} fi {} fv {} n {} mat {}", r.vb, r.first_index, r.first_vertex, r.count, r.material);
        }
    }
    s
}
