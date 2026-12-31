// SPDX-License-Identifier: Apache-2.0
//! Static collision geometry of `.bbchunk_xbox2` world chunks.
//!
//! The chunk collision blob holds only Havok MOPP trees (see [`mopp`]). Their
//! terminal keys name triangles of the chunk's own render geometry, so the
//! collision soup is built by decoding every key back to a render triangle and
//! placing it with the instance transforms, in the same engine space as
//! `sr_chunk::Chunk::meshes` (right-handed, Y up, `x = -x_game`).
//!
//! * Key -> triangle (VERIFIED: every key of every stock chunk resolves, see
//!   `docs/sr-collision.md`): `key = (batch << 16) | (first_index + p)` where
//!   `batch` is the batch ordinal inside the mesh entry's first submesh,
//!   `first_index` that batch's start in the u16 strip index buffer and `p` the
//!   strip position. The triangle is `ib[k], ib[k+1], ib[k+2]` with
//!   `k = key & 0xFFFF`; odd `p` flips the winding (strip parity).
//! * Mesh entry `m` uses MOPP block `m`; an empty block means no collision.
//! * Instance `i` collides when `flags & 0x4C7 == 0` and its *canonical* mesh
//!   entry (the first entry whose first submesh uses the same VB) has a
//!   non-empty block; it then uses the canonical entry's triangles. Non-canonical
//!   entries never carry their own tree. The final (chunk-wide) block holds one key per such
//!   instance; [`Report::broadphase_keys`] vs [`Report::instances_collidable`]
//!   checks the rule per chunk.
//! * Transform: `game = local · R + p` (row vectors), then `x = -x`; the winding
//!   is swapped when `det(R) >= 0`, exactly like `sr_chunk::build`.
//!
//! [`from_render`] is a fallback that builds a soup from merged render
//! geometry when a chunk has no usable MOPP data.

pub mod mopp;

use sr_chunk::layout::{Layout, VbLayout};
use std::collections::HashMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("chunk: {0}")]
    Chunk(#[from] sr_formats::bytes::ParseError),
    #[error("invalid collision data: {0}")]
    Invalid(String),
}

/// Instance flag bits that exclude an instance from static collision.
pub const INSTANCE_NO_COLLISION_MASK: u32 = 0x4C7;
/// Water shader (same hash as `sr_chunk`): triangles get [`TRI_WATER`].
pub const SHADER_WATER: u32 = 0xF491_70DF;
/// Per-triangle flag: the triangle's material uses the water shader.
pub const TRI_WATER: u8 = 1;

/// World-space (engine convention) triangle soup of one chunk.
#[derive(Clone, Debug, Default)]
pub struct CollisionMesh {
    pub vertices: Vec<[f32; 3]>,
    /// Counter-clockwise seen from the front, like the render geometry.
    pub triangles: Vec<[u32; 3]>,
    /// Chunk-local batch material index per triangle (the only verified surface id).
    pub materials: Vec<u16>,
    /// `TRI_*` bits per triangle.
    pub flags: Vec<u8>,
    /// Source instance index per triangle.
    pub instances: Vec<u32>,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
}

impl CollisionMesh {
    pub fn triangle_count(&self) -> usize {
        self.triangles.len()
    }

    /// Triangle corners.
    pub fn triangle(&self, t: usize) -> [[f32; 3]; 3] {
        let [a, b, c] = self.triangles[t];
        [self.vertices[a as usize], self.vertices[b as usize], self.vertices[c as usize]]
    }

    fn push_bounds(&mut self) {
        let mut mn = [f32::MAX; 3];
        let mut mx = [f32::MIN; 3];
        for v in &self.vertices {
            for k in 0..3 {
                mn[k] = mn[k].min(v[k]);
                mx[k] = mx[k].max(v[k]);
            }
        }
        if self.vertices.is_empty() {
            (mn, mx) = ([0.0; 3], [0.0; 3]);
        }
        self.bounds_min = mn;
        self.bounds_max = mx;
    }

    /// Nearest hit of a ray (`dir` need not be normalised); returns `t` along `dir`.
    /// Brute force: meant for tests and tools.
    pub fn raycast(&self, origin: [f32; 3], dir: [f32; 3]) -> Option<f32> {
        let mut best: Option<f32> = None;
        for t in 0..self.triangles.len() {
            if let Some(h) = ray_triangle(origin, dir, self.triangle(t)) {
                if best.is_none_or(|b| h < b) {
                    best = Some(h);
                }
            }
        }
        best
    }
}

/// Moller-Trumbore, double sided. Returns the ray parameter of the hit.
pub fn ray_triangle(o: [f32; 3], d: [f32; 3], [a, b, c]: [[f32; 3]; 3]) -> Option<f32> {
    let e1 = sub(b, a);
    let e2 = sub(c, a);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-12 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, a);
    let u = dot(s, p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = dot(e2, q) * inv;
    (t >= 0.0).then_some(t)
}

/// Decode statistics, for tests and logs.
#[derive(Clone, Debug, Default)]
pub struct Report {
    pub mesh_entries: usize,
    /// Mesh entries with a non-empty MOPP tree.
    pub meshes_with_collision: usize,
    /// Unique triangle keys over all mesh blocks.
    pub keys: usize,
    /// Keys that did not name a valid, non-degenerate render triangle.
    pub unresolved_keys: usize,
    /// Non-degenerate render triangles of the meshes that have collision.
    pub render_triangles_of_colliding_meshes: usize,
    pub instances: usize,
    /// Instances passing the flag + non-empty-shape rule.
    pub instances_collidable: usize,
    /// Largest key + 1 of the final chunk-wide block (should equal `instances_collidable`;
    /// a few ordinals may be absent from the tree itself).
    pub broadphase_keys: usize,
    /// Mesh entries with more than one submesh (keys only cover submesh 0).
    pub multi_submesh_meshes: usize,
}

/// One mesh entry's collision triangles in mesh-local game space.
#[derive(Clone, Debug, Default)]
struct LocalShape {
    /// VB-relative vertex indices, wound for the game-space front.
    tris: Vec<[u16; 3]>,
    materials: Vec<u16>,
    vb: usize,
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

fn read_ib(data: &[u8], vb: &VbLayout) -> Result<Vec<u16>, Error> {
    let Some(at) = vb.index_offset else { return Ok(Vec::new()) };
    let bytes = data
        .get(at..at + 2 * vb.index_count)
        .ok_or_else(|| Error::Invalid("index buffer outside the file".into()))?;
    Ok(bytes.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect())
}

fn read_positions(data: &[u8], vb: &VbLayout) -> Result<Vec<[f32; 3]>, Error> {
    let Some(at) = vb.vertex_offset else { return Ok(Vec::new()) };
    if vb.stride < 12 {
        return Err(Error::Invalid(format!("vertex stride {} < 12", vb.stride)));
    }
    let bytes = data
        .get(at..at + vb.stride * vb.vertex_count)
        .ok_or_else(|| Error::Invalid("vertex buffer outside the file".into()))?;
    Ok(bytes
        .chunks_exact(vb.stride)
        .map(|v| {
            let f = |o: usize| f32::from_be_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]]);
            [f(0), f(4), f(8)]
        })
        .collect())
}

/// Parse the chunk and extract its MOPP-selected collision triangles.
pub fn extract(data: &[u8]) -> Result<(CollisionMesh, Report), Error> {
    let l = sr_chunk::layout::walk(data)?;
    extract_layout(data, &l)
}

