// SPDX-License-Identifier: Apache-2.0
//! Render settings glue: time of day (from `time_of_day.xtbl`), fog distances
//! for the streaming radius, MSAA/detail options.

use crate::Args;
use crate::assets::Assets;
use sr_render::{Renderer, TimeOfDay};

/// The game's time-of-day table, or a built-in midday if it is missing.
pub fn load_tod(assets: &Assets) -> TimeOfDay {
    match assets.read("time_of_day.xtbl") {
        Ok(bytes) => match TimeOfDay::parse(&bytes) {
            Ok(t) => {
                log::info!("time of day: {} keyframes from time_of_day.xtbl", t.keys.len());
                for h in [8.0f32, 10.0, 12.0, 14.0, 16.0, 17.5] { log::info!("world128 tod {h}: light_dir {:.2?}", t.sample(h).light_dir()); } // world128 (#118)
                t
            }
            Err(e) => {
                log::warn!("{e}; using built-in midday lighting");
                TimeOfDay::default()
            }
        },
        Err(e) => {
            log::warn!("time_of_day.xtbl: {e}; using built-in midday lighting");
            TimeOfDay::default()
        }
    }
}

/// Set sky/sun/ambient/fog colours for `hour` (0..24).
pub fn set_time(renderer: &mut Renderer, tod: &TimeOfDay, hour: f32) {
    renderer.lighting.tod = tod.sample(hour);
}

/// Haze and fog distances for the scene: fully fogged just inside the
/// streaming radius (so chunk pop-in is hidden), haze from 30 m on.
pub fn apply_fog(renderer: &mut Renderer, args: &Args) {
    let l = &mut renderer.lighting;
    if args.smesh.is_some() {
        l.fog_start = 2000.0;
        l.fog_end = crate::FAR * 0.98;
        l.fog_density = 1.0 / 20000.0;
    } else {
        l.fog_start = 30.0;
        l.fog_end = (args.radius * 1.05).clamp(200.0, crate::FAR * 0.98);
        // far: the distant layer fills the city beyond the radius; fog to the far plane.
        if crate::far_enabled(args) {
            l.fog_end = crate::FAR * 0.98;
        }
        // Roughly 40-50 % haze at 1 km, denser near the ground.
        l.fog_density = 1.0 / 550.0; // look: SR1 haze (bench_results reference)
    }
    renderer.detail_cull = args.detail;
}

/// Fog off (F key): push every fog distance past the far plane.
pub fn disable_fog(renderer: &mut Renderer) {
    let l = &mut renderer.lighting;
    l.fog_start = crate::FAR * 2.0;
    l.fog_end = crate::FAR * 4.0;
}

/// Street height from the world's start hint, when it has one.
pub fn hint_ground(hint: Option<crate::world::StartHint>) -> Option<f32> {
    match hint? {
        crate::world::StartHint::Ground { ground, .. } => Some(ground),
        // A player spawn: standing on the street.
        crate::world::StartHint::Exact { pos, .. } => Some(pos.y),
    }
}

/// Haze is densest at street level.
pub fn set_ground(renderer: &mut Renderer, ground: Option<f32>) {
    if let Some(g) = ground.filter(|g| g.is_finite()) {
        renderer.lighting.fog_base = g;
    }
}

pub fn options(args: &Args, vsync: bool) -> sr_render::Options {
    sr_render::Options {
        allow_bc: !args.no_bc,
        vsync,
        cull_back: !args.no_cull,
        msaa: if args.no_msaa { 1 } else { 4 },
        ..Default::default() // gfx53: shadow_map_size (menu) set by app.rs
    }
}
