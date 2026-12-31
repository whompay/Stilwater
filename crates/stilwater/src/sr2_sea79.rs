// SPDX-License-Identifier: Apache-2.0
//! sea79: SR2 tss01 boat chase ('Defend the boat') on the water. STILWATER_SEA79=0 = old (esc69 boat chase).
//! s79 baseline (job 9880, boat checkpoint, no GOD68): the 5 police speedboats (tss01_$boat1-5, boat_speed01) all
//! converged on ONE point exactly 40 m behind the yacht (esc69 goal 'tp - dir*25' at 20 m/s, 'alongside' at 12 m/s =
//! slower than the yacht -> they fell back to 40 m and stacked inside each other), the boat cops never fought (no alert:
//! on_sight false, 40 m = SEE_FAR edge) and the boats were rigid, wake-less cut-outs.
//! What this file adds (all GUESSED, retail boat AI / effectx not decoded):
//! - formation: each chasing boat takes its own slot beside / behind the target (by its name digit), matches the
//!   target's speed and catches up (max 28 m/s), turns with a rate limit and faces its direction of travel; boats keep
//!   10 m apart; y stays on the sea sheet (water78 VERIFIED retail sr2_chunk140_al sr2-water3_s y -6.0).
//! - retail tss01 set_cops_shooting_from_vehicles(true) + inv_item_add m16 / npc_unholster_best_weapon on the boat
//!   crews (tss01.lua tss01_attack_yacht_first_wave): the armed passengers of chasing boats / helis attack the player
//!   (drivers keep driving, sr2_police66 world70 rider rules). STILWATER_SEA79_FIRE=0 = they stay passive.
//! - retail vehicle_flee (tss01_completed: boats retreat) = run away from the player at full speed.
//! - look: enemy boats ride the swell (bob + bow-up pitch with speed + bank into turns) and every moving boat (also
//!   the player's yacht) leaves a foam wake on the water from its retail 'splash_back' point + bow spray at
//!   'splash_front' (car_pc points, VERIFIED names). STILWATER_SEA79_WAKE=0 = no wake / spray.

