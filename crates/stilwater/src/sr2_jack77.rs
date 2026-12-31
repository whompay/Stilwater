// SPDX-License-Identifier: Apache-2.0
// jack77: new file (session 77, agent jack77).
//! jack77: SR2 player gets in / out of a car like retail SR2 (user s77: "I just teleport inside of the vehicle instead of
//! doing the animation, and if there's NPCs in the cars, I don't throw them out").
//! Sequence (driver side = engine +X, retail 'L' clips, anims.vpp_pc names VERIFIED present, s65 anims list):
//! 1. Approach: the player walks (normal locomotion) to the start frame of the first clip beside the driver door
//!    (max APPROACH_S77 s, then the rest is blended; GUESSED retail 'walk to door').
//! 2a. Plain enter: sr-anim Sr2CarRider (AUTO_EntrL_opn -> AUTO_EntrL_<Low|Med|Hi|Trck> -> AUTO_RideL_Close -> seated
//!     AUTO_Drv + Ster_Lft/Rgt + RV) - door swing from the rider (door01).
//! 2b. Car-jack (an NPC sits in the driver seat): AUTO_EntrL_Extct_Pull (_Hi / _Trck by size; 2.03 s) anchored with its
//!     END at the EntrL_<size> start frame (as sr2_cars Jack45, VERIFIED s45), root motion linear (GUESSED), door opens
//!     over 10..45% (GUESSED); the victim plays the paired AUTO_ExtL_Extctd_Pull (sr2_esc66 EXIT71 jacked) from the
//!     same moment. Then GetIn/Close/seated as 2a.
//! 3. Exit (F seated): AUTO_ExtL_<size> (door opens over the first 35%, left open), the player stands beside the door.
//!    Bail at > BAIL_SPEED77 m/s (GUESSED threshold): AUTO_ExtL_Fast from the seat, body leaves the car with part of the
//!    car's velocity (GUESSED), lands on the ground.
//! API (also for traffic77's ambient cars): Jack77::start(car, feet, jack) then update(car, physics, feet, dt) each
//! frame -> Prog77; pose77() is the sr2_player hook (body pose + model transform of this frame).
//! STILWATER_JACK77 default ON (veh78, s78), =0 = old teleport (sr2_missionveh65 veh65).

use glam::{Mat4, Quat, Vec3};
use sr_anim::sr2_carride::{Sr2CarClip, Sr2CarClips, Sr2CarRideState as S, Sr2CarRider, Sr2CarSize};
use sr_anim::sr2_pose::{Sr2Clip, blend_local};
use std::cell::RefCell;

/// jack77: STILWATER_JACK77 (default ON since veh78 s78; =0 old teleport).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JACK77").map_or(true, |v| v.trim() != "0")) // veh78: default ON (=0 old teleport)
}

/// enter87: STILWATER_ENTER87 (default ON, =0 old): F never grabs (retail ACTION vs GRAB), smoother enter / exit body blends.
pub(crate) fn on87() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTER87").map_or(true, |v| v.trim() != "0"))
}

/// approach walk: give up walking after this long (s) and blend the rest (GUESSED)
const APPROACH_S77: f32 = 2.5;
/// start the clip when the feet are this close to its start point (m, GUESSED)
const NEAR77: f32 = 0.35;
/// blend from the locomotion pose into the first clip frame (s, GUESSED ~ SR2_BLEND_SECS)
const BLEND77: f32 = 0.25;
/// exit at more than this speed = bail out (m/s, GUESSED)
pub(crate) const BAIL_SPEED77: f32 = 7.0;

/// Clips (SR2 rig = the player's rig: same sr2_peds::load_rig2 bone order).
pub(crate) struct Lib77 {
    pub rig: sr_anim::Rig,
    /// Low, Med, Hi, Trck
    pub sets: Vec<Sr2CarClips>,
    /// AUTO_EntrL_Extct_Pull, _Hi, _Trck
    pub pull: Vec<Option<Sr2Clip>>,
    /// AUTO_ExtL_Extctd_Pull, _Trck (victim)
    pub victim: Vec<Option<Sr2Clip>>,
    /// AUTO_ExtL_Fast (bail)
    pub bail: Option<Sr2Clip>,
    /// enterp86d: AUTO_RideR_To_Lft (passenger seat -> driver seat shuffle after a passenger-side entry)
    pub shuffle: Option<Sr2Clip>,
}
static LIB77: std::sync::OnceLock<Option<Lib77>> = std::sync::OnceLock::new();

