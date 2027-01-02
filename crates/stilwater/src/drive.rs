// SPDX-License-Identifier: Apache-2.0
//! Driving: get into a car and drive it through the streamed city.
//!
//! - In walk mode, F next to a car (within [`ENTER_RADIUS`] m of its body)
//!   gets in; with no car near, one ([`SPAWN_CAR`]) is spawned beside the
//!   player first. F again gets out on the driver side (engine +X = left).
//! - The parked demo cars of `entities.rs` are taken over once placed: each
//!   becomes an `sr-physics` vehicle in the player's `PhysicsWorld`, so cars
//!   hit the city collision and each other, and the walking player bumps
//!   into them.
//! - Driving: W throttle, S brake / reverse, A/D steer, Space handbrake. The
//!   chase camera trails the car; the mouse orbits it and it swings back
//!   behind the car after [`ORBIT_HOLD`] s without mouse input.
//! - Rendering: each car is one model for the body (plus every non-wheel
//!   part) and one model per wheel part (and its hubs), drawn at
//!   `car * sim.wheel_offset(i) * part.world`, so wheels spin, steer and
//!   follow the suspension.
//!
//! Car data (`.car_xbox2` + handling from the tables) is loaded on a
//! background thread at start. The demo cars' textures are already resident
//! (uploaded by `entities.rs`); the spawn car loads its own.
//!
//! Guessed (not from the game): enter radius, chase distances, exit offset,
//! spawn spot search, paint colours. Handling is the `sr-vehicle` model.

use sr_vehdamage::{DamageCatalog, DamageStage, EffectKind, VehicleDamage}; // vehdamage
use crate::entities::{self, Rgba};
use crate::player::Player;
use glam::{Mat4, Quat, Vec3};
use sr_formats::vpp::PackSet;
use sr_physics::{PhysicsWorld, VehicleId};
use sr_render::{EntityDraw, EntityInstance, EntityShade, FlyCamera, GpuModel, GpuTexture, ModelVertex, Renderer};
use sr_vehicle::sim::Controls;
use sr_vehicle::{Car, Geometry, HandlingParams};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use winit::keyboard::KeyCode;

/// Car spawned when F is pressed with no car near.
/// polish56: STILWATER_JACKHOP56_DIAG=1 per-frame drawn feet / pelvis trace around a car-jack (pull + enter).
fn jackhop56_diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JACKHOP56_DIAG").is_ok_and(|v| v.trim() == "1"))
}
/// veh55: STILWATER_VEH55_DIAG=1 per-frame enter / exit trace.
fn diag55() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VEH55_DIAG").is_ok_and(|v| v.trim() == "1"))
}

pub const SPAWN_CAR: &str = "car_2dr_sports05";
/// sr2cars43: STILWATER_SR2CARS43_SPAWN (veh27 live: spawn an SR2 car beside the player).
fn sr2_spawn43() -> Option<String> {
    static V: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    V.get_or_init(|| std::env::var("STILWATER_SR2CARS43_SPAWN").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && v != "0")).clone()
}
/// Get in when the player is this close to a car's body (metres).
pub const ENTER_RADIUS: f32 = 3.0;
/// drive147 RUNIN147 (#261): F reach for the animated enter (see veh_enter::runin147_on); old ENTER_RADIUS when off.
pub(crate) fn enter_radius147() -> f32 { if crate::veh_enter::on() && crate::veh_enter::runin147_on() { crate::veh_enter::RUNIN147_RADIUS } else { ENTER_RADIUS } }
/// Mouse orbit is kept this long before the camera swings back (seconds; old guess, unused since motion12).
#[allow(dead_code)]
pub const ORBIT_HOLD: f32 = 1.2;
/// motion12: retail ASVCT (camera_free.xtbl, VERIFIED): user camera orientation kept 3.0 s while moving,
/// 0.5 s when stationary (speed^2 <= 1.0 (m/s)^2), then the camera swings back behind the vehicle.
const ASVCT_DEFAULT_TIME: f32 = 3.0;
const ASVCT_STATIONARY_TIME: f32 = 0.5;
const ASVCT_STATIONARY_THRESHOLD: f32 = 1.0;
/// Chase camera pitch (degrees) and lag rates (1/s).
#[allow(dead_code)]
const CHASE_PITCH: f32 = -10.0; // motion12: unused, pitch now from Follow_Height vs Lookat_Offset
const RETURN_RATE: f32 = 3.0;
const FOLLOW_RATE: f32 = 10.0;
/// Log the speed this often while driving (seconds).
const SPEED_LOG_SECS: f32 = 2.0;
/// Steering input ramp (full lock per second) towards / back to centre.
const STEER_RATE: f32 = 2.5;
const STEER_RETURN: f32 = 5.0;
/// drive35: old-path analog pad stick rate (STILWATER_STEER35=0 only). GUESSED.
const PAD_STEER_RATE: f32 = 8.0;
/// drive38: getting out of a car on its roof plays the retail climb-out clip gml1_dr_clm_ovr. STILWATER_OVR38=0 = old.
pub fn ovr38_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_OVR38").map_or(true, |v| v.trim() != "0"))
}
/// drive36: STILWATER_CRASHDMG36=0 = old per-frame collision damage (every frame of a wall scrape
/// was a new impact: 38 contacts in 1.5 s = 4000 hp). New: one impact per contact event (same wall
/// normal, contact gap < CRASH36_GAP s) charged once at its peak closing speed, plus the retail
/// gameplay_constants.xtbl vehicle_collision damage_front_back_reduction_factor 0.67 for front/back hits.
/// world147 SMOKE147 (#246): engine smoke from the hood seam (fx.rs engine_smoke147). STILWATER_SMOKE147=0 = old.
pub(crate) fn smoke147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SMOKE147").map_or(true, |v| v.trim() != "0"))
}

pub fn crashdmg36_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CRASHDMG36").map_or(true, |v| v.trim() != "0"))
}
/// drive36: a contact that ends and starts again within this gap is the same impact (GUESSED).
const CRASH36_GAP: f32 = 0.35;
/// drive36: retail gameplay_constants.xtbl vehicle_collision/damage_front_back_reduction_factor.
const CRASH36_FRONT_BACK: f32 = 0.67;
/// crash133 CRASH133 (#174): retail SR1 crash damage per unit impulse (hp per kg*m/s; 0x82259190 lfs [0x8208A060] = 0.0055, VERIFIED).
const CRASH133_HP_PER_IMP: f32 = 0.0055;
/// crash133: retail gameplay_constants.xtbl vehicle_collision/damage_attacker_bonus_factor (0x838F83D8, VERIFIED).
const CRASH133_ATTACK: f32 = 2.0;
/// crash133 CRASH133: retail crash damage formula (see CRASH133_HP_PER_IMP). STILWATER_CRASH133=0 = old drive36 formula.
pub fn crash133_on() -> bool { sr_physics::vehicle::crash133_on() }

/// drive35: STILWATER_STEER35=0 = old keyboard ramp (2.5 / 5.0 per s = 0.4 s to full lock).
pub fn steer35_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STEER35").map_or(true, |v| v.trim() != "0"))
}

/// drive35: retail steering wheel (vehicles.xtbl <Steering>): the wheel angle moves towards the input's
/// angle at Steering_Wheel_Max_Speed deg/s (Max_Return_Speed when centring or reversing), slowing down
/// inside Damp_Angle of the target (sports05: 720 / 900 deg/s, damp 25 deg, lock 35 deg -> full lock in
/// ~0.1 s instead of 0.4 s). Units = road wheel degrees (the damp angle is in the same range as the
/// 35 deg lock). Damping form (linear rate, exponential inside the damp angle) GUESSED. Normalised steer.
pub fn steer35_step(cur: f32, target: f32, dt: f32, st: &sr_vehicle::handling::SteeringParams) -> f32 {
    let lock = st.max_angle.max(1.0);
    let returning = target == 0.0 || target * cur < 0.0 || target.abs() < cur.abs();
    let (rate, damp) = if returning {
        (st.wheel_max_return_speed, st.wheel_return_damp_angle)
    } else {
        (st.wheel_max_speed, st.wheel_damp_angle)
    };
    let (rate, damp) = (rate.max(30.0), damp.max(0.5));
    let err = (target - cur) * lock; // degrees
    let mut step = rate * dt; // degrees this frame at full speed
    if err.abs() <= damp {
        step = step.min(err.abs() * (1.0 - (-dt * rate / damp).exp()));
    }
    cur + (err.signum() * step.min(err.abs())) / lock
}
/// drive53: STILWATER_KEYSTEER53 = speed-dependent keyboard steer press rate (default ON, =0 old).
pub fn keysteer53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_KEYSTEER53").map_or(true, |v| v.trim() != "0")) // drive53: default ON after qa53 GREEN (render12_6024)
}
/// drive53: keyboard press rate (normalised steer units/s) at forward speed `v` m/s: 5.0 up to 30 km/h, 2.25 from
/// 120 km/h, linear between. GUESSED (Codex steer_input53 proposal; retail PC keys = full virtual stick, the
/// retail console stick was analog so players never sent full lock at speed).
pub fn keysteer53_rate(v: f32) -> f32 {
    let t = ((v * 3.6 - 30.0) / 90.0).clamp(0.0, 1.0);
    5.0 + (2.25 - 5.0) * t
}
/// drive35: STILWATER_PADSTEER35=0 = old (pad stick mapped to the digital A/D keys = full lock).
pub fn padsteer35_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PADSTEER35").map_or(true, |v| v.trim() != "0"))
}
const PAINT: [[f32; 3]; 5] = [[0.55, 0.08, 0.06], [0.08, 0.2, 0.5], [0.85, 0.85, 0.82], [0.1, 0.1, 0.1], [0.9, 0.6, 0.05]];

/// Everything needed to put a car into the world.
pub(crate) struct CarData {
    pub(crate) car: Car,
    pub(crate) params: HandlingParams,
    /// Decoded textures; `None` when another module already uploaded them.
    textures: Option<Vec<Rgba>>,
}
impl CarData {
    /// sr2cars41: SR2 car built by sr2_cars.rs (textures decoded there).
    pub(crate) fn new_sr2(car: Car, params: HandlingParams, textures: Vec<Rgba>) -> Self { Self { car, params, textures: Some(textures) } } // sr2cars41
}

/// GPU models of one car type.
pub(crate) struct CarModels { // adopt7: pub(crate) for traffic.rs
    pub(crate) body: GpuModel,
    /// (wheel index, part rest transform, model)
    pub(crate) wheels: Vec<(usize, Mat4, GpuModel)>,
    _textures: Vec<Arc<GpuTexture>>,
    /// veh27: body without the front doors + one model per front door (part index, door-rest frame),
    /// drawn instead of `body` while a door is open.
    pub(crate) nodoor: Option<GpuModel>,
    pub(crate) doors: Vec<(usize, GpuModel)>,
    /// fix173 STEERWHL173 (#205): body without the steering wheel + the wheel (around its hub) for the driven car.
    pub(crate) steer173: Option<Steer173>,
}

/// fix173 STEERWHL173 (#205): the steering wheel cut out of the body mesh (see wheel173_split).
pub(crate) struct Steer173 {
    pub(crate) nowheel: GpuModel,
    pub(crate) wheel: GpuModel,
    pub(crate) pivot: Vec3,
    pub(crate) axis: Vec3,
}

/// fix173 STEERWHL173 (#205 'steering wheel mesh does not turn'): STILWATER_STEERWHL173=0 = old (static wheel).
pub(crate) fn steerwhl173_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STEERWHL173").map_or(true, |v| v.trim() != "0"))
}

/// world175 SPOKE175 switch (#205): STILWATER_SPOKE175=0 = only the rim turns.
fn spoke175_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPOKE175").map_or(true, |v| v.trim() != "0"))
}
/// Half height (m) of the rim disc the spokes must lie in (GUESSED).
const SPOKE175_H: f32 = 0.07;
/// world176: how far (m) a whole spoke island may lean back from the rim plane (GUESSED; sports05 0.104, indicator stalks start at 0.13).
const SPOKE176_DEEP: f32 = 0.11;

/// fix173: wheel turn at full steer (rad). GUESSED ~100 deg: the retail full-lock pose gml1_dr_dr_ster_lft/_rgt moves the
/// right hand 0.21-0.32 m (play141b steer141 test) = ~100 deg of a ~0.19 m rim. No retail wheel angle found (SR1 cars have no
/// steering wheel part / bone: the wheel is a loose mesh island in the body, test sr-vehicle car173_wheel).
pub(crate) const WHEEL173_MAX: f32 = 1.75; // world175: + traffic.rs

/// fix173 STEERWHL173: `car` with the steering wheel cut out of its body (for the vdmg33 dented copy), None = no wheel found / off.
fn wheel173_body(car: &Car) -> Option<Car> {
    if !steerwhl173_on() { return None; }
    let (nw, _, _, _) = wheel173_split(car, &car.body)?;
    let mut c2 = car.clone();
    c2.body = nw;
    Some(c2)
}

/// fix173 (#205): find the steering wheel in a car body: connected mesh islands (vertices merged by position, 1 mm); the rim =
/// the biggest island on the driver side (+X) in front of the 'driver' locator that is a flat disc 0.25-0.46 m across (thickness
/// < 0.22 m) + every island inside its box (spokes / hub / horn). Returns (body without them, the wheel with its hub at the
/// origin, hub position, wheel axis (sign: + angle = the top of the rim moves to +X = a left turn)). GUESSED heuristic
/// (VERIFIED on car_4dr_standard05 / police01 / taxi01 / compact01 / sports05 / SUV_4dr_03 islands, job 17711).
fn wheel173_split(car: &Car, g: &Geometry) -> Option<(Geometry, Geometry, Vec3, Vec3)> {
    if car.wheels.len() < 4 { return None; } // bikes (handlebars) / odd rigs: not a steering wheel
    let mut key: HashMap<(i32, i32, i32), usize> = HashMap::new();
    let vid: Vec<usize> = g.positions.iter().map(|p| { let k = ((p[0] * 1000.0).round() as i32, (p[1] * 1000.0).round() as i32, (p[2] * 1000.0).round() as i32); let n = key.len(); *key.entry(k).or_insert(n) }).collect();
    let mut par: Vec<usize> = (0..key.len()).collect();
    fn find(p: &mut [usize], mut x: usize) -> usize { while p[x] != x { p[x] = p[p[x]]; x = p[x]; } x }
    for t in g.indices.chunks_exact(3) {
        let a = find(&mut par, vid[t[0] as usize]);
        for &k in &t[1..] { let b = find(&mut par, vid[k as usize]); if a != b { par[b] = a; } }
    }
    let roots: Vec<usize> = g.indices.chunks_exact(3).map(|t| find(&mut par, vid[t[0] as usize])).collect();
    let mut comp: HashMap<usize, (Vec3, Vec3, usize)> = HashMap::new();
    for (ti, t) in g.indices.chunks_exact(3).enumerate() {
        let e = comp.entry(roots[ti]).or_insert((Vec3::splat(9e9), Vec3::splat(-9e9), 0));
        for &k in t { let p = Vec3::from(g.positions[k as usize]); e.0 = e.0.min(p); e.1 = e.1.max(p); }
        e.2 += 1;
    }
    let drv = car.locators.iter().find(|l| l.name.eq_ignore_ascii_case("driver")).map(|l| Vec3::from(l.position));
    let (rim, &(lo, hi, rim_tris)) = comp.iter().filter(|(_, (lo, hi, nt))| {
        let c = (*lo + *hi) * 0.5;
        let s = *hi - *lo;
        let mut e = [s.x, s.y, s.z];
        e.sort_by(|a, b| b.total_cmp(a));
        c.x > 0.1 && c.x < 0.8 && c.y > -0.9 && c.y < 0.9 && c.z > -0.6 && c.z < 1.4 && e[0] >= 0.25 && e[0] <= 0.46 && e[1] >= 0.22
            && e[0] / e[1].max(1e-3) < 1.35 && e[2] < 0.22 && *nt >= 24 && drv.is_none_or(|d| (c.x - d.x).abs() < 0.22 && c.z > d.z)
    }).max_by_key(|(_, v)| v.2)?;
    let rim = *rim;
    let pad = Vec3::splat(0.03);
    let sel: HashSet<usize> = comp.iter().filter(|(r, (l, h, _))| **r == rim || (l.cmpge(lo - pad).all() && h.cmple(hi + pad).all())).map(|(r, _)| *r).collect();
    // axis = smallest principal direction of the rim vertices (power iteration on trace*I - C)
    let mut pts: Vec<Vec3> = Vec::new();
    let mut seen = HashSet::new();
    for (ti, t) in g.indices.chunks_exact(3).enumerate() {
        if roots[ti] != rim { continue; }
        for &k in t { if seen.insert(vid[k as usize]) { pts.push(Vec3::from(g.positions[k as usize])); } }
    }
    let pivot = (lo + hi) * 0.5;
    let mean = pts.iter().copied().sum::<Vec3>() / pts.len().max(1) as f32;
    let mut c = glam::Mat3::ZERO;
    for p in &pts { let d = *p - mean; c += glam::Mat3::from_cols(d * d.x, d * d.y, d * d.z); }
    let tr = c.x_axis.x + c.y_axis.y + c.z_axis.z;
    let m = glam::Mat3::from_diagonal(Vec3::splat(tr)) - c;
    let mut n = Vec3::new(0.3, 0.4, -0.85).normalize();
    for _ in 0..64 { n = (m * n).normalize_or_zero(); if n == Vec3::ZERO { return None; } }
    let u = (Vec3::Y - n * n.dot(Vec3::Y)).normalize_or_zero();
    if u == Vec3::ZERO { return None; }
    if n.cross(u).x < 0.0 { n = -n; }
    if std::env::var_os("STILWATER_WHEEL175_DUMP").is_some() { // world175: which other islands reach into the rim disc (the spokes?)
        let r0 = pts.iter().map(|p| { let d = *p - pivot; (d - n * d.dot(n)).length() }).fold(0.0f32, f32::max);
        let mut by: HashMap<usize, (u32, u32, f32, f32, Vec3, Vec3)> = HashMap::new();
        for (ti, t) in g.indices.chunks_exact(3).enumerate() {
            let e = by.entry(roots[ti]).or_insert((0, 0, 9.0, -9.0, Vec3::splat(9e9), Vec3::splat(-9e9)));
            e.0 += 1;
            let q: Vec<(f32, f32)> = t.iter().map(|&k| { let d = Vec3::from(g.positions[k as usize]) - pivot; let h = d.dot(n); (h, (d - n * h).length()) }).collect();
            if q.iter().all(|x| x.0.abs() < 0.15 && x.1 < r0 * 1.02) {
                e.1 += 1;
                for (&k, x) in t.iter().zip(&q) { e.2 = e.2.min(x.0); e.3 = e.3.max(x.0); let p = Vec3::from(g.positions[k as usize]) - pivot; e.4 = e.4.min(p); e.5 = e.5.max(p); }
            }
        }
        println!("W175 {} rim r {r0:.3} tris {rim_tris} pivot {pivot:.2} axis {n:.2} sel {}", car.name, sel.len());
        for (r, e) in by.iter().filter(|(_, e)| e.1 > 0) { println!("W175   {} island total {} in {} h {:.3}..{:.3} box {:.2}..{:.2}", if sel.contains(r) { "SEL" } else { "---" }, e.0, e.1, e.2, e.3, e.4, e.5); }
    }
    // world175 SPOKE175 (#205): on many SR1 cars the spokes / horn are one island with the steering column, so they reach out of the rim box and
    // stayed still. Triangles inside the rim disc (|height| < SPOKE175_H, within the rim radius) of islands that come near the hub turn too.
    let r175 = pts.iter().map(|p| { let d = *p - pivot; (d - n * d.dot(n)).length() }).fold(0.0f32, f32::max);
    let mut tri175: HashSet<usize> = HashSet::new();
    if spoke175_on() {
        let hr = |k: u32| { let d = Vec3::from(g.positions[k as usize]) - pivot; let h = d.dot(n); (h, (d - n * h).length()) };
        let mut by: HashMap<usize, (u32, Vec<usize>, f32)> = HashMap::new();
        for (ti, t) in g.indices.chunks_exact(3).enumerate() {
            if sel.contains(&roots[ti]) { continue; }
            let e = by.entry(roots[ti]).or_insert((0, Vec::new(), 9.0));
            e.0 += 1;
            let q = [hr(t[0]), hr(t[1]), hr(t[2])];
            if q.iter().all(|x| x.0.abs() < SPOKE175_H && x.1 < r175 * 1.02) { e.1.push(ti); for x in q { e.2 = e.2.min(x.1); } }
        }
        // world176: spokes that lean back to the hub (sports05: two 20-tri islands, 10 cm deep) are islands of their own that stay inside the rim
        // disc: those turn whole. Only a car without any such island gets the cut (its spokes hang on the column).
        let mut deep: HashMap<usize, (u32, u32, f32)> = HashMap::new();
        for (ti, t) in g.indices.chunks_exact(3).enumerate() {
            if sel.contains(&roots[ti]) { continue; }
            let e = deep.entry(roots[ti]).or_insert((0, 0, 9.0));
            e.0 += 1;
            let q = [hr(t[0]), hr(t[1]), hr(t[2])];
            if q.iter().all(|x| x.0.abs() < SPOKE176_DEEP && x.1 < r175 * 1.02) { e.1 += 1; for x in q { e.2 = e.2.min(x.1); } }
        }
        let whole: HashSet<usize> = deep.iter().filter(|(_, e)| e.0 == e.1 && e.0 >= 12 && e.2 < r175 * 0.35).map(|(r, _)| *r).collect();
        if !whole.is_empty() {
            tri175.extend((0..roots.len()).filter(|t| whole.contains(&roots[*t])));
        } else if sel.len() < 2 {
            for (_, (_, tris, rmin)) in by { if tris.len() >= 4 && rmin < r175 * 0.35 { tri175.extend(tris); } }
        }
        log::info!("spoke176: {} {} whole spoke islands, {} tris turn with the rim", car.name, whole.len(), tri175.len());
    }
    let mut nw = g.clone();
    let mut wh = g.clone();
    nw.indices.clear(); nw.draws.clear(); wh.indices.clear(); wh.draws.clear();
    for &(f, cnt, mat) in &g.draws {
        let (s1, s2) = (nw.indices.len() as u32, wh.indices.len() as u32);
        for (j, t) in g.indices[f as usize..(f + cnt) as usize].chunks_exact(3).enumerate() {
            let ti = f as usize / 3 + j;
            if sel.contains(&roots[ti]) || tri175.contains(&ti) { wh.indices.extend_from_slice(t); } else { nw.indices.extend_from_slice(t); }
        }
        if nw.indices.len() as u32 > s1 { nw.draws.push((s1, nw.indices.len() as u32 - s1, mat)); }
        if wh.indices.len() as u32 > s2 { wh.draws.push((s2, wh.indices.len() as u32 - s2, mat)); }
    }
    for p in &mut wh.positions { *p = (Vec3::from(*p) - pivot).into(); }
    log::info!("wheel173: {} steering wheel = {} islands, {} tris (rim {} tris, box ({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2})), hub ({:.2},{:.2},{:.2}) axis ({:.2},{:.2},{:.2}), driver locator {:?}",
        car.name, sel.len(), wh.indices.len() / 3, rim_tris, lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, pivot.x, pivot.y, pivot.z, n.x, n.y, n.z, drv);
    Some((nw, wh, pivot, n))
}

