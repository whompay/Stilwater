// SPDX-License-Identifier: Apache-2.0
//! Skin weights in character meshes (`.cmesh_xbox2`, decoded by `sr_formats::mesh`).
//!
//! Skinned vertex layout (verified on the cloud cmesh set, see docs/sr-anim.md):
//! float3 position (+0), 4 x u8 bone weights (+12, summing to 255), 4 x u8 bone
//! indices (+16), packed normal (+20), packed tangent (+24), then the `attributes`
//! dwords (UV sets etc.). A LOD is skinned when `stride - 4 * attributes == 28`
//! (unskinned meshes have a 20-byte fixed part). Bone indices index the rig's bone
//! list directly. The mesh is in the rig's bind pose but X-mirrored relative to the
//! rig, so skin with `crate::mesh_skinning_matrices` (verified on pc_body.cmesh).

use sr_formats::mesh::Lod;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkinVertex {
    pub weights: [u8; 4],
    pub bones: [u8; 4],
}

impl SkinVertex {
    /// Weights normalised to sum 1.
    pub fn weights_f32(&self) -> [f32; 4] {
        let s: u32 = self.weights.iter().map(|&w| w as u32).sum();
        let s = if s == 0 { 1.0 } else { s as f32 };
        self.weights.map(|w| w as f32 / s)
    }
}

/// True when the LOD's vertices carry weights and indices.
pub fn is_skinned(lod: &Lod) -> bool {
    lod.stride as isize - 4 * lod.attributes as isize == 28
}

/// Skin data of every vertex of `lod` in `data` (the whole cmesh file), or None if
/// the LOD is not skinned or its vertex buffer is out of range.
pub fn skin_vertices(data: &[u8], lod: &Lod) -> Option<Vec<SkinVertex>> {
    if !is_skinned(lod) {
        return None;
    }
    let end = lod.vertex_offset.checked_add(lod.vertex_count.checked_mul(lod.stride)?)?;
    if end > data.len() {
        return None;
    }
    Some(
        (0..lod.vertex_count)
            .map(|v| {
                let b = lod.vertex_offset + v * lod.stride;
                SkinVertex {
                    weights: data[b + 12..b + 16].try_into().unwrap(),
                    bones: data[b + 16..b + 20].try_into().unwrap(),
                }
            })
            .collect(),
    )
}
