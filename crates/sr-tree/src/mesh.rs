// SPDX-License-Identifier: Apache-2.0
//! `.spt_xbox2` header, stream descriptors, and triangle conversion.

use glam::{Vec2, Vec3};

use crate::error::{Error, f32, text64, u16, u32};

const MAGIC: u32 = u32::from_be_bytes(*b"TREE");
const DESCRIPTOR_SCAN_START: usize = 0x3000;
const DESCRIPTOR_SCAN_END: usize = 0x3c00;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MeshKind {
    Branches,
    Fronds,
    /// Leaf cards, LOD 0 (the full set).
    Leaves,
    /// Leaf cards of a lower LOD (fewer, larger cards: `extra[4]` is the
    /// card size factor, 1.45 / 1.9 in the retail trees). Streams 3 and 4.
    /// (Earlier taken for the distant billboard; the impostor images are in
    /// the leaf atlas, not in a stream.)
    LeafLod,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Primitive {
    TriangleStrip,
    TriangleList,
}

#[derive(Clone, Copy, Debug)]
pub struct TreeVertex {
    pub position: Vec3,
    pub normal: Vec3,
    /// The values are copied from the stream's float coordinate fields.  The
    /// 48-byte streams use atlas-space values in the shipped assets; callers
    /// that need normalized UVs should apply their PEG texture dimensions.
    pub uv: Vec2,
    /// The floats after the normal (stride 48: 6, stride 36: 3, rest 0).
    /// Fronds and leaves: [0] 0, [1] wind matrix index, [2] wind weight
    /// (grows towards the tips); leaves also [3] corner index 0..47 into
    /// [`TreeAsset::leaf_corners`] (card shape * 4 + corner), [4] card size
    /// factor of the LOD (1.0 for LOD 0), [5] leaf map 0..3. Branches: [0..6]
    /// two unit vectors (tangent frame, unused here).
    pub extra: [f32; 6],
}

#[derive(Clone, Debug)]
pub struct TreeMesh {
    pub kind: MeshKind,
    pub primitive: Primitive,
    pub vertices: Vec<TreeVertex>,
    pub indices: Vec<u32>,
    pub index_count_on_disk: u32,
    pub vertex_stride: u32,
    pub vertex_offset: u32,
    pub index_offset: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

#[derive(Clone, Debug)]
pub struct TreeAsset {
    pub version: u32,
    pub declared_header_size: u32,
    pub source_name: String,
    pub tree_name: String,
    pub bark_texture: String,
    pub leaf_texture: String,
    pub bounds: Aabb,
    /// 48 leaf card corner offsets (model units, at 0x140, float4 each):
    /// 12 card shapes x 4 corners, corner order (+x,+y) (-x,+y) (-x,-y) (+x,-y).
    /// The game's vertex shader adds them to the card centre (all 4 vertices
    /// of a leaf quad share the centre position).
    pub leaf_corners: Vec<Vec3>,
    pub meshes: Vec<TreeMesh>,
}

#[derive(Clone, Copy, Debug)]
struct Descriptor {
    index_count: u32,
    vertex_count: u32,
    stride: u32,
    vertex_offset: u32,
    index_offset: u32,
}

fn descriptor_at(data: &[u8], offset: usize) -> Option<Descriptor> {
    let index_count = u32(data, offset, "mesh descriptor").ok()?;
    let vertex_count = u32(data, offset + 4, "mesh descriptor").ok()?;
    let stride = u32(data, offset + 8, "mesh descriptor").ok()?;
    let vertex_offset = u32(data, offset + 12, "mesh descriptor").ok()?;
    let index_offset = u32(data, offset + 16, "mesh descriptor").ok()?;
    if !(3..=0x20_000).contains(&index_count)
        || !(3..=0x20_000).contains(&vertex_count)
        || !matches!(stride, 36 | 48)
        || vertex_offset < 0x100
        || index_offset < 0x100
    {
        return None;
    }
    let vertex_end = (vertex_offset as usize)
        .checked_add((vertex_count as usize).checked_mul(stride as usize)?)?;
    let index_end = (index_offset as usize).checked_add((index_count as usize).checked_mul(2)?)?;
    // Retail streams place the index buffer immediately after their vertex
    // buffer.  Requiring that relationship rejects unrelated five-word
    // metadata records that happen to contain plausible counts/strides.
    if vertex_end > data.len()
        || index_end > data.len()
        || index_offset < vertex_offset
        || (index_offset as usize) < vertex_end
    {
        return None;
    }
    for sample in 0..vertex_count.min(4) as usize {
        let at = vertex_offset as usize + sample * stride as usize;
        for axis in 0..3 {
            let value = f32(data, at + axis * 4, "tree vertex").ok()?;
            if !value.is_finite() || value.abs() > 10_000.0 {
                return None;
            }
        }
    }
    Some(Descriptor {
        index_count,
        vertex_count,
        stride,
        vertex_offset,
        index_offset,
    })
}

fn descriptors(data: &[u8]) -> Vec<Descriptor> {
    let end = data.len().min(DESCRIPTOR_SCAN_END);
    let mut found = Vec::new();
    for offset in (DESCRIPTOR_SCAN_START..end.saturating_sub(20)).step_by(4) {
        let Some(candidate) = descriptor_at(data, offset) else {
            continue;
        };
        if found.iter().any(|old: &Descriptor| {
            old.vertex_offset == candidate.vertex_offset
                && old.index_offset == candidate.index_offset
        }) {
            continue;
        }
        found.push(candidate);
    }
    found.sort_by_key(|descriptor| descriptor.vertex_offset);
    found
}

fn vertex(data: &[u8], descriptor: Descriptor, index: usize) -> Result<TreeVertex, Error> {
    let at = descriptor.vertex_offset as usize + index * descriptor.stride as usize;
    let position = Vec3::new(
        f32(data, at, "tree vertex")?,
        f32(data, at + 4, "tree vertex")?,
        f32(data, at + 8, "tree vertex")?,
    );
    let normal = Vec3::new(
        f32(data, at + 12, "tree normal")?,
        f32(data, at + 16, "tree normal")?,
        f32(data, at + 20, "tree normal")?,
    );
    let normal = if normal.is_finite() && normal.length_squared() > 1.0e-8 {
        normal.normalize()
    } else {
        Vec3::Y
    };
    let uv_at = if descriptor.stride == 36 {
        at + 28
    } else {
        at + 36
    };
    let n_extra = (descriptor.stride as usize - 24) / 4;
    let mut extra = [0.0f32; 6];
    for (k, e) in extra.iter_mut().enumerate().take(n_extra.min(6)) {
        *e = f32(data, at + 24 + k * 4, "tree vertex extra")?;
    }
    let uv = Vec2::new(
        f32(data, uv_at, "tree UV")?,
        f32(data, uv_at + 4, "tree UV")?,
    );
    Ok(TreeVertex {
        position,
        normal,
        uv,
        extra,
    })
}

fn indices(data: &[u8], descriptor: Descriptor, primitive: Primitive) -> Result<Vec<u32>, Error> {
    let mut raw = Vec::with_capacity(descriptor.index_count as usize);
    for index in 0..descriptor.index_count as usize {
        raw.push(u16(
            data,
            descriptor.index_offset as usize + index * 2,
            "tree index",
        )? as u32);
    }
    if raw.iter().any(|index| *index >= descriptor.vertex_count) {
        return Err(Error::Invalid {
            what: "tree index buffer",
            detail: format!(
                "index outside vertex range in stream at {:#x}",
                descriptor.index_offset
            ),
        });
    }
    let mut triangles = Vec::with_capacity(raw.len().saturating_sub(2) * 3);
    match primitive {
        Primitive::TriangleList => {
            for triangle in raw.chunks_exact(3) {
                if triangle[0] != triangle[1]
                    && triangle[1] != triangle[2]
                    && triangle[0] != triangle[2]
                {
                    triangles.extend_from_slice(triangle);
                }
            }
        }
        Primitive::TriangleStrip => {
            for (triangle_index, triangle) in raw.windows(3).enumerate() {
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                if a == b || b == c || a == c || a == u32::MAX || b == u32::MAX || c == u32::MAX {
                    continue;
                }
                if triangle_index % 2 == 0 {
                    triangles.extend_from_slice(&[a, b, c]);
                } else {
                    triangles.extend_from_slice(&[b, a, c]);
                }
            }
        }
    }
    Ok(triangles)
}

/// Parse one `.spt_xbox2` asset from memory.
pub fn parse(data: &[u8]) -> Result<TreeAsset, Error> {
    let magic = u32(data, 0, "spt header")?;
    if magic != MAGIC {
        return Err(Error::Magic {
            what: "spt",
            found: magic,
            expected: MAGIC,
        });
    }
    let version = u32(data, 4, "spt header")?;
    if version != 0x67 {
        return Err(Error::Version(version));
    }
    let declared_header_size = u32(data, 8, "spt header")?;
    let bounds = Aabb {
        min: Vec3::new(
            f32(data, 0x128, "spt bounds")?,
            f32(data, 0x12c, "spt bounds")?,
            f32(data, 0x130, "spt bounds")?,
        ),
        max: Vec3::new(
            f32(data, 0x134, "spt bounds")?,
            f32(data, 0x138, "spt bounds")?,
            f32(data, 0x13c, "spt bounds")?,
        ),
    };
    if !bounds.min.is_finite() || !bounds.max.is_finite() || bounds.min.cmpgt(bounds.max).any() {
        return Err(Error::Invalid {
            what: "spt bounds",
            detail: "non-finite or inverted AABB".into(),
        });
    }
    let descriptors = descriptors(data);
    if descriptors.is_empty() {
        return Err(Error::Invalid {
            what: "spt mesh table",
            detail: "no valid mesh descriptors".into(),
        });
    }
    let mut meshes = Vec::with_capacity(descriptors.len().min(5));
    for (part, descriptor) in descriptors.into_iter().take(5).enumerate() {
        // Branches and fronds are strips with degenerate joins (fronds:
        // `0,3,1,4,2,5,5,5,8,...`, rows of 3 vertices), leaves are lists.
        let primitive = if part <= 1 {
            Primitive::TriangleStrip
        } else {
            Primitive::TriangleList
        };
        let vertices = (0..descriptor.vertex_count as usize)
            .map(|index| vertex(data, descriptor, index))
            .collect::<Result<Vec<_>, _>>()?;
        let indices = indices(data, descriptor, primitive)?;
        let kind = match part {
            0 => MeshKind::Branches,
            1 => MeshKind::Fronds,
            2 => MeshKind::Leaves,
            _ => MeshKind::LeafLod,
        };
        meshes.push(TreeMesh {
            kind,
            primitive,
            vertices,
            indices,
            index_count_on_disk: descriptor.index_count,
            vertex_stride: descriptor.stride,
            vertex_offset: descriptor.vertex_offset,
            index_offset: descriptor.index_offset,
        });
    }
    Ok(TreeAsset {
        version,
        declared_header_size,
        source_name: text64(data, 0x0c, "spt source name")?,
        tree_name: text64(data, 0x4c, "spt tree name")?,
        bark_texture: text64(data, 0x8c, "spt bark texture")?,
        leaf_texture: text64(data, 0xcc, "spt leaf texture")?,
        bounds,
        leaf_corners: (0..48)
            .map(|k| {
                let at = 0x140 + k * 16;
                Ok(Vec3::new(f32(data, at, "leaf corners")?, f32(data, at + 4, "leaf corners")?, f32(data, at + 8, "leaf corners")?))
            })
            .collect::<Result<Vec<_>, Error>>()?,
        meshes,
    })
}
