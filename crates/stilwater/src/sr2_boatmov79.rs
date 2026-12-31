// SPDX-License-Identifier: Apache-2.0
//! boatmov79: SR2 mission boats (tss01 yacht tss01_$v000 boat_yacht02 driven by Carlos along tss01_$path000, the police
//! speedboats boat_speed01) move like boats. STILWATER_BOATMOV79=1 (=0 / unset = old node-to-node step).
//! Before (s79 cam79 job 9860 per-frame log): sr2_mission world58 moved every vehicle straight from node to node at a
//! constant 14 m/s from frame 0 and set yaw = segment direction -> the yacht's yaw SNAPPED up to 69 deg in one frame at
//! every path node (passenger_4 seat 7.8 m aft jumped up to 9 m sideways = the camera jump), no speed ramp, the hull
//! rigid and flat on the water.
//! Now (all GUESSED handling - retail boat physics / AI driving not decoded; retail data used: path nodes, script cruise
//! speed (vehicle_speed_override / cancel), car_pc hull + splash points, sea sheet y -6.0 VERIFIED water78):
//! - path following: pure pursuit on the node polyline (carrot = lookahead point ahead of the boat's projection on the
//!   current segment), yaw-rate limited with rotational inertia, accel / brake ramps, slows for sharp corners and brakes
//!   into the last node; nodes are popped when reached / passed (vehicle_pathfind_check_done still works). Boats driven
//!   by sea79 chase() (a fresh 1-node goal every frame) go through the same steering.
//! - hull motion (every shown boat, also parked / chasing): swell heave + pitch + roll, bow lift with speed, bank in
//!   turns, small planing rise for speedboats -> Veh.mov79 (heave, pitch, roll), applied inside sr2_flow62::xform62 so
//!   the draw, the riders' seats (Carlos driver, player passenger_4), sirens and the camera all use one pose.
//! QA: STILWATER_BOATMOV79_LOG=1 -> 'boatmov79 f:' per frame for the player's boat, every 1 s for the others.

use glam::Vec3;
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOATMOV79").is_ok_and(|v| v.trim() == "1"))
}
fn log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOATMOV79_LOG").is_ok_and(|v| v.trim() == "1"))
}
/// a boat kind (retail SR2 boat_* vehicles)
pub(crate) fn is_boat(kind: &str) -> bool { kind.to_ascii_lowercase().contains("boat") }

/// GUESSED handling per hull (retail boat physics not decoded). Angles rad, speeds m/s.
struct Hull {
    accel: f32, brake: f32,
    turn_max: f32, turn_full: f32, turn_gain: f32, yaw_tau: f32,
    look_k: f32, look_min: f32, look_max: f32, cap_min: f32, stop_r: f32,
    bob: f32, period: f32, swell_pitch: f32, swell_roll: f32,
    lift: f32, lift_speed: f32, bank: f32, plane: f32,
    /// added heave: hull origin vs the sea sheet (GUESSED from the car_pc hull bbox / splash points, see boatmov79_dump)
    draft: f32,
}
fn hull(kind: &str) -> Hull {
    if kind.to_ascii_lowercase().contains("yacht") {
        // ~20 m displacement yacht: slow to turn, long gentle swell motion, small bow rise, leans OUT of turns
        Hull { accel: 2.2, brake: 3.0, turn_max: 0.42, turn_full: 8.0, turn_gain: 1.4, yaw_tau: 0.6,
            look_k: 1.5, look_min: 14.0, look_max: 32.0, cap_min: 10.0, stop_r: 6.0,
            bob: 0.09, period: 6.0, swell_pitch: 0.8f32.to_radians(), swell_roll: 1.3f32.to_radians(),
            lift: 2.5f32.to_radians(), lift_speed: 16.0, bank: -2.0f32.to_radians(), plane: 0.05, draft: 0.0 }
    } else {
        // speedboat: quick, planes at speed (bow up), banks INTO turns
        Hull { accel: 6.0, brake: 9.0, turn_max: 1.0, turn_full: 10.0, turn_gain: 2.2, yaw_tau: 0.3,
            look_k: 1.1, look_min: 8.0, look_max: 26.0, cap_min: 6.0, stop_r: 4.0,
            bob: 0.07, period: 3.4, swell_pitch: 1.6f32.to_radians(), swell_roll: 2.2f32.to_radians(),
            lift: 6.0f32.to_radians(), lift_speed: 22.0, bank: 9.0f32.to_radians(), plane: 0.18, draft: 0.0 }
    }
}

