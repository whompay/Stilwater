// SPDX-License-Identifier: Apache-2.0
//! World chunks (`.bbchunk_xbox2`, version 85): render geometry, materials, texture
//! names, object placement and the raw collision block.
//!
//! [`parse`] returns a [`Chunk`] whose meshes are already in WORLD space, as
//! indexed triangle lists, converted to the engine convention:
//!
//! * right-handed, Y up: the game's left-handed X is mirrored (`x_out = -x_game`),
//!   like `sr_formats::mesh`;
//! * front faces wind counter-clockwise when seen from the side the normal points
//!   to (wgpu `FrontFace::Ccw`);
//! * UVs as stored (`i16 / 1024`), V not flipped: v = 0 is the top row of the
//!   texture, which is what wgpu/D3D sampling expects for PEG data.
//!
//! Layout facts (see `docs/sr-chunk.md` for the full table):
//! * VERIFIED: section walk (front + tail to EOF on every stock chunk), VB
//!   descriptor (+12 vertex count, +14 index count, +16 stride, +18 UV-set count),
//!   vertex = float3 position + packed normal (10:10:10 signed, x lowest, /511) +
//!   packed tangent + `uv_sets` x (i16 u, i16 v) / 1024; stride 12 = position only.
//!   Index buffers are u16 triangle strips with degenerate joins; triangle i of a
//!   batch is front-facing in game space when cross(v1-v0, v2-v0) agrees with the
//!   vertex normals for even i (swapped for odd i).
//! * VERIFIED: mesh = one submesh -> VB index (+8) and 8-byte batches (+0 first
//!   index, +4 index count, +6 material index). Material texture refs are 12 B
//!   (+0 slot hash, +4 string-table index); slot hash 0x69B48F91 is the base map.
//! * VERIFIED: instance (112 B): +4 position, +16 3x3 rotation as ROW vectors
//!   (world = v * M + pos), +104 mesh entry index (0-based), +108 flags.
//! * GUESSED: meaning of instance flags and of the static-record fields beyond
//!   the bounding box, instance index and name.

pub mod layout;
pub mod obj;
pub mod tail;
pub mod lights; // night38: retail level lights + glares
pub mod movers; // mover185: mesh movers (scripted moving objects)

use layout::{Layout, VbLayout};
use sr_formats::bytes::Reader;
use thiserror::Error;

pub use sr_formats::bytes::ParseError;

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Parse(#[from] ParseError),
}

/// Material texture slot hash of the diffuse/base colour map.
pub const SLOT_BASE: u32 = 0x69B4_8F91;
/// Material texture slot hash of the normal map.
pub const SLOT_NORMAL: u32 = 0x2808_EB90;
/// Material texture slot hash of the specular map (`*_sp.tga`).
pub const SLOT_SPECULAR: u32 = 0xE848_C9CA;
/// Decal/shadow layer slots of shader 0xDDC71DCA (see docs/sr-chunk.md for the UV set
/// each one uses).
pub const SLOT_DECAL1: u32 = 0xC596_A112;
pub const SLOT_DECAL2: u32 = 0x5C9F_F0A8;

/// `SubMesh::flags`: the source vertex buffer has no normals/UVs (stride 12).
pub const SUBMESH_POSITION_ONLY: u32 = 1;
/// `SubMesh::flags`: the diffuse texture name suggests alpha (cut-out/blend).
/// A heuristic; the texture's own alpha (DXT3/5, DXT1 punch-through) is better.
pub const SUBMESH_ALPHA_HINT: u32 = 2;
/// `SubMesh::flags`: water surface (shader 0xF49170DF, only normal maps, no diffuse).
pub const SUBMESH_WATER: u32 = 4;
/// `SubMesh::flags`: material uses `norender.tga` (invisible helper geometry).
pub const SUBMESH_NORENDER: u32 = 8;

