// SPDX-License-Identifier: Apache-2.0
//! Exact reader for version-28 character meshes (`.cmesh_xbox2`), following the
//! game loader's cursor walk instead of scanning for records.
//!
//! Layout (big-endian; every step verified by reaching the exact end of file on
//! 1086/1086 `.cmesh_xbox2` in cmesh_stream + misc2, see tests/real_data.rs):
//! - 0x38-byte header: magic 0x424BD00D, u16 version 28, s16 texture count at 0x0C,
//!   s16 count of 96-byte records at 0x0E, bounding sphere 0x14..0x24, s16 bone-hash
//!   count at 0x24, u32 mesh type at 0x2C (0, 1 = skinned, 2).
//! - align 16, texture_count runtime u32 slots, align 16, one NUL, texture names.
//! - [align 16, n x 96-byte records], [align 16, bone_count x u32 bone-name hashes].
//! - Material block (align 16): u16 material count, u16 secondary count, 8 runtime
//!   bytes; align 16; 56-byte material records (shader hash, material id = lowercase
//!   CRC-32 of the material name, u16 count of 6-byte records, u16 texture count,
//!   s16 at 0x14 count of 8-byte records, u16 pairs at 0x1C / 0x28: count of 24-byte
//!   constant records + count of u16 entries); then per material: texture refs
//!   (12 bytes: param hash, u32 texture index, u16 slot, u16 0), 8-byte records,
//!   two constant blocks (24 bytes: param hash, u16 index, u16 0, f32 x4) each
//!   followed by u16 entries, and 6-byte records. Secondary entries: 16 bytes each,
//!   then u16(entry+8) x 4 bytes.
//! - Mesh object (align 4): 40/56/60 bytes for type 0/1/2. AABB min/max, s16
//!   submesh count at 0x1C, presence flag of a 12-byte per-submesh table at 0x24;
//!   type 1: presence flags at 0x28 (vertex-range table) and 0x2C (regions), u16
//!   region count per submesh at 0x30, u16 count of 16-byte variant records at 0x32.
//! - Submeshes (the levels of detail, most detailed first): 16-byte records (u16
//!   flags, bit 0x20 = no vertex buffer; u16 batch count), each followed by its
//!   8-byte batches (u32 first strip index, u16 index count, u16 material) and an
//!   88-byte buffer descriptor (u32 VB slot at +4, u32 IB slot at +8, u16 vertex
//!   count +0x0C, u16 index count +0x0E, u16 stride +0x10, u16 attribute dwords
//!   +0x12, u16 UV sets +0x14).
//! - Type 1 extras: 16-byte variant records (material id, param hash, ..., u16 count
//!   at +0x0A) each with count x 16 bytes (four f32: per-variant colours or texture
//!   choices); regions per submesh (align 64; 12 bytes: u32 region id = the VID of
//!   the variant tables, u16 item count at +8) with 8-byte items (u32 first index,
//!   u16 index count, u16 material). Items that repeat the same index range list the
//!   alternative materials of that range (verified: the names in the variant tables
//!   hash to exactly these material ids). Every batch is covered by some region.
//!   Region 0 is always drawn. Then the vertex-range table (8 bytes per submesh, u16
//!   count, then count x 8 bytes).
//! - align 4096; per submesh: [align 32, index strip], [align 32, vertices]; align
//!   4096 == end of file.

use sr_formats::bytes::ParseError;

pub const MAGIC: u32 = 0x424B_D00D;
/// Material constant holding the colour tint (clothing variants are grey textures
/// tinted by this).
pub const TINT_HASH: u32 = 0x03e0_b860;

type Result<T> = std::result::Result<T, ParseError>;

fn bad(msg: impl Into<String>) -> ParseError {
    ParseError::Invalid(msg.into())
}

struct Walk<'a> {
    d: &'a [u8],
    c: usize,
}

