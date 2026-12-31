// SPDX-License-Identifier: Apache-2.0
//! perfgpu70: tweak70 PERFORMANCE / GRAPHICS rows (keys gfx_*) -> sr_render::gfx70 knobs.
//! push() runs every frame (a few cached lookups) and once before the renderer is created
//! (anisotropy + texture detail are baked into the texture sampler at start).
use crate::tweak70::{f, i};

pub const CASCADE_LABELS: &[&str] = &["1", "2", "3"];
pub const LIGHT_DIST_LABELS: &[&str] = &["Unlimited", "40 m", "80 m", "150 m", "300 m"];
const LIGHT_DIST: [f32; 5] = [0.0, 40.0, 80.0, 150.0, 300.0];
pub const ANISO_LABELS: &[&str] = &["Off", "2x", "4x", "8x", "16x"];
const ANISO: [f32; 5] = [1.0, 2.0, 4.0, 8.0, 16.0];
pub const TEX_LABELS: &[&str] = &["Full", "Half", "Quarter"];

pub fn push() {
    use sr_render::gfx70 as g;
    g::set_render_scale(f("gfx_render_scale"));
    g::set_detail_scale(f("gfx_detail"));
    g::set_shadow_cascades((i("gfx_cascades") + 1) as f32);
    g::set_shadow_soft(f("gfx_shadow_soft"));
    g::set_max_lights(f("gfx_max_lights"));
    g::set_light_distance(LIGHT_DIST[i("gfx_light_dist").min(LIGHT_DIST.len() - 1)]);
    g::set_anisotropy(ANISO[i("gfx_aniso").min(ANISO.len() - 1)]);
    g::set_texture_lod(i("gfx_tex") as f32);
}