/// `SubMesh::flags`: shader 0x3A094298, a single colour texture in slot 0xCDB57279.
/// MEASURED over every `sr_chunk*` (examples/chunk_fx_dump.rs): NOT a glow shader.
/// Its users are ordinary props (gun-shop guns, breaker boxes, park rails with
/// `streetlamp01.tga`), the low-detail building atlases of the `_al` chunks
/// (`*_al01.tga`), and helper volumes: `flat-green.tga` = 250 m tall vertical walls
/// (y -50..200) along the outer edge of the city (map boundary, 0% horizontal),
/// `proxy01*`, `map_*` and `mb_green01` (377 m walls / 100 m squares at y -102).
pub const SUBMESH_FX: u32 = 16;

/// `SubMesh::flags`: invisible helper volume by texture name (RULE, not a decoded
/// flag): `flat-green*` (FX-shader boundary walls -50..200 m high and
/// sr_alwaysload01 region ribbons up to 1.5 km long; the map boundary), `proxy01*` (black 8x8
/// stand-ins, incl. 1085 m tall walls in sr_chunk07b/09/10 that showed as panels in
/// the sky) and FX-shader `map_*` (265 m tall map overlays in sr_chunk39/40). None
/// of these is a small, visible prop; FX-shader `mb_green*` likewise (walls 377 m
/// tall, flat squares 100 m below the street). Skipped by [`Chunk::merged`].
pub const SUBMESH_HELPER: u32 = 32;

/// `SubMesh::flags`: the source vertices carry UV set 1 ([`ChunkMesh::uvs1`] is real data).
pub const SUBMESH_UV1: u32 = 64;
/// `SubMesh::flags`: the source vertices carry UV set 2 ([`ChunkMesh::uvs2`]).
pub const SUBMESH_UV2: u32 = 128;

/// Shader hash of the single-texture material (see [`SUBMESH_FX`]; not a glow shader).
pub const SHADER_FX: u32 = 0x3A09_4298;
/// Shader hash of the water material.
pub const SHADER_WATER: u32 = 0xF491_70DF;

