// SPDX-License-Identifier: Apache-2.0
//! look174 LOCO174 + move175 LEGS175 (USER s174 / s175 "the frickin ugly ass animations"): legs of every basketball body (1v1 you +
//! CPU, 3v3 all six), child module of hoop171.rs.
//!  - LOCO174: state hysteresis + phase-kept walk / run / sprint changes (used by LEGS175; alone = STILWATER_LOCO174=1).
//!  - LEGS175 (STILWATER_MOVE175 default ON, =0 = s174 bodies; STILWATER_LOCO175=0 = s174 legs with the rest of MOVE175):
//!     * STEP mode (standing, turning on the spot, defensive slides, short shuffles in any direction): every foot is planted in the WORLD
//!       and moves only by taking a step (push + close, one foot at a time, landing ahead of the body), so nothing skates.
//!     * RUN mode (forward locomotion): the retail walk / run / sprint clip, hips turned into the real travel direction while the chest
//!       keeps facing the ball, and the foot that is on the ground is pinned until the clip lifts it.
//!     * the hips drop as far as the legs need, the body leans into starts / stops, knees by two-bone IK.
//!  - STILWATER_MOVE175_LOG=<file.csv> writes the final toe / body positions per frame (QA: foot travel while planted, spacing).
//! GUESSED: thresholds, step timing, lean. Clip speeds = retail.
use super::*;
use crate::entities::{Anim, GpuChar, advance_global};
use sr_character::Locomotion;

pub(in crate::app) fn loco174_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOCO174").is_ok_and(|v| v.trim() == "1"))
}
/// move175: master switch (AI spacing, slides for the user, rebounds, team colours)
pub(in crate::app) fn move175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVE175").map_or(true, |v| v.trim() != "0")) // move176: LOOKED (out/s176/move176 n_*.jpg) = default ON, =0 = s174
}
/// move175: planted feet (needs the s173 mocap path)
pub(in crate::app) fn legs175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOCO175").map_or(true, |v| v.trim() != "0")) && move175_on() && super::hoop173::on173() && super::hoop173::blend174_on() && super::hoop174_move::on()
}

/// move175: the user's own defence (1v1 body moved by the mode, slower slides without SHIFT). =0 = the retail player controller in a 1v1.
pub(in crate::app) fn slide175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SLIDE175").map_or(true, |v| v.trim() != "0")) && legs175_on()
}
/// move176: 1v1 CPU ball moves (crossover when he is cut off, step-back jumper). STILWATER_MOVE176=1, LOOKED (out/s176/move176/n_dv h_v .jpg) = default ON, =0 = off.
pub(super) fn move176_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVE176").map_or(true, |v| v.trim() != "0"))
}
/// Defensive slide speed of the user without SHIFT (m/s, GUESSED: real slides 2.5-4).
pub(super) const SLIDE_V: f32 = 3.7;
/// Facing for a body that wants to look at `look` while it moves at `v`: up to ~4.2 m/s the chest stays on it, faster than that the hips may
/// only trail by ~50 deg (nobody runs backwards flat out).
pub(super) fn face175(pos: Vec3, look: Vec3, v: Vec3) -> f32 {
    let f = face(pos, look);
    if v.length() < 4.2 {
        return f;
    }
    let m = face(Vec3::ZERO, v);
    m + wrap(f - m).clamp(-0.85, 0.85)
}

/// s173 choice (no hysteresis).
pub(super) fn state173(speed: f32) -> Locomotion {
    if speed < 0.25 { Locomotion::Idle } else if speed < 2.4 { Locomotion::Walk } else if speed < 4.6 { Locomotion::Run } else { Locomotion::Sprint }
}

/// Locomotion state with hysteresis bands around the s173 thresholds.
pub(super) fn state174(prev: Locomotion, speed: f32) -> Locomotion {
    let rank = |s: Locomotion| match s { Locomotion::Idle => 0, Locomotion::Walk => 1, Locomotion::Run => 2, Locomotion::Sprint => 3, _ => 0 };
    let r = rank(prev);
    // (enter above, leave below) per boundary: idle|walk, walk|run, run|sprint
    let up = [0.40f32, 2.75, 4.95];
    let down = [0.18f32, 2.05, 4.25];
    let mut n = r;
    while n < 3 && speed > up[n] {
        n += 1;
    }
    while n > 0 && speed < down[n - 1] {
        n -= 1;
    }
    match n { 0 => Locomotion::Idle, 1 => Locomotion::Walk, 2 => Locomotion::Run, _ => Locomotion::Sprint }
}