/// veh27: body geometry without the front door subtrees + each door subtree in its door's rest frame.
fn door_split(car: &Car, on_wheel: &HashSet<usize>) -> Option<(Geometry, Vec<(usize, Geometry)>)> {
    let doors: Vec<crate::veh_enter::DoorGeo> = crate::veh_enter::doors142(car).into_iter().map(|x| x.1).collect(); // car142 DOOR142: + rear doors (was front_doors)
    if doors.is_empty() {
        return None;
    }
    let in_door: HashSet<usize> = doors.iter().flat_map(|d| d.subtree.iter().copied()).collect();
    let mut body = car.body.clone();
    for (i, p) in car.parts.iter().enumerate() {
        if p.visible && !on_wheel.contains(&i) && !in_door.contains(&i) {
            let mut g = p.geometry.clone();
            g.transform(&p.world);
            body.append(&g);
        }
    }
    let mut out = Vec::new();
    for d in &doors {
        let inv = car.parts[d.part].world.inverse();
        let mut geo = Geometry::default();
        for &pi in &d.subtree {
            let p = &car.parts[pi];
            if !p.visible || on_wheel.contains(&pi) || p.geometry.indices.is_empty() {
                continue;
            }
            let mut g = p.geometry.clone();
            g.transform(&(inv * p.world));
            geo.append(&g);
        }
        if diag55() { // veh55: door faces - winding vs vertex normals, inward (towards the car) vs outward, per material
            let mut st: std::collections::BTreeMap<u16, [u32; 4]> = Default::default(); // [out ok, out flipped, in ok, in flipped]
            let det = car.parts[d.part].world.matrix3.determinant();
            for &(f, n, mi) in &geo.draws {
                for t in geo.indices[f as usize..(f + n) as usize].chunks_exact(3) {
                    let (a, b, c) = (Vec3::from(geo.positions[t[0] as usize]), Vec3::from(geo.positions[t[1] as usize]), Vec3::from(geo.positions[t[2] as usize]));
                    let fnrm = (b - a).cross(c - a);
                    let vn = geo.normals.get(t[0] as usize).map_or(Vec3::ZERO, |v| Vec3::from(*v)) + geo.normals.get(t[1] as usize).map_or(Vec3::ZERO, |v| Vec3::from(*v)) + geo.normals.get(t[2] as usize).map_or(Vec3::ZERO, |v| Vec3::from(*v));
                    let outward = vn.x * d.side > 0.0; // door rest frame ~ car axes
                    let ok = fnrm.dot(vn) >= 0.0;
                    let e = st.entry(mi).or_default();
                    e[(if outward { 0 } else { 2 }) + usize::from(!ok)] += 1;
                }
            }
            let tex: Vec<String> = st.keys().map(|&m| format!("{m}={}/{:x}", car.diffuse_texture(m as usize).unwrap_or("-"), car.materials.get(m as usize).map_or(0, |x| x.shader))).collect();
            if let Some((st55, fr55)) = crate::veh_enter::start_frac55(car, d.side) { log::info!("veh55 doorstart: {} side {:+} start ({:.2},{:.2}) door span frac {fr55:.2} seat {:?}", car.name, d.side, st55.x, st55.z, crate::veh_enter::seat(car, d.side).seat); }
            log::info!("veh55 doorfaces: {} part {} side {:+} det {det:.2} | per material [out ok, out flipped, in ok, in flipped]: {:?} | diffuse/shader {}", car.name, d.part, d.side, st, tex.join(" "));
        }
        if !geo.indices.is_empty() {
            out.push((d.part, geo));
        }
    }
    Some((body, out))
}

/// veh55 diag: mean diffuse texel (nearest, triangle centroid UV) of the front doors' faces, per material,
/// outward vs inward faces - is the dark inner door panel the texture or the lighting?
fn door_texels55(car: &Car, tx: &[Rgba]) {
    for d in crate::veh_enter::front_doors(car) {
        let mut acc: std::collections::BTreeMap<(u16, bool), ([f32; 3], u32)> = Default::default();
        for &pi in &d.subtree {
            let Some(p) = car.parts.get(pi) else { continue };
            let g = &p.geometry;
            for &(f, n, mi) in &g.draws {
                let Some(name) = car.diffuse_texture(mi as usize).map(str::to_ascii_lowercase) else { continue };
                let Some(t) = tx.iter().find(|t| t.name.to_ascii_lowercase() == name || t.name.to_ascii_lowercase().trim_end_matches(".tga") == name.trim_end_matches(".tga")) else { continue };
                for tri in g.indices[f as usize..(f + n) as usize].chunks_exact(3) {
                    let uv = tri.iter().fold([0.0f32; 2], |a, &i| { let u = g.uvs.get(i as usize).copied().unwrap_or_default(); [a[0] + u[0] / 3.0, a[1] + u[1] / 3.0] });
                    let vn = tri.iter().fold(Vec3::ZERO, |a, &i| a + g.normals.get(i as usize).map_or(Vec3::ZERO, |v| p.world.transform_vector3(Vec3::from(*v))));
                    let (x, y) = ((uv[0].rem_euclid(1.0) * t.w as f32) as usize % t.w.max(1) as usize, (uv[1].rem_euclid(1.0) * t.h as f32) as usize % t.h.max(1) as usize);
                    let o = (y * t.w as usize + x) * 4;
                    if o + 3 > t.rgba.len() { continue; }
                    let e = acc.entry((mi, vn.x * d.side > 0.0)).or_default();
                    for k in 0..3 { e.0[k] += t.rgba[o + k] as f32; }
                    e.1 += 1;
                }
            }
        }
        let s: Vec<String> = acc.iter().map(|((m, out), (c, n))| format!("m{m}{} n{n} rgb({:.0},{:.0},{:.0})", if *out { "out" } else { "IN" }, c[0] / *n as f32, c[1] / *n as f32, c[2] / *n as f32)).collect();
        log::info!("veh55 doortexel: {} side {:+} {}", car.name, d.side, s.join(" | "));
    }
}

/// veh27: part of a car type mesh list (CarPrep).
enum MeshKind {
    NoWheel173, // fix173 STEERWHL173
    Wheel173(Vec3, Vec3), // fix173 STEERWHL173: hub, axis
    Body,
    Wheel(usize, Mat4),
    NoDoor,
    Door(usize),
}

/// vehdamage: a wreck burns this long, then only smoulders (GUESSED).
const WRECK_BURN_SECS: f32 = 25.0;

/// A car in the physics world.
struct DriveCar {
    id: VehicleId,
    name: String,
    paint: [f32; 3],
    // vehdamage: hit points / stage (created once the damage tables are in).
    damage: Option<VehicleDamage>,
    /// Hardest chassis impact (closing speed, m/s) since the last damage pass.
    hit_speed: f32,
    /// drive36: current contact event (wall normal, peak closing speed already charged, s since last contact).
    imp36: Option<(Vec3, f32, f32)>,
    /// drive36: closing speed already charged for this frame's event (damage = f(hit_speed) - f(hit_prev36)).
    hit_prev36: f32,
    /// drive36: this frame's charged impact normal (car frame) for the front/back factor.
    hit_n36: Vec3,
    /// crash133: this frame's charged impact came from an 'attacker' car (retail x2, sr_physics Impact::attacker133).
    hit_att133: bool,
    /// Smoke / flame particle accumulator.
    emit: f32,
    /// Seconds since the car was wrecked.
    wreck_t: f32,
    /// veh27: open fraction of the front doors [driver, passenger].
    doors_open: [f32; 4], // car142 DOOR142: + rear doors [driver, passenger, rear +X, rear -X]
    /// car33: visible damage (own dented body copy), created on the first real crash.
    vis: Option<Box<crate::vdmg33::BodyDamage>>,
    /// car33: crash impacts since the last damage pass (world normal into the car, closing speed, world point).
    vis_hits: Vec<(Vec3, f32, Vec3)>,
}

impl DriveCar {
    fn wrecked(&self) -> bool {
        self.damage.as_ref().is_some_and(|d| d.stage() == DamageStage::Wreck)
    }
}

pub static QA_PARK132: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0); // phys132 QA
pub static QA_KILL132: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // phys132 QA
/// Driver input for one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct DriveKeys {
    pub throttle: bool,
    pub reverse: bool,
    pub left: bool,
    pub right: bool,
    pub handbrake: bool,
}

impl DriveKeys {
    pub fn from_keys(keys: &HashSet<KeyCode>) -> Self {
        let k = |c: KeyCode| keys.contains(&c);
        Self {
            throttle: k(KeyCode::KeyW) || k(KeyCode::ArrowUp),
            reverse: k(KeyCode::KeyS) || k(KeyCode::ArrowDown),
            left: k(KeyCode::KeyA) || k(KeyCode::ArrowLeft),
            right: k(KeyCode::KeyD) || k(KeyCode::ArrowRight),
            handbrake: k(KeyCode::Space),
        }
    }

    pub fn controls(self) -> Controls {
        let axis = |a: bool, b: bool| a as i32 as f32 - b as i32 as f32;
        Controls {
            throttle: axis(self.throttle, self.reverse),
            brake: 0.0,
            // Steer > 0 turns left.
            steer: axis(self.left, self.right),
            handbrake: self.handbrake,
        }
    }
}

/// Chase camera state.
#[derive(Default)]
struct Chase {
    target: Option<Vec3>,
    /// Yaw/pitch we set last frame; anything else came from the mouse.
    set: Option<(f32, f32)>,
    idle: f32,
    /// motion14: smoothed speed FOV (degrees).
    fov: Option<f32>,
    /// drive34: smoothed behind-the-car yaw (deg), user orbit offset relative to it (deg), decaying
    /// sum of recent user camera input (deg; mouse jitter stays below the orbit threshold).
    yaw34: Option<f32>,
    off_yaw34: f32,
    off_pitch34: f32,
    acc34: f32,
    pitch34: Option<f32>,
    /// cars53: hand-over from the enter orbit camera (keep the user's yaw / pitch as the orbit offset,
    /// ease look-at point + distance) instead of snapping behind the car.
    from_orbit53: bool,
    dist53: Option<f32>,
    dist143: Option<f32>, // bugs143 ENTERCAM143
}

/// cars53 (U6): STILWATER_FSPAWN53=1 = old F (spawn a car beside the player when none is in reach).
pub fn fspawn53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FSPAWN53").is_ok_and(|v| v.trim() == "1"))
}
/// cars53 (U7): free-look orbit camera for the whole enter clip (and the car-jack pull), smooth hand-over
/// to the chase camera. STILWATER_ENTERCAM53=0 = old (chase cam snapped behind the car at the seated frame,
/// camera frozen in place during the jack pull). DEFAULT ON since qa53 GREEN 16:47Z.
pub fn entercam53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_ENTERCAM53").is_ok_and(|v| v.trim() == "0"))
}
/// cars53 QA: STILWATER_FKEY53_QA="t1,t2,.." = the user's F (request_toggle_user53) at those seconds of
/// active-player time (verifies F never spawns a car / enters the nearest one).
/// car130 QA (#170 #163 #160 look sheets only): STILWATER_CAR130_QA="name,name,..." = SR1 car types loaded (with textures) by the
/// drive thread and shown one after another 8 m ahead of the player: pose A (broadside) for 2 s, pose B (front 3/4, 35 deg) for 2 s, from STILWATER_CAR130_T0 s (default 12) of active play. The car shown before is moved 60 m behind.
fn qa130_names() -> Vec<String> {
    std::env::var("STILWATER_CAR130_QA").map(|v| v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()).unwrap_or_default()
}
thread_local! {
    static QA130: std::cell::RefCell<(f32, i64, HashMap<String, VehicleId>)> = std::cell::RefCell::new((0.0, -1, HashMap::new()));
}
fn qa130(d: &mut Drive, dt: f32, player: &mut Player) {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    let names = NAMES.get_or_init(qa130_names);
    if names.is_empty() || !player.active { return; }
    let t0 = std::env::var("STILWATER_CAR130_T0").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(12.0);
    QA130.with(|q| {
        let mut q = q.borrow_mut();
        q.0 += dt;
        if q.0 < t0 { return; }
        let slot = ((q.0 - t0) / 2.0) as i64;
        if slot == q.1 { return; }
        q.1 = slot;
        let poses131: Vec<f32> = std::env::var("STILWATER_CAR131_POSES").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect()).filter(|v: &Vec<f32>| !v.is_empty()).unwrap_or_else(|| vec![90.0, 35.0]); /* car131c QA: yaw list (deg) */
        let np = poses131.len() as i64;
        let (k, pose) = ((slot / np) as usize, slot % np);
        let feet = player.position();
        let f = player.facing();
        let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        for (n, id) in q.2.iter() {
            if names.get(k) != Some(n) { player.physics_mut().place_vehicle(*id, feet - fwd * 60.0 + Vec3::Y * 0.5, 0.0); }
        }
        let Some(name) = names.get(k) else { return };
        let dist131 = std::env::var("STILWATER_CAR131_DIST").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(8.0); /* car131c QA */
        let spot = feet + fwd * dist131 + right * 1.5; /* broadside in front of the camera */
        let g = player.physics().raycast_static(spot + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map_or(spot, |h| h.point);
        let yaw = fwd.x.atan2(fwd.z) + poses131[pose as usize].to_radians(); // car131c: pose list (default 90, 35 = old)
        if let Some(id) = q.2.get(name).copied() {
            player.physics_mut().place_vehicle(id, g + Vec3::Y * 0.3, yaw);
        } else if let Some(i) = d.spawn(player.physics_mut(), name, g, yaw) {
            q.2.insert(name.clone(), d.cars[i].id);
        } else {
            log::info!("car130 qa: {name} not loaded");
            return;
        }
        log::info!("car130 qa: showing {name} pose {pose} at {g:.1?} t {:.1}", q.0);
    });
}

fn fkey53_qa(d: &mut Drive, dt: f32, active: bool) {
    static AT: std::sync::OnceLock<Vec<f32>> = std::sync::OnceLock::new();
    static T: std::sync::Mutex<(f32, usize)> = std::sync::Mutex::new((0.0, 0));
    let at = AT.get_or_init(|| std::env::var("STILWATER_FKEY53_QA").map(|v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default());
    if at.is_empty() || !active { return; }
    let Ok(mut g) = T.lock() else { return };
    g.0 += dt;
    if let Some(&t) = at.get(g.1) && g.0 >= t {
        g.1 += 1;
        log::info!("cars53 QA: user F #{} at t {:.2} (driving {}, seq {})", g.1, g.0, d.driving.is_some(), d.seq.is_some());
        d.request_toggle_user53();
    }
}
/// cars53 QA: STILWATER_ENTERCAM53_QA_SPIN=<deg/s> turns the camera yaw (like the mouse) while the orbit runs.
fn entercam53_spin() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_ENTERCAM53_QA_SPIN").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0))
}
/// cars53: orbit distance during get-in / get-out (old value 4.2 m).
/// bugs143 ENTERCAM143 (#226): fix144b DEFAULT ON (LOOKED out/s144/fix144b/c2.jpg job world12 15051: old = rear window fills the view
/// ~2 s while getting in, new = pulled back to the chase view at once). STILWATER_ENTERCAM143=0 = old (orbit at the body until the clip ends).
fn entercam143_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTERCAM143").map_or(true, |v| v.trim() != "0")) // fix144b: default ON
}
const ORBIT53_DIST: f32 = 4.2;
/// fix171 ENTERCAM171 (#226, retail VERIFIED recomp): SR1 keeps the on-foot follow camera (mode 6: pivot 1.65 m over the feet, orbit
/// 4.049 m) on the player while he walks to the car and opens the door; at the start of the climb-in clip (human vehicle state 13
/// sub_8257C400 -> sub_82581DF0) the target becomes the vehicle (mode 7) with a 1.0 s quadratic ease-in/out blend (sub_8210F648 / 8210E598).
/// STILWATER_ENTERCAM171=0 = c170_1 (orbit pivot 1.1 m / 4.2 m during approach, 1.6 s smoothstep).
fn entercam171_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTERCAM171").map_or(true, |v| v.trim() != "0"))
}
/// play172 EXITCAM172 (#226 exit camera, retail VERIFIED recomp): every exit path of the human vehicle state machines
/// (sub_8257DC40 / sub_8257C400) starts the exit action (sub_82444F88) and at once calls sub_82575A08 = camera target -> the HUMAN,
/// mode 4 (ptr [0x827D9898] = the mode-6 on-foot entry: pivot 1.65 m, pair (4.0, 0.63) = orbit 4.049 m) or mode 5 (same numbers),
/// through sub_8210F648 = 1.0 s blend, ease 2t^2 / 1-2(1-t)^2 (sub_8210E598). So the camera leaves the chase view from the FIRST
/// exit frame and is the on-foot follow cam on the body after 1.0 s (no hand-over jump when the clip ends).
/// STILWATER_EXITCAM172=0 = c171_1 (orbit pivot 1.1 m / 4.2 m eased at 8/s from the chase view, follow cam takes over at the end).
fn exitcam172_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXITCAM172").map_or(true, |v| v.trim() != "0"))
}

/// drive34: STILWATER_CARCAM34=0 = old chase camera (any mouse twitch froze the camera for 3 s while
/// the car drove away; the yaw swing-back was the only follow).
/// play120 CAMH120 (#85): chase camera Follow_Height above the look-at point (see chase_camera). =0 old.
fn camh120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAMH120").map_or(true, |v| v.trim() != "0"))
}
/// drive147 CAMR147 (#263 USER s146 'drive cam still too low'): retail SR1 vehicle chase camera = generic camera mode 7 (VERIFIED in the
/// recomp: sub_8210EC20 picks mode [0x827D9320] = 7 for a vehicle target, sub_82533E20 / sub_82345C40 toggle 7 / 8; mode table 0x827D9ED8
/// entry 7 (static init sub_8275C660) look-at (0, 1.3, 0) [0x827AC078], pitch limits -10 / +20 deg, fov 60; distance pair 0x827D92B8 =
/// (8.0, 1.5) -> sub_8210DB58: default pitch atan(1.5 / 8) = 10.6 deg down, radius 8.14 m; mode 8 = (6.0, 1.2)). The camera code
/// (sub_8210xxxx) reads no vehicles.xtbl Follow_Distance / Follow_Height (parsed at vehicle info +680 / +684 by sub_8256BDF8) - GUESSED:
/// a per-vehicle value only wins when larger (big trucks, boats). Was sports05 7 m / 1 m over a 1.1 m look-at = -8.1 deg, 2.1 m up.
/// STILWATER_CAMR147=0 = old.
pub(crate) fn camr147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAMR147").map_or(true, |v| v.trim() != "0"))
}
/// drive147 CAMR147: the vehicle camera record with the retail mode-7 floor (see camr147_on).
fn cam147(mut c: sr_vehicle::VehicleCameraParams) -> sr_vehicle::VehicleCameraParams {
    if camr147_on() {
        c.lookat[1] = c.lookat[1].max(1.3);
        c.follow_distance = c.follow_distance.max(8.0);
        c.follow_height = c.follow_height.max(1.5);
    }
    c
}
/// drive147 FOVSPD147 (#266): retail speed FOV, VERIFIED sub_8210C3F8 (called by sub_8210F078 for a vehicle camera target):
/// t = min(|velocity| * 0.0223694 [0x82089A7C] (= 1 / 44.704 m/s = 100 mph), 1); fov = s * base + t^2 * (90 [0x827D9330] - s * base),
/// s = vehicle info +928 (camera_fov_scale), base = the mode fov (60); no look-back / free-look case in that function.
/// Was: t = forward speed / the car's Maximum_Speed and 90 * s. STILWATER_FOVSPD147=0 = old.
fn fovspd147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOVSPD147").map_or(true, |v| v.trim() != "0"))
}
fn carcam34_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARCAM34").map_or(true, |v| v.trim() != "0"))
}
/// drive34: the camera's behind-yaw follows the car heading at this rate (1/s; lag ~ yaw rate / 6:
/// ~8 deg in a 50 deg/s corner). GUESSED (retail follow consumer not recovered).
const CARCAM34_YAW_RATE: f32 = 6.0;
/// drive34: look-at point follow rate (1/s; ~1 m extra distance at 20 m/s). GUESSED.
const CARCAM34_TARGET_RATE: f32 = 20.0;
/// drive34: recent user camera input (deg, decaying with CARCAM34_ACC_TAU) that counts as a deliberate
/// orbit and starts the retail ASVCT hold. GUESSED.
const CARCAM34_ORBIT_DEG: f32 = 2.0;
const CARCAM34_ACC_TAU: f32 = 0.25;
/// play150: STILWATER_CAMHOLD150=0 = old (chase camera hold counted from when the input SUM had decayed, not from the last input).
fn camhold150_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAMHOLD150").map_or(true, |v| v.trim() != "0"))
}

/// motion14: retail `vehicle_camera_fov_at_max_speed` [0x827D9330] = 90 deg (VERIFIED value). GUESSED use:
/// linear in forward speed / the car's Maximum_Speed from the 60 deg gameplay FOV, eased with SPEED_FOV_TAU.
const VEHICLE_FOV_AT_MAX_SPEED: f32 = 90.0;
const SPEED_FOV_TAU: f32 = 0.6;
/// motion14: retail camera_free.xtbl hill tracking aggressiveness 0.95 (VERIFIED value): the chase pitch
/// follows the car's slope (GUESSED: 0.95 of the nose pitch, wheels on the ground only).
const HILL_TRACKING: f32 = 0.95;

pub struct Drive {
    rx: Option<Receiver<(String, CarData)>>,
    catalog: HashMap<String, CarData>,
    models: HashMap<String, CarModels>,
    cars: Vec<DriveCar>,
    /// Index into `cars` of the car being driven.
    driving: Option<usize>,
    toggle: bool,
    chase: Chase,
    speed_log: f32,
    stuck34: f32, // drive34: throttle held but not moving (s)
    /// mission50: the player rides this car as a passenger / gunner (lc09 turret ride): the mission drives it,
    /// the player's keys do not. Set each frame by mission/vehicles33.rs.
    pub passenger50: bool,
    /// veh55 QA: the car spawn_beside put down last.
    spawned55: Option<VehicleId>,
    /// veh55 diag: last body world feet + yaw (deg).
    diag55: Option<(Vec3, f32)>,
    /// mission51b: retail vehicle_set_explosion_damage_multiplier per car (missing = 1.0).
    pub expl_mult51: std::collections::HashMap<VehicleId, f32>,
    /// Smoothed steering input.
    steer: f32,
    /// drive35: analog pad steer (-1..1, > 0 = left) set by app_pad each frame, None = no pad.
    pub pad_steer35: Option<f32>,
    /// drive127 QA (#122): STILWATER_VEHSPD127_QA waypoint driver + speed log (vehspd127.rs).
    pub qa127: Option<crate::vehspd127::Qa127>,
    /// drive53: last frame's steer (KEYSTEER53 press-rate limit).
    steer_prev53: f32,
    /// Parked demo cars waiting for their data to load.
    parked: Vec<(String, Mat4)>,
    // vehdamage
    damage_rx: Option<Receiver<DamageCatalog>>,
    damage_catalog: Option<DamageCatalog>,
    /// Car explosions to resolve in the next damage pass (chain reactions).
    pending_explosions: Vec<Vec3>,
    /// crowd22: ambient parked cars (parked.rs) the player has not entered yet (may be despawned).
    ambient: Vec<VehicleId>,
    /// crowd22: car types whose GPU models live in TrafficRuntime (drawn by `instances_borrowed`, never uploaded here).
    borrowed: HashSet<String>,
    /// veh27: running enter / exit sequence, seated clip clock, seat side while driving.
    seq: Option<crate::veh_enter::Seq>,
    seat_t: f32,
    seat_side: f32,
    seq_cam: Option<Vec3>,
    /// bugs143 ENTERCAM143 (#226): chase look-at point + distance the enter camera moves towards, blend 0..1.
    cam143: Option<(Vec3, f32, f32)>,
    enter_t143: f32,
    exit172: Option<(Vec3, f32, f32)>, // play172 EXITCAM172: (start look-at, start distance, seconds since the exit started)
    cam_locked: bool,
    /// cars53: the pending toggle came from the user's F / pad Y (no car spawn when nothing is in reach).
    user53: bool,
}