#[derive(Clone, Debug, Default)]
pub struct SubMesh {
    pub first_index: u32,
    pub index_count: u32,
    /// Diffuse texture: index into [`Chunk::textures`].
    pub texture: Option<usize>,
    /// Index into [`Chunk::materials`].
    pub material: usize,
    pub flags: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ChunkMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Second UV set (vertex +24, strides >= 28), zero-filled when absent. Used by
    /// the decal/shadow layers (slots [`SLOT_DECAL1`] / [`SLOT_DECAL2`]) and blend masks.
    pub uvs1: Vec<[f32; 2]>,
    /// Third UV set (vertex +28, strides >= 32), zero-filled when absent.
    pub uvs2: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub submeshes: Vec<SubMesh>,
    /// Source instance (index into [`Chunk::instances`]); `usize::MAX` for merged meshes.
    pub instance: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Material {
    /// +0 shader hash (e.g. 0xDDC71DCA base+decal+normal+spec, 0x100742AD base+normal+spec).
    pub shader: u32,
    /// +4 name hash.
    pub name_hash: u32,
    /// (slot hash, index into [`Chunk::textures`]) per texture reference.
    pub textures: Vec<(u32, usize)>,
    /// Diffuse texture: slot [`SLOT_BASE`], else the first colour (`.tga`) reference.
    pub diffuse: Option<usize>,
    /// world2: shader constants as (`volition_crc(parameter name)`, vec4),
    /// e.g. the water material's `TilingU` = 0x65AA1696.
    pub consts: Vec<(u32, [f32; 4])>,
}

/// A placed mesh. Transform is given in GAME space (left-handed); use
/// [`Instance::world_matrix`] for the engine convention.
#[derive(Clone, Debug)]
pub struct Instance {
    pub mesh: usize,
    pub position: [f32; 3],
    /// Row vectors: world = v * rotation + position (game space).
    pub rotation: [[f32; 3]; 3],
    pub flags: u32,
}

impl Instance {
    /// Column-major 4x4 matrix mapping engine-space mesh-local positions to
    /// engine-space world positions (X mirrored on both sides).
    pub fn world_matrix(&self) -> [[f32; 4]; 4] {
        let s = [-1.0f32, 1.0, 1.0];
        let m = &self.rotation;
        let mut out = [[0.0; 4]; 4];
        // out[col][row]: world_row = sum_col local_col * m[col][row] (row vectors).
        for c in 0..3 {
            for rr in 0..3 {
                out[c][rr] = s[c] * m[c][rr] * s[rr];
            }
        }
        out[3] = [-self.position[0], self.position[1], self.position[2], 1.0];
        out
    }
}

/// A static object record (80 B + inline name).
#[derive(Clone, Debug)]
pub struct StaticObject {
    pub name: String,
    /// World AABB in ENGINE space (X mirrored).
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// +32 flags (raw).
    pub flags: u32,
    /// +60 instance index, if any.
    pub instance: Option<usize>,
    /// world119: +64 = byte offset into the chunk's level-object type-name blob (u32 size + NUL names,
    /// 2-byte aligned, after the static names: "Default", "Streetlight", "Barrel Flammable"...) = the retail
    /// level_objects.xtbl row. None when the chunk has no blob or the offset is out of range. VERIFIED sr_chunk02/03.
    pub lo_type: Option<String>,
}

/// Mesh-local geometry of one mesh entry, still in game space.
#[derive(Clone, Debug, Default)]
pub struct LocalMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// UV sets 1 and 2 (zero-filled when the VB has fewer sets).
    pub uvs1: Vec<[f32; 2]>,
    pub uvs2: Vec<[f32; 2]>,
    /// Number of UV sets of the source VB (largest over the mesh's submeshes).
    pub uv_sets: u16,
    /// Triangle list, front faces CCW around the normal in game space.
    pub indices: Vec<u32>,
    /// (first index, index count, material) into `indices`.
    pub batches: Vec<(u32, u32, usize)>,
    pub position_only: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Chunk {
    /// Header name with the extension stripped (e.g. "sr_chunk02").
    pub name: String,
    /// The chunk's string table: texture file names (`.tga` colour, `.tgn` normal).
    pub textures: Vec<String>,
    pub materials: Vec<Material>,
    /// World-space meshes in engine convention, one per instance that has geometry.
    pub meshes: Vec<ChunkMesh>,
    pub instances: Vec<Instance>,
    pub objects: Vec<StaticObject>,
    /// Chunk AABB in engine space.
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// Byte range of the collision blob (Havok MOPP blocks) in the file.
    pub collision: std::ops::Range<usize>,
}

impl Chunk {
    /// Texture name as stored in the chunk's `.peg_xbox2` (PEG entries keep the
    /// `.tga` name, so this is the same string; provided for clarity).
    pub fn texture_name(&self, index: usize) -> Option<&str> {
        self.textures.get(index).map(String::as_str)
    }

    /// All visible world meshes merged into one, one submesh per (material, flags).
    /// Skips position-only buffers ([`SUBMESH_POSITION_ONLY`]: no UVs, invisible
    /// helper geometry), [`SUBMESH_NORENDER`] and [`SUBMESH_HELPER`]; use
    /// [`Chunk::merged_all`] to keep them.
    pub fn merged(&self) -> ChunkMesh {
        self.merged_filtered(|s| s.flags & (SUBMESH_POSITION_ONLY | SUBMESH_NORENDER | SUBMESH_HELPER) == 0)
    }

    /// Like [`Chunk::merged`] but keeps every submesh.
    pub fn merged_all(&self) -> ChunkMesh {
        self.merged_filtered(|_| true)
    }

