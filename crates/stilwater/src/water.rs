// SPDX-License-Identifier: Apache-2.0
//! Water surfaces for gameplay queries (swimming, splashes, boats).
//!
//! Water is material driven: chunk batches with the water shader
//! (`sr_chunk::SHADER_WATER`, 0xF49170DF) become [`DrawKind::Water`] draws.
//! [`WaterSurface`] keeps those triangles (engine space) in an XZ grid so
//! [`WaterSurface::height_at`] can answer "is there water under (x, z) and at
//! which height" without touching the GPU meshes. `World::water_height_at`
//! combines the resident chunks and the always-loaded sea.

use sr_render::{DrawKind, MeshData};
use std::collections::HashMap;

/// Grid cell edge in metres (water tiles are large, flat quads).
const CELL: f32 = 32.0;

#[derive(Debug, Default)]
pub struct WaterSurface {
    /// Triangles as (a, b, c) engine-space positions.
    tris: Vec<[[f32; 3]; 3]>,
    /// Grid cell -> triangle indices overlapping it.
    cells: HashMap<(i32, i32), Vec<u32>>,
    pub min_height: f32,
    pub max_height: f32,
    /// Mean UV0 change per metre along triangle edges (for the material's
    /// TilingU/V, which scale the mesh UVs).
    pub uv_per_metre: f32,
}

fn cell(v: f32) -> i32 {
    (v / CELL).floor() as i32
}

impl WaterSurface {
    /// The water triangles of a built mesh; `None` if it has none.
    pub fn from_mesh(mesh: &MeshData) -> Option<Self> {
        let mut s = WaterSurface { min_height: f32::MAX, max_height: f32::MIN, ..Default::default() };
        let (mut uv_len, mut len) = (0.0f64, 0.0f64);
        for d in mesh.draws.iter().filter(|d| d.kind == DrawKind::Water) {
            let (a, b) = (d.first_index as usize, (d.first_index + d.index_count) as usize);
            let Some(idx) = mesh.indices.get(a..b.min(mesh.indices.len())) else { continue };
            for t in idx.chunks_exact(3) {
                let p = |i: u32| mesh.positions.get(i as usize).copied();
                let (Some(p0), Some(p1), Some(p2)) = (p(t[0]), p(t[1]), p(t[2])) else { continue };
                s.push([p0, p1, p2]);
                if let (Some(u0), Some(u1)) = (mesh.uvs.get(t[0] as usize), mesh.uvs.get(t[1] as usize)) {
                    let du = ((u1[0] - u0[0]).powi(2) + (u1[1] - u0[1]).powi(2)).sqrt() as f64;
                    let dp = ((p1[0] - p0[0]).powi(2) + (p1[2] - p0[2]).powi(2)).sqrt() as f64;
                    if du.is_finite() && dp > 0.01 {
                        uv_len += du;
                        len += dp;
                    }
                }
            }
        }
        s.uv_per_metre = if len > 0.0 { (uv_len / len) as f32 } else { 0.0 };
        (!s.tris.is_empty()).then_some(s)
    }

    fn push(&mut self, t: [[f32; 3]; 3]) {
        if !t.iter().flatten().all(|c| c.is_finite()) {
            return;
        }
        // Skip near-vertical triangles (walls of water volumes): no surface.
        let e1 = [t[1][0] - t[0][0], t[1][2] - t[0][2]];
        let e2 = [t[2][0] - t[0][0], t[2][2] - t[0][2]];
        if (e1[0] * e2[1] - e1[1] * e2[0]).abs() < 1e-4 {
            return;
        }
        let i = self.tris.len() as u32;
        let (x0, x1) = (t[0][0].min(t[1][0]).min(t[2][0]), t[0][0].max(t[1][0]).max(t[2][0]));
        let (z0, z1) = (t[0][2].min(t[1][2]).min(t[2][2]), t[0][2].max(t[1][2]).max(t[2][2]));
        // Guard against absurd triangles flooding the grid.
        if (cell(x1) - cell(x0)) > 256 || (cell(z1) - cell(z0)) > 256 {
            return;
        }
        for cx in cell(x0)..=cell(x1) {
            for cz in cell(z0)..=cell(z1) {
                self.cells.entry((cx, cz)).or_default().push(i);
            }
        }
        for p in &t {
            self.min_height = self.min_height.min(p[1]);
            self.max_height = self.max_height.max(p[1]);
        }
        self.tris.push(t);
    }

    pub fn triangles(&self) -> usize {
        self.tris.len()
    }

    /// Highest water surface height over (x, z), if any triangle covers it.
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let list = self.cells.get(&(cell(x), cell(z)))?;
        let mut best: Option<f32> = None;
        for &i in list {
            let [a, b, c] = self.tris[i as usize];
            let d = (b[2] - c[2]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[2] - c[2]);
            if d.abs() < 1e-8 {
                continue;
            }
            let l0 = ((b[2] - c[2]) * (x - c[0]) + (c[0] - b[0]) * (z - c[2])) / d;
            let l1 = ((c[2] - a[2]) * (x - c[0]) + (a[0] - c[0]) * (z - c[2])) / d;
            let l2 = 1.0 - l0 - l1;
            const E: f32 = -1e-4;
            if l0 >= E && l1 >= E && l2 >= E {
                let y = l0 * a[1] + l1 * b[1] + l2 * c[1];
                best = Some(best.map_or(y, |h: f32| h.max(y)));
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sr_render::DrawRange;

    fn quad(y: f32, kind: DrawKind) -> MeshData {
        MeshData {
            positions: vec![[0.0, y, 0.0], [100.0, y, 0.0], [100.0, y, 100.0], [0.0, y, 100.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            draws: vec![DrawRange { first_index: 0, index_count: 6, kind, ..Default::default() }],
            ..Default::default()
        }
    }

    #[test]
    fn height_inside_and_outside() {
        let s = WaterSurface::from_mesh(&quad(-6.0, DrawKind::Water)).unwrap();
        assert_eq!(s.triangles(), 2);
        assert!((s.height_at(50.0, 20.0).unwrap() + 6.0).abs() < 1e-4);
        assert!((s.height_at(0.0, 0.0).unwrap() + 6.0).abs() < 1e-4);
        assert_eq!(s.height_at(150.0, 20.0), None);
        assert_eq!(s.height_at(-0.5, 50.0), None);
    }

    #[test]
    fn only_water_draws_count() {
        assert!(WaterSurface::from_mesh(&quad(0.0, DrawKind::Opaque)).is_none());
    }
}