#[derive(Default)]
struct B {
    init: bool,
    /// steering state
    speed: f32, yr: f32, prev: Vec3, last_goal: Option<Vec3>, last_len: usize, node_t: f32, chg: f32, at: Vec3, ended: bool,
    /// hull motion state (measured from the pose, so it works for any mover)
    mpos: Vec3, myaw: f32, msp: f32, myr: f32, pitch: f32, roll: f32, heave: f32, ph: f32, log_t: f32,
}
#[derive(Default)]
struct St { b: HashMap<String, B>, t: f32 }
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

fn wrap(mut a: f32) -> f32 { while a > std::f32::consts::PI { a -= std::f32::consts::TAU; } while a < -std::f32::consts::PI { a += std::f32::consts::TAU; } a }
fn fwd(yaw: f32) -> Vec3 { Vec3::new(yaw.sin(), 0.0, yaw.cos()) }
fn flat(v: Vec3) -> Vec3 { Vec3::new(v.x, 0.0, v.z) }

/// sr2_mission world58: drive one boat this frame along v.path (replaces the node-to-node step for boats).
pub(crate) fn step(name: &str, v: &mut crate::sr2_mission::Veh, dt: f32) {
    if dt <= 0.0 { return; }
    let h = hull(&v.kind);
    ST.with(|st| {
        let mut st = st.borrow_mut();
        let b = st.b.entry(name.to_string()).or_default();
        if !b.init || flat(v.pos - b.at).length() > 5.0 {
            // first frame / teleported by the script: start from rest at the new place
            if b.init { log::info!("boatmov79: {name} moved by the script ({:.1} m) -> steering restarts from rest", flat(v.pos - b.at).length()); }
            b.init = true; b.speed = 0.0; b.yr = 0.0; b.prev = v.pos; b.node_t = 0.0;
        }
        // a new path (other goal / longer) starts from where the boat is
        let goal = v.path.last().copied();
        let changed = goal != b.last_goal || v.path.len() > b.last_len;
        if changed { b.prev = v.pos; b.node_t = 0.0; b.ended = false; }
        b.chg = b.chg * (-dt).exp() + if changed { 1.0 } else { 0.0 };
        let steer_goal = b.chg > 2.0; // goal moves every frame (sea79 chase): a steering target, not a place to stop at
        // pop reached / passed nodes
        if v.moving {
            let cap = (b.speed * 0.6).max(h.cap_min);
            while !v.path.is_empty() {
                let (a, n) = (b.prev, v.path[0]);
                let seg = flat(n - a);
                let l2 = seg.length_squared();
                let u = if l2 > 1e-4 { flat(v.pos - a).dot(seg) / l2 } else { 1.0 };
                let d = flat(n - v.pos).length();
                let last = v.path.len() == 1;
                let reach = if last { h.stop_r } else { cap };
                if d < reach || (u >= 1.0 && (!last || d < reach * 3.0)) || b.node_t > 30.0 {
                    if b.node_t > 30.0 { log::warn!("boatmov79: {name} gave up on node {n:?} after 30 s ({d:.1} m)"); }
                    b.prev = v.path.remove(0);
                    b.node_t = 0.0;
                    continue;
                }
                break;
            }
            if v.path.is_empty() { v.moving = false; if !b.ended { b.ended = true; log::info!("sr2mission58: vehicle {name} reached the end of its path {:?} (boatmov79, {:.1} m/s)", v.pos, b.speed); } }
        }
        b.node_t += dt;
        let cruise = if v.moving { v.speed.max(0.0) } else { 0.0 };
        let mut want_speed = cruise;
        let mut want_yaw = v.yaw;
        let mut carrot_y = v.pos.y;
        if v.moving && !v.path.is_empty() {
            let look = (b.speed * h.look_k).clamp(h.look_min, h.look_max);
            let (a, n) = (b.prev, v.path[0]);
            let seg = n - a;
            let l2 = flat(seg).length_squared();
            let u = if l2 > 1e-4 { (flat(v.pos - a).dot(flat(seg)) / l2).clamp(0.0, 1.0) } else { 1.0 };
            let mut p = a + seg * u;
            let mut rem = look;
            let mut carrot = n;
            let mut end_left = 0.0f32;
            let mut found = false;
            for q in v.path.iter() {
                let s = flat(*q - p).length();
                if !found {
                    if s >= rem && s > 1e-3 { carrot = p + (*q - p) * (rem / s); found = true; } else { rem -= s; carrot = *q; }
                }
                end_left += s;
                p = *q;
            }
            let to = flat(carrot - v.pos);
            if to.length() > 0.3 { want_yaw = to.x.atan2(to.z); }
            carrot_y = carrot.y;
            let err = wrap(want_yaw - v.yaw).abs();
            if err > 0.35 { want_speed *= (1.0 - (err - 0.35) / 1.4).clamp(0.3, 1.0); } // ease off for a sharp corner
            if !steer_goal { want_speed = want_speed.min((2.0 * h.brake * 0.7 * (end_left - h.stop_r * 0.5).max(0.0)).sqrt() + 0.8); } // brake into the last node
        }
        // yaw: rate-limited, with rotational inertia; a boat needs way on to turn well
        let err = wrap(want_yaw - v.yaw);
        let maxr = h.turn_max * (0.3 + 0.7 * (b.speed / h.turn_full).min(1.0));
        let want_r = (err * h.turn_gain).clamp(-maxr, maxr);
        b.yr += (want_r - b.yr) * (1.0 - (-dt / h.yaw_tau).exp());
        v.yaw = wrap(v.yaw + b.yr * dt);
        // speed ramps
        b.speed = if want_speed > b.speed { (b.speed + h.accel * dt).min(want_speed) } else { (b.speed - h.brake * dt).max(want_speed) };
        let f = fwd(v.yaw);
        v.pos.x += f.x * b.speed * dt;
        v.pos.z += f.z * b.speed * dt;
        v.pos.y += (carrot_y - v.pos.y).clamp(-2.0 * dt, 2.0 * dt);
        b.at = v.pos;
    });
}

