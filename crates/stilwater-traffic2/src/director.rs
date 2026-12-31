// SPDX-License-Identifier: Apache-2.0
//! Ambient traffic runtime.  This is the executable-facing layer above the
//! derived vehicle-road graph.  It deliberately keeps asset loading and the
//! renderer out of the scheduler: the caller supplies a ready `sr_vehicle::Car`
//! and its table-resolved handling at spawn time.

use crate::lane_graph::LaneGraph;
use glam::{Quat, Vec3};
use sr_vehicle::{Car, HandlingParams};
use sr_vehicle::sim::{Controls, Ground, VehicleSim};
use sr_vehdamage::{DamageOutcome, VehicleDamage};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficConfig {
    pub max_cars: usize,
    pub spawn_min: f32,
    pub spawn_max: f32,
    pub despawn_radius: f32,
    pub protected_radius: f32,
    pub spawn_cooldown: f32,
    pub lane_change_time: f32,
    pub headway_seconds: f32,
    pub min_gap: f32,
    pub cruise_accel: f32,
    pub brake_decel: f32,
    pub max_steer: f32,
    /// gfx53: graphics menu Traffic Density multiplier on the hourly target (1.0 = retail/unchanged).
    pub density_scale: f32,
}

impl Default for TrafficConfig {
    fn default() -> Self {
        // traffic18: retail-like density AROUND the player (was 45-170 m ring, despawn 285 m: 18 cars spread
        // over ~25 chunks, nearest 30-80 m = the user saw no traffic).
        Self { max_cars: 32, spawn_min: 32.0, spawn_max: 115.0,
            despawn_radius: 165.0, protected_radius: 35.0,
            spawn_cooldown: 0.12, lane_change_time: 1.5,
            headway_seconds: 1.35, min_gap: 3.5, cruise_accel: 2.5,
            brake_decel: 7.5, max_steer: 1.0, density_scale: 1.0 /* gfx53 */ }
    }
}

/// world27: scattered spawning (STILWATER_SCATTER=0 = old edge-midpoint ring).
pub fn scatter_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SCATTER").map_or(true, |v| v.trim() != "0"))
}
/// world27: outer spawn distance for scattered spawning (despawn radius 165 m).
pub const SCATTER_MAX: f32 = 150.0;

/// traffic28: retail-style view-weighted population (STILWATER_T28=0 = old world27 scatter). Retail (LivingStilwater
/// hooks on 0x82412878): cars BEHIND the camera are removed at a shorter distance than cars in front, a car that has
/// been on screen is kept to 140 m. So the budget sits along the roads you look down: spawn out to T28_FRONT_MAX ahead,
/// T28_BEHIND_MAX elsewhere; despawn (hidden) beyond T28_FRONT_DESPAWN ahead / T28_BEHIND_DESPAWN elsewhere.
/// roads54: STILWATER_ROADCOL54=0 = old (lane-riding cars snap onto any top up to 3 m above the lane).
pub fn roadcol54_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROADCOL54").map_or(true, |v| v.trim() != "0"))
}

pub fn t28_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_T28").map_or(true, |v| v.trim() != "0"))
}
pub const T28_FRONT_MAX: f32 = 230.0;
pub const T28_BEHIND_MAX: f32 = 115.0;
pub const T28_FRONT_DESPAWN: f32 = 250.0;
pub const T28_BEHIND_DESPAWN: f32 = 135.0;
/// traffic28: spawn-distance histogram (0-40,40-80,80-120,120-160,160-200,200+ m from the player) + spawned-in-view count.
pub static T28_SPAWN: [std::sync::atomic::AtomicU32; 8] = [const { std::sync::atomic::AtomicU32::new(0) }; 8]; // city29: [7] = spawned actually visible (pop-in)
/// city29 (user s29 item A: "see cars far down the street"): STILWATER_T29=0 = traffic28 only. Spawn candidates inside
/// the camera cone (roads you look down) get a score bonus, a visible spawn is allowed only far away
/// (>= STILWATER_T29_FARVIS m, default 160, 0 = never) and the budget is larger.
pub fn t29_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| t28_on() && std::env::var("STILWATER_T29").map_or(true, |v| v.trim() != "0"))
}
/// world30 (user s30 item 9: long single-file bumper-to-bumper queues): STILWATER_T30=0 = city29 spawn scoring.
/// T29 funnelled the whole 44-car budget into the view line (+32 cone, +20 within 15 deg, +35 highway vs a 45 m
/// spacing score) = every car on the one road you look down, nobody near the player (hist 0-40 m: 0 cars), and the
/// 0.12 s refill put new cars right behind the queue. T30: spacing wins (cars on the same lane >= 45 m apart at
/// spawn), small view bonus, no highway bonus, 32 cars, followers stuck in a queue > 20 s recycle when hidden.
/// world122 (#99 traffic stuck behind a stopped car / #98 junction pile-up): (1) a car queued > 6 s behind a TRAFFIC car
/// that itself stands still with nothing ahead and no junction wait (stalled / turned across the road) drives round it
/// like round a parked car (traffic22 avoid); (2) a wait cycle of 3+ cars (A waits for B waits for C waits for A, the
/// world26 rule only broke pairs) is broken: the lowest id in the cycle ignores the car it waits for.
/// GUESSED (retail drivers go round stalled cars; constants ours). STILWATER_TRAF122=0 = old.
/// world122: [wait-cycle breaks (car-frames), go-round-stalled-car starts] (log in stilwater traffic.rs).
pub static W122_STATS: [std::sync::atomic::AtomicU32; 2] = [std::sync::atomic::AtomicU32::new(0), std::sync::atomic::AtomicU32::new(0)];
/// traffic124 CARSEE124 (#116 USER s123 'a car drove straight into / through the player while walking'): a car braked only
/// for the player's CURRENT spot inside its lane corridor, so a player walking into the road was seen too late. Now also
/// his position 0.5 / 1.0 / 1.5 s ahead (on foot, > 0.5 m/s). GUESSED look-ahead. STILWATER_CARSEE124=0 = old.
pub fn see124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARSEE124").map_or(true, |v| v.trim() != "0"))
}
/// traffic124 QA only: STILWATER_CARHIT124_QA set = traffic does not brake for the player (to test car hits).
pub fn qa124_blind() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| (std::env::var("STILWATER_CARHIT124_QA").is_ok_and(|v| !v.trim().is_empty()) || std::env::var("STILWATER_CARACT124_QA").is_ok_and(|v| !v.trim().is_empty())) && !std::env::var("STILWATER_CARHIT124_QA_SEE").is_ok_and(|v| v.trim() == "1"))
}
pub fn traf122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAF122").map_or(true, |v| v.trim() != "0"))
}
/// car138 JAM138 (#182 USER s137 'huge traffic jam under the overpass' 988,-1,-183; reproduced render12 13552: lead cars stood
/// 30+ s behind peds crossing in their lane (dbg ahead = ped), the queue behind grew, more peds walked between the stopped cars and
/// kept the leads blocked = deadlock, no despawn while in view). A car held up by a ped for JAM138_WAIT s now creeps on at
/// JAM138_CREEP m/s (below the 2.5 m/s knock-down speed); walkers in its footprint are shoved aside (peds.rs SOLID138).
/// Both numbers GUESSED (no retail ped-yield constants found). STILWATER_JAM138=0 = old.
pub fn jam138_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JAM138").map_or(true, |v| v.trim() != "0"))
}
pub const JAM138_WAIT: f32 = 4.0; // GUESSED
pub const JAM138_CREEP: f32 = 1.5; // GUESSED
pub static JAM138_N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); // creep starts (log)
pub fn t30_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| t29_on() && std::env::var("STILWATER_T30").map_or(true, |v| v.trim() != "0"))
}
/// world30: min distance along the lane between two cars driving the same way at spawn (GUESSED, retail streets
/// show ~1 car per 40-60 m per lane outside jams).
pub const T30_LANE_GAP: f32 = 45.0;
pub fn t29_farvis() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_T29_FARVIS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(160.0))
}
/// traffic28: `p` lies in the camera's forward half-plane sector (horizontal angle < ~70 deg from the view direction).
fn t28_front(view: Option<&TrafficView>, p: Vec3) -> bool {
    let Some(v) = view else { return false };
    let f = v.forward.with_y(0.0).normalize_or(Vec3::NEG_Z);
    let to = (p - v.position).with_y(0.0);
    let d = to.length();
    d > 0.001 && to.dot(f) / d > 0.34
}

/// traffic16: beyond this distance from the player cars follow their lane kinematically (no wheel physics).
pub const KINEMATIC_RADIUS: f32 = 70.0;
/// traffic25: `dbg_ahead` / consider() id of a solid box (parked car / the player's car).
pub const SOLID_ID: u32 = u32::MAX - 2;
/// traffic17: driver's right = forward x up = (-f.z, 0, f.x) in engine space (+1); -1 flips the traffic side.
pub const LANE_RIGHT_SIGN: f32 = 1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Density {
    pub day_fraction: f32,
    pub day_target: usize,
    pub night_target: usize,
    pub local_cap: usize,
    pub chance: f32,
}
impl Default for Density {
    fn default() -> Self { Self { day_fraction: 1.0, day_target: 26, night_target: 16, local_cap: 32, chance: 1.0 } } // traffic18: 18/10 -> 26/16
}
impl Density {
    pub fn target(self, hour: f32) -> usize {
        let h = if hour.is_finite() { hour.rem_euclid(24.0) } else { 12.0 };
        let day = (6.0..20.0).contains(&h);
        let base = if day { self.day_target } else { self.night_target };
        (((base as f32 * if day { self.day_fraction } else { 1.0 })
            * self.chance.clamp(0.0, 1.0)).round() as usize).min(self.local_cap)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrafficEventKind { Spawned, Despawned, Braked, Honked, Swerved, ReachedIntersection }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficEvent { pub vehicle_id: u32, pub kind: TrafficEventKind, pub position: Vec3 }

/// traffic16: render camera for spawn/despawn (no popping in view). Half-angles in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficView {
    pub position: Vec3,
    pub forward: Vec3,
    pub horizontal_half_fov: f32,
    pub vertical_half_fov: f32,
}

impl TrafficView {
    /// `point` inside the view cone widened by `margin` radians (behind the camera = false).
    pub fn contains(&self, point: Vec3, margin: f32) -> bool {
        let to = point - self.position;
        let d = to.length();
        if !d.is_finite() || d < 0.001 { return true; }
        let fwd = self.forward.normalize_or(Vec3::NEG_Z);
        let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
        let up = right.cross(fwd).normalize_or(Vec3::Y);
        let dir = to / d;
        let depth = dir.dot(fwd);
        if depth <= 0.0 { return false; }
        let h = dir.dot(right).abs().atan2(depth);
        let v = dir.dot(up).abs().atan2(depth);
        h <= self.horizontal_half_fov + margin && v <= self.vertical_half_fov + margin
    }
}

/// cops147 AMBVIS147 (#256, default ON, =0 old): no despawn of a car inside the view cone within 80 m (GUESSED radius).
pub fn ambvis147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AMBVIS147").map(|v| v.trim() != "0").unwrap_or(true))
}

/// traffic16: a car-sized box at `p` is hidden from the camera: outside the view, or a wall between.
fn hidden<G: Ground>(view: Option<&TrafficView>, ground: &G, p: Vec3) -> bool {
    let Some(v) = view else { return true };
    if !v.contains(p, 0.12) { return true; }
    // Occluded: both the roof and the car centre are behind collision (buildings) seen from the eye.
    [p + Vec3::Y * 1.6, p + Vec3::Y * 0.6].iter().all(|&t| {
        let to = t - v.position;
        let d = to.length();
        d > 1.0 && ground.raycast(v.position, to / d, d - 2.5).is_some()
    })
}

/// Asset selection is intentionally an adapter.  A concrete executable uses
/// `sr_vehicle::spawn_list`, loads the selected `.car_xbox2`, and returns the
/// assembled model plus its `HandlingParams` here.
pub trait VehicleFactory {
    fn make(&mut self, resource_hint: Option<&str>, position: Vec3, heading: Vec3)
        -> Result<(Car, HandlingParams, String), String>;
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrafficObservation { pub id: u32, pub position: Vec3, pub forward: Vec3, pub speed: f32, pub length: f32 }

pub struct TrafficCar {
    pub id: u32,
    pub resource: String,
    pub model: Car,
    pub sim: VehicleSim,
    pub damage: VehicleDamage,
    pub edge: usize,
    pub progress: f32,
    pub lane: u8,
    pub target_speed: f32,
    pub blocked_time: f32,
    pub lane_timer: f32,
    pub protected: bool,
    pub hijacked: bool,
    /// adopt7: upcoming lane edges after `edge` (pure-pursuit look-ahead path).
    pub route: Vec<usize>,
    /// adopt7: seconds spent nearly stopped without a car ahead.
    pub stuck_time: f32,
    /// traffic16: chassis height above the road at rest (kinematic far-car mode).
    pub ride: f32,
    /// traffic16: driven along the lane without physics (far from the player, unseen).
    pub kinematic: bool,
    /// traffic17: smoothed steering command (no zig-zag from frame-to-frame target jumps).
    pub steer: f32,
    /// traffic17: lateral offset from the lane when the car went kinematic (decays to 0, no snap).
    pub kin_off: Vec3,
    /// traffic17: junction cluster this car is approaching / holding (right-of-way), usize::MAX = none.
    pub junction: usize,
    /// traffic17: the route ends here (dead end): brake to a stop, recycled when hidden.
    pub dead_end: bool,
    /// traffic17: braking for a junction another car holds.
    pub waiting: bool,
    /// traffic17: seconds spent waiting at the current junction (gives up after 5 s - no gridlock).
    pub wait_t: f32,
    /// traffic18 (debug): speed wanted last step and what limited it: 0 none, 1 curve, 2 junction wait, 3 car/ped ahead, 4 dead end, 5 behind.
    pub dbg_desired: f32,
    pub dbg_limit: u8,
    /// traffic18 (debug): id of the thing ahead (car id, 0 = player, u32::MAX = ped).
    pub dbg_ahead: u32,
    /// traffic18: seconds a physics car wanted to move but did not.
    pub unstuck_t: f32,
    /// traffic22: lateral offset (m, + = path normal (dir.z, 0, -dir.x)) to drive around a ped / the player
    /// standing in the lane, and seconds it is held (retail cars honk, then go around - no endless queue).
    pub avoid: f32,
    pub avoid_hold: f32,
    /// traffic24: seconds left fleeing (gunfire / explosion / hit by the player): faster, shorter gaps,
    /// no junction waits, honks; `panic_from` = where the danger was.
    pub panic_t: f32,
    pub panic_from: Vec3,
    /// traffic24 (debug): last separate() pass touched this car: 1 = another AI car, 2 = a solid box (player / parked car).
    pub dbg_sep: u8,
    /// traffic24 (debug): last kinematic step: 0 moved, 1 no ground (held), 2 lane heading zero (route end), 3 no route point.
    pub dbg_kin: u8,
    /// traffic24 (debug): kinematic step speed in / out and the distance moved (m).
    pub dbg_v: [f32; 3],
    /// traffic24 (debug): frame counter of the last step_cars visit.
    pub dbg_frame: u32,
    /// traffic25: lateral move-over (m, same sign as `avoid`) to pass parked cars that stand close to the lane.
    pub nudge: f32,
    /// traffic25 (debug): [speed at loop start, v set last kinematic step, dt, brake-limit hits].
    pub dbg_t25: [f32; 4],
}

/// traffic17: drive-quality numbers over the current cars (`TrafficDirector::metrics`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DriveMetrics {
    pub cars: usize,
    pub kinematic: usize,
    /// metres from the lane centre line (current edge, the junction gap or the next edge).
    pub lane_err_avg: f32,
    pub lane_err_max: f32,
    /// degrees between the car's heading and the lane direction there.
    pub head_err_avg: f32,
    pub head_err_max: f32,
    /// cars more than 45 degrees off their lane direction (e.g. standing across the road).
    pub across: usize,
    /// cars more than 2 m off the lane centre.
    pub off_lane: usize,
    pub avg_speed: f32,
    pub stuck: usize,
    pub waiting_junction: usize,
    /// traffic18: cars braking for something ahead / stopped at a dead end / slower than 2 m/s.
    pub blocked: usize,
    pub dead_end: usize,
    pub slow: usize,
}

/// traffic17: event counters since start (`TrafficDirector::tally`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DriveTally {
    pub resnaps: u32,
    pub dead_ends: u32,
    pub switches: u32,
    pub switch_jump_max: f32,
    pub spin_max: f32,
    pub junction_waits: u32,
    /// traffic22: times a car started driving around a ped / the player in its lane.
    pub avoids: u32,
    /// traffic24: cars that started fleeing (gunfire / explosions / hits).
    pub panics: u32,
    /// traffic24: kinematic steps with no ground under the lane point (kept riding at the current height).
    pub noground: u32,
    /// traffic24: kinematic steps with no ground under lane or car at all (far cars).
    pub noground_far: u32,
    pub join_kept: u32,
    pub join_lost: u32,
    pub lanes_fitted: u32,
    pub lanes_unfit: u32,
    pub fit_ms_max: f32,
    /// roads54: kinematic steps that skipped a top > 0.5 m above the road (prop / pile in the lane).
    pub step_skips54: u32,
}

impl TrafficCar {
    pub fn position(&self) -> Vec3 { self.sim.position }
    pub fn rotation(&self) -> Quat { self.sim.rotation }
    pub fn observation(&self) -> TrafficObservation {
        TrafficObservation { id: self.id, position: self.position(), forward: self.sim.forward(),
            speed: self.sim.velocity.length(), length: (self.model.bbox_max.z - self.model.bbox_min.z).abs().max(2.0) }
    }
    pub fn damage_bullet(&mut self, amount: f32, at: Vec3) -> DamageOutcome { self.damage.on_bullet_hit(amount, at) }
    pub fn damage_collision(&mut self, impulse: f32, at: Vec3) -> DamageOutcome { self.damage.on_collision_impulse(impulse, at) }
    pub fn is_wreck(&self) -> bool { self.damage.render_state().destroyed }
}

#[derive(Clone, Copy, Debug)]
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 { self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (self.0 >> 32) as u32 }
    fn unit(&mut self) -> f32 { self.next() as f32 / u32::MAX as f32 }
    fn choose(&mut self, n: usize) -> usize { if n == 0 { 0 } else { (self.next() as usize) % n } }
}