/// Background load (first call starts it); None until loaded / no SR2 install.
pub(crate) fn lib77() -> Option<&'static Lib77> {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new().name("jack77-clips".into()).spawn(|| {
            let t0 = std::time::Instant::now();
            let lib = (|| {
                let rig = crate::sr2_peds::load_rig2()?;
                let dir = sr_formats::sr2_vpp::find_sr2_install()?;
                let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
                let mut get = |n: &str| -> Option<Vec<u8>> { let f = format!("{n}.anim_pc"); vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok()) };
                let sets: Vec<Sr2CarClips> = [Sr2CarSize::Low, Sr2CarSize::Med, Sr2CarSize::Hi, Sr2CarSize::Trck].iter().map(|s| Sr2CarClips::load(&rig, *s, &mut get)).collect();
                let mut one = |n: &str| -> Option<Sr2Clip> { let d = get(n)?; Sr2Clip::parse(n, &d, &rig).ok().filter(|k| k.anim.ticks > 0) };
                let pull = vec![one("AUTO_EntrL_Extct_Pull"), one("AUTO_EntrL_Extct_Pull_Hi"), one("AUTO_EntrL_Extct_Pull_Trck")];
                let victim = vec![one("AUTO_ExtL_Extctd_Pull"), one("AUTO_ExtL_Extctd_Pull_Trck")];
                let bail = one("AUTO_ExtL_Fast");
                let shuffle = one("AUTO_RideR_To_Lft"); // enterp86d
                if on87() { // enter87: retail per-key root curve for the get-in / get-out / jack / bail clips (was linear slide)
                    sr_anim::sr2_carride::ROOT_CURVE87.store(true, std::sync::atomic::Ordering::Relaxed);
                    let dev = |c: &Sr2Clip| { let t = c.anim.root_motion_translation; (0..=8).map(|i| { let u = i as f32 / 8.0; (sr_anim::sr2_carride::root_at87(c, u).w_axis.truncate() - t * u).length() }).fold(0.0f32, f32::max) };
                    for s in &sets { for k in [Sr2CarClip::EnterL, Sr2CarClip::EnterR, Sr2CarClip::ExitL, Sr2CarClip::ExitR] { if let Some(c) = s.get(k) { log::info!("enter87: {} {:.2} s T {:?} curve keys {} max |curve - linear| {:.2} m", c.name, c.duration(), c.anim.root_motion_translation, c.anim.motion.as_ref().map_or(0, |m| m.positions.len()), dev(c)); } } }
                    for c in pull.iter().chain(victim.iter()).chain(std::iter::once(&bail)).flatten() { log::info!("enter87: {} {:.2} s T {:?} curve keys {} max |curve - linear| {:.2} m", c.name, c.duration(), c.anim.root_motion_translation, c.anim.motion.as_ref().map_or(0, |m| m.positions.len()), dev(c)); }
                }
                if on87() && sr_anim::sr2_carride::root_rot92() { // enter92: root path (footer yaw + frame) must end at the header (R, T)
                    for c in sets.iter().flat_map(|s| [Sr2CarClip::EnterL, Sr2CarClip::EnterR, Sr2CarClip::ExitL, Sr2CarClip::ExitR].into_iter().filter_map(|k| s.get(k))).chain(pull.iter().flatten()).chain(bail.iter()) {
                        let e = sr_anim::sr2_carride::root_at87(c, 1.0);
                        let h = Mat4::from_rotation_translation(c.anim.root_motion_rotation, c.anim.root_motion_translation);
                        let s0 = sr_anim::sr2_carride::root_at87(c, 0.0).w_axis.truncate().length();
                        let mid = sr_anim::sr2_carride::root_at87(c, 0.5);
                        log::info!("enter92: {} end vs header dT {:.3} m dyaw {:.1} deg | start {:.3} | mid T {:?} yaw {:.0}", c.name, (e.w_axis - h.w_axis).truncate().length(),
                            (facing_of(&e) - facing_of(&h)).to_degrees().rem_euclid(360.0), s0, mid.w_axis.truncate(), facing_of(&mid).to_degrees());
                    }
                }
                if sr_anim::sr2_carride::root_rot92() { // enter92 diag: hand paths (rig space, no root) of the door clips -> door sync timing
                    let (Some(lh), Some(rh)) = (rig.find("L-Hand"), rig.find("R-Hand")) else { return Some(Lib77 { rig, sets, pull, victim, bail, shuffle }) };
                    for k in [Sr2CarClip::OpenL, Sr2CarClip::CloseL, Sr2CarClip::ExitL, Sr2CarClip::EnterL] {
                        if let Some(c) = sets[1].get(k) {
                            let mut line = format!("enter92: hands {} {:.2} s:", c.name, c.duration());
                            for i in 0..=10 { let u = i as f32 / 10.0; let g = sr_anim::sr2_pose::global_from_local(&rig, &c.sample_local_trs(&rig, u * c.duration() * 0.999)); let (a, b) = (g[lh].w_axis, g[rh].w_axis); line += &format!(" u{u:.1} L({:.2},{:.2},{:.2}) R({:.2},{:.2},{:.2})", a.x, a.y, a.z, b.x, b.y, b.z); }
                            log::info!("{line}");
                        }
                    }
                }
                if let Some(c) = shuffle.as_ref() { let (a, b) = pelvis86(&rig, c, 0.0, 1.0); log::info!("enterp86d: AUTO_RideR_To_Lft {:.2} s root T {:?} R {:?} pelvis {a:?} -> {b:?}", c.duration(), c.anim.root_motion_translation, c.anim.root_motion_rotation); }
                Some(Lib77 { rig, sets, pull, victim, bail, shuffle })
            })();
            match &lib {
                Some(l) => log::info!("jack77: clips loaded in {:.2} s: sets {:?} pull {:?} victim {:?} bail {:?}", t0.elapsed().as_secs_f32(),
                    l.sets.iter().map(|s| (s.size, s.found())).collect::<Vec<_>>(), l.pull.iter().map(|c| c.as_ref().map(|c| (c.duration() * 100.0).round() / 100.0)).collect::<Vec<_>>(),
                    l.victim.iter().map(|c| c.as_ref().map(|c| (c.duration() * 100.0).round() / 100.0)).collect::<Vec<_>>(), l.bail.as_ref().map(|c| (c.duration(), c.anim.root_motion_translation))),
                None => log::warn!("jack77: clips NOT loaded (no SR2 install / rig)"),
            }
            let _ = LIB77.set(lib);
        });
    });
    LIB77.get().and_then(|o| o.as_ref())
}

