// SPDX-License-Identifier: Apache-2.0
//! cam77: SR2 driving camera (user s77: "the driving is fine enough but I can't look around with the camera").
//! The mouse (same handler as on foot: app.rs rotates the FlyCamera) orbits the camera round the car; after the user
//! stops turning it the camera swings back behind the car (along its velocity when moving forward; reversing keeps
//! looking over the car's nose, no flip); per-vehicle retail framing; speed FOV; world collision; blends from the
//! on-foot follow camera on enter (1 s) and back on exit (1 s). Hooks: sr2_missionveh65.rs frame() -> frame77 (car pose,
//! physics, keys) and Veh65::camera() -> apply77 (places the camera). Other drivers (traffic77) can call the same pair.
//!
//! RETAIL (common.vpp_pc, read at run time from the SR2 install):
//! - vehicle_cameras.xtbl per vehicle: Primary_Camera_Angle Lookat_Offset Y, Follow_Distance, Follow_Height, Max_FOV
//!   (e.g. car_4dr_police01 0.9 / 7.75 / 0.6 / 75). VERIFIED values. INFERRED use: orbit pivot = car origin + Y lookat,
//!   orbit radius |(Follow_Distance, Follow_Height)|, default pitch -atan(Follow_Height / Follow_Distance) (as the
//!   on-foot camera_free z_dist / y_dist, cam67).
//! - camera_free.xtbl submode 'vehicle driver': lookat Y 1.3, z_dist 8, y_dist 1.5, base_fov 50 (vertical, cam67),
//!   elevation -35..55, blend_time 1.0 (VERIFIED) = fallback for vehicles without a row (scaled by the car length,
//!   GUESSED) + FOV + pitch limits + enter/exit blend time.
//! - camera_free asvct_group default_time 3.0 s (camera stays where the user put it), stationary_time 0.5 s,
//!   stationary_threshold 1.0 (m/s)^2; follow_aggression default_swing_rate 0.045; pitch_reset_time 1.3;
//!   backaway_speed 3.0 (VERIFIED values; their use here = INFERRED, consumer code not traced).
//! GUESSED: heading follow rate (3x swing rate), speed FOV ramp 10..55 m/s toward Max_FOV, look-behind key X, collision
//! margins (as camera_follow), forward-velocity heading above 2 m/s.
//! STILWATER_DRIVECAM77 default ON (verified 9522), =0 = old fixed chase (Veh65 7 m behind / 2.6 m up).
//! QA: STILWATER_DRIVECAM77_QA="<t>:<yaw deg/s>,<pitch deg/s>,<secs>;<t>:back,<secs>" (t = seconds since seated) feeds
//! synthetic mouse turn through the same path as the mouse. STILWATER_QA_LIVE logs 'cam77:' 4x per second.

use glam::{Quat, Vec3};
use sr_physics::PhysicsWorld;
use sr_render::FlyCamera;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use winit::keyboard::KeyCode;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRIVECAM77").map_or(true, |v| v.trim() != "0")) // default ON after jobs 9522 b/c (shots LOOKED), =0 = old fixed chase
}

/// camera_free.xtbl 'vehicle driver' (VERIFIED).
const SUB_LOOK_Y: f32 = 1.3;
const SUB_Z: f32 = 8.0;
const SUB_Y: f32 = 1.5;
const BASE_FOV: f32 = 50.0;
const MIN_EL: f32 = -35.0;
const MAX_EL: f32 = 55.0;
const BLEND_TIME: f32 = 1.0;
/// camera_free.xtbl asvct_group / follow_aggression / miscellany (VERIFIED values).
const DEFAULT_TIME: f32 = 3.0;
const STATIONARY_TIME: f32 = 0.5;
const STATIONARY_THRESHOLD: f32 = 1.0;
const SWING_RATE: f32 = 0.045;
const PITCH_RESET_TIME: f32 = 1.3;
const BACKAWAY_SPEED: f32 = 3.0;
/// GUESSED.
const HEAD_RATE: f32 = SWING_RATE * 3.0;
const FWD_VEL_MIN: f32 = 2.0;
const FOV_V0: f32 = 10.0;
const FOV_V1: f32 = 55.0;
const FOV_TAU: f32 = 0.5;
const WALL_MARGIN: f32 = 0.3;
const MIN_DIST: f32 = 1.0;
const FALLBACK_LEN: f32 = 4.8;
const LOOK_BACK: KeyCode = KeyCode::KeyX;