impl Drive {
    /// Starts loading car data. `demo`: the demo cars of `entities.rs` will
    /// be taken over.
    pub fn new(packs_dir: Option<PathBuf>, demo: bool) -> Self {
        let (dtx, drx) = channel(); // vehdamage
        let have_packs = packs_dir.is_some();
        let rx = packs_dir.map(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("drive".into())
                .spawn(move || {
                    let packs = match PackSet::open_dir(&dir) {
                        Ok(p) => Arc::new(p),
                        Err(e) => {
                            log::error!("drive: cannot open {}: {e}", dir.display());
                            return;
                        }
                    };
                    let tables = sr_tables::TableSet::from_packset(packs.clone());
                    // vehdamage: hit points (vehicles.xtbl) and the car explosion (explosions.xtbl).
                    match (packs.read("vehicles.xtbl"), packs.read("explosions.xtbl")) {
                        (Ok(v), Ok(e)) => {
                            let g = packs.read("vehicle_groups.xtbl").ok();
                            match DamageCatalog::from_xtbl_bytes(&v, g.as_deref(), &e) {
                                Ok(c) => {
                                    log::info!("vehdamage: {} vehicles, {} explosions", c.vehicles.len(), c.explosions.len());
                                    dtx.send(c).ok();
                                }
                                Err(e) => log::warn!("vehdamage: tables: {e}"),
                            }
                        }
                        _ => log::warn!("vehdamage: vehicles.xtbl / explosions.xtbl not found"),
                    }
                    drop(dtx);
                    let mut wanted: Vec<(&str, bool)> = Vec::new();
                    if demo {
                        wanted.extend(entities::DEMO_CARS.iter().map(|n| (*n, false)));
                    }
                    wanted.push((SPAWN_CAR, true));
                    if let Some(n) = crate::vehspd127::qa_name() { wanted.push((Box::leak(n.into_boxed_str()), true)); } // drive127 QA
                    for n in qa130_names() { wanted.push((Box::leak(n.into_boxed_str()), true)); } // car130 QA
                    for (name, textures) in wanted {
                        match load_car_data(&packs, &tables, name, textures) {
                            Ok(d) => {
                                if tx.send((name.to_string(), d)).is_err() {
                                    return;
                                }
                            }
                            Err(e) => log::warn!("drive: {name}: {e:#}"),
                        }
                    }
                })
                .ok();
            rx
        });
        let mut d = Self::with(rx);
        d.damage_rx = have_packs.then_some(drx);
        d
    }

    fn with(rx: Option<Receiver<(String, CarData)>>) -> Self {
        Self {
            rx,
            catalog: HashMap::new(),
            models: HashMap::new(),
            cars: Vec::new(),
            driving: None,
            toggle: false,
            chase: Chase::default(),
            speed_log: 0.0,
            stuck34: 0.0,
            passenger50: false, // mission50
            spawned55: None, // veh55
            diag55: None, // veh55
            expl_mult51: Default::default(), // mission51b
            steer: 0.0,
            pad_steer35: None, // drive35
            qa127: None, // drive127
            steer_prev53: 0.0, // drive53
            parked: Vec::new(),
            damage_rx: None,
            damage_catalog: None,
            pending_explosions: Vec::new(),
            ambient: Vec::new(), // crowd22
            borrowed: HashSet::new(), // crowd22
            seq: None, // veh27
            seat_t: 0.0,
            seat_side: 1.0,
            seq_cam: None,
            cam143: None,
            enter_t143: 0.0,
            exit172: None, // play172
            cam_locked: false,
            user53: false, // cars53
        }
    }

    /// F pressed in walk mode: get in or out on the next frame.
    pub fn request_toggle(&mut self) {
        self.toggle = true;
        self.user53 = false; // cars53: scripts / QA harnesses keep the old spawn-when-none-near
    }

    /// cars53: distance (m, outside the chassis box) of the nearest car within `radius`.
    pub(crate) fn near_dist53(&self, physics: &PhysicsWorld, p: Vec3, radius: f32) -> Option<f32> {
        let i = self.nearest(physics, p, radius)?;
        let v = physics.vehicle(self.cars[i].id)?;
        let local = v.sim.rotation.inverse() * (p - (v.sim.position + v.sim.rotation * v.chassis.center));
        let out = (local.abs() - v.chassis.half).max(Vec3::ZERO);
        Some(Vec3::new(out.x, 0.0, out.z).length())
    }

    /// cars53 (U6): the user's F / pad Y: get in / out of the nearest car only, never spawn one.
    pub fn request_toggle_user53(&mut self) {
        self.toggle = true;
        self.user53 = !fspawn53_on();
    }

    #[allow(dead_code)]
    pub fn driving(&self) -> bool {
        self.driving.is_some()
    }

    fn receive(&mut self) {
        // vehdamage
        if let Some(drx) = &self.damage_rx {
            match drx.try_recv() {
                Ok(c) => {
                    self.damage_catalog = Some(c);
                    self.damage_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.damage_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some(rx) = &self.rx else { return };
        loop {
            match rx.try_recv() {
                Ok((name, d)) => {
                    log::info!("drive: {name} ready ({} wheels, mass {:.0} kg)", d.car.wheels.len(), d.params.mass);
                    self.catalog.insert(name, d);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    break;
                }
            }
        }
    }

    /// Put a car of type `name` into the physics world at `pos` (ground found
    /// below), facing `yaw` (0 = +Z).
    fn spawn(&mut self, physics: &mut PhysicsWorld, name: &str, pos: Vec3, yaw: f32) -> Option<usize> {
        let d = self.catalog.get(name)?;
        let id = physics.spawn_vehicle(&d.car, &d.params, pos, yaw);
        if crate::veh_enter::enter55_on() {
            // veh55: settle onto the wheels (handbrake on), sleeps by itself once still (was put to sleep at
            // the spawn height = 0.22-0.26 m above the road, 0/4 wheel contacts)
            physics.set_controls(id, Controls { handbrake: true, ..Default::default() });
        } else if let Some(v) = physics.vehicle_mut(id) {
            v.asleep = true;
        }
        let paint = crate::carvar150::paint(&d.car, self.cars.len() as u64).unwrap_or(PAINT[self.cars.len() % PAINT.len()]); // rend150 CARVAR150
        self.cars.push(DriveCar { id, name: name.to_string(), paint, damage: None, hit_speed: 0.0, imp36: None, hit_prev36: 0.0, hit_n36: Vec3::ZERO, hit_att133: false, emit: 0.0, wreck_t: 0.0, doors_open: [0.0; 4], vis: None, vis_hits: Vec::new() });
        log::info!("drive: {name} placed at {pos:?}");
        Some(self.cars.len() - 1)
    }

    /// Turn the parked demo cars into vehicles (once their data is here).
    fn adopt_parked(&mut self, physics: &mut PhysicsWorld) {
        let parked = std::mem::take(&mut self.parked);
        for (name, t) in parked {
            if !self.catalog.contains_key(&name) {
                if self.rx.is_some() {
                    self.parked.push((name, t));
                } else {
                    log::warn!("drive: no data for parked {name}; dropped");
                }
                continue;
            }
            let (_, rot, pos) = t.to_scale_rotation_translation();
            let f = rot * Vec3::Z;
            self.spawn(physics, &name, pos, f.x.atan2(f.z));
        }
    }

    /// The car nearest to `p` whose body is within [`ENTER_RADIUS`].
    fn nearest(&self, physics: &PhysicsWorld, p: Vec3, radius: f32) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        for (i, c) in self.cars.iter().enumerate() {
            let Some(v) = physics.vehicle(c.id) else { continue };
            let s = &v.sim;
            let local = s.rotation.inverse() * (p - (s.position + s.rotation * v.chassis.center));
            let out = (local.abs() - v.chassis.half).max(Vec3::ZERO);
            let d = Vec3::new(out.x, 0.0, out.z).length();
            if d <= radius && local.y.abs() < v.chassis.half.y + 2.5 && best.is_none_or(|(b, _)| d < b) {
                best = Some((d, i));
            }
        }
        best.map(|(_, i)| i)
    }

    /// A free spot beside the player for a new car: open towards it at chest
    /// height and ground about at the player's feet.
    pub(crate) fn spawn_spot(physics: &PhysicsWorld, feet: Vec3, facing: f32) -> Option<(Vec3, f32)> {
        let fwd = Vec3::new(-facing.sin(), 0.0, -facing.cos());
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        let chest = feet + Vec3::Y * 1.2;
        for off in [right * 4.0, -right * 4.0, fwd * 6.0, -fwd * 6.0, right * 7.0, -right * 7.0, fwd * 9.0, -fwd * 9.0, right * 10.0, -right * 10.0] { // drive34: + 4 farther spots
            let dist = off.length();
            let dir = off / dist;
            if physics.raycast(chest, dir, dist + 2.5).is_some() {
                continue;
            }
            let spot = feet + off;
            let Some(g) = physics.raycast_static(spot + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0) else { continue };
            if (g.point.y - feet.y).abs() > 1.0 || g.normal.y < 0.9 {
                continue;
            }
            // drive34: the whole car must fit (the one chest ray let a car land inside a wall / building
            // corner beside the spot: frozen, 0 contacts). Box 1.9 x 1.0 x 4.6 m from 0.45 m up (curbs pass).
            if sr_vehicle::sim::drive34_on() && physics.car_box_blocked(g.point, fwd.x.atan2(fwd.z), Vec3::new(0.0, 0.95, 0.0), Vec3::new(0.95, 0.5, 2.3)) {
                log::info!("drive34 spawn spot {:?} blocked (car would be inside something)", g.point);
                continue;
            }
            // Parked along the player's view, nose forward.
            return Some((g.point, fwd.x.atan2(fwd.z)));
        }
        None
    }

    /// phys132 QA (#165, ROUTE=exp132): id+1 of the QA145 car spawned parked (STILWATER_QA145_PARK=1); QA_KILL132 = destroy it now.
    /// Get into the nearest car within `radius` m (spawning one when none is near).
    /// aim126 QA (#145, ROUTE=crate145): spawn the default car at `spot` (dropped on the ground below) heading `yaw` and get in.
    pub fn qa_spawn_enter145(&mut self, player: &mut Player, spot: Vec3, yaw: f32) -> bool {
        let g = player.physics().raycast_static(spot + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(spot, |h| h.point);
        let Some(i) = self.spawn(player.physics_mut(), SPAWN_CAR, g, yaw) else { log::info!("aim126 qa145: spawn failed (catalog {})", self.catalog.contains_key(SPAWN_CAR)); return false };
        let ok = !std::env::var("STILWATER_QA145_PARK").is_ok_and(|v| v.trim() == "1") && self.enter_idx(player, i);
        if !ok { QA_PARK132.store(self.cars[i].id.0 + 1, std::sync::atomic::Ordering::Relaxed); } // phys132 QA: the parked car exp132 destroys (QA145_PARK=1 = spawn only)
        log::info!("aim126 qa145: car spawned at {g:.1?} yaw {yaw:.2}, entered {ok}");
        ok
    }

    /// crash132 QA (#174, ROUTE=crash132): a parked (not entered) car at `at` heading `yaw` (STILWATER_CRASH132_CAR, default SPAWN_CAR).
    pub fn qa_spawn_parked132(&mut self, physics: &mut PhysicsWorld, at: Vec3, yaw: f32) -> bool {
        let n = std::env::var("STILWATER_CRASH132_CAR").unwrap_or_else(|_| SPAWN_CAR.to_string());
        self.spawn(physics, n.trim(), at, yaw).is_some()
    }

    pub fn enter(&mut self, player: &mut Player, radius: f32) -> bool {
        let Some(idx) = self.pick_car(player, radius) else { return false }; // veh27: split out
        self.enter_idx(player, idx)
    }

    /// The car to get into: the nearest within `radius` m, else a spawned one beside the player.
    fn pick_car(&mut self, player: &mut Player, radius: f32) -> Option<usize> {
        let p = player.position();
        match self.nearest(player.physics(), p, radius) {
            Some(i) => Some(i),
            None if self.user53 => { // cars53: F never spawns a car
                log::info!("cars53: F - no vehicle in reach ({radius:.1} m), nothing to enter");
                None
            }
            None => {
                if !self.catalog.contains_key(SPAWN_CAR) {
                    log::info!("drive: no car near and {SPAWN_CAR} is not loaded yet");
                    return None;
                }
                let Some((spot, yaw)) = Self::spawn_spot(player.physics(), p, player.facing()) else {
                    log::info!("drive: no car near and no free spot to put one");
                    return None;
                };
                /* fix154 QA only: STILWATER_BOT_CAR132=<loaded car type> replaces the F spawn car (#154 4-door bot check) */
                let q132 = std::env::var("STILWATER_BOT_CAR132").ok().map(|v| v.trim().to_string()).filter(|v| self.catalog.contains_key(v));
                if let Some(q) = &q132 { log::info!("fix154 qa: F spawn car {q}"); }
                self.spawn(player.physics_mut(), q132.as_deref().unwrap_or(SPAWN_CAR), spot, yaw)
            }
        }
    }

    /// veh27: start the animated enter sequence (false: not possible, use the instant path).
    fn enter_animated(&mut self, player: &mut Player, radius: f32) -> bool {
        if !crate::veh_enter::on() {
            return self.enter(player, radius);
        }
        let Some(idx) = self.pick_car(player, radius) else { return false };
        let c = &self.cars[idx];
        if c.wrecked() {
            log::info!("drive: {} is wrecked", c.name);
            return false;
        }
        let started = (|| {
            let d = self.catalog.get(&c.name)?;
            let physics = player.physics();
            let v = physics.vehicle(c.id)?;
            let (pos, rot) = (v.sim.position, v.sim.rotation);
            let f = rot * Vec3::Z;
            let car_yaw = f.x.atan2(f.z);
            let pl = rot.inverse() * (player.position() - pos);
            let yaw_local = player.facing() + std::f32::consts::PI - car_yaw;
            // Driver door unless something solid stands where the player would get in.
            let blocked = |side: f32| {
                let s = crate::veh_enter::seat(&d.car, side);
                let from = pos + rot * (s.seat + Vec3::Y * 0.4);
                let out = rot * Vec3::new(side, 0.0, 0.0);
                physics.raycast_static(from, out, 1.9).is_some()
            };
            let side = if blocked(1.0) && !blocked(-1.0) { -1.0 } else { 1.0 };
            // car32: the nearest front door (passenger side = get in and slide over, retail
            // "vehicle passenger to driver"; the old path walked round the car or teleported to the door).
            let side = if crate::veh_enter::car32_on() && side > 0.0 && pl.x < 0.0 && !blocked(-1.0) { -1.0 } else { side };
            // act178: the player's ride in Drug Trafficking: he gets in as the front passenger, the dealer keeps the wheel
            if crate::traffick178::ride(c.id.0) && let Some(s) = crate::veh_enter::seat_named128(&d.car, "front_passenger", -1.0) {
                return crate::veh_enter::Seq::enter_with128(idx, &d.car, pl, yaw_local, -1.0, c.doors_open[1], player.horizontal_speed(), Some(s));
            }
            let si = if side > 0.0 { 0 } else { 1 };
            crate::veh_enter::Seq::enter(idx, &d.car, pl, yaw_local, side, c.doors_open[si], crate::veh_enter::qa_speed().unwrap_or(player.horizontal_speed())) // car32: + approach speed
        })();
        let Some(seq) = started else {
            return self.enter_idx(player, idx);
        };
        let cid = c.id;
        self.ambient.retain(|&a| a != cid); // crowd22: the player's car now
        player.physics_mut().set_controls(cid, Controls { handbrake: true, ..Default::default() });
        player.set_in_vehicle(true);
        self.seq = Some(seq);
        self.seq_cam = None;
        if diag55() { let p = player.position(); log::info!("veh55 diag: enter start player ({:.2},{:.2},{:.2}) facing {:.1}", p.x, p.y, p.z, player.facing().to_degrees()); self.diag55 = Some((p, (player.facing() + std::f32::consts::PI).to_degrees())); }
        true
    }

    // drive38: see exit_animated (overturned climb-out clip).
    /// veh27: start the animated exit (false: use the instant exit).
    fn exit_animated(&mut self, player: &mut Player) -> bool {
        if !crate::veh_enter::on() {
            return false;
        }
        let Some(idx) = self.driving else { return false };
        let c = &self.cars[idx];
        let Some(d) = self.catalog.get(&c.name) else { return false };
        let physics = player.physics();
        let Some(v) = physics.vehicle(c.id) else { return false };
        let (pos, rot) = (v.sim.position, v.sim.rotation);
        let vel = v.sim.velocity;
        // car32: moving exits (fast step-out / dive) instead of the old instant teleport.
        let kind = crate::veh_enter::exit_kind(rot.inverse() * vel);
        // drive36: overturned car (roof / side) -> the instant side exit onto the ground (the retail
        // overturned climb-out clip gml1_dr_clm_ovr is not wired yet).
        if sr_physics::vehicle::flip36_on() && (rot * Vec3::Y).y < 0.3 {
            // drive38: on its roof -> retail 'vehicle exit overturned' gml1_dr_clm_ovr (crawl out of the driver window).
            // On its side: still the instant exit. STILWATER_OVR38=0 = old (instant exit always).
            if ovr38_on() && (rot * Vec3::Y).y < -0.5 && vel.length() < 2.0 {
                let s = crate::veh_enter::seat(&d.car, 1.0);
                let seat_w = pos + rot * s.seat;
                let out = (rot * Vec3::X).with_y(0.0).normalize_or_zero();
                if out != Vec3::ZERO {
                    let frame = Quat::from_rotation_y(out.x.atan2(out.z)); // drive39: the clip crawls along its +Z (motion 0 -> 1.36 m) -> +Z = out of the window (was +X: ended at the rear bumper)
                    let ground = physics.raycast_static(seat_w + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0).map_or(seat_w.y, |g| g.point.y);
                    let w = Vec3::new(seat_w.x, ground, seat_w.z);
                    if let Some(seq) = crate::veh_enter::Seq::exit_overturned(idx, &d.car, w, frame) {
                        let id = c.id;
                        self.driving = None;
                        player.physics_mut().set_controls(id, Controls { handbrake: true, ..Default::default() });
                        self.seq = Some(seq);
                        self.seq_cam = None;
                        return true;
                    }
                }
            }
            return false;
        }
        if !crate::veh_enter::car32_on() && vel.length() > 4.0 {
            return false; // veh27: faster = old instant exit
        }
        let clear = |side: f32| {
            let s = crate::veh_enter::seat(&d.car, side);
            let from = pos + rot * (s.seat + Vec3::Y * 0.4);
            let out = rot * Vec3::new(side, 0.0, 0.0);
            physics.raycast_static(from, out, 1.9).is_none()
        };
        let side = if clear(1.0) { 1.0 } else if clear(-1.0) { -1.0 } else { return false };
        let side = if crate::traffick178::ride(c.id.0) && clear(-1.0) { -1.0 } else { side }; // act178: out of the passenger door
        let Some(seq) = crate::veh_enter::Seq::exit(idx, &d.car, side, kind, (rot, pos), vel) else { return false };
        let id = c.id;
        self.driving = None;
        // car32: a car left while moving rolls on (no handbrake).
        let hb = kind == crate::veh_enter::ExitKind::Normal;
        player.physics_mut().set_controls(id, Controls { handbrake: hb, ..Default::default() });
        self.seq = Some(seq);
        self.seq_cam = None;
        true
    }

    /// veh27: one frame of the enter / exit sequence, the seated body, door closing.
    fn step_seq(&mut self, dt: f32, player: &mut Player, camera: &mut FlyCamera) {
        // Open doors of cars nobody is getting in / out of swing shut once the car moves.
        let active = self.seq.as_ref().map(|s| s.car);
        for (i, c) in self.cars.iter_mut().enumerate() {
            if Some(i) == active || c.doors_open == [0.0; 4] {
                continue;
            }
            let moving = player.physics().vehicle(c.id).is_some_and(|v| v.sim.velocity.length() > 1.5);
            if moving {
                for d in &mut c.doors_open {
                    *d = (*d - 2.5 * dt).max(0.0);
                }
            }
        }
        if let Some(seq) = self.seq.as_mut() {
            let idx = seq.car;
            let (Some(c), Some(_)) = (self.cars.get(idx), self.cars.get(idx).and_then(|c| self.catalog.get(&c.name))) else {
                self.seq = None;
                player.set_vehicle_body(None);
                player.set_in_vehicle(false);
                return;
            };
            let Some(v) = player.physics().vehicle(c.id) else {
                self.seq = None;
                player.set_vehicle_body(None);
                player.set_in_vehicle(false);
                return;
            };
            let (pos, rot) = (v.sim.position, v.sim.rotation);
            let car_m = Mat4::from_rotation_translation(rot, pos);
            let from188 = if crate::veh_enter::eject188_on() { seq.bail_at188() } else { None }; // eject188
            let mut fr = seq.step(dt);
            // eject188: the dive / fast step-out body is moved by the clip and the car's speed, not by the physics: stop it at walls.
            if let Some(from) = from188.filter(|_| fr.world) {
                let to = fr.body.w_axis.truncate();
                let ph = player.physics();
                let at = crate::veh_enter::sweep188(from, to, &|o, d, m| ph.raycast_walls152(o, d, m).map(|h| (h.distance, h.normal)));
                if at != to {
                    log::info!("eject188: wall stops the body leaving the car: {to:.2?} -> {at:.2?}");
                    seq.push188(at - to);
                    fr.body.w_axis = at.extend(1.0);
                }
            }
            let si = if seq.seat.side > 0.0 { 0 } else { 1 };
            let exit = seq.exit;
            let seq_phase143 = seq.phase; // bugs143
            if let Some(f) = fr.door {
                self.cars[idx].doors_open[si] = f;
            }
            let mut world = if fr.world { fr.body } else { car_m * fr.body }; // car32: moving exits are world-space
            // veh55: feet on the real ground (curb) near the door, faded over getin / getout
            if crate::veh_enter::enter55_on() && !fr.world {
                let w55 = seq.ground_weight55();
                if w55 > 0.0 {
                    let feet = world.transform_point3(Vec3::ZERO);
                    let base = car_m.transform_point3(Vec3::new(fr.body.w_axis.x, seq.seat.ground_y, fr.body.w_axis.z));
                    if let Some(g) = player.physics().raycast_static(base + Vec3::Y * 1.0, Vec3::NEG_Y, 2.0) {
                        let dy = g.point.y - base.y;
                        if dy.abs() < 0.4 {
                            world = Mat4::from_translation(Vec3::Y * dy * w55) * world;
                        }
                    }
                    let _ = feet;
                }
            }
            if fr.seated && !exit && self.driving.is_none() {
                self.driving = Some(idx);
                self.seat_side = 1.0;
                self.seat_t = 0.0;
                if let Some(v) = player.physics_mut().vehicle_mut(self.cars[idx].id) {
                    v.asleep = false;
                }
                self.chase = Chase::default();
                self.chase.from_orbit53 = entercam53_on(); // cars53
                self.speed_log = 0.0;
                log::info!("drive: entered {} (W/S throttle/reverse, A/D steer, Space handbrake, F get out)", self.cars[idx].name);
            }
            if fr.done && exit {
                let (end, yaw_l) = seq.exit_end();
                let f = rot * Vec3::Z;
                let facing = f.x.atan2(f.z) + yaw_l - std::f32::consts::PI;
                let w = car_m.transform_point3(end);
                let (w, facing) = seq.bail_end().unwrap_or((w, facing)); // car32
                let feet = player.physics().raycast_static(w + Vec3::Y * 1.2, Vec3::NEG_Y, 4.0).map_or(w, |g| g.point + Vec3::Y * 0.05);
                self.seq = None;
                player.set_vehicle_body(None);
                player.place(feet, facing);
                player.set_in_vehicle(false);
                log::info!("drive: got out at {feet:?} (veh27 animated)");
                if diag55() { let wp = world.transform_point3(Vec3::ZERO); log::info!("veh55 diag: exit end body ({:.2},{:.2},{:.2}) -> placed ({:.2},{:.2},{:.2}) jump {:.3} m facing {:.1}", wp.x, wp.y, wp.z, feet.x, feet.y, feet.z, (feet - wp).length(), facing.to_degrees()); self.diag55 = None; }
                return;
            }
            if diag55() { // veh55: per-frame body / door / camera trace (STILWATER_VEH55_DIAG=1)
                let wp = world.transform_point3(Vec3::ZERO);
                let wf = world.transform_vector3(Vec3::Z);
                let lp = car_m.inverse().transform_point3(wp);
                let yaw = wf.x.atan2(wf.z).to_degrees();
                let (dp, dy) = self.diag55.map_or((0.0, 0.0), |(p, y)| ((wp - p).length(), (yaw - y + 540.0).rem_euclid(360.0) - 180.0));
                self.diag55 = Some((wp, yaw));
                let roof144 = player.physics().vehicle(self.cars[idx].id).map_or((0.0, 0.0, 0.0), |v| (v.chassis.center.y + v.chassis.half.y, v.chassis.center.y, v.chassis.half.y)); // fix144b #225 diag
                log::info!("veh55 diag: {:?} t {:.3} {} at {:.3} | local ({:.2},{:.2},{:.2}) yaw {:.1} | step {:.3} m {:+.1} deg | door {:.2} | cam ({:.2},{:.2},{:.2}) yaw {:.1} | dt {:.4} | roof144 {:.2} centre {:.2} half {:.2}",
                    seq.phase, seq.t, fr.anim.name, fr.anim.time, lp.x, lp.y, lp.z, yaw, dp, dy, self.cars[idx].doors_open[si], camera.pos.x, camera.pos.y, camera.pos.z, camera.yaw_deg, dt, roof144.0, roof144.1, roof144.2);
            }
            player.set_vehicle_body(Some((fr.anim, world)));
            if fr.done {
                self.seq = None;
            }
            // Camera: orbit the body while getting in / out (mouse keeps the yaw / pitch).
            if entercam53_on() { // cars53: whole clip (also after the seated frame), smooth start
                // bugs143 ENTERCAM143 (#226 USER s141 'the camera is also wrong'): the orbit stayed 4.2 m behind the BODY for the whole clip =
                // its nose in the car's boot / rear bumper for ~3 s, then a late jump back to the chase distance. Now it moves to the retail
                // chase view (vehicles.xtbl Lookat_Offset / Follow_Distance) from the moment the player climbs in, in one ease (1.6 s, GUESSED).
                self.cam143 = None;
                if !exit && entercam143_on() && let Some(v) = player.physics().vehicle(self.cars[idx].id) {
                    let cam = cam147(v.sim.params.camera); // drive147 CAMR147
                    let f = v.sim.rotation * Vec3::Z;
                    let look = v.sim.position + Quat::from_rotation_y(f.x.atan2(f.z)) * Vec3::from(cam.lookat);
                    let dist = cam.follow_distance.max(1.0) * crate::options::gfx().cam_dist_scale();
                    let dh = if camh120_on() { cam.follow_height.max(0.3) } else { cam.follow_height - cam.lookat[1] };
                    self.enter_t143 = match seq_phase143 { crate::veh_enter::Phase::Approach | crate::veh_enter::Phase::OpenOut => 0.0, _ => self.enter_t143 + dt };
                    let w = if entercam171_on() { // fix171 ENTERCAM171: retail 1.0 s ease-in/out (2t^2 / 1-2(1-t)^2)
                        let x = self.enter_t143.clamp(0.0, 1.0);
                        if x < 0.5 { 2.0 * x * x } else { 1.0 - 2.0 * (1.0 - x) * (1.0 - x) }
                    } else { let x = (self.enter_t143 / 1.6).clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
                    self.cam143 = Some((look, (dist * dist + dh * dh).sqrt(), w));
                }
                if !exit && fr.seated && let Some(t) = self.seq_cam { self.chase.target = Some(t); }
                if !exit || !exitcam172_on() { self.exit172 = None; } else { // play172 EXITCAM172: chase view -> on-foot follow cam on the body, 1.0 s retail ease
                    let e = self.exit172.get_or_insert_with(|| {
                        let d0 = self.chase.target.map_or(4.049, |t| (camera.pos - t).length().clamp(1.0, 30.0));
                        (camera.pos + camera.forward() * d0, d0, 0.0)
                    });
                    let x = (e.2 / 1.0).clamp(0.0, 1.0);
                    let w = if x < 0.5 { 2.0 * x * x } else { 1.0 - 2.0 * (1.0 - x) * (1.0 - x) };
                    e.2 += dt;
                    self.cam143 = Some((e.0, e.1, 1.0 - w)); // orbit_cam53: base = body + 1.65 / 4.049, weight towards the start view
                }
                self.orbit_cam53(player.physics(), world.transform_point3(Vec3::ZERO), dt, camera);
            } else if self.driving.is_none() && !self.cam_locked {
                let want = world.transform_point3(Vec3::ZERO) + Vec3::Y * 1.1;
                let target = match self.seq_cam {
                    Some(t) => t + (want - t) * (1.0 - (-8.0 * dt).exp()),
                    None => want,
                };
                self.seq_cam = Some(target);
                let back = -camera.forward();
                let dist = 4.2;
                let dd = player.physics().raycast_static(target, back, dist).map_or(dist, |h| (h.distance - 0.3).max(0.5));
                camera.pos = target + back * dd;
            }
            return;
        }
        // Seated body while driving.
        if let Some(idx) = self.driving
            && crate::veh_enter::on()
            && crate::veh_enter::seated_on()
        {
            let c = &self.cars[idx];
            let seated = self.catalog.get(&c.name).zip(player.physics().vehicle(c.id)).and_then(|(d, v)| {
                let car_m = Mat4::from_rotation_translation(v.sim.rotation, v.sim.position);
                crate::veh_enter::seated_frame(&d.car, if self.passenger50 && crate::traffick178::active() { -1.0 } else { self.seat_side }, self.seat_t) /* act178: passenger seat */.map(|(a, m)| (a, car_m * m))
            });
            self.seat_t += dt;
            player.set_vehicle_body(seated);
            player.set_steer141(if self.seat_side > 0.0 { self.steer } else { 0.0 }); // play141b STEER141 (#205)
        }
    }

        /// veh27: live checks hold the camera themselves.
    pub fn set_cam_locked(&mut self, on: bool) {
        self.cam_locked = on;
    }

    /// cars53 (U7): free-look orbit round a body getting in / out (mouse / right stick keep turning
    /// camera.yaw_deg / pitch_deg; only the position follows). The first frame starts from where the
    /// camera already is (look-at = camera.pos + forward * ORBIT53_DIST), then eases to the body.
    pub(crate) fn orbit_cam53(&mut self, physics: &PhysicsWorld, body: Vec3, dt: f32, camera: &mut FlyCamera) {
        if self.cam_locked { return; }
        if entercam53_spin() != 0.0 { camera.yaw_deg = (camera.yaw_deg + entercam53_spin() * dt).rem_euclid(360.0); } // cars53 QA
        let mut want = body + Vec3::Y * 1.1;
        let mut dist53 = ORBIT53_DIST;
        let exit172 = self.exit172.is_some(); // play172 EXITCAM172
        if let Some((look, d, w)) = self.cam143.take() {
            if entercam171_on() || exit172 { want = body + Vec3::Y * 1.65; dist53 = 4.049; } // fix171 ENTERCAM171: on-foot follow cam (retail mode 6) held until the climb-in // play172: exit = same follow cam target
            want = want.lerp(look, w); dist53 += (d - dist53) * w; if !exit172 { self.chase.dist143 = Some(dist53); }
        } // bugs143 ENTERCAM143
        let first171 = if entercam171_on() { dist53 } else { ORBIT53_DIST }; // fix171: first frame starts from the follow cam's own pivot
        let target = if exit172 { want } else { match self.seq_cam {
            Some(t) if (t - want).length() < 6.0 => t + (want - t) * (1.0 - (-8.0 * dt).exp()),
            _ => { let t = camera.pos + camera.forward() * first171; if (t - want).length() < 6.0 { t } else { want } }
        } }; // play172: exit = no extra lag (retail target = the human pivot, blend only)
        self.seq_cam = Some(target);
        let back = -camera.forward();
        let dd = physics.raycast_static(target, back, dist53).map_or(dist53, |h| (h.distance - 0.3).max(0.5));
        camera.pos = target + back * dd;
        // cars53: the car being entered is not static geometry - a camera that would sit inside its body
        // (looking across the car) is lifted over the roof instead (GUESSED 0.4 m clearance).
        if let Some(v) = self.nearest(physics, body, 3.0).and_then(|i| physics.vehicle(self.cars[i].id)) {
            let c = v.sim.position + v.sim.rotation * v.chassis.center;
            let l = v.sim.rotation.inverse() * (camera.pos - c);
            let h = v.chassis.half + Vec3::splat(0.3);
            if l.x.abs() < h.x && l.z.abs() < h.z && l.y < h.y + 0.1 {
                let top = c + v.sim.rotation * Vec3::new(l.x, v.chassis.half.y + 0.4, l.z);
                camera.pos.y = camera.pos.y.max(top.y);
            }
        }
    }
    /// cars53: the jack pull (sr2_cars) has no Seq: orbit its body too and start the get-in orbit from there.
    pub(crate) fn orbit_jack53(&mut self, physics: &PhysicsWorld, body: Vec3, dt: f32, camera: &mut FlyCamera) {
        if entercam53_on() { self.orbit_cam53(physics, body, dt, camera); }
    }

    /// car33 QA: pose of the car nearest `p` (within 30 m).
    pub fn qa33_car(&self, physics: &PhysicsWorld, p: Vec3) -> Option<(Vec3, Quat)> {
        let i = self.nearest(physics, p, 30.0)?;
        let v = physics.vehicle(self.cars[i].id)?;
        Some((v.sim.position, v.sim.rotation))
    }

    /// car33 QA: a synthetic crash on the car nearest `p`: `inward` in car space (into the car),
    /// closing speed m/s. Goes through the normal visible-damage path next damage pass.
    pub fn qa33_hit(&mut self, physics: &PhysicsWorld, p: Vec3, inward: Vec3, speed: f32) -> bool {
        let Some(i) = self.nearest(physics, p, 30.0) else { return false };
        let Some(v) = physics.vehicle(self.cars[i].id) else { return false };
        let n = v.sim.rotation * inward;
        let at = v.sim.position;
        self.cars[i].vis_hits.push((n, speed, at));
        true
    }

    /// car33 QA: one telemetry line of the driven car (speed, gear, rpm, wheel contacts, yaw
    /// rate, lateral slip, roll / pitch, steer input).
    pub fn qa33_telemetry(&self, physics: &PhysicsWorld) -> Option<String> {
        let v = physics.vehicle(self.cars.get(self.driving?)?.id)?;
        let s = &v.sim;
        let local_v = s.rotation.inverse() * s.velocity;
        let local_w = s.rotation.inverse() * s.angular_velocity;
        let up = s.rotation * Vec3::Y;
        let right = s.rotation * Vec3::X;
        let fwd = s.rotation * Vec3::Z;
        let roll = right.y.asin().to_degrees();
        let pitch = fwd.y.asin().to_degrees();
        let contacts = s.wheels.iter().filter(|w| w.contact).count();
        let comp: Vec<String> = s.wheels.iter().map(|w| format!("{:.2}", w.compression)).collect();
        Some(format!(
            "v {:.1} km/h fwd {:.1} lat {:+.2} m/s | gear {} rpm {:.0} | contacts {}/{} comp [{}] | yaw {:+.0} deg/s roll {:+.1} pitch {:+.1} up.y {:.2} | steer {:+.2}",
            s.velocity.length() * 3.6, local_v.z, local_v.x, s.gear, s.rpm, contacts, s.wheels.len(), comp.join(" "), local_w.y.to_degrees(), roll, pitch, up.y, self.steer
        ) + &format!(" | frozen {} asleep {} thr {:.1} impacts [{}]", v.frozen, v.asleep, v.controls.throttle, v.impacts.iter().map(|i| format!("n({:.2},{:.2},{:.2}) {:.1}{} @y{:+.2}", i.normal.x, i.normal.y, i.normal.z, i.speed, if i.other.is_some() { " car" } else { "" }, i.point.y - s.position.y)).collect::<Vec<_>>().join(" "))) // drive34
    }

    /// car33 QA: (dents, broken panes) of the car nearest `p`.
    /// play141b QA (#206): open the front doors [driver, passenger] of the car nearest `p` (demo damage shots).
    pub fn qa141_doors(&mut self, physics: &PhysicsWorld, p: Vec3, f: [f32; 2]) { // play141b
        if let Some(i) = self.nearest(physics, p, 30.0) { self.cars[i].doors_open = [f[0].clamp(0.0, 1.0), f[1].clamp(0.0, 1.0), 0.0, 0.0]; }
    }

    pub fn qa33_state(&self, physics: &PhysicsWorld, p: Vec3) -> (u32, u32) {
        self.nearest(physics, p, 30.0).and_then(|i| self.cars[i].vis.as_ref()).map_or((0, 0), |v| (v.dents, v.broken_panes))
    }

    /// death33: killed / busted while getting in or out -> drop the sequence (player on foot where it stands).
    pub(crate) fn cancel_seq33(&mut self, player: &mut Player) {
        if self.seq.take().is_some() {
            player.set_vehicle_body(None);
            player.set_in_vehicle(false);
        }
    }

    /// veh27: an enter / exit sequence is running.
    pub fn in_sequence(&self) -> bool {
        self.seq.is_some()
    }

    /// veh27: put a car of the spawn type beside the player (live checks).
    /// sr2cars43: STILWATER_SR2CARS43_SPAWN=1 (first SR2 type offered) or =<sr2 name> -> an SR2 car.
    /// follow128 #62 QA (ROUTE=car62): a car of type STILWATER_QA62_CAR (default car_4dr_standard05: rear seats) beside the
    /// player like `spawn_beside` (not entered); the default spawn car when that type is not loaded.
    pub(crate) fn qa_spawn62(&mut self, player: &mut Player) -> bool {
        let want = std::env::var("STILWATER_QA62_CAR").unwrap_or_else(|_| "car_4dr_standard05".into());
        let mut k4: Vec<&String> = self.catalog.keys().filter(|k| k.contains("_4dr_")).collect();
        k4.sort();
        log::info!("follow128 qa62: 4-door types loaded {:?}", k4);
        let name = if self.catalog.contains_key(&want) { want } else { k4.first().map_or(SPAWN_CAR.to_string(), |k| (*k).clone()) };
        let Some((spot, yaw)) = Self::spawn_spot(player.physics(), player.position(), player.facing()) else { return false };
        /* car131c QA (#154): narrower 2-door types (muscle01) stood 3.1 m from the player's F reach -> 0.8 m closer like sr2cars43 */
        let spot = if name != SPAWN_CAR { let d = Vec3::new(spot.x - player.position().x, 0.0, spot.z - player.position().z); spot - d.normalize_or_zero() * 0.8 } else { spot };
        log::info!("follow128 qa62: spawn {name} at {spot:.1?} yaw {yaw:.2}");
        self.spawn(player.physics_mut(), &name, spot, yaw).is_some()
    }

    pub fn spawn_beside(&mut self, player: &mut Player) -> bool {
        let want = sr2_spawn43();
        let name: String = match want.as_deref() {
            Some(w) => {
                let mut ks: Vec<&String> = self.catalog.keys().filter(|k| crate::sr2_cars::is_sr2(k)).collect();
                ks.sort();
                match ks.iter().find(|k| w != "1" && (k.as_str() == w || k.ends_with(w))).or(ks.first()) { Some(k) => (*k).clone(), None => return false }
            }
            None => std::env::var("STILWATER_BOT_CAR132").ok().filter(|v| !v.trim().is_empty()).map_or(SPAWN_CAR.to_string(), |v| v.trim().to_string()), // fix154 QA only: car type for the bot (#154 4-door check)
        };
        if !self.catalog.contains_key(&name) {
            return false;
        }
        let Some((spot, yaw)) = Self::spawn_spot(player.physics(), player.position(), player.facing()) else { return false };
        // sr2cars43: SR2 compacts are narrower than sports05 (4 m spot -> 3.1 m from the box > ENTER_RADIUS): 0.8 m closer
        let spot = if want.is_some() { let d = Vec3::new(spot.x - player.position().x, 0.0, spot.z - player.position().z); spot - d.normalize_or_zero() * 0.8 } else { spot };
        log::info!("sr2cars43 spawn_beside {name}");
        let r = self.spawn(player.physics_mut(), &name, spot, yaw); // veh55: remember the QA car
        self.spawned55 = r.and_then(|i| self.cars.get(i)).map(|c| c.id);
        r.is_some()
    }

    /// sr2cars43: make the SR2 traffic types spawnable by `spawn_beside` (models borrowed from
    /// TrafficRuntime like `park`). Only with STILWATER_SR2CARS43_SPAWN set.
    pub fn offer_sr2_types43(&mut self, types: &[(&str, &Car, &HandlingParams)]) {
        if sr2_spawn43().is_none() { return; }
        for (name, car, params) in types {
            if crate::sr2_cars::is_sr2(name) && !self.catalog.contains_key(*name) {
                self.catalog.insert(name.to_string(), CarData { car: (*car).clone(), params: (*params).clone(), textures: None });
                self.borrowed.insert(name.to_string());
            }
        }
    }

    /// Get into car `idx` at once (old path).
    /// sweep47 (mission47): get into this exact car (mission script seat request).
    pub fn enter_id47(&mut self, player: &mut Player, id: VehicleId) -> bool {
        let Some(idx) = self.cars.iter().position(|c| c.id == id) else { return false };
        if self.driving == Some(idx) { return true; }
        if self.driving.is_some() { self.exit(player); }
        self.enter_idx(player, idx)
    }

    fn enter_idx(&mut self, player: &mut Player, idx: usize) -> bool {
        let p = player.position();
        let c = &self.cars[idx];
        if c.wrecked() {
            log::info!("drive: {} is wrecked", c.name);
            return false;
        }
        self.driving = Some(idx);
        let cid = c.id;
        self.ambient.retain(|&a| a != cid); // crowd22: a parked car the player took is his (never despawned)
        player.set_in_vehicle(true);
        // adopt1: the car entry clip plays at the driver door (+X side, as in
        // `exit`); the facing (towards the car) is GUESSED.
        if let Some(v) = player.physics().vehicle(c.id) {
            let s = &v.sim;
            let centre = s.position + s.rotation * v.chassis.center;
            let side = s.rotation * Vec3::X;
            let side = Vec3::new(side.x, 0.0, side.z).normalize_or_zero();
            let door = centre + side * (v.chassis.half.x + 0.35);
            let feet = Vec3::new(door.x, p.y, door.z);
            player.begin_vehicle_anim(feet, side.x.atan2(side.z));
        }
        if let Some(v) = player.physics_mut().vehicle_mut(c.id) {
            v.asleep = false;
        }
        self.chase = Chase::default();
        self.speed_log = 0.0;
        log::info!("drive: entered {} (W/S throttle/reverse, A/D steer, Space handbrake, F get out)", c.name);
        true
    }

    /// Get out on the driver side (or the other side / on top when blocked).
    pub fn exit(&mut self, player: &mut Player) {
        let Some(idx) = self.driving.take() else { return };
        player.set_vehicle_body(None); // veh27
        let id = self.cars[idx].id;
        let physics = player.physics_mut();
        physics.set_controls(id, Controls { handbrake: true, ..Default::default() });
        let Some(v) = physics.vehicle(id) else {
            player.set_in_vehicle(false);
            return;
        };
        let s = &v.sim;
        let centre = s.position + s.rotation * v.chassis.center;
        let f = s.forward();
        let facing = (-f.x).atan2(-f.z);
        let side = v.chassis.half.x + 0.7;
        let mut feet = centre + Vec3::Y * (v.chassis.half.y + 1.0);
        for dir in [s.rotation * Vec3::X, s.rotation * Vec3::NEG_X] {
            let dir = Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero();
            let chest = centre + Vec3::Y * 0.3;
            let to = chest + dir * side;
            // The ray starts inside the car's own box: ignore hits within it.
            let blocked = physics.raycast_static(chest, dir, side + 0.4).is_some();
            if blocked {
                continue;
            }
            if let Some(g) = physics.raycast_static(to + Vec3::Y * 1.5, Vec3::NEG_Y, 6.0) {
                feet = g.point + Vec3::Y * 0.05;
                break;
            }
        }
        player.place(feet, facing);
        player.set_in_vehicle(false);
        log::info!("drive: got out at {feet:?}");
    }

    /// One frame of driving logic (no GPU): enter/exit, controls, physics,
    /// chase camera. Cars are only simulated in walk mode.
    pub fn update(&mut self, keys: DriveKeys, dt: f32, player: &mut Player, camera: &mut FlyCamera) {
        self.receive();
        if !self.parked.is_empty() {
            self.adopt_parked(player.physics_mut());
        }
        fkey53_qa(self, dt, player.active); // cars53 QA
        qa130(self, dt, player); // car130 QA
        let toggle = std::mem::take(&mut self.toggle);
        if !toggle { self.user53 = false; } // cars53
        if !player.active {
            if self.seq.take().is_some() {
                player.set_vehicle_body(None); // veh27
                player.set_in_vehicle(false);
            }
            if self.driving.is_some() {
                self.exit(player);
            }
            return;
        }
        if toggle && self.seq.is_none() { // veh27: no toggling while getting in / out
            if self.driving.is_some() {
                if !self.exit_animated(player) {
                    self.exit(player);
                }
            } else {
                self.enter_animated(player, enter_radius147()); // veh27: falls back to the instant path itself // drive147 RUNIN147
            }
        }
        self.user53 = false; // cars53
        if let Some(idx) = self.driving {
            if let Some(q) = self.qa127.as_mut() && let Some(v) = player.physics().vehicle(self.cars[idx].id) { // drive127 QA
                let f = v.sim.rotation * Vec3::Z;
                let (p, sp, g, rpm) = (v.sim.position, v.sim.forward_speed(), v.sim.gear, v.sim.rpm);
                self.pad_steer35 = Some(q.steer(p, f.x.atan2(f.z)).unwrap_or(0.0));
                q.tick(dt, "car", p, sp, g, rpm);
            }
            let want = keys.controls();
            // Keyboard steering is digital: ramp it like a stick (back to centre faster).
            let rate = if want.steer == 0.0 || want.steer * self.steer < 0.0 { STEER_RETURN } else { STEER_RATE };
            // drive35: a pad stick is analog - follow its deflection (a small push = a small angle) instead of
            // the digital A/D keys it used to press (any push past 0.3 = full lock, user s35 item 1).
            let (target, rate) = match self.pad_steer35.filter(|s| padsteer35_on() && s.abs() > 0.01) {
                Some(s) => (s.clamp(-1.0, 1.0), PAD_STEER_RATE),
                None => (want.steer, rate),
            };
            let st = player.physics().vehicle(self.cars[idx].id).map(|v| v.sim.params.steering.clone());
            match st.filter(|_| steer35_on()) {
                Some(st) => self.steer = steer35_step(self.steer, target, dt, &st), // drive35: retail wheel rates
                None => self.steer += (target - self.steer).clamp(-rate * dt, rate * dt),
            }
            // drive53: KEYSTEER53 - digital A/D keys only (an analog pad keeps the retail wheel rate): turning the
            // wheel AWAY from centre is limited to keysteer53_rate(speed) so a 100 ms tap at 120 km/h no longer
            // swings the car 7-10 deg (harness drive53_tap). Centring keeps the retail return rate.
            if keysteer53_on() && !self.pad_steer35.is_some_and(|s| padsteer35_on() && s.abs() > 0.01) {
                let v = player.physics().vehicle(self.cars[idx].id).map_or(0.0, |v| v.sim.forward_speed().abs());
                let prev = self.steer_prev53;
                if self.steer.abs() > prev.abs() && self.steer * prev >= 0.0 {
                    let lim = keysteer53_rate(v) * dt;
                    self.steer = prev + (self.steer - prev).clamp(-lim, lim);
                }
            }
            self.steer_prev53 = self.steer;
            if let Some(v) = player.physics_mut().vehicle_mut(self.cars[idx].id) { v.sim.tuning.handling53 = sr_vehicle::sim::handling53_on(); } // drive53: retail-calibrated player car
            if !self.passenger50 { player.physics_mut().set_controls(self.cars[idx].id, Controls { steer: self.steer, ..want }); } // mission50
        }
        if !self.cars.is_empty() {
            player.physics_mut().step_vehicles(dt);
            // vehdamage: remember the hardest impact of each car for the damage pass.
            let physics = player.physics();
            for c in &mut self.cars {
                if let Some(v) = physics.vehicle(c.id) {
                    // Walls and cars only (not the ground under the wheels), and
                    // not parking-speed bumps (GUESSED threshold).
                    // drive36: per-impact damage. The hardest wall/car contact of the frame continues the
                    // current contact event (similar normal, within CRASH36_GAP) or starts a new one; only a
                    // closing speed above the event's peak is charged.
                    if crashdmg36_on() {
                        let best = v.impacts.iter().filter(|i| i.normal.y.abs() < 0.6 && i.speed > 3.0).max_by(|a, b| a.speed.total_cmp(&b.speed));
                        if let Some((_, _, age)) = c.imp36.as_mut() { *age += dt; }
                        if c.imp36.map_or(false, |(_, _, age)| age > CRASH36_GAP) { c.imp36 = None; }
                        if let Some(i) = best {
                            let local_n = v.sim.rotation.inverse() * i.normal;
                            match c.imp36.as_mut() {
                                Some((n, peak, age)) if n.dot(i.normal) > 0.5 => {
                                    *age = 0.0;
                                    if i.speed > *peak {
                                        if c.hit_speed <= 0.0 { c.hit_prev36 = *peak; }
                                        c.hit_speed = c.hit_speed.max(i.speed);
                                        c.hit_n36 = local_n;
                                        c.hit_att133 |= i.attacker133; // crash133
                                        *peak = i.speed;
                                    }
                                }
                                _ => {
                                    c.imp36 = Some((i.normal, i.speed, 0.0));
                                    if c.hit_speed <= 0.0 { c.hit_prev36 = 0.0; }
                                    c.hit_speed = c.hit_speed.max(i.speed);
                                    c.hit_n36 = local_n;
                                    c.hit_att133 |= i.attacker133; // crash133
                                }
                            }
                        }
                    }
                    for i in v.impacts.iter().filter(|i| i.normal.y.abs() < 0.6 && i.speed > 3.0) {
                        if !crashdmg36_on() { c.hit_speed = c.hit_speed.max(i.speed); } // drive36: else above
                        // car33: keep the hardest impact of the frame for the visible damage.
                        if crate::vdmg33::on() && i.speed >= crate::vdmg33::DENT_MIN_SPEED {
                            match c.vis_hits.last_mut() {
                                Some(h) if h.0.dot(i.normal) > 0.7 => { if i.speed > h.1 { *h = (i.normal, i.speed, i.point); } }
                                _ => c.vis_hits.push((i.normal, i.speed, i.point)),
                            }
                        }
                    }
                }
            }
        }
        self.step_seq(dt, player, camera); // veh27
        // vehdamage: a wrecked car cannot be driven.
        if self.driving.is_some_and(|i| self.cars[i].wrecked()) {
            self.exit(player);
        }
        let Some(idx) = self.driving else { return };
        let id = self.cars[idx].id;
        let Some(v) = player.physics().vehicle(id) else {
            self.driving = None;
            player.set_vehicle_body(None); // veh27
            player.set_in_vehicle(false);
            return;
        };
        let (pos, rot, vel, fwd_speed, gear) = (v.sim.position, v.sim.rotation, v.sim.velocity, v.sim.forward_speed(), v.sim.gear);
        let cam = v.sim.params.camera; // motion12: retail chase camera record (copy before player is borrowed mutably)
        let centre = pos + rot * v.chassis.center;
        let (half, frozen) = (v.chassis.half, v.frozen);
        // motion14: speed FOV + hill tracking inputs
        let max_speed = (v.sim.params.max_speed * v.sim.tuning.max_speed_scale).max(5.0);
        let grounded = v.sim.wheels.iter().filter(|w| w.contact).count() >= 2;
        // Collision streams around the player: keep it with the car.
        player.place(centre - Vec3::Y * half.y, player.facing());
        self.speed_log += dt;
        if self.speed_log >= SPEED_LOG_SECS {
            self.speed_log = 0.0;
            let kmh = vel.length() * 3.6;
            if kmh > 1.0 || frozen {
                log::info!(
                    "drive: {:.0} km/h (forward {:.1} m/s, gear {gear}) at ({:.0}, {:.1}, {:.0}){}",
                    kmh,
                    fwd_speed,
                    pos.x,
                    pos.y,
                    pos.z,
                    if frozen { " waiting for collision" } else { "" }
                );
            }
        }
        fall153_diag(player.physics(), id, dt); // life153 (#281)
        // drive34: stuck diagnostics (throttle held, not moving): what is the car touching?
        if self.cars[idx].id == id && vel.length() < 0.5 && (keys.throttle || keys.reverse) {
            self.stuck34 += dt;
            if self.stuck34 > 1.0 {
                self.stuck34 = -1.0;
                let tel = self.qa33_telemetry(player.physics()).unwrap_or_default();
                log::info!("drive34 stuck at ({:.1},{:.1},{:.1}) {tel}", pos.x, pos.y, pos.z);
            }
        } else {
            self.stuck34 = 0.0;
        }
        let nose = (rot * Vec3::Z).y.clamp(-1.0, 1.0).asin().to_degrees();
        let hill = if grounded { nose * HILL_TRACKING } else { 0.0 }; // motion14
        let qa141 = self.cam_locked && std::env::var("STILWATER_STEER141_CAM").is_ok_and(|v| v.trim() == "1"); // play141b QA: live check holds the camera
        if !(entercam53_on() && self.seq.is_some()) && !qa141 { // cars53: the enter orbit owns the camera until the clip ends
            self.chase_camera(player.physics(), pos, rot, cam147(cam), vel.length_squared(), hill, dt, camera); // drive147 CAMR147: cam147
        }
        // motion14: speed FOV (eased in real time) and hill tracking.
        let t = (fwd_speed.abs() / max_speed).clamp(0.0, 1.0).powi(2); // GUESSED ease-in curve
        let want = (crate::camera_follow::FOV + (VEHICLE_FOV_AT_MAX_SPEED - crate::camera_follow::FOV) * t) * cam.fov_scale.clamp(0.5, 2.0);
        let want_old147 = want;
        let want = if fovspd147_on() { // drive147 FOVSPD147: retail sub_8210C3F8 curve
            let base = crate::camera_follow::FOV * cam.fov_scale.clamp(0.5, 2.0);
            let t147 = (vel.length() / 44.704).min(1.0);
            if base >= VEHICLE_FOV_AT_MAX_SPEED { base } else { base + t147 * t147 * (VEHICLE_FOV_AT_MAX_SPEED - base) }
        } else { want };
        if self.speed_log == 0.0 { log::info!("drive147 cam: speed {:.1} m/s fwd {fwd_speed:.1} max {max_speed:.1} | fov old {want_old147:.1} new {want:.1} now {:.1} | cam yaw {:.1} pitch {:.1} pos y-car {:.2}", vel.length(), self.chase.fov.unwrap_or(0.0), camera.yaw_deg, camera.pitch_deg, camera.pos.y - pos.y); } // drive147 log
        let fov = match self.chase.fov {
            Some(f) => f + (want - f) * (1.0 - (-dt / SPEED_FOV_TAU).exp()),
            None => crate::camera_follow::FOV,
        };
        self.chase.fov = Some(fov);
        camera.fov_y_deg = fov;

    }

    // motion12: retail chase camera. VERIFIED data: per-vehicle Lookat_Offset / Follow_Distance / Follow_Height
    // (vehicles.xtbl -> group -> vehicle_defaults, "height relative to the vehicle"), ASVCT hold times
    // (camera_free.xtbl). GUESSED form: look at position + heading * lookat, camera Follow_Distance behind
    // horizontally and Follow_Height above the vehicle position (so the default pitch comes from the geometry),
    // FOLLOW_RATE / RETURN_RATE springs, 0.3 m wall margin.
    #[allow(clippy::too_many_arguments)]
    fn chase_camera(&mut self, physics: &PhysicsWorld, pos: Vec3, rot: Quat, cam: sr_vehicle::VehicleCameraParams, speed2: f32, hill: f32, dt: f32, camera: &mut FlyCamera) {
        let f = rot * Vec3::Z;
        let behind_yaw = (-f.x).atan2(-f.z).to_degrees();
        let dist = cam.follow_distance.max(1.0) * crate::options::gfx().cam_dist_scale(); // drive53: gfx53 camera distance setting
        // play120 CAMH120 (#85, USER shot 05: after letting go of the mouse the chase cam settled at pitch +1 deg, eye level
        // with the car roof): Follow_Height 1 minus Lookat_Offset Y 1.1 put the camera BELOW the look-at point. Now the camera
        // sits Follow_Height above the look-at point (sports05: 1 m over 7 m = -8.1 deg; GUESSED reading - the retail
        // consumer of Follow_Height is not traced). STILWATER_CAMH120=0 = old.
        let dh = if camh120_on() { cam.follow_height.max(0.3) } else { cam.follow_height - cam.lookat[1] };
        let base_pitch = -dh.atan2(dist).to_degrees() + hill; // motion14: + hill tracking
        let radius = (dist * dist + dh * dh).sqrt();
        let hold = if speed2 <= ASVCT_STATIONARY_THRESHOLD { ASVCT_STATIONARY_TIME } else { ASVCT_DEFAULT_TIME };
        let wrap = |a: f32| (a + 540.0).rem_euclid(360.0) - 180.0;
        if carcam34_on() {
            self.chase_camera34(physics, pos, f, behind_yaw, base_pitch, radius, hold, cam, dt, camera);
            return;
        }
        let ch = &mut self.chase;
        match ch.set {
            None => {
                camera.yaw_deg = behind_yaw;
                camera.pitch_deg = base_pitch;
                ch.idle = hold;
                log::info!("motion12 chase camera: lookat {:?} follow {dist:.2} m height {:.2} m -> pitch {base_pitch:.1} deg, radius {radius:.2} m", cam.lookat, cam.follow_height);
            }
            // s12-player_motion: shortest-arc compare (359 -> 1 deg is not a user turn).
            Some((y, p)) if wrap(y - camera.yaw_deg).abs() > 1e-3 || (p - camera.pitch_deg).abs() > 1e-3 => ch.idle = 0.0,
            Some(_) => ch.idle += dt,
        }
        if ch.idle >= hold {
            let k = 1.0 - (-RETURN_RATE * dt).exp();
            let dy = wrap(behind_yaw - camera.yaw_deg);
            camera.yaw_deg = (camera.yaw_deg + dy * k).rem_euclid(360.0);
            camera.pitch_deg += (base_pitch - camera.pitch_deg) * k;
        }
        ch.set = Some((camera.yaw_deg, camera.pitch_deg));
        let heading = Quat::from_rotation_y(f.x.atan2(f.z));
        let want = pos + heading * Vec3::from(cam.lookat);
        let target = match ch.target {
            Some(t) if (t - want).length() < 20.0 => t + (want - t) * (1.0 - (-FOLLOW_RATE * dt).exp()),
            _ => want,
        };
        ch.target = Some(target);
        let back = -camera.forward();
        let d = physics.raycast_static(target, back, radius).map_or(radius, |h| (h.distance - 0.3).max(0.5));
        camera.pos = target + back * d;
    }

    /// drive34: chase camera that stays behind the car. The behind-yaw follows the car heading with a
    /// short lag (CARCAM34_YAW_RATE); a user orbit is an offset relative to that yaw (so the camera
    /// still swings round with the car while the player looks around); after the retail ASVCT hold
    /// (3.0 s moving / 0.5 s stationary, camera_free.xtbl VERIFIED) the offset decays back to zero.
    /// Mouse jitter (< CARCAM34_ORBIT_DEG of recent input) does not start the hold.
    #[allow(clippy::too_many_arguments)]
    fn chase_camera34(&mut self, physics: &PhysicsWorld, pos: Vec3, f: Vec3, behind_yaw: f32, base_pitch: f32, radius: f32, hold: f32, cam: sr_vehicle::VehicleCameraParams, dt: f32, camera: &mut FlyCamera) {
        let wrap = |a: f32| (a + 540.0).rem_euclid(360.0) - 180.0;
        let ch = &mut self.chase;
        let (dy, dp) = match ch.set {
            Some((y, p)) => (wrap(camera.yaw_deg - y), camera.pitch_deg - p),
            None if ch.from_orbit53 => { // cars53: keep the user's view as the orbit offset (decays after the hold)
                ch.from_orbit53 = false;
                ch.yaw34 = Some(behind_yaw);
                ch.off_yaw34 = wrap(camera.yaw_deg - behind_yaw);
                ch.pitch34 = Some(base_pitch);
                ch.off_pitch34 = (camera.pitch_deg - base_pitch).clamp(-60.0, 60.0);
                ch.idle = 0.0;
                ch.dist53 = Some(ch.dist143.take().unwrap_or(ORBIT53_DIST)); // bugs143: hand over the distance the enter camera reached
                log::info!("cars53: enter cam hand-over, view offset yaw {:.1} pitch {:.1} deg", ch.off_yaw34, ch.off_pitch34);
                (0.0, 0.0)
            }
            None => {
                ch.yaw34 = Some(behind_yaw);
                ch.off_yaw34 = 0.0;
                ch.off_pitch34 = 0.0;
                ch.idle = hold;
                (0.0, 0.0)
            }
        };
        ch.acc34 = ch.acc34 * (-dt / CARCAM34_ACC_TAU).exp() + dy.abs() + dp.abs();
        ch.off_yaw34 = wrap(ch.off_yaw34 + dy);
        ch.off_pitch34 = (ch.off_pitch34 + dp).clamp(-60.0, 60.0);
        // play150 CAMHOLD150: retail keeps the orientation 3.0 s / 0.5 s (ASVCT, VERIFIED) after the LAST input. The decaying input
        // sum stayed above the threshold up to ~1 s after a big turn (90 deg: ln(45) * 0.25 s) and lengthened the hold by that.
        if ch.acc34 > CARCAM34_ORBIT_DEG && (!camhold150_on() || dy.abs() + dp.abs() > 0.02) {
            ch.idle = 0.0;
        } else {
            ch.idle += dt;
        }
        if ch.idle >= hold {
            let k = (-RETURN_RATE * dt).exp();
            ch.off_yaw34 *= k;
            ch.off_pitch34 *= k;
        }
        let y = ch.yaw34.unwrap_or(behind_yaw);
        let y = y + wrap(behind_yaw - y) * (1.0 - (-CARCAM34_YAW_RATE * dt).exp());
        ch.yaw34 = Some(y.rem_euclid(360.0));
        camera.yaw_deg = (y + ch.off_yaw34).rem_euclid(360.0);
        let bp = ch.pitch34.map_or(base_pitch, |p| p + (base_pitch - p) * (1.0 - (-CARCAM34_YAW_RATE * dt).exp()));
        ch.pitch34 = Some(bp);
        camera.pitch_deg = bp + ch.off_pitch34;
        ch.set = Some((camera.yaw_deg, camera.pitch_deg));
        let heading = Quat::from_rotation_y(f.x.atan2(f.z));
        let want = pos + heading * Vec3::from(cam.lookat);
        let target = match ch.target {
            Some(t) if (t - want).length() < 20.0 => t + (want - t) * (1.0 - (-CARCAM34_TARGET_RATE * dt).exp()),
            _ => want,
        };
        ch.target = Some(target);
        let radius = match ch.dist53 { // cars53: ease orbit distance -> chase distance
            Some(d0) => { let d1 = d0 + (radius - d0) * (1.0 - (-3.0 * dt).exp()); ch.dist53 = ((d1 - radius).abs() > 0.02).then_some(d1); d1 }
            None => radius,
        };
        let back = -camera.forward();
        let d = physics.raycast_static(target, back, radius).map_or(radius, |h| (h.distance - 0.3).max(0.5));
        camera.pos = target + back * d;
    }

    /// Everything driving does in one app frame (logic + uploads).
    pub fn frame(
        &mut self,
        keys: &HashSet<KeyCode>,
        dt: f32,
        camera: &mut FlyCamera,
        player: &mut Player,
        ents: &mut entities::Entities,
        renderer: &mut Renderer,
    ) {
        self.parked.extend(ents.take_parked_cars());
        if diag55() && let (Some(seq), Some(g), Some(b)) = (self.seq.as_ref(), ents.player_global(), ents.player_body()) { // veh55: pelvis / head world (last frame's pose x model) vs the car
            let car_m = player.physics().vehicle(self.cars[seq.car].id).map(|v| Mat4::from_rotation_translation(v.sim.rotation, v.sim.position));
            if let (Some(cm), Some(pi), Some(hi)) = (car_m, b.ch.rig.find("Pelvis"), b.ch.rig.find("Head")) {
                let m = ents.player_model();
                let inv = cm.inverse();
                let (pl, hl) = (inv.transform_point3(m.transform_point3(g[pi].w_axis.truncate())), inv.transform_point3(m.transform_point3(g[hi].w_axis.truncate())));
                let pm = g[pi].w_axis.truncate();
                log::info!("veh55 pelvis: {:?} t {:.3} | pelvis local ({:.2},{:.2},{:.2}) head ({:.2},{:.2},{:.2}) | pelvis in model ({:.2},{:.2},{:.2})", seq.phase, seq.t, pl.x, pl.y, pl.z, hl.x, hl.y, hl.z, pm.x, pm.y, pm.z);
            }
        }
        if jackhop56_diag() && (self.seq.is_some() || crate::sr2_cars::jacking56()) && let (Some(g), Some(b)) = (ents.player_global(), ents.player_body()) { // polish56: drawn feet / pelvis world (last frame's pose x model) around a car-jack
            let m = ents.player_model();
            let w = |n: &str| b.ch.rig.find(n).and_then(|i| g.get(i)).map(|x| { let p = x.w_axis.truncate(); m.transform_point3(Vec3::new(-p.x, p.y, p.z)) });
            if let (Some(lf), Some(rf), Some(pe)) = (w("L-Foot"), w("R-Foot"), w("Pelvis")) {
                let gy = player.physics().raycast_static(pe + Vec3::Y * 0.5, Vec3::NEG_Y, 3.0).map_or(f32::NAN, |h| h.point.y);
                log::info!("polish56 hop: {} t {:.3} | model ({:.3},{:.3},{:.3}) pelvis ({:.3},{:.3},{:.3}) feet y L {:.3} R {:.3} ground {:.3} -> low foot above ground {:+.3}",
                    if crate::sr2_cars::jacking56() { "PULL".to_string() } else { self.seq.as_ref().map_or(String::new(), |q| format!("{:?}", q.phase)) }, self.seq.as_ref().map_or(0.0, |q| q.t),
                    m.w_axis.x, m.w_axis.y, m.w_axis.z, pe.x, pe.y, pe.z, lf.y, rf.y, gy, lf.y.min(rf.y) - gy);
            }
        }
        self.update(DriveKeys::from_keys(keys), dt, player, camera);
        // car33: upload / rewrite the dented bodies (hits arrive in apply_damage, one frame later).
        for c in &mut self.cars {
            if let Some(vis) = c.vis.as_mut() {
                vis.set_doors(if crate::board145::on() { c.doors_open } else { [c.doors_open[0], c.doors_open[1], 0.0, 0.0] }); // homie145 DENTDOOR145 (#241): + rear doors on a dented car
                vis.sync(renderer);
            }
        }
        let missing: Vec<String> =
            self.cars.iter().map(|c| c.name.clone()).filter(|n| !self.models.contains_key(n) && !self.borrowed.contains(n)).collect(); // crowd22: borrowed
        // people15 (perf): at most ONE car model upload per frame (several parked cars arriving with a
        // streamed chunk used to upload in the same frame), and log slow ones.
        for name in missing {
            if self.models.contains_key(&name) {
                continue;
            }
            let Some(d) = self.catalog.get_mut(&name) else { continue };
            let t0 = std::time::Instant::now();
            let m = upload(renderer, d);
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            if ms > 4.0 {
                log::warn!("people15 CAR UPLOAD {name} {ms:.1} ms (main thread)");
            }
            if let Some(m) = m {
                self.models.insert(name, m);
            }
            break;
        }
    }

    /// vehdamage: one damage pass per frame (after combat). `hits` = bullet
    /// hits on the world this frame (point, damage): those inside a car's
    /// chassis box damage it; chassis impacts damage it by impulse; burning
    /// cars smoke / burn; a wreck explodes (fx, damage to the player and to
    /// other cars - chain reactions resolve in the next pass).
    pub fn apply_damage(&mut self, dt: f32, hits: &[(Vec3, f32)], player: &mut Player, combat: &mut crate::combat::Combat) {
        if self.cars.is_empty() {
            return;
        }
        crate::skid141::frame(self.driving.and_then(|i| self.cars.get(i)).and_then(|c| player.physics().vehicle(c.id)).map(|v| &v.sim), &mut combat.fx, dt); // car141 SKID141
        let ppos = player.position();
        let explosion = self.damage_catalog.as_ref().and_then(|c| c.explosion("Vehicle")).cloned();
        let mut blasts = std::mem::take(&mut self.pending_explosions);
        let physics = player.physics();
        let loading = self.damage_rx.is_some();
        let drv128 = self.driving.and_then(|i| self.cars.get(i)).map(|c| c.id); // play128 #60
        for c in &mut self.cars {
            let Some(v) = physics.vehicle(c.id) else { continue };
            // car33: visible damage (dents, broken glass, popped hood) from this frame's crashes.
            let hits33 = std::mem::take(&mut c.vis_hits);
            if crate::vdmg33::on() {
                if c.vis.is_none() && !hits33.is_empty() {
                    if let Some(d) = self.catalog.get(&c.name) {
                        let on_wheel: HashSet<usize> = wheel_parts(&d.car).into_iter().flatten().collect();
                        let nw173 = wheel173_body(&d.car); // fix173 STEERWHL173: dented copy without the steering wheel (push_body draws it)
                        c.vis = crate::vdmg33::BodyDamage::new(nw173.as_ref().unwrap_or(&d.car), &on_wheel, format!("{}#dmg{}", c.name, c.id.0)).map(Box::new);
                    }
                }
                if let Some(vis) = c.vis.as_mut() {
                    let inv = v.sim.rotation.inverse();
                    for &(n, speed, p) in &hits33 {
                        let lp = inv * (p - v.sim.position);
                        let (cl, broke) = vis.hit(inv * n, Some(lp), speed);
                        let wp = v.sim.position + v.sim.rotation * cl;
                        combat.fx.crash(wp, n);
                        if broke > 0 {
                            combat.fx.glass_shards(wp + Vec3::Y * 0.5, n);
                        }
                    }
                }
            }
            if c.damage.is_none() {
                if loading {
                    continue;
                }
                let hp = self.damage_catalog.as_ref().and_then(|cat| cat.vehicle(crate::gang178::base178(&c.name) /* gang178 */)).map_or(1000.0, |d| d.max_hitpoints);
                c.damage = VehicleDamage::new(hp).ok();
                log::info!("vehdamage: {} has {hp:.0} hp", c.name);
            }
            let Some(dmg) = c.damage.as_mut() else { continue };
            let centre = v.sim.position + v.sim.rotation * v.chassis.center;
            let inv = v.sim.rotation.inverse();
            let mut outs = Vec::new();
            let hp51 = dmg.hitpoints; // mission51b diag
            if QA_PARK132.load(std::sync::atomic::Ordering::Relaxed) == c.id.0 + 1 && QA_KILL132.swap(false, std::sync::atomic::Ordering::Relaxed) && dmg.hitpoints > 0.0 {
                log::info!("phys132 exp132 qa: {} destroyed by QA ({:.0} hp)", c.name, dmg.hitpoints); /* phys132 QA only (#165 car explosion LOOK) */
                outs.push(dmg.on_bullet_hit(dmg.hitpoints + 1.0, centre));
            }
            let mut n51 = 0;
            for &(p, d) in hits {
                let local = inv * (p - centre);
                if (local.abs() - v.chassis.half).max_element() <= 0.3 {
                    outs.push(dmg.on_bullet_hit(d, p));
                    n51 += 1;
                    if self.expl_mult51.contains_key(&c.id) { log::info!("mission51b bullet: {} hit {d:.0} at local ({:.1},{:.1},{:.1}) |from body origin| {:.2}", c.name, local.x, local.y, local.z, (p - v.sim.position).length()); }
                }
            }
            if n51 > 0 && self.expl_mult51.contains_key(&c.id) { log::info!("mission51b bullet: {} {n51} hits this frame, {hp51:.0} -> {:.0} hp", c.name, dmg.hitpoints); }
            if c.hit_speed > 0.0 && crashdmg36_on() {
                // drive36: charge only the part of the event's damage not charged yet; front/back hits x 0.67.
                let t = dmg.tuning.clone();
                let f = |s: f32| ((s * v.sim.mass - t.collision_min_impulse) / t.collision_impulse_per_damage).max(0.0);
                let fb = if c.hit_n36.z.abs() > c.hit_n36.x.abs() { CRASH36_FRONT_BACK } else { 1.0 };
                let mut d = (f(c.hit_speed) - f(c.hit_prev36)).max(0.0) * fb;
                if crash133_on() {
                    /* crash133 CRASH133 (#174): retail SR1 damage = round(0.0055 * impulse), impulse = closing speed * mass, no minimum
                       (0x82259190 const 0x8208A060; wall 0x8225ABD0, car-car 0x8225A3C8 - VERIFIED), x0.67 front/back (as drive36),
                       x2 when struck by an attacker car (damage_attacker_bonus_factor, VERIFIED). Old: (s*m - 1000) / 100. */
                    let att = if c.hit_att133 { CRASH133_ATTACK } else { 1.0 };
                    d = ((c.hit_speed - c.hit_prev36).max(0.0) * v.sim.mass * CRASH133_HP_PER_IMP * fb * att).round();
                }
                c.hit_att133 = false;
                if d > 0.0 {
                    let before = dmg.hitpoints;
                    outs.push(dmg.on_bullet_hit(d, centre));
                    log::info!("drive36 crash dmg: {} closing {:.1} (event peak was {:.1}) x{fb:.2} -> {d:.0} hp, {before:.0} -> {:.0}", c.name, c.hit_speed, c.hit_prev36, dmg.hitpoints);
                    if drv128 == Some(c.id) { crate::persona128::event(crate::persona128::HIT_VEHICLE); } // play128 #60: the companion's crash line
                }
                c.hit_speed = 0.0;
                c.hit_prev36 = 0.0;
            } else if c.hit_speed > 0.0 {
                let before = dmg.hitpoints; // drive36: log the old path too (A/B)
                outs.push(dmg.on_collision_impulse(c.hit_speed * v.sim.mass, centre));
                log::info!("drive36 crash dmg OLD: {} closing {:.1} -> {before:.0} -> {:.0} hp", c.name, c.hit_speed, dmg.hitpoints);
                c.hit_speed = 0.0;
            }
            for o in &outs {
                if o.effects.iter().any(|e| e.kind == EffectKind::Explosion) {
                    blasts.push(centre);
                    log::info!("vehdamage: {} destroyed", c.name);
                }
            }
            // look148 (#246 QA only): STILWATER_SMOKE148_TEST=1 puts a dented (vdmg33 demo) car that is still Intact into the Smoke stage.
            if std::env::var("STILWATER_SMOKE148_TEST").is_ok_and(|v| v.trim() == "1") && centre.distance(ppos) < 12.0 && { static N170: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); N170.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 30 == 0 } { log::info!("smoke170 diag: {} vis {} stage {} hp {:.0}/{:.0} emit {:.2}", c.name, c.vis.is_some(), dmg.stage() as u8, dmg.hitpoints, dmg.max_hitpoints, c.emit); } // vis170 QA diag (#246)
            if (c.vis.is_some() || (centre.distance(ppos) < 12.0 && std::env::var("STILWATER_SMOKE148_TEST").is_ok_and(|v| v.trim() == "2" || v.trim() == "3"))) && dmg.stage() == DamageStage::Intact && std::env::var("STILWATER_SMOKE148_TEST").is_ok_and(|v| v.trim() == "1" || v.trim() == "2" || v.trim() == "3") { // fix176: =3 = straight to the Fire stage // vis170: =2 = any car < 12 m of the player (the vdmg33 demo dents no longer reach the spawned car)
                let d = dmg.hitpoints - dmg.max_hitpoints * if std::env::var("STILWATER_SMOKE148_TEST").is_ok_and(|v| v.trim() == "3") { 0.12 } else { 0.5 }; // fix176
                let _ = dmg.on_bullet_hit(d, centre);
                log::info!("smoke148 test: {} -> stage {} ({:.0} hp)", c.name, dmg.stage() as u8, dmg.hitpoints);
            }
            // Smoke from the engine (front of the car, +Z), then fire.
            let stage = dmg.stage();
            let engine = centre + v.sim.rotation * Vec3::new(0.0, v.chassis.half.y * 0.9, v.chassis.half.z * 0.6);
            if stage == DamageStage::Wreck {
                c.wreck_t += dt;
                c.paint = [0.09, 0.085, 0.08];
            }
            // car33: fire / wreck: every window is gone (GUESSED retail look).
            if crate::vdmg33::on() && matches!(stage, DamageStage::Fire | DamageStage::Wreck) {
                if c.vis.is_none() {
                    if let Some(d) = self.catalog.get(&c.name) {
                        let on_wheel: HashSet<usize> = wheel_parts(&d.car).into_iter().flatten().collect();
                        let nw173 = wheel173_body(&d.car); // fix173 STEERWHL173: dented copy without the steering wheel (push_body draws it)
                        c.vis = crate::vdmg33::BodyDamage::new(nw173.as_ref().unwrap_or(&d.car), &on_wheel, format!("{}#dmg{}", c.name, c.id.0)).map(Box::new);
                    }
                }
                if let Some(vis) = c.vis.as_mut() {
                    if vis.shatter_all() > 0 {
                        combat.fx.glass_shards(centre + Vec3::Y * 0.5, Vec3::Y);
                    }
                }
            }
            let burning = stage == DamageStage::Fire || (stage == DamageStage::Wreck && c.wreck_t < WRECK_BURN_SECS);
            let rate = match stage {
                DamageStage::Intact => 0.0,
                DamageStage::Smoke => combat.fx.rate_of176(crate::fx::CAR_SMOKE176).filter(|_| crate::fx::retail_smoke176()).unwrap_or(9.0), // fix176 SMOKE176 (#246): retail puff rates
                DamageStage::Fire => combat.fx.rate_of176(crate::fx::CAR_FIRE176).unwrap_or(14.0), // fix176
                DamageStage::Wreck => if burning { combat.fx.rate_of176(crate::fx::CAR_FIRE176).unwrap_or(16.0) } else { 2.0 }, // fix176
            };
            c.emit += rate * dt;
            while c.emit >= 1.0 {
                c.emit -= 1.0;
                if smoke147_on() {
                    // world147 SMOKE147 (#246): from the hood seam (chassis centre + 0.1 half-height = hood top of the 55 % hood box, GUESSED), not the roof
                    let hood = centre + v.sim.rotation * Vec3::new(0.0, v.chassis.half.y * 0.1, v.chassis.half.z * 0.6);
                    // fix176 SMOKE176 (#246): the retail CarDamage-Smoke / -Fire puffs
                    if crate::fx::smoke176_on() && (burning || (stage == DamageStage::Smoke && crate::fx::retail_smoke176())) && combat.fx.car_puff176(if burning { crate::fx::CAR_FIRE176 } else { crate::fx::CAR_SMOKE176 }, hood, v.sim.velocity) { continue; }
                    combat.fx.engine_smoke147(hood, if stage == DamageStage::Smoke { 0.0 } else { 1.0 }, v.sim.velocity);
                } else {
                combat.fx.smoke_puff(engine, if stage == DamageStage::Smoke { 0.0 } else { 1.0 });
                }
                if burning {
                    combat.fx.flame(engine);
                }
            }
        }
        for at in blasts {
            combat.fx.explosion(at);
            crate::sfx::explosion130("Vehicle", at); // phys130 EXPSND130 (#165)
            let Some(e) = &explosion else { continue };
            let d = (ppos - at).length();
            let hurt = sr_vehdamage::explosion_damage(e, d);
            if hurt > 0.0 {
                combat.ctl.health.health.damage(hurt, sr_gameplay::DeathCause::Explosion);
                log::info!("vehdamage: explosion {d:.1} m from the player: {hurt:.0} damage");
            }
            for c in &mut self.cars {
                let (Some(v), Some(dmg)) = (physics.vehicle(c.id), c.damage.as_mut()) else { continue };
                if dmg.stage() == DamageStage::Wreck {
                    continue;
                }
                let centre = v.sim.position + v.sim.rotation * v.chassis.center;
                let dist = (centre - at).length();
                let mult51 = self.expl_mult51.get(&c.id).copied().unwrap_or(1.0); // mission51b
                let (o, _impulse) = dmg.on_explosion_mult(e, dist, centre - at, centre, mult51);
                if o.effects.iter().any(|x| x.kind == EffectKind::Explosion) {
                    self.pending_explosions.push(centre);
                }
            }
        }
    }

    // crowd22: ambient parked cars (API agreed with traffic22 on COORD22 00:27Z).
    /// Put an asleep, enterable car of type `name` (data + GPU models from TrafficRuntime) at `pos`, facing `yaw`.
    pub fn park(&mut self, physics: &mut PhysicsWorld, name: &str, car: &Car, params: &HandlingParams, pos: Vec3, yaw: f32) -> Option<VehicleId> {
        if !self.catalog.contains_key(name) {
            self.catalog.insert(name.to_string(), CarData { car: car.clone(), params: params.clone(), textures: None });
            self.borrowed.insert(name.to_string());
        }
        let i = self.spawn(physics, name, pos, yaw)?;
        let id = self.cars[i].id;
        self.ambient.push(id);
        Some(id)
    }

    /// Remove a parked car again (false: not an ambient car, or being driven).
    pub fn unpark(&mut self, physics: &mut PhysicsWorld, id: VehicleId) -> bool {
        let Some(ai) = self.ambient.iter().position(|&a| a == id) else { return false };
        let Some(i) = self.cars.iter().position(|c| c.id == id) else { self.ambient.swap_remove(ai); return true };
        if self.driving == Some(i) { return false; }
        self.ambient.swap_remove(ai);
        self.cars.remove(i);
        if let Some(d) = self.driving.as_mut() && *d > i { *d -= 1; }
        physics.remove_vehicle(id);
        true
    }

    /// sr2cars44: F was pressed on foot this frame (an enter is pending, no sequence running).
    pub(crate) fn enter_pending44(&self) -> bool { self.toggle && self.driving.is_none() && self.seq.is_none() }
    /// sr2cars45: swallow this frame's F (the jack pull clip is playing; get-in follows it).
    pub(crate) fn cancel_toggle45(&mut self) { self.toggle = false; }
    /// sr2cars45: open fraction of a front door (side 0 = driver, 1 = passenger) of Drive car `id`.
    pub(crate) fn set_door45(&mut self, id: VehicleId, side: usize, open01: f32) {
        if let Some(c) = self.cars.iter_mut().find(|c| c.id == id) { c.doors_open[side.min(3)] = open01.clamp(0.0, 1.0); /* car142 DOOR142: 2/3 = rear doors */ }
    }
    /// sr2cars44: a Drive-owned car (parked / demo / left behind) is within `radius` of `p`.
    pub(crate) fn car_near44(&self, physics: &PhysicsWorld, p: Vec3, radius: f32) -> bool { self.nearest(physics, p, radius).is_some() }
    /// sr2cars44: take over a moving traffic car: the park() path (borrowed traffic models), then the
    /// traffic car's sim state (position, rotation, velocity, spin, wheels) and its paint carry over.
    pub(crate) fn adopt_moving44(&mut self, physics: &mut PhysicsWorld, name: &str, car: &Car, params: &HandlingParams, sim: sr_vehicle::sim::VehicleSim, paint: [f32; 3]) -> Option<VehicleId> {
        let f = sim.rotation * Vec3::Z;
        let id = self.park(physics, name, car, params, sim.position, f.x.atan2(f.z))?;
        if let Some(v) = physics.vehicle_mut(id) {
            let mut s = sim;
            std::mem::swap(&mut s.params, &mut v.sim.params); // keep the player-car handling / tuning
            std::mem::swap(&mut s.tuning, &mut v.sim.tuning);
            v.sim = s;
            v.asleep = false;
        }
        if let Some(c) = self.cars.iter_mut().find(|c| c.id == id) { c.paint = paint; }
        Some(id)
    }

    /// mission33: physics id of the car the player drives.
    /// veh55 QA: phase of the running enter / exit sequence.
    pub(crate) fn seq_phase55(&self) -> Option<crate::veh_enter::Phase> { self.seq.as_ref().map(|s| s.phase) }
    /// veh55 QA: the most recently added car (id, model).
    pub(crate) fn last_car55(&self) -> Option<(VehicleId, &Car)> { let c = self.spawned55.and_then(|id| self.cars.iter().find(|c| c.id == id)).or(self.cars.last())?; Some((c.id, &self.catalog.get(&c.name)?.car)) }
    /// act145 (#254): vehicle type (vehicles.xtbl name) of the car the player drives.
    pub(crate) fn driving_name145(&self) -> Option<String> { self.driving.and_then(|i| self.cars.get(i)).map(|c| crate::gang178::base178(&c.name).to_owned() /* gang178 */) }
    pub fn driving_id(&self) -> Option<VehicleId> { self.driving.and_then(|i| self.cars.get(i)).map(|c| c.id) }
    /// sr1mis75: mission bot cheat - repair the car the player drives when its hit points fall below `frac` (returns hp before).
    pub fn bot_repair75(&mut self, frac: f32) -> Option<f32> {
        let c = self.driving.and_then(|i| self.cars.get_mut(i))?;
        let d = c.damage.as_mut()?;
        if d.hitpoints >= d.max_hitpoints * frac || d.hitpoints <= 0.0 { return None; }
        let before = d.hitpoints;
        if let Ok(n) = VehicleDamage::new(d.max_hitpoints) { let t = d.tuning.clone(); *d = n; d.tuning = t; }
        Some(before)
    }
    /// trainer184: hit points (current, max) of the car the player drives.
    pub(crate) fn hp184(&self) -> Option<(f32, f32)> { self.driving_id().and_then(|id| self.hp76(id)) }
    /// trainer184: full hit points and an undented body for the driven car. (before, max); None = nothing to repair (or a wreck).
    pub(crate) fn repair184(&mut self) -> Option<(f32, f32)> {
        let c = self.driving.and_then(|i| self.cars.get_mut(i))?;
        let d = c.damage.as_mut()?;
        if d.hitpoints <= 0.0 || (d.hitpoints >= d.max_hitpoints && c.vis.is_none()) { return None; }
        let r = (d.hitpoints, d.max_hitpoints);
        if let Ok(n) = VehicleDamage::new(d.max_hitpoints) { let t = d.tuning.clone(); *d = n; d.tuning = t; }
        c.vis = None; // made new on the next real crash
        c.vis_hits.clear();
        Some(r)
    }
    /// trainer184 QA: the driven car down to `frac` of its hit points.
    pub(crate) fn hurt184(&mut self, frac: f32) -> Option<(f32, f32)> { let id = self.driving_id()?; let max = self.hp76(id)?.1; self.set_hp77(id, None, Some(max * frac)) }
    pub(crate) fn has184(&self, name: &str) -> bool { self.catalog.contains_key(name) }
    /// trainer184: a car of a loaded type on a free spot beside the player (`ty` = its traffic data, None = already in our catalog).
    pub(crate) fn spawn184(&mut self, player: &mut Player, name: &str, ty: Option<(&Car, &HandlingParams)>) -> bool {
        let Some((spot, yaw)) = Self::spawn_spot(player.physics(), player.position(), player.facing()) else { return false };
        match ty {
            Some((car, params)) if name != SPAWN_CAR => self.park(player.physics_mut(), name, car, params, spot, yaw).is_some(),
            _ => self.spawn(player.physics_mut(), name, spot, yaw).is_some(),
        }
    }
    /// sr1mis77: mission script set_max_hit_points (current scaled by the same factor) / set_current_hit_points on car `id`.
    pub fn set_hp77(&mut self, id: VehicleId, max: Option<f32>, cur: Option<f32>) -> Option<(f32, f32)> { // sr1mis77
        let d = self.cars.iter_mut().find(|c| c.id == id)?.damage.as_mut()?;
        if d.hitpoints <= 0.0 { return Some((d.hitpoints, d.max_hitpoints)); }
        if let Some(m) = max.filter(|m| *m > 0.0) { d.hitpoints *= m / d.max_hitpoints.max(1.0); d.max_hitpoints = m; }
        if let Some(c) = cur { d.hitpoints = c.clamp(1.0, d.max_hitpoints); }
        Some((d.hitpoints, d.max_hitpoints))
    }
    /// mission33: car `id` exists / is wrecked.
    pub fn has_car(&self, id: VehicleId) -> bool { self.cars.iter().any(|c| c.id == id) }
    pub fn wrecked_id(&self, id: VehicleId) -> bool { self.cars.iter().any(|c| c.id == id && c.wrecked()) }
    /// act149 (#254 Mayhem): drivable cars (id, retail vehicle name, world position, wrecked). // act149
    pub fn cars149<'a>(&'a self, physics: &'a PhysicsWorld) -> impl Iterator<Item = (u32, &'a str, Vec3, bool)> + 'a { self.cars.iter().filter_map(move |c| physics.vehicle(c.id).map(|v| (c.id.0 as u32, c.name.as_str(), v.sim.position, c.wrecked()))) }
    /// sr1mis76: live hit points (current, max) of car `id` (vehdamage), None before its damage tables are in.
    pub fn hp76(&self, id: VehicleId) -> Option<(f32, f32)> { self.cars.iter().find(|c| c.id == id).and_then(|c| c.damage.as_ref()).map(|d| (d.hitpoints, d.max_hitpoints)) } // sr1mis76
    /// Parked cars not taken by the player.
    pub fn ambient_ids(&self) -> &[VehicleId] { &self.ambient }

    /// Draw the cars whose models are borrowed from the traffic runtime.
    pub fn instances_borrowed<'a>(&'a self, physics: &PhysicsWorld, models: &'a HashMap<String, CarModels>) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        for c in self.cars.iter().filter(|c| self.borrowed.contains(&c.name) && !self.models.contains_key(&c.name)) {
            let (Some(m), Some(v)) = (models.get(&c.name), physics.vehicle(c.id)) else { continue };
            let car = Mat4::from_rotation_translation(v.sim.rotation, v.sim.position);
            self.push_body(&mut out, c, m, car); // veh27: doors swing open
            for (wi, rest, model) in &m.wheels {
                let t = car * Mat4::from(v.sim.wheel_offset(*wi)) * *rest;
                out.push(EntityInstance { model, transform: t, palette: None, paint: c.paint });
            }
        }
        out
    }

    /// veh27: the body, or the door-less body + swung doors while a front door is open.
    fn push_body<'a>(&self, out: &mut Vec<EntityInstance<'a>>, c: &'a DriveCar, m: &'a CarModels, car: Mat4) {
        // car33: a damaged car draws its own dented copy (doors swing inside it).
        if let Some(dm) = c.vis.as_ref().and_then(|v| v.model()) {
            out.push(EntityInstance { model: dm, transform: car, palette: None, paint: c.paint });
            if let (true, Some(s)) = (steerwhl173_on(), m.steer173.as_ref()) { // fix173: the dented copy has no steering wheel (wheel173_body)
                let a = if self.driving.is_some_and(|i| self.cars.get(i).is_some_and(|d| std::ptr::eq(d, c))) { self.steer.clamp(-1.0, 1.0) * WHEEL173_MAX } else { 0.0 };
                out.push(EntityInstance { model: &s.wheel, transform: car * Mat4::from_translation(s.pivot) * Mat4::from_quat(Quat::from_axis_angle(s.axis, a)), palette: None, paint: c.paint });
            }
            return;
        }
        let open = c.doors_open.iter().any(|d| *d > 1e-3); // car142 DOOR142: + rear doors
        if let (true, Some(nb), Some(d)) = (open, m.nodoor.as_ref(), self.catalog.get(&c.name)) {
            out.push(EntityInstance { model: nb, transform: car, palette: None, paint: c.paint });
            let geo = crate::veh_enter::doors142(&d.car); // car142 DOOR142: + rear doors (was front_doors)
            for (part, dm) in &m.doors {
                if let Some((k, g)) = geo.iter().find(|g| g.1.part == *part) {
                    let f = c.doors_open[(*k).min(3)];
                    out.push(EntityInstance { model: dm, transform: car * g.transform(f), palette: None, paint: c.paint });
                }
            }
            if let (true, Some(s)) = (steerwhl173_on(), m.steer173.as_ref()) { // fix173: the door-less body has no steering wheel
                let a = if self.driving.is_some_and(|i| self.cars.get(i).is_some_and(|d| std::ptr::eq(d, c))) { self.steer.clamp(-1.0, 1.0) * WHEEL173_MAX } else { 0.0 };
                out.push(EntityInstance { model: &s.wheel, transform: car * Mat4::from_translation(s.pivot) * Mat4::from_quat(Quat::from_axis_angle(s.axis, a)), palette: None, paint: c.paint });
                static L173: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if L173.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 600 == 0 { log::info!("wheel173: {} door-less body + wheel, angle {:.2} rad", c.name, a); }
            }
            return;
        }
        if let (true, Some(s)) = (steerwhl173_on(), m.steer173.as_ref()) && self.driving.is_some_and(|i| self.cars.get(i).is_some_and(|d| std::ptr::eq(d, c))) {
            // fix173 STEERWHL173 (#205): the driven car's steering wheel turns with the steer (> 0 = left)
            out.push(EntityInstance { model: &s.nowheel, transform: car, palette: None, paint: c.paint });
            let w = car * Mat4::from_translation(s.pivot) * Mat4::from_quat(Quat::from_axis_angle(s.axis, self.steer.clamp(-1.0, 1.0) * WHEEL173_MAX));
            out.push(EntityInstance { model: &s.wheel, transform: w, palette: None, paint: c.paint });
            static L173: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if L173.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 600 == 0 { log::info!("wheel173: {} driven, steer {:.2} -> wheel {:.2} rad", c.name, self.steer, self.steer.clamp(-1.0, 1.0) * WHEEL173_MAX); }
            return;
        }
        out.push(EntityInstance { model: &m.body, transform: car, palette: None, paint: c.paint });
    }

    /// Cars to draw this frame.
    pub fn instances<'a>(&'a self, physics: &PhysicsWorld) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        for c in &self.cars {
            let (Some(m), Some(v)) = (self.models.get(&c.name), physics.vehicle(c.id)) else { continue };
            let car = Mat4::from_rotation_translation(v.sim.rotation, v.sim.position);
            self.push_body(&mut out, c, m, car); // veh27: doors swing open
            for (wi, rest, model) in &m.wheels {
                let t = car * Mat4::from(v.sim.wheel_offset(*wi)) * *rest;
                out.push(EntityInstance { model, transform: t, palette: None, paint: c.paint });
            }
        }
        out
    }

    /// audio12: what the sound runtime needs about the driven car (engine, tyres, crashes).
    pub fn audio_state(&self, physics: &PhysicsWorld, keys: &HashSet<KeyCode>) -> Option<crate::sfx::CarAudio> {
        let c = self.cars.get(self.driving?)?;
        let v = physics.vehicle(c.id)?;
        let k = DriveKeys::from_keys(keys);
        let impact = v.impacts.iter().filter(|i| i.normal.y.abs() < 0.6).map(|i| i.speed).fold(0.0, f32::max);
        Some(crate::sfx::CarAudio {
            name: crate::gang178::base178(&c.name).to_owned() /* gang178 */, pos: v.sim.position, vel: v.sim.velocity, fwd: v.sim.forward(), rpm: v.sim.rpm, min_rpm: v.sim.params.engine.min_rpm,
            throttle: k.controls().throttle, handbrake: k.handbrake, impact, wheels_down: v.sim.wheels.iter().filter(|w| w.contact).count(),
        })
    }

    /// sr1qa75: HEAD75 - world transform + model of the driven car (its lights are on at night).
    pub fn lit_car75(&self, physics: &PhysicsWorld) -> Option<(Mat4, &Car)> {
        let c = self.cars.get(self.driving?)?;
        let v = physics.vehicle(c.id)?;
        Some((Mat4::from_rotation_translation(v.sim.rotation, v.sim.position), &self.catalog.get(&c.name)?.car))
    }

    /// The car being driven: (position, speed m/s).
    pub fn car_state(&self, physics: &PhysicsWorld) -> Option<(Vec3, f32)> {
        let v = physics.vehicle(self.cars.get(self.driving?)?.id)?;
        Some((v.sim.position, v.sim.velocity.length()))
    }

    /// follow128 CAR128 (#62): the player's Drive car (id, 0 getting in / 1 seated / 2 getting out, player seat side) and the
    /// Drive cars (id, world transform, car data, velocity, front doors open) for party members getting in / riding along.
    pub(crate) fn car128_in<'a>(&'a self, physics: &PhysicsWorld) -> crate::mission::actors::In128<'a> {
        let player = if let Some(s) = &self.seq {
            self.cars.get(s.car).map(|c| (c.id, if s.exit { 2u8 } else { 0u8 }, s.seat.side))
        } else {
            self.driving.and_then(|i| self.cars.get(i)).map(|c| (c.id, 1u8, self.seat_side))
        };
        let cars = self.cars.iter().filter_map(|c| {
            let v = physics.vehicle(c.id)?;
            let car = &self.catalog.get(&c.name)?.car;
            Some((c.id, Mat4::from_rotation_translation(v.sim.rotation, v.sim.position), car, v.sim.velocity, [c.doors_open[0], c.doors_open[1]])) // car142: front doors
        }).collect();
        crate::mission::actors::In128 { player, cars }
    }
}