/// advance_global with hysteresis + phase-kept walk/run/sprint changes (drop-in for the basketball bodies).
pub(super) fn advance174(c: &GpuChar, a: &mut Anim, speed: f32, dt: f32) -> Vec<Mat4> {
    if !loco174_on() {
        return advance_global(c, a, state173(speed), speed, dt);
    }
    advance_keep(c, a, speed, dt)
}
fn advance_keep(c: &GpuChar, a: &mut Anim, speed: f32, dt: f32) -> Vec<Mat4> {
    let prev = a.state();
    let st = state174(prev, speed);
    if st != prev {
        a.keep_phase152(c, st);
    }
    advance_global(c, a, st, speed, dt)
}

// ---------------------------------------------------------------- LEGS175
const NB: usize = 16;
/// toe joint this close to the floor = the clip's foot is on the ground
const TOE_ON: f32 = 0.030;
const TOE_OFF: f32 = 0.055;

#[derive(Clone, Copy, Default, Debug)]
struct Foot {
    /// toe on the court (world, y = height above the floor)
    p: Vec3,
    /// foot heading (world yaw, engine convention)
    yaw: f32,
    planted: bool,
    /// step in progress: (from, from yaw, time, duration)
    step: Option<(Vec3, f32, f32, f32)>,
    /// what is left of the last pin when the clip lifts the foot (faded out)
    off: Vec3,
    off_yaw: f32,
    /// RUN: where the clip had the toe last frame (body relative), time since the pin was let go
    rel: Vec3,
    free: f32,
}
#[derive(Clone, Copy, Default)]
struct Body {
    init: bool,
    last: Vec3,
    vel: Vec3,
    acc: Vec3,
    run: bool,
    dwell: f32,
    twist: f32,
    drop: f32,
    shift: Vec3,
    feet: [Foot; 2],
    last_step: usize,
    speed: f32,
    /// move176: active hands: weight, clock, low side (-1 left .. 1 right)
    hands: f32,
    hands_t: f32,
    hands_side: f32,
}
thread_local! {
    static BODIES: std::cell::RefCell<[Body; NB]> = std::cell::RefCell::new([Body::default(); NB]);
    static LOGW: std::cell::RefCell<Option<std::io::BufWriter<std::fs::File>>> = const { std::cell::RefCell::new(None) };
}

fn wrap(a: f32) -> f32 {
    let mut d = a.rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    d
}

/// true = this body is stepping (feet placed by steps), false = running on the locomotion clip.
pub(super) fn stepping(id: u8) -> bool {
    BODIES.with(|b| !b.borrow()[(id as usize).min(NB - 1)].run)
}

/// Locomotion base for body `id` (call once per frame before the layers): measures the real motion, picks STEP / RUN and advances the clip.
/// `guard` = in a defensive stance (slides instead of running up to ~4 m/s).
pub(super) fn base175(id: u8, c: &GpuChar, a: &mut Anim, feet: Vec3, facing: f32, guard: bool, dt: f32) -> Vec<Mat4> {
    let speed = track175(id, feet, facing, guard, dt);
    let run = !stepping(id);
    if run { advance_keep(c, a, speed.max(0.41), dt) } else { advance_global(c, a, Locomotion::Idle, 0.0, dt) }
}

/// Motion + mode of body `id`; returns the smoothed speed.
pub(super) fn track175(id: u8, feet: Vec3, facing: f32, guard: bool, dt: f32) -> f32 {
    BODIES.with(|b| {
        let mut all = b.borrow_mut();
        let s = &mut all[(id as usize).min(NB - 1)];
        let d = flat(feet - s.last);
        if s.last == Vec3::ZERO || d.length() > 0.9 {
            *s = Body { last: feet, ..Default::default() };
            return 0.0;
        }
        s.last = feet;
        if dt > 1e-4 {
            let raw = (d / dt).clamp_length_max(8.0);
            let v0 = s.vel;
            s.vel += (raw - s.vel) * (1.0 - (-16.0 * dt).exp());
            let acc = (s.vel - v0) / dt;
            s.acc += (acc - s.acc) * (1.0 - (-9.0 * dt).exp());
        }
        let sp = s.vel.length();
        s.speed = sp;
        s.dwell += dt;
        let ang = if sp > 0.2 { wrap(face(Vec3::ZERO, s.vel) - facing).abs().to_degrees() } else { 0.0 };
        let want = if guard {
            // slide anything sideways / backwards; turn the hips and run only when it is really fast or a straight closeout
            if s.run { sp > 3.6 || (ang < 45.0 && sp > 1.6) } else { sp > 4.3 || (ang < 30.0 && sp > 2.2) }
        } else if s.run {
            sp > 0.35 && (ang < 85.0 || sp > 3.0)
        } else {
            (sp > 0.6 && ang < 65.0) || sp > 3.3
        };
        if want != s.run && s.dwell > 0.12 {
            s.run = want;
            s.dwell = 0.0;
        }
        sp
    })
}