pub struct TrafficDirector {
    /// traffic24 (debug): step_cars calls.
    pub step_frame: u32,
    pub config: TrafficConfig,
    pub density: Density,
    pub graphs: HashMap<String, std::sync::Arc<LaneGraph>>,
    pub graph: LaneGraph,
    /// adopt7: outgoing edges per node of `graph`.
    outgoing: Vec<Vec<usize>>,
    pub cars: Vec<TrafficCar>,
    events: Vec<TrafficEvent>,
    dirty: bool,
    spawn_timer: f32,
    next_id: u32,
    rng: Rng,
    /// people15 (perf): last update's cost in ms: [lane graph rebuild, car physics (VehicleSim::step), whole update].
    pub prof: [f32; 3],
    /// traffic16: join the chunk graphs on a worker thread (true) or inline (false, tests).
    pub threaded: bool,
    /// traffic16: run `sanitize_graph` on each chunk graph (on the worker) before the join.
    pub sanitize_inputs: bool,
    /// traffic16: ms the worker spent on the last join (for logs).
    pub last_join_ms: f32,
    /// traffic16: other things cars must not drive into (peds, mission NPCs), refreshed each frame by the exe.
    pub obstacles: Vec<Vec3>,
    /// traffic124 CARSEE124 (#116): the on-foot player's velocity (set by the exe; ZERO in a car) - cars also brake for where he walks to.
    pub player_vel124: Vec3,
    /// veh21: other solid car boxes (player car, parked physics cars): (centre, rotation, half extents), set by the game each frame.
    pub solid_boxes: Vec<(Vec3, Quat, Vec3)>,
    /// veh21: overlap fixes since start: (count, deepest m).
    pub sep_stats: (u32, f32),
    /// traffic16: camera this frame (None = headless: radius rules only).
    pub view: Option<TrafficView>,
    worker: Option<JoinWorker>,
    join_gen: u64,
    join_pending: bool,
    /// traffic17: counters for logs/tests.
    pub tally: DriveTally,
    /// traffic17: junction cluster per node of `graph` (usize::MAX = not a junction) and cluster centres.
    junction_of: Vec<usize>,
    junction_centre: Vec<Vec3>,
    /// traffic17: right-of-way: cluster -> (owner car id, entry edge, seconds held).
    reservations: HashMap<usize, (u32, usize, f32)>,
    /// bugs143 JUNC143 (#219): right-of-way by turn lanes (retail network only).
    pub junc143: crate::junc143::Control,
    /// traffic17: lanes fitted to the road (curb raycasts): original end points -> fitted polyline.
    fitted: HashMap<(i32, i32, i32, i32), Vec<Vec3>>,
    /// traffic17: per edge of `graph`: original (unfitted) end points, and 0 = not fitted, 1 = queued, 2 = done.
    orig_ends: Vec<[Vec3; 2]>,
    fit_done: Vec<u8>,
    fit_queue: Vec<usize>,
    /// traffic18: lane being fitted a few sample points per frame (budgeted; was one whole lane = up to 28 ms).
    fit_job: Option<FitJob>,
    /// traffic18: lanes whose fit failed (junctions/plazas) - not retried after every chunk join.
    unfit: HashSet<(i32, i32, i32, i32)>,
    /// traffic17: ms per frame for lane fitting (headless demo can use more).
    pub fit_budget_ms: f32,
    /// traffic19: road-surface masks (collision textures) of the resident chunks, set by the exe.
    pub masks: crate::road_mask::RoadMasks,
    /// traffic19: the exe builds masks (lanes are fitted only once their chunk's mask is in).
    pub mask_wait: bool,
    /// traffic19: per edge of `graph`: 0 = not classified yet, 1 = on the asphalt, 2 = runs over sidewalk /
    /// plaza / grass (never routed or spawned on).
    pub offroad: Vec<u8>,
    /// traffic19: ground-truth drive quality accumulated over time (`truth_line`).
    pub truth: Truth,
    truth_t: f32,
    /// traffic19 (debug): floor texture under cars counted as on the sidewalk / grass.
    pub off_tex: HashMap<String, u32>,
    /// coord34: cars driving to a goal (police response) and cars halted where they pulled up.
    pub pursue34: HashMap<u32, pursuit34::Pursuit34>,
    pub halt34: HashSet<u32>,
    /// bugs143 FENCE143 (#222): chasing police cars with a wall / solid fence on the straight line to the player: stay on the lanes.
    pub no_direct143: HashSet<u32>,
    /// car132 KILL158T132 (#158): cars whose driver was shot dead in the seat: no throttle / brake / steer (coast, GUESSED retail).
    pub dead158: HashSet<u32>,
}

// coord34: police response cars (spawn on a lane out of sight, route to the player, pull up).
#[path = "pursuit34.rs"]
pub mod pursuit34;

/// traffic19: ground truth from the road masks, sampled every 0.5 s per car (cumulative).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Truth {
    pub samples: u32,
    /// car centre on sidewalk / plaza (Walk) or grass (Yard).
    pub on_walk: u32,
    pub on_yard: u32,
    /// a wheel corner (front/rear +-0.9 m) off the asphalt.
    pub wheel_off: u32,
    pub no_data: u32,
    /// two-way road (>= 6.5 m): car centre on the LEFT half for its heading.
    pub wrong_side: u32,
    pub two_way: u32,
    /// sum of |offset from the ideal lane centre| (m) over two_way samples.
    pub lane_off_sum: f32,
    /// heading vs lane direction > 120 degrees (driving against the lane).
    pub against: u32,
    pub head_err_sum: f32,
    pub head_n: u32,
    /// edges marked off-road / fitted with the mask.
    pub offroad_edges: u32,
    pub mask_fits: u32,
}

/// traffic18: an incremental lane fit (sample points of edge `e`, offsets found so far).
struct FitJob { e: usize, pts: Vec<Vec3>, ds: Vec<Option<f32>> }

/// traffic16: lane-graph join worker (the 20-30 ms LaneGraph::join is off the main thread).
struct JoinWorker {
    tx: std::sync::mpsc::Sender<JoinJob>,
    rx: std::sync::mpsc::Receiver<JoinResult>,
}
struct JoinJob {
    generation: u64,
    /// traffic20: one retail network graph: use it as is (no join / node merge).
    raw: bool,
    graphs: Vec<(String, std::sync::Arc<LaneGraph>)>,
    sanitize: bool,
    /// traffic17: + [first, last] point of the car's edge and of each route edge (keeps the route across joins).
    cars: Vec<(u32, Vec3, Vec3, Vec<[Vec3; 2]>)>,
}
struct JoinResult {
    generation: u64,
    graph: LaneGraph,
    outgoing: Vec<Vec<usize>>,
    snaps: Vec<(u32, Option<(usize, f32, Vec<usize>, bool)>)>,
    junction_of: Vec<usize>,
    junction_centre: Vec<Vec3>,
    net143: crate::junc143::Net, // bugs143
    ms: f32,
}

/// traffic16: outgoing edge ids per node.
fn build_outgoing(graph: &LaneGraph) -> Vec<Vec<usize>> {
    let mut outgoing = vec![Vec::new(); graph.nodes.len()];
    for e in &graph.edges {
        if let Some(o) = outgoing.get_mut(e.from) { o.push(e.id); }
    }
    outgoing
}

/// traffic16: the join itself (worker thread or inline). `cache` keeps the sanitized copy per input Arc.
fn run_join(job: JoinJob, cache: &mut HashMap<usize, (std::sync::Arc<LaneGraph>, std::sync::Arc<LaneGraph>)>) -> JoinResult {
    let t0 = std::time::Instant::now();
    let mut graphs = job.graphs;
    graphs.sort_by(|a, b| a.0.cmp(&b.0));
    // traffic20: the retail network is one city-wide graph with exact shared end points: no join.
    if job.raw && graphs.len() == 1 { let g = (*graphs[0].1).clone(); return finish_join(job.generation, g, job.cars, t0); }
    let mut inputs: Vec<std::sync::Arc<LaneGraph>> = Vec::with_capacity(graphs.len());
    let mut live = HashSet::new();
    for (_, g) in &graphs {
        if job.sanitize {
            let key = std::sync::Arc::as_ptr(g) as usize;
            live.insert(key);
            let clean = cache.entry(key).or_insert_with(|| (g.clone(), std::sync::Arc::new(crate::sr1_lanes::sanitize_graph((**g).clone())))).1.clone();
            inputs.push(clean);
        } else {
            inputs.push(g.clone());
        }
    }
    if job.sanitize { cache.retain(|k, _| live.contains(k)); }
    let graph = LaneGraph::join(inputs.iter().map(|g| (**g).clone()), 2.0);
    finish_join(job.generation, graph, job.cars, t0)
}

/// traffic20: split out of run_join (shared by the raw retail path).
fn finish_join(generation: u64, graph: LaneGraph, cars: Vec<(u32, Vec3, Vec3, Vec<[Vec3; 2]>)>, t0: std::time::Instant) -> JoinResult {
    let outgoing = build_outgoing(&graph);
    // traffic17: keep each car on the SAME lane (edges keep their polylines through the join; only ids change).
    // Old code re-snapped to the nearest lane and, failing that, to the nearest lane in ANY direction ->
    // cars flipped onto the opposite / crossing lane and turned across the road after every chunk join.
    let mut by_key: HashMap<(i32, i32, i32, i32), usize> = HashMap::with_capacity(graph.edges.len());
    for e in &graph.edges {
        if let (Some(a), Some(b)) = (e.polyline.first(), e.polyline.last()) { by_key.entry(edge_key(*a, *b)).or_insert(e.id); }
    }
    let snaps = cars.iter().map(|(id, p, f, keys)| {
        let mapped: Vec<usize> = keys.iter().map_while(|k| by_key.get(&edge_key(k[0], k[1])).copied()).collect();
        let snap = match mapped.split_first() {
            Some((&e, rest)) => Some((e, project_along(&graph.edges[e].polyline, *p).0, rest.to_vec(), true)),
            None => nearest_lane_heading(&graph, *p, *f).map(|(e, a)| (e, a, Vec::new(), false)),
        };
        (*id, snap)
    }).collect();
    let (junction_of, junction_centre) = junction_clusters(&graph, &outgoing);
    let net143 = if RETAIL.load(std::sync::atomic::Ordering::Relaxed) { crate::junc143::Net::build(&graph) } else { Default::default() }; // bugs143 JUNC143 (built with the switch off too: the jam log counts cars in the box)
    JoinResult { generation, graph, outgoing, snaps, junction_of, junction_centre, net143, ms: t0.elapsed().as_secs_f32() * 1000.0 }
}

impl JoinWorker {
    fn spawn() -> Option<Self> {
        let (tx, job_rx) = std::sync::mpsc::channel::<JoinJob>();
        let (res_tx, rx) = std::sync::mpsc::channel::<JoinResult>();
        std::thread::Builder::new().name("traffic-join".into()).spawn(move || {
            let mut cache = HashMap::new();
            while let Ok(mut job) = job_rx.recv() {
                // Only the newest queued job matters.
                while let Ok(newer) = job_rx.try_recv() { job = newer; }
                if res_tx.send(run_join(job, &mut cache)).is_err() { return; }
            }
        }).ok()?;
        Some(Self { tx, rx })
    }
}

impl Default for TrafficDirector { fn default() -> Self { Self::new(TrafficConfig::default(), Density::default()) } }

/// traffic20: the director drives on the retail SR1 lane network (`retail_net`), set by the exe.
pub static RETAIL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn yaw_quat(h: Vec3) -> Quat {
    let h = Vec3::new(h.x, 0.0, h.z).normalize_or_zero();
    if h == Vec3::ZERO { Quat::IDENTITY } else { Quat::from_rotation_y(h.x.atan2(h.z)) }
}

impl TrafficDirector {
    pub fn new(config: TrafficConfig, density: Density) -> Self {
        Self { step_frame: 0, config, density, graphs: HashMap::new(), graph: LaneGraph::default(), outgoing: Vec::new(), cars: Vec::new(),
            events: Vec::new(), dirty: false, spawn_timer: 0.0, next_id: 1, rng: Rng(0x5341_494e_5453_524f), prof: [0.0; 3],
            threaded: true, sanitize_inputs: false, last_join_ms: 0.0, obstacles: Vec::new(), player_vel124: Vec3::ZERO /* traffic124 */, solid_boxes: Vec::new(), sep_stats: (0, 0.0), view: None, worker: None, join_gen: 0, join_pending: false, // traffic16
            tally: DriveTally::default(), junction_of: Vec::new(), junction_centre: Vec::new(), reservations: HashMap::new(), junc143: Default::default(),
            fitted: HashMap::new(), orig_ends: Vec::new(), fit_done: Vec::new(), fit_queue: Vec::new(), fit_budget_ms: 1.0, masks: Default::default(), mask_wait: false, offroad: Vec::new(), truth: Truth::default(), truth_t: 0.0, off_tex: HashMap::new(), fit_job: None, unfit: HashSet::new(), pursue34: HashMap::new(), halt34: HashSet::new(), no_direct143: HashSet::new(), dead158: HashSet::new() } // traffic17 (traffic18: budget 1.0, fit_job, unfit)
    }