    fn merged_filtered(&self, keep: impl Fn(&SubMesh) -> bool) -> ChunkMesh {
        use std::collections::BTreeMap;
        let mut out = ChunkMesh { instance: usize::MAX, ..Default::default() };
        // One group per (material, flags): materials sharing a diffuse map can still
        // differ in decal layers, blend masks or shader.
        let mut groups: BTreeMap<(usize, u32), (Option<usize>, Vec<u32>)> = BTreeMap::new();
        for m in &self.meshes {
            if !m.submeshes.iter().any(&keep) {
                continue;
            }
            let base = out.positions.len() as u32;
            out.positions.extend_from_slice(&m.positions);
            out.normals.extend_from_slice(&m.normals);
            out.uvs.extend_from_slice(&m.uvs);
            out.uvs1.extend_from_slice(&m.uvs1);
            out.uvs2.extend_from_slice(&m.uvs2);
            for s in m.submeshes.iter().filter(|s| keep(s)) {
                let g = groups.entry((s.material, s.flags)).or_insert((s.texture, Vec::new()));
                let a = s.first_index as usize;
                g.1.extend(m.indices[a..a + s.index_count as usize].iter().map(|i| i + base));
            }
        }
        for ((material, flags), (texture, idx)) in groups {
            out.submeshes.push(SubMesh {
                first_index: out.indices.len() as u32,
                index_count: idx.len() as u32,
                texture,
                material,
                flags,
            });
            out.indices.extend(idx);
        }
        out.bounds_min = self.bounds_min;
        out.bounds_max = self.bounds_max;
        out
    }
}

/// Decode a signed 10:10:10 packed vector (x in the lowest bits).
fn unpack_101010(v: u32) -> [f32; 3] {
    let c = |shift: u32| {
        let raw = ((v >> shift) & 0x3FF) as i32;
        let s = if raw >= 512 { raw - 1024 } else { raw };
        (s as f32 / 511.0).clamp(-1.0, 1.0)
    };
    [c(0), c(10), c(20)]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 1e-12 { [a[0] / l, a[1] / l, a[2] / l] } else { [0.0, 1.0, 0.0] }
}

/// Decoded vertices of one VB (game space): positions, normals, UV sets 0..2.
#[derive(Clone, Default)]
struct VbData {
    pos: Vec<[f32; 3]>,
    nrm: Vec<[f32; 3]>,
    uv: [Vec<[f32; 2]>; 3],
    ib: Vec<u16>,
}

/// Decode the vertices of one VB (game space). Out-of-range data yields an error.
/// UV set k (k = 0..2) is at +20 + 4k when the stride holds it, else zero.
fn decode_vb(data: &[u8], vb: &VbLayout) -> Result<VbData, ParseError> {
    let r = Reader::new(data);
    let Some(off) = vb.vertex_offset else { return Ok(Default::default()) };
    let n = vb.vertex_count;
    let mut out = VbData {
        pos: Vec::with_capacity(n),
        nrm: Vec::with_capacity(n),
        uv: [Vec::with_capacity(n), Vec::with_capacity(n), Vec::with_capacity(n)],
        ib: Vec::new(),
    };
    let uv_at = |b: usize, k: usize| -> Result<[f32; 2], ParseError> {
        let o = b + 20 + 4 * k;
        if vb.stride >= 24 + 4 * k {
            Ok([r.peek_i16(o)? as f32 / 1024.0, r.peek_i16(o + 2)? as f32 / 1024.0])
        } else {
            Ok([0.0; 2])
        }
    };
    for i in 0..n {
        let b = off + i * vb.stride;
        out.pos.push([r.peek_f32(b)?, r.peek_f32(b + 4)?, r.peek_f32(b + 8)?]);
        if vb.stride >= 24 {
            out.nrm.push(unpack_101010(r.peek_u32(b + 12)?));
        } else {
            out.nrm.push([0.0; 3]);
        }
        for k in 0..3 {
            out.uv[k].push(uv_at(b, k)?);
        }
    }
    Ok(out)
}

/// Strip -> list for one batch, appending to `out`. Indices are VB-relative.
/// Triangles referencing a vertex beyond `nv` are dropped.
fn strip_to_list(strip: &[u16], nv: usize, out: &mut Vec<u32>) {
    for p in 0..strip.len().saturating_sub(2) {
        let (a, b, c) = (strip[p], strip[p + 1], strip[p + 2]);
        if a == b || b == c || a == c || a == 0xFFFF || b == 0xFFFF || c == 0xFFFF {
            continue;
        }
        if a as usize >= nv || b as usize >= nv || c as usize >= nv {
            continue;
        }
        if p % 2 == 0 {
            out.extend_from_slice(&[a as u32, b as u32, c as u32]);
        } else {
            out.extend_from_slice(&[a as u32, c as u32, b as u32]);
        }
    }
}

/// Mesh-local geometry for every mesh entry (game space, triangle lists compacted
/// to the vertices each mesh uses).
pub fn local_meshes(data: &[u8], l: &Layout) -> Result<Vec<LocalMesh>, ParseError> {
    let r = Reader::new(data);
    let mut cache: Vec<Option<VbData>> = vec![None; l.vbs.len()];
    let mut out = Vec::with_capacity(l.meshes.len());
    for m in &l.meshes {
        let mut lm = LocalMesh::default();
        let mut remap: std::collections::HashMap<u32, u32> = Default::default();
        for s in &m.submeshes {
            let vi = s.vb as usize;
            let Some(vb) = l.vbs.get(vi) else {
                return Err(ParseError::Invalid(format!("submesh VB index {vi} out of range")));
            };
            if cache[vi].is_none() {
                let mut d = decode_vb(data, vb)?;
                d.ib.reserve(vb.index_count);
                if let Some(io) = vb.index_offset {
                    for i in 0..vb.index_count {
                        d.ib.push(r.peek_u16(io + 2 * i)?);
                    }
                }
                cache[vi] = Some(d);
            }
            let Some(d) = cache[vi].as_ref() else { continue };
            let (p, n, ib) = (&d.pos, &d.nrm, &d.ib);
            lm.position_only = vb.stride < 24;
            lm.uv_sets = lm.uv_sets.max(vb.uv_sets);
            remap.clear();
            for &(first, count, mat) in &s.batches {
                let a = (first as usize).min(ib.len());
                let e = (a + count as usize).min(ib.len());
                let mut tri = Vec::new();
                strip_to_list(&ib[a..e], p.len(), &mut tri);
                let start = lm.indices.len() as u32;
                for v in tri {
                    let next = lm.positions.len() as u32;
                    let id = *remap.entry(v).or_insert_with(|| {
                        lm.positions.push(p[v as usize]);
                        lm.normals.push(n[v as usize]);
                        lm.uvs.push(d.uv[0][v as usize]);
                        lm.uvs1.push(d.uv[1][v as usize]);
                        lm.uvs2.push(d.uv[2][v as usize]);
                        next
                    });
                    lm.indices.push(id);
                }
                lm.batches.push((start, lm.indices.len() as u32 - start, mat as usize));
            }
        }
        if lm.position_only {
            fill_face_normals(&mut lm);
        }
        out.push(lm);
    }
    Ok(out)
}

fn fill_face_normals(lm: &mut LocalMesh) {
    let mut acc = vec![[0.0f32; 3]; lm.positions.len()];
    for t in lm.indices.chunks_exact(3) {
        let (a, b, c) = (lm.positions[t[0] as usize], lm.positions[t[1] as usize], lm.positions[t[2] as usize]);
        let f = cross(sub(b, a), sub(c, a));
        for &i in t {
            let s = &mut acc[i as usize];
            s[0] += f[0];
            s[1] += f[1];
            s[2] += f[2];
        }
    }
    lm.normals = acc.into_iter().map(normalize).collect();
}

fn alpha_hint(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("alpha")
        || n.contains("leaves")
        || n.contains("_lv.")
        || n.contains("foliage")
        || n.contains("chainlink")
        || n.contains("_fm.")
        || n.contains("barbwire")
        || n.contains("fence")
}

/// Helper-volume texture rule, see [`SUBMESH_HELPER`].
fn helper_texture(name: &str, shader: u32) -> bool {
    let n = name.to_ascii_lowercase();
    n.starts_with("flat-green")
        || n.starts_with("proxy01")
        || (shader == SHADER_FX && (n.starts_with("map_") || n.starts_with("mb_green")))
}

/// mat17: instance flag bits 0x80100 (set together) on proxy shells, see build_masked.
pub const INSTANCE_PROXY_SHELL: u32 = 0x8_0100;

/// mat17: env STILWATER_MAT17_SHELL=0 keeps proxy shells (A/B debug).
fn shell_skip_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MAT17_SHELL").map_or(true, |v| v != "0"))
}