/// Same as [`extract`] with an already walked layout.
pub fn extract_layout(data: &[u8], l: &Layout) -> Result<(CollisionMesh, Report), Error> {
    let (co, cs) = l.collision;
    let blob = data
        .get(co..co + cs)
        .ok_or_else(|| Error::Invalid("collision blob outside the file".into()))?;
    let blocks = mopp::blocks(blob)?;
    let mut rep = Report { mesh_entries: l.meshes.len(), instances: l.instance_count, ..Default::default() };
    // `_al` chunks carry no chunk-wide block.
    if blocks.len() != l.meshes.len() + 1 && blocks.len() != l.meshes.len() {
        return Err(Error::Invalid(format!(
            "{} MOPP blocks for {} mesh entries (expected one more)",
            blocks.len(),
            l.meshes.len()
        )));
    }

    let mut ibs: Vec<Option<Vec<u16>>> = vec![None; l.vbs.len()];
    let mut shapes: Vec<Option<LocalShape>> = vec![None; l.meshes.len()];
    for (mi, (m, b)) in l.meshes.iter().zip(&blocks).enumerate() {
        if b.code.is_empty() {
            continue;
        }
        let Some(s) = m.submeshes.first() else { continue };
        if m.submeshes.len() > 1 {
            rep.multi_submesh_meshes += 1;
        }
        let vi = s.vb as usize;
        let vb = l.vbs.get(vi).ok_or_else(|| Error::Invalid(format!("mesh {mi}: VB {vi} out of range")))?;
        if ibs[vi].is_none() {
            ibs[vi] = Some(read_ib(data, vb)?);
        }
        let ib = ibs[vi].as_deref().unwrap_or_default();
        rep.meshes_with_collision += 1;
        for &(first, count, _) in &s.batches {
            let (a, e) = (first as usize, (first as usize + count as usize).min(ib.len()));
            if a < e {
                rep.render_triangles_of_colliding_meshes +=
                    ib[a..e].windows(3).filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).count();
            }
        }
        let mut keys = mopp::keys(b.code)?;
        keys.sort_unstable();
        keys.dedup();
        rep.keys += keys.len();
        let mut shape = LocalShape { vb: vi, ..Default::default() };
        for k in keys {
            let (bi, at) = ((k >> 16) as usize, (k & 0xFFFF) as usize);
            let Some(&(first, count, mat)) = s.batches.get(bi) else {
                rep.unresolved_keys += 1;
                continue;
            };
            let first = first as usize;
            let ok = at >= first && at + 2 < first + count as usize && at + 2 < ib.len();
            let tri = if ok { [ib[at], ib[at + 1], ib[at + 2]] } else { [0, 0, 0] };
            let [x, y, z] = tri;
            if !ok || x == y || y == z || x == z || [x, y, z].iter().any(|&v| v as usize >= vb.vertex_count) {
                rep.unresolved_keys += 1;
                continue;
            }
            shape.tris.push(if (at - first) % 2 == 0 { [x, y, z] } else { [x, z, y] });
            shape.materials.push(mat);
        }
        shapes[mi] = Some(shape);
    }
    if let Some(last) = blocks.get(l.meshes.len()) {
        let mut k = mopp::keys(last.code)?;
        k.sort_unstable();
        k.dedup();
        rep.broadphase_keys = k.last().map_or(0, |&m| m as usize + 1);
    }

    let water: Vec<bool> = l
        .materials
        .iter()
        .map(|m| data.get(m.at..m.at + 4).is_some_and(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) == SHADER_WATER))
        .collect();

    // Mesh entries whose first submesh shares its VB with an earlier entry use
    // that earlier ("canonical") entry's shape; their own blocks are always empty.
    let first_vb: Vec<Option<u32>> = l.meshes.iter().map(|m| m.submeshes.first().map(|s| s.vb)).collect();
    let mut seen: HashMap<Option<u32>, usize> = HashMap::new();
    let canonical: Vec<usize> = first_vb.iter().enumerate().map(|(i, v)| *seen.entry(*v).or_insert(i)).collect();

    let mut positions: Vec<Option<Vec<[f32; 3]>>> = vec![None; l.vbs.len()];
    let mut out = CollisionMesh::default();
    let mut remap: HashMap<u16, u32> = HashMap::new();
    let mut swing_doors = swing_door_instances(data, l); // world26
    swing_doors.extend(sr_chunk::movers::instances(data, l)); // mover185: scripted moving objects carry their own collider
    for ii in 0..l.instance_count {
        if swing_doors.contains(&ii) {
            continue; // world26: swing door, drawn + pushed open by stilwater doors.rs
        }
        let a = l.instances_at + 112 * ii;
        let rd = |o: usize| -> Result<u32, Error> {
            data.get(a + o..a + o + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                .ok_or_else(|| Error::Invalid("instance table outside the file".into()))
        };
        let f = |o: usize| rd(o).map(f32::from_bits);
        let mesh = rd(104)? as usize;
        let flags = rd(108)?;
        if flags & INSTANCE_NO_COLLISION_MASK != 0 {
            continue;
        }
        let Some(Some(shape)) = canonical.get(mesh).and_then(|&c| shapes.get(c)) else { continue };
        rep.instances_collidable += 1;
        let pos = [f(4)?, f(8)?, f(12)?];
        let m = [[f(16)?, f(20)?, f(24)?], [f(28)?, f(32)?, f(36)?], [f(40)?, f(44)?, f(48)?]];
        if pos.iter().chain(m.iter().flatten()).any(|v| !v.is_finite()) {
            continue;
        }
        if positions[shape.vb].is_none() {
            positions[shape.vb] = Some(read_positions(data, &l.vbs[shape.vb])?);
        }
        let vp = positions[shape.vb].as_deref().unwrap_or_default();
        let flip = dot(m[0], cross(m[1], m[2])) >= 0.0;
        remap.clear();
        for (t, &mat) in shape.tris.iter().zip(&shape.materials) {
            let mut idx = [0u32; 3];
            for (j, &v) in t.iter().enumerate() {
                let Some(&p) = vp.get(v as usize) else { continue };
                idx[j] = *remap.entry(v).or_insert_with(|| {
                    let w = [
                        p[0] * m[0][0] + p[1] * m[1][0] + p[2] * m[2][0] + pos[0],
                        p[0] * m[0][1] + p[1] * m[1][1] + p[2] * m[2][1] + pos[1],
                        p[0] * m[0][2] + p[1] * m[1][2] + p[2] * m[2][2] + pos[2],
                    ];
                    out.vertices.push([-w[0], w[1], w[2]]);
                    out.vertices.len() as u32 - 1
                });
            }
            out.triangles.push(if flip { [idx[0], idx[2], idx[1]] } else { idx });
            out.materials.push(mat);
            out.flags.push(if water.get(mat as usize).copied().unwrap_or(false) { TRI_WATER } else { 0 });
            out.instances.push(ii as u32);
        }
    }
    out.push_bounds();
    Ok((out, rep))
}

/// Submesh flags of `sr_chunk` that are skipped by [`from_render`].
const RENDER_SKIP: u32 = sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_FX;

