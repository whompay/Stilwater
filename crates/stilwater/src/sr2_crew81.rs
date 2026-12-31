// SPDX-License-Identifier: Apache-2.0
//! crew81 (session 81): DEAD BOAT / HELI RIDERS LEAVE THEIR SEATS.
//! USER s81: "the NPC's just stay in their sitting animation after the boat is exploded."
//! Before: flow62 put every rider of a shown vehicle at its seat point and story70 SEAT70 played the retail seated loop on
//! it - also for wrecks (wreck80 keeps destroyed boats / helis drawn) and for riders shot dead (combat dead, still seated).
//! STILWATER_CREW81 (=0 old):
//! - vehicle destroyed (gun79 destroyed79 -> io destroyed, also when the wreck is hidden / WRECK80 off): every rider is
//!   killed (combat damage66 -> retail death fall clip C_FALL_BK = dead body pose) and THROWN out of the seat by the blast:
//!   retail explosions.xtbl 'Exp Boat' Impulse 20000 Radius 10 (boats) / 'Plane' Impulse 10000 Radius 15 (helis)
//!   (VERIFIED, wreck80 dump 10041) through the engine's polish57 blast-push rule (impulse * (1 - d / R) / 77 kg, 45-60 %
//!   upward, capped 9 m/s total / 4.5 m/s up - same rule as the SR1 path ragdolls) + the vehicle's velocity; the body
//!   tumbles away from the blast (back to the fire), burns (smoke80 burn80) while in the air, hits the sea with a splash
//!   (gun79 water splash + SFX_SPLASH), floats face up ~8 s, then sinks and is hidden 3 m under / after 25 s.
//! - rider shot dead on a live boat / heli: slumps over the side (small outward push, GUESSED) and falls into the sea the same way.
//! - only boats / helis (cars keep the old behaviour). GUESSED: float / sink times, tumble rate, the shot-dead push,
//!   body = the retail dead fall clip (no physics ragdoll on the SR2 mission path yet), sea = gun79 SEA_Y79 (no land test).
//! QA: STILWATER_CREW81_LOG=1 per-body log.
use glam::{Mat4, Quat, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CREW81").map_or(true, |v| v.trim() != "0")) // default ON (crew81 s81: 10162 verified, =0 old)
}
fn log_on() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_CREW81_LOG").is_ok_and(|v| v.trim() == "1")) }

const SEA: f32 = crate::sr2_gun79::SEA_Y79;
/// polish57 blast push (ragdoll.rs): body mass, total / upward caps
const BODY_KG: f32 = 77.0;
const DV_MAX: f32 = 9.0;
const UP_MAX: f32 = 4.5;
/// GUESSED: floating time, sink speed, life cap, feet-origin -> body centre (tumble pivot), seat (pelvis) -> feet origin
const FLOAT_S: f32 = 8.0;
const SINK: f32 = 0.35;
const LIFE: f32 = 25.0;
const PIVOT: f32 = 0.9;
const SEAT_DROP: f32 = 0.45;
/// floating body origin below the sea surface (lying clip: body ~0.25 m above its origin)
const FLOAT_Y: f32 = -0.12;

struct Seat { veh: String, at: Vec3, center: Vec3, vel: Vec3, seen: f32, heli: bool }
struct Body { p: Vec3, v: Vec3, face: Quat, axis: Vec3, ang: f32, spin: f32, age: f32, wet: Option<f32>, blast: bool, hidden: bool, log_t: f32 }

#[derive(Default)]
struct St { seats: HashMap<String, Seat>, bodies: HashMap<String, Body>, t0: Option<std::time::Instant>, rng: u32 }
thread_local! { static ST: RefCell<St> = RefCell::new(St { rng: 0x2545_f491, ..Default::default() }); }
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }
impl St {
    fn now(&mut self) -> f32 { self.t0.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f32() }
    fn rnd(&mut self) -> f32 { let mut r = self.rng; r ^= r << 13; r ^= r >> 17; r ^= r << 5; self.rng = r; (r % 10_000) as f32 / 10_000.0 }
}

