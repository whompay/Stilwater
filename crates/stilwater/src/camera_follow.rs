// SPDX-License-Identifier: Apache-2.0
//! move6: SR1 third-person on-foot follow camera.
//!
//! The mouse turns the camera directly (as the PC port does); the camera
//! orbits a pivot above the player's feet, follows it with a little lag,
//! pulls in in front of walls at once and backs out again at the retail
//! `backaway_speed`, drops with the crouch by the retail crouch offset and
//! damping, swings back behind a moving player after the user stops
//! turning it, and blends to an over-the-shoulder aim view.
//!
//! VERIFIED (camera_free.xtbl / PC port): crouch_y_offset 0.45 m,
//! crouch_damping 0.25, crouch_max_vel 3.0 /s, backaway_speed 3.0 m/s,
//! pitch_reset_time 1.3 s, default_time 3.0 s (camera stays where the user
//! put it; the table names it for vehicles, used here on foot too),
//! stationary_threshold 1.0 (m/s)^2, default_swing_rate 0.02526, mouse
//! 0.001 rad per pixel at sensitivity 1 (SaintsRowPC kbm.cpp).
//! GUESSED: everything else (distance, pivot height, gameplay FOV, lag, pitch
//! limits, aim offsets, sprint pull-back), see the constants.

use stilwater_move::sr1 as mv135; // climb135
use glam::Vec3;
use sr_physics::PhysicsWorld;
use sr_render::FlyCamera;