/// The car the player gets into this frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct JackCar {
    /// physics body world transform (engine)
    pub car_w: Mat4,
    /// driver seat point, car-local engine space (sr2_drivers::seat_of)
    pub seat: Vec3,
    /// seat height above the ground (m)
    pub seat_h: f32,
    /// pickup / truck (Trck clips)
    pub truck: bool,
    /// forward speed m/s (seated pose: reverse; exit: bail)
    pub speed: f32,
    /// rider steer -1 left .. 1 right (physics Controls.steer > 0 = left -> pass -steer)
    pub steer: f32,
    /// world velocity (bail)
    pub vel: Vec3,
    /// enterp86d: chassis box (car-local centre + half extents) for the walk round the car / door side choice
    pub half: Vec3,
    pub center: Vec3,
}
impl JackCar {
    fn seat_w(&self) -> Mat4 { self.car_w * Mat4::from_translation(self.seat) }
    /// enterp86d: passenger (front right, engine -X) seat = driver seat mirrored (GUESSED symmetric)
    fn seat_r_w(&self) -> Mat4 { self.car_w * Mat4::from_translation(Vec3::new(-self.seat.x, self.seat.y, self.seat.z)) }
    fn size(&self) -> usize { if self.truck { 3 } else { match Sr2CarSize::for_seat_height(self.seat_h) { Sr2CarSize::Low => 0, Sr2CarSize::Hi => 2, _ => 1 } } }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Phase77 { Approach, Pull, Ride, Bail, Done, /** enterp86d: passenger seat -> driver seat */ Shuffle }

/// What the caller applies this frame.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Prog77 {
    /// walker feet (engine) + player facing (0 = -Z) this frame
    pub feet: Vec3,
    pub facing: f32,
    /// Approach: walk input direction (normal locomotion); None = the clip places the body (teleport walker to feet)
    pub walk: Option<Vec3>,
    /// driver door opening 0..1
    pub door01: f32,
    /// enterp86d: passenger (front right) door opening 0..1
    pub door_r01: f32,
    /// the clip sequence just started this frame (riders get out now)
    pub began: bool,
    /// the jack pull just started this frame (victim clip starts now)
    pub pull_started: bool,
    /// seated (drive controls on, drive camera)
    pub seated: bool,
    /// the get-out finished: player on foot at feet / facing
    pub out: bool,
}

pub(crate) struct Jack77 {
    pub phase: Phase77,
    jack: bool,
    t: f32,
    size: usize,
    rider: Sr2CarRider,
    /// start frame of the first clip (seat-local SR2 space, unmirrored)
    start: Mat4,
    /// pull: p0 (seat-local SR2 space)
    p0: Mat4,
    fit_y: Option<f32>,
    /// bail: world origin frame (seat at bail time) + its velocity
    bail_o: Mat4,
    bail_v: Vec3,
    /// pose of this frame for the sr2_player hook + blend-in progress
    blend: f32,
    door: f32,
    pub exiting: bool,
    began_sent: bool,
    log_state: Option<S>,
    /// veh78: exit from a car on its side / roof: upright (yaw-only) seat frame on the ground, fixed at exit time
    up78: Option<Mat4>,
    /// veh78: end root of the get-out clip (seat-local, mirrored) for the ground fit
    end78: Option<Mat4>,
    /// enterp86d: entering by the passenger door (then shuffle over), walk-round side (+1 front / -1 back of the car),
    /// walker transform when the clip took over + blend (progress, seconds), last walk dir, approach progress watchdog
    right: bool,
    zs: Option<f32>,
    from: Option<Mat4>,
    from_w: f32,
    from_s: f32,
    last_dir: Vec3,
    best_d: f32,
    best_t: f32,
    chk86: Vec3,
}

/// enterp86d: STILWATER_ENTERP86 (default ON, =0 old): nearest / free door (passenger side + retail AUTO_RideR_To_Lft shuffle),
/// walk round the car body to the door, no pop when the clip takes over, drive camera orbits in (no swing through the car).
pub(crate) fn on86() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTERP86").map_or(true, |v| v.trim() != "0"))
}
/// enterp86d: pelvis position (rig space, root excluded) of clip `c` at phase a and b
fn pelvis86(rig: &sr_anim::Rig, c: &Sr2Clip, a: f32, b: f32) -> (Vec3, Vec3) {
    let at = |u: f32| { let g = sr_anim::sr2_pose::global_from_local(rig, &c.sample_local_trs(rig, u * c.duration() * 0.999)); rig.find("Pelvis").and_then(|i| g.get(i)).map_or(Vec3::ZERO, |m| m.w_axis.truncate()) };
    (at(a), at(b))
}
/// enterp86d: does the 2D segment a-b pass through the box |x| < e.x, |y| < e.y?
fn seg_hits86(a: glam::Vec2, b: glam::Vec2, e: glam::Vec2) -> bool {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for i in 0..2 {
        if d[i].abs() < 1e-6 { if a[i].abs() >= e[i] { return false; } continue; }
        let (mut u0, mut u1) = ((-e[i] - a[i]) / d[i], (e[i] - a[i]) / d[i]);
        if u0 > u1 { std::mem::swap(&mut u0, &mut u1); }
        t0 = t0.max(u0); t1 = t1.min(u1);
        if t0 > t1 { return false; }
    }
    true
}
/// enterp86d: blend two rigid transforms (translation lerp, rotation slerp)
fn mix86(a: Mat4, b: Mat4, w: f32) -> Mat4 {
    let (_, qa, ta) = a.to_scale_rotation_translation();
    let (_, qb, tb) = b.to_scale_rotation_translation();
    Mat4::from_rotation_translation(qa.slerp(qb, w), ta.lerp(tb, w))
}