fn class(kind: &str) -> Option<bool> {
    let k = kind.to_ascii_lowercase();
    if k.contains("heli") { Some(true) } else if k.contains("boat") || k.contains("yacht") { Some(false) } else { None }
}

/// flow62 seat loop (// crew81): rider `r` sits at engine seat point `at` of vehicle `vn`.
/// true = this rider is a dead body now (crew81 draws it) -> do not seat it.
pub(crate) fn seat81(r: &str, vn: &str, v: &crate::sr2_mission::Veh, at: Vec3) -> bool {
    if !on() { return false; }
    let Some(heli) = class(&v.kind) else { return false };
    let center = crate::sr2_flow62::xform62(v).transform_point3(Vec3::Y * 1.0);
    with(|s| {
        if s.bodies.contains_key(r) { return true; }
        let now = s.now();
        let e = s.seats.entry(r.to_string()).or_insert(Seat { veh: vn.to_string(), at, center, vel: Vec3::ZERO, seen: now, heli });
        let dt = now - e.seen;
        if dt > 1e-3 && e.veh == vn { let nv = (at - e.at) / dt; if nv.length() < 60.0 { e.vel = e.vel.lerp(nv, 0.5); } }
        e.veh = vn.to_string(); e.at = at; e.center = center; e.seen = now; e.heli = heli;
        false
    })
}

/// is `r` a thrown / floating dead rider (crew81 owns its transform)?
pub(crate) fn body81(r: &str) -> bool { on() && with(|s| s.bodies.contains_key(r)) }

fn start(s: &mut St, r: &str, st: &Seat, blast: bool) -> Body {
    let out = st.at - st.center;
    let mut h = Vec3::new(out.x, 0.0, out.z);
    if h.length() < 0.2 { let a = s.rnd() * std::f32::consts::TAU; h = Vec3::new(a.sin(), 0.0, a.cos()); }
    let h = h.normalize();
    let carry = Vec3::new(st.vel.x, st.vel.y.clamp(-3.0, 3.0), st.vel.z) * 0.8;
    let v = if blast {
        // retail explosions.xtbl (VERIFIED): Exp Boat Impulse 20000 R 10, Plane Impulse 10000 R 15; polish57 push rule
        let (imp, rad) = if st.heli { (10000.0, 15.0) } else { (20000.0, 10.0) };
        let d = out.length();
        let dv = (imp * (1.0 - d / rad).max(0.0) / BODY_KG).min(DV_MAX);
        let up = (dv * (0.45 + 0.15 * s.rnd())).min(UP_MAX);
        let hor = (dv * dv - up * up).max(0.0).sqrt();
        h * hor + Vec3::Y * up + carry
    } else {
        // GUESSED: shot dead -> slumps over the side
        h * (1.4 + 0.8 * s.rnd()) + Vec3::Y * (1.0 + 0.6 * s.rnd()) + carry
    };
    // face the vehicle (forward +Z at rot_y(yaw), sr2_combat fwd()) so the retail back-fall clip falls away from it
    let face = Quat::from_rotation_y((-h.x).atan2(-h.z));
    let spin = if blast { 3.0 + 3.0 * s.rnd() } else { 1.6 };
    let p = st.at - Vec3::Y * SEAT_DROP;
    log::info!("crew81: {r} {} from {} at {p:.1} vel {v:.1} (seat vel {:.1})", if blast { "THROWN by the blast" } else { "shot dead, falls" }, st.veh, st.vel);
    Body { p, v, face, axis: Vec3::Y.cross(h).normalize_or_zero(), ang: 0.0, spin, age: 0.0, wet: None, blast, hidden: false, log_t: 0.0 }
}