/// Fallback: a soup from the render geometry (helper geometry included, water
/// and FX cards excluded). Over-collides compared with the MOPP data.
pub fn from_render(chunk: &sr_chunk::Chunk) -> CollisionMesh {
    let mut out = CollisionMesh::default();
    for m in &chunk.meshes {
        let base = out.vertices.len() as u32;
        out.vertices.extend_from_slice(&m.positions);
        for s in &m.submeshes {
            if s.flags & RENDER_SKIP != 0 {
                continue;
            }
            let a = s.first_index as usize;
            let e = (a + s.index_count as usize).min(m.indices.len());
            for t in m.indices[a.min(e)..e].chunks_exact(3) {
                out.triangles.push([base + t[0], base + t[1], base + t[2]]);
                out.materials.push(s.material.min(u16::MAX as usize) as u16);
                out.flags.push(0);
                out.instances.push(m.instance as u32);
            }
        }
    }
    out.push_bounds();
    out
}

// ---------------------------------------------------------------------------
// col18: collision for rendered props the MOPP instance rule leaves out.
//
// Audit (sr-props/tests/col18_audit.rs, every city chunk): of 217k rendered
// instances only 102k pass `flags & 0x4C7 == 0`. The rest are mostly
//   * flag 0x002 (47k): level objects / props - fences, lamp posts, trash cans,
//     hydrants, benches, chairs, newsstands, traffic signals, barrels.
//     Retail simulates these as Havok props (they break / get knocked over).
//   * flag 0x001 (77k): mostly render-only detail (decals, grime, lights,
//     handrails, grass cards, LOD terrain) but also utility poles, sheet-metal /
//     barbed fences, payphones, prop bases (`*bse*`).
// [`extract_extras`] returns two soups: `solid` (utility poles, 0x001 fences,
// ... collide with everything) and `soft` (0x002 props + prop bases: meant to
// block people but not stop cars dead). A prop uses its canonical MOPP shape
// when it has one, otherwise an oriented box from the footprint of its render
// vertices in the lowest 3 m (local space, so rotated fences stay thin).
// GUESSED: the meaning of bits 0x001/0x002 (from object names + retail play).

/// Per-triangle flag of [`extract_extras`] soups: prop collision (not MOPP city).
pub const TRI_PROP: u8 = 2;

/// Result of [`extract_extras`].
#[derive(Clone, Debug, Default)]
pub struct Extras {
    /// Collides with everything (characters, peds, cars).
    pub solid: CollisionMesh,
    /// Breakable props: characters collide, cars should pass (they knock them over in retail).
    pub soft: CollisionMesh,
    pub mopp_instances: usize,
    pub box_instances: usize,
    pub skipped_small: usize,
    /// roads54: loosely filled footprints that got their render triangles instead of a box.
    pub tri_instances: usize,
}

/// roads54: switch for the loose-footprint rule in [`extract_extras`]. STILWATER_ROADCOL54=0 = old.
pub fn roadcol54_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROADCOL54").map_or(true, |v| v.trim() != "0"))
}

/// roads54: below this share of 0.5 m footprint cells covered by the mesh, a box is "loose".
const LOOSE_FILL: f32 = 0.5;

/// roads54: share of the 0.5 m cells of the (local XZ) footprint box `mn..mx` that triangles reaching below
/// `y_cut` cover (cell centre inside the projected triangle, or a vertex in the cell).
fn footprint_fill(tris: &[[[f32; 3]; 3]], mn: [f32; 2], mx: [f32; 2], y_cut: f32) -> f32 {
    const C: f32 = 0.5;
    let nx = (((mx[0] - mn[0]) / C).ceil() as usize).clamp(1, 400);
    let nz = (((mx[1] - mn[1]) / C).ceil() as usize).clamp(1, 400);
    let mut cov = vec![false; nx * nz];
    let cell = |x: f32, z: f32| -> Option<usize> {
        let (i, j) = (((x - mn[0]) / C).floor(), ((z - mn[1]) / C).floor());
        (i >= 0.0 && j >= 0.0 && (i as usize) < nx && (j as usize) < nz).then(|| j as usize * nx + i as usize)
    };
    for t in tris.iter().filter(|t| t.iter().any(|v| v[1] <= y_cut)) {
        for v in t {
            if let Some(k) = cell(v[0], v[2]) {
                cov[k] = true;
            }
        }
        let (x0, x1) = (t[0][0].min(t[1][0]).min(t[2][0]), t[0][0].max(t[1][0]).max(t[2][0]));
        let (z0, z1) = (t[0][2].min(t[1][2]).min(t[2][2]), t[0][2].max(t[1][2]).max(t[2][2]));
        let den = (t[1][2] - t[2][2]) * (t[0][0] - t[2][0]) + (t[2][0] - t[1][0]) * (t[0][2] - t[2][2]);
        if den.abs() < 1e-8 {
            continue;
        }
        let i0 = (((x0 - mn[0]) / C).floor().max(0.0)) as usize;
        let i1 = ((((x1 - mn[0]) / C).floor().max(0.0)) as usize).min(nx - 1);
        let j0 = (((z0 - mn[1]) / C).floor().max(0.0)) as usize;
        let j1 = ((((z1 - mn[1]) / C).floor().max(0.0)) as usize).min(nz - 1);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let (x, z) = (mn[0] + (i as f32 + 0.5) * C, mn[1] + (j as f32 + 0.5) * C);
                let a = ((t[1][2] - t[2][2]) * (x - t[2][0]) + (t[2][0] - t[1][0]) * (z - t[2][2])) / den;
                let b = ((t[2][2] - t[0][2]) * (x - t[2][0]) + (t[0][0] - t[2][0]) * (z - t[2][2])) / den;
                if a >= 0.0 && b >= 0.0 && a + b <= 1.0 {
                    cov[j * nx + i] = true;
                }
            }
        }
    }
    cov.iter().filter(|&&c| c).count() as f32 / cov.len() as f32
}

fn lower_has(n: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| n.contains(k))
}

/// Class of a rendered instance without MOPP collision: None = leave it out,
/// Some(true) = solid, Some(false) = soft.
fn extra_class(flags: u32, name: Option<&str>) -> Option<bool> {
    let bits = flags & INSTANCE_NO_COLLISION_MASK;
    if bits & !0x3 != 0 {
        return None;
    }
    let n = name?.to_ascii_lowercase();
    const NEVER: &[&str] = &[
        "decal", "dcl", "grime", "light", "grass", "wave", "water", "_al", "ter_", "gnd_", "trim", "links", "prj", "vfx",
        "bullet", "socket", "switch", "shadow", "_shd", "occluder", "norender", "pants", "shirt", "lilly", "puddle", "stain",
        "crack", "poster", "trash", "can", "bottle", "pack", "box", "bag", "paper", "cup", "plate", "palate", "pallet",
        "beersign", // world26: neon beer signs hang in shop windows; their one box spans the whole facade incl. the door (liquor store)
    ];
    if bits & 0x2 != 0 {
        // world27: street props vs cars: heavy anchored props block everything (cars crash into them),
        // knockable props are left to the game (stilwater props_dyn.rs: moving obstacle boxes).
        match car_prop(&n) {
            Some(CarProp::Block) => return Some(true),
            Some(CarProp::Push { .. }) => return None,
            None => {}
        }
        // Props. Small loose debris (cans, bottles, bags, shoe boxes, trash bits) stays walk-through.
        let keep_trash = n.contains("mailbox") || n.contains("trashcan") || n.contains("barrelgarbage") || n.contains("dumpster") || n.contains("newsstand") || n.contains("newsbox");
        if !keep_trash && lower_has(&n, NEVER) {
            return None;
        }
        return Some(false);
    }
    if lower_has(&n, NEVER) {
        return None;
    }
    if n.contains("bse") || n.contains("base") {
        return Some(false);
    }
    const SOLID: &[&str] = &["utilitypole", "fence", "fnc", "payphone", "gate", "bollard", "railbar", "barrier", "pole", "hydrant", "post", "sign", "mailbox", "bench", "planter", "pillar", "column"];
    lower_has(&n, SOLID).then_some(true)
}

