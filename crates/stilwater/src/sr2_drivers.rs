// SPDX-License-Identifier: Apache-2.0
//! sr2anim44: SR2 NPC drivers in SR2 traffic cars. Real SR2 character bodies (sr2peds
//! `load_one_body`: cmesh + one outfit + colours + textures) seated with the retail SR2 car clips
//! (sr-anim `sr2_carride`: AUTO_Drv + AUTO_Drv_Ster_Lft/Rgt + AUTO_Drv_RV, anim_auto.xtbl set) at
//! the car's `driver` locator (engine space, already X-mirrored by sr2_cars) ->
//! model = car_world * T(seat) * mirror_root_x(root), palette mirror_x = true.
//! `eject(id, car_world)` = the NPC gets out (AUTO_ExtL_<size>) when the player takes the car.
//! STILWATER_SR2DRIVERS44=1 = on (opt-in); STILWATER_SR2DRIVERS44_CHARS="a,b,.." = bodies;
//! STILWATER_SR2DRIVERS44_SEAT="x y z" = extra seat offset (car space, m).

use glam::{Mat4, Vec3};
use sr_anim::sr2_carride::{Sr2CarClips, Sr2CarRideState, Sr2CarRider, Sr2CarSize};
use sr_render::{EntityInstance, GpuModel, Renderer};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, channel};

const MAX_DRIVERS: usize = 12;
const RADIUS: f32 = 55.0;
/// Seconds an ejected driver stands after the exit clip before running off (GUESSED).
const STAND_SECS: f32 = 0.5;
/// Seconds an ejected driver runs away before he is dropped (GUESSED; peds hand-off not wired).
const FLEE_SECS: f32 = 7.0;
/// Car velocity carried by the exiting driver decays at this rate (1/s, GUESSED).
const VEL_DECAY: f32 = 6.0;
const SIZES: [Sr2CarSize; 4] = [Sr2CarSize::Low, Sr2CarSize::Med, Sr2CarSize::Hi, Sr2CarSize::Trck];

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_SR2DRIVERS44").is_ok_and(|v| v.trim() == "0")) // drivers47: DEFAULT ON (qa47 GREEN 12:53Z, A/B qa19_5410/5411: no FPS cost); =0 = SR1 drivers
}

fn env_seat() -> Vec3 {
    static V: std::sync::OnceLock<Vec3> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        std::env::var("STILWATER_SR2DRIVERS44_SEAT").ok().and_then(|s| {
            let v: Vec<f32> = s.split_whitespace().filter_map(|x| x.parse().ok()).collect();
            (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
        }).unwrap_or(Vec3::ZERO)
    })
}

/// sr2anim45: seconds the pulled-out driver sits on the ground before the get-up (GUESSED).
const JACK_SIT_SECS: f32 = 0.25;

/// sr2anim45: run-off direction = horizontally away from the player (`focus`); player on top of
/// him -> away from the car's centre line (car `m` x axis); last resort back along the road.
fn flee_dir(feet: Vec3, player: Vec3, car: Mat4) -> Vec3 {
    let away = Vec3::new(feet.x - player.x, 0.0, feet.z - player.z);
    if away.length() > 0.3 { return away.normalize(); }
    let c = car.w_axis.truncate();
    let side = Vec3::new(feet.x - c.x, 0.0, feet.z - c.z);
    if side.length() > 0.3 { return side.normalize(); }
    -Vec3::new(car.z_axis.x, 0.0, car.z_axis.z).normalize_or(Vec3::Z)
}