thread_local! { static POSE77: RefCell<Option<(Vec<(Quat, Vec3)>, Mat4, f32)>> = const { RefCell::new(None) }; }
thread_local! {
    /// enter87: last drawn clip pose (local, model) + blend-out start after the get-out / bail ends
    static LAST87: RefCell<Option<(Vec<(Quat, Vec3)>, Mat4)>> = const { RefCell::new(None) };
    static OUT87: RefCell<Option<(Vec<(Quat, Vec3)>, Mat4, std::time::Instant)>> = const { RefCell::new(None) };
}
/// enter87 QA: STILWATER_ENTER87_QAKIND=suv,truck (comma list of kind-name substrings) limits the traffic77 QA 'near'/'park' pick.
pub(crate) fn qa_kind87(name: &str) -> bool {
    static K: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let k = K.get_or_init(|| std::env::var("STILWATER_ENTER87_QAKIND").unwrap_or_default().split(',').map(|x| x.trim().to_ascii_lowercase()).filter(|x| !x.is_empty()).collect());
    k.is_empty() || k.iter().any(|x| name.to_ascii_lowercase().contains(x.as_str()))
}
/// enter87: blend from the last get-out frame to the on-foot pose over this long (s, GUESSED ~ retail state blend)
const OUT_BLEND87: f32 = 0.3;
/// enter87: the get-out ended this frame: the on-foot body blends out of its last frame (was: one-frame snap + feet pop).
fn begin_out87() {
    if !on87() { return; }
    if let Some((l, m)) = LAST87.with(|x| x.borrow_mut().take()) { OUT87.with(|o| *o.borrow_mut() = Some((l, m, std::time::Instant::now()))); }
}

/// sr2_player hook: replaces the player's local pose + model transform while a sequence runs (blend in from `loco`).
/// enter87: `cur` = the on-foot model transform this frame (blend-out after the get-out).
pub(crate) fn pose77(loco: &[(Quat, Vec3)], cur: Mat4) -> Option<(Vec<(Quat, Vec3)>, Mat4)> {
    if !on() { return None; }
    let Some((l, m, w)) = POSE77.with(|p| p.borrow_mut().take()) else {
        // enter87: blend out of the last clip frame
        let o = OUT87.with(|o| o.borrow().as_ref().map(|(l, m, t)| (l.clone(), *m, t.elapsed().as_secs_f32())))?;
        let w = (o.2 / OUT_BLEND87).min(1.0);
        if o.2 < 0.02 { log::info!("enter87: blend-out start: clip model y {:.3} -> on-foot y {:.3} (dxz {:.2} m)", o.1.w_axis.y, cur.w_axis.y, (o.1.w_axis.truncate() - cur.w_axis.truncate()).with_y(0.0).length()); }
        if w >= 1.0 || o.0.len() != loco.len() { OUT87.with(|x| *x.borrow_mut() = None); return None; }
        let w = smooth(w);
        return Some((blend_local(&o.0, loco, w), mix86(o.1, cur, w)));
    };
    OUT87.with(|x| *x.borrow_mut() = None);
    let r = if w < 1.0 && loco.len() == l.len() { (blend_local(loco, &l, w * w * (3.0 - 2.0 * w)), m) } else { (l, m) };
    if on87() { LAST87.with(|x| *x.borrow_mut() = Some((r.0.clone(), r.1))); }
    Some(r)
}

fn mirror(m: Mat4) -> Mat4 { Sr2CarRider::mirror_root_x(m) }
/// player facing (0 = -Z) of a model matrix (model +Z = forward, sr2_player transform rot_y(facing + PI))
pub(crate) fn facing_of(m: &Mat4) -> f32 { let f = m.z_axis.truncate(); f.x.atan2(f.z) - std::f32::consts::PI }
fn ground(physics: &sr_physics::PhysicsWorld, p: Vec3) -> Option<f32> { physics.raycast_static(p + Vec3::Y * 1.2, Vec3::NEG_Y, 3.5).map(|h| h.point.y) }
/// veh78: STILWATER_VEH78 (=0 old): upright exit from tipped cars, get-out ground fit.
pub(crate) fn on78() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VEH78").map_or(true, |v| v.trim() != "0"))
}
fn smooth(x: f32) -> f32 { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) }

