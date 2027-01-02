// SPDX-License-Identifier: Apache-2.0
//! fix178 #63 HIT178: which flinch a melee victim plays, by the retail rule, and the clip's own stagger step.
//!
//! VERIFIED (exe sub_82453D58, called by the flinch starter sub_82458EB8; table keys in GML1.xtbl / PML1.xtbl):
//! - `to` = flat unit vector victim -> attacker, `r` = to . victim right, `f` = to . victim forward.
//!   r > 0.7071 = 'flinch melee right', r < -0.7071 = 'left', f < -0.7071 = 'back', else front.
//! - 'high' if the hit point is more than 0.8 x 1.775 m (= 1.42 m) over the victim's feet, else 'low'.
//! - front: f >= 0.9659 (15 deg) = 'front right' for r > 0, else 'front left'; wider than that = plain 'front'.
//! - bullets (sub_82453C20): 'flinch bullet right / left / back / front' with the same 0.7071 limits.
//! - a new flinch starts from the first frame and cancels the victim's own melee move.
//! Before: 4 clips for everything (the bullet clips on the sides, always the high front / back one) and the victim stood
//! still: the root motion of the clip was never applied to peds or mission actors.
//! GUESSED: the step stops at walls / the edge of the ped mesh; X of the clip travel is mirrored (as STEP121).
//! DEFAULT ON since s190 (looked: punches and sprint bumps, old vs new), STILWATER_HIT178=0 = old.

use glam::{Quat, Vec3};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HIT178").map_or(true, |v| v.trim() != "0"))
}

/// Slots of [`CLIPS`] / [`PLAYER_KEYS`].
pub(crate) const COUNT: usize = 14;
/// GML1 file of each slot (actions 'flinch melee ...' / 'flinch bullet ...').
pub(crate) const CLIPS: [&str; COUNT] = [
    "gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_stm", // front high / low
    "gml1_mc_rd_flnch_upr", "gml1_mc_rd_flnch_lwl", // front right high / low
    "gml1_mc_rd_flnch_upl", "gml1_mc_rd_flnch_lwr", // front left high / low
    "gml1_mc_rd_flnch_bhh", "gml1_mc_rd_flnch_bhl", // back high / low
    "gml1_mc_rd_flnfa_lft", "gml1_mc_rd_flnfa_rgt", // left, right (high = low in the table)
    "gml1_mc_rd_flnfa_frn", "gml1_mc_rd_flnfa_bck", "gml1_mc_rd_flnfa_lft", "gml1_mc_rd_flnfa_rgt", // bullet
];
/// The player's own clips (PML1: the low pair is named the other way round there) and MeleeBook keys.
pub(crate) const PLAYER_KEYS: [(&str, &str); 10] = [
    ("m17_flinch_178fh", "pml1_mc_rd_flnch_frn"), ("m17_flinch_178fl", "pml1_mc_rd_flnch_stm"),
    ("m17_flinch_178rh", "pml1_mc_rd_flnch_upr"), ("m17_flinch_178rl", "pml1_mc_rd_flnch_lwr"),
    ("m17_flinch_178lh", "pml1_mc_rd_flnch_upl"), ("m17_flinch_178ll", "pml1_mc_rd_flnch_lwl"),
    ("m17_flinch_178bh", "pml1_mc_rd_flnch_bhh"), ("m17_flinch_178bl", "pml1_mc_rd_flnch_bhl"),
    ("m17_flinch_178sl", "pml1_mc_rd_flnfa_lft"), ("m17_flinch_178sr", "pml1_mc_rd_flnfa_rgt"),
];

/// Metres added along the attacker's forward to both ends of the limb sweep (VERIFIED sub_82456550: 0.15 x the human's forward row).
pub(crate) const AHEAD: f32 = 0.15;
const HIGH: f32 = 1.775 * 0.8;
const SIDE: f32 = std::f32::consts::FRAC_1_SQRT_2;
const HEAD_ON: f32 = 0.965_925_8;

/// The slot for a hit from `from` on a victim at `feet` that looks along `fwd`.
pub(crate) fn pick(fwd: Vec3, feet: Vec3, from: Vec3, hit_y: Option<f32>, bullet: bool) -> usize {
    let to = Vec3::new(from.x - feet.x, 0.0, from.z - feet.z).normalize_or_zero();
    let fw = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    // the same handedness as ped_react::side: left = fwd.z * to.x - fwd.x * to.z > 0
    let r = fw.x * to.z - fw.z * to.x;
    let f = fw.dot(to);
    let low = usize::from(hit_y.is_some_and(|y| y <= feet.y + HIGH));
    if bullet {
        return if r > SIDE { 13 } else if r < -SIDE { 12 } else if f < -SIDE { 11 } else { 10 };
    }
    if r > SIDE { 9 } else if r < -SIDE { 8 } else if f < -SIDE { 6 + low } else if f >= HEAD_ON { if r > 0.0 { 2 + low } else { 4 + low } } else { low }
}

/// fix178 #74 BUMP178: the player runs into a ped. VERIFIED (exe sub_82451B48, contact handler): only a SPRINTING player (flag 4 of
/// the player byte +3592, set by the sprint states / the stamina drain) does anything to an ambient NPC: the NPC plays the
/// melee flinch 'high' by side (it stumbles), shouts 'voice - startled line / shout', and 1000 ms later (event 3) stops, looks at
/// the player's head for 3000 ms and says 'misc - collision with pc'. Walking / jogging into him = only the physical block.
/// Old: 'react avoid person' + the collision line on every touch (no code path in the exe uses that clip index).
/// GUESSED: contact distance, he turns his body to look. DEFAULT ON since s190, STILWATER_BUMP178=0 = old (needs HIT178).
pub(crate) fn bump_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_BUMP178").map_or(true, |v| v.trim() != "0"))
}
/// Centre distance that counts as touching (player 0.35 + ped 0.30 + a little, GUESSED).
pub(crate) const BUMP_R: f32 = 0.78;
pub(crate) const BUMP_LINE: f32 = 1.0;
pub(crate) const BUMP_LOOK: f32 = 3.0;
/// The player sprints this frame (player.rs).
pub(crate) static SPRINT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn sprinting() -> bool { SPRINT.load(std::sync::atomic::Ordering::Relaxed) }