/// flow62 (// crew81), after the seat loop: start bodies for riders of destroyed vehicles / dead riders, move the bodies.
pub(crate) fn frame81(io: &crate::sr2_mission::Io, dt: f32) {
    if !on() { return; }
    let dt = dt.clamp(0.0, 0.1);
    let mut kill: Vec<String> = Vec::new();
    let mut splash: Vec<Vec3> = Vec::new();
    let mut burns: Vec<Vec3> = Vec::new();
    with(|s| {
        let now = s.now();
        let names: Vec<String> = s.seats.keys().cloned().collect();
        for r in names {
            let Some(st) = s.seats.remove(&r) else { continue };
            let veh = io.vehicles.get(&st.veh);
            let destroyed = veh.is_none_or(|v| v.destroyed);
            let rider = veh.is_some_and(|v| v.riders.iter().any(|x| *x == r));
            let age = now - st.seen;
            if destroyed && age < 2.0 {
                let b = start(s, &r, &st, true);
                s.bodies.insert(r.clone(), b);
                kill.push(r);
            } else if !destroyed && rider && age < 0.5 && crate::sr2_combat::is_dead(&r) {
                let b = start(s, &r, &st, false);
                s.bodies.insert(r, b);
            } else if !destroyed && rider && age < 2.0 {
                s.seats.insert(r, st);
            }
        }
        if dt <= 0.0 { return; }
        let k = |tau: f32| 1.0 - (-dt / tau).exp();
        let names: Vec<String> = s.bodies.keys().cloned().collect();
        for n in names {
            let Some(b) = s.bodies.get_mut(&n) else { continue };
            if b.hidden { continue; }
            b.age += dt;
            match b.wet {
                None => {
                    b.v.y -= 9.8 * dt;
                    b.v -= b.v * (0.05 * dt);
                    b.p += b.v * dt;
                    b.ang += b.spin * dt;
                    if b.blast && b.age < 2.5 { burns.push(b.p + Vec3::Y * PIVOT); }
                    if b.v.y < 0.0 && b.p.y <= SEA + FLOAT_Y { // boat seats sit ~0.1 m above the sea: only a falling body enters the water
                        b.p.y = SEA + FLOAT_Y;
                        b.wet = Some(0.0);
                        splash.push(Vec3::new(b.p.x, SEA, b.p.z));
                        b.v = Vec3::new(b.v.x * 0.3, 0.0, b.v.z * 0.3);
                        log::info!("crew81: {n} hit the sea at {:.1} after {:.2} s", b.p, b.age);
                    }
                }
                Some(w) => {
                    let w = w + dt;
                    b.wet = Some(w);
                    b.v -= b.v * k(1.2);
                    b.p += Vec3::new(b.v.x, 0.0, b.v.z) * dt;
                    // settle the tumble flat (the dead clip lies on its back)
                    let rest = (b.ang / std::f32::consts::TAU).round() * std::f32::consts::TAU;
                    b.ang += (rest - b.ang) * k(0.35);
                    if w < FLOAT_S { b.p.y = SEA + FLOAT_Y + 0.04 * (b.age * 1.7).sin(); } else { b.p.y -= SINK * dt; }
                    if b.p.y < SEA - 3.0 { b.hidden = true; }
                }
            }
            if b.age > LIFE { b.hidden = true; }
            if b.hidden { log::info!("crew81: {n} body removed (age {:.1} y {:.1})", b.age, b.p.y); }
            b.log_t += dt;
            if log_on() && b.log_t >= 0.5 { b.log_t = 0.0; log::info!("crew81: {n} age {:.1} pos {:.2} vel {:.1} ang {:.2} wet {:?}", b.age, b.p, b.v, b.ang, b.wet); }
        }
    });
    for r in kill {
        crate::sr2_combat::set_invulnerable(&r, false);
        crate::sr2_combat::damage66(&r, 1.0e9, crate::sr2_combat::PLAYER);
    }
    for p in splash {
        let _ = crate::sr2_gun79::bullet79(p + Vec3::Y * 0.5, p + Vec3::Y * 0.5, -Vec3::Y, 2.0, crate::sr2_gun79::Hit79::Miss, false, "", "", None);
    }
    for p in burns { crate::sr2_smoke80::burn80([p.x, p.y, p.z], 0.5, true); }
}

