// SPDX-License-Identifier: Apache-2.0
use crate::error::{PropError, Result};
use crate::math::{aabb_corners, mirror_point, transform_point};
use glam::Mat4;
use sr_chunk::layout::{Layout, MeshLayout, SubmeshLayout, VbLayout};
use std::collections::HashSet;
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb { pub min: [f32; 3], pub max: [f32; 3] }

impl Default for Aabb { fn default() -> Self { Self::empty() } }

impl Aabb {
    pub fn empty() -> Self { Self { min: [f32::INFINITY; 3], max: [f32::NEG_INFINITY; 3] } }
    pub fn from_points(points: impl IntoIterator<Item = [f32; 3]>) -> Self {
        let mut out = Self::empty();
        for p in points { out.include(p); }
        out
    }
    pub fn include(&mut self, p: [f32; 3]) {
        for i in 0..3 { self.min[i] = self.min[i].min(p[i]); self.max[i] = self.max[i].max(p[i]); }
    }
    pub fn is_valid(&self) -> bool { self.min.iter().all(|v| v.is_finite()) && self.max.iter().all(|v| v.is_finite()) }
    pub fn transformed(&self, matrix: Mat4) -> Self { Self::from_points(aabb_corners(self.min, self.max).into_iter().map(|p| transform_point(matrix, p))) }
    pub fn intersects(&self, other: &Self) -> bool { (0..3).all(|i| self.min[i] <= other.max[i] && self.max[i] >= other.min[i]) }
    pub fn center(&self) -> [f32; 3] { [(self.min[0] + self.max[0]) * 0.5, (self.min[1] + self.max[1]) * 0.5, (self.min[2] + self.max[2]) * 0.5] }
    pub fn extent(&self) -> [f32; 3] { [(self.max[0] - self.min[0]).max(0.0), (self.max[1] - self.min[1]).max(0.0), (self.max[2] - self.min[2]).max(0.0)] }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollisionTriangle {
    pub vertices: [[f32; 3]; 3],
    pub surface_id: u16,
    pub shader_hash: u32,
    pub material_name_hash: u32,
    pub source_mesh: usize,
    pub source_key: u32,
}

#[derive(Clone, Debug, Default)]
pub struct MeshCollision {
    pub mesh_index: usize,
    pub triangles: Vec<CollisionTriangle>,
    pub bounds: Aabb,
    pub unresolved_keys: usize,
    pub mopp: Option<MoppBlockInfo>,
}

#[derive(Clone, Debug, Default)]
pub struct MoppBlockInfo {
    pub version: u32,
    pub offset: [f32; 3],
    pub scale: f32,
    pub code_size: usize,
    pub terminal_count: usize,
}

#[derive(Clone, Debug)]
pub enum Collision {
    None,
    /// The triangles are mesh-local engine-space triangles.  Apply the
    /// enclosing `PropInstance::transform` to get world-space collision.
    Mesh(Arc<MeshCollision>),
    /// A conservative local box used when dynamic HKCM data is unavailable.
    Bounds(Aabb),
}

impl Default for Collision { fn default() -> Self { Self::None } }

impl Collision {
    pub fn is_empty(&self) -> bool { matches!(self, Self::None) || matches!(self, Self::Mesh(m) if m.triangles.is_empty()) }
    pub fn local_bounds(&self) -> Option<Aabb> { match self { Self::None => None, Self::Mesh(m) => m.bounds.is_valid().then_some(m.bounds), Self::Bounds(a) => a.is_valid().then_some(*a) } }
    pub fn world_bounds(&self, transform: Mat4) -> Option<Aabb> { self.local_bounds().map(|b| b.transformed(transform)) }
    pub fn triangles(&self) -> Option<&[CollisionTriangle]> { match self { Self::Mesh(m) => Some(&m.triangles), _ => None } }
    pub fn transformed_triangles(&self, transform: Mat4) -> Vec<CollisionTriangle> {
        let Some(triangles) = self.triangles() else { return Vec::new() };
        triangles.iter().map(|t| CollisionTriangle { vertices: t.vertices.map(|p| transform_point(transform, p)), ..*t }).collect()
    }
}

#[derive(Clone, Debug)]
struct MoppBlock<'a> {
    info: MoppBlockInfo,
    code: &'a [u8],
}