impl Jack77 {
    /// Start getting in (`jack` = an NPC sits in the driver seat: pull him out). None = clips not loaded (caller: old path).
    pub(crate) fn start(car: &JackCar, jack: bool, feet: Vec3, physics: &sr_physics::PhysicsWorld) -> Option<Jack77> {
        let lib = lib77()?;
        let size = car.size();
        let set = &lib.sets[size];
        let pull = lib.pull[match size { 3 => 2, 2 => 1, _ => 0 }].as_ref();
        let jack = jack && pull.is_some();
        // enterp86d: retail SR2 gets in by the nearer front door; from the passenger door the player slides over
        // (AUTO_EntrR_* + AUTO_RideR_Close + AUTO_RideR_To_Lft). Jacks always go to the driver door (walk round). A door with a wall /
        // car in its way is not used (the other one is). Door blocked test GUESSED (ray at hip height + other cars near the door).
        let right = on86() && !jack && lib.shuffle.is_some() && set.get(Sr2CarClip::EnterR).is_some() && {
            let lf = car.car_w.inverse().transform_point3(feet);
            let door_pt = |sx: f32| car.car_w.transform_point3(Vec3::new(sx * (car.seat.x.abs() + 1.2), car.seat.y, car.seat.z));
            let blocked = |sx: f32| {
                let o = car.car_w.transform_point3(Vec3::new(sx * car.seat.x.abs(), car.seat.y + 0.3, car.seat.z));
                let t = door_pt(sx) + Vec3::Y * 0.3;
                let v = t - o;
                physics.raycast_static(o, v.normalize_or_zero(), v.length()).is_some()
                    || physics.vehicle_ids().filter_map(|id| physics.vehicle(id)).any(|x| { let q = x.sim.position; (q - car.car_w.w_axis.truncate()).length() > 0.5 && Vec3::new(q.x - t.x, 0.0, q.z - t.z).length() < 1.3 })
            };
            let (bl, br) = (blocked(1.0), blocked(-1.0));
            let r = if bl != br { br == false } else { lf.x < 0.0 };
            log::info!("enterp86d: door choice feet local x {:.2} blocked driver {bl} passenger {br} -> {}", lf.x, if r { "PASSENGER door (shuffle over)" } else { "driver door" });
            r
        };
        let mut rider = Sr2CarRider::enter(right);
        if (0.25..1.5).contains(&car.seat_h) { rider.seat_height = Some(car.seat_h); }
        let enter = set.get(if right { Sr2CarClip::EnterR } else { Sr2CarClip::EnterL })?;
        let (erm, erq) = (enter.anim.root_motion_translation, enter.anim.root_motion_rotation);
        let e0 = Mat4::from_rotation_translation(erq, erm).inverse();
        let p0 = match pull { Some(c) if jack => e0 * Mat4::from_rotation_translation(c.anim.root_motion_rotation, c.anim.root_motion_translation).inverse(), _ => e0 };
        let start = if jack { p0 } else { e0 };
        log::info!("jack77: START {} size {} (seat h {:.2}, set {:?} {}/14) speed {:.1}", if jack { "JACK (pull the driver out)" } else { "enter" }, size, car.seat_h, set.size, set.found(), car.speed);
        Some(Jack77 { phase: Phase77::Approach, jack, t: 0.0, size, rider, start, p0, fit_y: None, bail_o: Mat4::IDENTITY, bail_v: Vec3::ZERO, blend: 0.0, door: 0.0, exiting: false, began_sent: false, log_state: None, up78: None, end78: None, right, zs: None, from: None, from_w: 1.0, from_s: BLEND77, last_dir: Vec3::ZERO, best_d: f32::MAX, best_t: 0.0, chk86: feet })
    }

    /// enterp86d: next point to walk to on the way to the door `tgt`: straight when the line is clear of the chassis box (+0.35 m),
    /// else round the nearer end of the car (corner 0.75 m off the box). (point, true = still a corner to pass)
    fn route86(&mut self, car: &JackCar, feet: Vec3, tgt: Vec3) -> (Vec3, bool) {
        use glam::Vec2;
        let inv = car.car_w.inverse();
        let l = |p: Vec3| { let q = inv.transform_point3(p) - car.center; Vec2::new(q.x, q.z) };
        let (f, t) = (l(feet), l(tgt));
        let e = Vec2::new(car.half.x + 0.35, car.half.z + 0.35);
        if !seg_hits86(f, t, e) { return (tgt, false); }
        let c = Vec2::new(car.half.x + 0.75, car.half.z + 0.75);
        let sx = |x: f32| if x >= 0.0 { 1.0 } else { -1.0 };
        let path = |zs: f32| -> Vec<Vec2> {
            let mut v = Vec::new();
            if f.x.abs() >= e.x && sx(f.x) != sx(t.x) { v.push(Vec2::new(sx(f.x) * c.x, zs * c.y)); }
            v.push(Vec2::new(sx(t.x) * c.x, zs * c.y));
            v
        };
        let len = |v: &[Vec2]| { let mut a = f; let mut s = 0.0; for p in v { s += a.distance(*p); a = *p; } s + a.distance(t) };
        let zs = *self.zs.get_or_insert_with(|| if len(&path(1.0)) <= len(&path(-1.0)) { 1.0 } else { -1.0 });
        let v = path(zs);
        // first corner the walker can not yet see the door past
        let mut way = v[v.len() - 1];
        for (i, p) in v.iter().enumerate() {
            let rest = if i + 1 < v.len() { v[i + 1] } else { t };
            if seg_hits86(f, rest, e) { way = *p; break; }
        }
        let w = car.car_w.transform_point3(Vec3::new(way.x + car.center.x, inv.transform_point3(feet).y, way.y + car.center.z));
        (Vec3::new(w.x, feet.y, w.z), true)
    }