/// Everything legs175 needs besides the pose.
pub(super) struct LegIn {
    pub(super) id: u8,
    pub(super) feet: Vec3,
    pub(super) facing: f32,
    /// off the floor on purpose (jump, hop): no pins
    pub(super) lift: f32,
    /// shooting / jumping / spinning: steps are quicker, no lean
    pub(super) busy: bool,
    pub(super) guard: bool,
    pub(super) dt: f32,
}

// ---------------------------------------------------------------- 1v1 user movement (same feel as the 3v3 user)
#[derive(Default)]
struct User {
    vel: Vec3,
    anim: Option<Anim>,
    dt: f32,
    f: f32,
    fresh: bool,
}
thread_local! { static USER: std::cell::RefCell<User> = std::cell::RefCell::new(User::default()); }
static DRIVE: AtomicBool = AtomicBool::new(false);
/// the 1v1 moves the player's body itself (the player controller gets no keys)
pub(super) fn driving() -> bool {
    DRIVE.load(Ordering::Relaxed) && playing()
}
pub(super) fn user_vel() -> Option<Vec3> {
    driving().then(|| USER.with(|u| u.borrow().vel))
}
pub(super) fn pose_dt() -> f32 {
    USER.with(|u| u.borrow().dt)
}
/// The 1v1 user's locomotion clip (steps / slides / runs by the real motion).
pub(super) fn user_base(c: &GpuChar, feet: Vec3, facing: f32, guard: bool, dt: f32) -> Vec<Mat4> {
    USER.with(|u| {
        let mut u = u.borrow_mut();
        let a = u.anim.get_or_insert_with(|| Anim::new(Locomotion::Idle, 0.0));
        base175(10, c, a, feet, facing, guard, dt)
    })
}

impl crate::app::Running {
    /// 1v1: WASD / stick -> the user's body. Without the ball he keeps his chest to the ball and slides; with it he faces where he goes
    /// and squares up to the rim when he stands. Returns the velocity (None = the retail player controller moves him).
    pub(super) fn hoop175_drive(&mut self, g: &mut Game, keys: &std::collections::HashSet<KeyCode>, dt: f32) -> Option<Vec3> {
        USER.with(|u| u.borrow_mut().dt = dt);
        let on = slide175_on() && g.v1.is_some();
        DRIVE.store(on, Ordering::Relaxed);
        if !on {
            return None;
        }
        let pos = self.player.position();
        let cf = flat(self.camera.forward()).normalize_or(-Vec3::Z);
        let cr = flat(self.camera.right()).normalize_or(Vec3::X);
        let key = |k: KeyCode| keys.contains(&k) as u8 as f32;
        let (mut ix, mut iy) = (key(KeyCode::KeyD) - key(KeyCode::KeyA), key(KeyCode::KeyW) - key(KeyCode::KeyS));
        let pad = self.pad.pad.last();
        if pad.connected && (pad.lx * pad.lx + pad.ly * pad.ly) > 0.04 {
            ix = pad.lx;
            iy = pad.ly;
        }
        let sprint = keys.contains(&KeyCode::ShiftLeft) || keys.contains(&KeyCode::ShiftRight);
        let input = (cr * ix + cf * iy).clamp_length_max(1.0);
        let held = g.act.is_some() || g.mv.is_some();
        let dead = g.over.is_some() || g.v1.as_ref().is_some_and(|v| v.check.is_some());
        let (cpu, cpu_ball) = g.v1.as_ref().map_or((pos, false), |v| (v.feet, v.cpu_ball));
        let ball = g.ball.p;
        let v = USER.with(|u| {
            let mut u = u.borrow_mut();
            if !u.fresh || g.started < 0.1 {
                u.fresh = true;
                u.f = self.player.body_pose().1;
                u.vel = Vec3::ZERO;
            }
            let top = if sprint { 6.3 } else if cpu_ball { SLIDE_V } else { 4.7 } * if g.has_ball { 0.93 } else { 1.0 };
            let want = if held || dead { Vec3::ZERO } else { input * top };
            let acc = if g.act.is_some() { 40.0 } else { 16.0 };
            let dv = (want - u.vel).clamp_length_max(acc * dt);
            u.vel += dv;
            u.vel
        });
        if !held && v.length() > 0.02 {
            self.player.shove124(v * dt);
            // stay inside the fence like the CPU
            let p = self.player.position();
            let q = Vec3::new(p.x.clamp(FX[0] + 0.4, FX[1] - 0.4), p.y, p.z.clamp(FZ[0] + 0.4, FZ[1] - 0.4));
            if flat(q - p).length() > 1e-4 {
                self.player.shove124(q - p);
            }
        }
        if held {
            USER.with(|u| u.borrow_mut().f = self.player.body_pose().1);
            return Some(v);
        }
        let sp = v.length();
        let look = if g.has_ball {
            if sp > 0.5 { pos + v } else { rim(hoop172::HOOP) }
        } else if cpu_ball {
            cpu
        } else {
            ball
        };
        let f = USER.with(|u| {
            let mut u = u.borrow_mut();
            if flat(look - pos).length() > 0.1 {
                let d = wrap(face175(pos, look, v) - u.f);
                u.f += d.clamp(-10.0 * dt, 10.0 * dt);
            }
            u.f
        });
        self.player.set_facing(f);
        Some(v)
    }
}