use glam::{Mat4, Vec3};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEA79").map_or(true, |v| v.trim() != "0")) // sea79: default ON (9881/9882 verified, =0 old)
}
fn sub(tag: &str) -> bool {
    static S: [std::sync::OnceLock<bool>; 2] = [std::sync::OnceLock::new(), std::sync::OnceLock::new()];
    let i = if tag == "FIRE" { 0 } else { 1 };
    on() && *S[i].get_or_init(|| std::env::var(format!("STILWATER_SEA79_{tag}")).map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn fire_on() -> bool { sub("FIRE") }
fn wake_on() -> bool { sub("WAKE") }

/// retail sea sheet height near the tss01 docks / bay (water78 VERIFIED, sr2_chunk140_al sr2-water3_s)
pub(crate) const WATER_Y: f32 = -6.0;
/// GUESSED boat_speed01 handling (retail boat physics not decoded)
const MAX_SPEED: f32 = 28.0;
const ACCEL: f32 = 6.0;
const DECEL: f32 = 9.0;
const TURN: f32 = 0.9;
/// GUESSED formation slots (side m, back m) in the target's frame, by boat name digit 1..5 (+ extra boats wrap)
const SLOTS: [(f32, f32); 6] = [(-16.0, 6.0), (16.0, 10.0), (-26.0, 18.0), (24.0, 2.0), (-34.0, 6.0), (34.0, 14.0)];

#[derive(Default)]
struct Boat { yaw: f32, speed: f32, init: bool, armed: bool, t: f32 }

#[derive(Default)]
struct St {
    boats: HashMap<String, Boat>,
    flee: HashMap<String, Vec3>,
    /// wake trail per vehicle (engine space stern points, time s, speed m/s)
    trail: HashMap<String, VecDeque<(Vec3, f32, f32)>>,
    /// last engine pose per vehicle for the draw-side speed / yaw rate (pos, yaw, time)
    last: HashMap<String, (Vec3, f32, f32, f32, f32)>,
    cards: Vec<sr_render::ParticleCard>,
    log_t: f32,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

fn wrap(mut a: f32) -> f32 { while a > std::f32::consts::PI { a -= std::f32::consts::TAU; } while a < -std::f32::consts::PI { a += std::f32::consts::TAU; } a }
fn fwd(yaw: f32) -> Vec3 { Vec3::new(yaw.sin(), 0.0, yaw.cos()) }

/// new mission / restart: forget all boat states
pub(crate) fn reset() { ST.with(|s| *s.borrow_mut() = St::default()); }

/// sea79: one chasing boat this frame (game space). `tp` target pos, `tyaw` / `tspeed` target heading + speed,
/// `others` = the other chasing boats' positions. Writes v.path / v.speed (sr2_mission moves it along, facing travel).
/// Returns true the first time its crew should be armed (attack the player).
pub(crate) fn chase(name: &str, v: &mut crate::sr2_mission::Veh, tp: Vec3, tyaw: f32, tspeed: f32, others: &[Vec3], dt: f32) -> bool {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.flee.remove(name);
        let b = s.boats.entry(name.to_string()).or_default();
        if !b.init { b.init = true; b.yaw = v.yaw; b.speed = v.speed.max(10.0); }
        let k = name.chars().rev().find(|c| c.is_ascii_digit()).and_then(|c| c.to_digit(10)).unwrap_or(1).max(1) as usize - 1;
        let (side, back) = SLOTS[k % SLOTS.len()];
        b.t += dt;
        // GUESSED weave: each boat drifts +-5 m sideways / +-6 m fore-aft round its slot (no parade formation)
        let (side, back) = (side + (b.t * 0.35 + k as f32 * 1.7).sin() * 5.0, back + (b.t * 0.23 + k as f32 * 2.3).sin() * 6.0);
        let f = fwd(tyaw);
        let r = Vec3::new(f.z, 0.0, -f.x);
        let mut goal = tp + r * side - f * back;
        // keep off the target's hull (yacht ~24 m x 5 m, origin mid-ship; GUESSED clearance 9 m lateral): a boat inside the
        // box beside the target first moves out to its own side
        let rel = Vec3::new(v.pos.x - tp.x, 0.0, v.pos.z - tp.z);
        let (lat, lon) = (rel.dot(r), rel.dot(f));
        if lat.abs() < 9.0 && lon > -20.0 && lon < 16.0 { goal = tp + r * (if lat >= 0.0 { 12.0 } else { -12.0 }) + f * lon; }
        // slot on the other side (9882: boat1 + boat2 ran 9 m apart on one side): cross behind the stern, not through the hull
        else if lat * side < 0.0 && lat.abs() < 30.0 && lon > -24.0 { goal = tp - f * 28.0 + r * side.signum() * 3.0; }
        // keep apart from the other boats (GUESSED 10 m)
        for o in others {
            let d = Vec3::new(goal.x - o.x, 0.0, goal.z - o.z);
            let l = d.length();
            if l < 10.0 { goal += if l > 0.1 { d / l } else { r } * (10.0 - l); }
        }
        let to = Vec3::new(goal.x - v.pos.x, 0.0, goal.z - v.pos.z);
        let dist = to.length();
        // aim a bit ahead of the slot along the target heading -> the boat lines up with the target near its slot
        let mut aim = to + f * if dist < 40.0 { 14.0 } else { 0.0 };
        // boat-to-boat clearance (GUESSED 9 m): steer away from a boat that is too close now
        for o in others {
            let d = Vec3::new(v.pos.x - o.x, 0.0, v.pos.z - o.z);
            let l = d.length();
            if l < 9.0 && l > 0.01 { aim += d / l * (9.0 - l) * 3.0; }
        }
        let want_yaw = if aim.length() > 0.5 { aim.x.atan2(aim.z) } else { tyaw };
        let along = to.dot(f);
        let mut want = if dist > 60.0 { MAX_SPEED } else { (tspeed + (along * 0.5).clamp(-8.0, 14.0)).clamp(0.0, MAX_SPEED) };
        let turn = wrap(want_yaw - b.yaw);
        if turn.abs() > 1.2 { want = want.min(12.0); } // GUESSED: slow down for a hard turn
        let rate = TURN * (0.4 + 0.6 * (b.speed / 15.0).min(1.0));
        b.yaw = wrap(b.yaw + turn.clamp(-rate * dt, rate * dt));
        b.speed = if want > b.speed { (b.speed + ACCEL * dt).min(want) } else { (b.speed - DECEL * dt).max(want) };
        let h = fwd(b.yaw);
        v.pos.y = if (v.pos.y - WATER_Y).abs() < 3.0 { WATER_Y } else { v.pos.y };
        let l = (b.speed * 1.5).max(4.0);
        v.path = vec![Vec3::new(v.pos.x + h.x * l, v.pos.y, v.pos.z + h.z * l)];
        v.speed = b.speed.max(0.01);
        v.moving = true;
        v.yaw = b.yaw;
        let arm = !b.armed && dist < 90.0;
        if arm { b.armed = true; }
        arm
    })
}

/// helis: arm the crew once (no movement change)
pub(crate) fn arm_once(name: &str) -> bool {
    ST.with(|s| { let mut s = s.borrow_mut(); let b = s.boats.entry(name.to_string()).or_default(); let a = !b.armed; b.armed = true; a })
}

/// retail vehicle_flee: away from `from` (game) at full speed
pub(crate) fn flee(name: &str, v: &mut crate::sr2_mission::Veh, from: Vec3) {
    let d = Vec3::new(v.pos.x - from.x, 0.0, v.pos.z - from.z);
    let d = if d.length() > 0.1 { d.normalize() } else { fwd(v.yaw) };
    ST.with(|s| { let mut s = s.borrow_mut(); s.flee.insert(name.to_string(), d); s.boats.remove(name); });
    v.path = vec![v.pos + d * 600.0];
    v.speed = if v.kind.to_ascii_lowercase().contains("boat") { MAX_SPEED } else { 24.0 };
    v.moving = true;
    log::info!("sea79: vehicle_flee {name} ({}) away from the player", v.kind);
}

/// shoot86: retail vehicle_flee -> this boat / heli stopped the attack.
pub(crate) fn fleeing86(name: &str) -> bool { ST.with(|s| s.borrow().flee.contains_key(name)) } // shoot86

/// periodic chase log (game pos, yaw deg, speed)
pub(crate) fn log(io: &crate::sr2_mission::Io, dt: f32) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        s.log_t += dt;
        if s.log_t < 3.0 { return; }
        s.log_t = 0.0;
        let mut l: Vec<String> = s.boats.iter().filter_map(|(n, b)| io.vehicles.get(n).filter(|v| v.shown && !v.destroyed && v.kind.to_ascii_lowercase().contains("boat")).map(|v| format!("{} ({:.0} {:.1} {:.0}) yaw {:.0} {:.1} m/s d {:.0}", n.trim_start_matches("tss01_$"), v.pos.x, v.pos.y, v.pos.z, b.yaw.to_degrees(), b.speed, v.pos.distance(io.player)))).collect();
        l.sort();
        if !l.is_empty() { log::info!("sea79: boats {l:?}"); }
    });
}