/// Mouse turn in degrees per pixel at sensitivity 1 (0.001 rad, VERIFIED
/// from the PC port's kbm.cpp `kRadiansPerPixel`).
pub const MOUSE_DEG_PER_PIXEL: f32 = 0.0572958;
/// Pivot above the feet (m, GUESSED: no retail follow-camera geometry found).
pub const PIVOT_HEIGHT: f32 = 1.55;
/// Camera distance behind the pivot (m, GUESSED).
pub const DISTANCE: f32 = 3.6;
/// Gameplay vertical FOV (degrees, GUESSED; 60 degrees is VERIFIED only for
/// the menu/default `game.xtbl` record).
pub const FOV: f32 = 60.0;
/// Pitch the camera returns to (degrees, negative looks down, GUESSED).
pub const DEFAULT_PITCH: f32 = -12.0;
/// Pitch limits (degrees, GUESSED).
pub const PITCH_MIN: f32 = -65.0;
pub const PITCH_MAX: f32 = 55.0;
/// Pivot lag time constants (s, GUESSED): horizontal, vertical.
pub const LAG_XZ: f32 = 0.05;
pub const LAG_Y: f32 = 0.14;
/// Retail crouch camera (camera_free.xtbl crouch_group, VERIFIED).
pub const CROUCH_Y_OFFSET: f32 = 0.45;
pub const CROUCH_DAMPING: f32 = 0.25;
pub const CROUCH_MAX_VEL: f32 = 3.0;
/// Back away after a collision pull-in (m/s, VERIFIED backaway_speed).
pub const BACKAWAY_SPEED: f32 = 3.0;
/// move7: retail camera collision sphere radius (m). VERIFIED: console var
/// `camera_radius` (string 0x8203C53C) prints `[0x827D93C4]` = 0.08, and the
/// camera obstruction query `sub_8210A2B0` / `sub_8210D518` load the same word.
pub const CAMERA_RADIUS: f32 = 0.08;
/// move7: retail `camera_collide_multiplier` `[0x827D93C0]` = 6.0 (VERIFIED
/// value; its use in the pull-in is not traced, unused here).
pub const CAMERA_COLLIDE_MULTIPLIER: f32 = 6.0;
/// play136 FENCE136: post-climb camera crane (all GUESSED): window after a climb (s), max lift (m), min clear camera distance (m),
/// lowering speed (m/s).
pub const CRANE136_WINDOW: f32 = 3.0;
pub const CRANE136_MAX: f32 = 3.5;
pub const CRANE136_MIN: f32 = 2.5;
pub const CRANE136_DOWN: f32 = 1.5;
/// play136: post-climb swing speed (deg/s, GUESSED).
pub const SWING136: f32 = 240.0;
fn crane136_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FENCE136_LOG").is_ok_and(|v| v.trim() == "1"))
}
/// Keep this far in front of what the camera ray hits (m). move7: retail
/// keeps CAMERA_RADIUS (0.08); our near plane is 0.25 m (main.rs NEAR), so the
/// margin must cover the near plane or walls clip: 0.3 kept (GUESSED).
pub const WALL_MARGIN: f32 = 0.3;
/// Seconds without mouse input before the camera swings back behind a
/// moving player (3.0 is VERIFIED in `camera_free.xtbl`; on-foot use is
/// GUESSED because the retail consumer path was not recovered).
pub const RECENTER_DELAY: f32 = 3.0;
/// Swing only when moving faster than this (m/s; VERIFIED
/// stationary_threshold 1.0 (m/s)^2).
pub const STATIONARY_SPEED: f32 = 1.0;
/// Swing rate: value VERIFIED as `default_swing_rate`; interpreting it as a
/// fraction per 30 Hz frame and scaling by run speed is GUESSED.
pub const SWING_RATE: f32 = 0.02526;
/// Pitch reset duration (s, VERIFIED pitch_reset_time).
pub const PITCH_RESET_TIME: f32 = 1.3;
/// Over-the-shoulder aim view (GUESSED; same values as combat.rs had).
pub const AIM_DISTANCE: f32 = 2.0;
pub const AIM_RIGHT: f32 = 0.55;
pub const AIM_UP: f32 = 0.2;
pub const AIM_FOV: f32 = 50.0;
pub const AIM_BLEND_TIME: f32 = 0.15;
/// Sprint: pull back and widen (GUESSED).
pub const SPRINT_EXTRA_DISTANCE: f32 = 0.5;
pub const SPRINT_EXTRA_FOV: f32 = 5.0;
pub const SPRINT_BLEND_TIME: f32 = 0.5;
/// Run speed the swing rate is scaled by (m/s, gml1_bs_run root motion).
const RUN_SPEED: f32 = 4.5;
/// coord29 (user s29: "the player gets further away from the camera, it does not follow him"):
/// tighter pivot follow (tau 0.011 s, was 0.05 s) and no sprint pull-back / wider FOV.
/// GUESSED: the 0.95 below is borrowed from camera_free.xtbl default_aggression, which codex
/// cx5_s29_follow_cam found is VEHICLE hill-tracking, not the on-foot follow. On-foot follow
/// distance, height, FOV, lag and sprint behaviour are still unrecovered from retail.
/// STILWATER_OLD_CAM=1 = old feel.
const AGGRESSION: f32 = 0.95;
fn old_cam() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_OLD_CAM").is_ok_and(|v| v == "1"))
}
fn lag_xz() -> f32 { if old_cam() { LAG_XZ } else { -(1.0 / 30.0) / (1.0 - AGGRESSION).ln() } }
fn lag_y() -> f32 { if old_cam() { LAG_Y } else { 0.06 } } // coord29: vertical kept a little soft (stairs/curbs), GUESSED
// qa37: camera vs parked cars. raycast_no_soft ignores traffic boxes (veh21) and physics car chassis are
// hit only through the generic query, so a cop car parked right behind the player put the camera inside its
// hood (qa36 q_11..15). Now the camera also pulls in for car boxes that stand still (< CAR_STILL_SPEED);
// moving traffic still passes through as before so passing cars do not pop the camera. GUESSED (retail
// probe radius 0.08 m is in s25-cam_collide; its vehicle filter was not recovered). STILWATER_CAMVEH37=0 = old.
const CAR_STILL_SPEED: f32 = 2.0;
fn camveh_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAMVEH37").map_or(true, |v| v != "0"))
}
fn cam38_diag() -> bool { // qa38
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAM37_LIVE").is_ok_and(|v| v.trim() == "log"))
}
/// qa37: ray (unit `d`) vs oriented box; distance to the entry point, or None. Origin inside -> 0.
fn ray_obb(o: Vec3, d: Vec3, c: Vec3, r: glam::Quat, h: Vec3, max: f32) -> Option<f32> {
    let inv = r.inverse();
    let lo = inv * (o - c);
    let ld = inv * d;
    let (mut t0, mut t1) = (0.0f32, max);
    for i in 0..3 {
        let (p, v, e) = (lo[i], ld[i], h[i]);
        if v.abs() < 1e-6 {
            if p.abs() > e {
                return None;
            }
        } else {
            let (a, b) = ((-e - p) / v, (e - p) / v);
            let (a, b) = if a < b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(t0)
}
/// play131 AIMCAM131: vertical lift of the SR1 follow camera (retail preset height 0.63, see update()).
pub const AIMCAM131_LIFT: f32 = 0.63;
pub fn aimcam131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AIMCAM131").as_deref() == Ok("1")) /* coord132: USER 15:50 gun cam 'NOT CORRECT' -> default OFF, =1 on */
}
/// play132 AIMCAM132: when walls pull the camera in (tight rooms, alleys) the full AIMCAM131 lift put the player at the bottom
/// of the screen / out of view (13060 ch_new_08, al_new_04). The lift is scaled by pulled-in distance / wanted distance so the
/// player keeps the same screen spot as at full distance (GUESSED, no retail data). STILWATER_AIMCAM132=0 = full lift (c131_1).
/// coord132 ARMCAM132 (USER 15:30 'camera waaaay too far up'): the AIMCAM131 lift only while a FIREARM is held (blended 0.3 s),
/// fists / melee / unarmed = old low follow camera. Set each frame from combat.rs hud(). GUESSED trigger (retail switch not decoded).
/// STILWATER_ARMCAM132=0 = lift always (c132_2).
pub static ARMED132: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// aim134: the retail SR1 on-foot follow camera (CAM132 branch) drove the view this frame -> combat.rs applies the retail aim_reticle_elevation.
pub static RETICLE134: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // aim134
static ARMBLEND132: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn armcam132_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ARMCAM132").as_deref() != Ok("0"))
}
fn armcam132_factor(dt: f32) -> f32 {
    use std::sync::atomic::Ordering::Relaxed;
    if !armcam132_on() { return 1.0; }
    let cur = f32::from_bits(ARMBLEND132.load(Relaxed));
    let goal = if ARMED132.load(Relaxed) { 1.0 } else { 0.0 };
    let step = (dt / 0.3).clamp(0.0, 1.0);
    let v = if cur < goal { (cur + step).min(goal) } else { (cur - step).max(goal) };
    ARMBLEND132.store(v.to_bits(), Relaxed);
    v
}
pub fn aimcam132_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AIMCAM132").as_deref() != Ok("0"))
}
/// cam132 CAM132 (#175): RETAIL SR1 on-foot follow camera, decoded from the recomp (values AND use VERIFIED):
/// camera mode select 0x8210EA20 has no weapon input -> fists and firearms use the same on-foot mode 6; mode table 0x827D9ED8
/// (static init 0x8275C660): mode 6 lookat offset (0, 1.65, 0), pitch limits -0.7854 / +1.0472 rad (45 deg up / 60 deg down), fov 60;
/// 0x8210EDD0 -> 0x8210DB58 turns camera pair 0x827D92B0 (4.0, 0.63) into default pitch atan(0.63 / 4.0) = 8.95 deg down and orbit
/// radius sqrt(4.0^2 + 0.63^2) = 4.05 m; 0x8210DCC0 pivot = body origin + lookat (yaw-rotated, x = z = 0 -> NO side / shoulder offset);
/// 0x8210D518 camera = pivot - forward(pitch, yaw) * (radius - wall pull-in) -> screen centre on the pivot; 0x8210C9E0 pitch =
/// default + user offset clamped to the limits. Body origin = feet INFERRED (ceiling ray starts 0.15 m above it, SR2 lookat 1.7).
/// No camera lift with a gun (AIMCAM131 ignored while on). Zoom-aim view (AIM_*) unchanged. STILWATER_CAM132=0 = old 1.55 / 3.6 / -12.
pub const CAM132_LOOK_Y: f32 = 1.65;
pub const CAM132_Z: f32 = 4.0;
pub const CAM132_Y: f32 = 0.63;
/// Retail pitch limits in our sign (negative = looking down): 60 deg down, 45 deg up.
pub const CAM132_PITCH_MIN: f32 = -60.0;
pub const CAM132_PITCH_MAX: f32 = 45.0;
pub fn cam132_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAM132").as_deref() != Ok("0"))
}
pub fn cam132_radius() -> f32 { (CAM132_Z * CAM132_Z + CAM132_Y * CAM132_Y).sqrt() }
pub fn cam132_pitch() -> f32 { -(CAM132_Y / CAM132_Z).atan().to_degrees() }
/// cam132: SR1 start / teleport distance (retail radius when CAM132 is on).
fn start_dist132() -> f32 { if cam132_on() { cam132_radius() } else { DISTANCE } }
fn sprint_extra() -> (f32, f32) { if old_cam() { (SPRINT_EXTRA_DISTANCE, SPRINT_EXTRA_FOV) } else { (0.0, 0.0) } }