fn mask(rig: &sr_anim::Rig, j: usize) -> Vec<bool> {
    let n = rig.bones.len();
    let mut m = vec![false; n];
    for k in 0..n {
        m[k] = k == j || rig.bones[k].parent.is_some_and(|p| p < k && m[p]);
    }
    m
}
fn turn(g: &mut [Mat4], m: &[bool], pivot: Vec3, q: Quat) {
    let x = Mat4::from_translation(pivot) * Mat4::from_quat(q) * Mat4::from_translation(-pivot);
    for (k, on) in m.iter().enumerate() {
        if *on {
            g[k] = x * g[k];
        }
    }
}

/// Plant the feet of a finished body pose (after the mocap layers, before the arm IK). `model` = the body's draw transform.
pub(super) fn legs175(rig: &sr_anim::Rig, g: &mut [Mat4], model: Mat4, i: &LegIn) {
    let find = |s: &str, b: &str| rig.find(&format!("{s}-{b}"));
    let (Some(pelvis), Some(spine)) = (rig.find("Pelvis"), rig.find("Spine")) else { return };
    let mut ix = [[0usize; 4]; 2];
    for (k, s) in ["L", "R"].iter().enumerate() {
        let (Some(a), Some(b), Some(c), Some(d)) = (find(s, "Thigh"), find(s, "Calf"), find(s, "Foot"), find(s, "Toe0")) else { return };
        ix[k] = [a, b, c, d];
    }
    if g.len() != rig.bones.len() {
        return;
    }
    let id = (i.id as usize).min(NB - 1);
    let dt = i.dt.clamp(0.0, 0.1);
    let w_of = model * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let r_of = w_of.inverse();
    let floor = i.feet.y;
    BODIES.with(|bs| {
        let mut all = bs.borrow_mut();
        let s = &mut all[id];
        let sp = s.vel.length();
        let run = s.run;
        let air = i.lift > 0.02;
        // ---- hips into the travel direction (chest stays on the ball)
        let vr = r_of.transform_vector3(s.vel);
        let want_t = if run && !air && sp > 0.6 { vr.x.atan2(vr.z).clamp(-1.0, 1.0) } else { 0.0 };
        s.twist += wrap(want_t - s.twist) * (1.0 - (-11.0 * dt).exp());
        let hip = g[pelvis].w_axis.truncate();
        if s.twist.abs() > 0.01 {
            let m = mask(rig, pelvis);
            turn(g, &m, hip, Quat::from_rotation_y(s.twist));
            let m = mask(rig, spine);
            turn(g, &m, hip, Quat::from_rotation_y(s.twist * 0.3));
        }
        // ---- lean into starts / stops / cuts (whole body about the floor point under it)
        if !air && !i.busy {
            let ar = r_of.transform_vector3(s.acc);
            let l = Vec3::new(ar.x, 0.0, ar.z) * if run { 0.012 } else { 0.009 }; // move176: less (sprints on defence looked like falling)
            let l = l.clamp_length_max(if run { 0.11 } else { 0.09 });
            if l.length() > 0.004 {
                let q = Quat::from_axis_angle(Vec3::Y.cross(l.normalize()).normalize_or(Vec3::X), l.length());
                let m = vec![true; g.len()];
                turn(g, &m, Vec3::new(hip.x, 0.0, hip.z), q);
            }
        }
        // ---- where the pose wants the feet (world)
        let mut want = [Vec3::ZERO; 2];
        let mut wyaw = [0.0f32; 2];
        let mut ank = [Vec3::ZERO; 2]; // ankle - toe (world)
        for k in 0..2 {
            let t = w_of.transform_point3(g[ix[k][3]].w_axis.truncate());
            let a = w_of.transform_point3(g[ix[k][2]].w_axis.truncate());
            want[k] = Vec3::new(t.x, (t.y - floor).max(0.0), t.z);
            wyaw[k] = face(flat(a), flat(t));
            ank[k] = a - t;
        }
        let first = !s.init;
        if first {
            s.init = true;
            for k in 0..2 {
                s.feet[k] = Foot { p: want[k], yaw: wyaw[k], planted: want[k].y < TOE_ON, ..Default::default() };
            }
        }
        let mut swing_h = [0.0f32; 2];
        if air {
            for k in 0..2 {
                let f = &mut s.feet[k];
                if f.planted || f.step.is_some() {
                    f.off = flat(f.p - want[k]);
                    f.off_yaw = wrap(f.yaw - wyaw[k]);
                    f.planted = false;
                    f.step = None;
                }
                let e = (-12.0 * dt).exp();
                f.off *= e;
                f.off_yaw *= e;
                f.p = want[k] + f.off;
                f.yaw = wyaw[k] + f.off_yaw;
            }
        } else if run {
            for k in 0..2 {
                let f = &mut s.feet[k];
                if f.step.is_some() {
                    f.step = None;
                    f.planted = false;
                    f.off = flat(f.p - want[k]);
                    f.off_yaw = wrap(f.yaw - wyaw[k]);
                }
                // on the ground = low AND standing still over the court (a low swing foot is not a plant)
                let rel = flat(want[k] - i.feet);
                let wv = if dt > 1e-4 { ((rel - f.rel) / dt + s.vel).length() } else { 0.0 };
                f.rel = rel;
                let slow = wv < sp * if f.planted { 0.75 } else { 0.45 } + 0.25;
                let down = slow && want[k].y < if f.planted { TOE_OFF } else { TOE_ON + 0.012 };
                if f.planted && !down {
                    f.planted = false;
                    f.off = flat(f.p - want[k]);
                    f.off_yaw = wrap(f.yaw - wyaw[k]);
                } else if !f.planted && down {
                    f.planted = true;
                    f.off = Vec3::ZERO;
                }
                f.free = if f.planted { 0.0 } else { f.free + dt };
                if f.planted {
                    let d = flat(f.p - want[k]);
                    // tether: a pin never pulls the leg further than this off the clip
                    let d = d.clamp_length_max(0.32);
                    f.p = Vec3::new(want[k].x + d.x, f.p.y + (want[k].y.min(0.02) - f.p.y) * (1.0 - (-30.0 * dt).exp()), want[k].z + d.z);
                    f.yaw = wyaw[k] + wrap(f.yaw - wyaw[k]).clamp(-0.6, 0.6);
                } else {
                    let e = (-13.0 * dt).exp();
                    f.off *= e;
                    f.off_yaw *= e;
                    // the swing foot clears the floor
                    let y0 = f.p.y;
                    let y = want[k].y.max(0.045 * smooth(f.free / 0.08) * smooth((sp - 0.25) / 0.7));
                    f.p = want[k] + f.off;
                    f.p.y = y0 + (y - y0) * (1.0 - (-30.0 * dt).exp());
                    f.yaw = wyaw[k] + f.off_yaw;
                }
            }
        } else {
            // STEP
            let q = (sp / 4.0).clamp(0.0, 1.0);
            let dur = if i.busy { 0.15 } else { 0.26 - 0.125 * q };
            let thr = if sp > 0.35 { 0.09 } else { 0.14 };
            for k in 0..2 {
                let f = &mut s.feet[k];
                if !f.planted && f.step.is_none() {
                    // coming out of a run / a jump: finish on the floor
                    if f.p.y < TOE_ON + 0.01 {
                        f.planted = true;
                        f.p.y = 0.0;
                    } else {
                        f.step = Some((f.p, f.yaw, 0.0, dur * 0.7));
                    }
                }
            }
            // move176: fast slides are little hops: the push foot leaves the floor before the lead foot is quite down (keeps the feet under him)
            let ready = |f: &Foot| f.step.is_none_or(|(_, _, t, du)| sp > 1.6 && t / du > 0.62);
            if s.feet.iter().all(ready) && s.feet.iter().any(|f| f.step.is_none()) {
                let mut best: Option<(f32, usize)> = None;
                for k in 0..2 {
                    let f = &s.feet[k];
                    if f.step.is_some() {
                        continue;
                    }
                    let err = flat(want[k] + s.vel * 0.06 - f.p).length();
                    let ey = wrap(wyaw[k] - f.yaw).abs();
                    if err > thr || ey > 0.55 {
                        let score = err + ey * 0.2 + if s.last_step != k { 0.2 } else { 0.0 };
                        if best.is_none_or(|b| score > b.0) {
                            best = Some((score, k));
                        }
                    }
                }
                if let Some((_, k)) = best {
                    let f = &mut s.feet[k];
                    f.step = Some((f.p, f.yaw, 0.0, dur));
                    f.planted = false;
                    s.last_step = k;
                }
            }
            for k in 0..2 {
                // move176: where the other foot is / lands, and the pose's own left-right axis
                let other = flat(s.feet[1 - k].p);
                let axis = flat(want[k] - want[1 - k]).normalize_or(Vec3::X);
                let f = &mut s.feet[k];
                if let Some((from, y0, mut t, du)) = f.step.take() {
                    t += dt;
                    let u = (t / du).clamp(0.0, 1.0);
                    let lead = (s.vel * ((du - t).max(0.0) + du * 0.62)).clamp_length_max(0.42);
                    // never a lunge: the foot lands within half a metre of the body
                    let rel = (flat(want[k] - i.feet) + lead).clamp_length_max(0.52);
                    let mut to = flat(i.feet) + rel;
                    // move176: feet never cross and never land further apart than a wide stance
                    let side = (to - other).dot(axis);
                    if side < 0.13 {
                        to += axis * (0.13 - side);
                    }
                    let gap = to - other;
                    to = other + gap.clamp_length_max(0.40 + 0.09 * sp.min(4.0));
                    let e = smooth(u);
                    let p = flat(from).lerp(to, e);
                    let h = (0.035 + 0.022 * sp).min(0.09);
                    swing_h[k] = (std::f32::consts::PI * u).sin();
                    f.p = Vec3::new(p.x, from.y * (1.0 - e) + h * swing_h[k], p.z);
                    f.yaw = y0 + wrap(wyaw[k] - y0) * e;
                    if u >= 1.0 {
                        f.planted = true;
                        f.p.y = 0.0;
                    } else {
                        f.step = Some((from, y0, t, du));
                    }
                } else {
                    f.p.y = 0.0;
                }
            }
        }
        // ---- ankles, hip drop
        let mut ankle = [Vec3::ZERO; 2];
        for k in 0..2 {
            let f = &s.feet[k];
            let q = Quat::from_rotation_y(wrap(f.yaw - wyaw[k]));
            let mut a = q * ank[k];
            if !run && !air {
                // flat foot on the floor, heel leads the lift
                a.y = a.y.clamp(0.06, 0.12) + 0.05 * swing_h[k];
            }
            ankle[k] = Vec3::new(f.p.x, floor + f.p.y, f.p.z) + a;
        }
        let len = |a: usize, b: usize| rig.bones[b].local_offset.length().max((g[b].w_axis - g[a].w_axis).truncate().length());
        // weight over the feet while stepping
        let sh_t = if run || air {
            Vec3::ZERO
        } else {
            (flat(s.feet[0].p + s.feet[1].p) * 0.5 - flat(want[0] + want[1]) * 0.5).clamp_length_max(0.22) * 0.38
        };
        s.shift += (sh_t - s.shift) * (1.0 - (-14.0 * dt).exp());
        let shift = r_of.transform_vector3(s.shift);
        let mut need = if !run && !air { 0.05 * smooth(sp / 1.5) } else { 0.0 };
        for k in 0..2 {
            let hipw = w_of.transform_point3(g[ix[k][0]].w_axis.truncate() + shift);
            let lmax = (len(ix[k][0], ix[k][1]) + len(ix[k][1], ix[k][2])) * 0.985;
            let h = flat(ankle[k] - hipw).length().min(lmax * 0.9);
            let v = (lmax * lmax - h * h).sqrt();
            let nd = (hipw.y - ankle[k].y) - v;
            if s.feet[k].planted {
                need = need.max(nd);
            } else if !run {
                need = need.max(nd * 0.6);
            }
        }
        let need = need.clamp(0.0, if run { 0.12 } else { 0.17 });
        let rate = if need > s.drop { 24.0 } else { 9.0 };
        s.drop += (need - s.drop) * (1.0 - (-rate * dt).exp());
        let mv = Mat4::from_translation(shift - Vec3::Y * s.drop);
        for m in g.iter_mut() {
            *m = mv * *m;
        }
        // ---- legs
        for k in 0..2 {
            let [a, b, c, d] = ix[k];
            let yaw_fix = Quat::from_rotation_y(-wrap(s.feet[k].yaw - wyaw[k])); // rig space is mirrored: yaw flips
            let foot_dir0 = (g[d].w_axis - g[c].w_axis).truncate();
            let t = r_of.transform_point3(ankle[k]);
            let toe = r_of.transform_point3(Vec3::new(s.feet[k].p.x, floor + s.feet[k].p.y, s.feet[k].p.z));
            leg_ik(rig, g, [a, b, c], t, yaw_fix * foot_dir0);
            // foot: keep the pose's own foot rotation, turned to the pinned heading, toe on its spot
            let m = mask(rig, c);
            let pc = g[c].w_axis.truncate();
            let now = (g[d].w_axis - g[c].w_axis).truncate();
            let to = toe - pc;
            if now.length() > 1e-3 && to.length() > 1e-3 {
                turn(g, &m, pc, Quat::from_rotation_arc(now.normalize(), to.normalize()));
            }
        }
        let _ = i.guard;
        let _ = i.facing;
    });
}

