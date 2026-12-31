// SPDX-License-Identifier: Apache-2.0
use crate::collision::{Aabb, CollisionTriangle, MeshCollision};
use crate::error::{PropError, Result};
use crate::math::{engine_transform, transform_point, Transform};
use sr_chunk::layout::Layout;
use std::sync::Arc;

/// One static collision shape placed by a chunk instance.  This is the safe
/// bridge to a physics crate: no Rapier type is required by `sr-props`.
#[derive(Clone, Debug)]
pub struct PlacedCollision {
    pub instance_index: usize,
    pub mesh_index: usize,
    pub transform: Transform,
    pub shape: Arc<MeshCollision>,
    pub world_bounds: Aabb,
}

#[derive(Clone, Debug, Default)]
pub struct CollisionScene {
    pub shapes: Vec<PlacedCollision>,
    pub skipped_instances: usize,
}

impl CollisionScene {
    pub fn triangle_count(&self) -> usize { self.shapes.iter().map(|s| s.shape.triangles.len()).sum() }
    pub fn bounds(&self) -> Option<Aabb> {
        let mut out = Aabb::empty();
        let mut any = false;
        for shape in &self.shapes {
            for p in crate::math::aabb_corners(shape.world_bounds.min, shape.world_bounds.max) {
                out.include(p); any = true;
            }
        }
        any.then_some(out)
    }
    pub fn query(&self, area: Aabb) -> impl Iterator<Item = &PlacedCollision> { self.shapes.iter().filter(move |s| s.world_bounds.intersects(&area)) }
    pub fn triangles_in(&self, area: Aabb) -> impl Iterator<Item = CollisionTriangle> + '_ {
        self.shapes.iter().filter(move |s| s.world_bounds.intersects(&area)).flat_map(move |s| s.shape.triangles.iter().map(move |t| CollisionTriangle { vertices: t.vertices.map(|p| transform_point(s.transform.matrix, p)), ..*t }))
    }
}

/// Build static chunk collision using the verified canonical-instance rule.
/// The final chunk-wide MOPP is a broadphase and is intentionally not needed:
/// a streamed physics scene can use the returned per-instance shapes directly.
pub fn build_static_collision(parsed: &sr_chunk::Chunk, layout: &Layout, meshes: &[Arc<MeshCollision>]) -> CollisionScene {
    let mut first_by_vb = std::collections::HashMap::<u32, usize>::new();
    for (i, mesh) in layout.meshes.iter().enumerate() {
        if let Some(sub) = mesh.submeshes.first() { first_by_vb.entry(sub.vb).or_insert(i); }
    }
    let mut scene = CollisionScene::default();
    for (instance_index, instance) in parsed.instances.iter().enumerate() {
        if instance.flags & 0x4c7 != 0 { scene.skipped_instances += 1; continue; }
        let Some(mesh_layout) = layout.meshes.get(instance.mesh) else { scene.skipped_instances += 1; continue };
        let Some(sub) = mesh_layout.submeshes.first() else { scene.skipped_instances += 1; continue };
        let canonical = *first_by_vb.get(&sub.vb).unwrap_or(&instance.mesh);
        let Some(shape) = meshes.get(canonical).filter(|m| !m.triangles.is_empty()).cloned() else { scene.skipped_instances += 1; continue };
        let transform = instance_transform(instance.position, instance.rotation);
        let Some(local) = shape.bounds.is_valid().then_some(shape.bounds) else { scene.skipped_instances += 1; continue };
        scene.shapes.push(PlacedCollision { instance_index, mesh_index: canonical, world_bounds: local.transformed(transform.matrix), transform, shape });
    }
    scene
}

fn instance_transform(position: [f32; 3], rotation: [[f32; 3]; 3]) -> Transform { engine_transform(position, rotation, 1.0) }

/// File-side static records retain several fields which `sr-chunk` correctly
/// leaves opaque.  This view makes them available for mover correlation and
/// diagnostics without assigning them game semantics.
#[derive(Clone, Debug)]
pub struct StaticRecordRaw {
    pub bounds_game: Aabb,
    pub flags: u32,
    pub instance_index: i32,
    pub unknown_36: u32,
    pub unknown_40: u32,
    pub unknown_44: u32,
    pub unknown_48: u32,
    pub unknown_52: u32,
    pub unknown_56: u32,
    pub unknown_64: u32,
    pub unknown_68: u32,
    pub unknown_72: u32,
    pub unknown_76: u32,
}

pub fn parse_static_records(data: &[u8], layout: &Layout) -> Result<Vec<StaticRecordRaw>> {
    layout.static_records.iter().map(|record| {
        let at = record.at;
        let f = |o: usize| -> Result<f32> {
            let end = at.checked_add(o + 4).ok_or_else(|| PropError::Invalid("static record offset".into()))?;
            let b = data.get(at + o..end).ok_or_else(|| PropError::Invalid("static record outside chunk".into()))?;
            Ok(f32::from_bits(u32::from_be_bytes([b[0], b[1], b[2], b[3]])))
        };
        let u = |o: usize| -> Result<u32> {
            let end = at.checked_add(o + 4).ok_or_else(|| PropError::Invalid("static record offset".into()))?;
            let b = data.get(at + o..end).ok_or_else(|| PropError::Invalid("static record outside chunk".into()))?;
            Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        };
        Ok(StaticRecordRaw { bounds_game: Aabb { min: [f(0)?, f(4)?, f(8)?], max: [f(16)?, f(20)?, f(24)?] }, flags: u(32)?, instance_index: u(60)? as i32, unknown_36: u(36)?, unknown_40: u(40)?, unknown_44: u(44)?, unknown_48: u(48)?, unknown_52: u(52)?, unknown_56: u(56)?, unknown_64: u(64)?, unknown_68: u(68)?, unknown_72: u(72)?, unknown_76: u(76)? })
    }).collect()
}

/// Convert an engine-space collision triangle to a compact triangle array for
/// a backend upload.  The source winding is preserved after the X mirror done
/// by the local MOPP decoder.
pub fn flatten_world_triangles(shape: &PlacedCollision) -> Vec<[f32; 9]> {
    shape.shape.triangles.iter().map(|t| {
        let a = t.vertices.map(|p| transform_point(shape.transform.matrix, p));
        [a[0][0], a[0][1], a[0][2], a[1][0], a[1][1], a[1][2], a[2][0], a[2][1], a[2][2]]
    }).collect()
}