/// s106: env STILWATER_SHEET106=0 keeps the church window rust sheets (A/B).
fn sheet106_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SHEET106").map_or(true, |v| v != "0"))
}

/// mat17: cutout fence textures that share [`INSTANCE_PROXY_SHELL`] flags but are real.
fn fence_texture(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("barbwire") || n.contains("chainlink") || n.contains("fence")
}

fn strip_ext(name: &str) -> String {
    match name.rfind('.') {
        Some(i) => name[..i].to_string(),
        None => name.to_string(),
    }
}

/// world12: render-instance flag bit 0x2000 marks proxy geometry that the game
/// does not draw in free roam: low-poly boxes and curtains (16-200 triangles,
/// up to 300 m tall) carrying whatever nearby material (freeway lanes, curb
/// paint, cliff rock, concrete), always without a static record and with 0x80000
/// set (0x82000 / 0x83000 / 0x82300 / 0x182100). Drawn, they hide the real
/// buildings behind "buildings with obviously wrong textures". 891 meshes,
/// 16.5k triangles over the stock city chunks (tests/tex_bindings.rs
/// flag80000_survey). VERIFIED by screenshots against the retail views
/// (docs/agent_notes/world12.md); the meaning of the bit itself is GUESSED.
pub const INSTANCE_PROXY: u32 = 0x2000;