thread_local! {
    /// Hit point height + bullet flag of this frame's hits, by victim id (combat -> peds / mission actors).
    static HITS: RefCell<HashMap<u64, (f32, bool)>> = RefCell::new(HashMap::new());
    /// Mission actors whose current action clip is a flinch.
    static ACTORS: RefCell<HashSet<u64>> = RefCell::new(HashSet::new());
    static CLIP_CACHE: RefCell<Vec<Option<sr_anim::Anim>>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn note(id: u64, y: f32, bullet: bool) {
    if !on() { return; }
    HITS.with(|h| { let mut h = h.borrow_mut(); if h.len() > 256 { h.clear(); } h.insert(id, (y, bullet)); });
}
pub(crate) fn take(id: u64) -> Option<(f32, bool)> { HITS.with(|h| h.borrow_mut().remove(&id)) }

/// Clips for mission actors (main thread, from the ped clip set).
pub(crate) fn set_clips(get: impl Fn(usize) -> Option<sr_anim::Anim>) {
    let v: Vec<_> = (0..COUNT).map(get).collect();
    for (i, a) in v.iter().enumerate() {
        if let Some(a) = a { log::info!("hit178: {} {:.2} s travel {:.2?} keys {}", CLIPS[i], a.duration(), total(a), a.motion.as_ref().map_or(0, |m| m.pos_times.len())); }
    }
    CLIP_CACHE.with(|c| *c.borrow_mut() = v);
}
/// The clip a mission actor flinches with (None = clips not loaded: caller keeps its old pick).
pub(crate) fn actor_flinch(id: u64, feet: Vec3, yaw: f32, from: Vec3) -> Option<sr_anim::Anim> {
    if !on() { return None; }
    let (y, bullet) = take(id).map_or((None, false), |(y, b)| (Some(y), b));
    let k = pick(Vec3::new(yaw.sin(), 0.0, yaw.cos()), feet, from, y, bullet);
    let a = CLIP_CACHE.with(|c| c.borrow().get(k).cloned().flatten())?;
    ACTORS.with(|s| s.borrow_mut().insert(id));
    log::info!("hit178: actor {id} flinch {}", CLIPS[k]);
    Some(a)
}
pub(crate) fn mark_actor(id: u64) { if on() { ACTORS.with(|s| s.borrow_mut().insert(id)); } }
pub(crate) fn clear_actor(id: u64) { ACTORS.with(|s| s.borrow_mut().remove(&id)); }
/// Velocity of the flinch step of actor `id` for this frame (None = its clip is not a flinch).
pub(crate) fn actor_step(id: u64, a: &sr_anim::Anim, t0: f32, t1: f32, yaw: f32, dt: f32) -> Option<Vec3> {
    if !on() || dt <= 1e-5 || !ACTORS.with(|s| s.borrow().contains(&id)) { return None; }
    Some(travel(a, t0, t1, yaw) / dt)
}

fn at(a: &sr_anim::Anim, t: f32) -> Vec3 {
    let end = a.duration().max(1e-3);
    let t = t.clamp(0.0, end);
    a.motion.as_ref().filter(|m| m.pos_times.len() >= 2).and_then(|m| m.position_at(t * sr_anim::TICKS_PER_SECOND)).unwrap_or_else(|| a.root_motion_translation * (t / end))
}
fn total(a: &sr_anim::Anim) -> Vec3 { at(a, a.duration()) - at(a, 0.0) }

/// World step of a body with ped yaw `yaw` (forward = sin, cos) while its clip runs from `t0` to `t1`.
pub(crate) fn travel(a: &sr_anim::Anim, t0: f32, t1: f32, yaw: f32) -> Vec3 {
    let d = at(a, t1) - at(a, t0);
    let w = Quat::from_rotation_y(yaw) * Vec3::new(-d.x, 0.0, d.z);
    if w.is_finite() && w.length() < 0.5 { w } else { Vec3::ZERO }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hit178_retail_flinch_pick() {
        let f = Vec3::Z; // looks along +Z: left = +X (ped_react::side)
        let p = |x: f32, z: f32, y: f32| CLIPS[pick(f, Vec3::ZERO, Vec3::new(x, 0.0, z), Some(y), false)];
        assert_eq!(p(1.0, 0.1, 1.5), "gml1_mc_rd_flnfa_lft");
        assert_eq!(p(-1.0, 0.1, 1.5), "gml1_mc_rd_flnfa_rgt");
        assert_eq!(p(0.0, -1.0, 1.5), "gml1_mc_rd_flnch_bhh");
        assert_eq!(p(0.0, -1.0, 1.0), "gml1_mc_rd_flnch_bhl");
        assert_eq!(p(-0.1, 1.0, 1.5), "gml1_mc_rd_flnch_upr");
        assert_eq!(p(0.1, 1.0, 1.0), "gml1_mc_rd_flnch_lwr");
        assert_eq!(p(0.5, 1.0, 1.5), "gml1_mc_rd_flnch_frn");
        assert_eq!(p(0.5, 1.0, 1.42), "gml1_mc_rd_flnch_stm");
        assert_eq!(pick(f, Vec3::ZERO, Vec3::Z, None, true), 10);
    }
}
