// SPDX-License-Identifier: Apache-2.0
use crate::collision::{CollisionTriangle, MeshCollision};

/// Engine-level surface classes used by footstep, tire, and impact adapters.
/// Only water's shader hash is a chunk-format fact; name-based classes are
/// deliberately marked heuristic in [`SurfaceMaterial::heuristic`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceKind { Water, Asphalt, Concrete, Metal, Glass, Wood, Grass, Dirt, Carpet, Plastic, Unknown }

#[derive(Clone, Debug)]
pub struct SurfaceMaterial {
    pub kind: SurfaceKind,
    pub shader_hash: u32,
    pub material_name_hash: u32,
    pub texture_name: Option<String>,
    pub friction: f32,
    pub restitution: f32,
    pub heuristic: bool,
}

impl SurfaceMaterial {
    pub fn from_collision(triangle: &CollisionTriangle, texture_name: Option<&str>) -> Self {
        let (kind, heuristic) = classify(triangle.shader_hash, texture_name);
        let (friction, restitution) = match kind {
            SurfaceKind::Water => (0.05, 0.0),
            SurfaceKind::Glass => (0.25, 0.2),
            SurfaceKind::Metal => (0.65, 0.1),
            SurfaceKind::Plastic => (0.45, 0.05),
            SurfaceKind::Grass | SurfaceKind::Dirt => (0.75, 0.0),
            _ => (0.8, 0.0),
        };
        Self { kind, shader_hash: triangle.shader_hash, material_name_hash: triangle.material_name_hash, texture_name: texture_name.map(str::to_owned), friction, restitution, heuristic }
    }
}

pub fn classify(shader_hash: u32, texture_name: Option<&str>) -> (SurfaceKind, bool) {
    if shader_hash == 0xF491_70DF { return (SurfaceKind::Water, false); }
    let Some(name) = texture_name else { return (SurfaceKind::Unknown, true) };
    let n = name.to_ascii_lowercase();
    let rules: &[(&str, SurfaceKind)] = &[
        ("asphalt", SurfaceKind::Asphalt), ("road", SurfaceKind::Asphalt), ("concrete", SurfaceKind::Concrete),
        ("brick", SurfaceKind::Concrete), ("metal", SurfaceKind::Metal), ("steel", SurfaceKind::Metal),
        ("glass", SurfaceKind::Glass), ("wood", SurfaceKind::Wood), ("grass", SurfaceKind::Grass),
        ("dirt", SurfaceKind::Dirt), ("sand", SurfaceKind::Dirt), ("carpet", SurfaceKind::Carpet),
        ("plastic", SurfaceKind::Plastic),
    ];
    rules.iter().find(|(needle, _)| n.contains(needle)).map(|(_, kind)| (*kind, true)).unwrap_or((SurfaceKind::Unknown, true))
}

pub fn summarize_mesh(mesh: &MeshCollision, texture_names: impl Fn(usize) -> Option<String>) -> Vec<SurfaceMaterial> {
    mesh.triangles.iter().map(|t| SurfaceMaterial::from_collision(t, texture_names(t.surface_id as usize).as_deref())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn water_shader_is_not_heuristic() { assert_eq!(classify(0xF491_70DF, None), (SurfaceKind::Water, false)); }
    #[test]
    fn texture_class_is_heuristic() { assert_eq!(classify(0, Some("A01_concrete01_co.tga")), (SurfaceKind::Concrete, true)); }
}