/// draw side (flow62 push): extra hull motion for an enemy boat (engine model space multiply), and the wake feed.
/// `xf` = vehicle engine transform, `pts` = its car_pc points (engine car space), t = seconds.
pub(crate) fn boat_draw(name: &str, xf: Mat4, pts: &[(String, Vec3)], t: f32, tilt: bool) -> Mat4 {
    if !on() { return xf; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let pos = xf.transform_point3(Vec3::ZERO);
        let zf = xf.transform_vector3(Vec3::Z);
        let yaw = zf.x.atan2(zf.z);
        let e = s.last.entry(name.to_string()).or_insert((pos, yaw, t, 0.0, 0.0));
        let dt = (t - e.2).max(0.0);
        if dt > 1e-3 {
            let sp = Vec3::new(pos.x - e.0.x, 0.0, pos.z - e.0.z).length() / dt;
            let yr = wrap(yaw - e.1) / dt;
            let k = 1.0 - (-dt / 0.4).exp();
            e.3 += (sp.min(40.0) - e.3) * k;
            e.4 += (yr.clamp(-1.5, 1.5) - e.4) * k;
            e.0 = pos; e.1 = yaw; e.2 = t;
        }
        let (speed, yrate) = (e.3, e.4);
        // wake: stern point history (every 0.12 s while moving)
        if wake_on() {
            let stern = pts.iter().find(|p| p.0.eq_ignore_ascii_case("splash_back")).map_or(Vec3::new(0.0, 0.0, -4.0), |p| p.1);
            let sp = xf.transform_point3(stern);
            let tr = s.trail.entry(name.to_string()).or_default();
            if speed > 2.0 && tr.back().map_or(true, |b| t - b.1 > 0.12) { tr.push_back((Vec3::new(sp.x, WATER_Y + 0.06, sp.z), t, speed)); }
            while tr.front().is_some_and(|f| t - f.1 > 3.2) { tr.pop_front(); }
            let bow = pts.iter().find(|p| p.0.eq_ignore_ascii_case("splash_front")).map(|p| xf.transform_point3(p.1));
            let mut cards = std::mem::take(&mut s.cards);
            let tr = s.trail.get(name).unwrap();
            let pts2: Vec<(Vec3, f32, f32)> = tr.iter().copied().chain(std::iter::once((Vec3::new(sp.x, WATER_Y + 0.06, sp.z), t, speed))).collect();
            for w in pts2.windows(2) {
                let (a, b) = (w[0], w[1]);
                let ax = b.0 - a.0;
                if ax.length() < 0.05 || ax.length() > 12.0 { continue; }
                let age = (t - a.1).max(0.0);
                let fade = (1.0 - age / 3.2).clamp(0.0, 1.0) * (a.2 / 12.0).clamp(0.2, 1.0);
                let yaw_w = ax.x.atan2(-ax.z);
                // soft-masked segments overlap 2x so the foam reads as one band (9881: 1x = a dotted line of ovals)
                cards.push(sr_render::ParticleCard { pos: a.0 - ax * 0.5, axis: ax * 2.0, size: 0.9 + age * 2.2, colour: [0.85, 0.9, 0.92, 0.22 * fade], soft: true, lit: true, world_yaw: Some(yaw_w), ..Default::default() });
            }
            if let Some(bw) = bow && speed > 5.0 && crate::sr2_shoot86::aim86() {
                // aim86b (user c86_1: grey round discs around the speedboats): bow spray = two thin sheets thrown out / back off the
                // bow on each side (GUESSED shape of retail boat_speed01_spray), not 3 round 1-3 m soft billboards. =0 old (STILWATER_AIM86).
                let side = xf.transform_vector3(Vec3::X).normalize_or_zero();
                let back = -xf.transform_vector3(Vec3::Z).normalize_or_zero();
                let k = (speed / 20.0).min(1.0);
                for i in [-1.0f32, 1.0] {
                    let ph = t * 9.0 + i * 1.7 + name.len() as f32;
                    let len = (0.8 + 1.6 * k) * (0.85 + 0.15 * ph.sin());
                    let p = Vec3::new(bw.x, WATER_Y + 0.15, bw.z) + side * i * 0.45;
                    let ax = (side * i * 0.9 + back * 1.0 + Vec3::Y * 0.35).normalize_or_zero() * len;
                    cards.push(sr_render::ParticleCard { pos: p, axis: ax, size: 0.12 + 0.12 * k, colour: [0.9, 0.93, 0.95, 0.28 * k], soft: true, lit: true, ..Default::default() });
                }
            } else if let Some(bw) = bow && speed > 5.0 {
                for i in 0..3 {
                    let ph = t * 7.0 + i as f32 * 2.1 + name.len() as f32;
                    let p = Vec3::new(bw.x + ph.sin() * 0.6, WATER_Y + 0.35 + 0.25 * (ph * 1.3).cos().abs(), bw.z + ph.cos() * 0.6);
                    cards.push(sr_render::ParticleCard { pos: p, size: 0.6 + 0.04 * speed.min(25.0), rotation: ph, colour: [0.9, 0.93, 0.95, 0.30 * (speed / 20.0).min(1.0)], soft: true, lit: true, ..Default::default() });
                }
            }
            s.cards = cards;
        }
        if !tilt { return xf; }
        // GUESSED swell: bob 0.07 m, bow-up pitch up to 5 deg at speed, bank into turns up to 8 deg
        let ph = name.len() as f32 * 0.7;
        let bob = (t * 1.6 + ph).sin() * 0.07;
        let pitch = -(speed / 25.0).min(1.0) * 5f32.to_radians() + (t * 1.3 + ph).sin() * 1.2f32.to_radians();
        let roll = (yrate / 1.5) * 8f32.to_radians() + (t * 1.1 + ph * 2.0).sin() * 1.5f32.to_radians();
        xf * Mat4::from_translation(Vec3::Y * bob) * Mat4::from_rotation_x(pitch) * Mat4::from_rotation_z(roll)
    })
}

/// start of a draw frame: drop last frame's wake cards (flow62 push refills them)
pub(crate) fn begin_draw() { ST.with(|s| s.borrow_mut().cards.clear()); }

/// wake / spray cards for the particle pass (sr2_marker66 frame)
pub(crate) fn cards79() -> Vec<sr_render::ParticleCard> { if !wake_on() { return Vec::new(); } ST.with(|s| s.borrow().cards.clone()) }
