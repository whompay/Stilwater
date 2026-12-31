// SPDX-License-Identifier: Apache-2.0
//! Small CPU rasterizer to preview a posed character (z-buffer, perspective-correct
//! UVs, diffuse textures with tint, hair alpha test, Lambert light). Used by the
//! `char_render` example and tests; the real renderer is sr-render.

use crate::{Character, MaterialKind};
use glam::{Mat4, Vec3, Vec4};
use sr_formats::peg::DecodedTexture;
use std::collections::HashMap;
use std::sync::Arc;

pub struct Canvas {
    pub width: usize,
    pub height: usize,
    /// RGBA8, row-major, top row first.
    pub rgba: Vec<u8>,
    pub depth: Vec<f32>,
}

/// Right-handed look-at + perspective (depth 0..1).
pub fn view_proj(eye: Vec3, target: Vec3, fov_y_deg: f32, aspect: f32) -> Mat4 {
    Mat4::perspective_rh(fov_y_deg.to_radians(), aspect, 0.05, 100.0) * Mat4::look_at_rh(eye, target, Vec3::Y)
}

fn sample(t: &DecodedTexture, u: f32, v: f32) -> [f32; 4] {
    if t.width == 0 || t.height == 0 {
        return [1.0; 4];
    }
    let x = ((u - u.floor()) * t.width as f32) as usize % t.width;
    let y = ((v - v.floor()) * t.height as f32) as usize % t.height;
    let i = (y * t.width + x) * 4;
    match t.rgba.get(i..i + 4) {
        Some(p) => [p[0] as f32 / 255.0, p[1] as f32 / 255.0, p[2] as f32 / 255.0, p[3] as f32 / 255.0],
        None => [1.0; 4],
    }
}

impl Canvas {
    pub fn new(width: usize, height: usize, background: [u8; 4]) -> Self {
        let mut rgba = Vec::with_capacity(width * height * 4);
        for _ in 0..width * height {
            rgba.extend_from_slice(&background);
        }
        Self { width, height, rgba, depth: vec![f32::INFINITY; width * height] }
    }

    /// Draws a horizontal ground grid (y = 0) for reference.
    pub fn draw_ground(&mut self, vp: Mat4, half: f32) {
        let steps = (half * 4.0) as i32;
        for i in -steps..=steps {
            let k = i as f32 * 0.25;
            for (a, b) in [(Vec3::new(k, 0.0, -half), Vec3::new(k, 0.0, half)), (Vec3::new(-half, 0.0, k), Vec3::new(half, 0.0, k))] {
                for s in 0..400 {
                    let p = a.lerp(b, s as f32 / 400.0);
                    let c = vp * p.extend(1.0);
                    if c.w <= 0.0 {
                        continue;
                    }
                    let n = c / c.w;
                    let x = ((n.x * 0.5 + 0.5) * self.width as f32) as isize;
                    let y = ((0.5 - n.y * 0.5) * self.height as f32) as isize;
                    if x >= 0 && y >= 0 && (x as usize) < self.width && (y as usize) < self.height {
                        let i = y as usize * self.width + x as usize;
                        if n.z < self.depth[i] {
                            self.rgba[i * 4..i * 4 + 3].copy_from_slice(&[150, 150, 150]);
                        }
                    }
                }
            }
        }
    }

    /// Draws every part of `ch` skinned with `palette`, placed by `model`.
    pub fn draw_character(
        &mut self,
        ch: &Character,
        palette: &[Mat4],
        model: Mat4,
        vp: Mat4,
        textures: &HashMap<String, Arc<DecodedTexture>>,
    ) {
        let light = Vec3::new(0.4, 0.8, 0.6).normalize();
        for part in &ch.parts {
            let skinned: Vec<(Vec4, Vec3)> = part
                .vertices
                .iter()
                .map(|v| {
                    let (p, n) = v.skin(palette);
                    let wp = model.transform_point3(p);
                    (vp * wp.extend(1.0), model.transform_vector3(n).normalize_or_zero())
                })
                .collect();
            for d in &part.draws {
                let Some(mat) = part.materials.get(d.material) else { continue };
                if mat.kind == MaterialKind::Hidden {
                    continue;
                }
                let tex = mat.diffuse.as_ref().and_then(|n| textures.get(&n.to_ascii_lowercase()));
                let opacity = mat.opacity.as_ref().and_then(|n| textures.get(&n.to_ascii_lowercase()));
                let end = (d.first + d.count) as usize;
                for tri in part.indices.get(d.first as usize..end).unwrap_or(&[]).chunks_exact(3) {
                    let idx = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                    let shade = |u: f32, v: f32, n: Vec3| -> Option<[f32; 3]> {
                        let mut c = tex.map_or([1.0, 1.0, 1.0, 1.0], |t| sample(t, u, v));
                        if mat.kind == MaterialKind::Hair {
                            let a = opacity.map_or(1.0, |t| {
                                let o = sample(t, u, v);
                                (o[0] + o[1] + o[2]) / 3.0
                            });
                            if a < 0.5 {
                                return None;
                            }
                            let g = (c[0] + c[1] + c[2]) / 3.0;
                            c = [g * 2.0, g * 2.0, g * 2.0, 1.0];
                        } else if mat.kind == MaterialKind::AlphaTest {
                            if c[2] < 0.5 {
                                return None;
                            }
                            let g = 0.4 + 0.8 * c[0];
                            c = [g, g, g, 1.0];
                        } else if tex.is_some_and(|t| t.has_cutout) && c[3] < 0.5 {
                            return None;
                        }
                        let l = 0.35 + 0.65 * n.dot(light).abs();
                        Some([c[0] * mat.tint[0] * l, c[1] * mat.tint[1] * l, c[2] * mat.tint[2] * l])
                    };
                    self.triangle(
                        [skinned[idx[0]].0, skinned[idx[1]].0, skinned[idx[2]].0],
                        [part.vertices[idx[0]].uv, part.vertices[idx[1]].uv, part.vertices[idx[2]].uv],
                        [skinned[idx[0]].1, skinned[idx[1]].1, skinned[idx[2]].1],
                        &shade,
                    );
                }
            }
        }
    }