/// What the driven car looks like this frame (engine space).
#[derive(Clone, Debug)]
pub(crate) struct Car77 {
    pub kind: String, pub pos: Vec3, pub rot: Quat, pub vel: Vec3, pub half: Vec3,
    /// chassis box centre (car-local, sr_physics ChassisBox::center)
    pub center: Vec3,
    /// false = get-in / jack / get-out animation runs (on-foot camera stays, but is kept out of the car body)
    pub seated: bool,
}

/// vehicle_cameras.xtbl row (lookat Y, follow distance, follow height, max fov).
#[derive(Clone, Copy, Debug)]
struct VCam { look_y: f32, dist: f32, height: f32, max_fov: f32, retail: bool }

fn table() -> Option<std::sync::MutexGuard<'static, Option<HashMap<String, VCam>>>> {
    static T: OnceLock<Mutex<Option<HashMap<String, VCam>>>> = OnceLock::new();
    let mut first = false;
    let m = T.get_or_init(|| { first = true; Mutex::new(None) });
    if first {
        std::thread::spawn(|| {
            let mut out = HashMap::new();
            match sr_formats::sr2_tables::Sr2Install::find_default().map(|i| i.xtbl("vehicle_cameras")) {
                Some(Ok(x)) => {
                    for r in x.records() {
                        let Some(n) = r.str("Name") else { continue };
                        let p = r.child("Primary_Camera_Angle");
                        let g = |k: &str| p.and_then(|p| p.f32(k));
                        let (Some(d), Some(h)) = (g("Follow_Distance"), g("Follow_Height")) else { continue };
                        out.insert(n.to_ascii_lowercase(), VCam { look_y: g("Lookat_Offset/Y").unwrap_or(SUB_LOOK_Y), dist: d, height: h, max_fov: r.f32("Max_FOV").unwrap_or(BASE_FOV), retail: true });
                    }
                    log::info!("cam77: vehicle_cameras.xtbl {} rows with Follow_Distance/Height", out.len());
                }
                Some(Err(e)) => log::warn!("cam77: vehicle_cameras.xtbl: {e}"),
                None => log::warn!("cam77: no SR2 install -> 'vehicle driver' submode for every car"),
            }
            if let Some(m) = T.get() && let Ok(mut g) = m.lock() { *g = Some(out); }
        });
    }
    m.lock().ok()
}

fn vcam(kind: &str, half: Vec3) -> VCam {
    if let Some(g) = table() && let Some(t) = g.as_ref() && let Some(v) = t.get(&kind.to_ascii_lowercase()) { return *v; }
    let s = ((half.z * 2.0) / FALLBACK_LEN).clamp(0.7, 2.5); // GUESSED: submode scaled by the car length
    VCam { look_y: SUB_LOOK_Y, dist: SUB_Z * s, height: SUB_Y * s, max_fov: 60.0, retail: false }
}

/// enterp86d: STILWATER_ENTERP86_KEEPCAM (default ON with STILWATER_ENTERP86; =0 = orbit to behind the car on enter).
fn keep86() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| crate::sr2_jack77::on86() && std::env::var("STILWATER_ENTERP86_KEEPCAM").map_or(true, |v| v.trim() != "0"))
}

fn swing86() -> f32 {
    static V: OnceLock<f32> = OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_ENTERP86_SWING").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(120.0))
}

fn wrap(a: f32) -> f32 { (a + 180.0).rem_euclid(360.0) - 180.0 }
fn yaw_of(d: Vec3) -> f32 { (-d.x).atan2(-d.z).to_degrees() }
fn fwd_of(yaw: f32, pitch: f32) -> Vec3 { let (y, p) = (yaw.to_radians(), pitch.to_radians()); Vec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos()) }
fn sstep(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }

fn qa_plan() -> Vec<(f32, f32, f32, f32, bool)> {
    std::env::var("STILWATER_DRIVECAM77_QA").unwrap_or_default().split(';').filter_map(|e| {
        let (t, v) = e.split_once(':')?;
        let t: f32 = t.trim().parse().ok()?;
        let v: Vec<&str> = v.split(',').map(|x| x.trim()).collect();
        if v.first() == Some(&"back") { return Some((t, 0.0, 0.0, v.get(1)?.parse().ok()?, true)); }
        Some((t, v.first()?.parse().ok()?, v.get(1)?.parse().ok()?, v.get(2)?.parse().ok()?, false))
    }).collect()
}

#[derive(Default)]
struct St {
    car: Option<Car77>,
    fresh: bool,
    dt: f32,
    back: bool,
    was: bool,
    off: f32,
    pitch: f32,
    idle: f32,
    still: f32,
    head: Option<f32>,
    last: Option<(f32, f32)>,
    dist: f32,
    allowed: f32,
    fov: f32,
    blend: Option<(Vec3, f32, f32, f32, f32)>,
    exit: Option<(Vec3, f32, f32, f32, f32)>,
    exit_off: (f32, f32),
    out: (Vec3, f32, f32, f32),
    t: f32,
    qa: Option<Vec<(f32, f32, f32, f32, bool)>>,
    log_t: f32,
    /// apply77 already ran this frame (second caller gets the same answer) and its result
    applied: Option<bool>,
    /// car of a get-in / get-out sequence this frame (camera kept out of its body)
    seq: Option<Car77>,
}

thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

/// cam77: per frame from the driving code (car = None when not driving): car pose, collision for the camera line.
pub(crate) fn frame77(car: Option<Car77>, physics: &PhysicsWorld, keys: &HashSet<KeyCode>, dt: f32) {
    if !on() { return; }
    drop(table()); // 9523: load vehicle_cameras.xtbl before the first get-in (first car got the GUESSED fallback framing)
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        s.dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        s.back = keys.contains(&LOOK_BACK);
        // two drivers' code may call this per frame (veh65 + traffic77): a None never clobbers a car given this frame
        if car.is_none() && s.fresh && s.car.is_some() { return; }
        s.fresh = true;
        s.applied = None;
        s.seq = None;
        let car = match car { Some(c) if !c.seated => { s.seq = Some(c); None } c => c };
        if let Some(c) = car.as_ref() {
            let v = vcam(&c.kind, c.half);
            let pivot = c.pos + Vec3::Y * v.look_y;
            let want = (v.dist * v.dist + v.height * v.height).sqrt();
            // camera line of the last placement (one frame old: the mouse turn of this frame is read in apply77)
            let back = match s.last { Some((y, p)) if s.was => -fwd_of(y, p), _ => -(c.rot * Vec3::Z) };
            let up = Vec3::Y.cross(back).normalize_or_zero();
            // job 9520: rays from the pivot hit the driven car's own chassis (dist stuck at 1.0) -> start outside the car's
            // bounding sphere (GUESSED; walls closer than that to the car are not seen)
            let r0 = c.half.length() + 0.2;
            s.allowed = [Vec3::ZERO, up * 0.15, -up * 0.15, Vec3::Y * 0.15].iter()
                .filter_map(|o| physics.raycast_no_soft(pivot + *o + back * r0, back, (want - r0).max(0.0) + WALL_MARGIN))
                .map(|h| (r0 + h.distance - WALL_MARGIN).max(MIN_DIST))
                .fold(want, f32::min);
            // enterp86d: the camera line ignored OTHER cars (10910 u_159/160: the camera sat inside a stopped pickup behind the
            // jacked car). Slow / parked cars' chassis boxes block the line too (moving traffic ignored = no pumping, GUESSED).
            if keep86() {
                let o = pivot + back * r0;
                for id in physics.vehicle_ids() {
                    let Some(x) = physics.vehicle(id) else { continue };
                    if x.sim.velocity.length_squared() > 9.0 { continue; }
                    let inv = x.sim.rotation.inverse();
                    let ctr = x.sim.position + x.sim.rotation * x.chassis.center;
                    let h = x.chassis.half + Vec3::splat(0.25);
                    let lp = inv * (pivot - ctr);
                    if lp.x.abs() < h.x && lp.y.abs() < h.y && lp.z.abs() < h.z { continue; } // own car (pivot inside)
                    let (lo, ld) = (inv * (o - ctr), inv * back);
                    let (mut t0, mut t1) = (0.0f32, (want - r0).max(0.0) + WALL_MARGIN);
                    let mut hit = true;
                    for i in 0..3 {
                        if ld[i].abs() < 1e-6 { if lo[i].abs() > h[i] { hit = false; break; } continue; }
                        let (a, b) = ((-h[i] - lo[i]) / ld[i], (h[i] - lo[i]) / ld[i]);
                        t0 = t0.max(a.min(b)); t1 = t1.min(a.max(b));
                        if t0 > t1 { hit = false; break; }
                    }
                    if hit { s.allowed = s.allowed.min((r0 + t0 - WALL_MARGIN).max(MIN_DIST)); }
                }
            }
        }
        s.car = car;
    });
}