/// entern86d: STILWATER_ENTERN86=0 = old run-off (straight line through cars/walls, no ground, dropped after 7 s in view).
pub(crate) fn on86() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTERN86").map_or(true, |v| v.trim() != "0"))
}
/// entern86d: body radius for car boxes (m, GUESSED)
const R86: f32 = 0.45;
/// entern86d: penetration of `p` into a car chassis box widened by `r` -> push-out vector (xz), None = clear.
pub(crate) fn car_push86(ph: &sr_physics::PhysicsWorld, p: Vec3, r: f32) -> Option<Vec3> { // car138: pub(crate) for SOLID138
    let mut best: Option<Vec3> = None;
    for id in ph.vehicle_ids() {
        let Some(x) = ph.vehicle(id) else { continue };
        let c = x.sim.position + x.sim.rotation * x.chassis.center;
        if (c - p).length_squared() > 64.0 { continue; }
        let l = x.sim.rotation.inverse() * (p - c);
        let h = x.chassis.half;
        if l.y.abs() > h.y + 1.2 { continue; }
        let (dx, dz) = (h.x + r - l.x.abs(), h.z + r - l.z.abs());
        if dx <= 0.0 || dz <= 0.0 { continue; }
        let lp = if dx < dz { Vec3::new(dx * l.x.signum(), 0.0, 0.0) } else { Vec3::new(0.0, 0.0, dz * l.z.signum()) };
        let w = x.sim.rotation * lp;
        let w = Vec3::new(w.x, 0.0, w.z);
        if best.is_none_or(|b| w.length_squared() > b.length_squared()) { best = Some(w); }
    }
    best
}
/// coord139 RAG139 (#201): like car_push86 but also returns the car's world velocity (push out, car velocity).
pub(crate) fn car_push139v(ph: &sr_physics::PhysicsWorld, p: Vec3, r: f32) -> Option<(Vec3, Vec3)> {
    let mut best: Option<(Vec3, Vec3)> = None;
    for id in ph.vehicle_ids() {
        let Some(x) = ph.vehicle(id) else { continue };
        let c = x.sim.position + x.sim.rotation * x.chassis.center;
        if (c - p).length_squared() > 64.0 { continue; }
        let l = x.sim.rotation.inverse() * (p - c);
        let h = x.chassis.half;
        if l.y.abs() > h.y + 1.2 { continue; }
        let (dx, dz) = (h.x + r - l.x.abs(), h.z + r - l.z.abs());
        if dx <= 0.0 || dz <= 0.0 { continue; }
        let lp = if dx < dz { Vec3::new(dx * l.x.signum(), 0.0, 0.0) } else { Vec3::new(0.0, 0.0, dz * l.z.signum()) };
        let w = x.sim.rotation * lp;
        let w = Vec3::new(w.x, 0.0, w.z);
        if best.is_none_or(|b| w.length_squared() > b.0.length_squared()) { best = Some((w, x.sim.velocity)); }
    }
    best
}
/// entern86d: is the way `dir` from `p` blocked within ~1.8 m (car box or static wall at hip/chest height)?
pub(crate) fn blocked86(ph: &sr_physics::PhysicsWorld, p: Vec3, dir: Vec3) -> bool { // car138: pub(crate)
    if [0.8f32, 1.6].iter().any(|d| car_push86(ph, p + dir * *d, R86).is_some()) { return true; }
    [0.5f32, 1.1].iter().any(|y| ph.raycast_static(p + Vec3::Y * *y, dir, 1.8).is_some_and(|h| h.normal.y.abs() < 0.6))
}
fn yaw_rot86(v: Vec3, a: f32) -> Vec3 { glam::Quat::from_rotation_y(a) * v }

fn size_idx(s: Sr2CarSize) -> usize {
    SIZES.iter().position(|&x| x == s).unwrap_or(1)
}

/// Driver seat of an SR2 car: (`driver` locator in car space, seat height above the ground =
/// seat y - (lowest wheel centre - its radius)). None = no locator.
pub(crate) fn seat_of(car: &sr_vehicle::Car) -> Option<(Vec3, f32)> {
    let p = Vec3::from(car.locator("driver")?.position) + env_seat();
    let ground = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    let ground = if ground == f32::MAX { car.bbox_min.y } else { ground };
    Some((p, (p.y - ground).max(0.2)))
}

/// A car that wants an SR2 driver: id, car world transform, seat (car space), seat height, steer
/// (TrafficCar: > 0 = left), forward speed m/s.
pub(crate) struct Sr2Seat {
    pub id: u32,
    pub car: Mat4,
    pub seat: Vec3,
    pub seat_h: f32,
    pub steer: f32,
    pub speed: f32,
}

struct Loaded {
    rig: sr_anim::Rig,
    sets: Vec<Sr2CarClips>,
    bodies: Vec<crate::sr2_peds::CpuBody>,
    /// SR2 ambient walk/run clips (male, female) for the run-off after the exit.
    peds: Option<(sr_anim::sr2_pose::Sr2PedClips, sr_anim::sr2_pose::Sr2PedClips)>,
    jack: Jack45,
}

/// sr2anim45: retail car-jack victim clips (anim_auto.xtbl 'Exit Left Extracted Pull' /
/// '.. Truck', VERIFIED rows) + the back get-up (gml1_fl_bk_getup, 'back getup', anim_actions).
#[derive(Default)]
struct Jack45 {
    pull: Option<sr_anim::sr2_pose::Sr2Clip>,
    pull_trck: Option<sr_anim::sr2_pose::Sr2Clip>,
    getup: Option<sr_anim::sr2_pose::Sr2Clip>,
}

/// sr2anim45: STILWATER_SR2DRIVERS45_JACK=1 = `eject` pulls too (test switch; `eject_pull45` always pulls).
fn jack_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2DRIVERS45_JACK").is_ok_and(|v| v.trim() == "1"))
}