// cam67: SR2 retail on-foot camera = common.vpp_pc camera_free.xtbl <submodes> (VERIFIED retail values, job 7980,
// docs/agent_notes/move67.md). lookat_offset = pre-rotation offset from the player's feet, z_dist / y_dist = post-rotation
// distance back / up (the y_dist default "can be undone by the player changing the camera pitch" -> default pitch =
// atan(y/z), orbit radius = |(y,z)|), x_shift = sideways camera shift, base_fov = VERTICAL fov (INFERRED: the table's
// widescreen/standard pairs keep the horizontal fov equal: vehicle driver alt 50/60, yacht 40/50), min/max_elevation,
// blend_time (+ override_exit_blend_time), Exterior_Interior_Blend_Time 2 s, default_swing_rate 0.045 (SR2).
// GUESSED: interior = a roof within INTERIOR_ROOF67 m above the head (retail flag source not recovered), blend curve
// (smoothstep), swing gate (as SR1 code). Only the SR2 map sets FollowCam::sr2 (SR1 player keeps the old camera).
// STILWATER_CAM67=0 = old.
pub fn cam67_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAM67").map_or(true, |v| v.trim() != "0") /* move69: default ON (verified jobs 8140-8142 on the tss01 user path), =0 = old */)
}
/// cam67: one camera_free.xtbl submode (the on-foot ones).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sub67 { pub fov: f32, pub z: f32, pub y: f32, pub look_y: f32, pub x_shift: f32, pub blend: f32, pub exit_override: bool, pub min_el: f32, pub max_el: f32 }
impl Sub67 {
    fn lerp(a: Sub67, b: Sub67, f: f32) -> Sub67 {
        let l = |x: f32, y: f32| x + (y - x) * f;
        Sub67 { fov: l(a.fov, b.fov), z: l(a.z, b.z), y: l(a.y, b.y), look_y: l(a.look_y, b.look_y), x_shift: l(a.x_shift, b.x_shift), blend: b.blend, exit_override: b.exit_override, min_el: l(a.min_el, b.min_el), max_el: l(a.max_el, b.max_el) }
    }
    pub fn radius(&self) -> f32 { (self.z * self.z + self.y * self.y).sqrt() }
    pub fn pitch(&self) -> f32 { -self.y.atan2(self.z).to_degrees() }
}
/// 'exterior close' / 'sprint' / 'interior close' / 'interior sprint' (VERIFIED camera_free.xtbl).
pub const SUBS67: [Sub67; 4] = [
    Sub67 { fov: 58.0, z: 4.0, y: 0.63, look_y: 1.7, x_shift: 0.0, blend: 1.0, exit_override: false, min_el: -37.5, max_el: 65.0 },
    Sub67 { fov: 56.0, z: 4.0, y: 0.63, look_y: 1.7, x_shift: 0.0, blend: 0.3, exit_override: true, min_el: -37.5, max_el: 65.0 },
    Sub67 { fov: 50.0, z: 3.5, y: 0.63, look_y: 1.7, x_shift: 0.25, blend: 1.0, exit_override: false, min_el: -37.5, max_el: 65.0 },
    Sub67 { fov: 48.0, z: 3.5, y: 0.63, look_y: 1.7, x_shift: 0.25, blend: 0.3, exit_override: true, min_el: -37.5, max_el: 65.0 },
];
/// move69: camera_free.xtbl 'fine aim' (widescreen) submode: fov 40, z 1.29, y 0.5, x_shift 0.65 (VERIFIED values, move67 dump).
/// Used for FollowTarget::aiming in SR2 mode (the SR2 player has no firearms yet, so nothing sets it today).
pub const AIM67: Sub67 = Sub67 { fov: 40.0, z: 1.29, y: 0.5, look_y: 1.7, x_shift: 0.65, blend: 0.15, exit_override: false, min_el: -37.5, max_el: 65.0 };
/// camera_free.xtbl miscellany_group Exterior_Interior_Blend_Time (VERIFIED).
pub const EXT_INT_BLEND67: f32 = 2.0;
/// camera_free.xtbl follow_aggression_group default_swing_rate in SR2 (VERIFIED; SR1 table 0.02526).
pub const SWING_RATE67: f32 = 0.045;
/// cam67: roof this close above the head = interior (GUESSED).
pub const INTERIOR_ROOF67: f32 = 4.0;
/// cam67: submode state (mode index, current, blend start, t, duration, interior flag, interior debounce).
#[derive(Clone, Copy, Debug)]
struct Cam67 { mode: usize, cur: Sub67, from: Sub67, t: f32, dur: f32, interior: bool, flip: f32 }

/// What the camera follows this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct FollowTarget {
    pub feet: Vec3,
    pub facing: f32,
    pub speed: f32,
    pub crouched: bool,
    pub sprinting: bool,
    pub aiming: bool,
}

/// Camera state between frames.
#[derive(Clone, Debug)]
pub struct FollowCam {
    pivot: Option<Vec3>,
    dist: f32,
    /// Seconds since the user last turned the camera.
    pub idle: f32,
    last: Option<(f32, f32)>,
    crouch: f32,
    aim: f32,
    sprint: f32,
    /// Pitch reset in progress: (start pitch, elapsed).
    pitch_reset: Option<(f32, f32)>,
    /// Last frame's values for logging.
    pub last_dist: f32,
    pub last_pivot: Vec3,
    /// qa37: last frame's car box centres (to tell parked cars from moving traffic).
    car_prev: Vec<Vec3>,
    /// cam67: set by the SR2 map: use the SR2 retail camera_free submodes.
    pub sr2: bool,
    c67: Option<Cam67>,
    /// move69: snap() asked for a fresh retail view (behind the player, default pitch) on the next SR2 update
    fresh69: bool,
    /// world70: mouse smoothing remainder (yaw, pitch degrees not yet applied)
    pend70: (f32, f32),
    /// cam79: riding a vehicle as a passenger (pivot follows the seat without lag)
    pub ride79: bool,
    /// play136 FENCE136: seconds since the player's last climb ended, crane lift (m), view pitch offset added last frame (deg),
    /// base pitch used last frame (deg)
    since136: f32,
    lift136: f32,
    /// play136: chosen swing side (+1 / -1, 0 = none)
    side136: f32,
    off136: f32,
    base136: f32,
}

impl Default for FollowCam {
    fn default() -> Self {
        Self { pivot: None, dist: start_dist132() /* cam132 */, idle: 0.0, last: None, crouch: 0.0, aim: 0.0, sprint: 0.0, pitch_reset: None, last_dist: DISTANCE, last_pivot: Vec3::ZERO, car_prev: Vec::new() /* qa37 */, sr2: false, c67: None /* cam67 */, fresh69: false, pend70: (0.0, 0.0), ride79: false /* cam79 */, since136: f32::MAX, lift136: 0.0, side136: 0.0, off136: 0.0, base136: 0.0 /* play136 */ }
    }
}

use crate::sr2_player::tw70; // world70

fn wrap_deg(a: f32) -> f32 {
    (a + 180.0).rem_euclid(360.0) - 180.0
}