// ---------------------------------------------------------------- move176: active hands on the ball
/// On-ball defender: low hand out towards the ball, the other one up in the shooter's face (was: both arms hanging). `on` = guarding the man
/// with the ball. Returns (right arm, hand target, elbow pole, weight) x2, eased in and out. GUESSED places.
pub(super) fn guard_hands176(id: u8, on: bool, feet: Vec3, facing: f32, ball: Vec3, dt: f32) -> Option<[(bool, Vec3, Vec3, f32); 2]> {
    let near = 1.0 - smooth((flat(ball - feet).length() - 2.1) / 1.0);
    let (w, t) = BODIES.with(|b| {
        let mut all = b.borrow_mut();
        let s = &mut all[(id as usize).min(NB - 1)];
        let run = if s.run { 0.25 } else { 1.0 };
        let want = if on { near * run } else { 0.0 };
        s.hands += (want - s.hands) * (1.0 - (-if on { 7.0 } else { 14.0 } * dt).exp());
        s.hands_t += dt;
        // which hand is low: the one on the ball's side, changed slowly
        let sd = if flat(ball - feet).dot(right_of(facing)) >= 0.0 { 1.0 } else { -1.0 };
        s.hands_side += (sd - s.hands_side) * (1.0 - (-5.0 * dt).exp());
        (s.hands, s.hands_t)
    });
    if w < 0.02 {
        return None;
    }
    let k = BODIES.with(|b| b.borrow()[(id as usize).min(NB - 1)].hands_side) * 0.5 + 0.5; // 1 = right hand low
    let (f, r) = (fwd_of(facing), right_of(facing));
    let wob = |p: f32| (t * 5.3 + p + id as f32).sin() * 0.035;
    let fw = (flat(ball - feet).length() - 0.18).clamp(0.14, 0.42); // hoop176: chest to chest the hands stay in front of him (went through the other man)
    let hand = |right: bool, low: f32| {
        let sd = if right { r } else { -r };
        let lo = f * fw + sd * 0.52 + Vec3::Y * (0.84 + wob(0.0));
        let hi = f * fw.min(0.34) + sd * 0.30 + Vec3::Y * (1.54 + wob(1.7)); // hoop176: up in his face with a bent elbow (was a straight arm at chest height)
        (right, feet + hi.lerp(lo, low), sd * 0.7 - Vec3::Y * 0.5 - f * 0.2, w * 0.8)
    };
    Some([hand(true, k), hand(false, 1.0 - k)])
}