/// world13: instance flag 0x10000 = shadow-proxy shells (`*_shd*` objects,
/// e.g. downtown `mod_dwnt05a_shd02`, all UVs 0, plus *Col / *Occluder* / norender
/// shells: 3497 instances city-wide, all flags 0x10001, shadow/col/occluder names (test
/// uv_survey flag10000_list). Meaning GUESSED from names + screenshots.
pub const INSTANCE_SHADOW_PROXY: u32 = 0x1_0000;

/// world12: instance flag bits whose instances are not baked by [`parse`] /
/// [`build`]: [`INSTANCE_PROXY`] unless env `SR_CHUNK_SKIP_INST_FLAGS` (hex
/// mask, read once; `0` = keep everything) says otherwise.
pub fn skip_instance_flags() -> u32 {
    static MASK: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *MASK.get_or_init(|| {
        std::env::var("SR_CHUNK_SKIP_INST_FLAGS")
            .ok()
            .and_then(|v| u32::from_str_radix(v.trim_start_matches("0x"), 16).ok())
            .unwrap_or(INSTANCE_PROXY | INSTANCE_SHADOW_PROXY) // world13: + shadow proxies
    })
}

/// Parse a chunk and bake every instance into world space (engine convention).
pub fn parse(data: &[u8]) -> Result<Chunk, Error> {
    let l = layout::walk(data)?;
    let locals = local_meshes(data, &l)?;
    build(data, &l, &locals)
}

pub fn build(data: &[u8], l: &Layout, locals: &[LocalMesh]) -> Result<Chunk, Error> {
    build_masked(data, l, locals, skip_instance_flags())
}