/// sr2anim45: seconds after `eject` before the pull starts (pairing with the player's pull clip;
/// STILWATER_SR2DRIVERS45_JACK_DELAY, default 0 = same frame, GUESSED).
fn jack_delay() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_SR2DRIVERS45_JACK_DELAY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0))
}

struct Rider {
    r: Sr2CarRider,
    body: usize,
    size: usize,
    prev: Option<Vec3>,
    vel: Vec3,
}

struct Exit {
    r: Sr2CarRider,
    body: usize,
    size: usize,
    car: Mat4,
    seat: Vec3,
    stand: f32,
    trace: i32,
    vel: Vec3,
    /// run-off: (feet position, direction, player)
    flee: Option<(Vec3, Vec3, sr_anim::sr2_pose::Sr2Player)>,
    t_flee: f32,
    id: u32,
    /// car transform fed by `exit_car` this session (no velocity guess then)
    tracked: bool,
    /// sr2anim45: jack pull waiting to start (seconds left, clip)
    jack_wait: Option<(f32, sr_anim::sr2_pose::Sr2Clip)>,
    /// sr2anim45: get-up after the pull: (world model, seconds played)
    getup: Option<(Mat4, f32)>,
    /// entern86d: committed avoidance side (+1 / -1, 0 none) + seconds clear
    side86: f32,
    clear86: f32,
}

#[derive(Default)]
pub(crate) struct Sr2Drivers {
    /// pers165 SR2DOOR165: traffic doors an exiting SR2 driver opened: (car id, car pos, door index, open 0..1, s since the exit was dropped)
    doors165: Vec<(u32, Vec3, usize, f32, f32)>,
    rx: Option<Receiver<Option<Loaded>>>,
    started: bool,
    rig: Option<sr_anim::Rig>,
    sets: Vec<Sr2CarClips>,
    gpu: Vec<Vec<(GpuModel, Vec<u16>)>>,
    female: Vec<bool>,
    peds: Option<(sr_anim::sr2_pose::Sr2PedClips, sr_anim::sr2_pose::Sr2PedClips)>,
    jack: Jack45,
    riders: HashMap<u32, Rider>,
    exits: Vec<Exit>,
    /// (model transform, body, per-chunk palettes)
    list: Vec<(Mat4, usize, Vec<Vec<Mat4>>)>,
    logged: bool,
    /// drivers46: perf stat window (seconds, update ms sum, frames, drivers sum, draws sum)
    stat46: (f32, f32, u32, usize, usize),
    /// drivers47: loaded bodies still to upload, one per frame (no 40 ms upload hitch)
    pending47: Option<Loaded>,
    /// entern86d: feet of every ejected / pulled-out / running driver this frame (traffic stops for them)
    peds86: Vec<Vec3>,
}

fn load() -> Option<Loaded> {
    let t0 = std::time::Instant::now();
    let rig = crate::sr2_peds::load_rig2()?;
    let dir = sr_formats::sr2_vpp::find_sr2_install()?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
    let sets: Vec<Sr2CarClips> = SIZES.iter().map(|&s| {
        let set = Sr2CarClips::load(&rig, s, |n| {
            let f = format!("{n}.anim_pc");
            vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())
        });
        log::info!("sr2anim44: car clips {s:?}: {} found, seat {:.2}", set.found(), set.seat_height());
        set
    }).collect();
    // veh156 CURVE156 (#224, s156 job 14203 d_suvn: SUV driver gets out through the door, is back IN the seat 0.2 s later, then out again):
    // the exit clip's root was a linear slide seat -> end while the pose follows the retail per-key root path (enter87 / enter92, VERIFIED
    // for the player's SR2 clips; only switched on by sr2_jack77 = never in SR1 play). Traffic driver exits now use the same root path.
    // STILWATER_CURVE156=0 = old.
    if std::env::var("STILWATER_CURVE156").map_or(true, |v| v.trim() != "0") {
        sr_anim::sr2_carride::ROOT_CURVE87.store(true, std::sync::atomic::Ordering::Relaxed);
        for st in &sets { for c in [sr_anim::sr2_carride::Sr2CarClip::ExitL, sr_anim::sr2_carride::Sr2CarClip::ExitR].iter().filter_map(|k| st.get(*k)) {
            let e = sr_anim::sr2_carride::root_at87(c, 1.0).w_axis.truncate();
            let mid = sr_anim::sr2_carride::root_at87(c, 0.3).w_axis.truncate();
            log::info!("curve156: {} {:.2} s root keys {} T {:?} curve(0.3) {mid:?} curve(1) {e:?}", c.name, c.duration(), c.anim.motion.as_ref().map_or(0, |m| m.positions.len()), c.anim.root_motion_translation);
        } }
    }
    // GUESSED choice of characters (any SR2 NPC character/preset name works).
    let chars = std::env::var("STILWATER_SR2DRIVERS44_CHARS").ok().filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "npc_business_male,npc_young_male_generic,npc_business_female,npc_young_female_generic".into());
    let mut bodies = Vec::new();
    for (i, c) in chars.split(',').map(str::trim).filter(|c| !c.is_empty()).enumerate() {
        match crate::sr2_peds::load_one_body(&rig, c, 11 + i as u64 * 7) {
            Some(b) => bodies.push(b),
            None => log::warn!("sr2anim44: driver body {c}: not found"),
        }
    }
    let mut get = |n: &str| vpp.find(&format!("{n}.anim_pc")).and_then(|e| vpp.read(e).ok());
    let peds = Some((sr_anim::sr2_pose::Sr2PedClips::load(&rig, false, &mut get), sr_anim::sr2_pose::Sr2PedClips::load(&rig, true, &mut get)));
    // sr2anim45: jack clips (names VERIFIED in anims.vpp_pc + anim_auto.xtbl, job qa19_5010)
    let mut clip = |n: &str| get(n).and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).ok()).filter(|k| k.anim.ticks > 0 && k.mapped >= 30);
    let jack = Jack45 { pull: clip("AUTO_ExtL_Extctd_Pull"), pull_trck: clip("AUTO_ExtL_Extctd_Pull_Trck"), getup: clip("gml1_fl_bk_getup") };
    log::info!("sr2anim45: jack clips pull {} trck {} getup {}", jack.pull.is_some(), jack.pull_trck.is_some(), jack.getup.is_some());
    log::info!("sr2anim44: {} driver bodies + clips in {:.1} s", bodies.len(), t0.elapsed().as_secs_f32());
    (!bodies.is_empty()).then_some(Loaded { rig, sets, bodies, peds, jack })
}