impl<'a> Walk<'a> {
    fn align(&mut self, n: usize) {
        self.c = self.c.div_ceil(n) * n;
    }
    fn take(&mut self, n: usize) -> Result<usize> {
        let at = self.c;
        let end = at.checked_add(n).ok_or_else(|| bad("cmesh: size overflow"))?;
        if end > self.d.len() {
            return Err(bad(format!("cmesh: block at {at:#x}+{n:#x} past end {:#x}", self.d.len())));
        }
        self.c = end;
        Ok(at)
    }
    fn u16(&self, at: usize) -> Result<u16> {
        self.d
            .get(at..at + 2)
            .map(|b| u16::from_be_bytes([b[0], b[1]]))
            .ok_or_else(|| bad("cmesh: truncated"))
    }
    fn s16(&self, at: usize) -> Result<i16> {
        self.u16(at).map(|v| v as i16)
    }
    fn u32(&self, at: usize) -> Result<u32> {
        self.d
            .get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| bad("cmesh: truncated"))
    }
    fn f32(&self, at: usize) -> Result<f32> {
        self.u32(at).map(f32::from_bits)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Material {
    pub shader: u32,
    /// Lowercase CRC-32 (`sr_hash::volition_crc`) of the material name.
    pub id: u32,
    /// (parameter hash, texture name index)
    pub textures: Vec<(u32, usize)>,
    /// (parameter hash, values)
    pub constants: Vec<(u32, [f32; 4])>,
}

impl Material {
    pub fn constant(&self, hash: u32) -> Option<[f32; 4]> {
        self.constants.iter().find(|(h, _)| *h == hash).map(|(_, v)| *v)
    }
    pub fn texture(&self, hash: u32) -> Option<usize> {
        self.textures.iter().find(|(h, _)| *h == hash).map(|(_, i)| *i)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Batch {
    pub first_index: u32,
    pub index_count: u32,
    pub material: u16,
}

#[derive(Clone, Debug)]
pub struct Region {
    /// Variant id (VID) used by the `<model>.xtbl` variant tables; 0 = always on.
    pub id: u32,
    pub unknown: u16,
    /// Draw ranges; equal (first, count) items are alternative materials.
    pub items: Vec<Batch>,
}

#[derive(Clone, Debug)]
pub struct Submesh {
    pub flags: u16,
    pub batches: Vec<Batch>,
    pub vertex_count: usize,
    pub index_count: usize,
    pub stride: usize,
    pub attributes: u16,
    pub uv_sets: u16,
    /// Absolute file offsets of the strip indices / vertices (None when absent).
    pub index_offset: Option<usize>,
    pub vertex_offset: Option<usize>,
    pub regions: Vec<Region>,
}

impl Submesh {
    /// Skinned layout: 12-byte position, u8x4 weights, u8x4 bones, normal, tangent.
    pub fn is_skinned(&self) -> bool {
        self.stride as isize - 4 * self.attributes as isize == 28
    }
}

/// Type-1 per-material variant table (colour / texture choices for random peds).
#[derive(Clone, Debug)]
pub struct VariantRecord {
    pub material_id: u32,
    pub param: u32,
    pub values: Vec<[f32; 4]>,
}

#[derive(Clone, Debug)]
pub struct CMesh {
    pub mesh_type: u32,
    pub center: [f32; 3],
    pub radius: f32,
    pub texture_names: Vec<String>,
    pub bone_hashes: Vec<u32>,
    pub materials: Vec<Material>,
    pub aabb: ([f32; 3], [f32; 3]),
    pub submeshes: Vec<Submesh>,
    pub variant_records: Vec<VariantRecord>,
    /// Offset where the loader's walk ended (== file length for every retail file).
    pub end: usize,
}

fn materials(w: &mut Walk) -> Result<Vec<Material>> {
    w.align(16);
    let h = w.take(12)?;
    let count = w.u16(h)? as usize;
    let secondary = w.u16(h + 2)? as usize;
    let mut out = Vec::with_capacity(count);
    if count > 0 {
        w.align(16);
        let records = w.take(count * 56)?;
        w.align(16);
        for i in 0..count {
            let m = records + 56 * i;
            let mut mat = Material { shader: w.u32(m)?, id: w.u32(m + 4)?, ..Default::default() };
            w.align(4);
            let n = w.u16(m + 10)? as usize;
            let t = w.take(n * 12)?;
            for k in 0..n {
                mat.textures.push((w.u32(t + 12 * k)?, w.u32(t + 12 * k + 4)? as usize));
            }
            w.align(4);
            w.take(w.s16(m + 20)?.max(0) as usize * 8)?;
            for off in [28, 40] {
                w.align(16);
                let n = w.u16(m + off)? as usize;
                let c = w.take(n * 24)?;
                for k in 0..n {
                    let r = c + 24 * k;
                    let v = [w.f32(r + 8)?, w.f32(r + 12)?, w.f32(r + 16)?, w.f32(r + 20)?];
                    mat.constants.push((w.u32(r)?, v));
                }
                w.align(16);
                w.take(w.u16(m + off + 2)? as usize * 2)?;
            }
            w.align(4);
            w.take(w.u16(m + 8)? as usize * 6)?;
            out.push(mat);
        }
    }
    if secondary > 0 {
        w.align(4);
        let e = w.take(secondary * 16)?;
        for i in 0..secondary {
            w.align(4);
            w.take(w.u16(e + 16 * i + 8)? as usize * 4)?;
        }
    }
    Ok(out)
}

fn batch_at(w: &Walk, at: usize) -> Result<Batch> {
    Ok(Batch { first_index: w.u32(at)?, index_count: w.u16(at + 4)? as u32, material: w.u16(at + 6)? })
}

pub fn parse(data: &[u8]) -> Result<CMesh> {
    match parse_with(data, false) {
        Ok(m) if m.end == data.len() => Ok(m),
        first => match parse_with(data, true) {
            Ok(m) if m.end == data.len() => Ok(m),
            _ => first,
        },
    }
}

/// `skip_aux_batches`: a few files (4 of 1086) declare one auxiliary batch per
/// submesh but store none (the shadow header follows the descriptor directly);
/// the walk is retried without them when the strict walk does not end at EOF.
fn parse_with(data: &[u8], skip_aux_batches: bool) -> Result<CMesh> {
    let mut w = Walk { d: data, c: 0 };
    if w.u32(0)? != MAGIC {
        return Err(bad("cmesh: bad magic"));
    }
    if w.u16(4)? != 28 {
        return Err(bad(format!("cmesh: version {} (want 28)", w.u16(4)?)));
    }
    let center = [w.f32(0x14)?, w.f32(0x18)?, w.f32(0x1c)?];
    let radius = w.f32(0x20)?;
    let texture_count = w.s16(0x0c)?.max(0) as usize;
    w.c = 0x38;
    w.align(16);
    w.take(4 * texture_count)?;
    w.align(16);
    w.take(1)?;
    let mut texture_names = Vec::with_capacity(texture_count);
    for _ in 0..texture_count {
        let rest = data.get(w.c..).ok_or_else(|| bad("cmesh: truncated names"))?;
        let len = rest.iter().position(|&b| b == 0).ok_or_else(|| bad("cmesh: unterminated name"))?;
        texture_names.push(String::from_utf8_lossy(&rest[..len]).into_owned());
        w.c += len + 1;
    }
    let rec96 = w.s16(0x0e)?;
    if rec96 > 0 {
        w.align(16);
        w.take(96 * rec96 as usize)?;
    }
    let bone_count = w.s16(0x24)?.max(0) as usize;
    let mut bone_hashes = Vec::with_capacity(bone_count);
    if bone_count > 0 {
        w.align(16);
        let b = w.take(4 * bone_count)?;
        for i in 0..bone_count {
            bone_hashes.push(w.u32(b + 4 * i)?);
        }
    }
    let materials = materials(&mut w)?;
    let mesh_type = w.u32(0x2c)?;
    let object_size = match mesh_type {
        0 => 40,
        1 => 56,
        2 => 60,
        t => return Err(bad(format!("cmesh: unknown mesh type {t}"))),
    };
    w.align(4);
    let mh = w.take(object_size)?;
    let aabb = (
        [w.f32(mh)?, w.f32(mh + 4)?, w.f32(mh + 8)?],
        [w.f32(mh + 12)?, w.f32(mh + 16)?, w.f32(mh + 20)?],
    );
    w.align(16);
    let count = w.s16(mh + 0x1c)?.max(0) as usize;
    let subs = w.take(16 * count)?;
    let has_aux = w.u32(mh + 0x24)? != 0;
    let mut aux = 0;
    if has_aux {
        w.align(16);
        aux = w.take(12 * count)?;
    }
    let mut submeshes = Vec::with_capacity(count);
    let mut descriptors = Vec::with_capacity(count);
    for j in 0..count {
        let sub = subs + 16 * j;
        let nb = w.u16(sub + 2)? as usize;
        let mut batches = Vec::with_capacity(nb);
        if nb > 0 {
            w.align(16);
            let b = w.take(nb * 8)?;
            for i in 0..nb {
                batches.push(batch_at(&w, b + 8 * i)?);
            }
        }
        w.align(16);
        let desc = w.take(88)?;
        descriptors.push(desc);
        if has_aux {
            let s12 = aux + 12 * j;
            let n = if skip_aux_batches { 0 } else { w.u16(s12 + 2)? as usize };
            if n > 0 {
                w.align(16);
                w.take(n * 8)?;
            }
            // Auxiliary (shadow) block.
            w.align(16);
            let h = w.take(16)?;
            if w.u32(h)? != 0 {
                w.align(32);
                w.take(w.u16(h + 8)? as usize * 2)?;
            }
            if w.u32(h + 4)? != 0 {
                w.align(32);
                w.take(w.u16(h + 10)? as usize * 2)?;
            }
        }
        submeshes.push(Submesh {
            flags: w.u16(sub)?,
            batches,
            vertex_count: w.u16(desc + 0x0c)? as usize,
            index_count: w.u16(desc + 0x0e)? as usize,
            stride: w.u16(desc + 0x10)? as usize,
            attributes: w.u16(desc + 0x12)?,
            uv_sets: w.u16(desc + 0x14)?,
            index_offset: None,
            vertex_offset: None,
            regions: Vec::new(),
        });
    }
    let mut variant_records = Vec::new();
    match mesh_type {
        1 => {
            w.align(16);
            let n = w.u16(mh + 0x32)? as usize;
            let t = w.take(16 * n)?;
            w.align(4);
            for i in 0..n {
                let r = t + 16 * i;
                let k = w.u16(r + 10)? as usize;
                let v = w.take(16 * k)?;
                let mut values = Vec::with_capacity(k);
                for q in 0..k {
                    let e = v + 16 * q;
                    values.push([w.f32(e)?, w.f32(e + 4)?, w.f32(e + 8)?, w.f32(e + 12)?]);
                }
                variant_records.push(VariantRecord { material_id: w.u32(r)?, param: w.u32(r + 4)?, values });
            }
            if w.u32(mh + 0x2c)? != 0 {
                w.align(16);
                w.take(4 * count)?;
                let per = w.u16(mh + 0x30)? as usize;
                for sub in submeshes.iter_mut() {
                    w.align(64);
                    let b = w.take(per * 12)?;
                    for i in 0..per {
                        let r = b + 12 * i;
                        let n = w.u16(r + 8)? as usize;
                        w.align(16);
                        let it = w.take(n * 8)?;
                        let mut items = Vec::with_capacity(n);
                        for q in 0..n {
                            items.push(batch_at(&w, it + 8 * q)?);
                        }
                        sub.regions.push(Region { id: w.u32(r)?, unknown: w.u16(r + 10)?, items });
                    }
                }
            }
            if w.u32(mh + 0x28)? != 0 {
                w.align(16);
                let t = w.take(8 * count)?;
                for j in 0..count {
                    w.align(16);
                    w.take(w.u16(t + 8 * j)? as usize * 8)?;
                }
            }
        }
        2 => {
            // Extra 8-byte table (object +0x38); layout as type 1's +0x28 table.
            if w.u32(mh + 0x38)? != 0 {
                w.align(16);
                let t = w.take(8 * count)?;
                for j in 0..count {
                    w.align(16);
                    w.take(w.u16(t + 8 * j)? as usize * 8)?;
                }
            }
        }
        _ => {}
    }
    w.align(4096);
    for (sub, &desc) in submeshes.iter_mut().zip(&descriptors) {
        if w.u32(desc + 8)? != 0 {
            w.align(32);
            sub.index_offset = Some(w.take(sub.index_count * 2)?);
        }
        if sub.flags & 0x20 == 0 && w.u32(desc + 4)? != 0 {
            w.align(32);
            sub.vertex_offset = Some(w.take(sub.vertex_count * sub.stride)?);
        }
    }
    w.align(4096);
    let end = w.c;
    Ok(CMesh {
        mesh_type,
        center,
        radius,
        texture_names,
        bone_hashes,
        materials,
        aabb,
        submeshes,
        variant_records,
        end,
    })
}

/// One decoded vertex in the file's (game, left-handed) space.
#[derive(Clone, Copy, Debug, Default)]
pub struct RawVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// look26: second attribute dword as a UV (when the vertex has >= 2 attribute dwords).
    /// VERIFIED: htop_ponytail / htop_shortclippered DSA textures are laid out on this set
    /// (it fills the texture's coverage shape exactly; the first set leaves the crown /
    /// nape on zero-coverage texels = the bald patches).
    pub uv2: [f32; 2],
    /// app143: third attribute dword = the tattoo (Decal_Map_2) UV of pc_body, 0..1 per body region (VERIFIED dump 13600).
    pub uv3: [f32; 2],
    pub weights: [u8; 4],
    pub bones: [u8; 4],
}

/// Signed 10:10:10 packed vector (components / 511).
pub fn unpack_normal(word: u32) -> [f32; 3] {
    let lane = |i: u32| {
        let v = ((word >> (10 * i)) & 0x3ff) as i32;
        let v = if v >= 512 { v - 1024 } else { v };
        v as f32 / 511.0
    };
    [lane(0), lane(1), lane(2)]
}

impl CMesh {
    /// Vertices of one submesh. Unskinned submeshes get weight 255 on bone 0.
    pub fn vertices(&self, data: &[u8], sub: usize) -> Result<Vec<RawVertex>> {
        let s = self.submeshes.get(sub).ok_or_else(|| bad("cmesh: no such submesh"))?;
        let base = s.vertex_offset.ok_or_else(|| bad("cmesh: submesh has no vertex buffer"))?;
        if base + s.vertex_count * s.stride > data.len() || s.stride < 24 {
            return Err(bad("cmesh: vertex buffer out of range"));
        }
        let w = Walk { d: data, c: 0 };
        let skinned = s.is_skinned();
        let fixed = if skinned { 20 } else { 12 };
        let uv_at = s.stride.saturating_sub(4 * s.attributes as usize);
        let mut out = Vec::with_capacity(s.vertex_count);
        for v in 0..s.vertex_count {
            let b = base + v * s.stride;
            let mut r = RawVertex {
                position: [w.f32(b)?, w.f32(b + 4)?, w.f32(b + 8)?],
                normal: unpack_normal(w.u32(b + fixed)?),
                ..Default::default()
            };
            if s.attributes > 0 && uv_at + 4 <= s.stride {
                r.uv = [w.s16(b + uv_at)? as f32 / 1024.0, w.s16(b + uv_at + 2)? as f32 / 1024.0];
                r.uv2 = r.uv;
            }
            if s.attributes > 1 && uv_at + 8 <= s.stride {
                r.uv2 = [w.s16(b + uv_at + 4)? as f32 / 1024.0, w.s16(b + uv_at + 6)? as f32 / 1024.0]; // look26
            }
            if s.attributes > 2 && uv_at + 12 <= s.stride {
                r.uv3 = [w.s16(b + uv_at + 8)? as f32 / 1024.0, w.s16(b + uv_at + 10)? as f32 / 1024.0]; // app143
            }
            if skinned {
                r.weights = [data[b + 12], data[b + 13], data[b + 14], data[b + 15]];
                r.bones = [data[b + 16], data[b + 17], data[b + 18], data[b + 19]];
            } else {
                r.weights = [255, 0, 0, 0];
            }
            out.push(r);
        }
        Ok(out)
    }

    /// The submesh's 16-bit strip indices.
    pub fn strip(&self, data: &[u8], sub: usize) -> Result<Vec<u16>> {
        let s = self.submeshes.get(sub).ok_or_else(|| bad("cmesh: no such submesh"))?;
        let base = s.index_offset.ok_or_else(|| bad("cmesh: submesh has no index buffer"))?;
        let w = Walk { d: data, c: 0 };
        (0..s.index_count).map(|i| w.u16(base + 2 * i)).collect()
    }
}

/// Converts the strip range `[first, first+count)` to a triangle list (game
/// winding: even triangles a,b,c; odd a,c,b; degenerate triangles dropped).
pub fn strip_to_list(strip: &[u16], first: usize, count: usize, out: &mut Vec<u32>) {
    let end = (first + count).min(strip.len());
    for p in first..end.saturating_sub(2) {
        let (a, b, c) = (strip[p] as u32, strip[p + 1] as u32, strip[p + 2] as u32);
        if a == b || b == c || a == c {
            continue;
        }
        if (p - first) % 2 == 0 {
            out.extend_from_slice(&[a, b, c]);
        } else {
            out.extend_from_slice(&[a, c, b]);
        }
    }
}
