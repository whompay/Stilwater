//! copnpc78 CARS78: SR2 NPCs vs car bodies (user s78 'issues with the cops nearby the cars', tss01 docks roadblock).
//! The NPC step in sr2_combat ai() only tested the STATIC world (raycast_static ignores every car chassis), so cops ran
//! straight through the roadblock cars (job 9721: tss01_$c032 at 1.33 m from the v014 centre while running 4.6 m/s) and
//! police66 firing spots could be picked inside a car. With CARS78 on:
//! - the NPC step is pushed out of every car chassis box (physics vehicles: mission veh65 cars + traffic77 cars), expanded by
//!   the NPC body radius, and when the push-out eats the step the NPC side-steps along the car side (walks round it);
//! - police66 firing-spot candidates inside a car are rejected and a car between the spot and the player counts as cover.
//! Retail SR2 uses the navmesh + dynamic obstacle avoidance (not decoded) - box push-out + side-step = GUESSED equivalent.
//! STILWATER_CARS78=0 = old.
use glam::{Quat, Vec3};
use std::cell::RefCell;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_CARS78").map_or(true, |v| v.trim() != "0"); log::info!("flags85: cars78 {} (STILWATER_CARS78=0 off)", if on { "on" } else { "off" }); on }) // flags85: default ON (was env only; copnpc78 9722-9726, in PLAY_S78..S84)
}
/// NPC body radius used against car sides (GUESSED, SR2 human capsule ~0.35 m).
pub(crate) const BODY_R78: f32 = 0.38;
/// NPC height for the vertical overlap test (m).
const BODY_H78: f32 = 1.8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Box78 { pub c: Vec3, pub r: Quat, pub h: Vec3 }

/// Car chassis boxes (engine space) within `near` m (XZ) of `p`.
pub(crate) fn boxes(ph: &sr_physics::PhysicsWorld, p: Vec3, near: f32) -> Vec<Box78> {
    let mut out = Vec::new();
    for id in ph.vehicle_ids() {
        let Some(v) = ph.vehicle(id) else { continue };
        let c = v.sim.position + v.sim.rotation * v.chassis.center;
        let reach = near + v.chassis.half.x.max(v.chassis.half.z);
        if (c.x - p.x).abs() > reach || (c.z - p.z).abs() > reach { continue; }
        out.push(Box78 { c, r: v.sim.rotation, h: v.chassis.half });
    }
    out
}
impl Box78 {
    /// feet `p` overlaps the box (expanded by r in XZ, body height in Y)? -> (local point, penetration x, z)
    fn hit(&self, p: Vec3, r: f32) -> Option<(Vec3, f32, f32)> {
        let l = self.r.inverse() * (p - self.c);
        // vertical: NPC spans feet .. feet + BODY_H78 (world up ~ car up for upright cars); car spans c.y +- h.y (+ wheels below: -0.6 GUESSED)
        if p.y > self.c.y + self.h.y || p.y + BODY_H78 < self.c.y - self.h.y - 0.6 { return None; }
        let px = self.h.x + r - l.x.abs();
        let pz = self.h.z + r - l.z.abs();
        (px > 0.0 && pz > 0.0).then_some((l, px, pz))
    }
    /// XZ ray (origin o, unit dir d, length len) hits the box side?
    pub(crate) fn ray(&self, o: Vec3, d: Vec3, len: f32) -> bool {
        let lo = self.r.inverse() * (o - self.c);
        let ld = self.r.inverse() * d;
        let (mut t0, mut t1) = (0.0f32, len);
        for (a, b, h) in [(lo.x, ld.x, self.h.x), (lo.y, ld.y, self.h.y), (lo.z, ld.z, self.h.z)] {
            if b.abs() < 1e-6 { if a.abs() > h { return false; } continue; }
            let (mut u, mut v) = ((-h - a) / b, (h - a) / b);
            if u > v { std::mem::swap(&mut u, &mut v); }
            t0 = t0.max(u); t1 = t1.min(v);
            if t0 > t1 { return false; }
        }
        true
    }
}