    /// Parse a chunk and add its lanes (prefer `set_graph` with a graph built off the main thread).
    pub fn load_chunk(&mut self, name: impl Into<String>, bytes: &[u8]) -> Result<bool, String> {
        let name = name.into();
        match LaneGraph::from_chunk(bytes) {
            Ok(g) => { self.graphs.insert(name, std::sync::Arc::new(g)); self.dirty = true; Ok(true) }
            Err(crate::lane_graph::LaneError::MissingVehicleMesh) => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }
    /// adopt7: add a chunk's lane graph built by the world streamer.
    pub fn set_graph(&mut self, name: impl Into<String>, graph: std::sync::Arc<LaneGraph>) {
        self.graphs.insert(name.into(), graph);
        self.dirty = true;
    }
    pub fn unload_chunk(&mut self, name: &str) -> bool { let r = self.graphs.remove(name).is_some(); self.dirty |= r; r }
    /// traffic16: hand a changed chunk set to the join worker; swap the joined graph in when it is ready
    /// (the main thread never runs LaneGraph::join; `threaded = false` joins inline).
    pub fn rebuild_if_needed(&mut self) {
        if self.dirty && !self.join_pending {
            self.join_gen += 1;
            let job = JoinJob {
                generation: self.join_gen,
                graphs: self.graphs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                sanitize: self.sanitize_inputs && !RETAIL.load(std::sync::atomic::Ordering::Relaxed),
                raw: RETAIL.load(std::sync::atomic::Ordering::Relaxed), // traffic20
                cars: self.cars.iter().map(|c| {
                    let keys = std::iter::once(c.edge).chain(c.route.iter().copied()).map_while(|e| self.orig_ends.get(e).copied()).collect();
                    (c.id, c.sim.position, c.sim.forward().with_y(0.0).normalize_or_zero(), keys)
                }).collect(),
            };
            self.dirty = false;
            if self.threaded && self.worker.is_none() { self.worker = JoinWorker::spawn(); }
            match &self.worker {
                Some(w) if self.threaded => match w.tx.send(job) {
                    Ok(()) => self.join_pending = true,
                    Err(e) => { self.worker = None; let r = run_join(e.0, &mut HashMap::new()); self.apply_join(r); }
                },
                _ => { let r = run_join(job, &mut HashMap::new()); self.apply_join(r); }
            }
        }
        if self.join_pending {
            let got = self.worker.as_ref().map(|w| w.rx.try_recv());
            match got {
                Some(Ok(r)) => { self.join_pending = false; if r.generation == self.join_gen { self.apply_join(r); } else { self.dirty = true; } }
                Some(Err(std::sync::mpsc::TryRecvError::Empty)) => {}
                _ => { self.join_pending = false; self.worker = None; self.dirty = true; }
            }
        }
    }
    /// traffic16: blocking variant (screenshot demo / tests): wait until the joined graph is current.
    pub fn rebuild_blocking(&mut self, timeout: std::time::Duration) {
        let t0 = std::time::Instant::now();
        loop {
            self.rebuild_if_needed();
            if !self.dirty && !self.join_pending { return; }
            if t0.elapsed() > timeout { return; }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    fn apply_join(&mut self, r: JoinResult) {
        let old = (std::mem::replace(&mut self.graph, r.graph), std::mem::replace(&mut self.outgoing, r.outgoing));
        // traffic16: freeing 30k old lane polylines took ~4 ms on the main thread.
        if self.threaded { let _ = std::thread::Builder::new().name("traffic-drop".into()).spawn(move || drop(old)); }
        self.last_join_ms = r.ms;
        self.junction_of = r.junction_of;
        self.junction_centre = r.junction_centre;
        self.reservations.clear();
        self.junc143.reset(r.net143); // bugs143
        // traffic17: lanes keep their road fit across joins.
        self.orig_ends = self.graph.edges.iter().map(|e| [e.polyline.first().copied().unwrap_or(Vec3::ZERO), e.polyline.last().copied().unwrap_or(Vec3::ZERO)]).collect();
        self.fit_done = vec![0; self.graph.edges.len()];
        self.offroad = vec![0; self.graph.edges.len()]; // traffic19
        self.fit_queue.clear();
        if RETAIL.load(std::sync::atomic::Ordering::Relaxed) {
            // traffic20: retail lanes ARE the lane centres: never fitted / shifted, never classified off-road.
            self.fit_done = vec![3; self.graph.edges.len()];
            self.offroad = vec![1; self.graph.edges.len()];
        }
        self.fit_job = None; // traffic18: edge ids changed
        for (i, k) in self.orig_ends.iter().enumerate() {
            let key = edge_key(k[0], k[1]);
            if let Some(f) = self.fitted.get(&key) { self.graph.edges[i].polyline = f.clone(); self.fit_done[i] = 3; }
            else if self.unfit.contains(&key) { self.fit_done[i] = 2; } // traffic18
        }
        if self.fitted.len() > 20_000 { self.fitted.clear(); }
        if self.unfit.len() > 20_000 { self.unfit.clear(); }
        let mut snaps: HashMap<u32, Option<(usize, f32, Vec<usize>, bool)>> = r.snaps.into_iter().collect();
        for c in &mut self.cars {
            let snap = match snaps.remove(&c.id) {
                Some(s) => s,
                // spawned while the worker ran (rare): nearest lane going our way (traffic17: never any direction).
                None => nearest_lane_heading(&self.graph, c.sim.position, c.sim.forward().with_y(0.0).normalize_or_zero()).map(|(e, a)| (e, a, Vec::new(), false)),
            };
            let kept = snap.as_ref().is_some_and(|s| s.3);
            match snap {
                Some((e, along, route, _)) => {
                    // a kinematic car may sit in the junction gap past its edge end: keep that progress.
                    if !(c.kinematic && kept) { c.progress = along; }
                    c.edge = e; c.route = route;
                }
                None => { c.edge = usize::MAX; c.route.clear(); }
            }
            c.junction = usize::MAX;
            c.dead_end = false;
            if kept { self.tally.join_kept += 1; } else { self.tally.join_lost += 1; }
        }
    }
    /// traffic24: danger at `at` (gunfire, explosion): cars within `radius` flee for up to `seconds`
    /// (retail ambient drivers speed off; closer = longer). Returns how many cars started fleeing.
    pub fn alarm(&mut self, at: Vec3, radius: f32, seconds: f32) -> usize {
        let mut n = 0;
        for c in &mut self.cars {
            if c.hijacked || c.is_wreck() { continue; }
            let d = c.sim.position.distance(at);
            if d > radius { continue; }
            let t = seconds * (1.0 - 0.5 * d / radius.max(1.0));
            if c.panic_t <= 0.0 { n += 1; self.events.push(TrafficEvent { vehicle_id: c.id, kind: TrafficEventKind::Honked, position: c.sim.position }); }
            c.panic_t = c.panic_t.max(t);
            c.panic_from = at;
        }
        self.tally.panics += n as u32;
        n
    }

    pub fn take_events(&mut self) -> Vec<TrafficEvent> { std::mem::take(&mut self.events) }
    pub fn observations(&self) -> Vec<TrafficObservation> { self.cars.iter().map(TrafficCar::observation).collect() }
    pub fn car(&self, id: u32) -> Option<&TrafficCar> { self.cars.iter().find(|c| c.id == id) }
    pub fn car_mut(&mut self, id: u32) -> Option<&mut TrafficCar> { self.cars.iter_mut().find(|c| c.id == id) }
    pub fn set_hijacked(&mut self, id: u32, value: bool) -> bool { if let Some(c) = self.car_mut(id) { c.hijacked = value; c.protected = value; true } else { false } }
    /// adopt7: remove every car (teleport / menu).
    pub fn clear(&mut self) { self.cars.clear(); }

    /// drive178 JAM178 (#316): a script-driven mission car stands behind an ambient car ('jams' = blocking car box, mission car,
    /// its direction, seconds). The driver in the way clears the lane: one going the same way drives on (no stop line, as when
    /// fleeing), any other edges to the nearer free side of the road; a blocker nobody can see is recycled after 4 s.
    /// GUESSED (how retail clears a scripted driver's road is not decoded). Returns log lines.
    pub fn yield178<G: Ground>(&mut self, jams: &[(Vec3, Vec3, Vec3, f32)], dt: f32, ground: &G) -> Vec<String> {
        let mut out = Vec::new();
        for &(at, me, dir, secs) in jams {
            let dir = dir.with_y(0.0).normalize_or_zero();
            let Some(i) = self.cars.iter().position(|c| !c.hijacked && !self.pursue34.contains_key(&c.id) && (c.sim.position - at).with_y(0.0).length() < 2.5 && (c.sim.position.y - at.y).abs() < 3.0) else {
                if secs % 2.0 < dt { out.push(format!("jam178: blocked {secs:.0} s at {me:.0} by a car that is not ambient traffic at {at:.0}")); }
                continue;
            };
            let gone = secs > 4.0 && hidden(self.view.as_ref(), ground, self.cars[i].sim.position);
            if gone {
                let c = self.cars.swap_remove(i);
                out.push(format!("jam178: blocker {} {} out of sight - recycled after {secs:.0} s", c.id, c.resource));
                self.events.push(TrafficEvent { vehicle_id: c.id, kind: TrafficEventKind::Despawned, position: c.sim.position });
                self.halt34.remove(&c.id); self.dead158.remove(&c.id);
                continue;
            }
            let half_me = 1.3;
            let others: Vec<(u32, Vec3)> = self.cars.iter().map(|o| (o.id, o.sim.position)).collect();
            let c = &mut self.cars[i];
            let fwd = c.sim.forward().with_y(0.0).normalize_or_zero();
            let same = fwd.dot(dir) > 0.5;
            if secs % 2.0 < dt { out.push(format!("jam178: {} s at {me:.0}: {} {} ({}, junction wait {}, behind {}) clears the lane", secs as u32, c.id, c.resource, if same { "same way" } else { "in the way" }, c.waiting, c.dbg_ahead)); }
            if same && secs < 5.0 { c.panic_t = c.panic_t.max(1.5); c.panic_from = me; continue; }
            // sideways out of the corridor of the mission car
            let right = Vec3::new(dir.z, 0.0, -dir.x);
            let lat = (c.sim.position - me).dot(right);
            let half = (c.model.bbox_max - c.model.bbox_min) * 0.5;
            let reach = (c.sim.rotation * Vec3::X).with_y(0.0).dot(right).abs() * half.x + (c.sim.rotation * Vec3::Z).with_y(0.0).dot(right).abs() * half.z;
            if lat.abs() > reach + half_me + 0.2 { continue; }
            let free = |s: f32| ground.raycast(c.sim.position + Vec3::Y * 0.3, right * s, reach + 1.0).is_none()
                && !others.iter().any(|o| o.0 != c.id && { let d = (o.1 - c.sim.position).with_y(0.0); d.length() < reach + 2.6 && d.dot(right * s) > 0.8 });
            let first = if lat >= 0.0 { 1.0 } else { -1.0 };
            let Some(s) = [first, -first].into_iter().find(|s| free(*s)) else { continue };
            let step = right * s * (1.4 * dt); // GUESSED speed of edging over
            let to = c.sim.position + step;
            if let Some(h) = ground.raycast(to + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0) && ((to.y + 1.5 - h.distance) - (c.sim.position.y - c.ride)).abs() < 0.45 {
                c.sim.position = to;
                c.kin_off += step;
                c.stuck_time = 0.0;
            }
        }
        out
    }

    /// Update all ambient cars.  `player` is engine-space.  `factory` is only
    /// called for cars that passed all road, gap, density and radius checks.
    pub fn update<G: Ground, F: VehicleFactory>(&mut self, dt: f32, player: Vec3, hour: f32,
        ground: &G, factory: &mut F) {
        let t0 = std::time::Instant::now(); // people15 (perf)
        self.prof = [0.0; 3];
        self.rebuild_if_needed();
        self.prof[0] = t0.elapsed().as_secs_f32() * 1000.0;
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        self.spawn_timer -= dt; // motion13: keep the overshoot so the spawn RATE is the same at any fps
        self.despawn(player, ground);
        let k53 = if self.config.density_scale.is_finite() { self.config.density_scale.clamp(0.0, 2.0) } else { 1.0 }; // gfx53
        let target = if k53 == 1.0 { self.density.target(hour).min(self.config.max_cars) } else { ((self.density.target(hour) as f32 * k53).round() as usize).min(((self.config.max_cars as f32) * k53.max(1.0)).round() as usize) }; // gfx53: menu density (cap grows with it)
        if self.spawn_timer <= 0.0 && self.cars.len() < target { self.spawn_one(player, ground, factory); self.spawn_timer = (self.spawn_timer + self.config.spawn_cooldown).max(0.0); } else { self.spawn_timer = self.spawn_timer.max(0.0); }
        self.t25_drift("pre-update");
        self.step_cars(dt, player, ground);
        self.t25_drift("after-step");
        self.separate(player); // veh21: AI cars never overlap each other / the player's or parked cars
        self.t25_drift("after-separate");
        self.truth_t += dt; // traffic19
        if self.truth_t >= 0.5 { self.truth_t = 0.0; self.sample_truth(player); }
        let budget = self.fit_budget_ms;
        self.fit_pending(ground, budget); // traffic17
        self.prof[2] = t0.elapsed().as_secs_f32() * 1000.0;
    }

    /// traffic25 (debug): kinematic cars whose forward speed changed since the kinematic step set it.
    fn t25_drift(&self, at: &str) {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if N.load(std::sync::atomic::Ordering::Relaxed) > 400 { return; } // world26: 120 -> 400
        for c in &self.cars {
            if !c.kinematic || c.dbg_t25[3] < 5.0 || c.dbg_t25[1] > 1.0 { continue; }
            let fs = c.sim.forward_speed();
            if (fs - c.dbg_t25[1]).abs() > 0.004 {
                N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                eprintln!("traffic25 drift {at}: car {} fs {:.3} set {:.3} vel {:.3?} fwd {:.3?} up {:.2} pos {:.1?} sep {} partner {:.0}", c.id, fs, c.dbg_t25[1], c.sim.velocity, c.sim.forward(), c.sim.up().y, c.sim.position, c.dbg_sep, c.dbg_t25[2]); // world26: + sep/partner
            }
        }
    }

    fn spawn_one<G: Ground, F: VehicleFactory>(&mut self, player: Vec3, ground: &G, factory: &mut F) {
        if self.graph.edges.is_empty() { return; }
        let scatter = scatter_on(); // world27
        let mut points = if scatter { self.scatter_points(player) } else { self.graph.spawn_points(player, self.config.spawn_min, self.config.spawn_max) };
        // adopt7: only lanes with somewhere to go, not too steep a road.
        points.retain(|p| self.outgoing.get(self.graph.edges[p.edge].to).is_some_and(|o| !o.is_empty()) && p.heading.y.abs() < 0.3);
        // traffic20: retail network: spawn on road lanes only, never on a junction turn curve / short link.
        if RETAIL.load(std::sync::atomic::Ordering::Relaxed) { points.retain(|p| p.along > 9.0 && !self.graph.nodes.get(self.graph.edges[p.edge].from).is_some_and(|n| n.junction && LaneGraph::polyline_length(&self.graph.edges[p.edge].polyline) < 30.0)); }
        if points.is_empty() { return; }
        for i in (1..points.len()).rev() { let j = self.rng.choose(i + 1); points.swap(i, j); }
        let occupied: Vec<Vec3> = self.cars.iter().map(TrafficCar::position).collect();
        let occ_fwd: Vec<Vec3> = self.cars.iter().map(|c| c.sim.forward().with_y(0.0).normalize_or_zero()).collect(); // world30
        // traffic16: never appear in view (outside the camera cone or behind a building).
        let view = self.view;
        // traffic18: only lanes already fitted to the road (fit_done 3); unfitted candidates are queued for the
        // budgeted fitter (was: a synchronous fit_edge here = up to 28 ms on the main thread per spawn).
        let mut queued = 0;
        let mut found = None;
        let mut scatter_n = 0; // world27
        for p in points.into_iter().take(if scatter { if t28_on() { 260 } else { 160 } } else { 40 }) {
            if road_state(&self.graph, &self.masks, &mut self.offroad, p.edge) == 2 { continue; } // traffic19
            match self.fit_done.get(p.edge).copied() {
                Some(3) => {}
                Some(0) => { if queued < 6 { self.fit_done[p.edge] = 1; self.fit_queue.push(p.edge); queued += 1; } continue; }
                _ => continue,
            }
            if scatter {
                // world27: best of up to 6 valid candidates = the one farthest from every other car (even spread,
                // no clumps); during the initial fill (few cars) a far point (> 90 m) may also be in view.
                let gap = occupied.iter().map(|q| q.distance(p.position)).fold(f32::MAX, f32::min);
                if gap <= 18.0 { continue; }
                // world30: no spawning into a lane right behind / in front of a car going the same way (= the queue).
                if t30_on() {
                    let h = p.heading.with_y(0.0).normalize_or_zero();
                    let close = occupied.iter().zip(&occ_fwd).any(|(q, f)| {
                        if f.dot(h) < 0.7 { return false; }
                        let d = (*q - p.position).with_y(0.0);
                        let along = d.dot(h);
                        (d - h * along).length() < 4.0 && along.abs() < T30_LANE_GAP
                    });
                    if close { continue; }
                }
                let d = p.position.distance(player);
                let initial = self.cars.len() < (self.config.max_cars / 3).max(4);
                let hid = hidden(view.as_ref(), ground, p.position);
                let farvis = t29_on() && t29_farvis() > 0.0 && d >= t29_farvis(); // city29
                if !(hid || initial && d > 90.0 || farvis) { continue; }
                // traffic28: spacing beyond 45 m does not matter (was: farthest gap wins = cars piled at the outer edge).
                let score = if t28_on() { gap.min(45.0) + self.rng.unit() * 5.0 } else { gap.min(200.0) };
                // city29: prefer the roads you look down (camera cone, wide margin): hidden spots there or far down the street in sight.
                let score = if t29_on() && view.is_some_and(|v| v.contains(p.position, 0.25)) { score + if hid { 30.0 } else { 32.0 } } else { score };
                // city29: + the street straight ahead (within ~15 deg of the view line) = the cars you see far down the road.
                let score = if t29_on() && view.is_some_and(|v| { let f = v.forward.with_y(0.0).normalize_or(Vec3::NEG_Z); let t = (p.position - v.position).with_y(0.0); let l = t.length(); l > 1.0 && t.dot(f) / l > 0.966 }) { score + 20.0 } else { score };
                // coord29 (user s29: "more traffic on the highway"): fast lanes (highway, >= 15 m/s) win spawn picks. STILWATER_T29_HWY=0 = off, =<n> = bonus.
                let hwy: f32 = std::env::var("STILWATER_T29_HWY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(35.0);
                let score = if t29_on() && hwy > 0.0 && self.graph.edges.get(p.edge).is_some_and(|e| e.speed_mps >= 15.0) { score + hwy } else { score };
                // world30: spacing first, a small pull toward the view (no funnel onto one road).
                let score = if t30_on() { gap.min(60.0) + self.rng.unit() * 8.0 + if view.is_some_and(|v| v.contains(p.position, 0.25)) { 8.0 } else { 0.0 } } else { score };
                if found.as_ref().is_none_or(|f: &(sr_ai::roads::SpawnPoint, f32)| score > f.1) { found = Some((p, score)); }
                scatter_n += 1;
                if scatter_n >= if t29_on() { 10 } else { 6 } { break; } // city29: best of 10
                continue;
            }
            if occupied.iter().all(|q| q.distance(p.position) > 14.0) && hidden(view.as_ref(), ground, p.position) { found = Some((p, 0.0)); break; }
        }
        let Some((spawn, _)) = found else { return };
        // adopt7: the road must be under the lane point (collision streamed in).
        let mut spawn = spawn;
        if let Some((p, h)) = self.graph.sample_edge(spawn.edge, spawn.along) { spawn.position = p; if h.with_y(0.0) != Vec3::ZERO { spawn.heading = h; } }
        let Some(hit) = ground.raycast(spawn.position + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0) else { return };
        let road = spawn.position + Vec3::Y * (3.0 - hit.distance);
        let Ok((model, params, resource)) = factory.make(None, road, spawn.heading) else { return };
        let hp = params.hitpoints.unwrap_or(4000.0).max(1.0);
        let Ok(damage) = VehicleDamage::new(hp) else { return };
        let mut sim = VehicleSim::new(&model, &params, road);
        sim.tuning.handling53 = sr_vehicle::sim::handling53_ai_on(); // drive53: traffic on the retail-calibrated handling (opt-in)
        // adopt7 (review): same rest height as sr-physics spawn_vehicle (half spring travel).
        let low = sim.wheels.iter().map(|w| w.mount.y - w.radius - w.axle.spring_length.max(0.05) * 0.5).fold(f32::MAX, f32::min);
        let low = if low.is_finite() { low } else { model.bbox_min.y };
        sim.position = road + Vec3::Y * (0.05 - low);
        let ride = 0.05 - low; // traffic16
        sim.rotation = yaw_quat(spawn.heading);
        let speed = self.graph.edges[spawn.edge].speed_mps;
        sim.velocity = sim.forward() * speed * 0.6;
        let id = self.next_id; self.next_id = self.next_id.wrapping_add(1).max(1);
        self.cars.push(TrafficCar { id, resource, model, sim, damage, edge: spawn.edge, progress: spawn.along,
            lane: 0, target_speed: speed, blocked_time: 0.0,
            lane_timer: 0.0, protected: false, hijacked: false, route: Vec::new(), stuck_time: 0.0, ride, kinematic: false,
            steer: 0.0, kin_off: Vec3::ZERO, junction: usize::MAX, dead_end: false, waiting: false, wait_t: 0.0, dbg_desired: 0.0, dbg_limit: 0, dbg_ahead: 0, unstuck_t: 0.0, avoid: 0.0, avoid_hold: 0.0, panic_t: 0.0, panic_from: Vec3::ZERO, dbg_sep: 0, dbg_kin: 0, dbg_v: [0.0; 3], dbg_frame: 0, dbg_t25: [0.0; 4], nudge: 0.0 }); // traffic17 (traffic18: dbg)
        self.events.push(TrafficEvent { vehicle_id: id, kind: TrafficEventKind::Spawned, position: road });
        { let b = ((road.distance(player) / 40.0) as usize).min(5); T28_SPAWN[b].fetch_add(1, std::sync::atomic::Ordering::Relaxed); // traffic28
          if self.view.is_some_and(|v| v.contains(road, 0.0)) { T28_SPAWN[6].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if !hidden(self.view.as_ref(), ground, road) { T28_SPAWN[7].fetch_add(1, std::sync::atomic::Ordering::Relaxed); } } } // city29
    }

    /// world27: spawn candidates spread along every lane (one every 12 m, 9 m clear of the ends) whose point
    /// is spawn_min..SCATTER_MAX from the player (was: one point per lane, its midpoint).
    fn scatter_points(&self, player: Vec3) -> Vec<sr_ai::roads::SpawnPoint> {
        let (rmin, rmax) = (self.config.spawn_min, SCATTER_MAX.max(self.config.spawn_max));
        let mut out = Vec::new();
        for (e, edge) in self.graph.edges.iter().enumerate() {
            let (Some(a), Some(b)) = (edge.polyline.first(), edge.polyline.last()) else { continue };
            let len = LaneGraph::polyline_length(&edge.polyline);
            // cheap reject: the whole lane is farther than rmax (+ half its length)
            let rmax = if t28_on() { T28_FRONT_MAX } else { rmax }; // traffic28
            if a.lerp(*b, 0.5).distance(player) > rmax + len * 0.5 { continue; }
            if len < 20.0 { continue; }
            let mut along = 9.0;
            while along <= len - 9.0 {
                if let Some((p, h)) = self.graph.sample_edge(e, along) {
                    let d = p.distance(player);
                    let rmax = if t28_on() && !t28_front(self.view.as_ref(), p) { T28_BEHIND_MAX } else { rmax }; // traffic28
                    if d >= rmin && d <= rmax { out.push(sr_ai::roads::SpawnPoint { position: p, heading: h, edge: e, along }); }
                }
                along += 12.0;
            }
        }
        out
    }

    fn despawn<G: Ground>(&mut self, player: Vec3, ground: &G) {
        let r2 = self.config.despawn_radius * self.config.despawn_radius;
        let keep2 = self.config.protected_radius * self.config.protected_radius;
        let n_edges = self.graph.edges.len();
        let mut i = 0;
        while i < self.cars.len() { let c = &self.cars[i]; let p = c.position(); let d2 = p.distance_squared(player);
            // adopt7: also recycle cars stuck for long, fallen through the world or on a vanished lane, out of the player's way.
            let lost = !p.is_finite() || c.edge >= n_edges || (c.stuck_time > 8.0 && d2 > keep2) || (c.dead_end && c.stuck_time > 1.5 && d2 > keep2) || (c.stuck_time > 5.0) /* traffic18: stuck near the player too (still only when hidden) */ || (t30_on() && (c.blocked_time > 20.0 || c.wait_t > 20.0) && d2 > 30.0 * 30.0) /* world30: queue followers */ || p.y < -200.0 || c.sim.up().y < 0.2 && d2 > keep2;
            // traffic16: only vanish when the camera cannot see it (or far past the radius).
            // traffic28: view-weighted radius (ahead 250 m, elsewhere 135 m).
            let r2 = if t28_on() { if t28_front(self.view.as_ref(), p) { T28_FRONT_DESPAWN * T28_FRONT_DESPAWN } else { T28_BEHIND_DESPAWN * T28_BEHIND_DESPAWN } } else { r2 };
            let far = d2 > (if t28_on() { T28_FRONT_DESPAWN } else { self.config.despawn_radius } + 80.0).powi(2);
            let want = (d2 > r2 && !c.protected && !c.hijacked) || (lost && !c.hijacked);
            // cops147 AMBVIS147 (#256): within 80 m a car the camera points at never vanishes, even when the occlusion rays
            // say 'hidden' (USER: Freckle Bitches lot 1007 5 -137, cars stuck 5 s at the lot end vanished in plain view).
            let near147 = ambvis147_on() && d2 < 80.0 * 80.0 && self.view.is_some_and(|v| v.contains(p, 0.15));
            if want && (far || !p.is_finite() || (!near147 && hidden(self.view.as_ref(), ground, p))) {
                if d2 < 80.0 * 80.0 && self.view.is_some_and(|v| v.contains(p, 0.0)) { eprintln!("ambvis147: car {} despawned IN VIEW {:.0} m (stuck {:.1} s, lost {lost})", c.id, d2.sqrt(), c.stuck_time); } // cops147 QA log
                let c = self.cars.swap_remove(i); self.events.push(TrafficEvent { vehicle_id: c.id, kind: TrafficEventKind::Despawned, position: p });
                self.pursue34.remove(&c.id); self.halt34.remove(&c.id); self.dead158.remove(&c.id); // coord34 // car132
            } else { i += 1; }
        }
    }

    /// traffic17: fit lane `e` to the real road: at every 4 m cast rays across the lane, find the asphalt
    /// span between the curbs (sidewalks are a step higher) and move the lane to the centre of the
    /// right-hand half (US traffic). The FPBB vehicle navmesh includes sidewalks and its skeleton zig-zags,
    /// so the raw lanes ran along sidewalks / the wrong side. Result cached by the lane's end points.
    fn fit_edge<G: Ground>(&mut self, e: usize, ground: &G) {
        // traffic18: synchronous fit (headless demo / tests) = the incremental steps run to the end.
        if self.fit_done.get(e).copied().unwrap_or(0) >= 2 { return; }
        let Some(mut job) = self.fit_begin(e) else { return };
        while job.ds.len() < job.pts.len() { let d = Self::fit_point(&job.pts, job.ds.len(), job.e, ground, &self.masks); job.ds.push(d); }
        self.fit_finish(job);
    }

    /// traffic18: start fitting lane `e` (sample points every 4 m). None = nothing to fit (marked done).
    fn fit_begin(&mut self, e: usize) -> Option<FitJob> {
        let edge = self.graph.edges.get(e)?;
        if self.fit_done.get(e).copied().unwrap_or(0) >= 2 { return None; }
        // traffic19: wait for the chunk's road mask (asphalt from the collision textures) before fitting.
        if self.mask_wait && edge.polyline.first().is_some_and(|p| self.masks.surface(*p, 3.0).is_none()) {
            if let Some(d) = self.fit_done.get_mut(e) { *d = 0; }
            return None;
        }
        if let Some(d) = self.fit_done.get_mut(e) { *d = 2; }
        let len = LaneGraph::polyline_length(&edge.polyline);
        if len < 2.0 || edge.polyline.len() < 2 { return None; }
        let n = ((len / 4.0).ceil() as usize).max(1);
        let pts: Vec<Vec3> = (0..=n).filter_map(|i| self.graph.sample_edge(e, len * i as f32 / n as f32).map(|x| x.0)).collect();
        if pts.len() < 2 { return None; }
        let m = pts.len();
        Some(FitJob { e, pts, ds: Vec::with_capacity(m) })
    }

    /// traffic18: right-hand offset of the lane centre at sample `i` (49 raycasts across the road).
    fn fit_point<G: Ground>(pts: &[Vec3], i: usize, e: usize, ground: &G, masks: &crate::road_mask::RoadMasks) -> Option<f32> {
        let m = pts.len();
        let right_of = |i: usize| {
            let t = (pts[(i + 1).min(m - 1)] - pts[i.saturating_sub(1)]).with_y(0.0).normalize_or_zero();
            Vec3::new(-t.z, 0.0, t.x) * LANE_RIGHT_SIGN
        };
        const K: i32 = 24; // +-12 m in 0.5 m steps
        let r = right_of(i);
        if r == Vec3::ZERO { return None; }
        let p = pts[i];
        // traffic19: the asphalt span from the road mask (collision textures): exact curbs, also where there is no
        // curb step (driveways, lots, flush gutters). Junction / plaza = no fit here; no mask = curb raycasts.
        if !masks.is_empty() {
            match masks.span(p, r, 12.0) {
                Ok((s0, s1)) => return Self::lane_target(s0, s1, e),
                Err(true) => return None,
                Err(false) => if masks.surface(p, 3.0).is_some() { return None; },
            }
        }
        let hs: Vec<Option<f32>> = (-K..=K).map(|k| {
            let q = p + r * (k as f32 * 0.5);
            ground.raycast(q + Vec3::Y * 4.0, Vec3::NEG_Y, 10.0).map(|h| q.y + 4.0 - h.distance)
        }).collect();
        // flat spans between steps (curbs) / holes
        let mut spans: Vec<(usize, usize, f32)> = Vec::new();
        let mut start = 0usize;
        for k in 0..=hs.len() {
            let brk = k == hs.len() || hs[k].is_none() || (k > start && hs[k - 1].zip(hs[k]).is_none_or(|(a, b)| (a - b).abs() > 0.06));
            if brk {
                if k > start && hs[start].is_some() {
                    let mut v: Vec<f32> = hs[start..k].iter().flatten().copied().collect();
                    v.sort_by(|a, b| a.total_cmp(b));
                    spans.push((start, k - 1, v[v.len() / 2]));
                }
                start = if k < hs.len() && hs[k].is_none() { k + 1 } else { k };
            }
        }
        let wide = |s: &(usize, usize, f32)| (s.1 - s.0) as f32 * 0.5 + 0.5;
        let Some(level) = spans.iter().filter(|s| wide(s) >= 3.0).map(|s| s.2).min_by(|a, b| a.total_cmp(b)) else { return None };
        let centre = K as usize;
        let pick = spans.iter().filter(|s| wide(s) >= 2.5 && s.2 <= level + 0.05)
            .min_by_key(|s| if s.0 <= centre && centre <= s.1 { 0 } else { s.0.abs_diff(centre).min(s.1.abs_diff(centre)) });
        let Some(&(k0, k1, _)) = pick else { return None };
        // a span that runs out of the window is not bounded by curbs (junction / plaza): no fit here.
        if k0 == 0 || k1 == hs.len() - 1 { return None; }
        let (s0, s1) = ((k0 as f32 - K as f32) * 0.5 - 0.25, (k1 as f32 - K as f32) * 0.5 + 0.25);
        Self::lane_target(s0, s1, e)
    }

    /// traffic18/19: lane-centre offset inside the road span [s0, s1] (right-hand traffic).
    fn lane_target(s0: f32, s1: f32, e: usize) -> Option<f32> {
        let w = s1 - s0;
        if !(3.0..=24.0).contains(&w) { return None; }
        // traffic18: narrow two-way streets (4.5-6.5 m) keep right too (was: centre = head-on with oncoming cars).
        let target = if w < 4.5 { (s0 + s1) * 0.5 } else if w < 6.5 { s1 - w * 0.25 } else {
            let half = w * 0.5;
            // two lanes per direction on wide roads: inner or outer one per lane id (variety).
            if half >= 6.0 { s1 - half * if e % 2 == 0 { 0.25 } else { 0.75 } } else { s1 - half * 0.5 }
        };
        Some(target.clamp(-8.0, 8.0))
    }

    /// traffic18: smooth + apply the offsets of a finished job (cache success / failure by the lane's end points).
    fn fit_finish(&mut self, job: FitJob) {
        let FitJob { e, pts, ds } = job;
        let m = pts.len();
        if self.graph.edges.get(e).is_none() || ds.len() != m { return; }
        let right_of = |i: usize| {
            let t = (pts[(i + 1).min(m - 1)] - pts[i.saturating_sub(1)]).with_y(0.0).normalize_or_zero();
            Vec3::new(-t.z, 0.0, t.x) * LANE_RIGHT_SIGN
        };
        let key = self.orig_ends.get(e).map(|k| edge_key(k[0], k[1]));
        let valid: Vec<(usize, f32)> = ds.iter().enumerate().filter_map(|(i, d)| d.map(|d| (i, d))).collect();
        self.tally.lanes_fitted += 1;
        if !self.masks.is_empty() { self.truth.mask_fits += 1; } // traffic19
        if valid.is_empty() { self.tally.lanes_unfit += 1; if let Some(k) = key { self.unfit.insert(k); } return; }
        // fill the gaps (junction ends hold the nearest fitted offset), then smooth.
        let mut off: Vec<f32> = (0..m).map(|i| {
            let before = valid.iter().rev().find(|v| v.0 <= i);
            let after = valid.iter().find(|v| v.0 >= i);
            match (before, after) {
                (Some(a), Some(b)) if b.0 > a.0 => a.1 + (b.1 - a.1) * (i - a.0) as f32 / (b.0 - a.0) as f32,
                (Some(a), _) => a.1,
                (_, Some(b)) => b.1,
                _ => 0.0,
            }
        }).collect();
        for _ in 0..3 {
            let prev = off.clone();
            for i in 1..m.saturating_sub(1) { off[i] = prev[i - 1] * 0.25 + prev[i] * 0.5 + prev[i + 1] * 0.25; }
        }
        let mut out: Vec<Vec3> = (0..m).map(|i| pts[i] + right_of(i) * off[i]).collect();
        for _ in 0..2 {
            let prev = out.clone();
            for i in 1..m.saturating_sub(1) { out[i] = prev[i - 1] * 0.25 + prev[i] * 0.5 + prev[i + 1] * 0.25; }
        }
        if out.iter().all(|p| p.is_finite()) {
            if let Some(k) = key { self.fitted.insert(k, out.clone()); }
            self.graph.edges[e].polyline = out;
            if let Some(d) = self.fit_done.get_mut(e) { *d = 3; } // traffic18: fitted OK
        }
    }

    /// traffic17: 0 = lane not fitted, 1 = queued, 2 = fitted (or tried).
    pub fn fit_state(&self, e: usize) -> u8 { self.fit_done.get(e).copied().unwrap_or(0) }
    /// traffic17: fit the lanes cars are on / will drive next, within a time budget.
    fn fit_pending<G: Ground>(&mut self, ground: &G, budget_ms: f32) {
        for i in 0..self.cars.len() {
            let c = &self.cars[i];
            let es: Vec<usize> = std::iter::once(c.edge).chain(c.route.iter().copied()).collect();
            for e in es { if self.fit_done.get(e) == Some(&0) { self.fit_done[e] = 1; self.fit_queue.push(e); } }
        }
        // traffic18: a few sample points per frame (each ~49 raycasts), never a whole lane at once.
        let t0 = std::time::Instant::now();
        loop {
            if self.fit_job.is_none() {
                let Some(e) = self.fit_queue.pop() else { break };
                self.fit_job = self.fit_begin(e);
                continue;
            }
            let job = self.fit_job.as_mut().unwrap();
            if job.ds.len() < job.pts.len() {
                let d = Self::fit_point(&job.pts, job.ds.len(), job.e, ground, &self.masks);
                job.ds.push(d);
            } else {
                let job = self.fit_job.take().unwrap();
                self.fit_finish(job);
            }
            if t0.elapsed().as_secs_f32() * 1000.0 > budget_ms { break; }
        }
        self.tally.fit_ms_max = self.tally.fit_ms_max.max(t0.elapsed().as_secs_f32() * 1000.0);
    }

    /// adopt7: choose the lane after `edge` - straight on is likelier, sharp turns rare.
    /// traffic17: never the U-turn twin (cars turned round ACROSS the road at every dead end / chunk edge);
    /// None at a dead end (the car brakes to a stop there and is recycled when hidden).
    fn choose_next(graph: &LaneGraph, outgoing: &[Vec<usize>], edge: usize, rng: &mut Rng) -> Option<usize> {
        Self::choose_next_on(graph, outgoing, edge, rng, &crate::road_mask::RoadMasks::default(), &mut [])
    }
    /// traffic19: choose_next that never takes a lane running over sidewalk / plaza / grass (road mask).
    fn choose_next_on(graph: &LaneGraph, outgoing: &[Vec<usize>], edge: usize, rng: &mut Rng, masks: &crate::road_mask::RoadMasks, state: &mut [u8]) -> Option<usize> {
        let e = graph.edges.get(edge)?;
        let out = outgoing.get(e.to)?;
        let n = e.polyline.len();
        let dir_in = if n >= 2 { (e.polyline[n - 1] - e.polyline[n - 2]).with_y(0.0).normalize_or_zero() } else { Vec3::Z };
        let mut options: Vec<(usize, f32)> = Vec::new();
        for &o in out {
            let oe = &graph.edges[o];
            if oe.to == e.from || o == edge { continue; }
            if road_state(graph, masks, state, o) == 2 { continue; } // traffic19
            let d = if oe.polyline.len() >= 2 { (oe.polyline[1] - oe.polyline[0]).with_y(0.0).normalize_or_zero() } else { continue };
            let c = dir_in.dot(d);
            if c < -0.5 { continue; } // sharper than ~120 degrees: a skeleton kink, not a street
            let mut w = if c > 0.85 { 6.0 } else if c > 0.3 { 2.0 } else if c > -0.2 { 0.7 } else { 0.1 };
            if RETAIL.load(std::sync::atomic::Ordering::Relaxed) {
                // traffic20: retail turn curves leave tangent to the incoming lane: weigh by where they END.
                let m = oe.polyline.len();
                let de = (oe.polyline[m - 1] - oe.polyline[m - 2]).with_y(0.0).normalize_or_zero();
                let ce = dir_in.dot(de);
                if ce < -0.7 { continue; } // U-turn curve
                let right = dir_in.cross(de).y < 0.0; // right-hand side in engine space (Y up)
                w = if ce > 0.8 { 5.0 } else if right { 2.5 } else { 1.5 };
            }
            options.push((o, w));
        }
        if options.is_empty() { return Self::bridge_next(graph, edge, dir_in, masks, state); } // traffic18 (traffic19: + road mask)
        let total: f32 = options.iter().map(|o| o.1).sum();
        let mut pick = rng.unit() * total;
        for (o, w) in &options { if pick <= *w { return Some(*o); } pick -= w; }
        options.last().map(|o| o.0)
    }

    /// traffic18: a lane that dead-ends (chunk seam / navmesh gap) continues on the nearest lane that starts
    /// within 9 m ahead-ish and points the same way (was: brake to a stop and sit there = most "stuck" cars).
    fn bridge_next(graph: &LaneGraph, edge: usize, dir_in: Vec3, masks: &crate::road_mask::RoadMasks, state: &mut [u8]) -> Option<usize> {
        let e = graph.edges.get(edge)?;
        let end = *e.polyline.last()?;
        let mut best: Option<(usize, f32)> = None;
        for o in &graph.edges {
            if o.id == edge || o.from == e.to || o.to == e.from || o.polyline.len() < 2 { continue; }
            let a = o.polyline[0];
            let gap = (a - end).with_y(0.0);
            let d = gap.length();
            if d > 9.0 || (a.y - end.y).abs() > 2.0 { continue; }
            let od = (o.polyline[1] - a).with_y(0.0).normalize_or_zero();
            if od.dot(dir_in) < 0.6 { continue; }
            if d > 1.0 && gap.normalize_or_zero().dot(dir_in) < -0.2 { continue; } // behind us
            if LaneGraph::polyline_length(&o.polyline) < 4.0 { continue; }
            if road_state(graph, masks, state, o.id) == 2 { continue; } // traffic19
            if best.is_none_or(|b| d < b.1) { best = Some((o.id, d)); }
        }
        if best.is_some() { return best.map(|b| b.0); }
        // traffic18: looser second pass (wider gap, any forward-ish lane) before giving up.
        for o in &graph.edges {
            if o.id == edge || o.from == e.to || o.to == e.from || o.polyline.len() < 2 { continue; }
            let a = o.polyline[0];
            let gap = (a - end).with_y(0.0);
            let d = gap.length();
            if d > 22.0 || (a.y - end.y).abs() > 3.0 { continue; }
            let od = (o.polyline[1] - a).with_y(0.0).normalize_or_zero();
            if od.dot(dir_in) < 0.2 || (d > 1.0 && gap.normalize_or_zero().dot(dir_in) < 0.3) { continue; }
            if LaneGraph::polyline_length(&o.polyline) < 4.0 { continue; }
            if road_state(graph, masks, state, o.id) == 2 { continue; } // traffic19
            if best.is_none_or(|b| d < b.1) { best = Some((o.id, d)); }
        }
        best.map(|b| b.0)
    }

    /// traffic19: ground truth for every car within 150 m of `player` (road masks), added to `truth`.
    fn sample_truth(&mut self, player: Vec3) {
        use crate::road_mask::Surface;
        if self.masks.is_empty() { return; }
        let mut t = self.truth;
        let mut off: Vec<String> = Vec::new();
        for c in &self.cars {
            if c.hijacked || c.is_wreck() { continue; }
            let pos = c.sim.position;
            if pos.with_y(0.0).distance(player.with_y(0.0)) > 150.0 { continue; }
            let f = c.sim.forward().with_y(0.0).normalize_or_zero();
            if f == Vec3::ZERO { continue; }
            let r = Vec3::new(-f.z, 0.0, f.x) * LANE_RIGHT_SIGN;
            let ground = pos - Vec3::Y * c.ride.max(0.3);
            t.samples += 1;
            match self.masks.surface(ground, 1.5) {
                Some(Some(Surface::Road)) => {}
                Some(Some(Surface::Walk)) => { t.on_walk += 1; off.push(self.masks.texture(ground).unwrap_or("-").to_string()); }
                Some(Some(Surface::Yard)) => { t.on_yard += 1; off.push(self.masks.texture(ground).unwrap_or("-").to_string()); }
                _ => { t.no_data += 1; continue; }
            }
            let corners = [f * 1.6 + r * 0.8, f * 1.6 - r * 0.8, -f * 1.6 + r * 0.8, -f * 1.6 - r * 0.8];
            if corners.iter().any(|o| matches!(self.masks.surface(ground + *o, 1.5), Some(Some(Surface::Walk | Surface::Yard)))) { t.wheel_off += 1; }
            if let Ok((a, b)) = self.masks.span(ground, r, 12.0) {
                let w = b - a;
                if (6.5..=24.0).contains(&w) {
                    let rel = -(a + b) * 0.5; // car offset right of the road centre
                    t.two_way += 1;
                    if rel < -0.6 { t.wrong_side += 1; }
                    let half = w * 0.5;
                    let ideal = if half >= 6.0 { (rel - half * 0.25).abs().min((rel - half * 0.75).abs()) } else { (rel - half * 0.5).abs() };
                    t.lane_off_sum += ideal;
                }
            }
            if let Some((_, dir)) = lane_error(&self.graph, c.edge, &c.route, pos) {
                let ang = f.dot(dir).clamp(-1.0, 1.0).acos().to_degrees();
                t.head_err_sum += ang; t.head_n += 1;
                if ang > 120.0 { t.against += 1; }
            }
        }
        t.offroad_edges = self.offroad.iter().filter(|&&v| v == 2).count() as u32;
        self.truth = t;
        for n in off { *self.off_tex.entry(n).or_default() += 1; }
    }

    /// traffic19: one log line of `truth` (percent of car samples).
    pub fn truth_line(&self) -> String {
        let t = &self.truth;
        let n = t.samples.max(1) as f32;
        let pc = |v: u32| v as f32 * 100.0 / n;
        format!("samples {} | on sidewalk {:.1}% grass {:.1}% wheel off asphalt {:.1}% no mask {:.1}% | two-way {} wrong side {:.1}% lane off avg {:.2} m | against lane {:.1}% heading err avg {:.1} deg | offroad lanes {} mask fits {}",
            t.samples, pc(t.on_walk), pc(t.on_yard), pc(t.wheel_off), pc(t.no_data), t.two_way,
            t.wrong_side as f32 * 100.0 / t.two_way.max(1) as f32, t.lane_off_sum / t.two_way.max(1) as f32,
            pc(t.against), t.head_err_sum / t.head_n.max(1) as f32, t.offroad_edges, t.mask_fits)
            + &{
                let mut v: Vec<(&String, &u32)> = self.off_tex.iter().collect();
                v.sort_by(|a, b| b.1.cmp(a.1));
                let s: Vec<String> = v.iter().take(6).map(|(n, c)| format!("{n}:{c}")).collect();
                format!(" | off tex {}", s.join(" "))
            }
    }

    /// bugs143 FENCE143 (#222): metres between car `c` and its lane (f32::MAX = no lane).
    pub fn lane_off143(&self, c: &TrafficCar) -> f32 { lane_error(&self.graph, c.edge, &c.route, c.sim.position).map_or(f32::MAX, |l| l.0) }

    /// bugs143 (#219): jam numbers within 120 m of `p`: (cars, standing > 10 s, > 30 s, standing > 10 s inside a junction box).
    pub fn jam143(&self, p: Vec3) -> [u32; 4] {
        let mut r = [0u32; 4];
        for c in self.cars.iter().filter(|c| !c.hijacked && c.sim.position.distance(p) < 120.0) {
            let s = self.junc143.still.get(&c.id).copied().unwrap_or(0.0);
            r[0] += 1;
            if s > 10.0 { r[1] += 1; if self.junc143.net.turn.get(c.edge) == Some(&true) { r[3] += 1; } }
            if s > 30.0 { r[2] += 1; }
        }
        r
    }

    /// traffic17: drive-quality numbers over the current cars (lane-centre error, heading error, speed).
    pub fn metrics(&self) -> DriveMetrics {
        let mut m = DriveMetrics::default();
        let mut n = 0usize;
        for c in &self.cars {
            if c.hijacked { continue; }
            m.cars += 1;
            if c.kinematic { m.kinematic += 1; }
            m.avg_speed += c.sim.velocity.length();
            if c.stuck_time > 2.0 { m.stuck += 1; }
            if c.waiting { m.waiting_junction += 1; }
            if c.blocked_time > 0.0 { m.blocked += 1; } // traffic18
            if c.dead_end { m.dead_end += 1; }
            if c.sim.velocity.length() < 2.0 { m.slow += 1; }
            let Some((err, dir)) = lane_error(&self.graph, c.edge, &c.route, c.sim.position) else { continue };
            let f = c.sim.forward().with_y(0.0).normalize_or_zero();
            let ang = f.dot(dir).clamp(-1.0, 1.0).acos().to_degrees();
            n += 1;
            m.lane_err_avg += err;
            m.lane_err_max = m.lane_err_max.max(err);
            m.head_err_avg += ang;
            m.head_err_max = m.head_err_max.max(ang);
            if ang > 45.0 { m.across += 1; }
            if err > 2.0 { m.off_lane += 1; }
        }
        if m.cars > 0 { m.avg_speed /= m.cars as f32; }
        if n > 0 { m.lane_err_avg /= n as f32; m.head_err_avg /= n as f32; }
        m
    }

    fn step_cars<G: Ground>(&mut self, dt: f32, player: Vec3, ground: &G) {
        if dt <= 0.0 { return; }
        let obs: Vec<TrafficObservation> = self.observations();
        // world26: who each car waited for last frame. Two cars that each see the other 'ahead' (a turn at a
        // junction, noses overlapping) waited for ever: church street run w26_d5, cars 7 <-> 15 at 731,163 ->
        // 21 stopped / 17 blocked > 10 s behind them. The lower id ignores a car that is waiting for it.
        let last_ahead: std::collections::HashMap<u32, u32> = self.cars.iter().map(|c| (c.id, c.dbg_ahead)).collect();
        // world122: (waiting at a junction, speed) per car last frame + 3+ car wait cycles (lowest id -> the car it may ignore).
        let lead122: std::collections::HashMap<u32, (bool, f32)> = if traf122_on() { self.cars.iter().map(|c| (c.id, (c.waiting, c.sim.velocity.length()))).collect() } else { Default::default() };
        let mut cyc122: std::collections::HashMap<u32, u32> = Default::default();
        if traf122_on() {
            for c in &self.cars {
                let mut chain = vec![c.id];
                let mut a = c.id;
                for _ in 0..8 {
                    let Some(&n) = last_ahead.get(&a) else { break };
                    if n == c.id { break; }
                    if !last_ahead.contains_key(&n) || chain.contains(&n) { chain.clear(); break; }
                    chain.push(n); a = n;
                }
                if chain.len() >= 3 && last_ahead.get(chain.last().unwrap()) == Some(&c.id) && chain.iter().min() == Some(&c.id) {
                    cyc122.insert(c.id, chain[1]);
                }
            }
            W122_STATS[0].fetch_add(cyc122.len() as u32, std::sync::atomic::Ordering::Relaxed);
        }
        let peds = &self.obstacles; // traffic16
        let pv124 = if see124_on() { self.player_vel124.with_y(0.0) } else { Vec3::ZERO }; // traffic124
        let solid = &self.solid_boxes; // traffic25
        let graph = &self.graph;
        let outgoing = &self.outgoing;
        let cfg = self.config;
        let junction_of = &self.junction_of;
        let jcentre = &self.junction_centre;
        // traffic17: right-of-way - drop reservations whose owner left the junction, vanished or held too long.
        for r in self.reservations.values_mut() { r.2 += dt; }
        {
            let cars = &self.cars;
            self.reservations.retain(|&j, r| r.2 < 10.0 && cars.iter().any(|c| c.id == r.0 && c.junction == j));
        }
        let reservations = &mut self.reservations;
        // bugs143 JUNC143 (#219): who may pass his stop line this step (turn-lane conflicts + room on the exit lane)
        let junc143_on = crate::junc143::on() && !self.junc143.net.turn.is_empty();
        let hold143 = {
            let pursue = &self.pursue34;
            let cars: Vec<crate::junc143::CarIn> = self.cars.iter().filter(|c| !c.hijacked && c.edge < graph.edges.len()).map(|c| crate::junc143::CarIn {
                id: c.id, edge: c.edge, progress: c.progress, route: &c.route, speed: c.sim.velocity.length(), half: (c.model.bbox_max.z - c.model.bbox_min.z).abs().max(2.0) * 0.5,
                wait_t: c.wait_t, free: c.panic_t > 0.0 || pursue.contains_key(&c.id) }).collect();
            self.junc143.step(graph, &cars, dt) // also with the switch off: the jam log reads `still`
        };
        let jctl143 = &self.junc143;
        let tally = &mut self.tally;
        self.step_frame = self.step_frame.wrapping_add(1); // traffic24 (debug)
        let step_frame = self.step_frame;
        for car in &mut self.cars {
            car.dbg_frame = step_frame; // traffic24 (debug)
            car.dbg_t25[0] = car.sim.forward_speed(); car.dbg_t25[2] = dt; // traffic25 (debug)
            if car.hijacked { continue; }
            /* car132 KILL158T132: dead driver -> the car rolls on with no input (coasts to a stop on rolling drag) */
            if self.dead158.contains(&car.id) {
                car.kinematic = false;
                car.sim.step(dt, Controls { throttle: 0.0, brake: 0.0, steer: 0.0, handbrake: false }, ground);
                continue;
            }
            // coord34: halted response car (pulled up): brake and stay.
            if self.halt34.contains(&car.id) {
                car.kinematic = false;
                car.sim.step(dt, Controls { throttle: 0.0, brake: 1.0, steer: 0.0, handbrake: true }, ground);
                continue;
            }
            if let Some(p) = self.pursue34.get_mut(&car.id) { Self::step_pursuit34(graph, outgoing, &self.offroad, car, p, dt); }
            // police35: chasing a driving player: steer straight at him when close (off the lane route).
            let chase35 = self.pursue34.get(&car.id).filter(|_| !self.no_direct143.contains(&car.id)).and_then(|p| pursuit34::chase_goal35(p, car.sim.position));
            // police35: chasing but still far: race along the lane route (player speed + 8 m/s, 14..30 m/s)
            let chase_far35 = self.pursue34.get(&car.id).filter(|p| p.chase && pursuit34::chase_on35()).map(|p| pursuit34::chase_far76(p, car.sim.position)); // sr1qa76: CHASE76 catch-up
            if car.is_wreck() {
                car.sim.step(dt, Controls { throttle: 0.0, brake: 1.0, steer: 0.0, handbrake: true }, ground);
                continue;
            }
            if graph.edges.get(car.edge).is_none() {
                // traffic17: lost its lane (graph swap): look for one going our way once a second.
                car.lane_timer = (car.lane_timer - dt).max(0.0);
                if car.lane_timer <= 0.0 {
                    car.lane_timer = 1.0;
                    let f = car.sim.forward().with_y(0.0).normalize_or_zero();
                    if let Some((e, a)) = nearest_lane_heading(graph, car.sim.position, f) {
                        car.edge = e; car.progress = a; car.route.clear(); car.dead_end = false; tally.resnaps += 1;
                    }
                }
                if graph.edges.get(car.edge).is_none() {
                    car.kinematic = false;
                    car.sim.step(dt, Controls { throttle: 0.0, brake: 1.0, steer: 0.0, handbrake: true }, ground);
                    continue;
                }
            }
            let pos = car.sim.position;
            let elen = |e: usize| graph.edges.get(e).map_or(0.0, |x| LaneGraph::polyline_length(&x.polyline));
            // 1. Keep >= 45 m of route ahead (traffic17: junction gaps counted, dead ends remembered).
            // traffic19: drop the route from the first lane that runs over sidewalk / lot / grass (masks arrive
            // after the route was chosen) - it is re-chosen below among on-road lanes.
            if let Some(i) = car.route.iter().position(|&r| road_state(graph, &self.masks, &mut self.offroad, r) == 2) {
                car.route.truncate(i);
                car.dead_end = false;
            }
            let mut ahead_len = elen(car.edge) - car.progress;
            let mut prev = car.edge;
            for &r in &car.route { ahead_len += edge_gap(graph, prev, r) + elen(r); prev = r; }
            while ahead_len < 45.0 && car.route.len() < 64 && !car.dead_end {
                let last = car.route.last().copied().unwrap_or(car.edge);
                match Self::choose_next_on(graph, outgoing, last, &mut self.rng, &self.masks, &mut self.offroad) { // traffic19
                    Some(next) => { ahead_len += edge_gap(graph, last, next) + elen(next).max(0.1); car.route.push(next); }
                    None => { car.dead_end = true; tally.dead_ends += 1; }
                }
            }
            // 2. Progress along the route.
            if car.kinematic {
                // traffic17: integrated (incl. the junction gap) - re-projecting made far cars hop at every junction.
                for _ in 0..8 {
                    let Some(&next) = car.route.first() else { break };
                    let span = elen(car.edge) + edge_gap(graph, car.edge, next);
                    if car.progress > span {
                        car.progress -= span;
                        car.edge = car.route.remove(0);
                        self.events.push(TrafficEvent { vehicle_id: car.id, kind: TrafficEventKind::ReachedIntersection, position: pos });
                    } else { break; }
                }
            } else {
                // adopt7: projection of the car onto its edge; move on past the end.
                for _ in 0..8 {
                    let e = &graph.edges[car.edge];
                    let (along, at_end) = project_along(&e.polyline, pos);
                    car.progress = along;
                    if at_end && !car.route.is_empty() {
                        car.edge = car.route.remove(0);
                        self.events.push(TrafficEvent { vehicle_id: car.id, kind: TrafficEventKind::ReachedIntersection, position: pos });
                    } else { break; }
                }
            }
            // 3. Pure pursuit on the route polyline.
            let speed = car.sim.forward_speed();
            let mut look = (4.0 + speed.abs() * 0.6).clamp(5.0, 14.0);
            // traffic17 (s17-traffic_drive #3): short look-ahead in a sharp turn so the car does not cut the corner.
            if let (Some(a), Some(b), Some(c)) = (route_point(graph, car.edge, car.progress, &car.route), route_point(graph, car.edge, car.progress + 4.0, &car.route), route_point(graph, car.edge, car.progress + 8.0, &car.route)) {
                let (d1, d2) = ((b - a).with_y(0.0).normalize_or_zero(), (c - b).with_y(0.0).normalize_or_zero());
                if d1 != Vec3::ZERO && d2 != Vec3::ZERO && d1.dot(d2) < 0.9 { look = look.min(7.0); }
            }
            let mut target = route_point(graph, car.edge, car.progress + look, &car.route).unwrap_or(pos + car.sim.forward());
            // traffic22: driving around an obstacle: shift the pursuit point sideways.
            car.avoid_hold = (car.avoid_hold - dt).max(0.0);
            if car.avoid_hold <= 0.0 { car.avoid *= (-dt / 1.2).exp(); if car.avoid.abs() < 0.05 { car.avoid = 0.0; } }
            let shift_l = car.avoid + car.nudge; // traffic25: + room for parked cars beside the lane
            if shift_l != 0.0 {
                if let (Some(a), Some(b)) = (route_point(graph, car.edge, car.progress + look - 1.0, &car.route), route_point(graph, car.edge, car.progress + look + 1.0, &car.route)) {
                    let dir = (b - a).with_y(0.0).normalize_or_zero();
                    target += Vec3::new(dir.z, 0.0, -dir.x) * shift_l;
                }
            }
            if let Some((g, _)) = chase35 { target = g; } // police35
            let inv = car.sim.rotation.inverse();
            let mut local = inv * (target - pos);
            // traffic17: lane error against the edge, the junction gap AND the next edge (was: the point at
            // `progress`, which is far away inside a junction -> needless re-snaps onto crossing lanes).
            let off_lane = lane_error(graph, car.edge, &car.route, pos).map_or(f32::MAX, |l| l.0);
            car.lane_timer = (car.lane_timer - dt).max(0.0);
            if !car.kinematic && chase35.is_none() && (local.z < 0.0 || off_lane > 6.0) && car.lane_timer <= 0.0 { // police35: not while chasing
                car.lane_timer = 1.5;
                let fwd0 = car.sim.forward().with_y(0.0).normalize_or_zero();
                if let Some(h) = nearest_lane_heading(graph, pos, fwd0) {
                    car.edge = h.0;
                    car.progress = h.1;
                    car.route.clear();
                    car.dead_end = false;
                    tally.resnaps += 1;
                    if let Some(t) = route_point(graph, car.edge, car.progress + look, &car.route) {
                        local = inv * (t - pos);
                    }
                }
            }
            let behind = local.z < 1.0; // adopt7: target beside / behind: slow, tight turn
            let (lx, lz) = (local.x, local.z.max(0.5));
            let curvature = 2.0 * lx / (lx * lx + lz * lz).max(1.0);
            let zs: Vec<f32> = car.sim.wheels.iter().map(|w| w.mount.z).collect();
            let wheelbase = (zs.iter().copied().fold(f32::MIN, f32::max) - zs.iter().copied().fold(f32::MAX, f32::min)).clamp(1.5, 6.0);
            let p = &car.sim.params;
            let k = (speed.abs() / p.steering.max_speed_steering.max(1.0)).clamp(0.0, 1.0);
            let max_angle = (p.steering.max_angle.to_radians() * (1.0 + (car.sim.tuning.high_speed_steer_factor - 1.0) * k)).max(0.05);
            let steer_cmd = ((wheelbase * curvature).atan() / max_angle).clamp(-cfg.max_steer, cfg.max_steer);
            // traffic17: rate-limited steering (full lock in ~0.35 s): no frame-to-frame flip-flop / zig-zag.
            let rate = 3.0 * dt;
            car.steer += (steer_cmd - car.steer).clamp(-rate, rate);
            let steer = car.steer;
            // 4. Speed: lane speed; traffic17: slow for the CURVATURE ahead (lateral accel limit, brake early)
            // instead of for any heading change (the old rule kept cars at ~5 m/s on kinked skeleton lanes).
            let lane_speed = if car.target_speed > 0.0 { car.target_speed } else { graph.edges[car.edge].speed_mps };
            let mut desired = lane_speed;
            // traffic24: fleeing = 1.5x the lane speed (at least +4 m/s, at most 20 m/s); curves still limit it below.
            car.panic_t = (car.panic_t - dt).max(0.0);
            let panic = car.panic_t > 0.0;
            if panic { desired = (lane_speed * 1.5).max(lane_speed + 4.0).min(20.0); }
            if let Some(v) = chase_far35 { desired = desired.max(v); } // police35
            let fwd = car.sim.forward().with_y(0.0).normalize_or_zero();
            let a_lat: f32 = if chase_far35.is_some() { if pursuit34::chase76_on() { 7.5 } else { 6.0 } } else { 3.0 }; // sr1qa76: CHASE76 // police35: chasing cops corner harder (GUESSED)
            const COMFORT_BRAKE: f32 = 2.5;
            let mut prev_dir: Option<Vec3> = None;
            for i in 0..7 {
                let d = i as f32 * 6.0;
                let (Some(a), Some(b)) = (route_point(graph, car.edge, car.progress + d, &car.route), route_point(graph, car.edge, car.progress + d + 6.0, &car.route)) else { break };
                let dir = (b - a).with_y(0.0).normalize_or_zero();
                if dir == Vec3::ZERO { continue; }
                let turn = prev_dir.unwrap_or(fwd).dot(dir).clamp(-1.0, 1.0).acos();
                if turn > 0.05 {
                    let v = (a_lat * 6.0 / turn).sqrt().max(3.5);
                    let vnow = (v * v + 2.0 * COMFORT_BRAKE * (d - 3.0).max(0.0)).sqrt();
                    desired = desired.min(vnow);
                }
                prev_dir = Some(dir);
            }
            let mut limit = if desired < lane_speed - 0.5 { 1u8 } else { 0 }; // traffic18 (debug)
            if car.dead_end { let v = (2.0 * 3.0 * (ahead_len - 3.0).max(0.0)).sqrt(); if v < desired { desired = v; limit = 4; } }
            if behind && desired > 3.0 { desired = 3.0; limit = 5; }
            // 4b. traffic17: right-of-way at junctions (first come; cars from the same approach may follow).
            let was_waiting = car.waiting;
            car.waiting = false;
            let jof = |n: usize| junction_of.get(n).copied().filter(|&j| j != usize::MAX && j < jcentre.len());
            let inside = jof(graph.edges[car.edge].from).filter(|&j| jcentre[j].with_y(0.0).distance(pos.with_y(0.0)) < 12.0);
            if junc143_on { // bugs143 JUNC143 (#219)
                if let Some(h) = hold143.get(&car.id) {
                    car.waiting = true;
                    car.wait_t += dt;
                    let v = (2.0 * 3.5 * (h.stop_d - 0.5).max(0.0)).sqrt();
                    if v < desired { desired = v; limit = 2; }
                    if car.blocked_time == 0.0 && speed > 1.0 { tally.junction_waits += 1; }
                    if let Some(k) = h.reroute && speed < 1.0 && k < car.route.len() { // exit jammed: take another turn
                        let (old, last) = (car.route[k], if k == 0 { car.edge } else { car.route[k - 1] });
                        for _ in 0..4 {
                            if let Some(nx) = Self::choose_next_on(graph, outgoing, last, &mut self.rng, &self.masks, &mut self.offroad) && nx != old {
                                car.route.truncate(k); car.route.push(nx); car.dead_end = false;
                                crate::junc143::STATS[2].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                break;
                            }
                        }
                        car.wait_t = car.wait_t.min(3.5); // ask again later
                    }
                }
            } else if inside.is_some_and(|j| reservations.get(&j).is_some_and(|r| r.0 == car.id)) {
                car.junction = inside.unwrap_or(usize::MAX); // holding the box until we are out of it
            } else if let Some((j, d_j, entry)) = next_junction(graph, &jof, car.edge, car.progress, &car.route, inside) {
                car.junction = j;
                let node_w = graph.nodes.get(graph.edges[entry].to).map_or(8.0, |n| n.width);
                let stop_d = (d_j - (node_w * 0.5).clamp(4.0, 9.0)).max(0.0);
                if stop_d < (speed * speed / (2.0 * 3.5) + 3.0).max(6.0) {
                    // same or opposite approach (straight through each other) may share the box; crossing ones wait.
                    let end_dir = |e: usize| graph.edges.get(e).and_then(|x| {
                        let n = x.polyline.len();
                        (n >= 2).then(|| (x.polyline[n - 1] - x.polyline[n - 2]).with_y(0.0).normalize_or_zero())
                    }).unwrap_or(Vec3::ZERO);
                    let free = panic || match reservations.get(&j) { // traffic24: fleeing cars do not wait
                        None => true,
                        Some(&(owner, oentry, held)) => owner == car.id || (end_dir(oentry).dot(end_dir(entry)).abs() > 0.7 && held < 8.0) || car.wait_t > 5.0,
                    };
                    if free {
                        reservations.entry(j).or_insert((car.id, entry, 0.0));
                    } else {
                        car.waiting = true;
                        car.wait_t += dt;
                        let v = (2.0 * 3.5 * (stop_d - 0.5).max(0.0)).sqrt();
                        if v < desired { desired = v; limit = 2; }
                        if car.blocked_time == 0.0 && speed > 1.0 { tally.junction_waits += 1; }
                    }
                }
            } else {
                car.junction = usize::MAX;
            }
            // traffic24: reset the junction wait only once the car really drives on (> 2 m/s). The waiting flag
            // flickers (reservation free one frame, taken the next) and the old reset on every flicker kept wait_t
            // under the 5 s give-up forever = junction gridlock at 684,140 (qa24 r3: 14 stopped, blocked>10s 3-4).
            if !car.waiting && speed > 2.0 { car.wait_t = 0.0; }
            let _ = was_waiting;
            // 5. Gap to the car / player ahead in our path.
            let mut nearest: Option<f32> = None;
            // traffic18: corridor width per kind - oncoming cars (other lane) only when really in our path,
            // peds only inside the lane (sidewalk walkers 2-3 m to the side braked whole streets to a stop).
            let mut ahead_id = u32::MAX - 1;
            // traffic22: the corridor follows the ROUTE (curves / turns), not the straight forward line - a car
            // turning at a corner saw the player / peds standing on the curb straight ahead and stopped forever
            // (= the user's pile-up queue at the church street, run 2201).
            let mut path: Vec<Vec3> = Vec::with_capacity(20);
            path.push(pos.with_y(0.0));
            for i in 1..19 {
                if let Some(q) = route_point(graph, car.edge, car.progress + i as f32 * 2.0, &car.route) {
                    let q = q.with_y(0.0);
                    if path.last().is_some_and(|l: &Vec3| l.distance(q) > 0.2) { path.push(q); }
                }
            }
            if shift_l != 0.0 {
                // traffic22: the corridor of the shifted path (ramped in over the first 4 m).
                let base = path.clone();
                for i in 1..path.len() {
                    let dir = (base[i] - base[i - 1]).normalize_or_zero();
                    path[i] += Vec3::new(dir.z, 0.0, -dir.x) * shift_l; // traffic23: full shift (the 4 m ramp kept a ped / player 2 m in front inside the corridor = car stuck forever, run t22_a2c)
                }
            }
            let mut nearest_lat = 0.0f32;
            let mut consider = |p: Vec3, id: u32, half: f32| {
                if id == car.id { return; }
                if (p.y - pos.y).abs() >= 4.0 { return; }
                let d = (p - pos).with_y(0.0);
                if d.dot(fwd) <= 0.0 || d.length_squared() > 37.0 * 37.0 { return; }
                let q = p.with_y(0.0);
                let (mut along, mut side, mut lat_s) = (f32::MAX, f32::MAX, 0.0f32);
                let mut s0 = 0.0;
                for w in path.windows(2) {
                    let seg = w[1] - w[0]; let len = seg.length();
                    if len < 1e-3 { continue; }
                    let t = ((q - w[0]).dot(seg) / (len * len)).clamp(0.0, 1.0);
                    let lat = (w[0] + seg * t).distance(q);
                    if lat < side { side = lat; along = s0 + t * len; let dn = seg / len; lat_s = (q - (w[0] + seg * t)).dot(Vec3::new(dn.z, 0.0, -dn.x)); }
                    s0 += len;
                }
                if path.len() < 2 { along = d.dot(fwd); side = (d - fwd * along).length(); lat_s = 0.0; }
                if along > 0.0 && along < 35.0 && side < half && nearest.map_or(true, |x| along < x) { nearest = Some(along); ahead_id = id; nearest_lat = lat_s; }
            };
            // traffic18: crossing cars (junction) block only close in our path, and after 4 s blocked not at all
            // (two cars at a junction each saw the other "ahead" = permanent gridlock in live runs).
            let long_blocked = car.blocked_time > 4.0;
            for o in &obs {
                if car.id < o.id && last_ahead.get(&o.id) == Some(&car.id) { continue; } // world26: it waits for us - go first (no mutual-wait gridlock)
                if cyc122.get(&car.id) == Some(&o.id) { continue; } // world122: 3+ car wait cycle - the lowest id goes first
                let c = o.forward.with_y(0.0).normalize_or_zero().dot(fwd);
                if c < -0.3 { consider(o.position, o.id, 1.3); }
                else if c > 0.5 { consider(o.position, o.id, 2.4); }
                else if !long_blocked && (o.position - pos).with_y(0.0).length() < 12.0 {
                    // bugs143 JUNC143: in the box a crossing car that waits at its line is not in our way unless it really stands in the path
                    let side = if junc143_on && jctl143.in_box(car.id) && !jctl143.in_box(o.id) { 1.3 } else { 2.0 };
                    consider(o.position, o.id, side);
                }
            }
            if chase35.is_none() && !qa124_blind() { consider(player, 0, 2.0); } // police35: a chasing cop does not brake for the player's car
            if chase35.is_none() && !qa124_blind() && pv124.length_squared() > 0.25 { for k in [0.5f32, 1.0, 1.5] { consider(player + pv124 * k, 0, 2.0); } } // traffic124 CARSEE124: where the walking player will be
            // traffic25: parked cars / the player's car (physics chassis boxes) are obstacles too - before, a car
            // whose lane ran into a parked car only met it in separate() (pushed back, velocity zeroed) and stood
            // there for ever with 'nothing ahead'. Lateral reach = our half width + the box's reach across the path.
            // Parked cars stand only ~2.0 m from the outer lane centre (retail streets have no parking strip), so a
            // car on the lane centre grazes them: like a real driver it moves over (`nudge`, up to 0.8 m) while it
            // passes; only a box deeper in the lane blocks (-> wait, honk, drive around via `avoid`).
            let my_half = footprint(car).1.x;
            let mut nudge_want: Option<f32> = None;
            let mut nudge_conflict = false;
            let nrm0 = Vec3::new(fwd.z, 0.0, -fwd.x);
            for &(cb, rb, hb) in solid {
                if (cb - pos).length_squared() > 40.0 * 40.0 || (cb.y - pos.y).abs() > 4.0 { continue; }
                let q = cb.with_y(0.0);
                // projection on the (shifted) path, extended 7 m behind the car (still alongside while passing)
                let back = path.first().copied().unwrap_or(pos.with_y(0.0)) - fwd * 7.0;
                let (mut along, mut side, mut lat_s, mut nrm) = (f32::MAX, f32::MAX, 0.0f32, nrm0);
                let mut s0 = -7.0;
                let mut prevp = back;
                for &w1 in path.iter() {
                    let seg = w1 - prevp; let len = seg.length();
                    if len < 1e-3 { prevp = w1; continue; }
                    let t = ((q - prevp).dot(seg) / (len * len)).clamp(0.0, 1.0);
                    let foot = prevp + seg * t;
                    let lat = foot.distance(q);
                    if lat < side { side = lat; along = s0 + t * len; let dn = seg / len; nrm = Vec3::new(dn.z, 0.0, -dn.x); lat_s = (q - foot).dot(nrm); }
                    s0 += len; prevp = w1;
                }
                if !(along > -6.0 && along < 35.0) { continue; }
                let across = (rb * Vec3::X).with_y(0.0).normalize_or_zero().dot(nrm).abs() * hb.x
                    + (rb * Vec3::Z).with_y(0.0).normalize_or_zero().dot(nrm).abs() * hb.z;
                let need = my_half + across + 0.1;
                if side >= need + 0.25 { continue; }
                if side >= need - 0.7 {
                    let w = car.nudge - lat_s.signum() * (need + 0.1 - side);
                    nudge_want = Some(match nudge_want {
                        None => w,
                        Some(o) if o.signum() == w.signum() || o == 0.0 => if w.abs() > o.abs() { w } else { o },
                        Some(o) => { nudge_conflict = true; o }
                    });
                } else if along > 0.0 {
                    consider(cb, SOLID_ID, need);
                }
            }
            // traffic16: peds / NPCs in the lane corridor ahead (only the close ones matter).
            // police36: a chasing police car does not stop for peds (they dodge / get knocked down; job 3581 car 60
            // stood 15 s behind a ped and lost the player). GUESSED (no retail pursuit constants). STILWATER_POLICE36=0 = old.
            let ped_blind36 = chase_far35.is_some() && pursuit34::spawn36_on();
            if !ped_blind36 && !qa124_blind() { for &q in peds { if (q - pos).length_squared() < 40.0 * 40.0 { consider(q, u32::MAX, 1.7); } } }
            // traffic25: ease the nudge towards what the parked cars beside us need (1 m/s), back to 0 when clear.
            {
                let tgt = if nudge_conflict { car.nudge } else { nudge_want.unwrap_or(0.0).clamp(-0.8, 0.8) };
                let rate = if nudge_want.is_some() { 1.0 } else { 0.5 } * dt;
                car.nudge += (tgt - car.nudge).clamp(-rate, rate);
            }
            let mut throttle: f32 = 0.0;
            let mut brake: f32 = 0.0;
            // police36: a chasing police car far from the player (kinematic, > 60 m) is not held up by the traffic in
            // front (job 3584: 3 cop cars queued 90-135 m back behind ambient car 88 at its 10 m/s). GUESSED.
            let ghost36 = chase_far35.is_some() && car.kinematic && pursuit34::spawn36_on();
            if let Some(ahead) = nearest.filter(|_| !ghost36) {
                let gap = ahead - 4.5;
                let want = (speed.max(0.0) * cfg.headway_seconds + cfg.min_gap) * if panic { 0.7 } else { 1.0 }; // traffic24: tailgate when fleeing
                if gap < want {
                    let v = (gap - cfg.min_gap).max(0.0) / cfg.headway_seconds.max(0.1);
                    if v < desired { desired = v; limit = 3; }
                    car.blocked_time += dt;
                    if gap < want * 0.6 { self.events.push(TrafficEvent { vehicle_id: car.id, kind: TrafficEventKind::Braked, position: pos }); }
                    if car.blocked_time > 3.0 && car.blocked_time - dt <= 3.0 { self.events.push(TrafficEvent { vehicle_id: car.id, kind: TrafficEventKind::Honked, position: pos }); }
                    // traffic22: honked at a ped / the player who does not move: drive around them (2.3 m clearance,
                    // at most 3.2 m off the lane), slowly. Cars waiting behind follow once the lead moves.
                    // world122: + a stalled traffic car (stands, nothing ahead of it last frame, not waiting at a junction), after 6 s
                    let stalled122 = traf122_on() && car.blocked_time > 6.0 && ahead_id != 0 && ahead_id < SOLID_ID
                        && lead122.get(&ahead_id).is_some_and(|&(w, v)| !w && v < 0.5)
                        && last_ahead.get(&ahead_id).is_some_and(|&n| n == u32::MAX - 1 || n == car.id);
                    if stalled122 && car.avoid_hold <= 0.0 { W122_STATS[1].fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                    if car.blocked_time > if panic { 0.5 } else { 3.5 } && car.avoid_hold <= 0.0 && (ahead_id == 0 || ahead_id == u32::MAX || ahead_id == SOLID_ID || stalled122) { // traffic25: + parked cars // world122: + stalled122
                        let sgn = if nearest_lat.abs() < 0.05 { 1.0 } else { nearest_lat.signum() };
                        let shift = car.avoid - sgn * (2.3 - nearest_lat.abs()).max(0.0);
                        if shift.abs() <= 3.2 { car.avoid = shift; car.avoid_hold = 6.0; tally.avoids += 1; }
                    }
                } else { car.blocked_time = 0.0; }
            } else { car.blocked_time = 0.0; }
            if car.avoid_hold > 0.0 && desired > if panic { 7.0 } else { 4.5 } { desired = if panic { 7.0 } else { 4.5 }; } // traffic22: slow while going around
            if jam138_on() && ahead_id == u32::MAX && !car.waiting && car.blocked_time > JAM138_WAIT && desired < JAM138_CREEP { // car138 JAM138 (#182)
                if car.blocked_time - dt <= JAM138_WAIT { JAM138_N.fetch_add(1, std::sync::atomic::Ordering::Relaxed); }
                desired = JAM138_CREEP; limit = 3;
            }
            car.dbg_desired = desired; car.dbg_limit = limit; car.dbg_ahead = ahead_id; // traffic18 (debug)
            if let Some((_, v)) = chase35 { desired = if behind { v.min(6.0) } else { v }; limit = 6; car.blocked_time = 0.0; } // police35
            let err = desired - speed;
            if err > 0.0 { throttle = (err / cfg.cruise_accel.max(0.1)).clamp(0.0, 1.0); }
            else if err < -0.5 { brake = ((-err) / cfg.brake_decel.max(0.1) * 2.0).clamp(0.0, 1.0); }
            if desired < 0.3 && speed < 1.0 { brake = 1.0; throttle = 0.0; }
            if speed.abs() < 0.7 && nearest.is_none() && !car.waiting { car.stuck_time += dt; } else { car.stuck_time = 0.0; }
            // traffic18: a physics car that wants to go but does not move (curb, prop, wreck) - counts as stuck too.
            if !car.kinematic && desired > 2.0 && speed.abs() < 0.5 && nearest.is_none() { car.unstuck_t += dt; } else { car.unstuck_t = 0.0; }
            let ts = std::time::Instant::now(); // people15 (perf)
            // traffic16: far cars (> KINEMATIC_RADIUS from the player) ride the lane without the 240 Hz
            // wheel physics (4 raycasts per substep per car = most of the traffic cost); near cars are full sims.
            let d_player = pos.with_y(0.0).distance(player.with_y(0.0));
            let mut kin = if car.kinematic { d_player > KINEMATIC_RADIUS - 10.0 } else { d_player > KINEMATIC_RADIUS };
            // traffic18: stuck physics car (> 3 s) rides its lane kinematically until it is moving again.
            if car.unstuck_t > 3.0 || (car.kinematic && car.unstuck_t > 0.0) { kin = true; }
            if car.kinematic && d_player <= KINEMATIC_RADIUS - 10.0 && speed > 3.0 { car.unstuck_t = 0.0; }
            if kin && car.sim.up().y > 0.7 {
                if !car.kinematic {
                    // traffic17: keep the car where it is - the lateral offset to the lane decays (was: snapped onto the lane).
                    tally.switches += 1;
                    car.kin_off = route_point(graph, car.edge, car.progress, &car.route).map_or(Vec3::ZERO, |a| (pos - a).with_y(0.0));
                    if car.kin_off.length() > 4.0 { car.kin_off = Vec3::ZERO; }
                }
                let v = (speed + (desired - speed).clamp(-cfg.brake_decel * dt, cfg.cruise_accel * dt)).max(0.0);
                let s = car.progress + v * dt;
                car.kin_off *= (-dt / 1.5).exp();
                car.dbg_kin = 3; // traffic24 (debug)
                car.dbg_t25[1] = v; car.dbg_t25[3] = desired; // traffic25 (debug)
                if let (Some(a), Some(b)) = (route_point(graph, car.edge, s, &car.route), route_point(graph, car.edge, s + 3.0, &car.route)) {
                    let h = (b - a).with_y(0.0).normalize_or_zero();
                    let at = a + car.kin_off + Vec3::new(h.z, 0.0, -h.x) * (car.avoid + car.nudge); // traffic22: avoid (traffic25: + nudge)
                    // traffic24: cast from above BOTH the lane point and the car (lane y can sit metres below the
                    // road surface -> the old ray from lane+3 m started under the road, missed, and the car froze with
                    // velocity 0 every frame: 'want10 v0.1' kinematic cars at 655,129 / 708,153 = the 80 m queues).
                    let (hi_y, lo_y) = (at.y.max(pos.y - car.ride), at.y.min(pos.y - car.ride));
                    let mut road_y = ground.raycast(Vec3::new(at.x, hi_y + 3.0, at.z), Vec3::NEG_Y, hi_y - lo_y + 8.0).map(|hit| hi_y + 3.0 - hit.distance);
                    // roads54: a lane-riding car snapped onto the first top from 3 m above - a dumpster pile / prop
                    // standing in the lane (RLB183dumpConstrA01 at -51,-137: +1.69 m) made far cars hop up onto it
                    // and drop back (log 'roads54 ev KJUMP'). A top more than 0.5 m above the road the car rode on
                    // is not road: look for the surface under it (the car rides through, as far ghosts do).
                    // STILWATER_ROADCOL54=0 = old.
                    if roadcol54_on() && car.kinematic {
                        let cur = pos.y - car.ride;
                        if let Some(y) = road_y.filter(|&y| y > cur + 0.5) {
                            let below = ground.raycast(Vec3::new(at.x, y - 0.05, at.z), Vec3::NEG_Y, (y - lo_y) + 3.0).map(|hit| y - 0.05 - hit.distance);
                            if let Some(b) = below.filter(|&b| (b - cur).abs() < 0.5) { road_y = Some(b); tally.step_skips54 += 1; }
                        }
                    }
                    if road_y.is_none() { tally.noground_far += (d_player > 50.0) as u32; }
                    // traffic24: no ground under the lane point (lane y off the mesh / hole in the collision): keep
                    // riding at the car's current height instead of freezing (frozen far cars started the 80 m queues,
                    // run 2402). Only while the car is far (> 50 m): near the player it must sit on real ground.
                    if road_y.is_none() && d_player > 50.0 && (at.y - (pos.y - car.ride)).abs() < 10.0 {
                        road_y = Some(pos.y - car.ride);
                        tally.noground += 1;
                    }
                    // No collision under it (not streamed): hold position, the despawn rules recycle it.
                    car.dbg_kin = if road_y.is_none() { 1 } else if h == Vec3::ZERO { 2 } else { 0 }; // traffic24 (debug)
                    if let Some(y) = road_y {
                        let new_pos = Vec3::new(at.x, y + car.ride, at.z);
                        let was_kin = car.kinematic;
                        if !was_kin { tally.switch_jump_max = tally.switch_jump_max.max((new_pos - pos - car.sim.velocity * dt).with_y(0.0).length()); }
                        car.dbg_v = [speed, v, (new_pos - pos).with_y(0.0).length()]; // traffic24 (debug)
                        car.sim.position = new_pos;
                        // traffic17: turn smoothly onto the lane heading (no snap at junction corners).
                        if h != Vec3::ZERO { car.sim.rotation = car.sim.rotation.slerp(yaw_quat(h), 1.0 - (-dt * 6.0).exp()).normalize(); }
                        car.sim.velocity = car.sim.forward() * v;
                        car.sim.angular_velocity = Vec3::ZERO;
                        car.progress = s;
                        if v > 0.3 || nearest.is_some() { car.stuck_time = 0.0; }
                    } else {
                        car.sim.velocity = Vec3::ZERO;
                    }
                }
                car.kinematic = true;
            } else {
                if car.kinematic { tally.switches += 1; }
                car.kinematic = false;
                car.sim.step(dt, Controls { throttle, brake, steer, handbrake: false }, ground);
                tally.spin_max = tally.spin_max.max(car.sim.angular_velocity.y.abs());
            }
            self.prof[1] += ts.elapsed().as_secs_f32() * 1000.0;
        }
    }
}

/// veh21: chassis footprint of a car (car space centre xz + half extents xz) from the mesh bounds,
/// shrunk 5 cm like sr-physics ChassisBox.
fn footprint(c: &TrafficCar) -> (Vec3, Vec3) {
    let (mn, mx) = (c.model.bbox_min, c.model.bbox_max);
    let half = ((mx - mn) * 0.5 - Vec3::splat(0.05)).max(Vec3::splat(0.2));
    ((mn + mx) * 0.5, half)
}

/// veh21: 2D (XZ) separating-axis test of two oriented boxes. Returns the push for box A
/// (unit axis pointing from B to A, penetration depth) or None when they do not overlap.
pub fn obb_overlap_xz(ca: Vec3, ra: Quat, ha: Vec3, cb: Vec3, rb: Quat, hb: Vec3) -> Option<(Vec3, f32)> {
    if (ca.y - cb.y).abs() > ha.y + hb.y + 0.5 { return None; }
    let ax = [(ra * Vec3::X).with_y(0.0).normalize_or_zero(), (ra * Vec3::Z).with_y(0.0).normalize_or_zero()];
    let bx = [(rb * Vec3::X).with_y(0.0).normalize_or_zero(), (rb * Vec3::Z).with_y(0.0).normalize_or_zero()];
    let d = (ca - cb).with_y(0.0);
    let mut best: Option<(Vec3, f32)> = None;
    for axis in [ax[0], ax[1], bx[0], bx[1]] {
        if axis == Vec3::ZERO { continue; }
        let pa = ha.x * ax[0].dot(axis).abs() + ha.z * ax[1].dot(axis).abs();
        let pb = hb.x * bx[0].dot(axis).abs() + hb.z * bx[1].dot(axis).abs();
        let dist = d.dot(axis);
        let o = pa + pb - dist.abs();
        if o <= 0.0 { return None; }
        if best.map_or(true, |b| o < b.1) { best = Some((if dist >= 0.0 { axis } else { -axis }, o)); }
    }
    best
}

impl TrafficDirector {
    /// veh21: push overlapping AI cars apart (each half the depth, along the separating axis) and
    /// drop their closing speed; AI cars inside a solid box (player car / parked car) are pushed
    /// out fully and stop. Only cars within 120 m of the player (the rest are unseen).
    fn separate(&mut self, player: Vec3) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ON.get_or_init(|| std::env::var("STILWATER_VEH21_COLLIDE").map_or(true, |v| v.trim() != "0")) { return; } // traffic23: DEFAULT ON (verified t22_a2c / t22_drive1), =0 off
        let n = self.cars.len();
        if n == 0 { return; }
        for c in &mut self.cars { c.dbg_sep = 0; } // traffic24 (debug)
        let near: Vec<usize> = (0..n).filter(|&i| self.cars[i].sim.position.with_y(0.0).distance(player.with_y(0.0)) < 120.0).collect();
        let fp: Vec<(Vec3, Quat, Vec3)> = near.iter().map(|&i| { let c = &self.cars[i]; let (cc, h) = footprint(c); (c.sim.position + c.sim.rotation * cc, c.sim.rotation, h) }).collect();
        let mut moves: Vec<Vec3> = vec![Vec3::ZERO; near.len()];
        let mut fixes = 0u32;
        let mut deepest = 0.0f32;
        for a in 0..near.len() {
            for b in (a + 1)..near.len() {
                let (ca, ra, ha) = fp[a];
                let (cb, rb, hb) = fp[b];
                if ca.with_y(0.0).distance_squared(cb.with_y(0.0)) > (ha.length() + hb.length()).powi(2) { continue; }
                let Some((axis, depth)) = obb_overlap_xz(ca, ra, ha, cb, rb, hb) else { continue };
                moves[a] += axis * (depth * 0.5 + 0.01);
                moves[b] -= axis * (depth * 0.5 + 0.01);
                fixes += 1;
                deepest = deepest.max(depth);
                // closing speed along the axis: equal masses, inelastic
                let (ia, ib) = (near[a], near[b]);
                self.cars[ia].dbg_sep |= 1; self.cars[ib].dbg_sep |= 1; // traffic24 (debug)
                { let (ida, idb) = (self.cars[ia].id, self.cars[ib].id); self.cars[ia].dbg_t25[2] = 1000.0 + idb as f32; self.cars[ib].dbg_t25[2] = 1000.0 + ida as f32; } // world26 (debug): overlap partner
                let vrel = (self.cars[ia].sim.velocity - self.cars[ib].sim.velocity).dot(axis);
                if vrel < 0.0 {
                    self.cars[ia].sim.velocity -= axis * vrel * 0.5;
                    self.cars[ib].sim.velocity += axis * vrel * 0.5;
                }
            }
            let (ca, ra, ha) = fp[a];
            for &(cb, rb, hb) in &self.solid_boxes {
                if ca.with_y(0.0).distance_squared(cb.with_y(0.0)) > (ha.length() + hb.length()).powi(2) { continue; }
                let Some((axis, depth)) = obb_overlap_xz(ca, ra, ha, cb, rb, hb) else { continue };
                moves[a] += axis * (depth + 0.01);
                fixes += 1;
                deepest = deepest.max(depth);
                let ia = near[a];
                self.cars[ia].dbg_sep |= 2; // traffic24 (debug)
                self.cars[ia].dbg_t25[2] = 999.0; // world26 (debug): overlap with a solid box (parked / player car)
                let vn = self.cars[ia].sim.velocity.dot(axis);
                if vn < 0.0 { self.cars[ia].sim.velocity -= axis * vn; }
            }
        }
        for (k, &i) in near.iter().enumerate() {
            let m = moves[k].with_y(0.0);
            if m != Vec3::ZERO && m.is_finite() {
                let m = m.clamp_length_max(1.0);
                let c = &mut self.cars[i];
                c.sim.position += m;
                if c.kinematic { c.kin_off = (c.kin_off + m).clamp_length_max(4.0); }
            }
        }
        if fixes > 0 { self.sep_stats.0 += fixes; self.sep_stats.1 = self.sep_stats.1.max(deepest); }
    }
}

/// traffic19: 1 = lane `e` runs on asphalt, 2 = mostly over sidewalk / plaza / grass, 0 = no mask data yet.
fn edge_road_state(graph: &LaneGraph, masks: &crate::road_mask::RoadMasks, e: usize) -> u8 {
    use crate::road_mask::Surface;
    let Some(ed) = graph.edges.get(e) else { return 0 };
    if masks.is_empty() { return 0; }
    let len = LaneGraph::polyline_length(&ed.polyline);
    let (mut road, mut other, mut run, mut run_max) = (0u32, 0u32, 0u32, 0u32);
    let n = ((len - 4.0) / 2.0).floor().max(0.0) as usize;
    for i in 0..=n {
        let d = if n == 0 { len * 0.5 } else { 2.0 + (len - 4.0) * i as f32 / n as f32 };
        let Some((p, _)) = graph.sample_edge(e, d) else { continue };
        match masks.surface(p, 2.0) {
            Some(Some(Surface::Road)) => { road += 1; run = 0; }
            Some(Some(_)) => { other += 1; run += 1; run_max = run_max.max(run); }
            _ => {}
        }
    }
    // off-road: mostly not asphalt, or >= 8 m in one piece over sidewalk / lot / grass.
    if road + other < 2 { 0 } else if (road as f32) < 0.6 * (road + other) as f32 || run_max >= 5 { 2 } else { 1 }
}

/// traffic19: cached `edge_road_state` (state slice per edge, 0 = not classified yet).
fn road_state(graph: &LaneGraph, masks: &crate::road_mask::RoadMasks, state: &mut [u8], e: usize) -> u8 {
    let v = state.get(e).copied().unwrap_or(0);
    if v != 0 { return v; }
    let v = edge_road_state(graph, masks, e);
    if v != 0 { if let Some(x) = state.get_mut(e) { *x = v; } }
    v
}

/// traffic17: XZ gap between the end of lane `a` and the start of lane `b` (junction crossing).
fn edge_gap(graph: &LaneGraph, a: usize, b: usize) -> f32 {
    match (graph.edges.get(a).and_then(|e| e.polyline.last()), graph.edges.get(b).and_then(|e| e.polyline.first())) {
        (Some(p), Some(q)) => p.with_y(0.0).distance(q.with_y(0.0)),
        _ => 0.0,
    }
}

/// traffic17: stable identity of a lane across graph joins (its end points, 10 cm grid).
fn edge_key(a: Vec3, b: Vec3) -> (i32, i32, i32, i32) {
    ((a.x * 10.0).round() as i32, (a.z * 10.0).round() as i32, (b.x * 10.0).round() as i32, (b.z * 10.0).round() as i32)
}

/// traffic17: XZ distance from `p` to the car's lane (edge, junction gap, next edge) and the lane direction there.
fn lane_error(graph: &LaneGraph, edge: usize, route: &[usize], p: Vec3) -> Option<(f32, Vec3)> {
    let e = graph.edges.get(edge)?;
    let q = p.with_y(0.0);
    let mut best: Option<(f32, Vec3)> = None;
    let mut seg = |a: Vec3, b: Vec3| {
        let (a, b) = (a.with_y(0.0), b.with_y(0.0));
        let d = b - a; let len = d.length();
        if len < 1e-4 { return; }
        let t = ((q - a).dot(d) / (len * len)).clamp(0.0, 1.0);
        let dist = (a + d * t).distance(q);
        if best.is_none_or(|x| dist < x.0) { best = Some((dist, d / len)); }
    };
    for w in e.polyline.windows(2) { seg(w[0], w[1]); }
    if let Some(n) = route.first().and_then(|&r| graph.edges.get(r)) {
        if let (Some(a), Some(b)) = (e.polyline.last(), n.polyline.first()) { seg(*a, *b); }
        for w in n.polyline.windows(2) { seg(w[0], w[1]); }
    }
    best
}

/// traffic17: first junction cluster ahead on the route (other than `inside`): (cluster, distance to its node, entry lane).
fn next_junction(graph: &LaneGraph, jof: &dyn Fn(usize) -> Option<usize>, edge: usize, progress: f32, route: &[usize], inside: Option<usize>) -> Option<(usize, f32, usize)> {
    let mut d = 0.0f32;
    let mut prev: Option<usize> = None;
    for e in std::iter::once(edge).chain(route.iter().copied()) {
        let ed = graph.edges.get(e)?;
        let len = LaneGraph::polyline_length(&ed.polyline);
        d += match prev { None => (len - progress).max(0.0), Some(p) => edge_gap(graph, p, e) + len };
        if d > 45.0 { return None; }
        if let Some(j) = jof(ed.to) { if Some(j) != inside { return Some((j, d, e)); } }
        prev = Some(e);
    }
    None
}

/// traffic17: junction clusters of a joined graph: nodes with >= 3 distinct neighbours (or flagged by the
/// extractor) within 10 m of each other form one junction box. Returns (cluster per node, cluster centres).
fn junction_clusters(graph: &LaneGraph, outgoing: &[Vec<usize>]) -> (Vec<usize>, Vec<Vec3>) {
    let n = graph.nodes.len();
    let mut nb: Vec<HashSet<usize>> = vec![HashSet::new(); n];
    for e in &graph.edges {
        if e.from < n && e.to < n && e.from != e.to { nb[e.from].insert(e.to); nb[e.to].insert(e.from); }
    }
    let is_j: Vec<bool> = (0..n).map(|i| nb[i].len() >= 3 || (graph.nodes[i].junction && outgoing.get(i).is_some_and(|o| o.len() >= 2))).collect();
    const R: f32 = 10.0;
    let cell = |p: Vec3| ((p.x / R).floor() as i64, (p.z / R).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for i in 0..n { if is_j[i] { grid.entry(cell(graph.nodes[i].position)).or_default().push(i); } }
    let mut of = vec![usize::MAX; n];
    let mut centres = Vec::new();
    for i in 0..n {
        if !is_j[i] || of[i] != usize::MAX { continue; }
        let id = centres.len();
        let mut stack = vec![i];
        of[i] = id;
        let seed = graph.nodes[i].position; // traffic18
        let (mut sum, mut cnt) = (Vec3::ZERO, 0.0f32);
        while let Some(k) = stack.pop() {
            let p = graph.nodes[k].position;
            sum += p; cnt += 1.0;
            let (cx, cz) = cell(p);
            for dx in -1..=1 { for dz in -1..=1 {
                for &m in grid.get(&(cx + dx, cz + dz)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    // traffic18: + within 16 m of the seed - chaining made whole avenues of skeleton forks ONE box (long waits).
                    if of[m] == usize::MAX && graph.nodes[m].position.with_y(0.0).distance(p.with_y(0.0)) <= R && graph.nodes[m].position.with_y(0.0).distance(seed.with_y(0.0)) <= 16.0 && (graph.nodes[m].position.y - p.y).abs() < 4.0 {
                        of[m] = id; stack.push(m);
                    }
                }
            }}
            if cnt > 64.0 { break; } // a dense parking-lot mesh: do not chain a whole district into one box
        }
        centres.push(sum / cnt.max(1.0));
    }
    (of, centres)
}

/// adopt7: distance along `poly` of the closest point to `p` (XZ), and whether `p` is past the end.
fn project_along(poly: &[Vec3], p: Vec3) -> (f32, bool) {
    let mut best = (f32::MAX, 0.0f32);
    let mut along = 0.0f32;
    let mut past_end = false;
    let n = poly.len();
    for (i, pair) in poly.windows(2).enumerate() {
        let a = pair[0].with_y(0.0); let b = pair[1].with_y(0.0); let q = p.with_y(0.0);
        let d = b - a; let len = d.length();
        if len < 1e-5 { continue; }
        let t = (q - a).dot(d) / (len * len);
        let tc = t.clamp(0.0, 1.0);
        let dist = (a + d * tc).distance(q);
        if dist < best.0 { best = (dist, along + len * tc); past_end = i + 2 == n && t >= 1.0; }
        along += len;
    }
    let total = along;
    (best.1, past_end || best.1 >= total - 0.05)
}

/// adopt7: nearest lane point whose direction is within ~60 degrees of `fwd`: (edge, along).
/// traffic17: scored by distance + heading difference (a crossing lane 1 m nearer no longer wins).
fn nearest_lane_heading(graph: &LaneGraph, p: Vec3, fwd: Vec3) -> Option<(usize, f32)> {
    let mut best: Option<(f32, usize, f32)> = None;
    for e in &graph.edges {
        let (Some(a), Some(b)) = (e.polyline.first(), e.polyline.last()) else { continue };
        // cheap reject: segment bounding circle
        let mid = (*a + *b) * 0.5;
        let r = a.distance(*b) * 0.5 + 25.0;
        if mid.with_y(0.0).distance(p.with_y(0.0)) > r { continue; }
        let mut along = 0.0;
        for w in e.polyline.windows(2) {
            let d = (w[1] - w[0]).with_y(0.0);
            let len = d.length();
            if len < 1e-4 { continue; }
            let dir = d / len;
            let t = ((p - w[0]).with_y(0.0).dot(dir)).clamp(0.0, len);
            let q = w[0].with_y(0.0) + dir * t;
            let dist = q.distance(p.with_y(0.0)) + (w[0].y - p.y).abs() * 2.0;
            let score = dist + (1.0 - dir.dot(fwd)) * 6.0;
            if dir.dot(fwd) > 0.5 && best.is_none_or(|b| score < b.0) {
                best = Some((score, e.id, along + t));
            }
            along += len;
        }
    }
    best.filter(|b| b.0 < 25.0).map(|b| (b.1, b.2))
}

/// adopt7: point `distance` metres along edge `edge` and then along `route`.
/// traffic17: continuous through the junction gap between one lane's end and the next lane's start
/// (was: jumped straight to the next lane start - far cars hopped sideways at every junction).
fn route_point(graph: &LaneGraph, edge: usize, distance: f32, route: &[usize]) -> Option<Vec3> {
    let mut d = distance.max(0.0);
    let mut prev_end: Option<Vec3> = None;
    for e in std::iter::once(edge).chain(route.iter().copied()) {
        let poly = &graph.edges.get(e)?.polyline;
        let (Some(&first), Some(&last)) = (poly.first(), poly.last()) else { return prev_end };
        if let Some(pe) = prev_end {
            let g = pe.with_y(0.0).distance(first.with_y(0.0));
            if d <= g && g > 1e-3 { return Some(pe.lerp(first, d / g)); }
            d -= g;
        }
        let len = LaneGraph::polyline_length(poly);
        if d <= len { return graph.sample_edge(e, d).map(|x| x.0); }
        d -= len;
        prev_end = Some(last);
    }
    prev_end
}

/// A small adapter useful in headless tests and for the first adoption pass.
/// road155 diag (STILWATER_LOT155_DBG="x,z,r"): traffic cars + lanes around a spot (USER s155 video: cars drive
/// through the Bavogian Plaza lot and over the roll-off dumpsters). Log only.
pub fn lot155_dbg() -> Option<(f32, f32, f32)> {
    static V: std::sync::OnceLock<Option<(f32, f32, f32)>> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_LOT155_DBG").ok().and_then(|v| { let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect(); (p.len() == 3).then(|| (p[0], p[1], p[2])) }))
}
static LOT155_T: std::sync::Mutex<(f32, u32)> = std::sync::Mutex::new((0.0, 0));
impl TrafficDirector {
    /// road155 diag: every 1 s the cars within r of (x,z); at 5 s / 20 s the lanes there with their road-mask classes.
    pub fn lot155_diag(&mut self, dt: f32) -> Vec<String> {
        let mut out155 = Vec::new();
        let Some((x, z, r)) = lot155_dbg() else { return out155 };
        let c0 = Vec3::new(x, 0.0, z);
        let Ok(mut g) = LOT155_T.lock() else { return out155 };
        g.0 += dt;
        if g.0 < 1.0 { return out155; }
        g.0 = 0.0; g.1 += 1;
        let tick = g.1;
        drop(g);
        let sname = |s: Option<Option<crate::road_mask::Surface>>| match s { Some(Some(crate::road_mask::Surface::Road)) => "R", Some(Some(crate::road_mask::Surface::Walk)) => "W", Some(Some(crate::road_mask::Surface::Yard)) => "Y", Some(None) => "-", None => "?" };
        for c in &self.cars {
            let p = c.sim.position;
            if p.with_y(0.0).distance(c0) > r { continue; }
            let off = lane_error(&self.graph, c.edge, &c.route, p).map_or(-1.0, |l| l.0);
            let (a, b) = self.graph.edges.get(c.edge).map_or((Vec3::ZERO, Vec3::ZERO), |e| (*e.polyline.first().unwrap_or(&Vec3::ZERO), *e.polyline.last().unwrap_or(&Vec3::ZERO)));
            out155.push(format!("road155 car {} {} at ({:.1},{:.2},{:.1}) v {:.1} kin {} edge {} ({:.0},{:.0})->({:.0},{:.0}) fit {} offroad {} off_lane {:.1} avoid {:.1} nudge {:.1} panic {:.1} pursue {} wait {} blocked {:.1} mask {} tex {:?} route {:?}",
                c.id, c.resource, p.x, p.y, p.z, c.sim.velocity.length(), c.kinematic, c.edge, a.x, a.z, b.x, b.z, self.fit_done.get(c.edge).copied().unwrap_or(9), self.offroad.get(c.edge).copied().unwrap_or(9), off, c.avoid, c.nudge, c.panic_t, self.pursue34.contains_key(&c.id), c.waiting, c.blocked_time, sname(self.masks.surface(p, 2.0)), self.masks.texture(p), &c.route[..c.route.len().min(4)]));
        }
        if tick == 5 || tick == 20 {
            for (i, e) in self.graph.edges.iter().enumerate() {
                if !e.polyline.iter().any(|q| q.with_y(0.0).distance(c0) < r) { continue; }
                let len = LaneGraph::polyline_length(&e.polyline);
                let n = ((len / 4.0).ceil() as usize).max(1);
                let mut s = String::new();
                for k in 0..=n { if let Some((q, _)) = self.graph.sample_edge(i, len * k as f32 / n as f32) { s += &format!(" ({:.0},{:.0}){}", q.x, q.z, sname(self.masks.surface(q, 2.0))); } }
                out155.push(format!("road155 lane {} t{} fit {} offroad {} len {:.0}:{}", i, tick, self.fit_done.get(i).copied().unwrap_or(9), self.offroad.get(i).copied().unwrap_or(9), len, s));
            }
        }
        out155
    }
}

pub struct FlatGround(pub f32);
impl Ground for FlatGround { fn raycast(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<sr_vehicle::sim::RayHit> {
    if dir.y >= -1e-6 { return None; } let t = (self.0 - origin.y) / dir.y;
    (t >= 0.0 && t <= max).then_some(sr_vehicle::sim::RayHit { distance: t, normal: Vec3::Y })
} }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn density_is_bounded_and_wraps_hours() { let d = Density { day_target: 10, night_target: 4, local_cap: 7, ..Default::default() }; assert_eq!(d.target(12.0), 7); assert_eq!(d.target(25.0), 4); }
    #[test] fn config_is_safe() { let c = TrafficConfig::default(); assert!(c.spawn_max > c.spawn_min); assert!(c.despawn_radius > c.spawn_max); assert!(c.max_cars > 0); }
    #[test] fn bad_dt_does_not_escape_policy() { let mut d = TrafficDirector::default(); d.update(f32::NAN, Vec3::ZERO, 12.0, &FlatGround(0.0), &mut EmptyFactory); assert!(d.cars.is_empty()); }
    fn line_graph(x: f32) -> LaneGraph {
        use crate::lane_graph::{LaneEdge, LaneNode};
        let n = |id, z: f32| LaneNode { id, position: Vec3::new(x, 0.0, z), width: 8.0, lanes: 1, junction: false };
        let e = |id, from, to, a: f32, b: f32| LaneEdge { id, from, to, polyline: vec![Vec3::new(x, 0.0, a), Vec3::new(x, 0.0, b)], width: 8.0, lanes: 1, speed_mps: 10.0, bidirectional: true };
        LaneGraph { nodes: vec![n(0, 0.0), n(1, 50.0)], edges: vec![e(0, 0, 1, 0.0, 50.0), e(1, 1, 0, 50.0, 0.0)] }
    }
    // traffic16: the join runs on the worker thread and lands in `graph`; removing a chunk rejoins.
    #[test] fn threaded_join_lands_and_follows_unload() {
        let mut d = TrafficDirector::default();
        d.set_graph("a", std::sync::Arc::new(line_graph(0.0)));
        d.set_graph("b", std::sync::Arc::new(line_graph(100.0)));
        d.rebuild_blocking(std::time::Duration::from_secs(5));
        assert_eq!(d.graph.edges.len(), 4);
        assert_eq!(d.outgoing.len(), d.graph.nodes.len());
        d.unload_chunk("b");
        d.rebuild_blocking(std::time::Duration::from_secs(5));
        assert_eq!(d.graph.edges.len(), 2);
        d.threaded = false;
        d.set_graph("c", std::sync::Arc::new(line_graph(200.0)));
        d.rebuild_if_needed();
        assert_eq!(d.graph.edges.len(), 4);
    }
    #[test] fn view_cone_hides_behind_and_side() {
        let v = TrafficView { position: Vec3::ZERO, forward: Vec3::NEG_Z, horizontal_half_fov: 0.8, vertical_half_fov: 0.55 };
        assert!(v.contains(Vec3::new(0.0, 0.0, -100.0), 0.0));
        assert!(v.contains(Vec3::new(20.0, 0.0, -100.0), 0.0));
        assert!(!v.contains(Vec3::new(100.0, 0.0, 0.0), 0.1));
        assert!(!v.contains(Vec3::new(0.0, 0.0, 50.0), 0.1));
        assert!(!hidden(Some(&v), &FlatGround(-10.0), Vec3::new(0.0, 0.0, -60.0)));
        assert!(hidden(Some(&v), &FlatGround(-10.0), Vec3::new(0.0, 0.0, 60.0)));
        assert!(hidden(None, &FlatGround(0.0), Vec3::ZERO));
    }
    // traffic17: a 4-arm cross (centre node 0, arms 1..4 at 40 m) with lanes both ways.
    fn cross_graph() -> LaneGraph {
        use crate::lane_graph::{LaneEdge, LaneNode};
        let arms = [Vec3::new(40.0, 0.0, 0.0), Vec3::new(-40.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 40.0), Vec3::new(0.0, 0.0, -40.0)];
        let mut nodes = vec![LaneNode { id: 0, position: Vec3::ZERO, width: 10.0, lanes: 2, junction: true }];
        for (i, a) in arms.iter().enumerate() { nodes.push(LaneNode { id: i + 1, position: *a, width: 8.0, lanes: 2, junction: false }); }
        let mut edges = Vec::new();
        for (i, a) in arms.iter().enumerate() {
            let side = Vec3::new(-a.z, 0.0, a.x).normalize() * 2.0;
            let id = edges.len();
            edges.push(LaneEdge { id, from: i + 1, to: 0, polyline: vec![*a + side, side * 1.0 + a.normalize() * 4.0], width: 8.0, lanes: 2, speed_mps: 10.0, bidirectional: true });
            let id = edges.len();
            edges.push(LaneEdge { id, from: 0, to: i + 1, polyline: vec![-side + a.normalize() * 4.0, *a - side], width: 8.0, lanes: 2, speed_mps: 10.0, bidirectional: true });
        }
        LaneGraph { nodes, edges }
    }
    #[test] fn route_point_is_continuous_through_the_junction_gap() {
        let g = cross_graph();
        // edge 0 comes in from +X, edge 3 leaves towards -X.
        let len0 = LaneGraph::polyline_length(&g.edges[0].polyline);
        let mut last = route_point(&g, 0, 0.0, &[3]).unwrap();
        let mut d = 0.25;
        while d < len0 + 30.0 {
            let p = route_point(&g, 0, d, &[3]).unwrap();
            assert!(p.distance(last) < 0.6, "jump {} at {d}", p.distance(last));
            last = p; d += 0.25;
        }
    }
    #[test] fn choose_next_never_u_turns_and_dead_end_is_none() {
        let g = cross_graph();
        let out = build_outgoing(&g);
        let mut rng = Rng(7);
        for _ in 0..200 {
            let n = TrafficDirector::choose_next(&g, &out, 0, &mut rng).unwrap();
            assert_ne!(g.edges[n].to, g.edges[0].from, "U-turn picked");
        }
        // an outgoing arm ends at a dead end (arm node has only the incoming twin): no U-turn twin.
        assert_eq!(TrafficDirector::choose_next(&g, &out, 1, &mut rng), None);
    }
    #[test] fn cross_centre_is_one_junction_and_found_ahead() {
        let g = cross_graph();
        let out = build_outgoing(&g);
        let (of, centres) = junction_clusters(&g, &out);
        assert_eq!(centres.len(), 1);
        assert_eq!(of[0], 0);
        assert!(of[1..].iter().all(|&j| j == usize::MAX));
        let jof = |n: usize| of.get(n).copied().filter(|&j| j != usize::MAX);
        let (j, d, entry) = next_junction(&g, &jof, 0, 10.0, &[3], None).unwrap();
        assert_eq!((j, entry), (0, 0));
        assert!((d - (LaneGraph::polyline_length(&g.edges[0].polyline) - 10.0)).abs() < 0.01);
    }
    #[test] fn lane_error_measures_offset_and_heading() {
        let g = cross_graph();
        let a = g.edges[0].polyline[0];
        let (err, dir) = lane_error(&g, 0, &[], a + Vec3::new(-10.0, 0.0, 1.5)).unwrap();
        assert!((err - 1.5).abs() < 0.01);
        assert!(dir.x < -0.99);
    }
    #[test] fn join_keeps_cars_on_their_lane() {
        // the same graph joined again (as after a chunk stream) maps the lane by its end points, not the nearest lane.
        let g = cross_graph();
        let mut d = TrafficDirector::default();
        d.threaded = false;
        d.set_graph("x", std::sync::Arc::new(g.clone()));
        d.rebuild_if_needed();
        let e = d.graph.edges.iter().position(|e| e.polyline == g.edges[2].polyline).unwrap();
        let key = [*d.graph.edges[e].polyline.first().unwrap(), *d.graph.edges[e].polyline.last().unwrap()];
        d.set_graph("y", std::sync::Arc::new(line_graph(300.0)));
        let job = JoinJob { generation: 1, graphs: d.graphs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(), sanitize: false, raw: false,
            // car standing across the road nearer to another lane: must still get its own lane back.
            cars: vec![(9, Vec3::new(0.0, 0.0, 0.0), Vec3::X, vec![key])] };
        let r = run_join(job, &mut HashMap::new());
        let (_, snap) = &r.snaps[0];
        let (ne, _, _, exact) = snap.clone().unwrap();
        assert!(exact);
        assert_eq!(r.graph.edges[ne].polyline, g.edges[2].polyline);
    }
    struct EmptyFactory;
    impl VehicleFactory for EmptyFactory { fn make(&mut self, _: Option<&str>, _: Vec3, _: Vec3) -> Result<(Car, HandlingParams, String), String> { Err("test factory".into()) } }
}