impl Drive {
    /// homie145 QA (BOARD145): another car like the player's at `pos`; dent the player's car (its drawn copy is the damaged one).
    pub(crate) fn qa_spawn145(&mut self, physics: &mut PhysicsWorld, pos: Vec3, yaw: f32) -> bool {
        let Some(n) = self.driving.and_then(|i| self.cars.get(i)).map(|c| c.name.clone()) else { return false };
        self.spawn(physics, &n, pos, yaw).is_some()
    }
    pub(crate) fn qa_dent145(&mut self, physics: &PhysicsWorld) {
        let Some(c) = self.driving.and_then(|i| self.cars.get_mut(i)) else { return };
        let Some(v) = physics.vehicle(c.id) else { return };
        c.vis_hits.push((v.sim.rotation * Vec3::NEG_Z, 7.0, v.sim.position + v.sim.rotation * Vec3::Z * 2.2));
    }

    /// motion14: move-script `car` command: wait for the car data + parked cars (like --drive), then get
    /// into the nearest car within 30 m (or a spawned one). Returns true when driving.
    pub fn script_enter(&mut self, player: &mut Player, ents: &mut entities::Entities, camera: &mut FlyCamera, world: &crate::world::World, renderer: &mut Renderer) -> bool {
        let none = HashSet::new();
        let t0 = std::time::Instant::now();
        while t0.elapsed().as_secs() < 120 {
            player.frame(&none, 0.0, camera, world, renderer);
            self.frame(&none, 0.0, camera, player, ents, renderer);
            let parked_done = self.parked.is_empty() && (!ents.demo_done() || self.rx.is_none() || !self.cars.is_empty());
            if self.rx.is_none() && parked_done {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        if let Some(q) = crate::vehspd127::parse() { // drive127 QA (#122): spawn the asked car at the start pose
            let (s, y, name) = (q.start, q.yaw0(), q.name.clone());
            let g = player.physics().raycast_static(s + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(s, |h| h.point);
            if let Some(i) = self.spawn(player.physics_mut(), &name, g, y) {
                let ok = self.enter_idx(player, i);
                log::info!("drive127 qa: {name} spawned at {g:.1?} yaw {:.1} deg, entered {ok}", y.to_degrees());
                self.qa127 = Some(q);
                return ok;
            }
            log::info!("drive127 qa: spawn of {name} failed (catalog {})", self.catalog.contains_key(&name));
        }
        self.enter(player, 30.0)
    }

    /// motion14: driven car (position, forward speed m/s, heading degrees) for the move-script csv.
    pub fn car_pose(&self, physics: &PhysicsWorld) -> Option<(Vec3, f32, f32)> {
        let v = physics.vehicle(self.cars.get(self.driving?)?.id)?;
        let f = v.sim.rotation * Vec3::Z;
        Some((v.sim.position, v.sim.forward_speed(), f.x.atan2(f.z).to_degrees()))
    }
}

/// `--screenshot --drive`: after the walk-mode wait, take over the parked
/// demo cars, get into the nearest one (or a spawned car) and drive forward
/// for 3 s, leaving the chase camera behind it.
pub fn screenshot_drive(
    drive: &mut Drive,
    player: &mut Player,
    ents: &mut entities::Entities,
    camera: &mut FlyCamera,
    world: &crate::world::World,
    renderer: &mut Renderer,
) {
    let dt = 1.0 / 30.0;
    let none = HashSet::new();
    let t0 = std::time::Instant::now();
    // Car data loaded and the parked cars adopted (or nothing to adopt).
    while t0.elapsed().as_secs() < 120 {
        player.frame(&none, dt, camera, world, renderer);
        drive.frame(&none, dt, camera, player, ents, renderer);
        let parked_done = drive.parked.is_empty() && (!ents.demo_done() || drive.rx.is_none() || !drive.cars.is_empty());
        if drive.rx.is_none() && parked_done {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    drive.frame(&none, dt, camera, player, ents, renderer);
    if !drive.enter(player, 30.0) {
        log::warn!("drive screenshot: could not get into a car");
        return;
    }
    let throttle: HashSet<KeyCode> = [KeyCode::KeyW].into_iter().collect();
    for _ in 0..(3.0 / dt) as usize {
        player.frame(&none, dt, camera, world, renderer);
        drive.frame(&throttle, dt, camera, player, ents, renderer);
        ents.update(dt, player, renderer);
    }
    // Let the chase camera settle with the car still rolling.
    for _ in 0..10 {
        drive.frame(&none, dt, camera, player, ents, renderer);
    }
    match drive.car_state(player.physics()) {
        Some((p, s)) => log::info!("drive screenshot: car at {p:?}, {:.0} km/h, camera {:?}", s * 3.6, camera.pos),
        None => log::warn!("drive screenshot: no car"),
    }
}

/// vehdamage: `--wreck-demo <smoke|fire|wreck>` (with `--screenshot`): after
/// the walk-mode wait, shoot the nearest parked car into that damage stage,
/// let it smoke / burn for a moment and frame it with the camera.
#[allow(clippy::too_many_arguments)]
pub fn screenshot_wreck(
    stage: &str,
    drive: &mut Drive,
    player: &mut Player,
    ents: &mut entities::Entities,
    combat: &mut crate::combat::Combat,
    peds: &mut crate::peds::Peds,
    camera: &mut FlyCamera,
    world: &crate::world::World,
    renderer: &mut Renderer,
) {
    let dt = 1.0 / 30.0;
    let none = HashSet::new();
    let t0 = std::time::Instant::now();
    let input = crate::combat::CombatInput::default;
    // Cars adopted, damage tables and fx textures in.
    while t0.elapsed().as_secs() < 120 {
        player.frame(&none, dt, camera, world, renderer);
        drive.frame(&none, dt, camera, player, ents, renderer);
        combat.update(dt, input(), player, camera, ents, peds, renderer);
        drive.apply_damage(dt, &[], player, combat);
        let ready = drive.rx.is_none() && drive.parked.is_empty() && !drive.cars.is_empty() && drive.cars.iter().all(|c| c.damage.is_some());
        if ready && combat.loaded() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    let Some(i) = drive.nearest(player.physics(), player.position(), 40.0) else {
        log::warn!("wreck demo: no car near the player");
        return;
    };
    let Some((centre, half, rot)) = player.physics().vehicle(drive.cars[i].id).map(|v| (v.sim.position + v.sim.rotation * v.chassis.center, v.chassis.half, v.sim.rotation)) else { return };
    let hp = drive.cars[i].damage.as_ref().map_or(1000.0, |d| d.max_hitpoints);
    let frac = match stage {
        "smoke" => 0.45,
        "fire" => 0.8,
        _ => 1.05,
    };
    drive.apply_damage(dt, &[(centre, hp * frac)], player, combat);
    let secs = if stage == "wreck" { 0.5 } else { 2.0 };
    for _ in 0..(secs / dt) as usize {
        player.frame(&none, dt, camera, world, renderer);
        drive.frame(&none, dt, camera, player, ents, renderer);
        combat.update(dt, input(), player, camera, ents, peds, renderer);
        drive.apply_damage(dt, &[], player, combat);
    }
    // Front quarter view of the engine (the car's +Z end), where smoke and fire start.
    let fwd = rot * Vec3::Z;
    let right = rot * Vec3::X;
    camera.pos = centre + fwd * (half.z + 5.5) + right * 3.5 + Vec3::Y * 2.2;
    camera.look_at(centre + fwd * half.z * 0.5 + Vec3::Y * 0.8);
    renderer.set_particles(camera.pos, &combat.fx.cards());
    let d = drive.cars[i].damage.as_ref();
    log::info!(
        "wreck demo: {} {stage}: {:.0}/{hp:.0} hp, stage {:?}, particles {}, player health {:.2}",
        drive.cars[i].name,
        d.map_or(0.0, |d| d.hitpoints),
        d.map(|d| d.stage()),
        combat.fx.len(),
        combat.ctl.health.health.fraction()
    );
}

/// life153 FALL153 (#281 USER s152 'a car drove up something and then glitched THROUGH the ground'): diagnostics for the
/// driven car. Under the ground = tyre bottoms > 0.35 m below the first static surface found from 1.6 m above the chassis
/// centre and the centre not above it (same rule as the fall153 tests). Logs the start (with the car state), every 0.5 s
/// while it lasts, and the end. One extra static ray per frame. STILWATER_FALL153_DIAG=0 = off.
static FALL153_T: std::sync::Mutex<(f32, f32, u32)> = std::sync::Mutex::new((0.0, 0.0, 0));
pub(crate) fn fall153_sunk(physics: &PhysicsWorld, id: VehicleId) -> Option<(f32, f32, f32)> {
    let v = physics.vehicle(id)?;
    let s = &v.sim;
    let c = s.position + s.rotation * v.chassis.center;
    let wb = s.wheels.iter().map(|w| (s.position + s.rotation * (w.mount + Vec3::Y * (w.axle.spring_length.max(0.05) * 0.5 - w.radius))).y).fold(f32::MAX, f32::min);
    let top = physics.raycast_static(c + Vec3::Y * 1.6, Vec3::NEG_Y, 6.0)?;
    (top.normal.y.abs() > 0.7 && wb < top.point.y - 0.35 && c.y < top.point.y + 0.2).then_some((top.point.y, wb, c.y))
}
fn fall153_diag(physics: &PhysicsWorld, id: VehicleId, dt: f32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_FALL153_DIAG").map_or(true, |v| v.trim() != "0")) { return; }
    let Ok(mut st) = FALL153_T.lock() else { return };
    let Some(v) = physics.vehicle(id) else { return };
    match fall153_sunk(physics, id) {
        Some((gy, wb, cy)) => {
            st.0 += dt;
            st.1 += dt;
            if st.0 <= dt * 1.01 || st.1 >= 0.5 {
                st.1 = 0.0;
                if st.0 <= dt * 1.01 { st.2 += 1; }
                let s = &v.sim;
                log::warn!(
                    "fall153: driven car UNDER THE GROUND #{} for {:.2} s at ({:.2},{:.2},{:.2}): surface y {gy:.2}, tyre bottoms {wb:.2}, centre {cy:.2}, up.y {:.2}, v ({:.1},{:.1},{:.1}), wheels on ground {}, frozen {} asleep {}, impacts {:?}",
                    st.2, st.0, s.position.x, s.position.y, s.position.z, s.up().y, s.velocity.x, s.velocity.y, s.velocity.z,
                    s.wheels.iter().filter(|w| w.contact).count(), v.frozen, v.asleep,
                    v.impacts.iter().map(|i| (format!("{:.1}", i.speed), format!("{:.2?}", i.normal), i.other.is_some())).collect::<Vec<_>>()
                );
            }
        }
        None => {
            if st.0 > 0.0 {
                log::warn!("fall153: driven car back above the ground after {:.2} s at ({:.2},{:.2},{:.2})", st.0, v.sim.position.x, v.sim.position.y, v.sim.position.z);
            }
            st.0 = 0.0;
            st.1 = 0.0;
        }
    }
}

// ---------------------------------------------------------------- loading

pub(crate) fn load_car_data(packs: &PackSet, tables: &sr_tables::TableSet, name: &str, textures: bool) -> anyhow::Result<CarData> {
    let (name, _variant178) = crate::gang178::variant178(name); // gang178: 'car@variant'
    let params = HandlingParams::get(tables, name).map_err(|e| anyhow::anyhow!("handling: {e}"))?;
    if textures {
        let l = entities::load_car(packs, name)?;
        return Ok(CarData { car: l.car, params, textures: Some(l.textures) });
    }
    let data = packs.read(&format!("{name}.car_xbox2")).map_err(|e| anyhow::anyhow!("read: {e}"))?;
    let car = crate::carvar150::build(packs.read(&format!("{name}.xtbl")).ok(), name, &data).map_err(|e| anyhow::anyhow!("parse: {e}"))?; // rend150 CARVAR150
    Ok(CarData { car, params, textures: None })
}

/// Part indices that move with each wheel: the wheel part, its hubs and
/// everything parented below them. Returned per wheel index.
pub(crate) fn wheel_parts(car: &Car) -> Vec<Vec<usize>> { // car33: pub(crate)
    let mut owner: Vec<Option<usize>> = vec![None; car.parts.len()];
    for (wi, w) in car.wheels.iter().enumerate() {
        for &p in std::iter::once(&w.part).chain(&w.hubs) {
            if let Some(o) = owner.get_mut(p) {
                *o = Some(wi);
            }
        }
    }
    // Children inherit their parent's wheel (parents come first or not: iterate to a fixpoint).
    for _ in 0..8 {
        let mut changed = false;
        for (i, p) in car.parts.iter().enumerate() {
            if owner[i].is_none()
                && let Some(w) = p.parent.and_then(|q| owner.get(q).copied().flatten())
            {
                owner[i] = Some(w);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut out = vec![Vec::new(); car.wheels.len()];
    for (i, o) in owner.iter().enumerate() {
        if let Some(w) = o
            && car.parts[i].visible
        {
            out[*w].push(i);
        }
    }
    out
}

pub(crate) fn upload(renderer: &mut Renderer, d: &mut CarData) -> Option<CarModels> { // adopt7: pub(crate)
    if diag55() && let Some(tx) = d.textures.as_ref() { door_texels55(&d.car, tx); } // veh55
    let textures = d.textures.take().map(|t| entities::upload_textures(renderer, t)).unwrap_or_default();
    let car = &d.car;
    let wheels = wheel_parts(car);
    let on_wheel: HashSet<usize> = wheels.iter().flatten().copied().collect();
    let mut body = car.body.clone();
    for (i, p) in car.parts.iter().enumerate() {
        if p.visible && !on_wheel.contains(&i) {
            let mut g = p.geometry.clone();
            g.transform(&p.world);
            body.append(&g);
        }
    }
    let body = model(renderer, car, &car.name, &body)?;
    let mut wm = Vec::new();
    for (wi, parts) in wheels.iter().enumerate() {
        for &pi in parts {
            let p = &car.parts[pi];
            if p.geometry.indices.is_empty() {
                continue;
            }
            if let Some(m) = model(renderer, car, &format!("{}#wheel{wi}.{pi}", car.name), &p.geometry) {
                wm.push((wi, Mat4::from(p.world), m));
            }
        }
    }
    // veh27: door models
    let (mut nodoor, mut doors) = (None, Vec::new());
    if let Some((nb, dg)) = door_split(car, &on_wheel) {
        let nb = if steerwhl173_on() { wheel173_split(car, &nb).map(|x| x.0).unwrap_or(nb) } else { nb }; // fix173: door-less body without the steering wheel
        nodoor = model(renderer, car, &format!("{}#nodoor", car.name), &nb);
        for (part, g) in &dg {
            if let Some(m) = model(renderer, car, &format!("{}#door{part}", car.name), g) {
                doors.push((*part, m));
            }
        }
    }
    log::info!("drive: uploaded {} ({} wheel models, {} door models)", car.name, wm.len(), doors.len());
    // fix173 STEERWHL173 (#205): split steering wheel (no body here: rebuilt from the parts like prepare_car)
    let steer173 = if steerwhl173_on() {
        let mut bg = car.body.clone();
        for (i, p) in car.parts.iter().enumerate() { if p.visible && !on_wheel.contains(&i) { let mut g = p.geometry.clone(); g.transform(&p.world); bg.append(&g); } }
        wheel173_split(car, &bg).and_then(|(nw, wh, pivot, axis)| Some(Steer173 { nowheel: model(renderer, car, &format!("{}#nowheel173", car.name), &nw)?, wheel: model(renderer, car, &format!("{}#wheel173", car.name), &wh)?, pivot, axis }))
    } else { None };
    Some(CarModels { body, wheels: wm, _textures: textures, nodoor, doors, steer173 })
}

/// traffic16: a car type made ready for the GPU on a loader thread (textures decoded + mipped,
/// body/wheel vertices built); `CarUpload` then uploads it a piece per frame.
pub(crate) struct CarPrep {
    pub(crate) name: String,
    pub(crate) car: Car,
    pub(crate) params: HandlingParams,
    textures: Vec<sr_render::TextureData>,
    /// (wheel index + rest transform for wheel parts, model name, vertices, indices, draws); body first.
    meshes: Vec<(MeshKind, String, Vec<ModelVertex>, Vec<u32>, Vec<EntityDraw>)>, // veh27: MeshKind
}

/// traffic16: CPU half of `upload` (call on a worker thread).
pub(crate) fn prepare_car(name: &str, mut d: CarData) -> CarPrep {
    let textures = d
        .textures
        .take()
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.w > 0 && t.h > 0 && t.rgba.len() == (t.w * t.h * 4) as usize)
        .map(|t| sr_render::TextureData::from_rgba_auto(&t.name, t.w, t.h, t.rgba)) // cars25: tgn -> Rg8
        .collect();
    let car = &d.car;
    let wheels = wheel_parts(car);
    let on_wheel: HashSet<usize> = wheels.iter().flatten().copied().collect();
    let mut body = car.body.clone();
    for (i, p) in car.parts.iter().enumerate() {
        if p.visible && !on_wheel.contains(&i) {
            let mut g = p.geometry.clone();
            g.transform(&p.world);
            body.append(&g);
        }
    }
    let mut meshes = Vec::new();
    let (v, dr) = model_data(car, &body);
    meshes.push((MeshKind::Body, car.name.clone(), v, body.indices.clone(), dr));
    if steerwhl173_on() && let Some((nw, wh, pivot, axis)) = wheel173_split(car, &body) { // fix173 STEERWHL173 (#205)
        let (v, dr) = model_data(car, &nw);
        meshes.push((MeshKind::NoWheel173, format!("{}#nowheel173", car.name), v, nw.indices.clone(), dr));
        let (v, dr) = model_data(car, &wh);
        meshes.push((MeshKind::Wheel173(pivot, axis), format!("{}#wheel173", car.name), v, wh.indices.clone(), dr));
    }
    for (wi, parts) in wheels.iter().enumerate() {
        for &pi in parts {
            let p = &car.parts[pi];
            if p.geometry.indices.is_empty() {
                continue;
            }
            let (v, dr) = model_data(car, &p.geometry);
            meshes.push((MeshKind::Wheel(wi, Mat4::from(p.world)), format!("{}#wheel{wi}.{pi}", car.name), v, p.geometry.indices.clone(), dr));
        }
    }
    // veh27: door models
    if let Some((nb, dg)) = door_split(car, &on_wheel) {
        let nb = if steerwhl173_on() { wheel173_split(car, &nb).map(|x| x.0).unwrap_or(nb) } else { nb }; // fix173: door-less body without the steering wheel (push_body draws it)
        let (v, dr) = model_data(car, &nb);
        meshes.push((MeshKind::NoDoor, format!("{}#nodoor", car.name), v, nb.indices.clone(), dr));
        for (part, g) in dg {
            let (v, dr) = model_data(car, &g);
            meshes.push((MeshKind::Door(part), format!("{}#door{part}", car.name), v, g.indices.clone(), dr));
        }
    }
    CarPrep { name: name.to_string(), car: d.car, params: d.params, textures, meshes }
}

/// traffic16: main-thread half: one texture / model per `step` call until done.
pub(crate) struct CarUpload {
    prep: CarPrep,
    tex: Vec<Arc<GpuTexture>>,
    next_tex: usize,
    next_mesh: usize,
    body: Option<GpuModel>,
    wheels: Vec<(usize, Mat4, GpuModel)>,
    failed: bool,
    nodoor: Option<GpuModel>,      // veh27
    doors: Vec<(usize, GpuModel)>, // veh27
    nowheel173: Option<GpuModel>,  // fix173
    wheel173: Option<(GpuModel, Vec3, Vec3)>, // fix173
}

impl CarUpload {
    pub(crate) fn new(prep: CarPrep) -> Self {
        Self { prep, tex: Vec::new(), next_tex: 0, next_mesh: 0, body: None, wheels: Vec::new(), failed: false, nodoor: None, doors: Vec::new(), nowheel173: None, wheel173: None }
    }
    /// Upload pieces until `budget` is spent (at least one piece). Returns true when everything is up.
    pub(crate) fn step(&mut self, renderer: &mut Renderer, budget: std::time::Duration) -> bool {
        let t0 = std::time::Instant::now();
        loop {
            if self.next_tex < self.prep.textures.len() {
                self.tex.push(renderer.upload_texture(&self.prep.textures[self.next_tex]));
                self.next_tex += 1;
            } else if self.next_mesh < self.prep.meshes.len() {
                let (wheel, name, v, i, d) = &self.prep.meshes[self.next_mesh];
                let m = renderer.upload_model(name, v, i, d);
                match (wheel, m) {
                    (MeshKind::Body, Some(m)) => self.body = Some(m),
                    (MeshKind::Body, None) => self.failed = true,
                    (MeshKind::Wheel(wi, rest), Some(m)) => self.wheels.push((*wi, *rest, m)),
                    (MeshKind::NoDoor, Some(m)) => self.nodoor = Some(m),
                    (MeshKind::Door(part), Some(m)) => self.doors.push((*part, m)),
                    (MeshKind::NoWheel173, Some(m)) => self.nowheel173 = Some(m), // fix173
                    (MeshKind::Wheel173(pv, ax), Some(m)) => self.wheel173 = Some((m, *pv, *ax)), // fix173
                    (_, None) => {}
                }
                self.next_mesh += 1;
            } else {
                return true;
            }
            if self.failed || t0.elapsed() >= budget {
                return self.failed;
            }
        }
    }
    /// The finished car type (None if the body failed to upload).
    pub(crate) fn finish(self) -> Option<(String, Car, HandlingParams, CarModels)> {
        let body = self.body?;
        log::info!("traffic16: uploaded {} ({} wheel models, {} textures)", self.prep.name, self.wheels.len(), self.tex.len());
        let steer173 = match (self.nowheel173, self.wheel173) { (Some(nowheel), Some((wheel, pivot, axis))) => Some(Steer173 { nowheel, wheel, pivot, axis }), _ => None }; // fix173
        Some((self.prep.name, self.prep.car, self.prep.params, CarModels { body, wheels: self.wheels, _textures: self.tex, nodoor: self.nodoor, doors: self.doors, steer173 }))
    }
}

/// traffic16: vertices + draws of one rigid model (CPU only).
pub(crate) fn model_data(car: &Car, geo: &Geometry) -> (Vec<ModelVertex>, Vec<EntityDraw>) {
    let n = geo.positions.len();
    let vertices: Vec<ModelVertex> = (0..n)
        .map(|i| ModelVertex {
            pos: geo.positions[i],
            normal: geo.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]),
            uv: geo.uvs.get(i).copied().unwrap_or_default(),
            uv1: geo.uvs1.get(i).copied().unwrap_or_default(),
            uv2: geo.uvs2.get(i).copied().unwrap_or_default(), // car131c DCL2131
        })
        .collect();
    let draws: Vec<EntityDraw> = geo
        .draws
        .iter()
        .map(|&(first, count, mat)| {
            let m = mat as usize;
            let diffuse = car.diffuse_texture(m).map(str::to_ascii_lowercase);
            let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
            let glass = diffuse.is_none()
                && (shader == sr_vehicle::material::WINDOW_SHADER
                    || shader == sr_vehicle::material::MIRROR_SHADER
                    || car.materials.get(m).is_some_and(|x| x.texture(sr_vehicle::material::DIFFUSE).is_none()));
            // tex18: generic customization liveries (`Dcl_Squarechecks`, `Dcl_Flame1`, `Dcl_Ripp1`,
            // `Dcl_StripesX2`... shared by many car pegs) sit in the body's Decal_Map_1 slot as the
            // garage default; ambient/parked retail cars show the plain paint (other bodies use
            // `Dcl_BLANK`). car_4dr_standard02's Dcl_Squarechecks (black squares, opaque) was the
            // user's green/black "brick" car. Model-specific decals (`Dcl_car2drStd02_1`, taxi
            // logos `JT_cab_*`) stay. GUESSED rule from tests/tex18_cars.rs (sr-vehicle).
            let livery_off = std::env::var_os("STILWATER_TEX18_OLD").is_none()
                && car.decal_texture(m).is_some_and(|n| { let n = n.to_ascii_lowercase(); n.starts_with("dcl_") && !n.contains("car") });
            EntityDraw {
                first,
                count,
                shade: if glass { EntityShade::Glass } else { EntityShade::Lit },
                texture: diffuse.clone(),
                second: decal130(car.decal_texture(m).map(str::to_ascii_lowercase).filter(|_| !livery_off)), // car130
                tint: car_tint(car, m, diffuse.is_none(), glass), // look26
                paint: car_paint(car, m), // look26
                alpha_cutoff: if diffuse.is_some() { 0.3 } else { 0.0 },
                ..car_layers(car, m, glass)
            }
        })
        .collect();
    (vertices, draws)
}

/// car130 DECAL130 (#170 #163): car Decal_Map_1 drawn only inside uv1 0..1 (sr-render CLAMP122 = decal amount 3, outside transparent).
/// Retail car decal uv1 spans far outside 0..1 (SR1 car_4dr_police01 MAT 5 JT_copnum_4 uv1 -2.3..4.1, 50 of 66 tris fully outside;
/// taxi01 logo2 -5.5..1.5) and every SR1 decal texture has a 100 % transparent border (VERIFIED test car130_uv, job 13110) = retail
/// clamp addressing; our wrap sampler repeated them ('4444', 'POLICEPOLICE', 3x 'TSS TAXIS', wood bands). STILWATER_DECAL130=0 = old.
pub(crate) fn decal130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DECAL130").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn decal130(name: Option<String>) -> Option<String> {
    match name { Some(n) if decal130_on() && !n.starts_with("clamp79:") && !n.starts_with(sr_render::entity::CLAMP122) => Some(format!("{}{n}", sr_render::entity::CLAMP122)), x => x }
}

/// car131c DCL2131 (#170 rest): SR1 car Decal_Map_2 (material slot 0x5c9ff0a8: police JT_copnum_9 2nd unit digit / JT_copbdg1 badge,
/// taxi JT_cab_call2 call number) was never drawn. It rides in EntityDraw::spec with the sr-render DCL2_131 prefix (the SR1 paint
/// materials that carry it have no Specular slot, VERIFIED police01 job 13125) and is sampled on ModelVertex::uv2 = vertex +0x1C
/// (GUESSED UV set), clamp border like DECAL130. Dcl_BLANK and the generic `dcl_*` garage liveries (tex18 rule) are skipped.
/// STILWATER_DCL2131=0 = old (not drawn).
pub(crate) fn dcl2_131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DCL2131").map_or(true, |v| v.trim() != "0"))
}
fn dcl2_131(car: &Car, m: usize) -> Option<String> {
    if !dcl2_131_on() { return None; }
    let n = car.slot_texture(m, 0x5c9f_f0a8)?.to_ascii_lowercase();
    if n.starts_with("dcl_") && !n.contains("car") { return None; } // Dcl_BLANK + generic liveries
    Some(format!("{}{n}", sr_render::entity::DCL2_131))
}

/// cars25: the retail car material layers we used to drop: normal map, spec mask, dirt
/// mask + dirt pattern (all on uv0, VERIFIED layouts with tests/cars25_uv.rs) and the kind
/// of gloss (body paint / spec-mapped trim / plain trim).
/// world119 GLASS119 (SR1_ISSUES #43): SR2 car glass in the SR1 world gets the carlook118-style dimmed / capped
/// reflection (sr-render fs_entity_glass, flag car_spec.w = 2). STILWATER_GLASS119=0 = old.
pub(crate) fn glass119_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GLASS119").map_or(true, |v| v.trim() != "0"))
}

/// car139 GLASS139 switch (see car_layers). STILWATER_GLASS139=0 = old generic SR1 car glass.
pub(crate) fn glass139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GLASS139").map_or(true, |v| v.trim() != "0"))
}
/// rend150 GLASS150 (#204): car glass reflects our open-sky stand-in at 0.35 (entity.wgsl fs_entity_glass). STILWATER_GLASS150=0 = old.
fn glass150_flag() -> f32 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var("STILWATER_GLASS150").map_or(true, |v| v.trim() != "0")) { 3.0 } else { 2.0 }
}
const GLASS139_K: (f32, f32) = (0.15, 0.8); // GUESSED reflection weight face-on / grazing
pub(crate) fn car_layers(car: &Car, m: usize, glass: bool) -> EntityDraw {
    use sr_vehicle::material::*;
    let lower = |s: Option<&str>| s.map(str::to_ascii_lowercase);
    let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
    let paint = shader == PAINT_SHADER || shader == PAINT2_SHADER;
    let spec = lower(car.slot_texture(m, SPECULAR));
    let k = |m: usize, h: u32| car.constant(m, h).unwrap_or(0.0); // look26
    let kind = if glass { 0.0 } else if paint { 1.0 } else if spec.is_some() || shader == LENS_SHADER { 2.0 } else { 3.0 };
    // carlook118: one log line per car body paint material (SR1 look26 vs SR2 PAINT73 reflection constants) for the #28 comparison.
    if paint {
        static SEEN118: std::sync::Mutex<Vec<(String, usize)>> = std::sync::Mutex::new(Vec::new());
        if let Ok(mut s) = SEEN118.lock() && !s.iter().any(|(n, i)| *i == m && *n == car.name) {
            s.push((car.name.clone(), m));
            log::info!("carlook118 paint {} m{} sr2 {} refl {:.2} fres {:.2}/{:.2} specA {:.2} specP {:.2} p73 {:?} base {:?}", car.name, m,
                constant4(car, m, crate::sr2_assets::SR2_PAINT73).is_some(), k(m, 0x70a9_3eef), k(m, 0xe4d8_120b), k(m, 0x04b1_6387), k(m, 0x73a6_2825), k(m, 0x08cc_10ef),
                constant4(car, m, crate::sr2_assets::SR2_PAINT73), constant4(car, m, BASE_PAINT_COLOR));
        }
    }
    // sr2tex47: SR2 bb-glass3 retail constants -> entity glass kind 4 (sr-render fs_entity_glass SR2 branch)
    if glass && let (Some(c), Some(p)) = (constant4(car, m, crate::sr2_assets::SR2_GLASS47_COLOUR), constant4(car, m, crate::sr2_assets::SR2_GLASS47_PARAMS)) {
        return EntityDraw { car: 4.0, car_refl: p, car_spec: [c[0], c[1], c[2], if glass119_on() { glass150_flag() } else { 1.0 }], ..Default::default() }; // world119 GLASS119
    }
    // car139 GLASS139 (#157 'driver not visible'): SR1 windows (shader bb-glass2_s = 0xefbc0802, name VERIFIED by volition_crc) carry
    // Glass_Opacity (0x4945268e) = 0 and Glass_Color (0x5bdfabb1) = (0,0,0,1) on every car dumped (VERIFIED look26_consts job 13608:
    // muscle03, standard08, suv_4dr_03, taxi01) = see-through glass whose alpha comes from the reflection only, like SR2 bb-glass3. They took
    // the generic glass (dark base at alpha 0.55-0.95) -> the cabin and a seated driver were hidden. Now the same kind-4 branch as SR2 glass
    // (GLASS119 SR1-world reflection); reflection face / grazing weights GLASS139_K GUESSED (bb-glass2 fxo not extracted). =0 old.
    if glass && glass139_on() && shader == WINDOW_SHADER && let Some(o) = car.constant(m, 0x4945_268e) {
        let c = constant4(car, m, 0x5bdf_abb1).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        return EntityDraw { car: 4.0, car_refl: [GLASS139_K.0, GLASS139_K.1, o.clamp(0.0, 1.0), 1.0], car_spec: [c[0], c[1], c[2], glass150_flag()], ..Default::default() }; // rend150
    }
    // car73 PAINT73: SR2 sr2-carpaint1 -> additive retail reflection branch (sr-render entity.wgsl, flag car_spec.z = 1)
    if paint && crate::sr2_assets::paint73_on() && let Some(p) = constant4(car, m, crate::sr2_assets::SR2_PAINT73) {
        return EntityDraw {
            normal: lower(car.slot_texture(m, NORMAL)),
            spec,
            car: 1.0,
            car_refl: [p[0].clamp(0.0, 2.0), p[1].clamp(0.0, 2.0), 0.0, p[3].clamp(0.0, 2.0)],
            car_spec: [(p[2] / 16.0).max(0.0), 0.0, 1.0, 1.0],
            ..Default::default()
        };
    }
    EntityDraw {
        normal: lower(car.slot_texture(m, NORMAL)),
        spec: if glass { spec } else { spec.or_else(|| dcl2_131(car, m)) }, // car131c DCL2131
        dirt: lower(car.slot_texture(m, DIRT_MASK)),
        dirt_pattern: lower(car.slot_texture(m, DIRT_PATTERN)),
        dirt_amount: car.constant(m, DIRT_AMOUNT).unwrap_or(0.0).clamp(0.0, 1.0) * cars25_dirt(),
        car: kind,
        car_refl: if look26_cars() && !glass {
            [k(m, 0x70a9_3eef), k(m, 0xe4d8_120b), k(m, 0x04b1_6387), k(m, 0x73a6_2825)]
        } else {
            [0.0; 4]
        },
        car_spec: if look26_cars() && !glass { [k(m, 0x08cc_10ef), k(m, 0xad23_8987), 0.0, 1.0] } else { [0.0; 4] },
        ..Default::default()
    }
}