/// world27: what a car does with a street prop (flag 0x002 level object without MOPP collision).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CarProp {
    /// Anchored (hydrants, lamp posts, signs, newsstands, benches): solid for cars too (crash).
    Block,
    /// Knocked over / shoved by cars (trash cans, barrels, dumpsters, junk): mass in kg (GUESSED values).
    Push { mass: f32 },
}

/// world27: STILWATER_PROP_BLOCK=0 = old behaviour (cars pass every street prop), STILWATER_PROP_PUSH=0 = no
/// knockable props (they stay soft statics: people collide, cars pass).
/// world30: STILWATER_PROPMASS30=0 = old (GUESSED) prop masses and the old weightless shove.
pub fn propmass30_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROPMASS30").map_or(true, |v| v.trim() != "0"))
}

/// render55: STILWATER_FENCE55 (default ON once verified; =0 = old soft fences that cars ghost through).
/// Retail level_objects.xtbl: FenceChainlink / FenceWood / FenceSheetMetal Weight 700, FenceIron 300, all
/// Dislodged_By cars (Dislodge_Hitpoints 30-50, Dislodge_On_Death) -> breakable (flag 0x2) fence panels become
/// knockable props (stilwater props_dyn). Posts / bases stay as they were.
pub fn fence55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FENCE55").map_or(true, |v| v.trim() != "0"))
}

/// render55: retail Weight of a breakable fence panel by object name (lower case), None = not a fence panel.
pub fn fence55_mass(n: &str) -> Option<f32> {
    if !fence55_on() || !(n.contains("fence") || n.contains("fnc")) {
        return None;
    }
    if ["bse", "base", "post", "pst", "concrete", "gate", "door"].iter().any(|k| n.contains(k)) {
        return None;
    }
    Some(if n.contains("iron") { 300.0 } else { 700.0 })
}

/// render55: props_dyn size rule for knockable FENCE panels (local mesh extents): 7 m long (sheet-metal panels are 5.1-5.6 m), under 3.5 m tall.
/// world138 POLE138 (#181 USER s137 shot 02 'fences + light poles do not fall'): breakable (instance flag 0x2) objects whose
/// retail level-object type (static record +64, level_objects.xtbl row, VERIFIED survey test world138_fence) is
/// 'Streetlight' (lamp posts named *lmppst* / *lmpst* / *glamp* / bannerpole*, not only *lamppost*) or 'Chainlink Fence Post' /
/// 'FenceWood Post' were solid statics (name rule SOLID 'post' / 'pole') -> a car stopped dead at the post between two
/// construction-fence panels (job world12 14752: car at 0.3 m/s against fencePostKnA10 for 12 s). They become knockable
/// props (stilwater props_dyn: Streetlight = drive38 breakable pole, posts = light push props with the retail Weight).
/// STILWATER_POLE138=0 = old.
pub fn pole138_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POLE138").map_or(true, |v| v.trim() != "0"))
}

/// world138 POLE138: Some(true) = breakable pole (Streetlight), Some(false) = knockable post, None = not covered.
/// `ext` = local extents (x, y up, z). Size limits GUESSED (same as drive38 / drive40 / props_dyn street props).
pub fn pole138_kind(lo_type: Option<&str>, ext: [f32; 3]) -> Option<bool> {
    if !pole138_on() || !ext.iter().all(|v| v.is_finite()) || ext[0] <= 0.05 || ext[2] <= 0.05 {
        return None;
    }
    let t = lo_type?.trim();
    let foot = ext[0].max(ext[2]);
    if t.eq_ignore_ascii_case("Streetlight") {
        return (ext[1] >= 1.8 && ext[1] < 16.0 && foot < 12.0).then_some(true);
    }
    if t.eq_ignore_ascii_case("Chainlink Fence Post") || t.eq_ignore_ascii_case("FenceWood Post") {
        return (foot < 5.0 && ext[1] < 3.5).then_some(false);
    }
    None
}

/// world138: retail level-object type names of the static records (instance -> type), like sr_chunk::parse (world119).
fn lo_types138(data: &[u8], l: &Layout) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    let Some(blob) = l.static_records.last().and_then(|last| {
        let from = last.at + 80;
        let hay = data.get(from..)?;
        let k = hay.windows(8).position(|w| w == b"Default\0")?;
        let at = from + k;
        let sz = u32::from_be_bytes(data.get(at.checked_sub(4)?..at)?.try_into().ok()?) as usize;
        (8..65536).contains(&sz).then(|| data.get(at..at + sz)).flatten()
    }) else { return out };
    let be = |o: usize| data.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    for s in &l.static_records {
        let (Some(i), Some(o)) = (be(s.at + 60), be(s.at + 64)) else { continue };
        let i = i as i32;
        if i < 0 || i as usize >= l.instance_count { continue; }
        let Some(t) = blob.get(o as usize..) else { continue };
        let Some(e) = t.iter().position(|&c| c == 0) else { continue };
        if let Ok(x) = std::str::from_utf8(&t[..e]) { if !x.is_empty() { out.insert(i as usize, x.to_owned()); } }
    }
    out
}

pub fn fence55_fits(ext: [f32; 3]) -> bool {
    ext.iter().all(|v| v.is_finite()) && ext[0] > 0.05 && ext[2] > 0.05 && ext[0].max(ext[1]).max(ext[2]) < 7.0 && ext[1] < 3.5
}

/// aim126 CRATE126 (#145): STILWATER_CRATE126=0 = old (dock shipping crates are soft: cars pass through them).
pub fn crate126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CRATE126").map_or(true, |v| v.trim() != "0"))
}