/// world12: like [`build`] with an explicit skip mask for instance flags (0 = every instance).
pub fn build_masked(data: &[u8], l: &Layout, locals: &[LocalMesh], skip: u32) -> Result<Chunk, Error> {
    let r = Reader::new(data);
    let ns = l.strings.len();
    let materials: Vec<Material> = l
        .materials
        .iter()
        .map(|m| {
            let textures: Vec<(u32, usize)> =
                m.textures.iter().filter(|t| (t.1 as usize) < ns).map(|&(s, i)| (s, i as usize)).collect();
            let is_colour = |i: usize| l.strings[i].to_ascii_lowercase().ends_with(".tga");
            let diffuse = textures
                .iter()
                .find(|t| t.0 == SLOT_BASE)
                .or_else(|| textures.iter().find(|t| is_colour(t.1)))
                .map(|t| t.1);
            Ok(Material {
                shader: r.peek_u32(m.at)?,
                name_hash: r.peek_u32(m.at + 4)?,
                textures,
                diffuse,
                consts: m
                    .consts
                    .iter()
                    .flat_map(|&(at, n)| (0..n).map(move |k| at + 24 * k))
                    .map(|a| {
                        let f = |j: usize| r.peek_f32(a + 8 + 4 * j);
                        Ok((r.peek_u32(a)?, [f(0)?, f(1)?, f(2)?, f(3)?]))
                    })
                    .collect::<Result<_, ParseError>>()?,
            })
        })
        .collect::<Result<_, ParseError>>()?;

    let mut instances = Vec::with_capacity(l.instance_count);
    for i in 0..l.instance_count {
        let a = l.instances_at + 112 * i;
        let f = |o: usize| r.peek_f32(a + o);
        instances.push(Instance {
            mesh: r.peek_u32(a + 104)? as usize,
            position: [f(4)?, f(8)?, f(12)?],
            rotation: [[f(16)?, f(20)?, f(24)?], [f(28)?, f(32)?, f(36)?], [f(40)?, f(44)?, f(48)?]],
            flags: r.peek_u32(a + 108)?,
        });
    }

    // mat17: instances referenced by a static object record (+60 instance index).
    let mut has_object = vec![false; instances.len()];
    for s in &l.static_records {
        if let Ok(i) = r.peek_i32(s.at + 60) {
            if i >= 0 && (i as usize) < has_object.len() {
                has_object[i as usize] = true;
            }
        }
    }
    let mut meshes = Vec::new();
    for (ii, inst) in instances.iter().enumerate() {
        if inst.flags & skip != 0 {
            continue; // world12
        }
        // mat17: 0x80100/0x80300 instances without an object record are proxy shells
        // (church: white RLDLQ_ceilingtile boxes 0.4 m outside the boarded windows,
        // sr_chunk02 inst 3705/3706/3709/3722; proxy01_*). Fence cutouts (barbwire /
        // chainlink) share the flags and are real -> kept. See tex16.md / mat17.md.
        let proxy_shell = shell_skip_on() && inst.flags & INSTANCE_PROXY_SHELL == INSTANCE_PROXY_SHELL && !has_object[ii];
        let Some(lm) = locals.get(inst.mesh) else { continue };
        if lm.indices.is_empty() {
            continue;
        }
        // s106 (SR1_ISSUES #2): two-sided rust sheets (rusty_metal-01_me / E05_MeRustBri_me, 12 tris,
        // flags 0x80000, no object record) stand 0..0.4 m in front of the church's stained-glass
        // windows and their nailed boards: from inside they read as black 14 x 4 m slabs. City census
        // (tests/church106b.rs): only 12 such instances, all church window openings. Retail hide
        // mechanism unknown (GUESSED: not drawn). STILWATER_SHEET106=0 = old.
        let rust_sheet = sheet106_on() && inst.flags == 0x8_0000 && !has_object[ii] && lm.indices.len() == 36 && {
            let names: Vec<String> = lm.batches.iter().filter(|b| b.1 > 0).map(|b| {
                materials.get(b.2).and_then(|m| m.diffuse).and_then(|t| l.strings.get(t)).map_or(String::new(), |n| n.to_ascii_lowercase())
            }).collect();
            names.iter().any(|n| n == "rusty_metal-01_me.tga")
                && names.iter().any(|n| n == "e05_merustbri_me.tga")
                && names.iter().all(|n| n == "rusty_metal-01_me.tga" || n == "e05_merustbri_me.tga")
        };
        let m = &inst.rotation;
        let xf = |v: [f32; 3]| {
            [
                v[0] * m[0][0] + v[1] * m[1][0] + v[2] * m[2][0],
                v[0] * m[0][1] + v[1] * m[1][1] + v[2] * m[2][1],
                v[0] * m[0][2] + v[1] * m[1][2] + v[2] * m[2][2],
            ]
        };
        // Determinant < 0 would flip winding a second time.
        let det = dot(m[0], cross(m[1], m[2]));
        let mut cm = ChunkMesh { instance: ii, ..Default::default() };
        let mut mn = [f32::MAX; 3];
        let mut mx = [f32::MIN; 3];
        for (p, n) in lm.positions.iter().zip(&lm.normals) {
            let w = xf(*p);
            let w = [-(w[0] + inst.position[0]), w[1] + inst.position[1], w[2] + inst.position[2]];
            for k in 0..3 {
                mn[k] = mn[k].min(w[k]);
                mx[k] = mx[k].max(w[k]);
            }
            cm.positions.push(w);
            let wn = normalize(xf(*n));
            cm.normals.push([-wn[0], wn[1], wn[2]]);
        }
        cm.uvs = lm.uvs.clone();
        cm.uvs1 = lm.uvs1.clone();
        cm.uvs2 = lm.uvs2.clone();
        // Mirroring X flips handedness: swap two indices so fronts stay CCW.
        let flip = det >= 0.0;
        cm.indices.reserve(lm.indices.len());
        for t in lm.indices.chunks_exact(3) {
            if flip {
                cm.indices.extend_from_slice(&[t[0], t[2], t[1]]);
            } else {
                cm.indices.extend_from_slice(t);
            }
        }
        for &(first, count, mat) in &lm.batches {
            if count == 0 {
                continue;
            }
            let texture = materials.get(mat).and_then(|m| m.diffuse);
            let mut flags = 0;
            if lm.position_only {
                flags |= SUBMESH_POSITION_ONLY;
            }
            if lm.uv_sets >= 2 {
                flags |= SUBMESH_UV1;
            }
            if lm.uv_sets >= 3 {
                flags |= SUBMESH_UV2;
            }
            if texture.is_some_and(|t| alpha_hint(&l.strings[t])) {
                flags |= SUBMESH_ALPHA_HINT;
            }
            if texture.is_some_and(|t| l.strings[t].to_ascii_lowercase().starts_with("norender")) {
                flags |= SUBMESH_NORENDER;
            }
            if materials.get(mat).is_some_and(|m| m.shader == SHADER_WATER) {
                flags |= SUBMESH_WATER;
            }
            if materials.get(mat).is_some_and(|m| m.shader == SHADER_FX) {
                flags |= SUBMESH_FX;
            }
            let shader = materials.get(mat).map_or(0, |m| m.shader);
            if texture.is_some_and(|t| helper_texture(&l.strings[t], shader)) {
                flags |= SUBMESH_HELPER;
            }
            if proxy_shell && !texture.is_some_and(|t| fence_texture(&l.strings[t])) {
                flags |= SUBMESH_HELPER; // mat17
            }
            if rust_sheet {
                flags |= SUBMESH_HELPER; // s106
            }
            cm.submeshes.push(SubMesh { first_index: first, index_count: count, texture, material: mat, flags });
        }
        cm.bounds_min = mn;
        cm.bounds_max = mx;
        meshes.push(cm);
    }

    let mut objects = Vec::with_capacity(l.static_records.len());
    // world119: level-object type-name blob ([u32 size]["Default\0"...]) after the static records' names.
    let lo_blob: Option<&[u8]> = l.static_records.last().and_then(|last| {
        let from = last.at + 80;
        let hay = data.get(from..)?;
        let k = hay.windows(8).position(|w| w == b"Default\0")?;
        let at = from + k;
        let sz = u32::from_be_bytes(data.get(at.checked_sub(4)?..at)?.try_into().ok()?) as usize;
        (8..65536).contains(&sz).then(|| data.get(at..at + sz)).flatten()
    });
    for s in &l.static_records {
        let f = |o: usize| r.peek_f32(s.at + o);
        let (a, b) = ([f(0)?, f(4)?, f(8)?], [f(16)?, f(20)?, f(24)?]);
        let inst = r.peek_i32(s.at + 60)?;
        objects.push(StaticObject {
            name: s.name.clone(),
            bounds_min: [-b[0], a[1], a[2]],
            bounds_max: [-a[0], b[1], b[2]],
            flags: r.peek_u32(s.at + 32)?,
            instance: (inst >= 0 && (inst as usize) < instances.len()).then_some(inst as usize),
            lo_type: lo_blob.and_then(|b| { // world119
                let o = r.peek_u32(s.at + 64).ok()? as usize;
                let t = b.get(o..)?;
                let e = t.iter().position(|&c| c == 0)?;
                std::str::from_utf8(&t[..e]).ok().filter(|x| !x.is_empty()).map(str::to_owned)
            }),
        });
    }

    let (bmin, bmax) = (l.bounds_min, l.bounds_max);
    Ok(Chunk {
        name: strip_ext(&l.header_name),
        textures: l.strings.clone(),
        materials,
        meshes,
        instances,
        objects,
        bounds_min: [-bmax[0], bmin[1], bmin[2]],
        bounds_max: [-bmin[0], bmax[1], bmax[2]],
        collision: l.collision.0..l.collision.0 + l.collision.1,
    })
}