// ---------------------------------------------------------------- move176: steal swipe
/// Length of a swipe (s).
pub(super) const SWIPE_T: f32 = 0.45;
/// Steal swipe `t` s after the start: (right arm, hand target, elbow pole, weight). The hand comes from the hip, goes through the ball and
/// recoils (was: the arm popped straight out for 0.35 s). GUESSED timing.
pub(super) fn swipe176(t: f32, feet: Vec3, facing: f32, ball: Vec3) -> (bool, Vec3, Vec3, f32) {
    let (f, r) = (fwd_of(facing), right_of(facing));
    let right = flat(ball - feet).dot(r) > -0.05;
    let sd = if right { r } else { -r };
    let d = flat(ball - feet);
    let to = d.normalize_or(f);
    let hit = flat(feet) + to * d.length().clamp(0.40, 0.92) + Vec3::Y * ball.y.clamp(feet.y + 0.55, feet.y + 1.15);
    let from = flat(feet) + f * 0.32 + sd * 0.38 + Vec3::Y * (feet.y + 0.86);
    let past = hit - sd * 0.30 + Vec3::Y * 0.14;
    let a = smooth(t / 0.15);
    let b = smooth((t - 0.15) / 0.13);
    let p = from.lerp(hit, a).lerp(past, b);
    let w = smooth(t / 0.09) * (1.0 - smooth((t - 0.27) / (SWIPE_T - 0.27)));
    (right, p, sd * 0.7 - Vec3::Y * 0.4, w)
}
/// The chest turns and bends into the reach (before the arm IK).
pub(super) fn swipe_body176(rig: &sr_anim::Rig, g: &mut [Mat4], right: bool, w: f32) {
    let (Some(sp), Some(ua)) = (rig.find("Spine"), rig.find(if right { "R-UpperArmTwist1" } else { "L-UpperArmTwist1" })) else { return };
    if g.len() != rig.bones.len() || w <= 0.001 {
        return;
    }
    let pv = g[sp].w_axis.truncate();
    let sx = (g[ua].w_axis.truncate() - pv).x.signum();
    let m = mask(rig, sp);
    turn(g, &m, pv, Quat::from_rotation_y(-sx * 0.42 * w) * Quat::from_rotation_x(0.16 * w));
}