/// Push feet point `p` out of all car boxes in `bs` (XZ only, y kept). Returns (point, outward normal of the last push).
pub(crate) fn push_out(bs: &[Box78], mut p: Vec3, r: f32) -> (Vec3, Option<Vec3>) {
    let mut n = None;
    for _ in 0..3 {
        let mut moved = false;
        for b in bs {
            let Some((mut l, px, pz)) = b.hit(p, r) else { continue };
            let ln = if px < pz { let sx = l.x.signum_or_one(); l.x += px * sx; Vec3::new(sx, 0.0, 0.0) } else { let sz = l.z.signum_or_one(); l.z += pz * sz; Vec3::new(0.0, 0.0, sz) };
            let w = b.c + b.r * l;
            p = Vec3::new(w.x, p.y, w.z);
            let wn = b.r * ln;
            n = Some(Vec3::new(wn.x, 0.0, wn.z).normalize_or_zero());
            moved = true;
        }
        if !moved { break; }
    }
    (p, n)
}
trait Sgn { fn signum_or_one(self) -> f32; }
impl Sgn for f32 { fn signum_or_one(self) -> f32 { if self < 0.0 { -1.0 } else { 1.0 } } }

/// feet point inside a car (expanded by r)?
pub(crate) fn inside(ph: &sr_physics::PhysicsWorld, p: Vec3, r: f32) -> bool { boxes(ph, p, 4.0).iter().any(|b| b.hit(p, r).is_some()) }
/// a car side between a (feet) and b within `len` m at height y_off (cover test)?
pub(crate) fn car_between(ph: &sr_physics::PhysicsWorld, a: Vec3, dir: Vec3, len: f32, y_off: f32) -> bool {
    boxes(ph, a, len + 2.0).iter().any(|b| b.ray(a + Vec3::Y * y_off, dir, len))
}

/// NPC step resolve used by sr2_combat ai(): `from` = current feet, `np` = wanted feet after the step, `to` = unit walk dir,
/// `step` = wanted step length, `side` = +-1 preferred side-step direction. Returns the corrected feet point.
pub(crate) fn step(ph: &sr_physics::PhysicsWorld, name: &str, from: Vec3, np: Vec3, to: Vec3, step: f32, side: f32, dt: f32) -> Vec3 {
    if skip(name) { return np; }
    let bs = boxes(ph, from, 3.0 + step);
    if bs.is_empty() { return np; }
    // already inside (spawned / handed over inside a body, or in the V of two crossed roadblock cars where a single-box
    // push-out ping-pongs - job 9722b c032 stuck): walk out to the nearest free point (sampled rings, prefer the walk dir)
    if bs.iter().any(|b| b.hit(from, BODY_R78).is_some()) {
        let mut best: Option<(Vec3, f32)> = None;
        for k in 1..=16 {
            let rad = 0.25 * k as f32;
            for a in 0..16 {
                let ang = a as f32 * std::f32::consts::TAU / 16.0;
                let d = Vec3::new(ang.sin(), 0.0, ang.cos());
                let q = from + d * rad;
                if bs.iter().any(|b| b.hit(q, BODY_R78).is_some()) { continue; }
                if ph.raycast_static(from + Vec3::Y * 0.5, d, rad + 0.3).is_some() { continue; }
                let sc = d.dot(to);
                if best.is_none_or(|b| sc > b.1) { best = Some((q, sc)); }
            }
            if best.is_some() { break; }
        }
        let Some((q, _)) = best else { return np };
        let d = Vec3::new(q.x - from.x, 0.0, q.z - from.z);
        let m = (3.0 * dt).max(0.03);
        let p = if d.length() > m { from + d.normalize_or_zero() * m } else { from + d };
        out78(name, dt);
        return Vec3::new(p.x, from.y, p.z);
    }
    let free = |q: Vec3| !bs.iter().any(|b| b.hit(q, BODY_R78).is_some());
    if free(np) { return np; }
    // blocked by a car: boundary following (bug algorithm) - rotate the walk dir toward a COMMITTED side (kept 2 s, GUESSED) and
    // take the first direction whose full step is free of cars and static walls. The committed side stops the left/right
    // ping-pong seen in 9723 d1 (c032 running in place 35 s in the notch of the crossed roadblock cars v004/v014).
    let side = SIDE78.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(name.to_string()).or_insert((side, 0.0));
        if e.1 <= 0.0 { e.0 = side; }
        e.1 = 2.0;
        e.0
    });
    for sd in [side, -side] {
        for k in 1..=12 {
            let a = sd * k as f32 * std::f32::consts::PI / 12.0; // 15 deg steps up to 180
            let (sn, cs) = a.sin_cos();
            let d = Vec3::new(to.x * cs + to.z * sn, 0.0, -to.x * sn + to.z * cs);
            let q = from + d * step;
            if !free(q) || ph.raycast_static(from + Vec3::Y * 0.5, d, step + 0.3).is_some() { continue; }
            if sd != side { SIDE78.with(|m| { if let Some(e) = m.borrow_mut().get_mut(name) { e.0 = sd; } }); }
            metric(name, dt, false);
            return q;
        }
    }
    metric(name, dt, false);
    from
}
/// copnpc78: per-NPC committed side-step direction (+-1) and its remaining commit time.
thread_local! { static SIDE78: RefCell<std::collections::HashMap<String, (f32, f32)>> = RefCell::new(Default::default()); }