/// sr2_mission world58, after the movers: hull motion of every shown boat -> v.mov79 (heave m, pitch rad, roll rad),
/// applied by sr2_flow62::xform62. Measured from the pose, so it works for any mover (script path, sea79 chase, flee).
pub(crate) fn motion(vehicles: &mut HashMap<String, crate::sr2_mission::Veh>, player_veh: Option<&str>, dt: f32) {
    if dt <= 0.0 { return; }
    ST.with(|st| {
        let mut st = st.borrow_mut();
        st.t += dt;
        let t = st.t;
        for (name, v) in vehicles.iter_mut() {
            if !v.shown || v.destroyed || !is_boat(&v.kind) { continue; }
            let h = hull(&v.kind);
            let b = st.b.entry(name.clone()).or_default();
            if b.ph == 0.0 { b.ph = 0.37 + name.bytes().map(|c| c as f32).sum::<f32>() * 0.137; b.mpos = v.pos; b.myaw = v.yaw; }
            let d = flat(v.pos - b.mpos);
            let fw = fwd(v.yaw);
            let sp = if d.length() > 8.0 { 0.0 } else { d.dot(fw) / dt };
            let yr = wrap(v.yaw - b.myaw) / dt;
            let k = 1.0 - (-dt / 0.35).exp();
            b.msp += (sp.clamp(-10.0, 45.0) - b.msp) * k;
            b.myr += (yr.clamp(-2.0, 2.0) - b.myr) * k;
            b.mpos = v.pos; b.myaw = v.yaw;
            let w = std::f32::consts::TAU / h.period;
            let ph = b.ph;
            let s = (b.msp / h.lift_speed).clamp(0.0, 1.2);
            // swell (two incommensurate sines per axis), calmer while planing fast
            let calm = 1.0 - 0.35 * s.min(1.0);
            let heave_w = h.bob * ((t * w + ph).sin() + 0.4 * (t * w * 1.73 + ph * 2.1).sin()) * calm;
            let pitch_w = h.swell_pitch * ((t * w * 0.91 + ph * 1.3).sin() + 0.35 * (t * w * 2.3 + ph).sin());
            let roll_w = h.swell_roll * ((t * w * 0.77 + ph * 0.6).sin() + 0.3 * (t * w * 1.9 + ph * 1.7).sin()) * calm;
            // bow up with speed (negative = bow up, engine Rx), bank with yaw rate (+yaw rate = turn to starboard), planing rise
            let tp = -h.lift * s.min(1.0) + pitch_w;
            let tr = h.bank * (b.myr / 0.6).clamp(-1.0, 1.0) * (b.msp / h.turn_full).clamp(0.0, 1.0) + roll_w;
            let th = h.draft + h.plane * s.min(1.0) + heave_w;
            let k2 = 1.0 - (-dt / 0.25).exp();
            b.pitch += (tp - b.pitch) * k2;
            b.roll += (tr - b.roll) * k2;
            b.heave += (th - b.heave) * k2;
            v.mov79 = Vec3::new(b.heave, b.pitch, b.roll);
            if log_on() {
                b.log_t += dt;
                let mine = player_veh.is_some_and(|p| p.eq_ignore_ascii_case(name));
                if mine || b.log_t >= 1.0 {
                    b.log_t = 0.0;
                    log::info!("boatmov79 f: {} t {t:.3} dt {dt:.4} pos ({:.2} {:.2} {:.2}) yaw {:.2} speed {:.2} drive {:.2} yr {:.3} heave {:.3} pitch {:.2} roll {:.2} nodes {} moving {} cruise {:.1}",
                        name.trim_start_matches("tss01_$"), v.pos.x, v.pos.y, v.pos.z, v.yaw.to_degrees(), b.msp, b.speed, b.myr, b.heave, b.pitch.to_degrees(), b.roll.to_degrees(), v.path.len(), v.moving, v.speed);
                }
            }
        }
    });
}

