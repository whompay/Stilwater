// SPDX-License-Identifier: Apache-2.0
//! traffic77: SR2 ambient traffic + parked cars on the SR2 walk map (sr2_map.rs, STILWATER_SR2_MAP=1).
//! Moving cars drive on the RETAIL SR2 road lanes (sr2_city.city_pc lanes -> sr2_map64::roads() LaneGraph, one-way
//! lanes joined end -> start) around the player; car types = retail SR2 'Default Spawn' ambient road cars
//! (sr2_cars::ambient_names, Sr2Tables ambient_cars by table weight). Each car is an sr-physics vehicle in the SR2 map's
//! PhysicsWorld (same path as veh65 mission cars: sr2_cars::car_data -> drive::upload -> spawn_vehicle / set_controls),
//! driven by a simple lane follower (pure pursuit on the lane polyline, random turn at every lane end, slows for corners,
//! stops for the player / cars ahead: forward-corridor distance check, GUESSED behaviour). Every moving car has a visible
//! SR2 NPC driver (own sr2_drivers::Sr2Drivers instance: retail AUTO_Drv ride clips; eject_pull45 = retail jack victim
//! clip when the player takes the car). Parked cars (no driver) stand at curbs beside the rightmost lane (GUESSED placement:
//! no retail parking data found; offset to the right of the lane where a raised curb is found by ray casts).
//! F near a car = take it (driver pulled out) and drive (W/S/A/D, Space handbrake = SR1 drive keys), F = get out.
//! STILWATER_TRAFFIC77 default ON (veh78 s78, verified 9802/9803), =0 off. STILWATER_TRAFFIC77_N="traffic,parked" budget (10,8),
//! STILWATER_TRAFFIC77_KINDS=n car types loaded (6), STILWATER_TRAFFIC77_RING="min,max" spawn ring (45,110 m),
//! STILWATER_TRAFFIC77_QA="t:cmd;.." QA (cmd = cam | near | take | exit | park).

use glam::{Mat4, Quat, Vec3};
use sr_physics::{PhysicsWorld, VehicleId};
use sr_render::{EntityInstance, FlyCamera, Renderer};
use sr_vehicle::sim::Controls;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use stilwater_traffic2::LaneGraph;
use winit::keyboard::KeyCode;

#[path = "sr2_traffic101.rs"]
mod t101; // traffic101: per-area retail mix, density x Traffic Density, kinematic far cars, junction right-of-way

/// traffic77: STILWATER_TRAFFIC77=1 = on (opt-in), else off.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAFFIC77").map_or(true, |v| v.trim() != "0")) // veh78: default ON (=0 old, no traffic)
}

/// traffic82 (s82 user: "after the mission the traffic drives random places"): ambient traffic only on the retail SR2 ROAD
/// lanes (flag 0x400). The 0x100 lanes (alleys / docks yards / parking lots, GUESSED meaning) are side branches: 855 of
/// their 2918 lane ends are dead ends (0x400 alone: 63 of 8993), and at the tss01 finish (docks pier) they run between
/// crates and bollards to the pier edge -> cars crashed, flipped, jammed and reversed (job 10282 d_user_27/33).
/// Also: tipped / stuck cars are removed once out of view (were kept while the player stood < 30 m). =0 old.
pub(crate) fn on82() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAFFIC82").map_or(true, |v| v.trim() != "0"))
}

/// traffic83 (s83: no traffic at the tss01 pier finish): (a) the spawn grid samples every lane segment every 8 m (was: only
/// polyline VERTICES; 95 % of retail lanes are 2-point lanes, median segment 24 m, p99 132 m -> long roads had no spawn
/// points except their ends); (b) adaptive spawn ring: when the 45-110 m ring holds (almost) no road points (pier: nearest
/// road 0x400 lane ~93 m, real roads 125-150 m away) the outer radius grows to reach the nearest roads (<= 220 m) and the
/// despawn radius with it; (c) ground probe takes ground up to 3 m below the lane (was 1.5) + skip reasons logged;
/// (d) slow-frame profile log (> 6 ms: per stage). =0 old.
pub(crate) fn on83() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAFFIC83").map_or(true, |v| v.trim() != "0"))
}
/// traffic83: spawn grid sample spacing along a lane segment (m)
const STEP83: f32 = 8.0;

/// traffic82: road-only lane graph (retail lanes with flag 0x400) from sr2_city.city_pc.
fn roads82() -> Option<Arc<LaneGraph>> {
    let d = sr_formats::sr2_tables::Sr2Install::find_default()?.read("sr2_city.city_pc")?;
    let lanes: Vec<crate::sr2_map64::Lane> = crate::sr2_map64::parse_lanes(&d)?.into_iter().filter(|l| l.flags & 0x400 != 0 && l.pts.len() >= 2).collect();
    Some(Arc::new(crate::sr2_map64::build_graph(&lanes)))
}