/// metric: time spent walking out of a car body
fn out78(name: &str, dt: f32) { M78.with(|m| { let mut m = m.borrow_mut(); m.4 += dt; let _ = name; }); }
thread_local! { static M78: RefCell<(f32, f32, f32, std::collections::HashMap<String, f32>, f32)> = RefCell::new((0.0, 0.0, 0.0, Default::default(), 0.0)); }
/// copnpc78 metric: NPC-seconds found inside a car body (eased out) / blocked by a car side (side-step); logged every 10 s.
fn metric(name: &str, dt: f32, inside: bool) {
    M78.with(|m| {
        let mut m = m.borrow_mut();
        if inside { m.0 += dt; *m.3.entry(name.to_string()).or_insert(0.0) += dt; } else { m.1 += dt; }
    });
}
/// sr2_combat per frame: dt bookkeeping + periodic log (also runs with CARS78 off to measure the old behaviour).
pub(crate) fn frame(dt: f32) {
    M78.with(|m| {
        let mut m = m.borrow_mut();
        m.2 += dt;
        SIDE78.with(|x| x.borrow_mut().retain(|_, e| { e.1 -= dt; e.1 > -5.0 }));
        if m.2 > 10.0 {
            m.2 = 0.0;
            let mut w: Vec<(String, f32)> = m.3.iter().map(|(a, b)| (a.clone(), *b)).collect();
            w.sort_by(|a, b| b.1.total_cmp(&a.1));
            w.truncate(4);
            log::info!("cars78: on {} inside-car {:.1} s, side-step {:.1} s, walk-out {:.1} s, worst {:?}", on() as u8, m.0, m.1, m.4, w);
        }
    });
}
/// metric (both modes, same test): moving NPC feet inside a car box (r 0.15) after its step.
pub(crate) fn probe78(ph: &sr_physics::PhysicsWorld, name: &str, p: Vec3, dt: f32) {
    if skip(name) { return; } // riders seated / in the get-out clip belong to the car
    if boxes(ph, p, 3.0).iter().any(|b| b.hit(p, 0.15).is_some()) { metric(name, dt, true); }
}

/// seated riders (SEAT70) and riders in the EXIT71 get-out clip belong to their car: never pushed out.
pub(crate) fn skip(name: &str) -> bool { crate::sr2_mission::seat70_of(name).is_some() || crate::sr2_esc66::exiting71(name) }