fn read_u16(data: &[u8], at: usize) -> Option<u16> { data.get(at..at.checked_add(2)?).map(|v| u16::from_be_bytes([v[0], v[1]])) }
fn read_u32(data: &[u8], at: usize) -> Option<u32> { data.get(at..at.checked_add(4)?).map(|v| u32::from_be_bytes([v[0], v[1], v[2], v[3]])) }
fn read_f32(data: &[u8], at: usize) -> Option<f32> { read_u32(data, at).map(f32::from_bits) }
fn align_rel(at: usize, base: usize, alignment: usize) -> Option<usize> { base.checked_add((at.checked_sub(base)? + alignment - 1) & !(alignment - 1)) }

fn parse_blocks(blob: &[u8]) -> Result<Vec<MoppBlock<'_>>> {
    let mut blocks = Vec::new();
    let mut at = 0usize;
    while at < blob.len() {
        let header = blob.get(at..at + 28).ok_or_else(|| PropError::Collision(format!("truncated MOPP header at {at:#x}")))?;
        if header.get(0..4) != Some(b"PPOM") { return Err(PropError::Collision(format!("MOPP magic at {at:#x}"))); }
        let version = read_u32(blob, at + 4).ok_or_else(|| PropError::Collision("MOPP version".into()))?;
        let offset = [read_f32(blob, at + 8), read_f32(blob, at + 12), read_f32(blob, at + 16)];
        let offset = match offset { [Some(x), Some(y), Some(z)] => [x, y, z], _ => return Err(PropError::Collision("MOPP quantization header".into())) };
        let scale = read_f32(blob, at + 20).ok_or_else(|| PropError::Collision("MOPP scale".into()))?;
        let code_size = read_u32(blob, at + 24).ok_or_else(|| PropError::Collision("MOPP code size".into()))? as usize;
        let code_at = at.checked_add(28).ok_or_else(|| PropError::Collision("MOPP overflow".into()))?;
        let code_end = code_at.checked_add(code_size).ok_or_else(|| PropError::Collision("MOPP code overflow".into()))?;
        let code = blob.get(code_at..code_end).ok_or_else(|| PropError::Collision(format!("MOPP code outside blob at {at:#x}")))?;
        blocks.push(MoppBlock { info: MoppBlockInfo { version, offset, scale, code_size, terminal_count: 0 }, code });
        let next = align_rel(code_end, 0, 64).ok_or_else(|| PropError::Collision("MOPP alignment".into()))?;
        if next <= at { return Err(PropError::Collision("MOPP cursor did not advance".into())); }
        at = next;
    }
    Ok(blocks)
}

/// Every terminal key in a MOPP block (shared decoder in `sr-collision`, verified on all city chunks).
fn enumerate_keys(code: &[u8]) -> Result<Vec<u32>> {
    sr_collision::mopp::keys(code).map_err(|e| PropError::Collision(e.to_string()))
}

fn positions(data: &[u8], vb: &VbLayout) -> Result<Vec<[f32; 3]>> {
    let Some(at) = vb.vertex_offset else { return Ok(Vec::new()) };
    let mut out = Vec::with_capacity(vb.vertex_count);
    for i in 0..vb.vertex_count {
        let stride = i.checked_mul(vb.stride).ok_or_else(|| PropError::Collision("vertex stride overflow".into()))?;
        let p = at.checked_add(stride).ok_or_else(|| PropError::Collision("vertex offset overflow".into()))?;
        out.push([
            read_f32(data, p).ok_or_else(|| PropError::Collision("vertex x".into()))?,
            read_f32(data, p + 4).ok_or_else(|| PropError::Collision("vertex y".into()))?,
            read_f32(data, p + 8).ok_or_else(|| PropError::Collision("vertex z".into()))?,
        ]);
    }
    Ok(out)
}

fn indices(data: &[u8], vb: &VbLayout) -> Result<Vec<u16>> {
    let Some(at) = vb.index_offset else { return Ok(Vec::new()) };
    (0..vb.index_count).map(|i| read_u16(data, at + i * 2).ok_or_else(|| PropError::Collision("index buffer".into()))).collect()
}