    pub(crate) fn seated(&self) -> bool { self.phase == Phase77::Ride && self.rider.state == S::Seated && !self.right }
    pub(crate) fn jacking(&self) -> bool { self.jack }

    /// F while seated: get out (bail when fast). false = not now (still getting in).
    pub(crate) fn exit(&mut self, car: &JackCar) -> bool {
        if !self.seated() { return false; }
        self.exiting = true;
        // veh78: car tipped over (> ~55 deg): get out of an upright seat frame (set in update_clip with the ground)
        if car.car_w.y_axis.y < 0.57 { self.up78 = Some(Mat4::NAN); log::info!("veh78: exit from a tipped car (up.y {:.2}) -> upright exit frame", car.car_w.y_axis.y); }
        let bail = car.speed.abs() > BAIL_SPEED77 && lib77().is_some_and(|l| l.bail.is_some());
        if bail {
            // GUESSED: the body leaves the seat frame (yaw only) with half the car's velocity, decaying
            let f = car.car_w.z_axis.truncate();
            let yaw = f.x.atan2(f.z);
            self.bail_o = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), car.seat_w().w_axis.truncate());
            self.bail_v = Vec3::new(car.vel.x, 0.0, car.vel.z) * 0.5;
            self.phase = Phase77::Bail;
            self.t = 0.0;
            log::info!("jack77: BAIL at {:.1} m/s (AUTO_ExtL_Fast)", car.speed);
        } else {
            self.rider.exit();
            log::info!("jack77: get out (AUTO_ExtL_{}) speed {:.1} up.y {:.2}", ["Low", "Med", "Hi", "Med"][self.size], car.speed, car.car_w.y_axis.y);
        }
        true
    }

    /// Per frame. `feet` / `facing` = the walker now (approach), `physics` for ground fits.
    pub(crate) fn update(&mut self, car: &JackCar, physics: &sr_physics::PhysicsWorld, feet: Vec3, facing: f32, dt: f32) -> Prog77 {
        QA91.with(|q| q.set(Some((car.car_w, car.seat)))); // enter91 QA eye
        let mut p = Prog77 { feet, facing, ..Default::default() };
        let Some(lib) = lib77() else { self.phase = Phase77::Done; p.out = true; return p };
        let set = &lib.sets[self.size];
        let seat_w = car.seat_w();
        self.t += dt;
        let set_pose = |l: Vec<(Quat, Vec3)>, m: Mat4, w: f32| POSE77.with(|x| *x.borrow_mut() = Some((l, m, w)));
        match self.phase {
            Phase77::Approach => {
                let mut m = if self.right { car.seat_r_w() } else { seat_w } * mirror(self.start);
                if let Some(g) = ground(physics, m.w_axis.truncate()) { m.w_axis.y = g; }
                let tgt = m.w_axis.truncate();
                let d = Vec3::new(tgt.x - feet.x, 0.0, tgt.z - feet.z);
                // enterp86d: walk round the car body (old: straight at the door = pushed into the car for 2.5 s, then popped
                // through it, job 10901 b_22..b_42); give up only when no progress for 1 s (or 6 s total)
                let (walk_to, way) = if on86() { self.route86(car, feet, tgt) } else { (tgt, false) };
                let dw = Vec3::new(walk_to.x - feet.x, 0.0, walk_to.z - feet.z);
                let dl = d.length();
                if on86() { if self.best_d == f32::MAX || Vec3::new(feet.x - self.chk86.x, 0.0, feet.z - self.chk86.z).length() > 0.3 { self.best_d = dl; self.chk86 = feet; self.best_t = self.t; } } // walker still moving
                let stuck = on86() && self.t - self.best_t > 1.0;
                let limit = if on86() { 6.0 } else { APPROACH_S77 };
                if (dl > NEAR77 || way) && self.t < limit && !stuck {
                    p.walk = Some(dw.normalize_or_zero());
                    self.last_dir = dw.normalize_or_zero();
                    if (self.t % 0.25) < dt { log::info!("enterp86d: approach t {:.2} feet {feet:?} door {tgt:?} dist {:.2}", self.t, d.length()); } // enterp86d diag
                    return p;
                }
                log::info!("jack77: at the door after {:.2} s ({:.2} m off{}) -> {}", self.t, d.length(), if stuck { ", NO PROGRESS 1 s" } else { "" }, if self.jack { "pull" } else { "open door" });
                if on86() {
                    // enterp86d: the clip takes over from where the walker is (blend the body over, ~2 m/s, no pop)
                    let dir = if self.last_dir.length_squared() > 0.5 { self.last_dir } else { d.normalize_or(m.z_axis.truncate()) };
                    self.from = Some(Mat4::from_rotation_translation(Quat::from_rotation_y(dir.x.atan2(dir.z)), feet));
                    self.from_w = 0.0;
                    self.from_s = (dl / 2.0).max(BLEND77);
                }
                self.phase = if self.jack { Phase77::Pull } else { Phase77::Ride };
                if self.jack { p.pull_started = true; }
                p.began = true;
                self.t = 0.0;
                self.blend = 0.0;
                return self.update_clip(car, physics, lib, set, seat_w, p, 0.0, &set_pose);
            }
            _ => {}
        }
        self.update_clip(car, physics, lib, set, seat_w, p, dt, &set_pose)
    }

    #[allow(clippy::too_many_arguments)]
    fn update_clip(&mut self, car: &JackCar, physics: &sr_physics::PhysicsWorld, lib: &Lib77, set: &Sr2CarClips, seat_w: Mat4, mut p: Prog77, dt: f32, set_pose: &dyn Fn(Vec<(Quat, Vec3)>, Mat4, f32)) -> Prog77 {
        self.blend = (self.blend + dt / BLEND77).min(1.0);
        let rig = &lib.rig;
        let seat_w = if self.right { car.seat_r_w() } else { seat_w }; // enterp86d: passenger-side entry
        let from86 = self.from.filter(|_| self.from_w < 1.0);
        if from86.is_some() { self.from_w = (self.from_w + dt / self.from_s.max(0.05)).min(1.0); }
        let fw = smooth(self.from_w);
        // veh78: upright exit frame for a tipped car (yaw from the car's forward, or its side axis when the nose points up/down)
        let seat_w = if self.exiting && on78() { match self.up78 {
            Some(u) if !u.is_nan() => u,
            Some(_) => {
                let f = car.car_w.z_axis.truncate();
                let f = if Vec3::new(f.x, 0.0, f.z).length() > 0.3 { f } else { car.car_w.y_axis.truncate().cross(car.car_w.x_axis.truncate()) };
                let yaw = f.x.atan2(f.z);
                let mut sp = seat_w.w_axis.truncate();
                if let Some(g) = ground(physics, sp) { sp.y = g + car.seat_h; }
                let u = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), sp);
                self.up78 = Some(u);
                if self.phase == Phase77::Bail { self.bail_o = u; }
                u
            }
            None => seat_w,
        } } else { seat_w };
        match self.phase {
            Phase77::Pull => {
                let c = lib.pull[match self.size { 3 => 2, 2 => 1, _ => 0 }].as_ref().expect("pull clip");
                let u = (self.t / c.duration().max(0.05)).clamp(0.0, 1.0);
                let f = self.p0 * if on87() { sr_anim::sr2_carride::root_at87(c, u) } else { Mat4::from_rotation_translation(Quat::IDENTITY.slerp(c.anim.root_motion_rotation, u), c.anim.root_motion_translation * u) }; // enter87: retail root curve
                let mut m = seat_w * mirror(f);
                if let Some(g) = ground(physics, m.w_axis.truncate()) {
                    let y = match self.fit_y { Some(y) => y + (g - y) * (1.0 - (-15.0 * dt).exp()), None => g };
                    self.fit_y = Some(y);
                    m.w_axis.y = y;
                }
                self.door = smooth((u - 0.10) / 0.35);
                p.door01 = self.door;
                if let Some(f) = from86 { m = mix86(f, m, fw); } // enterp86d
                set_pose(c.sample_local_trs(rig, u * c.duration() * 0.999), m, self.blend);
                p.feet = m.w_axis.truncate();
                p.facing = facing_of(&m);
                if u >= 1.0 {
                    // pull ends in the EntrL_<size> start pose: continue with the get-in (door already open)
                    self.rider.state = S::GetIn;
                    self.rider.phase = 0.0;
                    self.phase = Phase77::Ride;
                    self.t = 0.0;
                    log::info!("jack77: pull done -> get in");
                }
            }
            Phase77::Ride => {
                let r = self.rider.update(set, rig, car.steer, car.speed, dt);
                let mut m = seat_w * mirror(r.root);
                // veh78: get-out feet follow the real ground (the clip lands on the car's ground plane = seat - seat_h)
                if self.exiting && on78() && r.state == S::GetOut {
                    if self.end78.is_none() {
                        // where the clip ends (clone the rider, run it to the end): its root vs the ground there (car tilt / slope)
                        let mut c = self.rider.clone();
                        let e = c.update(set, rig, car.steer, car.speed, 30.0);
                        self.end78 = Some(mirror(e.root));
                    }
                    let end = seat_w * self.end78.unwrap_or(Mat4::IDENTITY);
                    if let Some(g) = ground(physics, end.w_axis.truncate()) {
                        let d = (g - end.w_axis.y).clamp(-1.5, 1.5);
                        m.w_axis.y += d * smooth(self.rider.phase);
                        if self.log_state == Some(S::GetOut) && self.rider.phase >= 1.0 { log::info!("veh78: get-out ground fit {d:+.2} m"); }
                    }
                }
                if let Some(f) = from86 && !self.exiting { m = mix86(f, m, fw); } // enterp86d: no pop when the clip takes over
                if self.log_state != Some(r.state) { log::info!("jack77: rider state {:?} (door {:.2}) body at {:?}{}", r.state, r.door01, m.w_axis.truncate(), if self.right { " PASSENGER side" } else { "" }); self.log_state = Some(r.state); }
                p.door01 = if self.exiting { r.door01 } else { r.door01.max(if matches!(r.state, S::GetIn) { 1.0 } else { 0.0 }) };
                if self.right { p.door_r01 = p.door01; p.door01 = 0.0; } // enterp86d: the passenger door swings
                if self.right && r.state == S::Seated && lib.shuffle.is_some() {
                    // enterp86d: retail AUTO_RideR_To_Lft - slide over to the driver seat
                    self.phase = Phase77::Shuffle;
                    self.t = 0.0;
                    log::info!("enterp86d: passenger seat reached -> shuffle over (AUTO_RideR_To_Lft)");
                }
                p.feet = if r.state == S::Seated { seat_w.w_axis.truncate() } else { m.w_axis.truncate() };
                p.facing = facing_of(&m);
                p.seated = r.state == S::Seated;
                if r.state == S::Out {
                    let mut f = m.w_axis.truncate();
                    if let Some(g) = ground(physics, f) { f.y = g + 0.05; }
                    p.feet = f;
                    p.out = true;
                    p.door01 = 1.0;
                    self.phase = Phase77::Done;
                    begin_out87(); // enter87
                    log::info!("jack77: OUT at {f:?} facing {:.0}", p.facing.to_degrees());
                } else {
                    set_pose(r.local, m, self.blend);
                }
            }
            Phase77::Shuffle => {
                // enterp86d: pelvis follows the clip's own sideways timing; the root carries it from the passenger seat to the
                // driver seat (retail seat spacing vs clip spacing may differ: scaled, GUESSED), then AUTO_Drv takes over
                let c = lib.shuffle.as_ref().expect("shuffle clip");
                let u = (self.t / c.duration().max(0.05)).clamp(0.0, 1.0);
                let (p0, pu) = pelvis86(rig, c, 0.0, u);
                let (_, p1) = pelvis86(rig, c, 0.0, 1.0);
                let rm = c.anim.root_motion_translation;
                let cx = |pu: Vec3, u: f32| pu.x - p0.x + rm.x * u;
                let total = cx(p1, 1.0);
                let s01 = if total.abs() > 0.1 { (cx(pu, u) / total).clamp(0.0, 1.0) } else { smooth(u) };
                // engine space: driver seat is +2 sx from the passenger seat; the clip's own pelvis x motion shows mirrored (-x)
                let off = Vec3::new(s01 * 2.0 * car.seat.x.abs() + (pu.x - p0.x), 0.0, 0.0);
                let m = seat_w * Mat4::from_translation(off) * mirror(Mat4::from_quat(Quat::IDENTITY.slerp(c.anim.root_motion_rotation, u)));
                set_pose(c.sample_local_trs(rig, u * c.duration() * 0.999), m, self.blend);
                p.feet = m.w_axis.truncate();
                p.facing = facing_of(&m);
                if u >= 1.0 {
                    self.right = false;
                    self.rider = Sr2CarRider::seated(false);
                    if (0.25..1.5).contains(&car.seat_h) { self.rider.seat_height = Some(car.seat_h); }
                    self.phase = Phase77::Ride;
                    self.log_state = None;
                    log::info!("enterp86d: shuffle done -> driver seat (pelvis clip dx {:.2}, seat spacing {:.2})", total, 2.0 * car.seat.x.abs());
                }
            }
            Phase77::Bail => {
                let c = lib.bail.as_ref().expect("bail clip");
                let u = (self.t / c.duration().max(0.05)).clamp(0.0, 1.0);
                self.bail_o.w_axis += (self.bail_v * dt).extend(0.0);
                self.bail_v *= (-3.0 * dt).exp();
                let t = c.anim.root_motion_translation;
                let root = if on87() { sr_anim::sr2_carride::root_at87(c, u) } else { Mat4::from_rotation_translation(Quat::IDENTITY.slerp(c.anim.root_motion_rotation, u), t * u) }; // enter87: retail root curve
                let _ = t;
                let mut m = self.bail_o * mirror(root);
                if let Some(g) = ground(physics, m.w_axis.truncate()) { m.w_axis.y = m.w_axis.y.max(g); }
                set_pose(c.sample_local_trs(rig, u * c.duration() * 0.999), m, 1.0);
                p.feet = m.w_axis.truncate();
                p.facing = facing_of(&m);
                p.door01 = smooth(u / 0.3);
                if u >= 1.0 {
                    if let Some(g) = ground(physics, p.feet) { p.feet.y = g + 0.05; }
                    p.out = true;
                    self.phase = Phase77::Done;
                    begin_out87(); // enter87
                    log::info!("jack77: bail OUT at {:?}", p.feet);
                }
            }
            _ => { p.out = true; }
        }
        p
    }
}

