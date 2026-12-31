// SPDX-License-Identifier: Apache-2.0
use glam::{Mat4, Vec3};

/// A placement transform in renderer/engine space.
///
/// The original chunk stores left-handed game coordinates.  `matrix` already
/// mirrors X, and `position` is the translation extracted from that matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub matrix: Mat4,
    pub position: Vec3,
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self { matrix: Mat4::IDENTITY, position: Vec3::ZERO, scale: 1.0 }
    }
}

/// Convert a chunk/game-space row-vector rotation and translation to the
/// engine convention used by `sr-chunk`: right-handed, Y-up, X mirrored.
pub fn engine_transform(position: [f32; 3], rotation: [[f32; 3]; 3], scale: f32) -> Transform {
    let sign = [-1.0_f32, 1.0, 1.0];
    let mut c = [[0.0_f32; 4]; 4];
    for col in 0..3 {
        for row in 0..3 {
            c[col][row] = sign[col] * rotation[col][row] * sign[row] * scale;
        }
    }
    c[3] = [-position[0], position[1], position[2], 1.0];
    let matrix = Mat4::from_cols_array(&[
        c[0][0], c[0][1], c[0][2], c[0][3],
        c[1][0], c[1][1], c[1][2], c[1][3],
        c[2][0], c[2][1], c[2][2], c[2][3],
        c[3][0], c[3][1], c[3][2], c[3][3],
    ]);
    Transform { matrix, position: Vec3::new(-position[0], position[1], position[2]), scale }
}

pub fn transform_point(m: Mat4, p: [f32; 3]) -> [f32; 3] {
    m.transform_point3(Vec3::from_array(p)).to_array()
}

pub fn mirror_point(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}

pub fn aabb_corners(min: [f32; 3], max: [f32; 3]) -> [[f32; 3]; 8] {
    [
        [min[0], min[1], min[2]], [max[0], min[1], min[2]],
        [min[0], max[1], min[2]], [max[0], max[1], min[2]],
        [min[0], min[1], max[2]], [max[0], min[1], max[2]],
        [min[0], max[1], max[2]], [max[0], max[1], max[2]],
    ]
}