/// retail dead-body clips (anims.vpp_pc, same as sr2_combat C_FALL_BK / C_DOWN_BK): fall on the back, then lie on the back.
fn clips81(rig: &sr_anim::Rig) -> Vec<Option<sr_anim::sr2_pose::Sr2Clip>> {
    let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { return Vec::new() };
    let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) else { return Vec::new() };
    ["gml1_fl_bk", "gml1_fl_bk_down"].iter().map(|n| {
        let f = format!("{n}.anim_pc");
        let d = vpp.find(&f).or_else(|| vpp.find(&format!("{}.anim_pc", n.to_ascii_uppercase()))).or_else(|| vpp.find(&f.to_ascii_uppercase())).and_then(|e| vpp.read(e).ok())?;
        let c = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, rig).ok().filter(|c| c.anim.ticks > 0);
        log::info!("crew81: clip {n}: {}", c.as_ref().map_or("NOT FOUND".into(), |c| format!("{:.2} s", c.duration())));
        c
    }).collect()
}
thread_local! { static CLIPS81: RefCell<Option<Vec<Option<sr_anim::sr2_pose::Sr2Clip>>>> = const { RefCell::new(None) }; }

/// Sr2Npcs pose (// crew81): a dead rider's body (retail fall-back clip, then lying) + transform (thrown / floating /
/// sinking), or hidden when gone. Other riders: `local` unchanged.
pub(crate) fn pose81(name: &str, rig: &sr_anim::Rig, local: Vec<(Quat, Vec3)>, transform: &mut Mat4, hidden: &mut bool) -> Vec<(Quat, Vec3)> {
    if !on() { return local; }
    let Some(age) = with(|s| {
        let b = s.bodies.get(name)?;
        if b.hidden { *hidden = true; return None; }
        let c = Vec3::Y * PIVOT;
        *transform = Mat4::from_translation(b.p + c) * Mat4::from_quat(Quat::from_axis_angle(b.axis, b.ang)) * Mat4::from_translation(-c) * Mat4::from_quat(b.face);
        Some(b.age)
    }) else { return local };
    CLIPS81.with(|c| {
        let mut c = c.borrow_mut();
        let cl = c.get_or_insert_with(|| clips81(rig));
        let fall = cl.first().and_then(|x| x.as_ref());
        let down = cl.get(1).and_then(|x| x.as_ref());
        match (fall, down) {
            (Some(f), _) if age < f.duration() => f.sample_local_trs(rig, age),
            (_, Some(d)) => { let t0 = fall.map_or(0.0, |f| f.duration()); d.sample_local_trs(rig, (age - t0).max(0.0) % d.duration().max(1e-3)) }
            (Some(f), None) => f.sample_local_trs(rig, f.duration() * 0.999),
            _ => local,
        }
    })
}

/// QA only: STILWATER_CREW81_QA_LOOK=1 - the camera looks at the newest thrown body (first 3.5 s) instead of the gun79 QA aim target.
pub(crate) fn qa_look81() -> Option<Vec3> {
    static Q: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !on() || !*Q.get_or_init(|| std::env::var("STILWATER_CREW81_QA_LOOK").is_ok_and(|v| v.trim() == "1")) { return None; }
    with(|s| s.bodies.values().filter(|b| !b.hidden && b.age < 3.5).min_by(|a, b| a.age.total_cmp(&b.age)).map(|b| b.p + Vec3::Y * 0.6))
}

/// mission restart / checkpoint: forget all bodies.
#[allow(dead_code)]
pub(crate) fn reset81() { with(|s| { s.bodies.clear(); s.seats.clear(); }); }

#[cfg(test)]
mod tests {
    /// blast push numbers: cargo test crew81_push -- --nocapture
    #[test]
    fn crew81_push() {
        for (heli, d) in [(false, 1.0f32), (false, 2.0), (true, 1.5)] {
            let (imp, rad) = if heli { (10000.0f32, 15.0f32) } else { (20000.0, 10.0) };
            let dv = (imp * (1.0 - d / rad).max(0.0) / super::BODY_KG).min(super::DV_MAX);
            println!("crew81 push heli {heli} d {d} -> dv {dv:.1} m/s");
            assert!(dv > 5.0);
        }
    }
}