fn material_metadata(layout: &Layout, data: &[u8], material: usize) -> (u32, u32) {
    let Some(m) = layout.materials.get(material) else { return (0, 0) };
    (read_u32(data, m.at).unwrap_or(0), read_u32(data, m.at + 4).unwrap_or(0))
}

fn resolve_key(data: &[u8], layout: &Layout, mesh: &MeshLayout, mesh_index: usize, key: u32, vertex_cache: &mut [Option<Vec<[f32; 3]>>], index_cache: &mut [Option<Vec<u16>>]) -> Option<CollisionTriangle> {
    let batch_index = (key >> 16) as usize;
    let absolute = (key & 0xffff) as usize;
    for sub in &mesh.submeshes {
        let vb_index = sub.vb as usize;
        let vb = layout.vbs.get(vb_index)?;
        let batch = sub.batches.get(batch_index)?;
        let first = batch.0 as usize;
        let count = batch.1 as usize;
        if absolute < first || absolute + 2 >= first + count { continue; }
        if vertex_cache[vb_index].is_none() { vertex_cache[vb_index] = positions(data, vb).ok(); }
        if index_cache[vb_index].is_none() { index_cache[vb_index] = indices(data, vb).ok(); }
        let pos = vertex_cache[vb_index].as_ref()?;
        let ib = index_cache[vb_index].as_ref()?;
        let p = absolute;
        let a = *ib.get(p)? as usize; let b = *ib.get(p + 1)? as usize; let c = *ib.get(p + 2)? as usize;
        if a == b || b == c || a == c || a >= pos.len() || b >= pos.len() || c >= pos.len() { return None; }
        let verts = [mirror_point(pos[a]), mirror_point(pos[b]), mirror_point(pos[c])];
        let (shader_hash, material_name_hash) = material_metadata(layout, data, batch.2 as usize);
        return Some(CollisionTriangle { vertices: verts, surface_id: batch.2, shader_hash, material_name_hash, source_mesh: mesh_index, source_key: key });
    }
    None
}

/// Decode one local collision mesh for every mesh entry.  The final chunk-wide
/// MOPP block is intentionally not interpreted: it is an instance broadphase,
/// not a triangle shape, and the instance flags are available from `sr-chunk`.
pub fn decode_mesh_collisions(data: &[u8], layout: &Layout) -> Result<Vec<Arc<MeshCollision>>> {
    let range = layout.collision.0..layout.collision.0.checked_add(layout.collision.1).ok_or_else(|| PropError::Collision("collision range overflow".into()))?;
    let blob = data.get(range).ok_or_else(|| PropError::Collision("collision range outside chunk".into()))?;
    let blocks = parse_blocks(blob)?;
    let mut out = Vec::with_capacity(layout.meshes.len());
    let mut vertex_cache: Vec<Option<Vec<[f32; 3]>>> = vec![None; layout.vbs.len()];
    let mut index_cache: Vec<Option<Vec<u16>>> = vec![None; layout.vbs.len()];
    for mesh_index in 0..layout.meshes.len() {
        let Some(block) = blocks.get(mesh_index) else { out.push(Arc::new(MeshCollision { mesh_index, ..Default::default() })); continue };
        let keys = enumerate_keys(block.code)?;
        let mut triangles = Vec::with_capacity(keys.len());
        let mut seen = HashSet::new();
        let mut unresolved = 0;
        for key in keys.iter().copied() {
            if !seen.insert(key) { continue; }
            if let Some(triangle) = resolve_key(data, layout, &layout.meshes[mesh_index], mesh_index, key, &mut vertex_cache, &mut index_cache) { triangles.push(triangle); } else { unresolved += 1; }
        }
        let bounds = Aabb::from_points(triangles.iter().flat_map(|t| t.vertices));
        let mut info = block.info.clone(); info.terminal_count = keys.len();
        out.push(Arc::new(MeshCollision { mesh_index, triangles, bounds, unresolved_keys: unresolved, mopp: Some(info) }));
    }
    Ok(out)
}