/// look26: retail car material constants. Names recovered from the strings of
/// shaders.vpp bb-carpaint1_*.fxo_xbox2 and matched with volition_crc (VERIFIED hashes):
/// 0x3e344564 Base_Paint_Color, 0x03e0b860 Diffuse_Color, 0x70a93eef Reflection_Map_Opacity,
/// 0xe4d8120b / 0x04b16387 Fresnel_Falloff_Brightness / _Contrast_Amount, 0x73a62825
/// Specular_Alpha, 0x08cc10ef Specular_Power, 0xa407b0ff / 0xad238987 Dirt_Reveal_Brightness /
/// _Contrast_Amount. STILWATER_LOOK26_CARS=0 = cars25 look.
pub(crate) fn look26_cars() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_LOOK26_CARS").map_or(true, |v| v.trim() != "0"))
}

const BASE_PAINT_COLOR: u32 = 0x3e34_4564;
const DIFFUSE_COLOR: u32 = 0x03e0_b860;

fn constant4(car: &Car, m: usize, hash: u32) -> Option<[f32; 4]> {
    car.materials.get(m)?.constants.iter().find(|(h, _)| *h == hash).map(|(_, v)| *v)
}

/// look26: the car's body paint group = the Base_Paint_Color of its first carpaint material.
/// Retail paints only that group with the car's colour; the other carpaint materials (black
/// bumpers/rubber, grey cladding, chrome-gold trims, tyres) keep their own Base_Paint_Color.
fn body_paint(car: &Car) -> Option<[f32; 4]> {
    use sr_vehicle::material::*;
    // the carpaint colour group with the most triangles (body + visible parts) is the body;
    // the first carpaint material picked the minivan's lower cladding.
    let mut groups: Vec<([f32; 4], usize)> = Vec::new();
    let mut add = |g: &sr_vehicle::Geometry| {
        for &(_, count, mat) in &g.draws {
            let m = mat as usize;
            if car.materials.get(m).map_or(true, |x| x.shader != PAINT_SHADER && x.shader != PAINT2_SHADER) { continue; }
            let Some(c) = constant4(car, m, BASE_PAINT_COLOR) else { continue };
            match groups.iter_mut().find(|(b, _)| (0..3).all(|i| (b[i] - c[i]).abs() < 0.01)) {
                Some(e) => e.1 += count as usize,
                None => groups.push((c, count as usize)),
            }
        }
    };
    add(&car.body);
    for p in &car.parts { if p.visible { add(&p.geometry); } }
    groups.into_iter().max_by_key(|g| g.1).map(|g| g.0)
        .or_else(|| car.materials.iter().enumerate().find(|(_, x)| x.shader == PAINT_SHADER).and_then(|(i, _)| constant4(car, i, BASE_PAINT_COLOR)))
}