pub fn car_prop(name: &str) -> Option<CarProp> {
    static FLAGS: std::sync::OnceLock<(bool, bool)> = std::sync::OnceLock::new();
    let (block, push) = *FLAGS.get_or_init(|| {
        let on = |k: &str| std::env::var(k).map_or(true, |v| v.trim() != "0");
        (on("STILWATER_PROP_BLOCK"), on("STILWATER_PROP_PUSH"))
    });
    let n = name.to_ascii_lowercase();
    if n.contains("bse") || n.contains("base") || n.contains("door") {
        return None;
    }
    if push {
        if let Some(mass) = fence55_mass(&n) {
            return Some(CarProp::Push { mass }); // render55
        }
        // aim126 CRATE126 (#145 USER s125b shot 09 'car drives into the dock crates and goes inside them'): '5_CrateShippingC*'
        // (sr_chunk05 docks, flag 0x002, no MOPP shape, VERIFIED job scene12 13304 col18 near: 'solid false') were soft statics =
        // people collide, cars pass. Now a knockable prop (props_dyn obstacle box: cars hit and shove it) like the barrels next to
        // them. 100 kg GUESSED; props_dyn replaces it with the retail level_objects Weight when the record names a type (LOTYPE119).
        // STILWATER_CRATE126=0 = old.
        if crate126_on() && n.contains("crateshipping") {
            return Some(CarProp::Push { mass: 100.0 });
        }
        const PUSH: &[(&str, f32)] = &[
            ("dumpster", 900.0),
            ("trashcanlid", 4.0),
            ("trashcan", 18.0),
            ("barrel", 40.0),
            ("trafficcone", 3.0),
            ("fridge", 120.0),
            ("stove", 110.0),
            ("couch", 60.0),
            ("mattress", 25.0),
            ("tvjunk", 20.0),
            ("printerjunk", 15.0),
            ("chairjunk", 10.0),
            ("cratemilk", 6.0),
            ("constructspool", 150.0),
            ("newsbox", 30.0),
        ];
        // world30 (user s30 item 6: props fly away like 0 weight): retail masses from level_objects.xtbl <Weight>
        // (Trashcan 50, Dumpster 2500, Barrel Empty 75, Couch 200, Mattress 75, TV 20, ChairWood 35, Crate Small 20,
        // CableSpool 500, Newspaper Machine 100). Lid / cone / fridge / stove / printer: no retail row = old GUESSED value.
        // STILWATER_PROPMASS30=0 = old table.
        const RETAIL: &[(&str, f32)] = &[
            ("dumpster", 2500.0), ("trashcanlid", 4.0), ("trashcan", 50.0), ("barrel", 75.0), ("couch", 200.0), ("mattress", 75.0),
            ("tvjunk", 20.0), ("chairjunk", 35.0), ("cratemilk", 20.0), ("constructspool", 500.0), ("newsbox", 100.0),
        ];
        if propmass30_on() {
            if let Some((_, m)) = RETAIL.iter().find(|(k, _)| n.contains(k)) {
                return Some(CarProp::Push { mass: *m });
            }
        }
        if let Some((_, m)) = PUSH.iter().find(|(k, _)| n.contains(k)) {
            return Some(CarProp::Push { mass: *m });
        }
    }
    // car33 (s33 item 2, cars stopped dead on signs / hydrants): retail level_objects.xtbl rows for these are
    // anchored but <Dislodged_By> cars (Fire Hydrant w300 dislodge hp 20, Traffic Sign w1000 hp 5, Mailbox w700
    // hp 50, Parking Meter w200 hp 80, Park Bench w100 hp 20, PhonePayGrounded w500 hp 60): a car knocks them
    // loose and drives on. Modelled as knockable props with the retail Weight (cars see <= 999 kg). Lamp posts /
    // utility poles have no such row: still Block. drive34: verified in game, default ON, STILWATER_DISLODGE33=0 = old (Block).
    static DISLODGE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if push && *DISLODGE.get_or_init(|| std::env::var("STILWATER_DISLODGE33").map_or(true, |v| v.trim() != "0") /* drive34: default ON (verified job world12_3446: bus sign, bench, hydrant knocked, car drives on) */) {
        const DISLODGE_W: &[(&str, f32)] = &[
            ("hydrant", 300.0), ("trafficsig", 1000.0), ("trfcsign", 1000.0), ("trfcsgn", 1000.0), ("mailbox", 700.0),
            ("parkingmeter", 200.0), ("bench", 100.0), ("phonebooth", 500.0),
        ];
        // drive34: more retail level_objects rows Dislodged_By cars: Newspaper Machine w100 (chunk name 2newsStand*,
        // the newspaper vending boxes - stopped the car dead at the curb, job world12_3455), Streetlight w2000
        // (lamp posts; car33 thought there was no row), BusStop w1000. Name -> row mapping GUESSED from the models.
        // STILWATER_DRIVE34=0 = old (Block).
        const DISLODGE34: &[(&str, f32)] = &[("newsstand", 100.0), ("lamppost", 2000.0), ("busstop", 1000.0)];
        if std::env::var("STILWATER_DRIVE34").map_or(true, |v| v.trim() != "0") {
            if let Some((_, m)) = DISLODGE34.iter().find(|(k, _)| n.contains(k)) {
                return Some(CarProp::Push { mass: *m });
            }
        }
        if let Some((_, m)) = DISLODGE_W.iter().find(|(k, _)| n.contains(k)) {
            return Some(CarProp::Push { mass: *m });
        }
    }
    if block {
        const BLOCK: &[&str] = &[
            "hydrant", "lamppost", "trafficsig", "trfcsign", "trfcsgn", "newsstand", "mailbox", "bench", "vendmachine", "popmachine",
            "parkingmeter", "utilitypole", "phonebooth", "busstop",
        ];
        if BLOCK.iter().any(|k| n.contains(k)) {
            return Some(CarProp::Block);
        }
    }
    None
}

/// Oriented box triangles (engine space) from 8 game-space corners.
fn push_box(out: &mut CollisionMesh, corners: [[f32; 3]; 8], instance: u32) {
    let base = out.vertices.len() as u32;
    let mut c = [0.0f32; 3];
    for p in &corners {
        out.vertices.push([-p[0], p[1], p[2]]);
        for k in 0..3 {
            c[k] += [-p[0], p[1], p[2]][k] / 8.0;
        }
    }
    // corner bit i: x = i&1, y = i&2, z = i&4
    const F: [[u32; 4]; 6] = [[0, 2, 6, 4], [1, 5, 7, 3], [0, 4, 5, 1], [2, 3, 7, 6], [0, 1, 3, 2], [4, 6, 7, 5]];
    for q in F {
        for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
            let v = |i: u32| out.vertices[(base + i) as usize];
            let (a, b, d) = (v(t[0]), v(t[1]), v(t[2]));
            let n = cross(sub(b, a), sub(d, a));
            let mid = [(a[0] + b[0] + d[0]) / 3.0 - c[0], (a[1] + b[1] + d[1]) / 3.0 - c[1], (a[2] + b[2] + d[2]) / 3.0 - c[2]];
            let tri = if dot(n, mid) >= 0.0 { [base + t[0], base + t[1], base + t[2]] } else { [base + t[0], base + t[2], base + t[1]] };
            out.triangles.push(tri);
            out.materials.push(0);
            out.flags.push(TRI_PROP);
            out.instances.push(instance);
        }
    }
}

/// world26: instances of swing doors (same rule as stilwater doors.rs door_candidate: static object flag
/// 0x2000 + name *door*, not garage / safe). Those are drawn and pushed open as entities, so they get no
/// static collider (MOPP or col18 box) - the boxes kept the player out of every shop door.
/// STILWATER_DOORS=0 keeps the old closed colliders.
pub fn swing_door_instances(data: &[u8], l: &Layout) -> std::collections::HashSet<usize> {
    let mut out = std::collections::HashSet::new();
    if std::env::var("STILWATER_DOORS").is_ok_and(|v| v == "0") {
        return out;
    }
    let lot152 = if doordr152_on() { lo_types138(data, l) } else { HashMap::new() }; // door152
    for s in &l.static_records {
        let n = s.name.to_ascii_lowercase();
        let i152 = data.get(s.at + 60..s.at + 64).map_or(-1, |b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])); // door152
        let typed152 = i152 >= 0 && lot152.get(&(i152 as usize)).is_some_and(|t| door_type152(t)); // door152: retail level-object type Door* (WH_BckDr ...)
        if (!n.contains("door") && !typed152) || n.contains("garage") || n.contains("safe") {
            continue;
        }
        let oflags = data.get(s.at + 32..s.at + 36).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        if let Some(b) = data.get(s.at + 60..s.at + 64) {
            let i = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
            if oflags & 0x2000 == 0 && i >= 0 && door_copy131(&s.name, i as usize).is_some() { out.insert(i as usize); continue; } // phys131c DOOR131
            if oflags & 0x2000 == 0 { continue; }
            if i >= 0 && (i as usize) < l.instance_count && (!doorleaf32_on() || door_leaf_ok(data, l, i as usize)) {
                out.insert(i as usize);
            }
        }
    }
    out
}