/// Two-bone leg IK in rig space: hip a -> knee b -> ankle c onto `t`, knee towards the pose's own knee side + the foot direction.
/// The foot keeps its model-space rotation.
pub(super) fn leg_ik(rig: &sr_anim::Rig, g: &mut [Mat4], [a, b, c]: [usize; 3], t: Vec3, foot: Vec3) {
    let pa = g[a].w_axis.truncate();
    let pb = g[b].w_axis.truncate();
    let pc = g[c].w_axis.truncate();
    let (la, lb) = ((pb - pa).length(), (pc - pb).length());
    if la < 1e-3 || lb < 1e-3 {
        return;
    }
    let foot_rot = g[c].to_scale_rotation_translation().1;
    let dv = t - pa;
    let d = dv.length().clamp((la - lb).abs() + 1e-3, (la + lb) * 0.998);
    let dir = dv.normalize_or(Vec3::NEG_Y);
    let bend = pb - pa - (pc - pa).normalize_or(Vec3::NEG_Y) * (pb - pa).dot((pc - pa).normalize_or(Vec3::NEG_Y));
    let pole = bend.normalize_or_zero() * (bend.length() / 0.12).min(1.0) + Vec3::new(foot.x, 0.0, foot.z).normalize_or(Vec3::Z) * 0.6;
    let pdir = (pole - dir * pole.dot(dir)).normalize_or(Vec3::Z);
    let ca = ((la * la + d * d - lb * lb) / (2.0 * la * d)).clamp(-1.0, 1.0);
    let sa = (1.0 - ca * ca).sqrt();
    let pb2 = pa + dir * ca * la + pdir * sa * la;
    let pc2 = pa + dir * d;
    let m = mask(rig, a);
    turn(g, &m, pa, Quat::from_rotation_arc((pb - pa).normalize_or(Vec3::NEG_Y), (pb2 - pa).normalize_or(Vec3::NEG_Y)));
    let pb = g[b].w_axis.truncate();
    let pc = g[c].w_axis.truncate();
    let m = mask(rig, b);
    turn(g, &m, pb, Quat::from_rotation_arc((pc - pb).normalize_or(Vec3::NEG_Y), (pc2 - pb).normalize_or(Vec3::NEG_Y)));
    let r1 = g[c].to_scale_rotation_translation().1;
    let m = mask(rig, c);
    let pc = g[c].w_axis.truncate();
    turn(g, &m, pc, (foot_rot * r1.inverse()).normalize());
}