/// look26: does this material take the car's paint colour?
pub(crate) fn car_paint(car: &Car, m: usize) -> bool {
    use sr_vehicle::material::*;
    let shader = car.materials.get(m).map(|x| x.shader).unwrap_or(0);
    if !look26_cars() {
        return shader == PAINT_SHADER;
    }
    if shader != PAINT_SHADER && shader != PAINT2_SHADER {
        return false;
    }
    if car.variant.is_some() { return crate::carvar150::is_body(car, m); } // rend150 CARVAR150
    match (body_paint(car), constant4(car, m, BASE_PAINT_COLOR)) {
        (Some(b), Some(c)) => (0..3).all(|i| (b[i] - c[i]).abs() < 0.01),
        _ => shader == PAINT_SHADER,
    }
}

/// look26: linear tint of a car material: unpainted carpaint parts use their own
/// Base_Paint_Color, other textured parts their Diffuse_Color (red tail lenses, orange
/// indicators, dark grilles/interior). Both are gamma-space colours (decoded here).
pub(crate) fn car_tint(car: &Car, m: usize, untextured: bool, glass: bool) -> [f32; 3] {
    let old = if untextured && !glass { [0.75; 3] } else { [1.0; 3] };
    if !look26_cars() || glass || car_paint(car, m) {
        return old;
    }
    let dec = |c: [f32; 4]| [c[0].max(0.0).powf(2.2), c[1].max(0.0).powf(2.2), c[2].max(0.0).powf(2.2)];
    constant4(car, m, BASE_PAINT_COLOR).or_else(|| constant4(car, m, DIFFUSE_COLOR)).map(dec).unwrap_or(old)
}