fn smooth(cur: f32, target: f32, tau: f32, dt: f32) -> f32 {
    if tau <= 0.0 { target } else { cur + (target - cur) * (1.0 - (-dt / tau).exp()) }
}

impl FollowCam {
    /// cam79: the vehicle the player rides turned by `dyaw` degrees: turn the camera with it (not user input).
    pub fn carry79(&mut self, cam: &mut FlyCamera, dyaw: f32) {
        if dyaw == 0.0 || !dyaw.is_finite() { return; }
        cam.yaw_deg = (cam.yaw_deg + dyaw).rem_euclid(360.0);
        if let Some((y, p)) = self.last { self.last = Some(((y + dyaw).rem_euclid(360.0), p)); }
    }
    /// Forget the smoothing (teleport, entering walk mode).
    pub fn snap(&mut self) {
        self.pivot = None;
        self.last = None;
        self.pitch_reset = None;
        self.idle = 0.0;
        // move7: a teleport must not keep an old wall pull-in or sprint pull-back.
        self.dist = start_dist132(); // cam132
        self.sprint = 0.0;
        if self.c67.is_some() { self.dist = 100.0; self.c67 = None; } // cam67: start at the retail distance (pull-in clamps it)
        self.fresh69 = true; // move69: after a teleport / cutscene the view starts behind the player at the retail pitch
        self.pend70 = (0.0, 0.0);
        self.lift136 = 0.0; // play136
        self.off136 = 0.0;
    }

    /// world70: CONTROLS tweaks for the SR2 on-foot camera: Mouse Sensitivity X / Y (multipliers on top of the main
    /// Sensitivity) and Mouse Smoothing (0 = retail raw PC mouse, kbm.cpp; else exponential, tau up to 0.1 s GUESSED).
    /// Works on the turn the mouse handler already applied to `cam` since our last placement (no app.rs change).
    fn input70(&mut self, cam: &mut FlyCamera, dt: f32) {
        let Some((y0, p0)) = self.last else { self.pend70 = (0.0, 0.0); return };
        let (sx, sy, sm) = (tw70("mouse_x", 1.0), tw70("mouse_y", 1.0), tw70("mouse_smooth", 0.0));
        if sx == 1.0 && sy == 1.0 && sm <= 0.0 && self.pend70 == (0.0, 0.0) { return; }
        self.pend70.0 += wrap_deg(cam.yaw_deg - y0) * sx;
        self.pend70.1 += (cam.pitch_deg - p0) * sy;
        let k = if sm <= 0.0 { 1.0 } else { 1.0 - (-dt / (sm * 0.1)).exp() };
        let (ay, ap) = (self.pend70.0 * k, self.pend70.1 * k);
        self.pend70 = (self.pend70.0 - ay, self.pend70.1 - ap);
        if self.pend70.0.abs() < 1e-3 && self.pend70.1.abs() < 1e-3 { self.pend70 = (0.0, 0.0); }
        cam.yaw_deg = (y0 + ay).rem_euclid(360.0);
        cam.pitch_deg = p0 + ap;
    }

    /// cam67: pick the retail submode (interior? sprint?) and blend the parameters toward it.
    fn sub67(&mut self, t: &FollowTarget, physics: Option<&PhysicsWorld>, dt: f32) -> Sub67 {
        let roof = physics.and_then(|p| p.raycast_no_soft(t.feet + Vec3::Y * 1.7, Vec3::Y, INTERIOR_ROOF67)).is_some();
        let mut st = self.c67.unwrap_or(Cam67 { mode: 9, cur: SUBS67[if roof { 2 } else { 0 }], from: SUBS67[0], t: 1.0, dur: 0.0, interior: roof, flip: 0.0 });
        // debounce the interior flag (doorways, awnings): 0.5 s of the other answer flips it (GUESSED)
        if roof != st.interior { st.flip += dt; if st.flip > 0.5 { st.interior = roof; st.flip = 0.0; } } else { st.flip = 0.0; }
        let want = if st.interior { 2 } else { 0 } + usize::from(t.sprinting && !t.aiming && tw70("cam_sprint_fov", 1.0) >= 0.5); // world70: Sprint Camera off = no sprint submode
        if st.mode == 9 { st.mode = want; st.cur = SUBS67[want]; st.from = st.cur; st.t = 1.0; st.dur = 0.0; }
        if want != st.mode {
            let old = SUBS67[st.mode];
            let new = SUBS67[want];
            st.dur = if (st.mode >= 2) != (want >= 2) { EXT_INT_BLEND67 } else if old.exit_override { old.blend } else { new.blend };
            st.from = st.cur;
            st.t = 0.0;
            st.mode = want;
        }
        st.t += dt;
        let f = if st.dur <= 0.0 { 1.0 } else { (st.t / st.dur).clamp(0.0, 1.0) };
        st.cur = Sub67::lerp(st.from, SUBS67[st.mode], f * f * (3.0 - 2.0 * f));
        self.c67 = Some(st);
        st.cur
    }