    fn triangle(&mut self, clip: [Vec4; 3], uv: [[f32; 2]; 3], n: [Vec3; 3], shade: &dyn Fn(f32, f32, Vec3) -> Option<[f32; 3]>) {
        if clip.iter().any(|c| c.w <= 0.05) {
            return;
        }
        let (w, h) = (self.width as f32, self.height as f32);
        let s: Vec<Vec3> = clip
            .iter()
            .map(|c| Vec3::new((c.x / c.w * 0.5 + 0.5) * w, (0.5 - c.y / c.w * 0.5) * h, c.z / c.w))
            .collect();
        let area = (s[1].x - s[0].x) * (s[2].y - s[0].y) - (s[2].x - s[0].x) * (s[1].y - s[0].y);
        if area.abs() < 1e-9 {
            return;
        }
        let minx = s.iter().map(|p| p.x).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let maxx = s.iter().map(|p| p.x).fold(f32::MIN, f32::max).ceil().min(w - 1.0).max(0.0) as usize;
        let miny = s.iter().map(|p| p.y).fold(f32::MAX, f32::min).floor().max(0.0) as usize;
        let maxy = s.iter().map(|p| p.y).fold(f32::MIN, f32::max).ceil().min(h - 1.0).max(0.0) as usize;
        if maxx - minx > self.width || maxy - miny > self.height {
            return;
        }
        let inv_w = [1.0 / clip[0].w, 1.0 / clip[1].w, 1.0 / clip[2].w];
        for y in miny..=maxy {
            for x in minx..=maxx {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let e = |a: Vec3, b: Vec3| (b.x - a.x) * (py - a.y) - (px - a.x) * (b.y - a.y);
                let b0 = e(s[1], s[2]) / area;
                let b1 = e(s[2], s[0]) / area;
                let b2 = e(s[0], s[1]) / area;
                if b0 < 0.0 || b1 < 0.0 || b2 < 0.0 {
                    continue;
                }
                let z = b0 * s[0].z + b1 * s[1].z + b2 * s[2].z;
                let i = y * self.width + x;
                if z >= self.depth[i] || z < 0.0 {
                    continue;
                }
                let pw = [b0 * inv_w[0], b1 * inv_w[1], b2 * inv_w[2]];
                let sum = pw[0] + pw[1] + pw[2];
                let u = (pw[0] * uv[0][0] + pw[1] * uv[1][0] + pw[2] * uv[2][0]) / sum;
                let v = (pw[0] * uv[0][1] + pw[1] * uv[1][1] + pw[2] * uv[2][1]) / sum;
                let nn = ((n[0] * pw[0] + n[1] * pw[1] + n[2] * pw[2]) / sum).normalize_or_zero();
                if let Some(c) = shade(u, v, nn) {
                    self.depth[i] = z;
                    for k in 0..3 {
                        self.rgba[i * 4 + k] = (c[k].clamp(0.0, 1.0) * 255.0) as u8;
                    }
                    self.rgba[i * 4 + 3] = 255;
                }
            }
        }
    }

    /// Copies `other` into this canvas at (x, y).
    pub fn blit(&mut self, other: &Canvas, x: usize, y: usize) {
        for row in 0..other.height {
            let ty = y + row;
            if ty >= self.height {
                break;
            }
            let n = other.width.min(self.width.saturating_sub(x));
            let src = &other.rgba[row * other.width * 4..(row * other.width + n) * 4];
            let dst = (ty * self.width + x) * 4;
            self.rgba[dst..dst + n * 4].copy_from_slice(src);
        }
    }
}