/// cam77: place the driving camera (after the on-foot follow camera ran). True = placed (caller skips its own chase).
pub(crate) fn apply77(cam: &mut FlyCamera) -> bool {
    if !on() { return false; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        if !s.fresh && let Some(r) = s.applied {
            if r { cam.pos = s.out.0; cam.yaw_deg = s.out.1; cam.pitch_deg = s.out.2; cam.fov_y_deg = s.out.3; }
            return r;
        }
        let seq = if s.fresh { s.seq.clone() } else { None };
        let mut r = place(s, cam);
        // 9522: jack77's Veh65::cam_out77 keeps the follow camera out of the car during the sequence (runs after us);
        // our own push_out only with STILWATER_DRIVECAM77_PUSH=1 (one policy, not two)
        if push_on() && let Some(c) = seq.as_ref() && push_out(c, cam) { r = true; }
        s.applied = Some(r);
        if r { s.out = (cam.pos, cam.yaw_deg, cam.pitch_deg, cam.fov_y_deg); }
        r
    })
}

/// cam77: jack77 issue (shots a_60..66): during the get-in / pull / get-out the follow camera pivot is inside the car and its
/// rays ignore car bodies -> camera inside the body. Keep the camera outside the chassis box (+ margin): slide it back along
/// the view line out of the box, then lift it over the roof if the line still passes the box close (GUESSED policy).
fn push_on() -> bool { static ON: OnceLock<bool> = OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_DRIVECAM77_PUSH").is_ok_and(|v| v.trim() == "1")) }
fn push_out(c: &Car77, cam: &mut FlyCamera) -> bool {
    let inv = c.rot.inverse();
    let h = c.half + Vec3::splat(0.35);
    let local = |p: Vec3| inv * (p - c.pos) - c.center;
    let inside = |q: Vec3| q.x.abs() < h.x && q.y.abs() < h.y && q.z.abs() < h.z;
    let q = local(cam.pos);
    if !inside(q) { return false; }
    // exit distance of the ray q - t*fwd (local) from the box
    let d = inv * -cam.forward();
    let mut t = f32::MAX;
    for i in 0..3 { if d[i].abs() > 1e-5 { let e = if d[i] > 0.0 { h[i] } else { -h[i] }; t = t.min((e - q[i]) / d[i]); } }
    if !t.is_finite() || t > 12.0 { t = 0.0; }
    let up_t = h.y - q.y; // straight up out of the box
    let old = cam.pos;
    // whichever leaves the box sooner: back along the view line or up over the roof
    if up_t < t { cam.pos += c.rot * Vec3::Y * up_t; } else { cam.pos -= cam.forward() * t; }
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if std::env::var("STILWATER_QA_LIVE").is_ok() && N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 15 == 0 {
        log::info!("cam77: seq push-out {} by {:.2} m ({})", c.kind, (cam.pos - old).length(), if up_t < t { "up" } else { "back" });
    }
    true
}

fn place(s: &mut St, cam: &mut FlyCamera) -> bool {
    {
        let car = if std::mem::take(&mut s.fresh) { s.car.clone() } else { None };
        let dt = s.dt;
        let Some(c) = car else {
            // exit blend: from the last car view to the follow camera (its own yaw = what we see minus our offset)
            if std::mem::take(&mut s.was) { let o = s.out; s.exit = Some((o.0, o.1, o.2, o.3, 0.0)); s.exit_off = (0.0, 0.0); s.last = None; }
            let Some((p0, y0, pi0, f0, t)) = s.exit else { return false };
            let t = t + dt;
            let (fy, fp) = (cam.yaw_deg - s.exit_off.0, cam.pitch_deg - s.exit_off.1);
            let k = sstep(t / BLEND_TIME);
            let (oy, op) = (fy + wrap(y0 - fy) * (1.0 - k), fp + (pi0 - fp) * (1.0 - k));
            s.exit_off = (wrap(oy - fy), op - fp);
            cam.pos = p0.lerp(cam.pos, k);
            cam.yaw_deg = oy.rem_euclid(360.0);
            cam.pitch_deg = op;
            cam.fov_y_deg = f0 + (cam.fov_y_deg - f0) * k;
            s.exit = if t >= BLEND_TIME { None } else { Some((p0, y0, pi0, f0, t)) };
            return true;
        };
        let v = vcam(&c.kind, c.half);
        let base_pitch = -v.height.atan2(v.dist).to_degrees();
        let want = (v.dist * v.dist + v.height * v.height).sqrt();
        if !s.was {
            // enter: start behind the car at the retail pitch, blend from the on-foot camera
            s.blend = Some((cam.pos, cam.yaw_deg, cam.pitch_deg, cam.fov_y_deg, 0.0));
            s.exit = None;
            s.off = 0.0; s.pitch = base_pitch; s.idle = DEFAULT_TIME; s.still = 0.0; s.head = None; s.last = None; s.t = 0.0;
            s.dist = s.allowed.min(want); s.fov = BASE_FOV;
            if keep86() {
                // enterp86d: keep the on-foot camera's angle round the car (no 90-180 deg swing right after sitting, jobs
                // 10900/10904 u_84..87); the camera swings behind once the car moves (default_time / stationary rules
                // below). GUESSED retail behaviour (GTA-like), =0 old orbit-to-behind blend.
                let nose = c.rot * Vec3::Z;
                let nose = Vec3::new(nose.x, 0.0, nose.z).normalize_or(Vec3::NEG_Z);
                s.off = wrap(cam.yaw_deg - yaw_of(nose));
                s.pitch = cam.pitch_deg.clamp(-MAX_EL, -MIN_EL);
                // 10907 log: still started at 0 -> 0.5 s of 'moving' swing removed 75 % of the offset while parked
                s.still = STATIONARY_TIME;
            }
            log::info!("cam77: driving {} ({}: lookat {:.2} dist {:.2} height {:.2} max fov {:.0}, pitch {:.1})", c.kind, if v.retail { "vehicle_cameras.xtbl" } else { "GUESSED submode by length" }, v.look_y, v.dist, v.height, v.max_fov, base_pitch);
        }
        s.was = true;
        s.t += dt;
        // user turn since our last placement (app.rs mouse handler rotated the camera, as on foot)
        let mut turned = false;
        if let Some((y, p)) = s.last {
            let (dy, dp) = (wrap(cam.yaw_deg - y), cam.pitch_deg - p);
            if dy.abs() > 1e-3 || dp.abs() > 1e-3 { s.off += dy; s.pitch += dp; turned = true; }
        }
        // QA: synthetic mouse turn (same path)
        if s.qa.is_none() { s.qa = Some(qa_plan()); }
        let mut back = s.back;
        for &(t0, ry, rp, d, b) in s.qa.clone().unwrap_or_default().iter() {
            if s.t >= t0 && s.t < t0 + d { if b { back = true; } else { s.off += ry * dt; s.pitch += rp * dt; turned = true; } }
        }
        if turned { s.idle = 0.0; } else { s.idle += dt; }
        s.off = wrap(s.off);
        s.pitch = s.pitch.clamp(-MAX_EL, -MIN_EL);
        // heading the camera follows: velocity when driving forward (slides), else the car's nose (reverse = no flip)
        let nose = c.rot * Vec3::Z;
        let nose = Vec3::new(nose.x, 0.0, nose.z).normalize_or(Vec3::NEG_Z);
        let fs = c.vel.dot(nose);
        let hv = Vec3::new(c.vel.x, 0.0, c.vel.z);
        let target = if fs > FWD_VEL_MIN { yaw_of(hv) } else { yaw_of(nose) };
        let head = match s.head { Some(h) => h + wrap(target - h) * (1.0 - (1.0 - HEAD_RATE).powf(dt * 30.0)), None => target };
        s.head = Some(wrap(head));
        // swing back behind the car: default_time after the last turn, not while standing still
        if c.vel.length_squared() < STATIONARY_THRESHOLD { s.still += dt; } else { s.still = 0.0; }
        if s.idle > DEFAULT_TIME && s.still < STATIONARY_TIME {
            let k = 1.0 - (1.0 - SWING_RATE * 2.0).powf(dt * 30.0); // GUESSED 2x: retail rate per 30 Hz frame scaled for the car
            // enterp86d: cap the swing speed (10909: a kept 166 deg offset whipped round the car in 0.5 s on drive-off);
            // 120 deg/s GUESSED, STILWATER_ENTERP86_SWING deg/s
            let d = s.off * k;
            s.off -= if keep86() { d.clamp(-swing86() * dt, swing86() * dt) } else { d };
            let pk = (dt / PITCH_RESET_TIME * 2.0).min(1.0);
            s.pitch += (base_pitch - s.pitch) * pk;
        }
        let (yaw, pitch) = if back { (head + 180.0, base_pitch) } else { (head + s.off, s.pitch) };
        let fwd = fwd_of(yaw, pitch);
        let pivot = c.pos + Vec3::Y * v.look_y;
        let allowed = s.allowed.min(want);
        s.dist = if allowed < s.dist || back { allowed } else { (s.dist + BACKAWAY_SPEED * dt).min(allowed) };
        let speed = hv.length();
        let fov_want = BASE_FOV + (v.max_fov - BASE_FOV).max(0.0) * sstep((speed - FOV_V0) / (FOV_V1 - FOV_V0));
        s.fov += (fov_want - s.fov) * (1.0 - (-dt / FOV_TAU).exp());
        let mut pos = pivot - fwd * s.dist;
        let (mut y, mut p, mut f) = (yaw.rem_euclid(360.0), pitch, s.fov);
        if let Some((p0, y0, pi0, f0, t)) = s.blend {
            let t = t + dt;
            let k = sstep(t / BLEND_TIME);
            if crate::sr2_jack77::on86() {
                // enterp86d: orbit round the car pivot (angle / radius / height) - the straight lerp from the on-foot camera
                // (often in front of the car) to behind it went THROUGH the car body (job 10900 a_12..a_16, 10901)
                let (v0, v1) = (p0 - pivot, pos - pivot);
                let (a0, a1) = (v0.x.atan2(v0.z), v1.x.atan2(v1.z));
                let mut da = a1 - a0;
                while da > std::f32::consts::PI { da -= std::f32::consts::TAU; }
                while da < -std::f32::consts::PI { da += std::f32::consts::TAU; }
                let r0 = c.half.length() + 0.4;
                let (h0, h1) = (Vec3::new(v0.x, 0.0, v0.z).length(), Vec3::new(v1.x, 0.0, v1.z).length());
                let r = (h0 + (h1 - h0) * k).max(r0.min(h1));
                let ang = a0 + da * k;
                pos = pivot + Vec3::new(ang.sin() * r, v0.y + (v1.y - v0.y) * k, ang.cos() * r);
            } else {
                pos = p0.lerp(pos, k);
            }
            y = (y0 + wrap(y - y0) * k).rem_euclid(360.0);
            p = pi0 + (p - pi0) * k;
            f = f0 + (f - f0) * k;
            s.blend = if t >= BLEND_TIME { None } else { Some((p0, y0, pi0, f0, t)) };
        }
        cam.pos = pos;
        cam.yaw_deg = y;
        cam.pitch_deg = p;
        cam.fov_y_deg = f;
        s.last = Some((y, p));
        if std::env::var("STILWATER_QA_LIVE").is_ok() {
            s.log_t += dt;
            if s.log_t > 0.25 {
                s.log_t = 0.0;
                log::info!("cam77: t {:.2} {} speed {:.1} fwd {:.1} head {:.0} off {:.1} pitch {:.1} idle {:.1} still {:.1} dist {:.2}/{:.2} fov {:.1} back {} blend {} cam ({:.1} {:.1} {:.1})", s.t, c.kind, speed, fs, head, s.off, s.pitch, s.idle, s.still, s.dist, want, f, back, s.blend.is_some(), pos.x, pos.y, pos.z);
            }
        }
        true
    }
}