/// Victim clip for a jacked driver (traffic77 / esc66): AUTO_ExtL_Extctd_Pull (_Trck for trucks).
pub(crate) fn victim_clip77(truck: bool) -> Option<Sr2Clip> {
    let l = lib77()?;
    if truck { l.victim[1].clone().or_else(|| l.victim[0].clone()) } else { l.victim[0].clone() }
}

thread_local! { static QA91: std::cell::Cell<Option<(Mat4, Vec3)>> = const { std::cell::Cell::new(None) }; }
/// enter91 QA only: STILWATER_ENTER91_QA_EYE="x y z" = camera at car-local (x y z) of the car of the last jack77 sequence (engine
/// car-local: +X = driver side), looking at the driver seat (+-x mirrored to the eye's side). Unset = nothing.
pub(crate) fn qa_eye91() -> Option<(Vec3, Vec3)> {
    static SPEC: std::sync::OnceLock<Option<Vec3>> = std::sync::OnceLock::new();
    let e = (*SPEC.get_or_init(|| { let v: Vec<f32> = std::env::var("STILWATER_ENTER91_QA_EYE").ok()?.split_whitespace().filter_map(|x| x.parse().ok()).collect(); (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2])) }))?;
    let (w, seat) = QA91.with(|q| q.get())?;
    let s = Vec3::new(seat.x.abs() * e.x.signum(), seat.y, seat.z);
    Some((w.transform_point3(e), w.transform_point3(s)))
}
