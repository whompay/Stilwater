// SPDX-License-Identifier: Apache-2.0
//! mis178 NAT178: story-mission script natives that were silent auto-stubs (census over the 35 mission scripts against the
//! retail native table; every native below exists in the exe's table, address in the comment). DEFAULT ON since s190 (10 missions played by bot), STILWATER_NAT178=0 = old.
//!
//! - Scripted in-world shots: `camera_look_through` (824C8348 -> 82111150), `camera_script_is_finished` (824C83C8),
//!   `camera_end_script` (824C82F0), `modal_begin/end` (824D3650 / 824D3740), `letterbox_fade_in/out` (824D0E00 / 824D0E60),
//!   `scripted_cutscene_playing` (824DAD78): lc06, lc08, vk02, vk08, vk09, wr08.
//! - `hud_bar_on_do` (824CE430): ug_lib's `hud_bar_on` wrapper replaced the engine's native, so no script bar was ever shown.
//! - NPC flags: `combat_disable/enable` (824C9CD0 / 824C9D18, character byte 3692 bit 3), `set_perfect_aim` (824DB508),
//!   `set_attack_player_flag` (824DA440), `set_attack_enemies_flag` (824DA328), `forced_target_set/clear`,
//!   `force_fire(_target)` (824CC758 / 824CC8C0), `flee` (824CC368), `flee_to_navpoint` (824CC458), `wander_start` (824E1570).
//! - `set_traffic_density` (824DB880), `spawning_vehicles/pedestrians`, `cash_add` (824C8B00).
//! - `mesh_mover_*reset*`, `never_die`, `log_*`: retail no-ops or not modelled (never_die: VERIFIED it only reads its argument).

use glam::Vec3;
use sr_render::FlyCamera;
use std::collections::HashMap;
use std::sync::Mutex;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NAT178").map_or(true, |v| v.trim() != "0"))
}

/// Retail letterbox fade: 1000 ms (8229AB20: end time = now + 1000).
const LETTER_S: f32 = 1.0;

#[derive(Clone, Copy, Debug)]
struct Pose { pos: Vec3, fwd: Vec3 }

/// Retail script camera: a spline through the current camera and the navpoint; the outer control points overshoot by 10 %
/// of the way (82111150, factor 0.1), `dur` 0 = cut. It stays until `camera_end_script`.
#[derive(Clone, Copy, Debug)]
struct Shot { from: Pose, to: Pose, t: f32, dur: f32 }

/// What a script told one NPC.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flags {
    pub combat_off: bool,
    pub perfect: bool,
    pub ignore_ai: bool,
    /// Wander centre + radius.
    pub wander: Option<(Vec3, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FireAt { Pos(Vec3), Actor(String), Player }

#[derive(Default)]
struct G {
    shot: Option<Shot>,
    last: Option<Pose>,
    modal: bool,
    playing: bool,
    letter: f32,
    letter_on: bool,
    traffic: Option<f32>,
    flags: HashMap<String, Flags>,
    /// npc -> (target, seconds since the order, fired).
    fire: HashMap<String, (FireAt, f32, bool)>,
}

static GS: Mutex<Option<G>> = Mutex::new(None);
fn with<R>(f: impl FnOnce(&mut G) -> R) -> R {
    let mut g = GS.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(G::default))
}

/// Mission loaded / ended: nothing a script set may outlive it.
pub fn reset() {
    with(|g| { let last = g.last; *g = G { last, ..Default::default() }; });
}

// ---------------------------------------------------------------- script side

pub fn look_through(name: &str, pos: Vec3, fwd: Vec3, dur: f32) {
    with(|g| {
        let to = Pose { pos, fwd: fwd.normalize_or(Vec3::Z) };
        let from = g.shot.map(|s| eval(&s)).or(g.last).unwrap_or(to);
        log::info!("nat178: script camera -> {name} ({:.1},{:.1},{:.1}) over {dur:.2} s", pos.x, pos.y, pos.z);
        g.shot = Some(Shot { from, to, t: 0.0, dur: dur.max(0.0) });
    });
}
pub fn end_script() { with(|g| if g.shot.take().is_some() { log::info!("nat178: script camera ends"); }); }
/// True when no script camera runs or the last one reached its navpoint.
pub fn camera_done() -> bool { with(|g| g.shot.is_none_or(|s| s.t >= s.dur)) }
pub fn modal(on: bool) { with(|g| { if g.modal != on { log::info!("nat178: modal {on}"); } g.modal = on; }); }
pub fn playing(on: bool) { with(|g| { g.playing = on; }); log::info!("nat178: scripted cutscene playing {on}"); }
pub fn letterbox(on: bool, now: bool) { with(|g| { g.letter_on = on; if now { g.letter = if on { 1.0 } else { 0.0 }; } }); }
pub fn set_traffic(d: f32) { with(|g| g.traffic = Some(d.clamp(0.0, 2.0))); log::info!("nat178: script traffic density {d}"); }
pub fn set_flags(npc: &str, f: impl FnOnce(&mut Flags)) {
    with(|g| f(g.flags.entry(npc.to_ascii_lowercase()).or_default()));
}
pub fn order_fire(npc: &str, at: FireAt) {
    log::info!("nat178: force_fire {npc} at {at:?}");
    with(|g| { g.fire.insert(npc.to_ascii_lowercase(), (at, 0.0, false)); });
}
/// force_fire_check_done: the shot left the gun (or 6 s went by: nobody there to fire, the script must go on).
pub fn fire_done(npc: &str) -> bool {
    with(|g| {
        let n = npc.to_ascii_lowercase();
        let done = g.fire.get(&n).is_none_or(|f| f.2 || f.1 > 6.0);
        if done { g.fire.remove(&n); }
        done
    })
}