impl Sr2Drivers {
    /// Starts the loader (first call) and uploads the bodies when they arrive. Needs the renderer.
    pub(crate) fn receive(&mut self, renderer: &mut Renderer) {
        if !enabled() { return; }
        if !self.started {
            self.started = true;
            let (tx, rx) = channel();
            if std::thread::Builder::new().name("sr2-drivers".into()).spawn(move || { let _ = tx.send(load()); }).is_ok() {
                self.rx = Some(rx);
            }
        }
        if let Some(rx) = &self.rx {
            let Ok(got) = rx.try_recv() else { return };
            self.rx = None;
            let Some(l) = got else { log::warn!("sr2anim44: SR2 drivers not loaded (install / rig / bodies missing)"); return };
            self.pending47 = Some(l);
        }
        // drivers47: upload ONE body per frame (all 4 in one frame = ~40 ms hitch, job qa19_5410)
        let Some(l) = self.pending47.as_mut() else { return };
        if !l.bodies.is_empty() {
            let t0 = std::time::Instant::now();
            let mut b = l.bodies.remove(0);
            b.lods.truncate(1);
            let female = b.female.unwrap_or(false);
            if let Some(g) = crate::sr2_peds::upload_body(renderer, b) {
                let parts: Vec<(GpuModel, Vec<u16>)> = g.lods.into_iter().next().into_iter().flatten().map(|p| (p.model, p.slots)).collect();
                if !parts.is_empty() { self.gpu.push(parts); self.female.push(female); }
            }
            log::info!("drivers47: driver body {} uploaded in {:.1} ms", self.gpu.len(), t0.elapsed().as_secs_f32() * 1000.0);
            return;
        }
        let Some(l) = self.pending47.take() else { return };
        self.peds = l.peds;
        self.jack = l.jack;
        log::info!("sr2anim44: SR2 drivers ready ({} bodies)", self.gpu.len());
        self.rig = Some(l.rig);
        self.sets = l.sets;
    }

    /// veh156 QA (#224): car `id` has a seated SR2 driver drawn.
    pub(crate) fn drawn156(&self, id: u32) -> bool { self.riders.contains_key(&id) }

    /// Bodies + clips loaded (SR1 drivers then skip the SR2 cars).
    pub(crate) fn ready(&self) -> bool {
        enabled() && self.rig.is_some() && !self.gpu.is_empty() && self.sets.len() == SIZES.len()
    }

    /// Player takes car `id`: its driver gets out (car frozen at `car_world`). Side:
    /// STILWATER_SR2DRIVERS44_EXIT=l = driver door (AUTO_ExtL), default r = passenger door
    /// (AUTO_ExtR from the `passenger_1` seat; GUESSED: keeps the NPC clear of the player who is
    /// climbing in at the driver door - retail jack clips not decoded).
    /// Returns false when that car had no SR2 driver drawn.
    pub(crate) fn eject(&mut self, id: u32, car_world: Mat4, car: &sr_vehicle::Car) -> bool {
        self.eject45(id, car_world, car, jack_on())
    }