    /// Place `cam` for this frame. `physics` = None skips the wall test.
    pub fn update(&mut self, cam: &mut FlyCamera, t: FollowTarget, physics: Option<&PhysicsWorld>, dt: f32) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        // play136 FENCE136: last frame's crane view pitch offset comes off again (mouse deltas kept; a QA hold that put the base pitch
        // back exactly keeps that base).
        if self.off136 != 0.0 {
            if (cam.pitch_deg - self.base136).abs() > 1e-4 { cam.pitch_deg -= self.off136; }
            self.off136 = 0.0;
        }
        if self.sr2 { self.input70(cam, dt); } // world70: mouse X/Y sensitivity + smoothing (SR2)
        // User input since our last placement?
        match self.last {
            Some((y, p)) if (wrap_deg(cam.yaw_deg - y)).abs() > 1e-3 || (cam.pitch_deg - p).abs() > 1e-3 => {
                self.idle = 0.0;
                self.pitch_reset = None;
            }
            _ => self.idle += dt,
        }
        let s67 = if self.sr2 && cam67_on() { Some(self.sub67(&t, physics, dt)) } else { None }; // cam67
        // move69: job 8141 - the intro cutscene left pitch +5.7 (looking up) for the whole prison walk; retail starts the
        // gameplay camera behind the player at the submode pitch atan(y_dist/z_dist) = -9 deg after a cutscene / teleport.
        if std::mem::take(&mut self.fresh69) && let Some(s) = s67 {
            cam.pitch_deg = s.pitch();
            cam.yaw_deg = t.facing.to_degrees().rem_euclid(360.0);
            self.last = Some((cam.yaw_deg, cam.pitch_deg));
        }
        let c132 = s67.is_none() && cam132_on() && !self.ride79; // cam132: retail SR1 on-foot camera
        RETICLE134.store(c132, std::sync::atomic::Ordering::Relaxed); // aim134
        let (pmin, pmax) = s67.map_or(if c132 { (CAM132_PITCH_MIN, CAM132_PITCH_MAX) } else { (PITCH_MIN, PITCH_MAX) }, |s| (-s.max_el, -s.min_el)); // cam67: retail min/max_elevation // cam132
        if cam.pitch_deg <= pmin || cam.pitch_deg >= pmax { self.pend70.1 = 0.0; } // world70: no smoothing carry into the pitch limit
        cam.pitch_deg = cam.pitch_deg.clamp(pmin, pmax);
        // Blends.
        let step = |cur: f32, on: bool, time: f32| if on { (cur + dt / time).min(1.0) } else { (cur - dt / time).max(0.0) };
        self.aim = step(self.aim, t.aiming, AIM_BLEND_TIME);
        self.sprint = step(self.sprint, t.sprinting && !t.aiming, SPRINT_BLEND_TIME);
        // Crouch offset: approach by `damping` of the gap per 30 Hz frame,
        // at most CROUCH_MAX_VEL of the full offset per second.
        let goal = if t.crouched { 1.0 } else { 0.0 };
        let want = (goal - self.crouch) * (1.0 - (1.0 - CROUCH_DAMPING).powf(dt * 30.0));
        self.crouch += want.clamp(-CROUCH_MAX_VEL * dt, CROUCH_MAX_VEL * dt);
        // Swing back behind a moving player.
        // Only the part of the motion away from the camera swings it (running
        // across or toward the camera does not, so a held sideways key does
        // not circle; GUESSED).
        // s7-movefeel: `default_swing_rate` and the 3 s hold are verified;
        // this away-facing gate and the 30 Hz discretisation are integration
        // guesses because no retail follow-camera consumer was recovered.
        let away = (t.facing - cam.yaw_deg.to_radians()).cos().max(0.0);
        let (rc_on, rc_t) = if self.sr2 { (tw70("cam_recenter", 1.0) >= 0.5, tw70("cam_recenter_t", RECENTER_DELAY)) } else { (true, RECENTER_DELAY) }; // world70: Auto-Recenter / delay (SR2)
        if !t.aiming && rc_on && self.idle > rc_t && t.speed > STATIONARY_SPEED && away > 0.0 {
            let k = 1.0 - (1.0 - (s67.map_or(SWING_RATE, |_| SWING_RATE67) * away * t.speed / RUN_SPEED).min(0.5)).powf(dt * 30.0); // cam67: SR2 swing rate
            let target = t.facing.to_degrees();
            cam.yaw_deg = (cam.yaw_deg + wrap_deg(target - cam.yaw_deg) * k).rem_euclid(360.0);
            let (from, el) = self.pitch_reset.get_or_insert((cam.pitch_deg, 0.0));
            *el += dt;
            let f = (*el / PITCH_RESET_TIME).min(1.0);
            let f = f * f * (3.0 - 2.0 * f);
            cam.pitch_deg = *from + (s67.map_or(if c132 { cam132_pitch() } else { DEFAULT_PITCH }, |s| s.pitch()) - *from) * f; // cam67 // cam132
        }
        // Pivot with lag.
        let fwd = cam.forward();
        let right = cam.right();
        let h70 = if s67.is_some() { tw70("cam_height", 0.0) } else { 0.0 }; // world70: Camera Height (SR2, + m on the retail lookat_offset)
        let target = t.feet + Vec3::Y * (s67.map_or(if c132 { CAM132_LOOK_Y } else { PIVOT_HEIGHT }, |s| s.look_y) + h70 - CROUCH_Y_OFFSET * self.crouch); // cam67: retail lookat_offset
        let pivot = match self.pivot {
            Some(p) if (p - target).length() < 6.0 && !self.ride79 /* cam79: seat on a moving vehicle = no pivot lag */ => {
                Vec3::new(smooth(p.x, target.x, lag_xz(), dt), smooth(p.y, target.y, lag_y(), dt), smooth(p.z, target.z, lag_xz(), dt)) // coord29
            }
            _ => target,
        };
        self.pivot = Some(pivot);
        let (aim_r, aim_u, aim_d, aim_f) = if s67.is_some() { (AIM67.x_shift, AIM_UP, AIM67.radius(), AIM67.fov) } else { (AIM_RIGHT, AIM_UP, AIM_DISTANCE, AIM_FOV) }; // move69: SR2 retail 'fine aim' submode
        let mut look_from = pivot + (right * aim_r + Vec3::Y * aim_u) * self.aim;
        let sh70 = if s67.is_some() { tw70("cam_shoulder", 0.0) } else { 0.0 }; // world70: Shoulder Offset (SR2, m to the right, 0 = retail)
        if let Some(s) = s67 { look_from += right * (s.x_shift + sh70) * (1.0 - self.aim); } // cam67: retail x_shift (interior 0.25 m)
        // Shoulder offset must not go into a wall.
        if self.aim > 0.0 || s67.is_some_and(|s| s.x_shift + sh70 != 0.0) {
            if let Some(phys) = physics {
                let side = look_from - pivot;
                let len = side.length();
                if len > 1e-3 {
                    if let Some(h) = phys.raycast_no_soft(pivot, side / len, len + 0.2) /* col18 */ {
                        look_from = pivot + side / len * (h.distance - 0.2).max(0.0);
                    }
                }
            }
        }
        // play131 AIMCAM131 (#156/#143): SR1 on-foot camera raised above the pivot (camera AND view line, pitch unchanged) so the
        // screen-centre reticle / shot ray passes over the head instead of through it. Height 0.63 m = retail camera preset pairs
        // @0x827D9280 (dist 4.0, height 0.63, most on-foot entries; VERIFIED numbers, use as a vertical post-rotation lift GUESSED).
        // Not in the zoom-aim view (aim offsets unchanged). STILWATER_AIMCAM131=0 = old (ray through the pivot = head).
        let mut lift132 = 0.0f32; // play132 AIMCAM132: lift applied this frame
        if s67.is_none() && aimcam131_on() && !self.ride79 && !c132 /* cam132: retail has no lift */ {
            let mut lift = AIMCAM131_LIFT * (1.0 - self.aim) * armcam132_factor(dt); // coord132 ARMCAM132
            if lift > 0.0 && let Some(h) = physics.and_then(|p| p.raycast_no_soft(look_from, Vec3::Y, lift + 0.2)) { lift = (h.distance - 0.2).max(0.0); } // low ceilings
            look_from += Vec3::Y * lift;
            lift132 = lift; // play132
        }
        let (sx_d, sx_f) = sprint_extra(); // coord29
        let base = s67.map_or(if c132 { cam132_radius() } else { DISTANCE }, |s| s.radius()); // cam67: retail z_dist/y_dist orbit // cam132
        let sx_d = if s67.is_some() { 0.0 } else { sx_d };
        let want = base + (aim_d - base) * self.aim + sx_d * self.sprint;
        let want = want * if crate::options::gfx53_on() { crate::options::gfx().cam_dist_scale() } else { 1.0 }; // gfx53: menu Camera Distance (1.0 default)
        let want = crate::sr2_wear::qa_cam_dist().unwrap_or(want); // wear51 QA close-up (STILWATER_WEAR50_QA_CAMDIST, default off)
        // s7-movefeel: raycast pull-in is the engine's collision policy; the
        // 0.30 m margin, 0.20 m minimum, and three sample offsets are GUESSED.
        let allowed = physics.map_or(want, |phys| {
            let back = -fwd;
            let up = Vec3::Y.cross(back).normalize_or_zero();
            // climb135 FENCE135: while the player climbs, his head pokes over / through the fence sheet and the rays started inside
            // it (FENCE134 job 14551: cam 4.05 -> 0.2 m = into the face). Skip the first 0.6 m behind the head (GUESSED) then.
            let skip135 = if mv135::climbing135() { 0.6f32.min(want) } else { 0.0 };
            [Vec3::ZERO, up * 0.15, -up * 0.15, Vec3::Y * 0.15]
                .iter()
                .filter_map(|o| phys.raycast_no_soft(look_from + *o + back * skip135, back, want + WALL_MARGIN - skip135)) // col18: soft props do not pull the camera in
                .map(|h| (h.distance + skip135 - WALL_MARGIN).max(0.2))
                .fold(want, f32::min)
        });
        // cam79: riding a vehicle (tss01 yacht): its hull is not in the physics world -> rays against its triangles too.
        let allowed = if self.ride79 {
            let back = -fwd;
            let up = Vec3::Y.cross(back).normalize_or_zero();
            [Vec3::ZERO, up * 0.15, -up * 0.15, Vec3::Y * 0.15].iter()
                .filter_map(|o| crate::sr2_cam79::hull_ray(look_from + *o, back, want + WALL_MARGIN))
                .map(|d| (d - WALL_MARGIN).max(0.2)).fold(allowed, f32::min)
        } else { allowed };
        // qa37: parked / stopped cars behind the player pull the camera in too.
        let allowed = match physics {
            Some(phys) if camveh_on() => {
                let boxes = phys.car_boxes();
                let back = -fwd;
                let up = Vec3::Y.cross(back).normalize_or_zero();
                let still = dt.max(1e-4) * CAR_STILL_SPEED + 1e-4;
                let mut a = allowed;
                for &(c, r, h) in &boxes {
                    if cam38_diag() { // qa38: diag (STILWATER_CAM37_LIVE=log): every car box on the camera line
                        let moved = self.car_prev.iter().map(|p| (*p - c).length()).fold(f32::MAX, f32::min);
                        if let Some(t) = ray_obb(look_from, back, c, r, h, want + WALL_MARGIN) {
                            static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                            if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 30 == 0 {
                                log::info!("cam38 diag: car box on line t {:.2} want {:.2} dist {:.1} moved {:.4} still {:.4} half ({:.2},{:.2},{:.2}) c ({:.1},{:.1},{:.1}) from ({:.1},{:.1},{:.1})", t, want, (c - look_from).length(), moved, still, h.x, h.y, h.z, c.x, c.y, c.z, look_from.x, look_from.y, look_from.z);
                            }
                        }
                    }
                    // car-sized only (street props are obstacle boxes too); near the camera line only.
                    if h.x * h.z < 0.6 || (c - look_from).length() > want + 4.0 {
                        continue;
                    }
                    if !self.car_prev.iter().any(|p| (*p - c).length() <= still) {
                        continue; // new this frame or moving: traffic passes through as before
                    }
                    // enter87: the camera pivot is INSIDE this car box (player getting in / out of it, head in the cab): ray_obb
                    // gave 0 -> camera collapsed to 0.2 m into the head / the cab (11283 truck exit b_121..b_123). Own car ignored
                    // (GUESSED: retail camera does not collide with the vehicle being entered). STILWATER_ENTER87=0 = old.
                    if crate::sr2_jack77::on87() && (r.inverse() * (look_from - c)).abs().cmple(h).all() {
                        continue;
                    }
                    for o in [Vec3::ZERO, up * 0.15, -up * 0.15, Vec3::Y * 0.15] {
                        if let Some(t) = ray_obb(look_from + o, back, c, r, h, want + WALL_MARGIN) {
                            a = a.min((t - WALL_MARGIN).max(0.2));
                        }
                    }
                }
                self.car_prev.clear();
                self.car_prev.extend(boxes.iter().map(|b| b.0));
                a
            }
            _ => allowed,
        };
        // play136 FENCE136 (#49 FENCE135 risk): after a climb over a fence the player lands just past it with the fence between him
        // and the camera -> the pull-in put the camera ~0.6 m behind the head (FENCE135 frames t2.9). For CRANE136_WINDOW s after a
        // climb (or while craned) a blocked camera rises over the obstacle instead (lowest lift with a clear line back and a clear
        // view of the pivot) and the view tilts down at the player; it comes down again at CRANE136_DOWN m/s when no longer needed.
        // Window 3 s, lift <= 3.5 m, min clear distance 2.5 m, 1.5 m/s down: GUESSED (retail SR1 camera has no decoded climb case).
        let mut from136 = look_from;
        let mut allowed = allowed;
        let mut fwd136: Option<Vec3> = None; // play136: forward after a swing this frame
        if crate::fence135::fence136_on() && s67.is_none() && !self.ride79 && let Some(phys) = physics {
            let climbing = mv135::climbing135();
            if climbing { self.since136 = 0.0; self.lift136 = 0.0; } else if self.since136 < 1e6 { self.since136 += dt; }
            let active = !climbing && (self.since136 < CRANE136_WINDOW || self.lift136 > 0.0);
            let need = want.min(CRANE136_MIN);
            let mut goal = 0.0f32;
            // first choice: swing the camera round (yaw, 15 deg steps up to 90, same pitch) to the nearest heading with a clear line
            // back (>= need) and a clear view of the pivot - beside / along the fence on the player's side (LOOK 13250: the crane
            // alone showed only the head over the rail). Swing SWING136 deg/s, the side is kept until the camera is free.
            let mut swung = false;
            if !active || allowed >= need { self.side136 = 0.0; }
            if active && allowed < need && self.lift136 <= 0.0 {
                let sight = |f: Vec3| -> Option<f32> {
                    let d = phys.raycast_no_soft(look_from, -f, want + WALL_MARGIN).map_or(want, |x| (x.distance - WALL_MARGIN).max(0.2)).min(want);
                    (d >= need).then_some(d)
                };
                let mut pick: Option<f32> = None;
                'o: for k in 1..=6 {
                    for sg in [1.0f32, -1.0] {
                        if self.side136 != 0.0 && sg != self.side136 { continue; }
                        let dy = sg * 15.0 * k as f32;
                        let mut c2 = *cam;
                        c2.yaw_deg = cam.yaw_deg + dy;
                        if sight(c2.forward()).is_some() { pick = Some(dy); break 'o; }
                    }
                }
                if let Some(dy) = pick {
                    self.side136 = dy.signum();
                    let step = dy.signum() * (SWING136 * dt).min(dy.abs());
                    cam.yaw_deg = (cam.yaw_deg + step).rem_euclid(360.0);
                    swung = true;
                    if crane136_log() { log::info!("fence136 cam: swing {:.1} deg toward {:.0} (since {:.2})", step, dy, self.since136); }
                }
            }
            if swung {
                let f2 = cam.forward();
                allowed = phys.raycast_no_soft(look_from, -f2, want + WALL_MARGIN).map_or(want, |x| (x.distance - WALL_MARGIN).max(0.2)).min(want);
                fwd136 = Some(f2);
            }
            if active && allowed < need && !swung {
                let back = -fwd;
                let room = phys.raycast_no_soft(look_from, Vec3::Y, CRANE136_MAX + 0.3).map_or(CRANE136_MAX, |h| (h.distance - 0.3).max(0.0));
                let mut h = 0.25f32;
                while h <= room + 1e-3 {
                    let from = look_from + Vec3::Y * h;
                    let d = phys.raycast_no_soft(from, back, want + WALL_MARGIN).map_or(want, |x| (x.distance - WALL_MARGIN).max(0.2)).min(want);
                    if d >= need {
                        let cp = from + back * d;
                        let v = look_from - cp;
                        let l = v.length();
                        if l > 0.5 && phys.raycast_no_soft(cp, v / l, l - 0.4).is_none() { goal = h; break; }
                    }
                    h += 0.25;
                }
            }
            self.lift136 = if !active { 0.0 } else if goal >= self.lift136 { goal } else { (self.lift136 - CRANE136_DOWN * dt).max(goal) };
            if self.lift136 > 0.0 {
                from136 = look_from + Vec3::Y * self.lift136;
                allowed = phys.raycast_no_soft(from136, -fwd, want + WALL_MARGIN).map_or(want, |x| (x.distance - WALL_MARGIN).max(0.2)).min(want);
                if crane136_log() { log::info!("fence136 cam: lift {:.2} goal {:.2} dist {:.2} since {:.2}", self.lift136, goal, allowed, self.since136); }
            }
        }
        let fwd = fwd136.unwrap_or(fwd); // play136
        self.dist = if allowed < self.dist { allowed } else { (self.dist + BACKAWAY_SPEED * dt).min(allowed) };
        cam.pos = from136 - fwd * self.dist;
        // play132 AIMCAM132: pulled-in camera -> lift scaled by dist / want (same screen framing as at full distance).
        if lift132 > 0.0 && aimcam132_on() && want > 1e-3 {
            let drop = lift132 * (1.0 - (self.dist / want).clamp(0.0, 1.0));
            if drop > 1e-3 {
                let low = look_from - Vec3::Y * drop;
                let mut d = self.dist;
                if let Some(phys) = physics && let Some(h) = phys.raycast_no_soft(low, -fwd, d + WALL_MARGIN) { d = d.min((h.distance - WALL_MARGIN).max(0.2)); }
                cam.pos = low - fwd * d;
            }
        }
        cam.fov_y_deg = match s67 { Some(s) => s.fov + (aim_f - s.fov) * self.aim, None => FOV + (AIM_FOV - FOV) * self.aim + sx_f * self.sprint }; // coord29 // cam67: retail base_fov (vertical)
        self.last = Some((cam.yaw_deg, cam.pitch_deg));
        // play136 FENCE136: craned -> the view looks down at the pivot (taken off again at the next update)
        if self.lift136 > 0.0 {
            let v = (look_from - cam.pos).normalize_or_zero();
            let view = v.y.clamp(-1.0, 1.0).asin().to_degrees();
            if view.is_finite() && view < cam.pitch_deg {
                self.base136 = cam.pitch_deg;
                self.off136 = view - cam.pitch_deg;
                cam.pitch_deg = view;
            }
        }
        self.last_dist = self.dist;
        self.last_pivot = pivot;
        // coord29: camera gap log for the live QA harness (horizontal camera -> feet distance, speed)
        if std::env::var("STILWATER_QA_LIVE").is_ok() {
            static ACC: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
            // move69: stairs / landing smoothness diag: max per-frame |dy| of the feet and of the camera in the log window
            static DY69: std::sync::Mutex<[f32; 4]> = std::sync::Mutex::new([f32::NAN, f32::NAN, 0.0, 0.0]);
            let mut dy = DY69.lock().unwrap();
            if dy[0].is_finite() { dy[2] = dy[2].max((t.feet.y - dy[0]).abs()); dy[3] = dy[3].max((cam.pos.y - dy[1]).abs()); }
            dy[0] = t.feet.y; dy[1] = cam.pos.y;
            let mut a = ACC.lock().unwrap();
            *a += dt;
            if *a > 0.25 {
                *a = 0.0;
                let g = Vec3::new(cam.pos.x - t.feet.x, 0.0, cam.pos.z - t.feet.z).length();
                // move29: where the body centre (feet + 1 m) sits in the view: depth along the view and
                // screen offset in half-heights (0 = centre, +-1 = frame edge vertically).
                let c = t.feet + Vec3::Y - cam.pos;
                let depth = c.dot(fwd);
                let half = (cam.fov_y_deg.to_radians() * 0.5).tan() * depth.max(0.01);
                // fix64 diag: is the body (feet + 1 m) hidden from the camera by static geometry? (wall between)
                let los64 = physics.and_then(|ph| { let o = t.feet + Vec3::Y; let d = cam.pos - o; let l = d.length(); (l > 0.05).then(|| ph.raycast_no_soft(o, d / l, l)).flatten().map(|h| h.distance) });
                if let Some(hd) = los64 { log::info!("fix64 cam diag: wall between body and camera at {hd:.2} m of {:.2} (dist {:.2} want-allowed {:.2})", (cam.pos - t.feet - Vec3::Y).length(), self.dist, allowed); }
                if let Some(c) = self.c67 { log::info!("cam67: mode {} interior {} fov {:.1} radius {:.2} look_y {:.2} x_shift {:.2} dist {:.2} allowed {:.2} pitch {:.1} | move69 feet_y {:.2} max_dy feet {:.3} cam {:.3}", ["exterior close", "sprint", "interior close", "interior sprint"][c.mode.min(3)], c.interior, c.cur.fov, c.cur.radius(), c.cur.look_y, c.cur.x_shift, self.dist, allowed, cam.pitch_deg, t.feet.y, dy[2], dy[3]); }
                dy[2] = 0.0; dy[3] = 0.0;
                log::info!("coord29 camgap {:.2} m speed {:.2} sprint {} dist {:.2} fov {:.1} | move29 depth {:.2} sx {:.2} sy {:.2} yaw {:.0} facing {:.0} lag {:.2}", g, t.speed, t.sprinting, self.dist, cam.fov_y_deg, depth, c.dot(right) / half, c.dot(right.cross(fwd)) / half, cam.yaw_deg, t.facing.to_degrees(), (pivot - target).length());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // cam132: SR1 defaults follow STILWATER_CAM132
    fn bd() -> f32 { start_dist132() }
    fn dp() -> f32 { if cam132_on() { cam132_pitch() } else { DEFAULT_PITCH } }
    fn ph() -> f32 { if cam132_on() { CAM132_LOOK_Y } else { PIVOT_HEIGHT } }

    fn target(speed: f32) -> FollowTarget {
        FollowTarget { feet: Vec3::ZERO, facing: 0.0, speed, ..Default::default() }
    }

    #[test]
    fn sits_behind_and_above_the_pivot() {
        let mut c = FollowCam::default();
        let mut cam = FlyCamera { yaw_deg: 0.0, pitch_deg: dp(), ..Default::default() };
        c.update(&mut cam, target(0.0), None, 1.0 / 60.0);
        assert!((cam.pos.z - bd() * dp().to_radians().cos()).abs() < 0.05, "{:?}", cam.pos);
        assert!(cam.pos.y > ph());
        assert_eq!(cam.fov_y_deg, FOV);
    }

    #[test]
    fn swings_behind_only_after_the_delay_while_moving() {
        let mut c = FollowCam::default();
        let mut cam = FlyCamera { yaw_deg: 45.0, pitch_deg: -30.0, ..Default::default() };
        for _ in 0..(60.0 * (RECENTER_DELAY - 0.5)) as usize {
            c.update(&mut cam, target(4.5), None, 1.0 / 60.0);
        }
        assert!((cam.yaw_deg - 45.0).abs() < 0.01);
        for _ in 0..(60 * 6) {
            c.update(&mut cam, target(4.5), None, 1.0 / 60.0);
        }
        assert!(wrap_deg(cam.yaw_deg).abs() < 20.0, "yaw {}", cam.yaw_deg);
        assert!((cam.pitch_deg - dp()).abs() < 0.01);
        // Standing still: stays.
        let mut cam2 = FlyCamera { yaw_deg: 90.0, ..Default::default() };
        let mut c2 = FollowCam::default();
        for _ in 0..600 {
            c2.update(&mut cam2, target(0.0), None, 1.0 / 60.0);
        }
        assert!((cam2.yaw_deg - 90.0).abs() < 0.01);
    }

    // move29: sprinting straight away at the retail sprint speed (10.59 m/s) must not open the gap
    // (user s29: "the player gets further away from the camera").
    #[test]
    fn sprint_away_keeps_the_player_framed() {
        let mut c = FollowCam::default();
        let mut cam = FlyCamera { yaw_deg: 0.0, pitch_deg: dp(), ..Default::default() };
        let mut feet = Vec3::ZERO;
        let away = Vec3::new(0.0, 0.0, -1.0); // facing 0 = -Z, camera yaw 0 looks the same way
        for _ in 0..240 {
            feet += away * 10.59 / 60.0;
            let t = FollowTarget { feet, facing: 0.0, speed: 10.59, sprinting: true, ..Default::default() };
            c.update(&mut cam, t, None, 1.0 / 60.0);
        }
        let gap = Vec3::new(cam.pos.x - feet.x, 0.0, cam.pos.z - feet.z).length();
        assert!((gap - bd() * dp().to_radians().cos()).abs() < 0.25, "gap {gap}");
        assert_eq!(cam.fov_y_deg, FOV);
    }

    #[test]
    fn mouse_input_resets_the_delay() {
        let mut c = FollowCam::default();
        let mut cam = FlyCamera { yaw_deg: 90.0, ..Default::default() };
        for i in 0..600 {
            if i % 60 == 0 {
                cam.rotate(1.0, 0.0);
            }
            c.update(&mut cam, target(4.5), None, 1.0 / 60.0);
        }
        assert!(c.idle < 1.1);
    }

    #[test]
    fn crouch_offset_follows_the_table() {
        let mut c = FollowCam::default();
        let mut cam = FlyCamera::default();
        let t = FollowTarget { crouched: true, ..target(0.0) };
        // Max 3.0 per second: no faster than 1/3 s to full offset.
        for _ in 0..10 {
            c.update(&mut cam, t, None, 1.0 / 60.0);
        }
        assert!(c.crouch <= 10.0 / 60.0 * CROUCH_MAX_VEL + 1e-4);
        for _ in 0..120 {
            c.update(&mut cam, t, None, 1.0 / 60.0);
        }
        assert!((c.crouch - 1.0).abs() < 0.01);
    }

    #[test]
    fn aim_blends_to_the_shoulder() {
        let mut c = FollowCam::default();
        let mut cam = FlyCamera { pitch_deg: 0.0, ..Default::default() };
        let t = FollowTarget { aiming: true, ..target(0.0) };
        for _ in 0..30 {
            c.update(&mut cam, t, None, 1.0 / 60.0);
        }
        assert!((cam.fov_y_deg - AIM_FOV).abs() < 0.01);
        assert!((cam.pos.x - AIM_RIGHT).abs() < 0.01, "{:?}", cam.pos);
        assert!((cam.pos.z - AIM_DISTANCE).abs() < 0.01);
    }

    // qa37
    #[test]
    fn ray_hits_a_parked_car_box() {
        let q = glam::Quat::from_rotation_y(0.7);
        let h = Vec3::new(1.0, 0.7, 2.3);
        let t = ray_obb(Vec3::new(0.0, 0.5, -6.0), Vec3::Z, Vec3::ZERO, glam::Quat::IDENTITY, h, 10.0).unwrap();
        assert!((t - 3.7).abs() < 1e-4);
        assert!(ray_obb(Vec3::new(3.0, 0.5, -6.0), Vec3::Z, Vec3::ZERO, q, h, 10.0).is_none());
        assert!(ray_obb(Vec3::new(0.0, 0.5, -6.0), Vec3::Z, Vec3::ZERO, glam::Quat::IDENTITY, h, 2.0).is_none());
        assert_eq!(ray_obb(Vec3::ZERO, Vec3::Z, Vec3::ZERO, q, h, 5.0), Some(0.0));
    }
}