/// door152 (USER s152 vk01 'can't open this door'): retail swing doors whose NAME has no "door" were never cut out / opened: the
/// vk01 warehouse back door 'WH_BckDr' (sr_chunk07, level-object type DoorMetal, flag 0x2000, retail door table kick door at game
/// -61.7 -2.5 -163.4) and 14 more (*Dr / *DR: LiqourStoreRFrntDr, GUNDWNT1A_RearDR01, Chk26H_FrntDr01, RETHER1A_BckDr, OLDDWNT8A_LargeEA03 ...),
/// VERIFIED by a census of all chunks (sr-chunk tests/door152_dump.rs, job world12 15403). The retail level-object type
/// (static record +64: DoorMetal / DoorWood / DoorGlass / DoorPlastic) marks them; safes (DoorSafe / 'safe' names) stay out and the
/// plausible-leaf rule still applies. STILWATER_DOORDR152=0 = old (name *door* only).
pub fn doordr152_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOORDR152").map_or(true, |v| v.trim() != "0"))
}
/// door152: retail level-object type of an openable swing door.
pub fn door_type152(t: &str) -> bool {
    let t = t.trim().to_ascii_lowercase();
    t.starts_with("door") && !t.contains("safe")
}

/// phys131c DOOR131 (SR1_ISSUES #47, USER shots s119 09-11): chunk-border copies of a swing door. sr_chunk17 inst 175 and
/// sr_chunk18 inst 233 hold exact copies (same name + bounds, object flags 0x11020200 = without 0x2000) of the swing door
/// sr_chunk03 inst 2352 'MiniSH_sr01doorbb01' (0x11022200) by Bob's Liquor / Pizzeria Bolle. Baked, they stayed CLOSED in the
/// doorway (render + MOPP) when the sr_chunk03 leaf opened = the USER's 'second door' + the blocker. VERIFIED by a scan of all
/// 227 chunks (sr-chunk tests/door131.rs, job world12 14344: 140 multi-copy door groups, this is the only one with a swing copy).
/// Copies are cut like the swing door and merged into it (doors.rs key = owner key). (name, copy instance, owner door key).
/// How retail avoids the copy (2-chunk streaming, GUESSED). STILWATER_DOOR131=0 = old (copies stay baked).
pub const DOOR_COPIES131: &[(&str, usize, &str)] = &[
    ("MiniSH_sr01doorbb01", 175, "sr_chunk03.bbchunk_xbox2#2352"),
    ("MiniSH_sr01doorbb01", 233, "sr_chunk03.bbchunk_xbox2#2352"),
];
pub fn door131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOOR131").map_or(true, |v| v.trim() != "0") && !std::env::var("STILWATER_DOORS").is_ok_and(|v| v == "0"))
}
/// phys131c DOOR131: owner door key of a copy (static object name + instance), None = not a listed copy / switch off.
pub fn door_copy131(name: &str, inst: usize) -> Option<&'static str> {
    if !door131_on() { return None; }
    DOOR_COPIES131.iter().find(|(n, i, _)| *i == inst && n.eq_ignore_ascii_case(name)).map(|c| c.2)
}

/// world32: `STILWATER_DOORLEAF32=0` = old (every *door* dynamic object lost its collider, also the
/// ones stilwater doors.rs keeps baked in the chunk: garage door panels `GarDoorPanel*`, `CribGDoor*`,
/// `stl_gdoor*`, odd-shaped leaves -> the player walked / drove through closed doors).
pub fn doorleaf32_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOORLEAF32").map_or(true, |v| v != "0"))
}

/// world32: the same plausible-leaf rule as stilwater doors.rs `extract` (mesh-local bounds of the
/// instance's mesh: 0.5-2.0 m wide, 1.6-3.4 m tall, < 0.45 m thick, hinge = origin at one end).
/// Only those leaves are cut out of the chunk and swung; every other door keeps its collider.
pub fn door_leaf_ok(data: &[u8], l: &Layout, inst: usize) -> bool {
    door_leaf_dims(data, l, inst).is_some_and(|(w, h, t, hinge_end)| (0.5..2.0).contains(&w) && (1.6..3.4).contains(&h) && t < 0.45 && hinge_end.abs() < 0.2)
}

/// door32: mesh-local bounds of a door instance: (width x, height y, thickness z, hinge end x).
pub fn door_leaf_dims(data: &[u8], l: &Layout, inst: usize) -> Option<(f32, f32, f32, f32)> {
    let a = l.instances_at + 112 * inst;
    let mesh = data.get(a + 104..a + 108).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)?;
    let m = l.meshes.get(mesh)?;
    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
    for s in &m.submeshes {
        let Some(vb) = l.vbs.get(s.vb as usize) else { continue };
        let (Ok(ib), Ok(vp)) = (read_ib(data, vb), read_positions(data, vb)) else { continue };
        for &(first, count, _) in &s.batches {
            let (f, e) = (first as usize, (first as usize + count as usize).min(ib.len()));
            for &i in ib.get(f..e).unwrap_or_default() {
                if let Some(p) = vp.get(i as usize) {
                    for k in 0..3 {
                        lo[k] = lo[k].min(p[k]);
                        hi[k] = hi[k].max(p[k]);
                    }
                }
            }
        }
    }
    if lo[0] > hi[0] {
        return None;
    }
    let (w, h, t) = (hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
    let hinge_end = if hi[0].abs() > lo[0].abs() { lo[0] } else { hi[0] };
    Some((w, h, t, hinge_end))
}