/// QA csv: t,id,x,z,facing,run,lx,ly,lz,rx,ry,rz,tag (toes as drawn, heights above the floor); works with every switch combination.
pub(super) fn log175(id: u8, rig: &sr_anim::Rig, g: &[Mat4], model: Mat4, feet: Vec3, facing: f32, dt: f32, tag: u32) {
    use std::io::Write;
    static PATH: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let Some(path) = PATH.get_or_init(|| std::env::var("STILWATER_MOVE175_LOG").ok().filter(|v| !v.trim().is_empty())) else { return };
    let (Some(l), Some(r)) = (rig.find("L-Toe0"), rig.find("R-Toe0")) else { return };
    if g.len() != rig.bones.len() {
        return;
    }
    let w = model * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let l = w.transform_point3(g[l].w_axis.truncate());
    let r = w.transform_point3(g[r].w_axis.truncate());
    let run = BODIES.with(|b| b.borrow()[(id as usize).min(NB - 1)].run) as u8;
    LOGW.with(|f| {
        let mut f = f.borrow_mut();
        if f.is_none() {
            *f = std::fs::File::create(path).ok().map(std::io::BufWriter::new);
        }
        if let Some(f) = f.as_mut() {
            let _ = writeln!(f, "{dt:.4},{id},{:.3},{:.3},{facing:.3},{run},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{tag}", feet.x, feet.z, l.x, l.y - feet.y, l.z, r.x, r.y - feet.y, r.z);
            let _ = f.flush();
        }
    });
}

#[cfg(test)]
mod tests174l {
    use super::*;
    #[test]
    fn loco174_hysteresis() {
        assert_eq!(state174(Locomotion::Walk, 2.5), Locomotion::Walk);
        assert_eq!(state174(Locomotion::Run, 2.3), Locomotion::Run);
        assert_eq!(state174(Locomotion::Run, 1.9), Locomotion::Walk);
        assert_eq!(state174(Locomotion::Idle, 6.0), Locomotion::Sprint);
        assert_eq!(state174(Locomotion::Sprint, 0.1), Locomotion::Idle);
    }
    /// a defender sliding sideways keeps stepping; a sprint turns into a run; a stop goes back to steps
    #[test]
    fn move175_modes() {
        let mut p = Vec3::new(1.0, 0.0, 1.0);
        track175(15, p, 0.0, true, 1.0 / 60.0);
        for _ in 0..60 {
            p += right_of(0.0) * 2.8 / 60.0;
            track175(15, p, 0.0, true, 1.0 / 60.0);
        }
        assert!(stepping(15), "slide");
        for _ in 0..60 {
            p += right_of(0.0) * 5.4 / 60.0;
            track175(15, p, 0.0, true, 1.0 / 60.0);
        }
        assert!(!stepping(15), "sprint");
        for _ in 0..40 {
            track175(15, p, 0.0, true, 1.0 / 60.0);
        }
        assert!(stepping(15), "stop");
    }
}
