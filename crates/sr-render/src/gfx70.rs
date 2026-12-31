// SPDX-License-Identifier: Apache-2.0
//! perfgpu70: live graphics knobs pushed by the app every frame (stilwater::gfx70 reads the tweak70 rows).
//! Plain atomics so any renderer code (also worker threads) can read them. Defaults = old behaviour.
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

/// perfgpu70 A/B profiling: STILWATER_AB70="<knob>=<v>[;..]" (knob = function name, e.g. render_scale=0.75;
/// shadow_cascades=2; or diag=<perf38 bits>) - gputs70 flips phase every stat window: A = normal, B = these values.
static PHASE_B: AtomicBool = AtomicBool::new(false);
pub(crate) fn ab70_set(b: bool) { PHASE_B.store(b, Relaxed); }
pub(crate) fn ab70_on() -> bool { !ab70_list().is_empty() }
pub(crate) fn ab70_b() -> bool { PHASE_B.load(Relaxed) }
fn ab70_list() -> &'static [(String, f32)] {
    static V: std::sync::OnceLock<Vec<(String, f32)>> = std::sync::OnceLock::new();
    V.get_or_init(|| std::env::var("STILWATER_AB70").unwrap_or_default().split(';').filter_map(|kv| { let (k, v) = kv.split_once('=')?; Some((k.trim().to_string(), v.trim().parse().ok()?)) }).collect())
}
pub(crate) fn ab70(name: &str) -> Option<f32> {
    if !PHASE_B.load(Relaxed) { return None; }
    ab70_list().iter().find(|(k, _)| k == name).map(|(_, v)| *v)
}

macro_rules! knob {
    ($get:ident, $set:ident, $st:ident, $def:expr, $lo:expr, $hi:expr) => {
        static $st: AtomicU32 = AtomicU32::new(0x7fc0_0000); // NaN = unset -> default
        pub fn $get() -> f32 { if let Some(v) = ab70(stringify!($get)) { return v; } let v = f32::from_bits($st.load(Relaxed)); if v.is_finite() { v } else { $def } }
        pub fn $set(v: f32) { if v.is_finite() { $st.store((v as f32).clamp($lo, $hi).to_bits(), Relaxed); } }
    };
}

// Render scale: internal 3D resolution / window resolution (post upscales). Needs the HDR scene target.
knob!(render_scale, set_render_scale, RS, 1.0, 0.25, 2.0);
// Object detail: divides the small-object distance cull (2 = small props visible twice as far, 0.5 = half).
knob!(detail_scale, set_detail_scale, DS, 1.0, 0.1, 8.0);
// Shadow softness: multiplies the PCF tap spacing (look54 0.5 texel = 1.0).
knob!(shadow_soft, set_shadow_soft, SS, 1.0, 0.0, 6.0);
// Sun shadow cascades drawn (1..3); the far cascades not drawn are lit (shadows end earlier).
knob!(shadow_cascades, set_shadow_cascades, SC, 3.0, 1.0, 3.0);
// Max local (dynamic) lights shaded per frame (nearest to the camera kept).
knob!(max_lights, set_max_lights, ML, 48.0, 0.0, 48.0);
// Local light draw distance in metres (lights further than this from the camera fade out; 0 = unlimited).
knob!(light_distance, set_light_distance, LD, 0.0, 0.0, 2000.0);
// night169: NIGHTLIGHT169 on (1) / off (0); only for the STILWATER_AB70="night169=0" in-process A/B. // night169
knob!(night169, set_night169, N169, 1.0, 0.0, 1.0);
// Anisotropic filtering of world/entity textures (1, 2, 4, 8, 16). Read when the renderer starts.
knob!(anisotropy, set_anisotropy, AN, 16.0, 1.0, 16.0);
// Texture detail: mip bias floor (0 = full res, 1 = half, 2 = quarter). Read when the renderer starts.
knob!(texture_lod, set_texture_lod, TL, 0.0, 0.0, 3.0);

/// Anisotropy as a valid wgpu clamp (power of two 1..16).
pub fn anisotropy_clamp() -> u16 {
    let a = anisotropy().round() as u16;
    [16u16, 8, 4, 2, 1].into_iter().find(|&p| a >= p).unwrap_or(1)
}