#[allow(dead_code)]
/// new mission: forget every boat
pub(crate) fn reset() { ST.with(|s| *s.borrow_mut() = St::default()); }

#[cfg(test)]
mod tests {
    /// boatmov79: retail boat tables + hull geometry dump (#[ignore]) -> _engine_scratch/s79/boatmov79/<boat>.txt
    /// (<boat>.xtbl, points, body bbox) for speeds / draft.
    #[test]
    #[ignore]
    fn boatmov79_dump() {
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s79/boatmov79");
        let _ = std::fs::create_dir_all(&out);
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("sr2 install");
        for name in ["boat_yacht02", "boat_speed01"] {
            let mut t = String::new();
            for tb in [name.to_string(), format!("{name}_cust")] {
                match inst.read(&format!("{tb}.xtbl")) { Some(b) => { t += &format!("==== {tb}.xtbl\n{}\n", String::from_utf8_lossy(&b)); } None => t += &format!("==== {tb}.xtbl MISSING\n") }
            }
            match sr_formats::sr2_vehicle::load_sr2_vehicle(name) {
                Ok(v) => {
                    t += "==== points\n";
                    for p in &v.points { t += &format!("{} {:?}\n", p.name, p.pos); }
                    for (i, bl) in v.blocks.iter().enumerate() { t += &format!("block {i} sphere {:?} lod0 bbox {:?}\n", bl.sphere, bl.lods.first().and_then(|l| l.bbox())); }
                    t += &format!("body block {}\n", v.body);
                    for p in &v.parts { t += &format!("part {} kind {} parent {} pos {:?} block {:?}\n", p.name, p.kind, p.parent, p.pos, p.block); }
                }
                Err(e) => t += &format!("load error {e}\n"),
            }
            std::fs::write(out.join(format!("{name}.txt")), &t).unwrap();
            eprintln!("boatmov79_dump {name}: {} bytes", t.len());
        }
    }
}