fn env_pair(name: &str, d: (f32, f32)) -> (f32, f32) {
    std::env::var(name).ok().and_then(|v| { let f: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(); (f.len() == 2).then(|| (f[0], f[1])) }).unwrap_or(d)
}
/// (moving traffic cars, parked cars) budget (GUESSED; perf: physics sim per moving car).
fn budget() -> (usize, usize) {
    static V: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
    *V.get_or_init(|| { let (a, b) = env_pair("STILWATER_TRAFFIC77_N", (10.0, 8.0)); (a.max(0.0) as usize, b.max(0.0) as usize) })
}
fn ring() -> (f32, f32) {
    static V: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *V.get_or_init(|| env_pair("STILWATER_TRAFFIC77_RING", if t101::on() { (40.0, 150.0) } else { (45.0, 110.0) })) // traffic101: wider ring for the bigger budget (GUESSED)
}
fn n_kinds() -> usize { if crate::envc146::on() { static C146: std::sync::OnceLock<usize> = std::sync::OnceLock::new(); return *C146.get_or_init(n_kinds_raw146); } n_kinds_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn n_kinds_raw146() -> usize { std::env::var("STILWATER_TRAFFIC77_KINDS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(6) }
fn qa_plan() -> Vec<(f32, String)> {
    let mut v: Vec<(f32, String)> = std::env::var("STILWATER_TRAFFIC77_QA").unwrap_or_default().split(';').filter_map(|e| { let (t, c) = e.split_once(':')?; if t.trim().starts_with('s') { return None; } Some((t.trim().parse().ok()?, c.trim().to_ascii_lowercase())) }).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}
/// traffic83 QA: 's<secs>:cmd' entries = seconds after ambient spawning came on (dup80 now80, e.g. after the tss01 end teleport):
/// the traffic clock does not run in cutscenes, so absolute times drift between runs.
fn qa_plan_s83() -> Vec<(f32, String)> {
    let mut v: Vec<(f32, String)> = std::env::var("STILWATER_TRAFFIC77_QA").unwrap_or_default().split(';').filter_map(|e| { let (t, c) = e.split_once(':')?; Some((t.trim().strip_prefix('s')?.parse().ok()?, c.trim().to_ascii_lowercase())) }).collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

/// Cars farther than this from the player are removed (GUESSED).
const DESPAWN: f32 = 160.0;
/// traffic101: despawn radius (190 m with the 40-150 m ring, GUESSED)
fn despawn0() -> f32 { if t101::on() { 190.0 } else { DESPAWN } }
/// Take a car when the player is this close to its body centre (m; veh65 uses 3 + 2, GUESSED).
const ENTER_RADIUS: f32 = 4.5;
/// Share of the retail lane speed (traffic_lanes.xtbl Default 10 / Highway 20 m/s) ambient cars cruise at (GUESSED).
const SPEED_K: f32 = 0.8;
/// Braking used for the dead-end stop curve (m/s^2, GUESSED).
const DECEL: f32 = 4.0;
/// Paint colours of ambient cars (sRGB, GUESSED: no retail ambient colour table decoded).
const PAINTS: [[f32; 3]; 12] = [
    [0.85, 0.85, 0.86], [0.12, 0.12, 0.13], [0.55, 0.56, 0.58], [0.55, 0.08, 0.07], [0.10, 0.18, 0.42], [0.80, 0.74, 0.55],
    [0.18, 0.32, 0.20], [0.92, 0.92, 0.90], [0.32, 0.20, 0.12], [0.70, 0.60, 0.10], [0.25, 0.28, 0.33], [0.45, 0.10, 0.25],
];

fn flat(v: Vec3) -> Vec3 { Vec3::new(v.x, 0.0, v.z) }

/// steer angle to `aim` (> 0 = aim on the left, = Controls.steer sign; esc67 steer_to, VERIFIED 7782).
fn steer_to(pos: Vec3, fwd: Vec3, aim: Vec3) -> f32 {
    let to = flat(aim - pos);
    let f = flat(fwd).normalize_or_zero();
    to.dot(Vec3::Y.cross(f)).atan2(to.dot(f))
}

// ------------------------------------------------------------------------------------------------
// Lane network: out-edges per node + a 32 m grid of lane points (spawn picks, parking checks).

const CELL: f32 = 32.0;
fn cell(p: Vec3) -> (i32, i32) { ((p.x / CELL).floor() as i32, (p.z / CELL).floor() as i32) }

struct Net {
    g: Arc<LaneGraph>,
    out: Vec<Vec<u32>>,
    grid: HashMap<(i32, i32), Vec<(u32, u16)>>,
    /// traffic83: lane points sampled every STEP83 m along each segment: (edge, segment k, fraction along the segment)
    grid83: HashMap<(i32, i32), Vec<(u32, u16, f32)>>,
}

impl Net {
    fn build(g: Arc<LaneGraph>) -> Net {
        let mut out = vec![Vec::new(); g.nodes.len()];
        let mut grid: HashMap<(i32, i32), Vec<(u32, u16)>> = HashMap::new();
        let mut grid83: HashMap<(i32, i32), Vec<(u32, u16, f32)>> = HashMap::new();
        for (ei, e) in g.edges.iter().enumerate() {
            if e.polyline.len() < 2 { continue; }
            if let Some(o) = out.get_mut(e.from) { o.push(ei as u32); }
            for k in 0..(e.polyline.len() - 1).min(u16::MAX as usize) {
                grid.entry(cell(e.polyline[k])).or_default().push((ei as u32, k as u16));
                let (a, b) = (e.polyline[k], e.polyline[k + 1]);
                let n = (a.distance(b) / STEP83).ceil().max(1.0) as usize;
                for j in 0..n { let t = j as f32 / n as f32; grid83.entry(cell(a.lerp(b, t))).or_default().push((ei as u32, k as u16, t)); }
            }
        }
        Net { g, out, grid, grid83 }
    }
    /// point k of edge e + its flat direction
    fn pt(&self, e: u32, k: u16) -> (Vec3, Vec3) {
        let pl = &self.g.edges[e as usize].polyline;
        let (a, b) = (pl[k as usize], pl[(k as usize + 1).min(pl.len() - 1)]);
        (a, flat(b - a).normalize_or(Vec3::Z))
    }
    /// traffic83: point at fraction t of segment k of edge e + its flat direction
    fn pt83(&self, e: u32, k: u16, t: f32) -> (Vec3, Vec3) {
        let pl = &self.g.edges[e as usize].polyline;
        let (a, b) = (pl[k as usize], pl[(k as usize + 1).min(pl.len() - 1)]);
        (a.lerp(b, t), flat(b - a).normalize_or(Vec3::Z))
    }
    fn near(&self, p: Vec3, r: f32, mut f: impl FnMut(u32, u16, Vec3)) {
        let (c0, c1) = (cell(p - Vec3::splat(r)), cell(p + Vec3::splat(r)));
        for x in c0.0..=c1.0 { for z in c0.1..=c1.1 {
            if let Some(v) = self.grid.get(&(x, z)) { for &(e, k) in v { f(e, k, self.g.edges[e as usize].polyline[k as usize]); } }
        } }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { let mut x = self.0; x ^= x << 13; x ^= x >> 7; x ^= x << 17; self.0 = x; x }
    fn f(&mut self) -> f32 { (self.next() >> 40) as f32 / (1u64 << 24) as f32 }
    fn below(&mut self, n: usize) -> usize { (self.next() % n.max(1) as u64) as usize }
}

// ------------------------------------------------------------------------------------------------

type Loaded = (String, anyhow::Result<(Prep83, Option<Option<sr_physics::CarShape55>>)>); // veh78: + prebuilt collider
/// traffic83: TRAFFIC83 = textures decoded + meshes built on the loader thread (drive::prepare_car), uploaded a piece per frame
/// (drive::CarUpload, ~2 ms budget): the first kind's one-shot drive::upload was a 111 ms frame (job 10500); =0 old.
enum Prep83 { Data(crate::drive::CarData), Prep(crate::drive::CarPrep) }

struct Kind {
    name: String,
    car: sr_vehicle::Car,
    params: sr_vehicle::HandlingParams,
    m: crate::drive::CarModels,
    /// driver seat (car space) + seat height (sr2_drivers::seat_of)
    seat: Option<(Vec3, f32)>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role { Traffic, Parked, Player }

struct Car77 {
    id: VehicleId,
    kind: usize,
    paint: [f32; 3],
    /// unique id (drivers / driving)
    uid: u32,
    driver: bool,
    role: Role,
    /// lane path ahead (engine) + cruise speed per point
    path: Vec<Vec3>,
    spd: Vec<f32>,
    ri: usize,
    end_edge: u32,
    dead_end: bool,
    prog: (Vec3, f32),
    rev: f32,
    rev_steer: f32,
    retries: u32,
    blocked: f32,
    ignore: f32,
    steer: f32,
    /// gave up (stuck): removed once the player is > 30 m away
    stuck: bool,
    /// QA: hold (brakes) for this many seconds
    hold: f32,
    /// traffic101: far car moved kinematically along its lane (asleep in physics), speed (m/s), body height above ground
    kin: bool,
    kspd: f32,
    rest_dy: f32,
    /// traffic101: speed drive() wants this frame; junction stop distance along the path (right-of-way)
    want: f32,
    yield101: Option<f32>,
    /// traf103: frozen junction priority (ETA at first conflict, counted down), time without conflicts, time stopped yielding,
    /// pass token left (s), car yielded to
    arr103: Option<f32>,
    clear103: f32,
    wait103: f32,
    go103: f32,
    to103: Option<u32>,
}

/// What sr2_map applies this frame (as veh65 Out65).
#[derive(Default)]
pub(crate) struct Out77 {
    /// driving: (player feet = seat, car yaw)
    pub ride: Option<(Vec3, f32)>,
    /// got out: walker feet
    pub exit: Option<Vec3>,
    /// jack77 get-out clip end facing (no camera snap)
    pub facing77: Option<f32>,
    /// jack77 approach: walk to the driver door (move input direction)
    pub walk77: Option<Vec3>,
}

pub(crate) struct Traffic77 {
    started: bool,
    rx: Option<Receiver<Loaded>>,
    pending: Vec<(String, Prep83, Option<Option<sr_physics::CarShape55>>)>,
    /// traffic83: kind being uploaded piecewise
    up83: Option<crate::drive::CarUpload>,
    kinds: Vec<Kind>,
    net_rx: Option<Receiver<Net>>,
    net: Option<Net>,
    cars: Vec<Car77>,
    drivers: crate::sr2_drivers::Sr2Drivers,
    rng: Rng,
    next_uid: u32,
    driving: Option<u32>,
    want_toggle: bool,
    near: Vec<Vec3>,
    cam: Option<(Vec3, Vec3)>,
    spawn_t: f32,
    t: f32,
    log_t: f32,
    /// perf: (secs, ms sum, frames)
    stat: (f32, f32, u32),
    /// veh78: (max frame77 ms, spawn ms max) in the stat window
    stat78: (f32, f32),
    /// veh78: traffic spawns skipped (no ground near the lane point / covered)
    skip78: u32,
    qa: Vec<(f32, String)>,
    qa_cam: Option<(u32, f32)>,
    qa_eye: Option<(Vec3, Vec3)>,
    /// jack77 animated enter / jack / exit on car uid (STILWATER_JACK77)
    j77: Option<(u32, crate::sr2_jack77::Jack77)>,
    /// driver door opening per car uid (jack77 sequence; closes once the car drives off)
    door77: HashMap<u32, f32>,
    /// traffic82: render camera (pos, forward) from camera() - stuck / tipped cars are removed only out of view
    eye82: std::cell::Cell<Option<(Vec3, Vec3)>>,
    /// traffic83: adaptive (ring min, ring max, despawn) + next re-check time
    ring83: (f32, f32, f32),
    ring83_t: f32,
    /// traffic83: spawn skips by reason [no lane pick, cars near, no ground, covered, frozen chunk]
    skip83: [u32; 5],
    /// traffic83: spawn start fraction of the picked segment
    pick_t83: f32,
    /// traffic83: road sample points in the current spawn ring (refreshed every 1 s)
    cand83: Vec<(u32, u16, f32)>,
    /// traffic83 QA: 's' plan + traffic clock when spawning came on
    qa_s83: Vec<(f32, String)>,
    s0_83: Option<f32>,
    off83: bool,
    /// traffic83 QA 'auto': the driven car follows the lanes with the traffic AI (QA drive into the city like a user on the roads)
    auto83: bool,
    /// traffic101: retail mix of the area the camera is in + next refresh time; trim timer (density lowered)
    mix101: t101::Mix,
    mix101_t: f32,
    trim101_t: f32,
    /// traffic101 stat: (kinematic cars, physics cars, yields) in the log window
    st101: (u32, u32, u32),
    /// traf103 stat: pass tokens given, longest right-of-way wait (s) in the log window
    st103: (u32, f32),
}

impl Default for Traffic77 {
    fn default() -> Self {
        Self { started: false, rx: None, pending: Vec::new(), up83: None, kinds: Vec::new(), net_rx: None, net: None, cars: Vec::new(), drivers: Default::default(), rng: Rng(0x9E37_79B9_7F4A_7C15), next_uid: 77_000, driving: None, want_toggle: false, near: Vec::new(), cam: None, spawn_t: 0.0, t: 0.0, log_t: 0.0, stat: (0.0, 0.0, 0), stat78: (0.0, 0.0), skip78: 0, qa: qa_plan(), qa_cam: None, qa_eye: None, j77: None, door77: HashMap::new(), eye82: std::cell::Cell::new(None), ring83: (ring().0, ring().1, despawn0()), ring83_t: 0.0, skip83: [0; 5], pick_t83: 0.0, cand83: Vec::new(), qa_s83: qa_plan_s83(), s0_83: None, off83: false, auto83: false, mix101: t101::Mix { k: 1.0, ..Default::default() }, mix101_t: 0.0, trim101_t: 0.0, st101: (0, 0, 0), st103: (0, 0.0) }
    }
}

/// thread: retail SR2 ambient car kinds -> CarData (SR2 mesh + own SR2 handling row over the SR1 template, as veh65 load).
fn load_all(tx: std::sync::mpsc::Sender<Loaded>) {
    let mut names = if t101::on() { t101::log_tables(); t101::kind_names() } else { crate::sr2_cars::ambient_names() }; // traffic101: union of every area's retail road cars
    names.retain(|n| !n.starts_with("stub_"));
    if !t101::on() { names.truncate(n_kinds()); }
    log::info!("traffic77: loading {} retail SR2 ambient car kinds: {names:?}", names.len());
    let opened = match crate::find_packfiles(None) { Some(d) => sr_formats::vpp::PackSet::open_dir(&d).map(|p| sr_tables::TableSet::from_packset(std::sync::Arc::new(p))).map_err(|e| anyhow::anyhow!("{} ({e})", d.display())), None => sr_tables::TableSet::open_default().map_err(|e| anyhow::anyhow!("{e}")) };
    let t = match opened { Ok(t) => t, Err(e) => { log::warn!("traffic77: SR1 tables (handling template) not found: {e:#}"); return; } };
    for n in names {
        let t0 = std::time::Instant::now();
        let r = crate::sr2_cars::car_data(&t, &n).map(|d| {
            // veh78: build the CarShape55 collider here (was ~5 ms inside the first spawn of each kind on the main thread)
            let sh = sr_physics::carcol55_on().then(|| { let ch = sr_physics::ChassisBox::from_car(&d.car); sr_physics::CarShape55::from_car(&d.car, ch.center.y - ch.half.y, ch.center) });
            (if on83() { Prep83::Prep(crate::drive::prepare_car(&n, d)) } else { Prep83::Data(d) }, sh)
        });
        log::info!("traffic77: kind {n} loaded in {} ms ({})", t0.elapsed().as_millis(), if r.is_ok() { "ok" } else { "FAILED" });
        if tx.send((n, r)).is_err() { return; }
    }
}

/// jack77: the car as sr2_jack77 sees it this frame.
fn jack_car(kd: &Kind, x: &sr_physics::Vehicle) -> crate::sr2_jack77::JackCar {
    let (seat, seat_h) = kd.seat.unwrap_or((Vec3::new(0.45, -0.3, 0.3), 0.6));
    let k = kd.name.to_ascii_lowercase();
    crate::sr2_jack77::JackCar { car_w: Mat4::from_rotation_translation(x.sim.rotation, x.sim.position), seat, seat_h, truck: k.contains("truck") || k.contains("pickup"), speed: x.sim.forward_speed(), steer: -x.controls.steer, vel: x.sim.velocity, half: x.chassis.half, center: x.chassis.center } // enterp86d: + chassis box
}

impl Traffic77 {
    pub(crate) fn driving(&self) -> bool { on() && self.driving.is_some() }
    /// enter91: the player's traffic car (enter / seated / exit) for sr2_combat::ride91 (car pushes / knocks fighters)
    pub(crate) fn car91(&self, physics: &PhysicsWorld) -> Option<crate::sr2_combat::Car91> { let u = self.driving?; let x = physics.vehicle(self.cars.iter().find(|c| c.uid == u)?.id)?; Some(crate::sr2_combat::Car91 { w: Mat4::from_rotation_translation(x.sim.rotation, x.sim.position), center: x.chassis.center, half: x.chassis.half, vel: x.sim.velocity }) } // enter91
    /// load88: save loaded / quit to menu while in a traffic car: the player is no longer in it (placed on foot by the load).
    pub(crate) fn drop_ride88(&mut self) { if self.driving.is_some() || self.j77.is_some() { log::info!("load88: traffic77 ride {:?} dropped", self.driving); } self.driving = None; self.j77 = None; } // load88
    /// the player body is not drawn (teleport drive only; during / after a jack77 sequence the jack77 body sits in the car).
    pub(crate) fn hide_player(&self) -> bool { self.driving() && self.j77.is_none() }
    /// radio181: (id, vehicles.xtbl name) of the car the player sits in.
    pub(crate) fn radio181(&self) -> Option<(String, String)> { let u = self.driving.filter(|_| on() && self.cam_on())?; let c = self.cars.iter().find(|c| c.uid == u)?; Some((format!("t77_{u}"), self.kinds[c.kind].name.clone())) }
    /// driving camera runs (seated, not getting in / out)
    fn cam_on(&self) -> bool { self.driving.is_some() && self.j77.as_ref().is_none_or(|(_, j)| j.seated() && !j.exiting) }

    /// key F (walk mode): true = used (take a traffic / parked car, or get out).
    pub(crate) fn key(&mut self, code: KeyCode, feet: Vec3) -> bool {
        if !on() || code != KeyCode::KeyF { return false; }
        if self.driving.is_some() || self.near.iter().any(|p| flat(*p - feet).length() < ENTER_RADIUS && (p.y - feet.y).abs() < 3.0) { self.want_toggle = true; return true; }
        false
    }

    /// chase camera while driving a traffic car (GUESSED, = veh65 chase cam; cam77 sr2_drivecam77 replaces it) + QA eye.
    pub(crate) fn camera(&self, camera: &mut FlyCamera) {
        if !on() { return; }
        self.eye82.set(Some((camera.pos, camera.forward()))); // traffic82
        if let Some((p, l)) = self.qa_eye { camera.pos = p; camera.look_at(l); camera.fov_y_deg = 60.0; return; }
        if self.driving.is_none() { return; }
        if crate::sr2_drivecam77::apply77(camera) { return; } // cam77: STILWATER_DRIVECAM77=1 mouse-orbit driving camera
        if !self.cam_on() { return; } // jack77 sequence: the follow camera stays on the player
        if let Some((p, l)) = self.cam { camera.pos = p; camera.look_at(l); camera.fov_y_deg = 65.0; }
    }

    fn load(&mut self, renderer: &mut Renderer, physics: &mut PhysicsWorld) {
        if !self.started {
            self.started = true;
            let (tx, rx) = channel();
            if std::thread::Builder::new().name("traffic77 cars".into()).spawn(move || load_all(tx)).is_ok() { self.rx = Some(rx); }
        }
        if let Some(rx) = &self.rx {
            while let Ok((n, r)) = rx.try_recv() {
                match r { Ok((d, sh)) => self.pending.push((n, d, sh)), Err(e) => log::warn!("traffic77: kind {n}: {e:#}") }
            }
        }
        // traffic83: piecewise upload of a prepared kind (~2 ms per frame)
        if let Some(u) = self.up83.as_mut() {
            let t0 = std::time::Instant::now();
            let done = u.step(renderer, std::time::Duration::from_micros(2000));
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            if ms > 6.0 { log::info!("traffic83: upload piece took {ms:.1} ms"); }
            if done && let Some(u) = self.up83.take() {
                match u.finish() {
                    Some((n, car, params, m)) => { let seat = crate::sr2_drivers::seat_of(&car); log::info!("traffic83: kind {n} uploaded piecewise: {} wheels, mass {:.0} kg", m.wheels.len(), params.mass); self.kinds.push(Kind { name: n, car, params, m, seat }); }
                    None => log::warn!("traffic83: kind upload failed"),
                }
            }
            return;
        }
        // one GPU upload per frame (no hitch)
        if !self.pending.is_empty() {
            let (n, d, sh) = self.pending.remove(0);
            let mut d = match d { Prep83::Data(d) => d, Prep83::Prep(p) => { if let Some(sh) = sh { physics.warm_car_shape55(&p.car.name, sh); } self.up83 = Some(crate::drive::CarUpload::new(p)); let _ = n; return; } };
            if let Some(sh) = sh { physics.warm_car_shape55(&d.car.name, sh); } // veh78
            let t0 = std::time::Instant::now();
            match crate::drive::upload(renderer, &mut d) {
                Some(m) => {
                    let seat = crate::sr2_drivers::seat_of(&d.car);
                    log::info!("traffic77: kind {n} uploaded in {:.1} ms: {} wheels, mass {:.0} kg, seat {seat:?}", t0.elapsed().as_secs_f32() * 1000.0, m.wheels.len(), d.params.mass);
                    self.kinds.push(Kind { name: n, car: d.car.clone(), params: d.params.clone(), m, seat });
                }
                None => log::warn!("traffic77: kind {n}: upload failed"),
            }
        }
    }

    fn net_frame(&mut self) {
        if self.net.is_some() { return; }
        if self.net_rx.is_none() && on82() {
            // traffic82: own road-only graph (loader thread)
            let (tx, rx) = channel();
            let _ = std::thread::Builder::new().name("traffic82 net".into()).spawn(move || { let t = std::time::Instant::now(); match roads82() { Some(g) => { log::info!("traffic82: road-only lane graph (flag 0x400) {} lanes {} nodes in {} ms", g.edges.len(), g.nodes.len(), t.elapsed().as_millis()); let _ = tx.send(Net::build(g)); } None => log::warn!("traffic82: road graph FAILED (sr2_city.city_pc)") } });
            self.net_rx = Some(rx);
        }
        if self.net_rx.is_none() && !on82() && let Some(g) = crate::sr2_map64::roads() {
            let (tx, rx) = channel();
            let _ = std::thread::Builder::new().name("traffic77 net".into()).spawn(move || { let _ = tx.send(Net::build(g)); });
            self.net_rx = Some(rx);
        }
        if let Some(rx) = &self.net_rx && let Ok(n) = rx.try_recv() {
            log::info!("traffic77: lane net ready: {} lanes, {} nodes, {} grid cells", n.g.edges.len(), n.g.nodes.len(), n.grid.len());
            self.net = Some(n);
            self.net_rx = None;
        }
    }

    /// random lane point in the spawn ring around `focus`
    /// `toward`: 70 % of the picks only take lanes heading toward the player (more cars pass him, GUESSED)
    fn pick(&mut self, focus: Vec3, min: f32, max: f32, toward: bool) -> Option<(u32, u16, Vec3, Vec3)> {
        let net = self.net.as_ref()?;
        // traffic83: pick among the road points known to be in the ring (random annulus cells were mostly empty: 'no pick' 186 of ~230 tries in 10500)
        if on83() {
            if self.cand83.is_empty() { return None; }
            for _ in 0..16 {
                let (e, k, t) = self.cand83[self.rng.below(self.cand83.len())];
                let (p, dir) = net.pt83(e, k, t);
                let d = flat(p - focus).length();
                if d < min || d > max || (p.y - focus.y).abs() > 30.0 { continue; }
                if toward && dir.dot(focus - p) < 0.0 && self.rng.f() < 0.7 { continue; }
                if d < (if t101::on() { 140.0 } else { 120.0 }) && self.eye82.get().is_some_and(|(e, f)| { let v = p + Vec3::Y - e; let l = v.length(); l > 8.0 && v.dot(f) > l * 0.5 }) { continue; } // traffic83: no pop-in in view (60 deg half-angle cone, no occlusion test: GUESSED)
                self.pick_t83 = t;
                return Some((e, k, p, dir));
            }
            return None;
        }
        for _ in 0..16 {
            let a = self.rng.f() * std::f32::consts::TAU;
            let r = min + (max - min) * self.rng.f();
            let q = focus + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
            let (e, k, p, dir) = if on83() {
                // traffic83: sampled points (mid-segment spawns on long roads)
                let Some(v) = net.grid83.get(&cell(q)) else { continue };
                let (e, k, t) = v[self.rng.below(v.len())];
                self.pick_t83 = t;
                let (p, dir) = net.pt83(e, k, t);
                (e, k, p, dir)
            } else {
                let Some(v) = net.grid.get(&cell(q)) else { continue };
                let (e, k) = v[self.rng.below(v.len())];
                self.pick_t83 = 0.0;
                let (p, dir) = net.pt(e, k);
                (e, k, p, dir)
            };
            let d = flat(p - focus).length();
            if d < min || d > max || (p.y - focus.y).abs() > 30.0 { continue; }
            if toward && dir.dot(focus - p) < 0.0 && self.rng.f() < 0.7 { continue; }
            return Some((e, k, p, dir));
        }
        None
    }

    /// traffic101: kind by the retail area mix (loaded kinds only; parked = retail ParkingSpawn), fewer repeats of kinds already
    /// alive (GUESSED anti-clone, retail caps per group entry not modelled). traffic101 off = uniform (old).
    fn pick_kind101(&mut self, parked: bool) -> usize {
        if !t101::on() || self.kinds.is_empty() { return self.rng.below(self.kinds.len()); }
        let mut w: Vec<f32> = self.kinds.iter().enumerate().map(|(i, kd)| {
            if parked && !t101::parking_ok(&kd.name) { return 0.0; }
            let n = kd.name.to_ascii_lowercase();
            let base = self.mix101.w.iter().find(|x| x.0 == n).map_or(0.0, |x| x.1);
            let alive = self.cars.iter().filter(|c| c.kind == i).count() as f32;
            base / (1.0 + 0.35 * alive)
        }).collect();
        if w.iter().sum::<f32>() <= 1e-6 { w = self.kinds.iter().map(|kd| if parked && !t101::parking_ok(&kd.name) { 0.0 } else { 1.0 }).collect(); }
        if w.iter().sum::<f32>() <= 1e-6 { return self.rng.below(self.kinds.len()); }
        let mut r = self.rng.f() * w.iter().sum::<f32>();
        for (i, x) in w.iter().enumerate() { if r < *x { return i; } r -= x; }
        w.len() - 1
    }

    fn clear_of_cars(physics: &PhysicsWorld, p: Vec3, r: f32) -> bool {
        physics.vehicle_ids().filter_map(|id| physics.vehicle(id)).all(|x| x.sim.position.distance(p) > r)
    }

    fn spawn_traffic(&mut self, physics: &mut PhysicsWorld, focus: Vec3) {
        let (min, max) = if on83() { (self.ring83.0, self.ring83.1) } else { ring() };
        // traffic101: out of view cars may spawn from 20 m (pick() keeps in-view spawns >= 140 m); never past the draw distance
        let (min, max) = if t101::on() { (min.min(20.0), max.min(t101::draw_m()).max(min.min(20.0) + 10.0)) } else { (min, max) };
        let Some((e, k, p, dir)) = self.pick(focus, min, max, true) else { self.skip83[0] += 1; return };
        let lane_p = p; // traffic83: path starts at the (mid-segment) spawn point
        if !Self::clear_of_cars(physics, p, 14.0) { self.skip83[1] += 1; return; }
        // veh78: ground-snap the lane point (lanes at the docks lie 3.7 m under the deck / above the water: s78 floating /
        // buried cars). Need ground within 1.5 m of the lane and nothing solid 2.2 m above it (deck / roof).
        let p = if crate::sr2_jack77::on78() {
            let down = if on83() { 4.5 } else { 3.0 }; // traffic83: ground up to 3 m under the lane point
            let Some(g) = physics.raycast_static(p + Vec3::Y * 1.5, Vec3::NEG_Y, down).map(|h| h.point.y) else { self.skip78 += 1; self.skip83[2] += 1; if self.skip83[2] % 20 == 1 { log::info!("traffic83: skip spawn (no ground within 1.5 above .. {:.1} below) lane {e} at ({:.1} {:.1} {:.1})", down - 1.5, p.x, p.y, p.z); } return };
            if physics.raycast_static(Vec3::new(p.x, g + 0.2, p.z), Vec3::Y, 2.2).is_some() { self.skip78 += 1; self.skip83[3] += 1; if self.skip83[3] % 20 == 1 { log::info!("traffic83: skip spawn (covered) lane {e} at ({:.1} {:.1} {:.1}) ground {g:.1}", p.x, p.y, p.z); } return; }
            Vec3::new(p.x, g, p.z)
        } else { p };
        let ki = self.pick_kind101(false); // traffic101: retail area mix
        let kd = &self.kinds[ki];
        let yaw = dir.x.atan2(dir.z);
        let id = physics.spawn_vehicle(&kd.car, &kd.params, p + Vec3::Y * 0.3, yaw);
        if physics.vehicle(id).is_none_or(|x| x.frozen) { physics.remove_vehicle(id); self.skip83[4] += 1; return; } // chunk not streamed yet
        let net = self.net.as_ref().unwrap();
        let ed = &net.g.edges[e as usize];
        let path: Vec<Vec3> = if on83() { std::iter::once(lane_p).chain(ed.polyline[k as usize + 1..].iter().copied()).collect() } else { ed.polyline[k as usize..].to_vec() };
        let cruise = ed.speed_mps * SPEED_K;
        if let Some(v) = physics.vehicle_mut(id) { v.sim.velocity = dir * cruise * 0.7; } // spawns already rolling (GUESSED)
        // traffic101: far spawn = kinematic lane follower (asleep in physics) until the player comes within phys_m
        let (kin, rest_dy) = if t101::on() && flat(p - focus).length() > t101::phys_m() {
            let ry = physics.vehicle(id).map_or(0.6, |x| x.sim.position.y - p.y);
            if let Some(v) = physics.vehicle_mut(id) { v.asleep = true; }
            (true, ry)
        } else { (false, 0.0) };
        let spd = vec![cruise; path.len()];
        let uid = self.next_uid; self.next_uid += 1;
        let paint = PAINTS[self.rng.below(PAINTS.len())];
        log::info!("traffic77: SPAWN traffic {uid} {} lane {e} at ({:.1} {:.1} {:.1}) yaw {:.0} cruise {cruise:.1} ({:.0} m from player)", kd.name, p.x, p.y, p.z, yaw.to_degrees(), flat(p - focus).length());
        self.cars.push(Car77 { id, kind: ki, paint, uid, driver: true, role: Role::Traffic, path, spd, ri: 0, end_edge: e, dead_end: false, prog: (p, 0.0), rev: 0.0, rev_steer: 0.0, retries: 0, blocked: 0.0, ignore: 0.0, steer: 0.0, stuck: false, hold: 0.0, kin, kspd: cruise * 0.7, rest_dy, want: 0.0, yield101: None, arr103: None, clear103: 0.0, wait103: 0.0, go103: 0.0, to103: None });
    }

    /// trainer184: names of the loaded car kinds.
    pub(crate) fn kinds184(&self) -> Vec<String> { if on() { self.kinds.iter().map(|k| k.name.clone()).collect() } else { Vec::new() } }
    pub(crate) fn count184(&self) -> usize { self.cars.len() }
    /// trainer184: a parked, empty car of kind `name` on a free spot beside the player.
    pub(crate) fn spawn184(&mut self, physics: &mut PhysicsWorld, feet: Vec3, facing: f32, name: &str) -> bool {
        let Some(ki) = self.kinds.iter().position(|k| k.name == name) else { return false };
        let Some((spot, yaw)) = crate::drive::Drive::spawn_spot(physics, feet, facing) else { return false };
        let id = physics.spawn_vehicle(&self.kinds[ki].car, &self.kinds[ki].params, spot, yaw);
        if physics.vehicle(id).is_none_or(|x| x.frozen) { physics.remove_vehicle(id); return false; }
        physics.set_controls(id, Controls { brake: 1.0, handbrake: true, ..Default::default() });
        let uid = self.next_uid; self.next_uid += 1;
        let paint = PAINTS[self.rng.below(PAINTS.len())];
        log::info!("trainer184: SR2 car {uid} {name} placed at {spot:.1?}");
        self.cars.push(Car77 { id, kind: ki, paint, uid, driver: false, role: Role::Parked, path: Vec::new(), spd: Vec::new(), ri: 0, end_edge: 0, dead_end: true, prog: (spot, 0.0), rev: 0.0, rev_steer: 0.0, retries: 0, blocked: 0.0, ignore: 0.0, steer: 0.0, stuck: false, hold: 0.0, kin: false, kspd: 0.0, rest_dy: 0.0, want: 0.0, yield101: None, arr103: None, clear103: 0.0, wait103: 0.0, go103: 0.0, to103: None });
        true
    }

    /// parked car beside the rightmost lane at a raised curb (GUESSED placement).
    fn spawn_parked(&mut self, physics: &mut PhysicsWorld, focus: Vec3) {
        let (min, max) = if on83() { (self.ring83.0, self.ring83.1) } else { ring() };
        let max = if t101::on() { max.min(t101::draw_m()).max(40.0) } else { max }; // traffic101
        let Some((e, k, p, dir)) = self.pick(focus, (min - 15.0).max(25.0), max, false) else { return };
        let net = self.net.as_ref().unwrap();
        // away from junctions: >= 12 m from both lane ends (GUESSED; one parked car stood on a corner ramp in 9540 a_09)
        let pl = &net.g.edges[e as usize].polyline;
        let seg = pl[k as usize].distance(pl[(k as usize + 1).min(pl.len() - 1)]) * self.pick_t83; // traffic83: mid-segment pick
        let from_start: f32 = pl[..=k as usize].windows(2).map(|w| w[0].distance(w[1])).sum::<f32>() + seg;
        let to_end: f32 = pl[k as usize..].windows(2).map(|w| w[0].distance(w[1])).sum::<f32>() - seg;
        if from_start < 12.0 || to_end < 12.0 { return; }
        let right = -Vec3::Y.cross(dir); // left = Y x fwd (driver side +X when facing +Z)
        // rightmost lane: no lane point of a same-direction lane 1.5..5 m to the right
        let mut inner = false;
        net.near(p, 8.0, |oe, ok, q| {
            if oe == e || inner { return; }
            let d = flat(q - p);
            let (lat, lon) = (d.dot(right), d.dot(dir));
            if lat > 1.5 && lat < 5.0 && lon.abs() < 6.0 && net.pt(oe, ok).1.dot(dir) > 0.7 { inner = true; }
        });
        if inner { return; }
        let ground = |x: Vec3| physics.raycast_static(x + Vec3::Y * 2.0, Vec3::NEG_Y, 4.0).map(|h| h.point.y);
        let Some(g0) = ground(p) else { return };
        let mut at = None;
        for off in [3.6f32, 3.2, 2.8, 2.5] {
            let c = p + right * off;
            let (Some(gc), Some(gf), Some(gb)) = (ground(c), ground(c + dir * 2.2), ground(c - dir * 2.2)) else { continue };
            if (gc - g0).abs() > 0.08 || (gf - gc).abs() > 0.08 || (gb - gc).abs() > 0.08 { continue; }
            let curb = ground(c + right * 1.4).is_none_or(|g| g - gc > 0.06);
            if curb { at = Some(Vec3::new(c.x, gc, c.z)); break; }
        }
        let Some(c) = at else { return };
        if !Self::clear_of_cars(physics, c, 7.0) { return; }
        if crate::sr2_jack77::on78() && physics.raycast_static(c + Vec3::Y * 0.2, Vec3::Y, 2.2).is_some() { self.skip78 += 1; return; } // veh78: covered (under a deck / roof)
        let ki = self.pick_kind101(true); // traffic101: retail area mix, ParkingSpawn kinds
        let kd = &self.kinds[ki];
        let yaw = dir.x.atan2(dir.z);
        if physics.car_box_blocked(c + Vec3::Y * 0.6, yaw, Vec3::ZERO, Vec3::new(0.9, 0.3, 2.0)) { return; }
        let id = physics.spawn_vehicle(&kd.car, &kd.params, c, yaw);
        if physics.vehicle(id).is_none_or(|x| x.frozen) { physics.remove_vehicle(id); return; }
        physics.set_controls(id, Controls { brake: 1.0, handbrake: true, ..Default::default() }); // parked: brakes on, then it sleeps
        let uid = self.next_uid; self.next_uid += 1;
        let paint = PAINTS[self.rng.below(PAINTS.len())];
        log::info!("traffic77: SPAWN parked {uid} {} at ({:.1} {:.1} {:.1}) yaw {:.0} ({:.0} m from player)", kd.name, c.x, c.y, c.z, yaw.to_degrees(), flat(c - focus).length());
        self.cars.push(Car77 { id, kind: ki, paint, uid, driver: false, role: Role::Parked, path: Vec::new(), spd: Vec::new(), ri: 0, end_edge: e, dead_end: true, prog: (c, 0.0), rev: 0.0, rev_steer: 0.0, retries: 0, blocked: 0.0, ignore: 0.0, steer: 0.0, stuck: false, hold: 0.0, kin: false, kspd: 0.0, rest_dy: 0.0, want: 0.0, yield101: None, arr103: None, clear103: 0.0, wait103: 0.0, go103: 0.0, to103: None });
    }

    fn world(&self, i: usize, physics: &PhysicsWorld) -> Option<Mat4> {
        physics.vehicle(self.cars[i].id).map(|x| Mat4::from_rotation_translation(x.sim.rotation, x.sim.position))
    }

    /// take car i: the driver (if any) is pulled out (retail jack victim clip), the player drives it.
    /// jack77: the animated enter / jack sequence replaces this hook.
    fn take(&mut self, i: usize, physics: &mut PhysicsWorld, feet: Vec3) {
        if self.cars[i].kin { self.cars[i].kin = false; if let Some(v) = physics.vehicle_mut(self.cars[i].id) { v.asleep = false; } } // traffic101: back to physics
        let Some(w) = self.world(i, physics) else { return };
        // jack77: animated walk to the door / pull the driver out / get in (driver victim clip starts on pull_started)
        if crate::sr2_jack77::on() && let Some(x) = physics.vehicle(self.cars[i].id) && let Some(j) = crate::sr2_jack77::Jack77::start(&jack_car(&self.kinds[self.cars[i].kind], x), self.cars[i].driver, feet, physics) { // enterp86d: + feet / physics (door choice)
            let c = &mut self.cars[i];
            log::info!("traffic77: jack77 sequence on {:?} car {} ({}) jack {}", c.role, c.uid, self.kinds[c.kind].name, j.jacking());
            c.role = Role::Player;
            self.driving = Some(c.uid);
            self.j77 = Some((c.uid, j));
            physics.set_controls(c.id, Controls { brake: 1.0, handbrake: true, ..Default::default() }); // GUESSED: the car stops for the jack
            return;
        }
        let c = &mut self.cars[i];
        let was = c.role;
        c.role = Role::Player;
        self.driving = Some(c.uid);
        let mut pulled = false;
        if c.driver {
            c.driver = false;
            pulled = self.drivers.eject_pull45(c.uid, w, &self.kinds[c.kind].car);
        }
        log::info!("traffic77: player takes {:?} car {} ({}) driver pulled out {pulled}", was, c.uid, self.kinds[c.kind].name);
    }

    fn exit(&mut self, physics: &mut PhysicsWorld, out: &mut Out77) {
        if let Some((uid, j)) = self.j77.as_mut() {
            // jack77: F seated = animated get-out / bail (the car becomes parked when the clip ends); F while getting in = ignored
            if let Some(c) = self.cars.iter().find(|c| c.uid == *uid) && let Some(x) = physics.vehicle(c.id) && j.exit(&jack_car(&self.kinds[c.kind], x)) {
                let bail = j.phase == crate::sr2_jack77::Phase77::Bail;
                physics.set_controls(c.id, if bail { Controls::default() } else { Controls { brake: 1.0, handbrake: true, ..Default::default() } });
            }
            return;
        }
        let Some(uid) = self.driving.take() else { return };
        let Some(c) = self.cars.iter_mut().find(|c| c.uid == uid) else { return };
        c.role = Role::Parked;
        if let Some(x) = physics.vehicle(c.id) {
            let side = x.sim.rotation * Vec3::new(x.chassis.center.x + x.chassis.half.x + 0.6, 0.0, 0.3);
            let p = x.sim.position + side;
            let f = physics.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map_or(p, |h| h.point + Vec3::Y * 0.08);
            out.exit = Some(f);
        }
        physics.set_controls(c.id, Controls { brake: 1.0, handbrake: true, ..Default::default() });
        log::info!("traffic77: player gets out of car {uid} -> {:?}", out.exit);
    }

    /// per frame (after veh65.frame): load, spawn / despawn, lane driving, take / exit, step (when veh65 did not), drivers.
    pub(crate) fn frame(&mut self, renderer: &mut Renderer, physics: &mut PhysicsWorld, keys: &HashSet<KeyCode>, feet: Vec3, stepped: bool, dt: f32) -> Out77 {
        let mut out = Out77::default();
        if !on() { return out; }
        let t0 = std::time::Instant::now();
        self.t += dt;
        let mut pf = [0f32; 9]; // traffic83: stage ms [load, drivers.receive, net+ring, despawn, spawn, drive, step, jack/seats, drivers.update]
        let mut lap = std::time::Instant::now();
        let mut stage = |i: usize, lap: &mut std::time::Instant| { pf[i] += lap.elapsed().as_secs_f32() * 1000.0; *lap = std::time::Instant::now(); };
        self.load(renderer, physics);
        stage(0, &mut lap);
        self.drivers.receive(renderer);
        stage(1, &mut lap);
        self.net_frame();
        // traffic83: adaptive spawn ring (re-check every 1 s): too few road points in the 45-110 m ring -> reach the nearest roads
        if on83() && let Some(net) = self.net.as_ref() && self.t >= self.ring83_t {
            self.ring83_t = self.t + 1.0;
            let (min, max) = ring();
            // one pass over the road sample points within 230 m: (flat distance, point)
            let mut all: Vec<(f32, (u32, u16, f32))> = Vec::new();
            let (c0, c1) = (cell(feet - Vec3::splat(230.0)), cell(feet + Vec3::splat(230.0)));
            for x in c0.0..=c1.0 { for z in c0.1..=c1.1 { if let Some(v) = net.grid83.get(&(x, z)) { for &(e, k, t) in v {
                let q = net.pt83(e, k, t).0;
                if (q.y - feet.y).abs() > 30.0 { continue; }
                let d = flat(q - feet).length();
                if d <= 230.0 { all.push((d, (e, k, t))); }
            } } } }
            let n = all.iter().filter(|(d, _)| *d >= min && *d <= max).count();
            let want = if n >= 24 { (min, max, despawn0()) } else {
                let near = all.iter().filter(|(d, _)| *d >= min * 0.5).map(|(d, _)| *d).fold(f32::INFINITY, f32::min);
                if near.is_finite() { let m = (near + 60.0).clamp(max, 220.0); (min, m, despawn0().max(m + 40.0)) } else { (min, max, despawn0()) }
            };
            // traffic83: candidate road points in the (new) ring
            self.cand83.clear();
            self.cand83.extend(all.iter().filter(|(d, _)| *d >= want.0 - 10.0 && *d <= want.1 + 10.0).map(|(_, c)| *c));
            if (want.1 - self.ring83.1).abs() > 5.0 { log::info!("traffic83: spawn ring {:.0}-{:.0} m despawn {:.0} m ({n} road points in {min:.0}-{max:.0} m around ({:.0} {:.1} {:.0}))", want.0, want.1, want.2, feet.x, feet.y, feet.z); self.ring83 = want; }
        }
        let despawn = if on83() { self.ring83.2 } else { despawn0() };
        stage(2, &mut lap);
        // despawn far / lost / stuck cars (never the driven one)
        let mut i = 0;
        while i < self.cars.len() {
            let c = &self.cars[i];
            let gone = Some(c.uid) != self.driving && match physics.vehicle(c.id) {
                None => true,
                Some(x) => { let d = flat(x.sim.position - feet).length(); !crate::sr2_dup80::now80() /* dup80: mission spawning_vehicles(false) */ || (d > despawn && !(on83() && d < despawn + 70.0 && seen82(self.eye82.get(), x.sim.position))) || x.sim.position.y < feet.y - 60.0 || (c.stuck && (d > 30.0 || (on82() && !seen82(self.eye82.get(), x.sim.position)))) } // traffic82: + stuck / tipped out of view
            };
            if gone { log::info!("traffic77: despawn {:?} car {}", c.role, c.uid); physics.remove_vehicle(c.id); self.cars.swap_remove(i); } else { i += 1; }
        }
        stage(3, &mut lap);
        // spawn (one try per 0.2 s)
        self.spawn_t -= dt;
        // traffic101: area mix (district the camera is in -> retail category; day 06-20 h GUESSED) re-checked every 2 s
        if t101::on() && self.t >= self.mix101_t {
            self.mix101_t = self.t + 2.0;
            let hour = renderer.lighting.tod.hour.rem_euclid(24.0);
            let night = !(6.0..20.0).contains(&hour);
            let cat = t101::category_of(crate::sr2_amb87::district101().as_deref());
            if cat != self.mix101.cat || night != self.mix101.night || self.mix101.w.is_empty() {
                self.mix101 = t101::mix(&cat, night);
                let top: Vec<String> = self.mix101.w.iter().take(8).map(|(n, w)| format!("{n}:{w:.2}")).collect();
                let have = self.mix101.w.iter().filter(|(n, _)| self.kinds.iter().any(|k| k.name.eq_ignore_ascii_case(n))).count();
                log::info!("traffic101: area mix '{}' night {night} (district {:?}) density k {:.2}, {} retail cars ({have} loaded): [{}]", self.mix101.cat, crate::sr2_amb87::district101(), self.mix101.k, self.mix101.w.len(), top.join(" "));
            }
        }
        // traffic101: budget x Traffic Density x area CarDay/CarNight; trim one car out of view every 0.5 s when over budget
        let (nt101, np101) = { let (a, b) = t101::base_budget(); let sc = t101::scale(); ((a * sc * self.mix101.k).round() as usize, (b * sc).round() as usize) };
        if t101::on() && self.t >= self.trim101_t {
            self.trim101_t = self.t + 0.5;
            for (role, cap) in [(Role::Traffic, nt101), (Role::Parked, np101)] {
                if self.cars.iter().filter(|c| c.role == role).count() <= cap { continue; }
                let eye = self.eye82.get();
                let far = self.cars.iter().enumerate().filter(|(_, c)| c.role == role).filter_map(|(i, c)| physics.vehicle(c.id).map(|x| (i, x.sim.position))).filter(|(_, p)| !seen82(eye, *p)).max_by(|a, b| flat(a.1 - feet).length().total_cmp(&flat(b.1 - feet).length()));
                if let Some((i, _)) = far { let c = self.cars.swap_remove(i); log::info!("traffic101: trim {:?} car {} (over budget {cap})", c.role, c.uid); physics.remove_vehicle(c.id); }
            }
        }
        if self.net.is_some() && !self.kinds.is_empty() && self.spawn_t <= 0.0 && crate::sr2_dup80::now80() /* dup80 */ {
            self.spawn_t = 0.2;
            let (nt, np) = if t101::on() { (nt101, np101) } else { budget() };
            let tr = self.cars.iter().filter(|c| c.role == Role::Traffic).count();
            let pk = self.cars.iter().filter(|c| c.role == Role::Parked).count();
            if t101::on() && (tr + pk) * 10 < (nt + np) * 7 { self.spawn_t = 0.05; } // traffic101: fill faster while under 70 %
            let ts = std::time::Instant::now(); // veh78: spawn cost
            if tr < nt && (pk >= np || self.rng.f() < 0.6) { self.spawn_traffic(physics, feet); } else if pk < np { self.spawn_parked(physics, feet); }
            self.stat78.1 = self.stat78.1.max(ts.elapsed().as_secs_f32() * 1000.0);
        }
        stage(4, &mut lap);
        // QA plan
        // traffic83 QA: 's' entries due -> run now
        // anchor = spawning switched ON after it was OFF (mission spawning_vehicles(false) -> true); free roam: use plain absolute times
        if !crate::sr2_dup80::now80() { self.off83 = true; }
        if self.s0_83.is_none() && crate::sr2_dup80::now80() && self.off83 && self.net.is_some() && !self.kinds.is_empty() { self.s0_83 = Some(self.t); log::info!("traffic83 QA: ambient spawning on at traffic t {:.1} s (s-plan anchor)", self.t); }
        if let Some(s0) = self.s0_83 { while let Some((t, w)) = self.qa_s83.first().cloned() && s0 + t <= self.t { self.qa_s83.remove(0); self.qa.insert(0, (self.t, w)); } }
        while let Some((t, what)) = self.qa.first().cloned() && t <= self.t {
            self.qa.remove(0);
            let nearest = self.cars.iter().enumerate().filter(|(_, c)| c.role != Role::Player && crate::sr2_jack77::qa_kind87(&self.kinds[c.kind].name) /* enter87 QA */ && (!matches!(what.as_str(), "near" | "nearr" | "cam") || c.role == Role::Traffic) && (!what.starts_with("park") || c.role == Role::Parked)).filter_map(|(i, c)| physics.vehicle(c.id).map(|x| (i, flat(x.sim.position - feet).length()))).min_by(|a, b| a.1.total_cmp(&b.1));
            log::info!("traffic77 QA {t:.1} s: {what} (nearest car {nearest:?})");
            match what.as_str() {
                "cam" => if let Some((i, _)) = nearest { self.qa_cam = Some((self.cars[i].uid, self.t + 8.0)); },
                "near" | "park" | "parkr" | "parkf" | "nearr" => if let Some((i, _)) = nearest && let Some(x) = physics.vehicle(self.cars[i].id) {
                    // enterp86d QA: 'parkr'/'nearr' = passenger side, 'parkf' = 2 m in front of the bumper (approach tests)
                    let side = x.sim.rotation * match what.as_str() { "parkr" | "nearr" => Vec3::new(x.chassis.center.x - x.chassis.half.x - 1.4, 0.0, 0.3), "parkf" => Vec3::new(0.3, 0.0, x.chassis.center.z + x.chassis.half.z + 2.0), _ => Vec3::new(x.chassis.center.x + x.chassis.half.x + 1.2, 0.0, 0.5) };
                    let p = x.sim.position + side;
                    out.exit = Some(physics.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map_or(p, |h| h.point + Vec3::Y * 0.08));
                    if let Some(v) = physics.vehicle_mut(self.cars[i].id) { v.sim.velocity = Vec3::ZERO; }
                    self.cars[i].hold = 4.0; // QA: the car waits beside the player
                },
                "take" => if self.driving.is_none() && let Some((i, _)) = nearest { self.take(i, physics, feet); },
                "exit" => self.exit(physics, &mut out),
                "f" => self.want_toggle = true,
                "auto" => { self.auto83 = true; log::info!("traffic83 QA: autopilot on the lanes for the driven car"); }
                _ => {}
            }
        }
        // F: take / exit
        if std::mem::take(&mut self.want_toggle) {
            if self.driving.is_some() { self.exit(physics, &mut out); } else {
                let best = self.cars.iter().enumerate().filter(|(_, c)| c.role != Role::Player).filter_map(|(i, c)| physics.vehicle(c.id).map(|x| (i, flat(x.sim.position - feet).length()))).filter(|(_, d)| *d < ENTER_RADIUS).min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((i, _)) = best { self.take(i, physics, feet); }
            }
        }
        lap = std::time::Instant::now(); // traffic83: QA / F not profiled
        // lane driving
        let others: Vec<(VehicleId, Vec3)> = physics.vehicle_ids().filter_map(|id| physics.vehicle(id).map(|x| (id, x.sim.position + x.sim.rotation * x.chassis.center))).collect();
        let mut player: Vec<Vec3> = if self.driving.is_none() { vec![feet] } else { Vec::new() };
        player.extend_from_slice(self.drivers.peds86()); // entern86d: cars stop for pulled-out / running drivers too
        // traffic101: junction right-of-way snapshot (moving cars + the player's car: path points ahead)
        let snaps: Vec<t101::Snap> = if t101::junc_on() { self.cars.iter().filter(|c| matches!(c.role, Role::Traffic | Role::Player)).filter_map(|c| {
            let x = physics.vehicle(c.id)?;
            let sp = if c.kin { c.kspd } else { x.sim.forward_speed().max(0.0) };
            let len = (6.0 + sp * 2.0).min(30.0);
            let ahead = if c.role == Role::Traffic { t101::sample_ahead(&c.path, c.ri, x.sim.position, len, 2.0) } else {
                let f = flat(x.sim.velocity);
                if f.length() < 1.0 { Vec::new() } else { let f = f.normalize(); (1..=(len / 2.0) as i32).map(|i| (flat(x.sim.position) + f * (i as f32 * 2.0), i as f32 * 2.0)).collect() }
            };
            Some(t101::Snap { uid: c.uid, pos: x.sim.position, speed: sp, ahead, rank: if c.role == Role::Player { -1e9 } else { c.arr103.unwrap_or(1e9) }, go: c.go103 > 0.0 })
        }).collect() } else { Vec::new() };
        let drv101 = self.driving.is_some();
        if let Some(net) = self.net.as_ref() {
            for c in self.cars.iter_mut() {
                match c.role {
                    Role::Traffic if c.hold > 0.0 => { c.hold -= dt; if c.kin { c.kin = false; if let Some(v) = physics.vehicle_mut(c.id) { v.asleep = false; } } physics.set_controls(c.id, Controls { brake: 1.0, ..Default::default() }); }
                    Role::Traffic => if let Some(x) = physics.vehicle(c.id) {
                        if on82() && !c.stuck && (x.sim.rotation * Vec3::Y).y < 0.5 { c.stuck = true; log::info!("traffic82: car {} tipped over at ({:.1} {:.1} {:.1}) -> stuck (removed out of view)", c.uid, x.sim.position.x, x.sim.position.y, x.sim.position.z); }
                        let (pos, rot, fs) = (x.sim.position, x.sim.rotation, x.sim.forward_speed());
                        if t101::junc_on() && t101::t103() {
                            // traf103: deadlock-free right-of-way + stalled-chain pass token
                            let y = snaps.iter().find(|s| s.uid == c.uid).map(|me| t101::yield103(me, &snaps));
                            let (stop, to, first) = y.map_or((None, None, None), |y| (y.stop, y.to, y.first));
                            let v = if c.kin { c.kspd } else { fs.max(0.0) };
                            match first { Some(f) => { c.clear103 = 0.0; if c.arr103.is_none() { c.arr103 = Some(f / v.max(2.0)); } } None => { c.clear103 += dt; if c.clear103 > 1.5 { c.arr103 = None; } } }
                            if let Some(a) = c.arr103.as_mut() { *a -= dt; }
                            c.go103 = (c.go103 - dt).max(0.0);
                            if stop.is_none() { c.wait103 = 0.0; } else if v < 0.5 { c.wait103 += dt; }
                            self.st103.1 = self.st103.1.max(c.wait103);
                            // stalled chain (GUESSED 5 s): I wait and the car I yield to stands still too -> I take a 4 s pass token
                            if c.wait103 > 5.0 && to.is_some_and(|u| snaps.iter().any(|s| s.uid == u && s.speed < 0.5)) {
                                c.go103 = 4.0; c.wait103 = 0.0; self.st103.0 += 1;
                                log::info!("traf103: car {} waited 5 s for stopped car {:?} at ({:.0} {:.0}) -> pass token 4 s", c.uid, to, pos.x, pos.z);
                            }
                            c.to103 = to;
                            c.yield101 = if c.go103 > 0.0 { None } else { stop };
                            if c.yield101.is_some() { self.st101.2 += 1; }
                        } else if t101::junc_on() { c.yield101 = snaps.iter().find(|s| s.uid == c.uid).and_then(|me| t101::yield_at(me, &snaps)); if c.yield101.is_some() { self.st101.2 += 1; } }
                        // traffic101: physics only near the player; far cars = kinematic lane followers (asleep chassis moved along the lane)
                        if t101::on() {
                            let d = flat(pos - feet).length();
                            let pm = t101::phys_m();
                            if c.kin && (d < pm - 10.0 || (drv101 && d < pm + 20.0)) {
                                c.kin = false;
                                c.prog = (pos, 0.0);
                                if let Some(v) = physics.vehicle_mut(c.id) { v.asleep = false; v.sim.velocity = flat(rot * Vec3::Z).normalize_or_zero() * c.kspd; }
                            } else if !c.kin && d > pm + 10.0 && !(drv101 && d < pm + 30.0) && (rot * Vec3::Y).y > 0.9 && !c.stuck && c.rev <= 0.0 && diag82(c, pos, rot).0 < 2.5
                                && let Some(g) = physics.raycast_static(pos + Vec3::Y * 1.5, Vec3::NEG_Y, 6.0).map(|h| h.point.y) {
                                c.kin = true;
                                c.kspd = fs.max(0.0);
                                c.rest_dy = (pos.y - g).clamp(0.2, 1.5);
                            }
                            if c.kin { kin101(c, net, &mut self.rng, physics, pos, rot, &others, &player, dt); self.st101.0 += 1; continue; }
                            self.st101.1 += 1;
                        }
                        let ctl = drive(c, net, &mut self.rng, pos, rot, fs, &others, &player, dt);
                        c.steer = ctl.steer;
                        physics.set_controls(c.id, ctl);
                    },
                    Role::Player => {
                        let j = self.j77.as_ref().filter(|(u, _)| *u == c.uid).map(|(_, j)| (j.seated() && !j.exiting, j.phase == crate::sr2_jack77::Phase77::Bail));
                        let mut ctl = match j { None | Some((true, _)) => crate::app::sr2_pad187::steer187(crate::drive::DriveKeys::from_keys(keys).controls()), Some((_, true)) => Controls::default(), _ => Controls { brake: 1.0, handbrake: true, ..Default::default() } };
                        // traffic83 QA autopilot (seated only): lane follower; keeps a traffic path (taken traffic car) or starts on the nearest lane
                        if self.auto83 && matches!(j, None | Some((true, _))) && let Some(x) = physics.vehicle(c.id) {
                            if c.path.len() < 2 || c.stuck { let mut best = (f32::INFINITY, 0u32, 0u16); net.near(x.sim.position, 20.0, |e, k, q| { let d = flat(q - x.sim.position).length() + 10.0 * (1.0 - net.pt(e, k).1.dot(flat(x.sim.forward()).normalize_or_zero())); if d < best.0 { best = (d, e, k); } }); if best.0.is_finite() { let ed = &net.g.edges[best.1 as usize]; c.path = ed.polyline[best.2 as usize..].to_vec(); c.spd = vec![ed.speed_mps * SPEED_K; c.path.len()]; c.ri = 0; c.end_edge = best.1; c.dead_end = false; c.stuck = false; c.retries = 0; } }
                            if c.path.len() >= 2 { ctl = drive(c, net, &mut self.rng, x.sim.position, x.sim.rotation, x.sim.forward_speed(), &others, &[], dt); }
                        }
                        let ctl = crate::sr2_drive91::shape(c.uid as u64, ctl, matches!(j, None | Some((true, _))) && !self.auto83, physics, c.id, dt); // drive91
                        physics.set_controls(c.id, ctl);
                        crate::sr2_rag91::qa_cruise92(physics, c.id, &|p: Vec3| { let mut b = (f32::INFINITY, Vec3::ZERO, Vec3::Z); net.near(p, 30.0, |e, k, q| { let d = flat(q - p).length(); if d < b.0 { let (a, dir) = net.pt(e, k); b = (d, a, dir); } }); b.0.is_finite().then_some((b.1, b.2)) }); // rag92: QA only (STILWATER_RAG92_QA unset = nothing)
                    }
                    Role::Parked => {}
                }
            }
        }
        stage(5, &mut lap);
        if !stepped && !self.cars.is_empty() { physics.step_vehicles(dt); }
        stage(6, &mut lap);
        // jack77: run the walk-to-door / pull / get-in / get-out sequence
        if let Some((uid, j)) = self.j77.as_mut() {
            let uid = *uid;
            match self.cars.iter_mut().find(|c| c.uid == uid) {
                Some(c) if physics.vehicle(c.id).is_some() => {
                    let x = physics.vehicle(c.id).unwrap();
                    let jc = jack_car(&self.kinds[c.kind], x);
                    let pr = j.update(&jc, physics, feet, 0.0, dt);
                    if (pr.pull_started || pr.began) && c.driver {
                        // the driver is pulled out now (retail AUTO_ExtL_Extctd_Pull, paired with the player's pull clip)
                        c.driver = false;
                        let pulled = self.drivers.eject_pull45(c.uid, jc.car_w, &self.kinds[c.kind].car);
                        log::info!("traffic77: jack77 pull started on car {uid}: driver pulled out {pulled}");
                    }
                    self.door77.insert(uid, if pr.door_r01 > 1e-3 { -pr.door_r01 } else { pr.door01 }); // enterp86d: < 0 = passenger door
                    if pr.out {
                        out.exit = Some(pr.feet);
                        out.facing77 = Some(pr.facing);
                        c.role = Role::Parked;
                        self.driving = None;
                        self.j77 = None;
                        log::info!("traffic77: jack77 player out of car {uid} at {:?}", pr.feet);
                    } else if let Some(w) = pr.walk {
                        out.walk77 = Some(w);
                    } else {
                        out.ride = Some((pr.feet, pr.facing - std::f32::consts::PI));
                    }
                }
                _ => { log::warn!("traffic77: car {uid} gone during the jack77 sequence"); self.j77 = None; self.driving = None; }
            }
        }
        // jack77: an open driver door closes once the car drives off (GUESSED, as veh65)
        let jd = self.j77.as_ref().map(|(u, _)| *u);
        for c in &self.cars {
            if Some(c.uid) == jd { continue; }
            if let Some(d) = self.door77.get_mut(&c.uid) && physics.vehicle(c.id).is_some_and(|x| x.sim.velocity.length() > 3.0) { *d = d.signum() * (d.abs() - 2.0 * dt).max(0.0); } // enterp86d: signed
        }
        self.door77.retain(|u, d| d.abs() > 1e-3 || Some(*u) == jd);
        // cam77: driving camera feed (veh65 passes None when it does not drive; a None never clobbers this car)
        if let Some(u) = self.driving && let Some(c) = self.cars.iter().find(|c| c.uid == u) && let Some(x) = physics.vehicle(c.id) {
            let seated = self.j77.as_ref().is_none_or(|(_, j)| j.seated() && !j.exiting);
            crate::sr2_drivecam77::frame77(Some(crate::sr2_drivecam77::Car77 { kind: self.kinds[c.kind].name.clone(), pos: x.sim.position, rot: x.sim.rotation, vel: x.sim.velocity, half: x.chassis.half, center: x.chassis.center, seated }), physics, keys, dt);
        }
        // ride + drivers
        let mut seats = Vec::new();
        self.near.clear();
        let mut p86 = None; // buddy86d
        for c in &self.cars {
            let Some(x) = physics.vehicle(c.id) else { continue };
            let kd = &self.kinds[c.kind];
            let seat = kd.seat.unwrap_or((Vec3::new(0.45, -0.3, 0.3), 0.6));
            let w = Mat4::from_rotation_translation(x.sim.rotation, x.sim.position);
            if c.role == Role::Player {
                if self.j77.is_none() { out.ride = Some((x.sim.position + x.sim.rotation * seat.0, x.yaw())); }
                if self.j77.is_none() || (crate::sr2_buddy86::ride92() && self.j77.as_ref().is_some_and(|(_, j)| j.seated() && !j.exiting)) { p86 = Some((w, Vec3::new(-seat.0.x, seat.0.y, seat.0.z))); } // ride92: also while jack77 seated (JACK77 default ON = followers never boarded traffic cars) // buddy86d: front passenger seat = mirrored driver seat (GUESSED)
                self.drivers.exit_car(c.uid, w);
            } else { self.near.push(x.sim.position); }
            if c.driver { seats.push(crate::sr2_drivers::Sr2Seat { id: c.uid, car: w, seat: seat.0, seat_h: seat.1, steer: c.steer, speed: x.sim.forward_speed() }); }
        }
        crate::sr2_buddy86::traffic86(p86); // buddy86d: followers board the player's traffic car
        stage(7, &mut lap);
        self.drivers.update(&seats, feet, dt, Some(physics)); // entern86d: physics for the run-off (cars, walls, ground)
        stage(8, &mut lap);
        // vsnd87: engine audio (carfx73) for traffic cars with a driver + the player's car; parked cars are off
        if crate::sr2_carfx73::on87() {
            let aud101 = |c: &&Car77| !t101::on() || c.role == Role::Player || physics.vehicle(c.id).is_some_and(|x| flat(x.sim.position - feet).length() < 90.0); // traffic101: engine sound only for cars within 90 m
            let cars87: Vec<crate::sr2_carfx73::Car73> = self.cars.iter().filter(aud101).filter_map(|c| { let x = physics.vehicle(c.id)?; let kd = self.kinds.get(c.kind)?; Some(crate::sr2_carfx73::Car73 { name: format!("t77_{}", c.uid), kind: kd.name.clone(), pos: x.sim.position, rot: x.sim.rotation, vel: x.sim.velocity, rpm: x.sim.rpm, gear: x.sim.gear, throttle: x.controls.throttle, center: x.chassis.center, half: x.chassis.half, running: c.role == Role::Player || (c.role == Role::Traffic && c.driver) }) }).collect();
            let ext87: Vec<crate::sr2_carfx73::Ext87> = self.cars.iter().filter(aud101).filter(|c| physics.vehicle(c.id).is_some() && self.kinds.get(c.kind).is_some()).map(|c| crate::sr2_carfx73::Ext87 { blocked: c.blocked, door: self.door77.get(&c.uid).copied().unwrap_or(0.0), horn: c.role == Role::Player && keys.contains(&KeyCode::KeyH) }).collect(); // H = horn (GUESSED binding)
            crate::sr2_carfx73::traffic87(cars87, self.driving.map(|u| format!("t77_{u}")), ext87);
        }
        // chase camera + QA eye
        self.cam = self.driving.and_then(|u| self.cars.iter().find(|c| c.uid == u)).and_then(|c| physics.vehicle(c.id)).map(|x| {
            let f = flat(x.sim.forward()).normalize_or_zero();
            let want = x.sim.position - f * 7.0 + Vec3::Y * 2.6;
            let p = match self.cam { Some((p, _)) => p.lerp(want, 1.0 - (-6.0 * dt).exp()), None => want };
            (p, x.sim.position + Vec3::Y * 1.0)
        });
        if self.qa_cam.is_some_and(|c| c.1 < self.t) { self.qa_cam = None; }
        self.qa_eye = self.qa_cam.and_then(|(u, _)| self.cars.iter().find(|c| c.uid == u)).and_then(|c| physics.vehicle(c.id)).map(|x| {
            let off = x.sim.rotation * Vec3::new(5.5, 0.0, 6.0) + Vec3::Y * 3.5; // front-left above (GUESSED QA framing)
            (x.sim.position + off, x.sim.position + Vec3::Y * 0.6)
        });
        // stats
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        if on83() && ms > 6.0 { log::info!("traffic83 SLOW frame77 {ms:.1} ms: load {:.1} recv {:.1} net {:.1} despawn {:.1} spawn {:.1} drive {:.1} step {:.1} seats {:.1} drivers {:.1} (cars {}, frame dt {:.1} ms)", pf[0], pf[1], pf[2], pf[3], pf[4], pf[5], pf[6], pf[7], pf[8], self.cars.len(), dt * 1000.0); }
        self.stat.0 += dt; self.stat.1 += ms; self.stat.2 += 1;
        self.stat78.0 = self.stat78.0.max(ms); // veh78
        self.log_t += dt;
        if self.log_t > 3.0 {
            self.log_t = 0.0;
            let n = self.stat.2.max(1) as f32;
            let tr: Vec<String> = self.cars.iter().filter_map(|c| physics.vehicle(c.id).map(|x| format!("{}{}:{:.0}m/{:.1}", match c.role { Role::Traffic => "T", Role::Parked => "P", Role::Player => "D" }, c.uid, flat(x.sim.position - feet).length(), x.sim.velocity.length()))).collect();
            log::info!("traffic77 stat: {:.3} ms/frame (max {:.2}, spawn max {:.2}, skipped {}) (frame77 incl. step {}), {} kinds, net {}, drivers drawn {}, cars {}: {}", self.stat.1 / n, self.stat78.0, self.stat78.1, self.skip78, !stepped, self.kinds.len(), self.net.is_some(), self.drivers.count(), self.cars.len(), tr.join(" "));
            // traffic82: per moving car: lateral offset from its lane path (m) + heading error vs the lane (deg) + flags
            let d82: Vec<String> = self.cars.iter().filter(|c| c.role == Role::Traffic).filter_map(|c| physics.vehicle(c.id).map(|x| { let (lat, he) = diag82(c, x.sim.position, x.sim.rotation); format!("{}:{:.1}m/{:.0}d/{:.1}{}{}{}{}", c.uid, lat, he, x.sim.forward_speed(), if c.dead_end { "E" } else { "" }, if c.stuck { "S" } else { "" }, if c.rev > 0.0 { "R" } else { "" }, if c.ignore > 0.0 { "I" } else { "" }) })).collect();
            let off = self.cars.iter().filter(|c| c.role == Role::Traffic).filter_map(|c| physics.vehicle(c.id).map(|x| diag82(c, x.sim.position, x.sim.rotation))).filter(|(l, h)| *l > 3.0 || *h > 45.0).count();
            if on83() { log::info!("traffic83: ring {:.0}-{:.0} despawn {:.0} cand {}, spawn skips [no pick {}, cars near {}, no ground {}, covered {}, frozen {}]", self.ring83.0, self.ring83.1, self.ring83.2, self.cand83.len(), self.skip83[0], self.skip83[1], self.skip83[2], self.skip83[3], self.skip83[4]); }
            log::info!("traffic82 diag: feet ({:.0} {:.1} {:.0}) off-lane {off}/{} [{}]", feet.x, feet.y, feet.z, d82.len(), d82.join(" "));
            if t101::on() { let (a, b) = t101::base_budget(); log::info!("traffic101 stat: area '{}' k {:.2} scale {:.2} budget {:.0}/{:.0} moving {} parked {} | frames x cars: kinematic {} physics {} yielding {}", self.mix101.cat, self.mix101.k, t101::scale(), a * t101::scale() * self.mix101.k, b * t101::scale(), self.cars.iter().filter(|c| c.role == Role::Traffic).count(), self.cars.iter().filter(|c| c.role == Role::Parked).count(), self.st101.0, self.st101.1, self.st101.2); self.st101 = (0, 0, 0);
                { let stopped: Vec<String> = self.cars.iter().filter(|c| c.role == Role::Traffic).filter_map(|c| physics.vehicle(c.id).map(|x| (c, x))).filter(|(c, x)| (if c.kin { c.kspd } else { x.sim.forward_speed().abs() }) < 0.3).map(|(c, x)| format!("{}{}@{:.0},{:.0}{}", c.uid, if c.kin { "k" } else { "" }, x.sim.position.x, x.sim.position.z, if c.yield101.is_some() { format!("y{:?}", c.to103) } else if c.stuck { "S".into() } else { String::new() })).collect();
                    log::info!("traf103 stat: pass tokens {} longest wait {:.1} s | stopped now {}: [{}]", self.st103.0, self.st103.1, stopped.len(), stopped.join(" ")); self.st103 = (0, 0.0); } }
            self.stat = (0.0, 0.0, 0);
            self.stat78 = (0.0, 0.0);
        }
        out
    }

    /// draw every car (body + wheels on the suspension) + the SR2 drivers.
    pub(crate) fn push<'a>(&'a self, physics: &PhysicsWorld, out: &mut Vec<EntityInstance<'a>>) {
        if !on() { return; }
        for c in &self.cars {
            let (Some(kd), Some(x)) = (self.kinds.get(c.kind), physics.vehicle(c.id)) else { continue };
            if t101::on() && c.role != Role::Player && let Some((e, _)) = self.eye82.get() && x.sim.position.distance(e) > t101::draw_m() { continue; } // traffic101: Vehicle Draw Distance
            let car = Mat4::from_rotation_translation(x.sim.rotation, x.sim.position);
            // jack77: driver door (engine +X side) swings with the sequence
            match (self.door77.get(&c.uid).copied().filter(|d| d.abs() > 1e-3), kd.m.nodoor.as_ref()) { // enterp86d: < 0 = passenger door
                (Some(d), Some(nb)) => {
                    out.push(EntityInstance { model: nb, transform: car, palette: None, paint: c.paint });
                    let geo = crate::veh_enter::front_doors(&kd.car);
                    for (part, dm) in &kd.m.doors {
                        if let Some(g) = geo.iter().find(|g| g.part == *part) { out.push(EntityInstance { model: dm, transform: car * g.transform(if g.side > 0.0 { d.max(0.0) } else { (-d).max(0.0) }), palette: None, paint: c.paint }); }
                    }
                }
                _ => out.push(EntityInstance { model: &kd.m.body, transform: car, palette: None, paint: c.paint }),
            }
            for (wi, rest, gm) in &kd.m.wheels { out.push(EntityInstance { model: gm, transform: car * Mat4::from(x.sim.wheel_offset(*wi)) * *rest, palette: None, paint: c.paint }); }
        }
        self.drivers.instances(out);
    }
}

/// traffic82: is `p` possibly on screen (in a 75 deg half-angle cone ahead of the camera, or within 8 m of it)? No camera = seen.
fn seen82(eye: Option<(Vec3, Vec3)>, p: Vec3) -> bool {
    let Some((e, f)) = eye else { return true };
    let v = p - e;
    let d = v.length();
    d < 8.0 || v.dot(f) > d * 0.26
}

/// traffic82 diag: (lateral distance of `pos` from the car's lane path, heading error vs the nearest segment in deg).
fn diag82(c: &Car77, pos: Vec3, rot: Quat) -> (f32, f32) {
    let f = flat(rot * Vec3::Z).normalize_or_zero();
    let mut best = (f32::INFINITY, 0.0f32);
    for w in c.path.windows(2) {
        let (a, b) = (flat(w[0]), flat(w[1]));
        let ab = b - a;
        let l2 = ab.length_squared();
        if l2 < 1e-4 { continue; }
        let t = ((flat(pos) - a).dot(ab) / l2).clamp(0.0, 1.0);
        let d = (a + ab * t).distance(flat(pos));
        if d < best.0 { best = (d, f.dot(ab / l2.sqrt()).clamp(-1.0, 1.0).acos().to_degrees()); }
    }
    best
}

/// traffic101: kinematic far car: speed from the lane follower's wanted speed (same corners / cars / junction rules),
/// moved along its lane path, body on the static ground (front / back rays -> pitch), asleep in physics (no sim cost).
#[allow(clippy::too_many_arguments)]
fn kin101(c: &mut Car77, net: &Net, rng: &mut Rng, physics: &mut PhysicsWorld, pos: Vec3, rot: Quat, others: &[(VehicleId, Vec3)], player: &[Vec3], dt: f32) {
    c.rev = 0.0;
    c.prog = (pos, 0.0);
    c.retries = 0;
    let _ = drive(c, net, rng, pos, rot, c.kspd, others, player, dt);
    let a = if c.want > c.kspd { 2.5 } else { 7.0 };
    c.kspd = (c.kspd + (c.want - c.kspd).clamp(-a * dt, a * dt)).max(0.0);
    c.steer = 0.0;
    if c.path.len() < 2 { return; }
    let fp = flat(pos);
    let (mut bk, mut bt, mut bd) = (0usize, 0.0f32, f32::INFINITY);
    for k in c.ri.saturating_sub(2)..(c.ri + 3).min(c.path.len() - 1) {
        let (a, b) = (flat(c.path[k]), flat(c.path[k + 1]));
        let ab = b - a;
        let l2 = ab.length_squared();
        if l2 < 1e-6 { continue; }
        let t = ((fp - a).dot(ab) / l2).clamp(0.0, 1.0);
        let d = (a + ab * t).distance(fp);
        if d < bd { bd = d; bk = k; bt = t; }
    }
    if !bd.is_finite() { return; }
    let mut left = c.kspd * dt;
    let (mut k, mut t) = (bk, bt);
    loop {
        let l = flat(c.path[k + 1] - c.path[k]).length().max(1e-4);
        let rem = (1.0 - t) * l;
        if left <= rem || k + 2 >= c.path.len() { t = (t + left / l).min(1.0); break; }
        left -= rem;
        k += 1;
        t = 0.0;
    }
    let (a, b) = (c.path[k], c.path[k + 1]);
    let lane = a.lerp(b, t);
    let dir = flat(b - a).normalize_or(flat(rot * Vec3::Z).normalize_or(Vec3::Z));
    // lateral offset from the lane (after a physics -> kinematic switch) fades out (2/s) instead of a jump
    let adv = fp + dir * c.kspd * dt;
    let xz = flat(lane) + (adv - flat(lane) - dir * (adv - flat(lane)).dot(dir)) * (-2.0 * dt).exp();
    let ray = |q: Vec3| physics.raycast_static(Vec3::new(q.x, lane.y + 3.0, q.z), Vec3::NEG_Y, 8.0).map(|h| h.point.y);
    let (gf, gb) = (ray(xz + dir * 1.6), ray(xz - dir * 1.6));
    let g = match (gf, gb) { (Some(f), Some(b)) => (f + b) * 0.5, (Some(f), None) => f, (None, Some(b)) => b, _ => pos.y - c.rest_dy };
    let pitch = match (gf, gb) { (Some(f), Some(b)) => ((f - b) / 3.2).atan().clamp(-0.35, 0.35), _ => 0.0 };
    let want_rot = Quat::from_rotation_y(dir.x.atan2(dir.z)) * Quat::from_rotation_x(-pitch);
    let r = rot.slerp(want_rot, 1.0 - (-10.0 * dt).exp());
    if let Some(v) = physics.vehicle_mut(c.id) {
        v.sim.position = Vec3::new(xz.x, g + c.rest_dy, xz.z);
        v.sim.rotation = r;
        v.sim.velocity = dir * c.kspd;
        v.sim.angular_velocity = Vec3::ZERO;
        v.asleep = true;
    }
}

/// lane follower: extend the path with random next lanes, pure pursuit, corner / obstacle / dead-end speed, stuck reverse.
#[allow(clippy::too_many_arguments)]
fn drive(c: &mut Car77, net: &Net, rng: &mut Rng, pos: Vec3, rot: Quat, speed: f32, others: &[(VehicleId, Vec3)], player: &[Vec3], dt: f32) -> Controls {
    let fwd = rot * Vec3::Z;
    // nearest path point (search ahead)
    let (mut best, mut bd) = (c.ri, f32::INFINITY);
    for k in c.ri..(c.ri + 12).min(c.path.len()) { let x = flat(c.path[k] - pos).length(); if x < bd { bd = x; best = k; } }
    c.ri = best;
    if c.ri > 32 { c.path.drain(..c.ri - 2); c.spd.drain(..c.ri - 2); c.ri = 2; }
    // extend: random next lane at the lane end (retail lanes are one-way, end joins the next lane's start)
    let mut rem: f32 = c.path[c.ri..].windows(2).map(|w| w[0].distance(w[1])).sum();
    while rem < 70.0 && !c.dead_end {
        let to = net.g.edges[c.end_edge as usize].to;
        let outs = net.out.get(to).map(|v| v.as_slice()).unwrap_or(&[]);
        if outs.is_empty() { c.dead_end = true; break; }
        let e = outs[rng.below(outs.len())];
        let ed = &net.g.edges[e as usize];
        let s = ed.speed_mps * SPEED_K;
        for w in ed.polyline.windows(2) { rem += w[0].distance(w[1]); }
        c.path.extend_from_slice(&ed.polyline[1..]);
        c.spd.extend(std::iter::repeat_n(s, ed.polyline.len() - 1));
        c.end_edge = e;
    }
    if c.rev > 0.0 {
        c.rev -= dt;
        if c.rev <= 0.0 { c.prog = (pos, 0.0); }
        return Controls { throttle: -0.7, brake: 0.0, steer: c.rev_steer, handbrake: false };
    }
    let look = 5.0 + speed.max(0.0) * 0.5;
    let n = c.path.len();
    let mut k = c.ri;
    while k + 1 < n && flat(c.path[k] - pos).length() < look { k += 1; }
    let aim = c.path[k.min(n - 1)];
    let mut j = k;
    while j + 1 < n && flat(c.path[j] - pos).length() < look * 2.2 { j += 1; }
    let far = c.path[j.min(n - 1)];
    let ang = steer_to(pos, fwd, aim);
    let ang_far = steer_to(pos, fwd, far);
    let steer = (ang * 1.7).clamp(-1.0, 1.0);
    let cruise = c.spd.get(c.ri).copied().unwrap_or(8.0);
    let turn = ang.abs().max(ang_far.abs() * 0.8);
    let mut want = cruise * (1.0 - turn / 1.4).clamp(0.3, 1.0);
    if c.dead_end { let left = flat(c.path[n - 1] - pos).length(); want = want.min((2.0 * DECEL * (left - 3.0).max(0.0)).sqrt()); }
    // obstacles in a forward corridor (GUESSED: 1.8 m half width, range grows with speed)
    let inv = rot.inverse();
    let range = 8.0 + speed.max(0.0) * 1.6;
    let mut gap_car = f32::INFINITY;
    for (id, p) in others {
        if *id == c.id { continue; }
        let l = inv * (*p - pos);
        if l.z > 0.5 && l.z < range && l.x.abs() < 1.8 + l.z * 0.04 && l.y.abs() < 3.0 { gap_car = gap_car.min(l.z - 5.0); }
    }
    let mut gap_ped = f32::INFINITY;
    for p in player {
        let l = inv * (*p + Vec3::Y * 0.9 - pos);
        if l.z > 0.0 && l.z < range + 4.0 && l.x.abs() < 2.0 && l.y.abs() < 3.0 { gap_ped = gap_ped.min(l.z - 4.0); }
    }
    let gap_phys = gap_car; // traf103: cars in the corridor only (no right-of-way stop)
    if let Some(y) = c.yield101 { gap_car = gap_car.min(y - if t101::t103() { 5.0 } else { 3.5 }); } // traffic101: right-of-way stop before the conflict point (traf103: 5 m, GUESSED: nose ~2.7 m clear of the crossing lane)
    if c.ignore > 0.0 { c.ignore -= dt; gap_car = f32::INFINITY; }
    let gap = gap_car.min(gap_ped);
    if gap.is_finite() { want = want.min((gap * 0.8).max(0.0)); }
    c.want = want; // traffic101
    // deadlock breaker: held by another car > 6 s -> ignore cars ahead for 2.5 s (GUESSED)
    // traf103: only a car physically in the corridor counts (right-of-way waits are resolved by the pass token), 8 s
    let (gb, tb) = if t101::t103() { (gap_phys, 8.0) } else { (gap_car, 6.0) };
    if gb < 3.0 && want < 1.0 { c.blocked += dt; if c.blocked > tb { c.blocked = 0.0; c.ignore = 2.5; if t101::t103() { log::info!("traf103: car {} corridor blocked {tb} s at ({:.0} {:.0}) -> ignores cars 2.5 s (old breaker)", c.uid, pos.x, pos.z); } } } else { c.blocked = 0.0; }
    if c.dead_end && flat(c.path[n - 1] - pos).length() < 4.0 { c.stuck = true; }
    // stuck watchdog: wanted to move but < 1.2 m in 3 s -> reverse 1.5 s; 3 retries -> gives up (removed when far)
    if c.prog.0.distance(pos) > 1.2 { c.prog = (pos, 0.0); } else if want > 2.0 { c.prog.1 += dt; } else { c.prog.1 = 0.0; }
    if c.prog.1 > 3.0 {
        c.prog = (pos, 0.0);
        c.retries += 1;
        if c.retries > 3 { c.stuck = true; } else { c.rev = 1.5; c.rev_steer = if steer >= 0.0 { -1.0 } else { 1.0 }; }
    }
    if c.stuck && want < 0.5 { return Controls { throttle: 0.0, brake: 1.0, steer: 0.0, handbrake: true }; }
    if want < 0.3 && speed < 1.0 { return Controls { throttle: 0.0, brake: 1.0, steer, handbrake: false }; }
    let (throttle, brake) = if speed < want - 0.5 { (((want - speed) / 4.0).clamp(0.3, 1.0), 0.0) } else if speed > want + 1.0 { (0.0, ((speed - want) / 4.0).clamp(0.25, 1.0)) } else { (0.15, 0.0) };
    Controls { throttle, brake, steer, handbrake: false }
}