// ---------------------------------------------------------------- engine side

fn eval(s: &Shot) -> Pose {
    if s.dur <= 0.0 || s.t >= s.dur { return s.to; }
    let u = (s.t / s.dur).clamp(0.0, 1.0);
    let cr = |a: Vec3, b: Vec3| {
        // Catmull-Rom with the outer points at a - 0.1 d and b + 0.1 d: both tangents are 0.55 d.
        let m = (b - a) * 0.55;
        let (u2, u3) = (u * u, u * u * u);
        a * (2.0 * u3 - 3.0 * u2 + 1.0) + m * (u3 - 2.0 * u2 + u) + b * (3.0 * u2 - 2.0 * u3) + m * (u3 - u2)
    };
    Pose { pos: cr(s.from.pos, s.to.pos), fwd: cr(s.from.fwd, s.to.fwd).normalize_or(s.to.fwd) }
}

/// Once per rendered frame: advance the shot and give the camera to draw with. `cam` = the gameplay camera's render copy.
pub fn frame(dt: f32, cam: &mut FlyCamera, allowed: bool) {
    if !on() { return; }
    with(|g| {
        let dt = dt.clamp(0.0, 0.1);
        let want = if g.letter_on { 1.0 } else { 0.0 };
        g.letter = if want > g.letter { (g.letter + dt / LETTER_S).min(1.0) } else { (g.letter - dt / LETTER_S).max(0.0) };
        for f in g.fire.values_mut() { f.1 += dt; }
        if let Some(s) = &mut g.shot && allowed {
            s.t += dt;
            let p = eval(s);
            cam.pos = p.pos;
            cam.yaw_deg = (-p.fwd.x).atan2(-p.fwd.z).to_degrees();
            cam.pitch_deg = p.fwd.y.clamp(-1.0, 1.0).asin().to_degrees();
        }
        g.last = Some(Pose { pos: cam.pos, fwd: cam.forward() });
    });
}
/// The script holds the player (modal section or a scripted in-world shot): no movement / driving input.
pub fn locked() -> bool { on() && with(|g| g.modal || (g.playing && g.shot.is_some())) }
/// A scripted in-world shot is on screen: the HUD is off (retail hud flag cleared by scripted_cutscene_playing(true)).
pub fn shot_on() -> bool { on() && with(|g| g.shot.is_some() && (g.modal || g.playing)) }
pub fn letter() -> f32 { if on() { with(|g| g.letter) } else { 0.0 } }
/// Script traffic density factor (1 = normal).
pub fn traffic() -> f32 { if on() { with(|g| g.traffic.unwrap_or(1.0)) } else { 1.0 } }
pub fn flags(npc: &str) -> Flags {
    if !on() { return Flags::default(); }
    with(|g| if g.flags.is_empty() { Flags::default() } else { g.flags.get(&npc.to_ascii_lowercase()).cloned().unwrap_or_default() })
}
/// A pending force_fire order: (target, seconds since the order).
pub fn fire_order(npc: &str) -> Option<(FireAt, f32)> {
    if !on() { return None; }
    with(|g| if g.fire.is_empty() { None } else { g.fire.get(&npc.to_ascii_lowercase()).filter(|f| !f.2).map(|f| (f.0.clone(), f.1)) })
}
pub fn fired(npc: &str) { with(|g| if let Some(f) = g.fire.get_mut(&npc.to_ascii_lowercase()) { f.2 = true; }); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nat178_shot_runs_from_the_camera_to_the_nav() {
        let (a, b) = (Pose { pos: Vec3::ZERO, fwd: Vec3::Z }, Pose { pos: Vec3::new(10.0, 2.0, 0.0), fwd: Vec3::X });
        let at = |t: f32| eval(&Shot { from: a, to: b, t, dur: 2.0 });
        assert!((at(0.0).pos - a.pos).length() < 1e-4 && (at(2.0).pos - b.pos).length() < 1e-4);
        assert!((at(1.0).pos - Vec3::new(5.0, 1.0, 0.0)).length() < 1e-3, "{:?}", at(1.0));
        assert!((at(1.0).fwd.length() - 1.0).abs() < 1e-4);
        assert!((eval(&Shot { from: a, to: b, t: 0.0, dur: 0.0 }).pos - b.pos).length() < 1e-6, "0 s = cut");
    }

    #[test]
    fn nat178_camera_angles_match_the_forward() {
        for f in [Vec3::new(-0.85, -0.43, 0.29), Vec3::Z, Vec3::new(0.3, 0.2, -0.9)] {
            let f = f.normalize();
            let c = FlyCamera { yaw_deg: (-f.x).atan2(-f.z).to_degrees(), pitch_deg: f.y.asin().to_degrees(), ..Default::default() };
            assert!((c.forward() - f).length() < 1e-4);
        }
    }
}