    /// sr2anim45 (API agreed with sr2cars45 on COORD45 08:34Z): car-jack. The driver is PULLED out
    /// of the driver door with the retail victim clip (AUTO_ExtL_Extctd_Pull, _Trck for trucks),
    /// starting this frame (pair with the player's AUTO_EntrL_Extct_Pull), sits 0.25 s, back
    /// get-up (gml1_fl_bk_getup), then runs away from the player. Keep calling `exit_car`.
    /// Falls back to the plain exit when the jack clips are missing.
    pub(crate) fn eject_pull45(&mut self, id: u32, car_world: Mat4, car: &sr_vehicle::Car) -> bool {
        self.eject45(id, car_world, car, true)
    }

    fn eject45(&mut self, id: u32, car_world: Mat4, car: &sr_vehicle::Car, pull: bool) -> bool {
        let Some(d) = self.riders.remove(&id) else { return false };
        let Some((seat, h)) = seat_of(car) else { return false };
        // sr2anim45: hijack = retail pull out of the DRIVER door (where the player stands)
        let jack = pull.then(|| if d.size == size_idx(Sr2CarSize::Trck) { self.jack.pull_trck.clone().or(self.jack.pull.clone()) } else { self.jack.pull.clone() }).flatten();
        if let Some(k) = jack {
            let mut r = d.r;
            r.seat_height = Some(h);
            let wait = jack_delay();
            if wait <= 0.0 { r.exit_jacked(k.clone()); }
            log::info!("sr2anim45: driver of car {id} is PULLED OUT ({}, {:.2} s, delay {wait:.2} s)", k.name, k.duration());
            self.exits.push(Exit { r, body: d.body, size: d.size, car: car_world, seat, stand: 0.0, trace: -1, vel: d.vel, flee: None, t_flee: 0.0, id, tracked: false,
                jack_wait: (wait > 0.0).then_some((wait, k)), getup: None, side86: 0.0, clear86: 0.0 });
            return true;
        }
        let left = std::env::var("STILWATER_SR2DRIVERS44_EXIT").is_ok_and(|v| v.trim().eq_ignore_ascii_case("l"));
        let (mut r, seat) = if left {
            (d.r, seat)
        } else {
            let p = car.locator("passenger_1").map(|l| Vec3::from(l.position) + env_seat()).unwrap_or(Vec3::new(-seat.x, seat.y, seat.z));
            let mut r = Sr2CarRider::seated(true);
            r.seat_height = Some(h);
            (r, p)
        };
        r.exit();
        self.exits.push(Exit { r, body: d.body, size: d.size, car: car_world, seat, stand: 0.0, trace: -1, vel: d.vel, flee: None, t_flee: 0.0, id, tracked: false, jack_wait: None, getup: None, side86: 0.0, clear86: 0.0 });
        log::info!("sr2anim44: driver of car {id} gets out ({} door, seat {seat:?})", if left { "driver" } else { "passenger" });
        true
    }

    /// The taken car's current world transform while its old driver is still getting out (call
    /// every frame after `eject`; the exit then follows the real car instead of the speed guess).
    pub(crate) fn exit_car(&mut self, id: u32, car_world: Mat4) {
        for e in self.exits.iter_mut().filter(|e| e.id == id && e.flee.is_none() && e.r.state != Sr2CarRideState::Out) {
            e.car = car_world;
            e.vel = Vec3::ZERO;
            e.tracked = true;
        }
    }

    /// Number of ejected drivers still drawn (exiting or standing).
    pub(crate) fn exiting(&self) -> usize { self.exits.len() }

    fn pals(gpu: &[(GpuModel, Vec<u16>)], pal: &[Mat4]) -> Vec<Vec<Mat4>> {
        gpu.iter().map(|(_, slots)| slots.iter().map(|&s| pal.get(s as usize).copied().unwrap_or(Mat4::IDENTITY)).collect()).collect()
    }

    pub(crate) fn update(&mut self, seats: &[Sr2Seat], focus: Vec3, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        // drivers46: time the whole driver update (perf15 sub + a 5 s stat line)
        let t0 = std::time::Instant::now();
        self.update_inner(seats, focus, dt, phys.filter(|_| on86()));
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        crate::perf15::sub("traffic.sr2drv", ms);
        let draws: usize = self.list.iter().map(|(_, b, _)| self.gpu.get(*b).map_or(0, |g| g.len())).sum();
        let st = &mut self.stat46;
        st.0 += dt; st.1 += ms; st.2 += 1; st.3 += self.list.len(); st.4 += draws;
        if st.0 >= 5.0 {
            let n = st.2.max(1) as f32;
            log::info!("drivers46 stat: update {:.3} ms/frame, {:.1} SR2 drivers, {:.1} draws/frame, {} frames", st.1 / n, st.3 as f32 / n, st.4 as f32 / n, st.2);
            *st = (0.0, 0.0, 0, 0, 0);
        }
    }