/// cars25: global dirt level of ambient cars (STILWATER_CARS25_DIRT, default 1).
fn cars25_dirt() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_CARS25_DIRT").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0))
}

/// One rigid model from car geometry (same material rules as `entities.rs`).
fn model(renderer: &mut Renderer, car: &Car, name: &str, geo: &Geometry) -> Option<GpuModel> {
    let (vertices, draws) = model_data(car, geo); // traffic16: split CPU / GPU halves
    renderer.upload_model(name, &vertices, &geo.indices, &draws)
}

#[cfg(test)]
mod tests {
    /// world175 (#205): steering wheel split over every retail SR1 car (STILWATER_WHEEL175_DUMP=1 prints the islands in the rim disc).
    #[test]
    fn wheel175_sr1_cars() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
        let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
        all.sort();
        all.dedup();
        for f in all {
            let name = f.trim_end_matches(".car_xbox2");
            let Ok(data) = packs.read(&f) else { continue };
            let Ok(file) = sr_vehicle::car::parse(&data) else { continue };
            let Ok(car) = sr_vehicle::Car::from_car_file(name, &file, &data) else { continue };
            let on_wheel: std::collections::HashSet<usize> = super::wheel_parts(&car).iter().flatten().copied().collect();
            let mut body = car.body.clone();
            for (i, p) in car.parts.iter().enumerate() {
                if p.visible && !on_wheel.contains(&i) { let mut g = p.geometry.clone(); g.transform(&p.world); body.append(&g); }
            }
            match super::wheel173_split(&car, &body) {
                Some((nw, wh, ..)) => {
                    println!("W175 OK {name} wheel {} tris", wh.indices.len() / 3);
                    assert_eq!(nw.indices.len() + wh.indices.len(), body.indices.len(), "{name}: triangles lost");
                }
                None => println!("W175 NONE {name} wheels {}", car.wheels.len()),
            }
        }
    }
    /// drive35: retail steering wheel rates (sports05 720 / 900 deg/s, damp 25, lock 35): full lock in about
    /// 0.1 s, centred in about 0.1 s, the same at 30 / 60 / 300 FPS.
    #[test]
    fn steer35_retail_rates() {
        let st = sr_vehicle::handling::SteeringParams { max_angle: 35.0, max_speed_steering: 45.0, wheel_max_speed: 720.0, wheel_max_return_speed: 900.0, wheel_damp_angle: 25.0, wheel_return_damp_angle: 25.0 };
        for fps in [30.0f32, 60.0, 300.0] {
            let dt = 1.0 / fps;
            let (mut s, mut t, mut t90) = (0.0f32, 0.0f32, None);
            while t < 0.5 {
                s = steer35_step(s, 1.0, dt, &st);
                t += dt;
                if s >= 0.9 && t90.is_none() { t90 = Some(t); }
            }
            assert!(s <= 1.0 && s > 0.99, "fps {fps}: {s}");
            let t90 = t90.unwrap();
            assert!(t90 < 0.15, "fps {fps}: 90% lock after {t90}");
            println!("drive35 steer fps {fps}: 90% lock after {t90:.3} s");
            let mut t = 0.0;
            while s > 0.1 { s = steer35_step(s, 0.0, dt, &st); t += dt; }
            assert!(t < 0.15, "fps {fps}: centring {t}");
        }
    }

    use super::*;
    use crate::assets::Assets;
    use crate::player::WalkKeys;
    use std::time::Instant;

    #[test]
    fn keys_map_to_controls() {
        let c = DriveKeys { throttle: true, left: true, ..Default::default() }.controls();
        assert_eq!((c.throttle, c.steer), (1.0, 1.0));
        let c = DriveKeys { reverse: true, right: true, handbrake: true, ..Default::default() }.controls();
        assert_eq!((c.throttle, c.steer, c.handbrake), (-1.0, -1.0, true));
    }

    /// Headless: walk mode at the church spawn on real collision, F (no car
    /// near: one is spawned), drive 10 s with throttle and steering, get out.
    #[test]
    fn enter_and_drive_on_city_collision() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let assets = Arc::new(Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets"));
        let names = ["sr_chunk01.bbchunk_xbox2", "sr_chunk02.bbchunk_xbox2"];
        let boxes: Vec<(&str, Option<(Vec3, Vec3)>)> = names
            .iter()
            .map(|n| {
                let c = sr_chunk::parse(&assets.read(n).expect("read")).expect("chunk");
                (*n, Some((Vec3::from(c.bounds_min), Vec3::from(c.bounds_max))))
            })
            .collect();
        let mut player = Player::new(assets);
        let mut cam = FlyCamera { pos: Vec3::new(1166.0, 20.0, -110.0), ..Default::default() };
        player.toggle(&cam);
        let t = Instant::now();
        while !player.on_ground() && t.elapsed().as_secs() < 90 {
            player.plan(boxes.iter().copied());
            player.update(WalkKeys::default(), 1.0 / 60.0, &mut cam);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(player.on_ground(), "collision never arrived");
        println!("player on the ground at {:?}", player.position());

        let packs = PackSet::open_dir(&dir).expect("packs");
        let tables = sr_tables::TableSet::from_packset(Arc::new(PackSet::open_dir(&dir).expect("packs")));
        let mut drive = Drive::with(None);
        drive.catalog.insert(SPAWN_CAR.into(), load_car_data(&packs, &tables, SPAWN_CAR, false).expect("car"));
        // Face down the longest open direction so the spawn spot and the drive are on the street.
        let feet = player.position();
        let best = (0..16)
            .map(|i| i as f32 / 16.0 * std::f32::consts::TAU)
            .max_by(|a, b| {
                let free = |f: f32| {
                    let d = Vec3::new(-f.sin(), 0.0, -f.cos());
                    player.physics().raycast_static(feet + Vec3::Y * 1.2, d, 150.0).map_or(150.0, |h| h.distance)
                };
                free(*a).total_cmp(&free(*b))
            })
            .unwrap();
        player.place(feet, best);
        for _ in 0..30 {
            player.update(WalkKeys::default(), 1.0 / 60.0, &mut cam);
        }

        drive.request_toggle();
        drive.update(DriveKeys::default(), 1.0 / 60.0, &mut player, &mut cam);
        assert!(drive.driving(), "got into a car");
        assert!(player.in_vehicle());
        let dt = 1.0 / 60.0;
        for _ in 0..60 {
            drive.update(DriveKeys::default(), dt, &mut player, &mut cam);
        }
        let (start, _) = drive.car_state(player.physics()).expect("car");
        let mut max_speed: f32 = 0.0;
        let mut path = 0.0;
        let mut last = start;
        for f in 0..600 {
            let keys = DriveKeys { throttle: true, left: (f / 120) % 2 == 0 && f % 120 < 40, ..Default::default() };
            player.plan(boxes.iter().copied());
            drive.update(keys, dt, &mut player, &mut cam);
            let (p, s) = drive.car_state(player.physics()).unwrap();
            max_speed = max_speed.max(s);
            if std::env::var("DRIVE_DEBUG").is_ok() && f % 30 == 0 {
                let v = player.physics().vehicle(drive.cars[0].id).unwrap();
                println!("f {f} pos {p:.2?} up {:.2} fwd {:.2?} v {s:.1} contacts {} impacts {:?}", v.sim.up().y, v.sim.forward(), v.sim.wheels.iter().filter(|w| w.contact).count(), v.impacts.iter().map(|i| (i.speed, i.normal)).collect::<Vec<_>>());
            }
            path += (p - last).length();
            last = p;
            let ground = player.physics().raycast_static(p + Vec3::Y * 3.0, Vec3::NEG_Y, 30.0);
            if let Some(g) = ground {
                assert!(p.y > g.point.y - 0.5, "car below the ground at frame {f}: {p:?} vs {:?}", g.point);
            }
        }
        let (end, _) = drive.car_state(player.physics()).unwrap();
        let moved = (end - start).length();
        println!(
            "drove from {start:?} to {end:?}: {moved:.1} m straight, {path:.1} m path, max {:.0} km/h, camera {:?}",
            max_speed * 3.6,
            cam.pos
        );
        assert!(moved > 30.0, "car moved {moved} m");
        let g = player.physics().raycast_static(end + Vec3::Y * 3.0, Vec3::NEG_Y, 30.0).expect("ground under the car");
        assert!(end.y > g.point.y - 0.5, "car above the ground");
        assert!((cam.pos - end).length() < 20.0, "camera follows");
        // Stop (S brakes while rolling forward).
        for _ in 0..120 {
            drive.update(DriveKeys { reverse: drive.car_state(player.physics()).is_some_and(|(_, s)| s > 1.0), ..Default::default() }, dt, &mut player, &mut cam);
        }
        // Mouse orbit swings back behind the car.
        cam.yaw_deg += 90.0;
        for _ in 0..240 {
            drive.update(DriveKeys::default(), dt, &mut player, &mut cam);
        }
        let v = player.physics().vehicle(drive.cars[0].id).unwrap();
        let flat = |d: Vec3| Vec3::new(d.x, 0.0, d.z).normalize_or_zero();
        let behind = flat(cam.forward()).dot(flat(v.sim.forward()));
        println!("camera forward . car forward after orbit + 4 s: {behind:.2} (cam yaw {:.1} pitch {:.1}, car fwd {:?}, speed {:.2}, angvel {:?})", cam.yaw_deg, cam.pitch_deg, v.sim.forward(), v.sim.velocity.length(), v.sim.angular_velocity);
        assert!(behind > 0.8, "camera back behind the car");

        drive.request_toggle();
        drive.update(DriveKeys::default(), dt, &mut player, &mut cam);
        assert!(!drive.driving() && !player.in_vehicle());
        for _ in 0..60 {
            player.update(WalkKeys::default(), dt, &mut cam);
        }
        let v = player.physics().vehicle(drive.cars[0].id).unwrap();
        let centre = v.sim.position + v.sim.rotation * v.chassis.center;
        let d = player.position() - centre;
        let side = Vec3::new(d.x, 0.0, d.z).length();
        println!("got out at {:?} ({side:.1} m from the car), on ground {}", player.position(), player.on_ground());
        assert!(player.on_ground(), "standing after getting out");
        assert!(side < v.chassis.half.length() + 2.0, "beside the car");
    }

    /// polish57: van_4dr_01 hood +0.19 (veh55 troof 6522). Headless: the car's CarShape55 as a traffic obstacle on a flat
    /// floor, the player capsule dropped on the hood / roof / trunk spots; logs feet vs drawn mesh top, the collider top
    /// under the feet and a centreline profile (collider vs mesh) around the spot. Needs SR1_PACKFILES.
    #[test]
    fn polish57_hood_probe() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("SR1_PACKFILES not set; skipping"); return; };
        let assets = Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets");
        let names: Vec<String> = std::env::var("STILWATER_P57_CARS").map(|v| v.split(',').map(|s| s.trim().to_string()).collect()).unwrap_or_else(|_| vec!["van_4dr_01".into(), "car_2dr_standard02".into(), "car_4dr_standard02".into()]);
        for name in names {
            let Ok(data) = assets.read(&format!("{name}.car_xbox2")) else { println!("polish57 hood: {name} missing"); continue };
            let Ok(car) = Car::from_file(&name, &data) else { println!("polish57 hood: {name} parse failed"); continue };
            let cb = sr_physics::ChassisBox::from_car(&car);
            let lo_y = (car.bbox_min.y + 0.25).min(cb.center.y - cb.half.y);
            let hi_y = cb.center.y + cb.half.y;
            let center = Vec3::new(cb.center.x, (lo_y + hi_y) * 0.5, cb.center.z);
            let half = Vec3::new(cb.half.x, (hi_y - lo_y) * 0.5, cb.half.z);
            let Some(shape) = sr_physics::CarShape55::from_car(&car, lo_y, center) else { println!("polish57 hood: {name} no shape"); continue };
            let (lo, hi) = (car.bbox_min, car.bbox_max);
            for zf in [0.33f32, 0.38, 0.28, -0.05, -0.40] {
                let mut w = PhysicsWorld::new();
                let floor = sr_physics::StaticShape::build(&[[-50.0, car.bbox_min.y - 0.3, -50.0], [50.0, car.bbox_min.y - 0.3, -50.0], [50.0, car.bbox_min.y - 0.3, 50.0], [-50.0, car.bbox_min.y - 0.3, 50.0]], &[[0, 2, 1], [0, 3, 2]]).expect("floor");
                w.insert_static("floor", floor);
                w.set_obstacles(&[sr_physics::ObstacleBox { id: 1, center, rotation: Quat::IDENTITY, half, velocity: Vec3::ZERO, mass: 1500.0 }]);
                w.set_obstacle_shape55(1, &shape);
                w.sync();
                let z = (lo.z + hi.z) * 0.5 + zf * (hi.z - lo.z);
                let mut ch = sr_physics::Character::new(Vec3::new(0.0, hi.y + 0.8, z), sr_physics::CharacterConfig { accel_ground: 1.0e4, accel_air: 1.0e4, gravity: stilwater_move::sr1::Sr1Tuning::default().gravity, ..sr_physics::CharacterConfig::default() });
                for _ in 0..180 { ch.update(&w, &sr_physics::MoveInput::default(), 1.0 / 60.0); }
                let f = ch.position;
                let top = |x: f32, z: f32| w.raycast(Vec3::new(x, hi.y + 2.0, z), Vec3::NEG_Y, 6.0).map_or(f32::NAN, |h| h.point.y);
                let mesh = |x: f32, z: f32| sr_physics::mesh_top55(&car, x, z).unwrap_or(f32::NAN);
                println!("polish57 hood: {name} zf {zf:+.2} spot z {z:.2} -> feet ({:.2},{:.3},{:.2}) grounded {} | mesh {:.3} collider {:.3} -> feet above mesh {:+.3}, collider above mesh {:+.3}",
                    f.x, f.y, f.z, ch.grounded, mesh(f.x, f.z), top(f.x, f.z), f.y - mesh(f.x, f.z), top(f.x, f.z) - mesh(f.x, f.z));
                let prof: Vec<String> = (-6..=6).map(|k| { let zz = f.z + k as f32 * 0.1; format!("{:+.1}:{:.2}/{:.2}", k as f32 * 0.1, mesh(f.x, zz), top(f.x, zz)) }).collect();
                println!("polish57 hood:   profile dz:mesh/collider {}", prof.join(" "));
            }
        }
    }
}