/// col18: collision for rendered props without MOPP instance collision, see [`Extras`].
pub fn extract_extras(data: &[u8], l: &Layout) -> Result<Extras, Error> {
    let (co, cs) = l.collision;
    let blob = data.get(co..co + cs).ok_or_else(|| Error::Invalid("collision blob outside the file".into()))?;
    let blocks = mopp::blocks(blob)?;
    let render_skip = sr_chunk::skip_instance_flags();
    // instance -> static record name
    let mut names: HashMap<usize, String> = HashMap::new();
    let mut swing_doors = swing_door_instances(data, l); // world26
    swing_doors.extend(sr_chunk::movers::instances(data, l)); // mover185: scripted moving objects carry their own collider
    for s in &l.static_records {
        if let Some(b) = data.get(s.at + 60..s.at + 64) {
            let i = i32::from_be_bytes([b[0], b[1], b[2], b[3]]);
            if i >= 0 && (i as usize) < l.instance_count {
                names.insert(i as usize, s.name.clone());
            }
        }
    }
    let lotypes138 = if pole138_on() { lo_types138(data, l) } else { HashMap::new() }; // world138 POLE138
    let first_vb: Vec<Option<u32>> = l.meshes.iter().map(|m| m.submeshes.first().map(|s| s.vb)).collect();
    let mut seen: HashMap<Option<u32>, usize> = HashMap::new();
    let canonical: Vec<usize> = first_vb.iter().enumerate().map(|(i, v)| *seen.entry(*v).or_insert(i)).collect();
    let has_shape = |mesh: usize| canonical.get(mesh).is_some_and(|&c| blocks.get(c).is_some_and(|b| !b.code.is_empty()) && c < l.meshes.len());

    let mut ibs: Vec<Option<Vec<u16>>> = vec![None; l.vbs.len()];
    let mut pos: Vec<Option<Vec<[f32; 3]>>> = vec![None; l.vbs.len()];
    let mut shapes: HashMap<usize, Vec<([u16; 3], usize)>> = HashMap::new();
    let mut out = Extras::default();
    for ii in 0..l.instance_count {
        let a = l.instances_at + 112 * ii;
        let rd = |o: usize| -> Result<u32, Error> {
            data.get(a + o..a + o + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
                .ok_or_else(|| Error::Invalid("instance table outside the file".into()))
        };
        let f = |o: usize| rd(o).map(f32::from_bits);
        let mesh = rd(104)? as usize;
        let flags = rd(108)?;
        if flags & render_skip != 0 || flags & sr_chunk::INSTANCE_PROXY_SHELL == sr_chunk::INSTANCE_PROXY_SHELL {
            continue;
        }
        let shape = has_shape(mesh);
        // drive35 (debug): STILWATER_COL35_NEAR=x,z[,r] lists EVERY instance within r m (also the MOPP ones in `extract`).
        if let Ok(v) = std::env::var("STILWATER_COL35_NEAR") {
            let q: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            if let (Some(&x), Some(&z), Ok(px), Ok(py), Ok(pz)) = (q.first(), q.get(1), f(4), f(8), f(12)) {
                if ((-px - x).powi(2) + (pz - z).powi(2)).sqrt() < q.get(2).copied().unwrap_or(4.0) {
                    eprintln!("drive35 col near: inst {ii} '{}' flags {flags:#x} at ({:.1},{:.1},{:.1}) mesh {mesh} shape {shape}", names.get(&ii).map_or("?", |n| n.as_str()), -px, py, pz);
                }
            }
        }
        if flags & INSTANCE_NO_COLLISION_MASK == 0 && shape {
            continue; // already in `extract`
        }
        if swing_doors.contains(&ii) {
            continue; // world26: swing door (stilwater doors.rs), no static collider
        }
        // render55: a breakable fence too big for a knockable prop keeps its soft collider (no ghost for people)
        let big_fence = flags & INSTANCE_NO_COLLISION_MASK & !0x3 == 0
            && flags & 0x2 != 0
            && names.get(&ii).is_some_and(|n| fence55_mass(&n.to_ascii_lowercase()).is_some())
            && l.meshes.get(mesh).is_some_and(|m| !fence55_fits([m.bbox_max[0] - m.bbox_min[0], m.bbox_max[1] - m.bbox_min[1], m.bbox_max[2] - m.bbox_min[2]]));
        // world138 POLE138: retail Streetlight / fence-post types are knockable props (props_dyn), no static collider
        if flags & INSTANCE_NO_COLLISION_MASK & !0x3 == 0 && flags & 0x2 != 0 && pole138_on()
            && l.meshes.get(mesh).is_some_and(|m| pole138_kind(lotypes138.get(&ii).map(String::as_str), [m.bbox_max[0] - m.bbox_min[0], m.bbox_max[1] - m.bbox_min[1], m.bbox_max[2] - m.bbox_min[2]]).is_some()) {
            continue;
        }
        let Some(solid) = (if big_fence { Some(false) } else { extra_class(flags, names.get(&ii).map(String::as_str)) }) else { continue };
        let Some(m) = l.meshes.get(mesh) else { continue };
        let p = [f(4)?, f(8)?, f(12)?];
        let r = [[f(16)?, f(20)?, f(24)?], [f(28)?, f(32)?, f(36)?], [f(40)?, f(44)?, f(48)?]];
        if p.iter().chain(r.iter().flatten()).any(|v| !v.is_finite()) {
            continue;
        }
        // world26 (debug): STILWATER_COL18_NEAR=x,z (engine space) lists the col18 extras within 4 m.
        if let Ok(v) = std::env::var("STILWATER_COL18_NEAR") {
            let q: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect();
            if q.len() >= 2 && ((-p[0] - q[0]).powi(2) + (p[2] - q[1]).powi(2)).sqrt() < q.get(2).copied().unwrap_or(4.0) {
                eprintln!("world26 col18 near: inst {ii} '{}' solid {solid} flags {flags:#x} at ({:.1},{:.1},{:.1}) mesh {mesh} shape {shape}", names.get(&ii).map_or("?", |n| n.as_str()), -p[0], p[1], p[2]);
            }
        }
        let world = |v: [f32; 3]| -> [f32; 3] {
            [
                v[0] * r[0][0] + v[1] * r[1][0] + v[2] * r[2][0] + p[0],
                v[0] * r[0][1] + v[1] * r[1][1] + v[2] * r[2][1] + p[1],
                v[0] * r[0][2] + v[1] * r[1][2] + v[2] * r[2][2] + p[2],
            ]
        };
        if shape {
            // Canonical MOPP shape (utility poles, some lamp posts / fences).
            let c = canonical[mesh];
            let cm = &l.meshes[c];
            let Some(s0) = cm.submeshes.first() else { continue };
            let vi = s0.vb as usize;
            let Some(vb) = l.vbs.get(vi) else { continue };
            if ibs[vi].is_none() {
                ibs[vi] = Some(read_ib(data, vb)?);
            }
            if pos[vi].is_none() {
                pos[vi] = Some(read_positions(data, vb)?);
            }
            if !shapes.contains_key(&c) {
                let ib = ibs[vi].as_deref().unwrap_or_default();
                let mut keys = mopp::keys(blocks[c].code)?;
                keys.sort_unstable();
                keys.dedup();
                let mut tris = Vec::new();
                for k in keys {
                    let (bi, at) = ((k >> 16) as usize, (k & 0xFFFF) as usize);
                    let Some(&(first, count, mat)) = s0.batches.get(bi) else { continue };
                    let first = first as usize;
                    if !(at >= first && at + 2 < first + count as usize && at + 2 < ib.len()) {
                        continue;
                    }
                    let [x, y, z] = [ib[at], ib[at + 1], ib[at + 2]];
                    if x == y || y == z || x == z || [x, y, z].iter().any(|&v| v as usize >= vb.vertex_count) {
                        continue;
                    }
                    tris.push((if (at - first) % 2 == 0 { [x, y, z] } else { [x, z, y] }, mat as usize));
                }
                shapes.insert(c, tris);
            }
            let vp = pos[vi].as_deref().unwrap_or_default();
            let flip = dot(r[0], cross(r[1], r[2])) >= 0.0;
            let dst = if solid { &mut out.solid } else { &mut out.soft };
            for (t, _) in &shapes[&c] {
                let base = dst.vertices.len() as u32;
                for &v in t {
                    let w = world(vp.get(v as usize).copied().unwrap_or_default());
                    dst.vertices.push([-w[0], w[1], w[2]]);
                }
                dst.triangles.push(if flip { [base, base + 2, base + 1] } else { [base, base + 1, base + 2] });
                dst.materials.push(0);
                dst.flags.push(TRI_PROP);
                dst.instances.push(ii as u32);
            }
            out.mopp_instances += 1;
            continue;
        }
        // Footprint box from the render vertices (local game space).
        let mut local: Vec<[f32; 3]> = Vec::new();
        let mut strips: Vec<[[f32; 3]; 3]> = Vec::new(); // roads54: render triangles (local) for loose footprints
        for s in &m.submeshes {
            let vi = s.vb as usize;
            let Some(vb) = l.vbs.get(vi) else { continue };
            if ibs[vi].is_none() {
                ibs[vi] = Some(read_ib(data, vb)?);
            }
            if pos[vi].is_none() {
                pos[vi] = Some(read_positions(data, vb)?);
            }
            let (ib, vp) = (ibs[vi].as_deref().unwrap_or_default(), pos[vi].as_deref().unwrap_or_default());
            for &(first, count, _) in &s.batches {
                let (a0, e) = (first as usize, (first as usize + count as usize).min(ib.len()));
                for &i in ib.get(a0..e).unwrap_or_default() {
                    if let Some(&v) = vp.get(i as usize) {
                        local.push(v);
                    }
                }
                if roadcol54_on() {
                    // render batches are strips (see `extract`): one triangle per index window, degenerates skipped
                    for at in a0..e.saturating_sub(2) {
                        let t = [ib[at], ib[at + 1], ib[at + 2]];
                        if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                            continue;
                        }
                        if let (Some(&a), Some(&b), Some(&c)) = (vp.get(t[0] as usize), vp.get(t[1] as usize), vp.get(t[2] as usize)) {
                            strips.push(if (at - a0) % 2 == 0 { [a, b, c] } else { [a, c, b] });
                        }
                    }
                }
            }
        }
        if local.is_empty() {
            continue;
        }
        let min_y = local.iter().map(|v| v[1]).fold(f32::MAX, f32::min);
        let max_y = local.iter().map(|v| v[1]).fold(f32::MIN, f32::max);
        let top = max_y.min(min_y + 3.0);
        let (mut mn, mut mx) = ([f32::MAX; 2], [f32::MIN; 2]);
        for v in local.iter().filter(|v| v[1] <= min_y + 3.0) {
            mn = [mn[0].min(v[0]), mn[1].min(v[2])];
            mx = [mx[0].max(v[0]), mx[1].max(v[2])];
        }
        let (w, d, h) = (mx[0] - mn[0], mx[1] - mn[1], top - min_y);
        if h < 0.25 || (w.max(d) < 0.2 && h < 0.6) || w.max(d) > 150.0 {
            out.skipped_small += 1;
            continue;
        }
        // roads54: a footprint box that the mesh fills only loosely (freeway exit-sign gantries and
        // MUSCI1A_Sign* billboards on two legs = a 20-50 m box across the whole carriageway, L-shaped fences =
        // a box over the yard, fallen trees lying diagonally, plane / train / boat props) is an invisible
        // wall. Those get the instance's own render triangles (lower 3 m) as collider instead: collision =
        // what is drawn. Tight boxes (posts, benches, hydrants, straight fences, car husks) stay boxes.
        // out/roadcol54/scan.txt (roadcol54_scan). STILWATER_ROADCOL54=0 = old (always the box).
        if roadcol54_on() && !strips.is_empty() && w * d > 4.0 && footprint_fill(&strips, mn, mx, min_y + 3.0) < LOOSE_FILL {
            let dst = if solid { &mut out.solid } else { &mut out.soft };
            let flip = dot(r[0], cross(r[1], r[2])) >= 0.0;
            for t in strips.iter().filter(|t| t.iter().any(|v| v[1] <= min_y + 3.0)) {
                let base = dst.vertices.len() as u32;
                for v in t {
                    let q = world(*v);
                    dst.vertices.push([-q[0], q[1], q[2]]);
                }
                dst.triangles.push(if flip { [base, base + 2, base + 1] } else { [base, base + 1, base + 2] });
                dst.materials.push(0);
                dst.flags.push(TRI_PROP);
                dst.instances.push(ii as u32);
            }
            out.tri_instances += 1;
            continue;
        }
        // Thin panels (fences): give them at least 8 cm thickness.
        let grow = |lo: f32, hi: f32| if hi - lo < 0.08 { let c = (lo + hi) * 0.5; (c - 0.04, c + 0.04) } else { (lo, hi) };
        let (x0, x1) = grow(mn[0], mx[0]);
        let (z0, z1) = grow(mn[1], mx[1]);
        let mut corners = [[0.0f32; 3]; 8];
        for (i, c) in corners.iter_mut().enumerate() {
            let lp = [if i & 1 != 0 { x1 } else { x0 }, if i & 2 != 0 { top } else { min_y }, if i & 4 != 0 { z1 } else { z0 }];
            *c = world(lp);
        }
        push_box(if solid { &mut out.solid } else { &mut out.soft }, corners, ii as u32);
        out.box_instances += 1;
    }
    out.solid.push_bounds();
    out.soft.push_bounds();
    Ok(out)
}