    fn update_inner(&mut self, seats: &[Sr2Seat], focus: Vec3, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        self.list.clear();
        if !self.ready() { return; }
        let rig = self.rig.as_ref().unwrap();
        let mut near: Vec<&Sr2Seat> = seats.iter().filter(|s| s.car.w_axis.truncate().distance_squared(focus) < RADIUS * RADIUS).collect();
        near.sort_by(|a, b| a.car.w_axis.truncate().distance_squared(focus).total_cmp(&b.car.w_axis.truncate().distance_squared(focus)));
        near.truncate(MAX_DRIVERS);
        self.riders.retain(|id, _| near.iter().any(|s| s.id == *id));
        let nb = self.gpu.len();
        for s in near {
            let d = self.riders.entry(s.id).or_insert_with(|| {
                let mut r = Sr2CarRider::seated(false);
                r.loop_t = (s.id as f32 * 0.37).rem_euclid(10.0); // desync the drivers
                Rider { r, body: (s.id as usize).wrapping_mul(2654435761) % nb, size: size_idx(Sr2CarSize::for_seat_height(s.seat_h)), prev: None, vel: Vec3::ZERO }
            });
            let p = s.car.w_axis.truncate();
            if let Some(q) = d.prev.filter(|_| dt > 1e-4) { d.vel = d.vel.lerp((p - q) / dt, (dt * 10.0).min(1.0)); }
            d.prev = Some(p);
            d.r.seat_height = Some(s.seat_h);
            // TrafficCar steer > 0 = left; Sr2CarRider -1 = left (GUESSED sign, as traffic23).
            let (pal, root, _, _) = d.r.palette(&self.sets[d.size], rig, -s.steer.clamp(-1.0, 1.0), s.speed, dt, true);
            let m = s.car * Mat4::from_translation(s.seat) * Sr2CarRider::mirror_root_x(root);
            self.list.push((m, d.body, Self::pals(&self.gpu[d.body], &pal)));
        }
        let n86 = self.list.len();
        for e in &mut self.exits {
            // the car's speed carries the driver for a moment (the car drives on without him)
            if !e.tracked {
                e.car.w_axis += (e.vel * dt).extend(0.0);
                e.vel *= (-VEL_DECAY * dt).exp();
            }
            // sr2anim45: delayed jack pull (pairing with the player's pull clip)
            if let Some((w, k)) = e.jack_wait.as_mut() {
                *w -= dt;
                if *w <= 0.0 { let k = k.clone(); e.r.exit_jacked(k); e.jack_wait = None; }
            }
            // sr2anim45: back get-up after the pull, then run off away from the player
            if let Some((gm, t)) = e.getup.as_mut() {
                let Some(k) = self.jack.getup.as_ref() else { e.getup = None; continue };
                *t += dt;
                let lp = k.sample_local_trs(rig, t.min(k.duration() * 0.999));
                let pal = sr_anim::sr2_pose::skin_matrices_mirror_x(rig, &sr_anim::sr2_pose::global_from_local(rig, &lp));
                self.list.push((*gm, e.body, Self::pals(&self.gpu[e.body], &pal)));
                if *t >= k.duration() && self.peds.is_some() {
                    let feet = gm.w_axis.truncate();
                    let dir = flee_dir(feet, focus, *gm);
                    log::info!("sr2anim45: pulled-out driver got up at {feet:?}, runs off dir {dir:?} (player {focus:?})");
                    e.flee = Some((feet, dir, sr_anim::sr2_pose::Sr2Player::new(sr_anim::sr2_pose::Sr2PedState::Run, 0, 0.0)));
                    e.getup = None;
                }
                continue;
            }
            if let Some((pos, dir, pl)) = e.flee.as_mut() {
                // run-off: SR2 ambient run clip, straight line (no nav/collision, GUESSED)
                e.t_flee += dt;
                if let Some(d) = self.doors165.iter_mut().find(|d| d.0 == e.id) { d.4 = 0.0; } // pers165: door stays open while he runs
                let Some(set) = self.peds.as_ref().map(|p| if self.female.get(e.body).copied().unwrap_or(false) { &p.1 } else { &p.0 }) else { e.t_flee = 1.0e6; continue };
                let want = sr_anim::sr2_pose::Sr2PedState::Run;
                let speed = set.get(want, 0).map_or(4.0, |c| c.root_speed.max(1.0));
                if let Some(ph) = phys {
                    // entern86d: run round cars / walls (committed side), turn at <= 5 rad/s, out of car boxes, feet on the ground
                    let mut want_dir = *dir;
                    if blocked86(ph, *pos, *dir) {
                        e.clear86 = 0.0;
                        if e.side86 == 0.0 {
                            let l = !blocked86(ph, *pos, yaw_rot86(*dir, 1.0));
                            let r = !blocked86(ph, *pos, yaw_rot86(*dir, -1.0));
                            let away = |s: f32| yaw_rot86(*dir, s).dot((*pos - focus).with_y(0.0).normalize_or_zero());
                            e.side86 = match (l, r) { (true, false) => 1.0, (false, true) => -1.0, _ => if away(1.0) >= away(-1.0) { 1.0 } else { -1.0 } };
                        }
                        want_dir = yaw_rot86(*dir, e.side86 * 1.2);
                    } else {
                        e.clear86 += dt;
                        if e.clear86 > 1.0 { e.side86 = 0.0; }
                    }
                    let a = (dir.cross(want_dir).y).atan2(dir.dot(want_dir));
                    *dir = yaw_rot86(*dir, a.clamp(-5.0 * dt, 5.0 * dt)).with_y(0.0).normalize_or(*dir);
                    let sp = if blocked86(ph, *pos, *dir) { speed * 0.35 } else { speed };
                    *pos += *dir * sp * dt;
                    if let Some(w) = car_push86(ph, *pos, R86) { *pos += w; }
                    if let Some(h) = ph.raycast_static(*pos + Vec3::Y * 1.2, Vec3::NEG_Y, 3.0) { pos.y += (h.point.y - pos.y) * (1.0 - (-15.0 * dt).exp()); }
                } else {
                    *pos += *dir * speed * dt;
                }
                let pal = pl.advance_palette(set, rig, want, speed, dt.clamp(0.0, 1.0 / 15.0), true);
                let m = Mat4::from_rotation_translation(glam::Quat::from_rotation_arc(Vec3::Z, *dir), *pos);
                self.list.push((m, e.body, Self::pals(&self.gpu[e.body], &pal)));
                continue;
            }
            let (pal, root, _, st) = e.r.palette(&self.sets[e.size], rig, 0.0, 0.0, dt, true);
            if st == Sr2CarRideState::Out { e.stand += dt; }
            // pers165 SR2DOOR165 (#224 side finding s156: the SR2 driver got out through the CLOSED traffic door): swing that front door
            // with the rider's door curve (open in OpenDoor / GetOut); it stays open while he stands / runs off (GUESSED, SR2 fleeing
            // drivers leave it open) and shuts once the car is > 60 m away / 30 s after the exit ended (below), through the
            // COPOUT131 traffic door parts (car128 DOORS131, door 0 = +x side, 1 = -x side). Not for car-jacks (the Drive car swings its own).
            if sr2door165_on() && !e.r.jacked() {
                let (di, f) = (if e.seat.x > 0.0 { 0 } else { 1 }, e.r.door01());
                crate::mission::actors::car128::set_door136(e.id, di, f);
                let at = e.car.w_axis.truncate();
                match self.doors165.iter_mut().find(|d| d.0 == e.id) { Some(d) => { d.1 = at; d.2 = di; d.3 = f; d.4 = 0.0; } None => self.doors165.push((e.id, at, di, f, 0.0)) }
            }
            let m = e.car * Mat4::from_translation(e.seat) * Sr2CarRider::mirror_root_x(root);
            // sr2anim44: exit trace (car space) for the logs, ~4 lines per second
            let q = (e.r.phase * 4.0) as i32;
            if st != Sr2CarRideState::Out && q != e.trace { e.trace = q; log::info!("sr2anim44: exit {st:?} {:.2} root (car space) {:?}", e.r.phase, (Mat4::from_translation(e.seat) * Sr2CarRider::mirror_root_x(root)).w_axis.truncate()); }
            self.list.push((m, e.body, Self::pals(&self.gpu[e.body], &pal)));
            if e.r.jacked() && st == Sr2CarRideState::Out && e.stand >= JACK_SIT_SECS && let Some(g) = self.jack.getup.as_ref() {
                // sr2anim45: hand over to the get-up clip, aligned on the pull's end pelvis +
                // pelvis->head direction (rig space, before the X mirror), feet on the ground.
                let k = if e.size == size_idx(Sr2CarSize::Trck) { self.jack.pull_trck.as_ref().or(self.jack.pull.as_ref()) } else { self.jack.pull.as_ref() };
                if let Some(k) = k {
                    let (pi, hi) = (rig.find("Pelvis"), rig.find("Head"));
                    if let (Some(pi), Some(hi)) = (pi, hi) {
                        let ge = sr_anim::sr2_pose::global_from_local(rig, &k.sample_local_trs(rig, k.duration() * 0.999));
                        let g0 = sr_anim::sr2_pose::global_from_local(rig, &g.sample_local_trs(rig, 0.0));
                        let pel = root.transform_point3(ge[pi].w_axis.truncate());
                        let head = root.transform_point3(ge[hi].w_axis.truncate());
                        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z).normalize_or(Vec3::NEG_Z);
                        let rot = glam::Quat::from_rotation_arc(flat(g0[hi].w_axis.truncate() - g0[pi].w_axis.truncate()), flat(head - pel));
                        let gp = g0[pi].w_axis.truncate();
                        let ground = -e.r.seat_height.unwrap_or(0.6);
                        let base = Mat4::from_rotation_translation(rot, Vec3::new(pel.x, ground, pel.z) - rot * Vec3::new(gp.x, 0.0, gp.z));
                        let gm = e.car * Mat4::from_translation(e.seat) * Sr2CarRider::mirror_root_x(base);
                        log::info!("sr2anim45: pulled-out driver of car {} gets up at {:?}", e.id, gm.w_axis.truncate());
                        e.getup = Some((gm, 0.0));
                        continue;
                    }
                }
            }
            if !e.r.jacked() && e.stand >= STAND_SECS && self.peds.is_some() {
                // run back along the road, a little away from the car (GUESSED direction)
                let feet = m.w_axis.truncate();
                let dir = flee_dir(feet, focus, e.car); // sr2anim45: away from the player
                log::info!("sr2anim44: ejected driver runs off from {feet:?} dir {dir:?}");
                e.flee = Some((feet, dir, sr_anim::sr2_pose::Sr2Player::new(sr_anim::sr2_pose::Sr2PedState::Run, 0, 0.0)));
            }
        }
        self.peds86 = self.list[n86..].iter().map(|(m, _, _)| m.w_axis.truncate()).collect();
        // entern86d: a running ped is dropped only out of sight range (> 70 m from the player), after 30 s if > 30 m away, or after 90 s (was 7 s = vanished in view)
        let on = phys.is_some();
        self.exits.retain(|e| { let keep = (if on && crate::traffic_drivers::flee139_on() { e.t_flee < 1.0e5 && e.flee.as_ref().is_none_or(|f| !crate::traffic_drivers::flee139_drop(phys, f.0, focus)) /* car139 FLEE139 */ } else if on { e.t_flee < 90.0 && e.flee.as_ref().is_none_or(|f| { let d = f.0.distance_squared(focus); d < 70.0 * 70.0 && (e.t_flee < 30.0 || d < 30.0 * 30.0) }) } else { e.t_flee < FLEE_SECS }) && (e.flee.is_some() || e.getup.is_some() || e.stand < STAND_SECS + JACK_SIT_SECS + 5.0) && e.car.w_axis.truncate().distance_squared(focus) < 120.0 * 120.0;
            if !keep && on { log::info!("entern86d: ped of car {} dropped: flee {:.1} s, {:.1} m from the player, stand {:.1}", e.id, e.t_flee, e.flee.as_ref().map_or(-1.0, |f| f.0.distance(focus)), e.stand); } // entern86d: why a ped left the world
            keep });
        if !self.doors165.is_empty() { // pers165 SR2DOOR165: the door stays open (refreshed, DOORS131 keep timer) until the car is > 60 m
            // from the player or 30 s after the exit was dropped (GUESSED), then shuts out of sight (both sides 0 = the normal body again)
            let ex = &self.exits;
            self.doors165.retain_mut(|d| {
                if !ex.iter().any(|e| e.id == d.0) { d.4 += dt; }
                let keep = d.4 < 30.0 && d.1.distance_squared(focus) < 60.0 * 60.0;
                if keep { crate::mission::actors::car128::set_door136(d.0, d.2, d.3); }
                else { crate::mission::actors::car128::set_door136(d.0, 0, 0.0); crate::mission::actors::car128::set_door136(d.0, 1, 0.0); }
                keep
            });
        }
        if !self.logged && !self.list.is_empty() {
            self.logged = true;
            log::info!("sr2anim44: {} SR2 drivers drawn", self.list.len());
        }
    }

    pub(crate) fn instances<'a>(&'a self, out: &mut Vec<EntityInstance<'a>>) {
        for (t, b, pals) in &self.list {
            let Some(g) = self.gpu.get(*b) else { continue };
            for ((model, _), pal) in g.iter().zip(pals) {
                out.push(EntityInstance { model, transform: *t, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }

    pub(crate) fn count(&self) -> usize { self.list.len() }
    /// entern86d: feet of the drivers that left their cars (on the road / running), this frame.
    pub(crate) fn peds86(&self) -> &[Vec3] { if on86() { &self.peds86 } else { &[] } }
}

/// pers165 SR2DOOR165: an SR2 traffic driver getting out swings the car's front door (=0 old: walks through the closed door).
pub(crate) fn sr2door165_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2DOOR165").map_or(true, |v| v.trim() != "0"))
}
