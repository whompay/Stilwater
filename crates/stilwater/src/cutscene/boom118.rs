// SPDX-License-Identifier: Apache-2.0
//! boom118 (SR1_ISSUES #27): tss_intro, the Los Carnales drive-by car (CS_car, cs_lc_gangcar) that crashed at the
//! corner is shown wrecked (hood up) but never blows up. STILWATER_BOOM118 (default ON, =0 old).
//!
//! Retail evidence (docs/agent_notes/boom118.md):
//! - SOUNDTRACK (VERIFIED, out/s113/intro113/env113.txt, mix of the 4 CUT_TSS_INTRO_V3 stems): shot 47 (95.40-105.60,
//!   Julius + Troy over the player, the car in the background) is quiet (rms ~800), then a pre-whoosh at 101.50
//!   (rms 2600-6200), the blast at 101.80 (rms 14700 -> 20000, ~1 s loud) and a ~3 s decaying tail (7700 at 103.0,
//!   2500 at 104.4, 1100 at 105.0). A gunshot here is 0.1-0.2 s; this is an explosion. Onset detector: 101.825.
//! - SCENE EFFECT (VERIFIED texture tables): cs_tss_intro_03.effect_xbox2 (cs_tss_intro.vpp) = ds_exp_billow*,
//!   ds_exp_dark02, ds_exp_bright_256, ds_fire*, ds_smoke_fire01/brn02/blk_haze, ds_debris_tile01, cf_heat_dist_* =
//!   an explosion; cs_tss_intro_04 = fire / black smoke / heat haze (burning aftermath). effects.xtbl category
//!   "Cutscene Effects:TSS", radius 300.
//! - NOT in the data: no play_effect / vehicle_detonate in tss_intro*.lua, .cts #Effects empty, the WB17 emitter
//!   records (time / placement) are not decoded -> WHERE (the car) and the burn after it are GUESSED: the only wreck
//!   in the scene is CS_car, it stands at the corner from shot 40 (slate 39.3 -0.16 18.0, tss_intro.lua).
//! Look: our gameplay car explosion (fx.explosion) + the gameplay wreck burn (drive.rs: 16 smoke+flame puffs / s for
//! WRECK_BURN_SECS 25 s, then 2 smoke puffs / s), at the car's centre / front.

use glam::Vec3;
use std::sync::Mutex;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOOM118").map_or(true, |v| v.trim() != "0"))
}

pub const SCENE: &str = "tss_intro";
pub const CAR: &str = "CS_car";
/// Blast time, cutscene seconds (VERIFIED soundtrack: loud from 101.80, onset detector 101.825).
pub const BLAST_T: f32 = 101.80;
/// Gameplay wreck burn (drive.rs WRECK_BURN_SECS / rates), reused.
const BURN_SECS: f32 = 25.0;
const BURN_RATE: f32 = 16.0;
const SMOULDER_RATE: f32 = 2.0;

pub enum Fx {
    /// fx.explosion at this point
    Blast(Vec3),
    /// one smoke puff (+ a flame when burning) at this point
    Puff(Vec3, bool),
}

struct State {
    last_t: f32,
    emit: f32,
    logged: bool,
}

static ST: Mutex<State> = Mutex::new(State { last_t: -1.0, emit: 0.0, logged: false });

/// The soundtrack blast is not a gunshot: drop it from the gun onsets (no muzzle flash from a dropped gun at 101.8).
pub fn drop_blast(cue: &str, onsets: Vec<f32>) -> Vec<f32> {
    if !on() || !cue.to_ascii_lowercase().contains(SCENE) { return onsets; }
    onsets.into_iter().filter(|&o| (o - BLAST_T).abs() > 0.3).collect()
}

/// (centre, front) of the car from its bones in world space (`bones` = (name, world pos)).
fn car_points(bones: &[(String, Vec3)]) -> Option<(Vec3, Vec3)> {
    if bones.is_empty() { return None; }
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (_, p) in bones { lo = lo.min(*p); hi = hi.max(*p); }
    let centre = (lo + hi) * 0.5;
    // the hood / engine bone if the rig has one (the hood is up in the wreck), else the centre
    let front = bones.iter().find(|(n, _)| { let n = n.to_ascii_lowercase(); n.contains("hood") || n.contains("engine") || n.contains("bonnet") })
        .map(|(_, p)| *p).unwrap_or(centre);
    Some((centre, front))
}

/// Per frame while a cutscene plays: effects to spawn since the last call. `t` = cutscene clock,
/// `bones` = CS_car bones in world space (None when the car is not posed).
pub fn take(scene: &str, t: f32, bones: Option<Vec<(String, Vec3)>>) -> Vec<Fx> {
    let mut out = Vec::new();
    if !on() || !scene.eq_ignore_ascii_case(SCENE) { return out; }
    let Ok(mut s) = ST.lock() else { return out };
    let t0 = s.last_t;
    s.last_t = t;
    if t < t0 - 0.25 || t0 < 0.0 { s.emit = 0.0; } // new run / seek back
    if !s.logged {
        if let Some(b) = bones.as_ref().filter(|b| !b.is_empty()) {
            s.logged = true;
            log::info!("boom118: {CAR} bones {:?}", b.iter().map(|(n, p)| format!("{n} {:.2} {:.2} {:.2}", p.x, p.y, p.z)).collect::<Vec<_>>());
        }
    }
    let Some((centre, front)) = bones.as_deref().and_then(car_points) else { return out };
    // the blast: only when the clock runs through it (a seek past it does not replay it, as the gunshot fx)
    if t0 <= BLAST_T && t > BLAST_T && t - t0 < 0.5 {
        out.push(Fx::Blast(centre + Vec3::Y * 0.5));
        log::info!("boom118: t {t:.2} {CAR} blows up at {:.2?} (front {:.2?})", centre, front);
    }
    if t > BLAST_T && t > t0 {
        let since = t - BLAST_T;
        let burning = since < BURN_SECS;
        let dt = (t - t0.max(BLAST_T)).min(0.25);
        s.emit += dt * if burning { BURN_RATE } else { SMOULDER_RATE };
        while s.emit >= 1.0 {
            s.emit -= 1.0;
            out.push(Fx::Puff(front, burning));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boom118_drop_blast() {
        let o = drop_blast("CUT_TSS_INTRO_V3", vec![95.71, 101.825, 104.3]);
        assert_eq!(o, vec![95.71, 104.3]);
        assert_eq!(drop_blast("lc01_scene01", vec![101.825]).len(), 1);
    }
}