/// col18: a solid box (engine space, axis aligned) appended to `out`, e.g. a tree trunk.
pub fn push_aabb(out: &mut CollisionMesh, min: [f32; 3], max: [f32; 3]) {
    let mut corners = [[0.0f32; 3]; 8];
    for (i, c) in corners.iter_mut().enumerate() {
        // push_box mirrors x back: give game-space corners.
        let x = if i & 1 != 0 { max[0] } else { min[0] };
        *c = [-x, if i & 2 != 0 { max[1] } else { min[1] }, if i & 4 != 0 { max[2] } else { min[2] }];
    }
    push_box(out, corners, u32::MAX);
}

/// col18: append `b` to `a` (vertex indices offset).
pub fn append(a: &mut CollisionMesh, b: &CollisionMesh) {
    let base = a.vertices.len() as u32;
    a.vertices.extend_from_slice(&b.vertices);
    a.triangles.extend(b.triangles.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
    a.materials.extend_from_slice(&b.materials);
    a.flags.extend_from_slice(&b.flags);
    a.instances.extend_from_slice(&b.instances);
    a.push_bounds();
}

#[cfg(test)]
mod roads54_tests {
    use super::footprint_fill;

    fn quad(x0: f32, z0: f32, x1: f32, z1: f32) -> [[[f32; 3]; 3]; 2] {
        [[[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1]], [[x0, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1]]]
    }

    /// roads54: a filled slab is tight; two legs 20 m apart (sign gantry) and an L-shaped fence are loose.
    #[test]
    fn footprint_fill_tight_vs_loose() {
        let slab: Vec<_> = quad(0.0, 0.0, 4.0, 2.0).to_vec();
        assert!(footprint_fill(&slab, [0.0, 0.0], [4.0, 2.0], 3.0) > 0.9);
        let mut legs: Vec<_> = quad(0.0, 0.0, 0.5, 0.5).to_vec();
        legs.extend(quad(19.5, 0.0, 20.0, 0.5));
        legs.extend(quad(0.0, 9.5, 0.5, 10.0));
        legs.extend(quad(19.5, 9.5, 20.0, 10.0));
        assert!(footprint_fill(&legs, [0.0, 0.0], [20.0, 10.0], 3.0) < 0.1);
        let mut l: Vec<_> = quad(0.0, 0.0, 12.0, 0.1).to_vec();
        l.extend(quad(0.0, 0.0, 0.1, 8.0));
        assert!(footprint_fill(&l, [0.0, 0.0], [12.0, 8.0], 3.0) < 0.3);
        // geometry above the cut does not count
        let high: Vec<_> = quad(0.0, 0.0, 4.0, 2.0).iter().map(|t| t.map(|v| [v[0], 5.0, v[2]])).collect();
        assert!(footprint_fill(&high, [0.0, 0.0], [4.0, 2.0], 3.0) < 0.01);
    }
}
