// SPDX-License-Identifier: Apache-2.0
//! adopt7: ambient road traffic in the exe. The director (crates/stilwater-traffic2)
//! drives `sr_vehicle::sim::VehicleSim` cars along lane graphs that the world
//! streamer builds from each chunk's vehicle navmesh (world.rs, worker thread).
//! This module loads the car types (background thread), uploads their models,
//! hands cars to the director and draws them.
//!
//! GUESSED: the ambient car list, paint colours, density (18 day / 10 night,
//! max 24), spawn ring 45..170 m, despawn 285 m. VERIFIED: lane speeds 10/20 m/s
//! (traffic_lanes.xtbl), car models / handling from the game files.

use crate::drive::{CarModels, CarPrep, CarUpload};
use glam::{Mat4, Vec3};
use sr_formats::vpp::PackSet;
use sr_physics::PhysicsWorld;
use sr_render::{EntityInstance, Renderer};
use sr_vehicle::{Car, HandlingParams};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use stilwater_traffic2::{TrafficDirector, VehicleFactory};

/// Civilian car types driven around (GUESSED selection of street cars in the packs).
pub const AMBIENT_CARS: [&str; 12] = [
    "car_4dr_standard08", "car_2dr_compact01", "car_4dr_standard02", "car_2dr_standard02",
    "car_4dr_taxi01", "minivan_4dr_01", "suv_4dr_04", "truck_2dr_pickup02",
    "car_2dr_muscle01", "wagon_4dr_01", "car_4dr_luxury01", "van_4dr_01",
];
/// coord34: response cars (retail notoriety_spawn.xtbl vehicle_name): loaded with the ambient types but
/// never picked at random / parked; spawned only by the police (`spawn_police34`).
pub const SPECIAL_CARS: [&str; 3] = ["car_4dr_police01", "suv_4dr_fbi01", "van_2dr_riot01"]; // police35: + SWAT roadblock van
/// coord34: load order: two street cars first (traffic starts), then the police car, the rest, the FBI SUV.
fn load_list(i: usize) -> Option<&'static str> {
    let amb = sr1_list115(); // sr1table115: retail SR1 list (was AMBIENT_CARS)
    match i { 0 | 1 => amb.get(i).copied(), 2 => Some(SPECIAL_CARS[0]), _ if i < amb.len() + 1 => amb.get(i - 1).copied(), _ if i == amb.len() + 1 => Some(SPECIAL_CARS[1]), _ if i == amb.len() + 2 && crate::police::on35() => Some(SPECIAL_CARS[2]), _ => None } // police35: + riot van
}
/// sr1table115 (#22): the SR1 half of traffic from the RETAIL SR1 spawn table: spawn_info_categories.xtbl 'Default Spawn' ->
/// group 'City - Civilian - Saint's Row' (DayChance 1, cap 8) vehicles + chances, VERIFIED research/interiors/xtbl/
/// spawn_info_groups.xtbl (all 23 in vehicles.xtbl). Order = heaviest first (the first two load first).
/// Not used: 'City - Civilian - Truckers' (truck_2dr_semi01 0.5, DayChance 0.2, cap 2: a semi needs its trailer) and the
/// per-district categories (Downtown / WRSuburb / Projects ...: needs the district lookup peds.rs has). STILWATER_SR1TABLE115=0 = old 12 GUESSED types.
pub const RETAIL_SR1_115: [(&str, f32); 23] = [
    ("car_4dr_standard08", 0.4), ("car_4dr_taxi01", 0.35), ("car_4dr_standard05", 0.3), ("car_4dr_std01", 0.3), ("car_4dr_std06", 0.3),
    ("suv_4dr_04", 0.3), ("wagon_4dr_01", 0.3), ("wagon_4dr_sprt01", 0.3), ("suv_4dr_05", 0.25), ("suv_4dr_03", 0.2),
    ("car_2dr_compact04", 0.1), ("car_2dr_compact06", 0.1), ("car_2dr_muscle02", 0.1), ("car_2dr_compact05", 0.1), ("car_2dr_sports05", 0.1),
    ("car_2dr_standard02", 0.1), ("car_2dr_standard03", 0.1), ("truck_2dr_pickup02", 0.1), ("truck_2dr_pickup03", 0.1), ("van_4dr_01", 0.1),
    ("car_4dr_lowrider01", 0.1), ("car_4dr_luxury04", 0.06), ("car_2dr_muscle01", 0.05),
];
pub fn sr1table115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_SR1TABLE115").is_ok_and(|v| v.trim() == "0"))
}
fn sr1_list115() -> &'static [&'static str] {
    static L: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    L.get_or_init(|| if sr1table115_on() { RETAIL_SR1_115.iter().map(|x| x.0).collect() } else { AMBIENT_CARS.to_vec() })
}
/// dedup115: an SR1 ambient type of this name drives in SR1 traffic (retail table or the old list).
pub fn sr1_name115(name: &str) -> bool { sr1_list115().iter().chain(AMBIENT_CARS.iter()).any(|n| n.eq_ignore_ascii_case(name)) }
/// sr1table115: retail chance of an SR1 ambient type (1.0 when not in the table / switch off).
fn sr1_weight115(name: &str) -> f32 {
    if !sr1table115_on() { return 1.0; }
    RETAIL_SR1_115.iter().find(|x| x.0.eq_ignore_ascii_case(name)).map_or(0.0, |x| x.1)
}
/// car132 KILL158T132 (#158 rest): ambient traffic drivers and police car occupants can be shot dead in their seats (see
/// `TrafficRuntime::shots158`). STILWATER_KILL158T132=0 = old (bullets stop at the car, drivers drive on).
pub(crate) fn kill158t_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_KILL158T132").map_or(true, |v| v.trim() != "0"))
}

pub fn special34(name: &str) -> bool { SPECIAL_CARS.contains(&name) || is_mission48(name) } // mission48: + mission-only types
/// mission48: retail SR1 car types a mission asked for (semi, car-carrier trailer, lowrider ...): loaded on request, never
/// picked for random traffic / parking (special34), offered only to mission cars. Pending = requested, not uploaded yet.
static MISSION48_TYPES: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());
static PENDING48: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());
fn is_mission48(name: &str) -> bool { MISSION48_TYPES.read().is_ok_and(|v| !v.is_empty() && v.iter().any(|t| t == name)) }
/// mission48: a requested mission type is still loading (mission cars wait for it).
pub fn type48_pending(name: &str) -> bool { PENDING48.read().is_ok_and(|v| v.iter().any(|t| t.eq_ignore_ascii_case(name))) }
fn pending48_done(name: &str) { if let Ok(mut v) = PENDING48.write() { v.retain(|t| !t.eq_ignore_ascii_case(name)); } }
const PAINT: [[f32; 3]; 8] = [
    [0.55, 0.08, 0.06], [0.08, 0.2, 0.5], [0.85, 0.85, 0.82], [0.1, 0.1, 0.1],
    [0.45, 0.45, 0.47], [0.15, 0.3, 0.15], [0.6, 0.5, 0.3], [0.25, 0.1, 0.3],
];

struct Factory {
    types: Vec<(String, Car, HandlingParams)>,
    rng: u64,
    /// traffic16: no spawning until enough types are up (no street of clones).
    ready: bool,
    /// cars53: SR1 loader still running (SR2 types load in < 1 s, SR1 ~11 s+): an SR1 pick waits instead of
    /// falling back to SR2 (the first street fill was all SR2 and stayed so).
    loading53: bool,
    /// fair115: ambient cars alive now (SR1, SR2), set before each director update.
    active115: (u32, u32),
    /// gang178: the car made last is the ambient police patrol.
    patrol178: bool,
}

/// fair115 (#22): pick SR1 vs SR2 by the cars ALIVE on the street (keep the live mix at the share), not only by a coin
/// per spawn - SR1 cars were recycled more often (stuck / dead-end / view despawns), so the street drifted to SR2.
/// STILWATER_FAIR115=0 = old coin per spawn.
/// mix118 (#22): share of the SR2-LOOKING picks that take an SR1 type SR2 also has (taxi01, std01, suv_4dr_04, wagon_4dr_01 ...),
/// so those still drive (GUESSED 0.2). The rest of that half = SR2 models; the SR1-looking half = SR1-only types.
const MIX118_B: f32 = 0.2;
/// crowd118 (#33 population): STILWATER_CROWD118 default ON (=0 old) - traffic budget 32 -> 44, parked cap 14 -> 20 (counts only, no mix change).
pub fn crowd118_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CROWD118").is_ok_and(|v| v.trim() == "0"))
}
pub fn fair115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FAIR115").is_ok_and(|v| v.trim() == "0"))
}
/// fair115: census counters (spawned / despawned by game, SR1 = 0, SR2 = 1).
static CENSUS115: std::sync::Mutex<([u32; 2], [u32; 2])> = std::sync::Mutex::new(([0; 2], [0; 2]));

impl Factory {
    fn next(&mut self) -> u64 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.rng >> 33
    }
}

impl VehicleFactory for Factory {
    fn make(&mut self, hint: Option<&str>, _position: Vec3, _heading: Vec3) -> Result<(Car, HandlingParams, String), String> {
        if self.types.is_empty() || !self.ready {
            return Err("no car types loaded yet".into());
        }
        // coord34: random picks never take a police / FBI car.
        let ambient: Vec<usize> = (0..self.types.len()).filter(|&k| !special34(&self.types[k].0)).collect();
        let own178 = if hint.is_none() { let r = self.next(); crate::gang178::ambient_pick178(_position, r, self.types.iter().map(|t| t.0.as_str())) } else { None }; // gang178: gang car in the gang's own hood / the patrol car
        let i = match own178.or_else(|| hint.and_then(|h| self.types.iter().position(|t| t.0 == h))) {
            Some(i) => i,
            None if hint.is_some_and(special34) => return Err("special car type not loaded yet".into()),
            None if ambient.is_empty() => return Err("no car types loaded yet".into()),
            None if crate::sr2_cars::on() => { // sr2cars41: SR2 types take `share` of the random picks
                let sr2: Vec<usize> = ambient.iter().copied().filter(|&k| crate::sr2_cars::is_sr2(&self.types[k].0)).collect();
                let sr1: Vec<usize> = ambient.iter().copied().filter(|&k| !crate::sr2_cars::is_sr2(&self.types[k].0)).collect();
                let r = (self.next() % 1000) as f32 / 1000.0;
                if crate::sr2_cars::carmix53_on() && self.loading53 && sr1.is_empty() && r >= crate::sr2_cars::share() { return Err("cars53: SR1 car types still loading".into()); }
                let mut want2 = r < crate::sr2_cars::share();
                if fair115_on() && crate::sr2_cars::carmix53_on() { // fair115: steer the live street mix to the share
                    let (a1, a2) = self.active115;
                    let dev = a2 as f32 - crate::sr2_cars::share() * (a1 + a2) as f32;
                    if dev > 0.5 { want2 = false; } else if dev < -0.5 { want2 = true; }
                }
                let mut pool = if !sr2.is_empty() && (want2 || sr1.is_empty()) { sr2.clone() } else { sr1.clone() };
                if crate::parked::mix118_on() && crate::sr2_cars::carmix53_on() { // mix118: steer by LOOK, not by source file
                    // SR1-looking half = SR1 types SR2 does not have; SR2-looking half = SR2 models + now and then (MIX118_B) an SR1 type SR2 also has.
                    let (b, a): (Vec<usize>, Vec<usize>) = sr1.iter().copied().partition(|&k| crate::sr2_cars::shared118(&self.types[k].0));
                    if want2 && !b.is_empty() && (sr2.is_empty() || (self.next() % 1000) as f32 / 1000.0 < MIX118_B) { pool = b; }
                    else if !want2 && !a.is_empty() { pool = a; }
                }
                if pool.first().is_some_and(|&k| crate::sr2_cars::is_sr2(&self.types[k].0)) { // table weights
                    let ws: Vec<f32> = pool.iter().map(|&k| crate::sr2_cars::weight(&self.types[k].0)).collect();
                    let mut x = (self.next() % 100_000) as f32 / 100_000.0 * ws.iter().sum::<f32>();
                    let mut pick = pool[pool.len() - 1];
                    for (j, w) in ws.iter().enumerate() { if x < *w { pick = pool[j]; break; } x -= w; }
                    pick
                } else if sr1table115_on() { // sr1table115: retail SR1 chances
                    let ws: Vec<f32> = pool.iter().map(|&k| sr1_weight115(&self.types[k].0)).collect();
                    let sum: f32 = ws.iter().sum();
                    if sum > 0.0 {
                        let mut x = (self.next() % 100_000) as f32 / 100_000.0 * sum;
                        let mut pick = pool[pool.len() - 1];
                        for (j, w) in ws.iter().enumerate() { if x < *w { pick = pool[j]; break; } x -= w; }
                        pick
                    } else { pool[self.next() as usize % pool.len()] }
                } else { pool[self.next() as usize % pool.len()] }
            }
            None => ambient[self.next() as usize % ambient.len()],
        };
        if own178 == Some(i) && self.types[i].0 == crate::gang178::PATROL_CAR178 { self.patrol178 = true; } // gang178
        let (name, car, params) = &self.types[i];
        crate::sr2_cars::note_pick53(name); // cars53: SR1/SR2 pick counts (log)
        Ok((car.clone(), params.clone(), name.clone()))
    }
}

// traffic24: danger points (gunfire / explosions / melee: Peds::scare) for the traffic director (cars flee).
static DANGER: std::sync::Mutex<Vec<(Vec3, f32)>> = std::sync::Mutex::new(Vec::new());
pub(crate) fn note_danger(at: Vec3, radius: f32) {
    if let Ok(mut d) = DANGER.lock() { if d.len() < 32 { d.push((at, radius)); } }
}

pub struct TrafficRuntime {
    pub director: TrafficDirector,
    /// traffic20: retail lane network loader (None once received) and whether the director drives on it.
    retail_rx: Option<Receiver<Arc<stilwater_traffic2::LaneGraph>>>,
    pub gps_roads: Option<Arc<stilwater_traffic2::LaneGraph>>,
    pub retail: bool,
    factory: Factory,
    rx: Option<Receiver<CarPrep>>,
    /// traffic16: car type being uploaded a piece per frame.
    uploading: Option<CarUpload>,
    models: HashMap<String, CarModels>,
    // s9-lanes: cleanup once per resident world Arc, not once per frame.
    lane_cache: HashMap<usize, Arc<sr_ai::roads::LaneGraph>>,
    paint: HashMap<u32, [f32; 3]>,
    pub enabled: bool,
    log_t: f32,
    /// traffic18: main-thread cost of update() over the log window: sum, frames, max (ms).
    cpu: (f32, u32, f32),
    /// traffic19: road-mask loader thread (chunk name in, mask out) and the chunks already requested.
    mask_tx: Option<std::sync::mpsc::Sender<String>>,
    mask_rx: Option<Receiver<(String, Option<stilwater_traffic2::RoadMask>)>>,
    mask_req: HashSet<String>,
    /// traffic19: car tracks (every 0.25 s, near the focus) for the top-down debug map.
    pub tracks: HashMap<u32, Vec<Vec3>>,
    track_t: f32,
    /// veh21: chassis box per car type (car space), and the boxes handed to the physics world last frame.
    chassis: HashMap<String, sr_physics::ChassisBox>,
    shape55: HashMap<String, Option<sr_physics::CarShape55>>, // veh55: traffic car collider shapes
    /// car33: visible damage of traffic cars hit by the player's car (car id -> dented body copy).
    vis33: HashMap<u32, Box<crate::vdmg33::BodyDamage>>,
    /// car33: (car id, velocity change the hit gave it) since the last sync_damage33.
    vis33_hits: Vec<(u32, Vec3)>,
    pub collider_count: usize,
    pub push_log: (u32, f32),
    /// traffic23: drivers in the cars near the focus.
    pub drivers: crate::traffic_drivers::Drivers,
    /// coord34: police response cars that still have their officers inside (drawn with a cop driver).
    pub cop_cars34: HashSet<u32>,
    pub cop_drivers34: crate::traffic_drivers::Drivers,
    /// sr2anim44: SR2 NPC drivers (SR2 bodies + SR2 car clips) in SR2 cars (STILWATER_SR2DRIVERS44=1).
    pub sr2_drivers44: crate::sr2_drivers::Sr2Drivers,
    /// mission48: packs dir (mission type loader) and the loaders still sending.
    packs48: Option<PathBuf>,
    rx48: Vec<Receiver<CarPrep>>,
    /// fair115: id -> SR2 car? (census of despawns)
    game115: HashMap<u32, bool>,
    /// car132 KILL158T132 (#158): occupants shot dead in the seat: (car id, seat 0 driver / 1 front passenger) -> clock158 at death.
    pub(crate) dead158t: HashMap<(u32, u8), f32>,
    /// gang178: gang cars (id -> gang, body, people), cars whose crew got out, a new patrol car (gang178.rs takes it), the people drawn per body.
    pub(crate) crews178: HashMap<u32, crate::gang178::Crew178>,
    out178: HashSet<u32>,
    pub(crate) patrol178: Option<u32>,
    gang_drivers178: HashMap<String, crate::traffic_drivers::Drivers>,
    hp158t: HashMap<(u32, u8), f32>,
    /// car132: officers riding in each driving police car (police.rs step_cars34): seat 1 is drawn + shootable when 2.
    pub(crate) cop_riders158: HashMap<u32, usize>,
    clock158: f32,
    seen158: usize,
    /// car136 EXIT136: seconds each fleeing car has stood still (its driver gets out after STOP136 s).
    stop136: HashMap<u32, f32>,
}

/// traffic19: background thread building each chunk's road mask from its collision textures.
fn start_mask_thread(dir: PathBuf) -> Option<(std::sync::mpsc::Sender<String>, Receiver<(String, Option<stilwater_traffic2::RoadMask>)>)> {
    let (tx, wrx) = channel::<String>();
    let (wtx, rx) = channel();
    std::thread::Builder::new()
        .name("traffic-mask".into())
        .spawn(move || {
            let packs = match PackSet::open_dir(&dir) {
                Ok(p) => p,
                Err(e) => {
                    log::error!("traffic19 mask: cannot open {}: {e}", dir.display());
                    return;
                }
            };
            while let Ok(name) = wrx.recv() {
                let file = if name.contains('.') { name.clone() } else { format!("{name}.bbchunk_xbox2") };
                let t0 = std::time::Instant::now();
                let m = packs.read(&file).map_err(|e| e.to_string()).and_then(|d| stilwater_traffic2::RoadMask::from_chunk(&d));
                let m = match m {
                    Ok(m) => {
                        let top: Vec<String> = m.road_tex.iter().map(|(n, a)| format!("{n}:{a:.0}")).collect();
                        log::info!("traffic19 mask {name}: {}x{} cells, road {:.0} m2 walk {:.0} yard {:.0} in {} ms; road tex {}", m.w, m.h, m.area[0], m.area[1], m.area[2], t0.elapsed().as_millis(), top.join(" "));
                        Some(m)
                    }
                    Err(e) => {
                        log::debug!("traffic19 mask {name}: {e}");
                        None
                    }
                };
                if wtx.send((name, m)).is_err() {
                    return;
                }
            }
        })
        .ok()?;
    Some((tx, rx))
}

impl TrafficRuntime {
    /// `enabled` = false: nothing is loaded and `update` does nothing.
    pub fn new(packs_dir: Option<PathBuf>, enabled: bool) -> Self {
        // traffic19: road masks (STILWATER_TRAFFIC_MASK=0 = old curb-raycast lane fit only, A/B).
        let mask_on = enabled && std::env::var("STILWATER_TRAFFIC_MASK").map_or(true, |v| v != "0");
        let (mask_tx, mask_rx) = match packs_dir.clone().filter(|_| mask_on).and_then(start_mask_thread) {
            Some((t, r)) => (Some(t), Some(r)),
            None => (None, None),
        };
        let rx = packs_dir.clone().filter(|_| enabled).map(|dir| { // traffic20: clone (retail loader below)
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("traffic".into())
                .spawn(move || {
                    let packs = match PackSet::open_dir(&dir) {
                        Ok(p) => Arc::new(p),
                        Err(e) => {
                            log::error!("traffic: cannot open {}: {e}", dir.display());
                            return;
                        }
                    };
                    // traffic16: 3 loader threads (one car type took ~10 s on one thread -> a street of clones).
                    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
                    let mut joins = Vec::new();
                    for k in 0..3 {
                        let (packs, tx, next) = (packs.clone(), tx.clone(), next.clone());
                        joins.push(std::thread::Builder::new().name(format!("traffic-load{k}")).spawn(move || {
                            let tables = sr_tables::TableSet::from_packset(packs.clone());
                            loop {
                                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                let Some(name) = load_list(i) else { return }; // coord34: + police / FBI cars
                                let name = &name;
                                match crate::drive::load_car_data(&packs, &tables, name, true) {
                                    Ok(d) => {
                                        // traffic16: textures + vertices prepared here, not on the main thread.
                                        if tx.send(crate::drive::prepare_car(name, d)).is_err() {
                                            return;
                                        }
                                    }
                                    Err(e) => log::warn!("traffic: {name}: {e:#}"),
                                }
                            }
                        }));
                    }
                    // sr2cars41: SR2 car types (STILWATER_SR2CARS41=1), one more loader thread, same channel.
                    if crate::sr2_cars::on() {
                        let (packs, tx) = (packs.clone(), tx.clone());
                        joins.push(std::thread::Builder::new().name("traffic-sr2".into()).spawn(move || {
                            let tables = sr_tables::TableSet::from_packset(packs.clone());
                            for n in crate::sr2_cars::ambient_names() {
                                let t0 = std::time::Instant::now();
                                match crate::sr2_cars::car_data(&tables, &n) {
                                    Ok(d) if crate::sr2_cars::tall115(d.car.bbox_max.y - d.car.bbox_min.y) => log::warn!("mil115: {n} not in traffic: model {:.2} m tall (roof gun / turret)", d.car.bbox_max.y - d.car.bbox_min.y),
                                    Ok(d) => {
                                        let name = format!("{}{n}", crate::sr2_cars::PREFIX);
                                        log::info!("sr2cars41: loaded {name} ({} wheels, bbox {:?}..{:?}) in {} ms", d.car.wheels.len(), d.car.bbox_min, d.car.bbox_max, t0.elapsed().as_millis());
                                        if tx.send(crate::drive::prepare_car(&name, d)).is_err() { return; }
                                    }
                                    Err(e) => log::warn!("sr2cars41: {n}: {e:#}"),
                                }
                            }
                        }));
                    }
                    drop(tx);
                    for j in joins.into_iter().flatten() {
                        let _ = j.join();
                    }
                })
                .ok();
            rx
        });
        // traffic20: the retail SR1 lane network (sr_city.bbcity_xbox2) - ON by default,
        // STILWATER_TRAFFIC_RETAIL=0 = old lane graph from the vehicle navmesh (A/B).
        let retail_rx = packs_dir.clone().and_then(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new().name("traffic-retail".into()).spawn(move || {
                let t0 = std::time::Instant::now();
                let g = PackSet::open_dir(&dir).map_err(|e| e.to_string())
                    .and_then(|p| p.read("sr_city.bbcity_xbox2").map_err(|e| e.to_string()))
                    .and_then(|d| stilwater_traffic2::retail_net::retail_graph(&d));
                match g {
                    Ok(g) => { log::info!("traffic20: retail lane network {} lanes {} nodes in {} ms", g.edges.len(), g.nodes.len(), t0.elapsed().as_millis()); log::info!("road155: {} retail off-street lanes (flag 0x100: lots / yards) left out (LOT155 {})", stilwater_traffic2::retail_net::LOT155_SKIPPED.load(std::sync::atomic::Ordering::Relaxed), stilwater_traffic2::retail_net::lot155_on()); let _ = tx.send(Arc::new(g)); }
                    Err(e) => log::warn!("traffic20: retail lane network not loaded ({e}) - old lane graph"),
                }
            }).ok()?;
            Some(rx)
        });
        let drivers = crate::traffic_drivers::Drivers::new(packs_dir.clone().filter(|_| enabled)); // traffic23
        let mut director = TrafficDirector::default();
        director.config.max_cars = 32; // traffic18: 24 -> 32 (retail-like density around the player)
        if stilwater_traffic2::director::t28_on() { // traffic28: the budget now sits mostly ahead of the camera (out to 230-250 m)
            director.config.max_cars = 42; director.density.day_target = 40; director.density.night_target = 26; director.density.local_cap = 42;
        }
        if stilwater_traffic2::director::t29_on() { // city29: bigger budget, most of it along the roads in view
            // GUESSED counts (retail radii not recoverable; vanilla trims to 12 cars) - STILWATER_T29_CARS=<n> tunes the cap.
            let n: usize = std::env::var("STILWATER_T29_CARS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(if stilwater_traffic2::director::t30_on() { if crowd118_on() { 44 } else { 32 } } else { 44 }).clamp(8, 96); // crowd118: 32 -> 44 (GUESSED; retail TRAFFIC_WANTED cap 12 is far below - user #33 wants busier streets) // world30: 44 -> 32 (spread, GUESSED) // coord29: user s29 "spawning a bit aggressive" -> 56 -> 44
            director.config.max_cars = n; director.density.day_target = n.saturating_sub(2); director.density.night_target = n * 6 / 10; director.density.local_cap = n;
        }
        director.sanitize_inputs = true; // traffic16: sanitize on the join worker
        director.mask_wait = mask_tx.is_some(); // traffic19
        Self { retail_rx, gps_roads: None, retail: false, director, factory: Factory { types: Vec::new(), rng: 0x7472_6166, ready: false, loading53: true, active115: (0, 0), patrol178: false }, rx, uploading: None, models: HashMap::new(), lane_cache: HashMap::new(), paint: HashMap::new(), enabled, log_t: 0.0, cpu: (0.0, 0, 0.0), mask_tx, mask_rx, mask_req: HashSet::new(), tracks: HashMap::new(), track_t: 0.0, chassis: HashMap::new(), shape55: HashMap::new(), vis33: HashMap::new(), vis33_hits: Vec::new(), collider_count: 0, push_log: (0, 0.0), drivers, cop_cars34: HashSet::new(), cop_drivers34: crate::traffic_drivers::Drivers::new(packs_dir.clone().filter(|_| enabled)), sr2_drivers44: Default::default(), packs48: packs_dir.clone(), rx48: Vec::new(), game115: HashMap::new(), dead158t: HashMap::new(), hp158t: HashMap::new(), cop_riders158: HashMap::new(), clock158: 0.0, seen158: 0, stop136: HashMap::new(), crews178: HashMap::new(), out178: HashSet::new(), patrol178: None, gang_drivers178: HashMap::new() } // gang178 // sr2anim44 // mission48: packs48 rx48
    }

    /// mission48: load these retail SR1 car types (a mission's vehicle types) if they are not loaded / requested yet.
    /// Background thread like the ambient loaders; uploaded a piece per frame by receive_budget. STILWATER_MISSION48=0 = off.
    pub fn request_types48(&mut self, names: &[String]) {
        if !self.enabled || !crate::mission::script::on48() { return; }
        let Some(dir) = self.packs48.clone() else { return };
        let mut new = Vec::new();
        for n in names {
            let n = n.to_ascii_lowercase();
            if n.is_empty() || self.factory.types.iter().any(|t| t.0.eq_ignore_ascii_case(&n)) || is_mission48(&n) || AMBIENT_CARS.contains(&n.as_str()) || sr1_list115().contains(&n.as_str()) || SPECIAL_CARS.contains(&n.as_str()) || new.contains(&n) { continue; }
            new.push(n);
        }
        if new.is_empty() { return; }
        log::info!("mission48: loading mission car types {new:?}");
        if let Ok(mut v) = MISSION48_TYPES.write() { v.extend(new.iter().cloned()); }
        if let Ok(mut v) = PENDING48.write() { v.extend(new.iter().cloned()); }
        let (tx, rx) = channel();
        self.rx48.push(rx);
        /* car136 QA (#134 look test only): STILWATER_TYPE48_HOLD136=<s> holds the mission type load <s> s so the mission car takes the
           type-wait path (mission48 wait / mission51 move) like the USER's game; inert without the env */
        let hold136 = std::env::var("STILWATER_TYPE48_HOLD136").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|h| *h > 0.0);
        if let Some(h) = hold136 { log::info!("car136 QA: mission48 types {new:?} held {h:.0} s"); }
        let _ = std::thread::Builder::new().name("traffic-mission48".into()).spawn(move || {
            if let Some(h) = hold136 { std::thread::sleep(std::time::Duration::from_secs_f32(h)); } /* car136 QA */
            let packs = match PackSet::open_dir(&dir) { Ok(p) => Arc::new(p), Err(e) => { log::warn!("mission48: packs {e}"); for n in &new { pending48_done(n); } return; } };
            // 3 workers (one type took ~10 s: wr09's trailer arrived after 33 s with one thread, job scene12_5341).
            let new = Arc::new(new);
            let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            for k in 0..3 {
                let (packs, tx, next, new) = (packs.clone(), tx.clone(), next.clone(), new.clone());
                let _ = std::thread::Builder::new().name(format!("traffic-mission48-{k}")).spawn(move || {
                    let tables = sr_tables::TableSet::from_packset(packs.clone());
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(n) = new.get(i) else { return };
                        match crate::drive::load_car_data(&packs, &tables, n, true) {
                            Ok(d) => { if tx.send(crate::drive::prepare_car(n, d)).is_err() { return; } }
                            Err(e) => { log::warn!("mission48: car type {n}: {e:#}"); pending48_done(n); }
                        }
                    }
                });
            }
        });
    }
    /// mission48: loaded mission-only car types (for mission cars; parked_types leaves them out).
    pub fn mission_types48(&self) -> Vec<(&str, &Car, &HandlingParams)> {
        if !self.enabled { return Vec::new(); }
        self.factory.types.iter().filter(|t| self.models.contains_key(&t.0) && is_mission48(&t.0)).map(|t| (t.0.as_str(), &t.1, &t.2)).collect()
    }

    /// Car types still loading.
    pub fn loading(&self) -> bool {
        self.rx.is_some() || self.uploading.is_some()
    }

    fn receive(&mut self, renderer: &mut Renderer) {
        self.receive_budget(renderer, std::time::Duration::from_micros(2500));
    }

    /// traffic16: at most `budget` of GPU uploads per call (one car type in flight at a time).
    fn receive_budget(&mut self, renderer: &mut Renderer, budget: std::time::Duration) {
        // mission48: mission-only types (request_types48) come in on their own channels once the ambient rx is idle.
        if self.uploading.is_none() && !self.rx48.is_empty() {
            let ambient_idle = match &self.rx {
                None => true,
                Some(rx) => match rx.try_recv() {
                    Ok(p) => { self.uploading = Some(CarUpload::new(p)); false }
                    Err(std::sync::mpsc::TryRecvError::Empty) => true,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => false, // handled below
                },
            };
            if ambient_idle {
                let mut i = 0;
                while i < self.rx48.len() && self.uploading.is_none() {
                    match self.rx48[i].try_recv() {
                        Ok(prep) => { self.uploading = Some(CarUpload::new(prep)); }
                        Err(std::sync::mpsc::TryRecvError::Empty) => i += 1,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.rx48.remove(i); }
                    }
                }
            }
        }
        if self.uploading.is_none() {
            let Some(rx) = &self.rx else { return };
            match rx.try_recv() {
                Ok(prep) => self.uploading = Some(CarUpload::new(prep)),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    log::info!("traffic: {} car types ready", self.factory.types.len());
                    self.rx = None;
                    return;
                }
            }
        }
        if let Some(up) = self.uploading.as_mut() {
            if up.step(renderer, budget) {
                if let Some((name, car, params, m)) = self.uploading.take().and_then(CarUpload::finish) {
                    self.models.insert(name.clone(), m);
                    if is_mission48(&name) { log::info!("mission48: mission car type {name} ready"); pending48_done(&name); } // mission48
                    self.factory.types.push((name, car, params));
                }
            }
        }
    }

    pub fn poll_roads(&mut self) {
        let Some(rx) = &self.retail_rx else { return };
        match rx.try_recv() {
            Ok(g) => {
                self.gps_roads = Some(Arc::clone(&g));
                self.retail_rx = None;
                if !self.enabled || std::env::var("STILWATER_TRAFFIC_RETAIL").as_deref() == Ok("0") {
                    return;
                }
                stilwater_traffic2::director::RETAIL.store(true, std::sync::atomic::Ordering::Relaxed);
                let names: Vec<String> = self.director.graphs.keys().cloned().collect();
                for n in names { self.director.unload_chunk(&n); }
                self.director.set_graph("retail", g);
                self.retail = true;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.retail_rx = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Lane graphs follow the resident chunks of the world.
    pub fn sync_lanes(&mut self, world: &crate::world::World) {
        self.poll_roads();
        if !self.enabled {
            return;
        }
        let mut resident: Vec<&str> = Vec::new();
        let live_ptrs: HashSet<usize> = HashSet::new();
        for (name, g) in world.traffic_lanes() {
            resident.push(name);
            if self.retail { // traffic20: masks only (truth metric), lanes come from the retail network
                if let Some(tx) = &self.mask_tx { if !self.mask_req.contains(name) { self.mask_req.insert(name.to_string()); let _ = tx.send(name.to_string()); } }
                continue;
            }
            // traffic16: raw chunk graph; sanitize + join run on the director's worker thread.
            let same = self.director.graphs.get(name).is_some_and(|h| Arc::ptr_eq(h, g));
            if !same {
                self.director.set_graph(name, g.clone());
            }
            // traffic19: request the chunk's road mask once.
            if let Some(tx) = &self.mask_tx {
                if !self.mask_req.contains(name) {
                    self.mask_req.insert(name.to_string());
                    if tx.send(name.to_string()).is_err() {
                        self.mask_tx = None;
                        self.director.mask_wait = false;
                    }
                }
            }
        }
        // traffic19: take in finished masks; forget the ones of chunks that left.
        if let Some(rx) = &self.mask_rx {
            while let Ok((name, m)) = rx.try_recv() {
                if let Some(m) = m {
                    if resident.contains(&name.as_str()) {
                        self.director.masks.insert(name, Arc::new(m));
                    }
                }
            }
        }
        self.mask_req.retain(|n| resident.contains(&n.as_str()));
        let gone_masks: Vec<String> = self.director.masks.masks.iter().filter(|m| !resident.contains(&m.0.as_str())).map(|m| m.0.clone()).collect();
        for n in gone_masks {
            self.director.masks.remove(&n);
        }
        self.lane_cache.retain(|key, _| live_ptrs.contains(key));
        let gone: Vec<String> = self.director.graphs.keys().filter(|k| !resident.contains(&k.as_str()) && k.as_str() != "retail").cloned().collect();
        for n in gone {
            self.director.unload_chunk(&n);
        }
    }

    /// One frame: `focus` = player (or camera) position, `physics` = the
    /// collision the cars' wheels ride on.
    pub fn update(&mut self, dt: f32, focus: Vec3, hour: f32, physics: &PhysicsWorld, renderer: &mut Renderer) {
        if !self.enabled {
            return;
        }
        self.sr2_drivers44.receive(renderer); // sr2anim44
        // traffic24: gunfire / explosions / melee near cars (Peds::scare -> note_danger): drivers speed off.
        let danger: Vec<(Vec3, f32)> = DANGER.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default();
        for (at, r) in danger {
            let n = self.director.alarm(at, r.clamp(15.0, 60.0), 9.0);
            if n > 0 { log::info!("traffic24 panic: {n} cars flee from {at:.1} (r {:.0})", r.clamp(15.0, 60.0)); }
        }
        let t0 = std::time::Instant::now(); // people15: perf detail
        self.receive(renderer);
        self.factory.loading53 = self.loading(); // cars53
        // cars53: with the SR1+SR2 mix, traffic starts once 2 SR1 types are up too (SR2 types are ready in < 1 s,
        // the first fill used to be all SR2 and stayed on the street) - the pre-SR2 start rule for SR1.
        let sr1_wait53 = crate::sr2_cars::on() && crate::sr2_cars::carmix53_on() && self.loading()
            && self.factory.types.iter().filter(|t| !special34(&t.0) && !crate::sr2_cars::is_sr2(&t.0)).count() < 2;
        self.factory.ready = (self.factory.types.iter().filter(|t| !special34(&t.0)).count() >= 2 && !sr1_wait53) || !self.loading(); // cars53: + sr1_wait53 // coord34: ambient types only // traffic18: 2 types (3rd+ arrive seconds later) // traffic16 (traffic17: 3 - the 4th type took > 25 s, no cars at all in a 25 s run)
        let t1 = std::time::Instant::now();
        crate::perf15::sub("traffic.recv", (t1 - t0).as_secs_f32() * 1000.0);
        { // fair115: live ambient mix for the factory
            let (mut a1, mut a2) = (0u32, 0u32);
            for c in &self.director.cars { if special34(&c.resource) { continue; } if crate::sr2_cars::looks2_118(&c.resource) { a2 += 1 } else { a1 += 1 } } // mix118: by look
            self.factory.active115 = (a1, a2);
        }
        fence150_qa(&mut self.director, physics, focus, dt); // life150 QA (#222, env only)
        steercam150(&self.director, focus, dt); // life150 QA (#205, env only)
        let before143 = fence143_before(&mut self.director, physics); // bugs143 FENCE143 (#222)
        let k178 = self.director.config.density_scale; self.director.config.density_scale = k178 * crate::mission::nat178::traffic(); // mis178 NAT178: script set_traffic_density
        self.director.update(dt, focus, hour, physics, &mut self.factory); self.director.config.density_scale = k178; for l in self.director.lot155_diag(dt) { log::info!("{l}"); } // road155 diag (env only)
        fence143_after(&mut self.director, physics, &mut self.chassis, &before143, dt); // bugs143 FENCE143
        if crate::roadcol54::diag_on() { crate::roadcol54::diag(&self.director.cars, physics, focus, dt); } // roads54: invisible-collider evidence
        crate::perf15::sub("traffic.sim", t1.elapsed().as_secs_f32() * 1000.0);
        let [rb, vs, _] = self.director.prof; // people15: lane-graph rebuild / VehicleSim::step share
        crate::perf15::sub("traffic.rebuild", rb);
        crate::perf15::sub("traffic.vsim", vs);
        let mut events = self.director.take_events();
        for e in events.drain(..) {
            match e.kind {
                stilwater_traffic2::TrafficEventKind::Spawned => {
                    if let Some(c) = self.director.car(e.vehicle_id) { if let Ok(mut g) = CENSUS115.lock() { g.0[crate::sr2_cars::is_sr2(&c.resource) as usize] += 1; } self.game115.insert(e.vehicle_id, crate::sr2_cars::is_sr2(&c.resource)); } // fair115
                    let var150 = self.director.car(e.vehicle_id).and_then(|c| crate::carvar150::paint(&c.model, e.vehicle_id as u64)); // rend150 CARVAR150: retail paint choices
                    let p = if let Some(v) = var150 { v } else if self.director.car(e.vehicle_id).is_some_and(|c| special34(&c.resource)) { [1.0; 3] } else { PAINT[e.vehicle_id as usize % PAINT.len()] }; // coord34: livery unpainted (GUESSED)
                    self.paint.insert(e.vehicle_id, p);
                    if let Some(c) = self.director.car(e.vehicle_id) { // gang178
                        let res = c.resource.clone();
                        if !self.crews178.contains_key(&e.vehicle_id) && let Some(cr) = crate::gang178::ambient_crew178(&res, e.vehicle_id) { log::info!("gang178: {res} (car {}) in the traffic, {} x {}", e.vehicle_id, cr.riders, cr.npc); self.crews178.insert(e.vehicle_id, cr); }
                        if self.factory.patrol178 && res == crate::gang178::PATROL_CAR178 { self.factory.patrol178 = false; self.cop_cars34.insert(e.vehicle_id); self.cop_riders158.insert(e.vehicle_id, 2); self.patrol178 = Some(e.vehicle_id); }
                    }
                }
                stilwater_traffic2::TrafficEventKind::Despawned => {
                    if let Some(g2) = self.game115.remove(&e.vehicle_id) { if let Ok(mut g) = CENSUS115.lock() { g.1[g2 as usize] += 1; } } // fair115
                    self.paint.remove(&e.vehicle_id);
                    self.tracks.remove(&e.vehicle_id); // traffic19
                    self.cop_cars34.remove(&e.vehicle_id); // coord34
                    self.crews178.remove(&e.vehicle_id); self.out178.remove(&e.vehicle_id); // gang178
                }
                _ => {}
            }
        }
        if !self.crews178.is_empty() { let cars = &self.director.cars; self.crews178.retain(|id, _| cars.iter().any(|c| c.id == *id)); } // gang178: + cars the player took
        crate::gang178::AMBIENT178.store(self.crews178.len() as u32, std::sync::atomic::Ordering::Relaxed); // gang178
        // traffic19: tracks for the debug map (only while the live harness runs).
        if crate::traffic_live::active() {
            self.track_t += dt;
            if self.track_t >= 0.25 {
                self.track_t = 0.0;
                for c in &self.director.cars {
                    let p = c.position();
                    if p.with_y(0.0).distance(focus.with_y(0.0)) < 170.0 {
                        let t = self.tracks.entry(c.id).or_default();
                        if t.len() < 2000 { t.push(p); }
                    }
                }
            }
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.0; // traffic18
        self.cpu = (self.cpu.0 + ms, self.cpu.1 + 1, self.cpu.2.max(ms));
        self.log_t += dt;
        if self.log_t > 5.0 {
            self.log_t = 0.0;
            log::info!("traffic18 cpu: avg {:.2} ms max {:.1} ms over {} frames (fit max {:.1} ms)", self.cpu.0 / self.cpu.1.max(1) as f32, self.cpu.2, self.cpu.1, self.director.tally.fit_ms_max);
            self.cpu = (0.0, 0, 0.0);
            log::info!("traffic: {}", self.stats(focus));
            { // world122: pile-up metric (stopped within 100 m, blocked > 10 s) + traf122 counters
                let st: Vec<&stilwater_traffic2::director::TrafficCar> = self.director.cars.iter().filter(|c| c.position().distance(focus) < 100.0 && c.sim.velocity.length() < 0.5).collect();
                let w = &stilwater_traffic2::director::W122_STATS;
                log::info!("world122 traffic: cars {} stopped<100m {} blocked>10s {} | cycle breaks {} go-round-stalled {} (traf122 {})", self.director.cars.len(), st.len(), st.iter().filter(|c| c.blocked_time > 10.0 || c.wait_t > 10.0).count(),
                    w[0].load(std::sync::atomic::Ordering::Relaxed), w[1].load(std::sync::atomic::Ordering::Relaxed), stilwater_traffic2::director::traf122_on());
                log::info!("jam138: ped-blocked creeps so far {} (on {})", stilwater_traffic2::director::JAM138_N.load(std::sync::atomic::Ordering::Relaxed), stilwater_traffic2::director::jam138_on()); // car138
                let info: Vec<String> = st.iter().filter(|c| c.blocked_time > 10.0 || c.wait_t > 10.0).take(6).map(|c| {
                    let l = self.director.cars.iter().find(|o| o.id == c.dbg_ahead);
                    format!("#{} b{:.0} w{:.0} wait{} ahead {} (lead v{:.1} wait{} ahead {} stuck{:.0}) @{:.0},{:.0}", c.id, c.blocked_time, c.wait_t, c.waiting as u8, c.dbg_ahead,
                        l.map_or(-1.0, |o| o.sim.velocity.length()), l.map_or(9, |o| o.waiting as u8), l.map_or(0, |o| o.dbg_ahead), l.map_or(-1.0, |o| o.stuck_time), c.position().x, c.position().z)
                }).collect();
                if !info.is_empty() { log::info!("world122 blocked: {}", info.join(" | ")); }
            }
            { // fair115: live SR1 / SR2 census (all, within 80 m of the focus), spawned / despawned totals
                let (mut a, mut n) = ([0u32; 2], [0u32; 2]);
                for c in &self.director.cars { if special34(&c.resource) { continue; } let k = crate::sr2_cars::is_sr2(&c.resource) as usize; a[k] += 1; if c.position().distance(focus) < 80.0 { n[k] += 1; } }
                let g = CENSUS115.lock().map(|g| *g).unwrap_or_default();
                log::info!("fair115 census: alive SR1 {} SR2 {} | within 80 m SR1 {} SR2 {} | spawned SR1 {} SR2 {} | despawned SR1 {} SR2 {} (fair115 {})", a[0], a[1], n[0], n[1], g.0[0], g.0[1], g.1[0], g.1[1], fair115_on());
                let mut lk = [0u32; 3]; // mix118: SR1-only / SR1 type SR2 also has / SR2 model
                for c in &self.director.cars { if special34(&c.resource) { continue; } lk[if crate::sr2_cars::is_sr2(&c.resource) { 2 } else if crate::sr2_cars::shared118(&c.resource) { 1 } else { 0 }] += 1; }
                log::info!("mix118 census: alive SR1-only {} | SR1 type SR2 also has {} | SR2 model {} -> looks SR1 {} : SR2 {} (mix118 {})", lk[0], lk[1], lk[2], lk[0], lk[1] + lk[2], crate::parked::mix118_on());
            }
            log::info!("traffic19 truth: {}", self.director.truth_line()); // traffic19
            log::info!("veh21 collide: {} car boxes in physics, {} pushes from the player car (max dv {:.1} m/s), {} AI overlap fixes (deepest {:.2} m)", self.collider_count, self.push_log.0, self.push_log.1, self.director.sep_stats.0, self.director.sep_stats.1);
        }
    }

    /// traffic19: top-down debug map (binary PPM) `size` m square around `centre`, 0.25 m per pixel:
    /// road mask (asphalt dark grey, sidewalk light grey, grass green), lanes (fitted blue, not fitted
    /// cyan, off-road red), car tracks (one colour per car) and cars (white box, heading tick).
    pub fn dump_map(&self, path: &str, centre: Vec3, size: f32) {
        use stilwater_traffic2::Surface;
        let px = 0.25f32;
        let n = (size / px) as i32;
        let half = size * 0.5;
        let mut img = vec![0u8; (n * n * 3) as usize];
        let d = &self.director;
        for iy in 0..n {
            for ix in 0..n {
                let p = Vec3::new(centre.x - half + (ix as f32 + 0.5) * px, centre.y, centre.z - half + (iy as f32 + 0.5) * px);
                let c: [u8; 3] = match d.masks.surface(p, 40.0) {
                    Some(Some(Surface::Road)) => [72, 72, 76],
                    Some(Some(Surface::Walk)) => [168, 166, 160],
                    Some(Some(Surface::Yard)) => [60, 105, 50],
                    Some(None) => [20, 20, 30],
                    None => [0, 0, 0],
                };
                let k = ((iy * n + ix) * 3) as usize;
                img[k..k + 3].copy_from_slice(&c);
            }
        }
        let mut put = |p: Vec3, c: [u8; 3], r: i32| {
            let ix = ((p.x - centre.x + half) / px) as i32;
            let iy = ((p.z - centre.z + half) / px) as i32;
            for dy in -r..=r { for dx in -r..=r {
                let (x, y) = (ix + dx, iy + dy);
                if x >= 0 && y >= 0 && x < n && y < n { let k = ((y * n + x) * 3) as usize; img[k..k + 3].copy_from_slice(&c); }
            } }
        };
        let line = |put: &mut dyn FnMut(Vec3, [u8; 3], i32), a: Vec3, b: Vec3, c: [u8; 3], r: i32| {
            let len = a.with_y(0.0).distance(b.with_y(0.0));
            let steps = (len / 0.1).ceil().max(1.0) as i32;
            for s in 0..=steps { put(a.lerp(b, s as f32 / steps as f32), c, r); }
        };
        let near = |p: Vec3| (p.x - centre.x).abs() < half + 20.0 && (p.z - centre.z).abs() < half + 20.0;
        for (i, e) in d.graph.edges.iter().enumerate() {
            if !e.polyline.iter().any(|p| near(*p)) { continue; }
            let c = if d.offroad.get(i) == Some(&2) { [230, 30, 30] } else if d.fit_state(i) == 3 { [60, 120, 255] } else { [40, 200, 200] };
            for w in e.polyline.windows(2) { line(&mut put, w[0], w[1], c, 0); }
            // direction tick at the lane end
            if let [.., a, b] = e.polyline.as_slice() { put(*b - (*b - *a).normalize_or_zero() * 0.6, [255, 255, 255], 0); }
        }
        let pal: [[u8; 3]; 8] = [[255, 210, 0], [255, 120, 0], [255, 0, 200], [0, 255, 120], [180, 120, 255], [255, 255, 120], [0, 230, 255], [255, 80, 80]];
        for (id, t) in &self.tracks {
            let c = pal[*id as usize % pal.len()];
            for w in t.windows(2) { line(&mut put, w[0], w[1], c, 1); }
        }
        for car in &d.cars {
            let p = car.position();
            if !near(p) { continue; }
            let f = car.sim.forward().with_y(0.0).normalize_or_zero();
            let r = Vec3::new(-f.z, 0.0, f.x);
            for a in [-2.2f32, -1.1, 0.0, 1.1, 2.2] { line(&mut put, p + f * a - r * 0.9, p + f * a + r * 0.9, [255, 255, 255], 0); }
            line(&mut put, p - f * 2.2, p + f * 3.5, [255, 255, 255], 1);
        }
        put(centre, [255, 0, 0], 3);
        let mut out = format!("P6\n{n} {n}\n255\n").into_bytes();
        out.extend_from_slice(&img);
        match std::fs::write(path, out) {
            Ok(()) => log::info!("traffic19 map: {path} ({size} m around {centre:.1})"),
            Err(e) => log::warn!("traffic19 map {path}: {e}"),
        }
    }

    /// Short status line: cars, lanes, speeds.
    pub fn stats(&self, focus: Vec3) -> String {
        let d = &self.director;
        let n = d.cars.len().max(1) as f32;
        let avg = d.cars.iter().map(|c| c.sim.velocity.length()).sum::<f32>() / n;
        let off = d.cars.iter().filter(|c| d.graph.edges.get(c.edge).is_some_and(|e| {
            let p = c.sim.position;
            e.polyline.iter().map(|q| (q.with_y(0.0) - p.with_y(0.0)).length()).fold(f32::MAX, f32::min) > 6.0
        })).count();
        let stuck = d.cars.iter().filter(|c| c.stuck_time > 2.0).count();
        let near = d.cars.iter().map(|c| c.sim.position.distance(focus)).fold(f32::MAX, f32::min);
        let near = if near.is_finite() { near } else { -1.0 };
        format!(
            "{} cars ({} types), {} chunk graphs / {} lane edges, avg speed {:.1} m/s, {} far off lane, {} stuck, nearest {:.0} m | {}",
            d.cars.len(), self.factory.types.len(), d.graphs.len(), d.graph.edges.len(), avg, off, stuck, near, self.drive_line()
        )
    }

    /// traffic18: cars around `me` (live harness): within 30/60/100 m, in the camera view, moving, nearest.
    pub fn near_line(&self, me: Vec3) -> String {
        let d = &self.director;
        let dist: Vec<f32> = d.cars.iter().map(|c| c.sim.position.distance(me)).collect();
        let within = |r: f32| dist.iter().filter(|&&x| x < r).count();
        let seen = d.cars.iter().filter(|c| d.view.is_some_and(|v| v.contains(c.sim.position, 0.0)) && c.sim.position.distance(me) < 120.0).count();
        let moving = d.cars.iter().filter(|c| c.sim.velocity.length() > 2.0).count();
        let near = dist.iter().copied().fold(f32::MAX, f32::min);
        let m = d.metrics();
        // traffic18 (debug): why slow cars are slow.
        let slow: Vec<String> = d.cars.iter().filter(|c| c.sim.velocity.length() < 2.0).take(10).map(|c| {
            let lim = ["-", "curve", "WAIT", "AHEAD", "DEADEND", "behind"].get(c.dbg_limit as usize).copied().unwrap_or("?");
            let ahead = match c.dbg_ahead { 0 => "player".to_string(), u32::MAX => "ped".to_string(), x if x == u32::MAX - 2 => "parked".to_string(), x if x == u32::MAX - 1 => "-".to_string(), x => format!("car{x}") };
            format!("#{} {:.0}m @{:.0},{:.0},{:.0} v{:.1} want{:.1} {} {} kin{} w{:.1} st{:.1} sep{} k{} v{:.2?} f{} t25{:.3?}", c.id, c.sim.position.distance(me), c.sim.position.x, c.sim.position.y, c.sim.position.z, c.sim.velocity.length(), c.dbg_desired, lim, ahead, c.kinematic as u8, c.wait_t, c.stuck_time, c.dbg_sep, c.dbg_kin, c.dbg_v, d.step_frame.wrapping_sub(c.dbg_frame), c.dbg_t25)
        }).collect();
        log::info!("traffic18 slow cars: {}", slow.join(" | "));
        // traffic22: pile-up metric = cars within 100 m standing still (< 0.5 m/s) and the longest such stop.
        let stopped: Vec<&stilwater_traffic2::director::TrafficCar> = d.cars.iter().filter(|c| c.sim.position.distance(me) < 100.0 && c.sim.velocity.length() < 0.5).collect();
        log::info!("traffic22 stopped<100m {} (blocked>10s {})", stopped.len(), stopped.iter().filter(|c| c.blocked_time > 10.0 || c.wait_t > 10.0).count());
        { // traffic24: fleeing cars and their speed (gunfire reaction check)
            let f: Vec<f32> = d.cars.iter().filter(|c| c.panic_t > 0.0).map(|c| c.sim.velocity.length()).collect();
            let n100: Vec<f32> = d.cars.iter().filter(|c| c.sim.position.distance(me) < 100.0).map(|c| c.sim.velocity.length()).collect();
            log::info!("traffic24 fleeing {} (avg {:.1} m/s) | <100m avg speed {:.1} m/s | panics total {} noground {} (none at all {})", f.len(), f.iter().sum::<f32>() / f.len().max(1) as f32, n100.iter().sum::<f32>() / n100.len().max(1) as f32, d.tally.panics, d.tally.noground, d.tally.noground_far);
        }
        { // traffic28: car distance histogram (all / in view), front-sector count, nearest-neighbour spacing, spawn histogram.
            let mut h = [0u32; 6]; let mut hv = [0u32; 6]; let mut front = 0;
            for c in &d.cars { let p = c.sim.position; let b = ((p.distance(me) / 40.0) as usize).min(5); h[b] += 1;
                if d.view.is_some_and(|v| v.contains(p, 0.0)) { hv[b] += 1; }
                if d.view.is_some_and(|v| { let f = v.forward.with_y(0.0).normalize_or(Vec3::NEG_Z); let t = (p - v.position).with_y(0.0); t.length() > 0.1 && t.dot(f) / t.length() > 0.34 }) { front += 1; } }
            let mut nn: Vec<f32> = d.cars.iter().map(|a| d.cars.iter().filter(|b| b.id != a.id).map(|b| b.sim.position.distance(a.sim.position)).fold(f32::MAX, f32::min)).filter(|x| x.is_finite()).collect();
            nn.sort_by(|a, b| a.total_cmp(b));
            let med = nn.get(nn.len() / 2).copied().unwrap_or(-1.0); let lo = nn.first().copied().unwrap_or(-1.0);
            let sp: Vec<u32> = stilwater_traffic2::director::T28_SPAWN.iter().map(|x| x.load(std::sync::atomic::Ordering::Relaxed)).collect();
            let far_v = d.cars.iter().filter(|c| d.view.is_some_and(|v| v.contains(c.sim.position, 0.0))).map(|c| c.sim.position.distance(me)).fold(0.0f32, f32::max);
            log::info!("traffic28 hist 0-40/40-80/80-120/120-160/160-200/200+: all {:?} inview {:?} | front {} of {} | nn median {:.0} min {:.0} | farthest in view {:.0} m | spawned {:?} in-view-spawns {} visible {} (city29)", h, hv, front, d.cars.len(), med, lo, far_v, &sp[..6], sp[6], sp[7]);
        }
        { // world30: single-file queues = chains of cars each <= 14 m behind the next one, same heading, same lane.
            let cs: Vec<(Vec3, Vec3, f32)> = d.cars.iter().map(|c| (c.sim.position.with_y(0.0), c.sim.forward().with_y(0.0).normalize_or_zero(), c.sim.velocity.length())).collect();
            let mut follower = vec![usize::MAX; cs.len()];
            let mut has_leader = vec![false; cs.len()];
            for (i, a) in cs.iter().enumerate() {
                let mut best = (f32::MAX, usize::MAX);
                for (j, b) in cs.iter().enumerate() {
                    if i == j || a.1.dot(b.1) < 0.9 { continue; }
                    let r = b.0 - a.0; let along = -r.dot(a.1); // b behind a
                    if along > 0.5 && along < 14.0 && (r + a.1 * along).length() < 2.5 && along < best.0 { best = (along, j); }
                }
                if best.1 != usize::MAX && !has_leader[best.1] { follower[i] = best.1; has_leader[best.1] = true; }
            }
            let (mut longest, mut in_q, mut slow_q) = (0usize, 0usize, 0usize);
            for i in 0..cs.len() {
                if has_leader[i] { continue; }
                let mut n = 1; let mut k = i; let mut slow = (cs[i].2 < 2.0) as usize;
                while follower[k] != usize::MAX && n < 64 { k = follower[k]; n += 1; slow += (cs[k].2 < 2.0) as usize; }
                longest = longest.max(n);
                if n >= 4 { in_q += n; slow_q += slow; }
            }
            log::info!("world30 queues: longest chain {longest} | cars in chains>=4: {in_q} (stopped {slow_q}) of {}", cs.len());
        }
        format!("traffic18 near: {} cars (types {}, ready {}), <30m {} <60m {} <100m {}, in view {}, moving {}, nearest {:.0} m, avg speed {:.1}, slow {} blocked {} waiting {} dead-end {} | {}",
            d.cars.len(), self.factory.types.len(), self.factory.ready, within(30.0), within(60.0), within(100.0), seen, moving,
            if near.is_finite() { near } else { -1.0 }, d.cars.iter().map(|c| c.sim.velocity.length()).sum::<f32>() / d.cars.len().max(1) as f32, m.slow, m.blocked, m.waiting_junction, m.dead_end, self.drive_line())
    }

    /// traffic17: drive-quality line (lane-centre / heading error, cars across the road, junction waits, counters).
    pub fn drive_line(&self) -> String {
        let m = self.director.metrics();
        let t = self.director.tally;
        format!(
            "drive17: lane err avg {:.2} max {:.2} m, heading err avg {:.1} max {:.0} deg, across {} off-lane {} kin {} waiting {} speed {:.1} | resnaps {} dead-ends {} switches {} jump {:.2} m spin {:.2} rad/s junction-waits {} avoids {} join kept/lost {}/{} lanes fitted {} (unfit {}, max {:.1} ms){}",
            m.lane_err_avg, m.lane_err_max, m.head_err_avg, m.head_err_max, m.across, m.off_lane, m.kinematic, m.waiting_junction, m.avg_speed,
            t.resnaps, t.dead_ends, t.switches, t.switch_jump_max, t.spin_max, t.junction_waits, t.avoids, t.join_kept, t.join_lost, t.lanes_fitted, t.lanes_unfit, t.fit_ms_max, self.jam_text143()
        )
    }

    /// bugs143 (#219): jam numbers near the camera + JUNC143 counters for the traffic log line.
    fn jam_text143(&self) -> String {
        let Some(v) = self.director.view else { return String::new() };
        let [n, s10, s30, b10] = self.director.jam143(v.position);
        let c = |k: usize| stilwater_traffic2::junc143::STATS[k].load(std::sync::atomic::Ordering::Relaxed);
        format!(" | junc143 on {}: {n} cars < 120 m, standing > 10 s {s10}, > 30 s {s30}, > 10 s in a junction {b10}; commits {} exit-full holds {} re-routes {} fail-safe {}", stilwater_traffic2::junc143::on(), c(0), c(1), c(2), c(3))
    }

    /// veh21: traffic cars become solid. Their chassis boxes (car mesh bounds, same box as the
    /// player's car) go into the physics world each frame (cars within 90 m of `focus`), so the
    /// walking player, ped rays, bullets and the player's car hit them; the velocity the player's
    /// car gave them (momentum exchange in sr-physics) is applied to their sims here.
    /// STILWATER_VEH21_COLLIDE=0 = off (traffic23: default ON).
    /// world27: `extra` = more obstacle boxes (knockable props, ids >= props_dyn::ID_BASE); returns the
    /// pushes the physics cars gave those.
    pub fn sync_colliders(&mut self, physics: &mut PhysicsWorld, focus: Vec3, extra: &[sr_physics::ObstacleBox]) -> Vec<(u32, Vec3)> {
        let mut extra_pushes = Vec::new(); // world27
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let on = *ON.get_or_init(|| std::env::var("STILWATER_VEH21_COLLIDE").map_or(true, |v| v.trim() != "0")); // traffic23: DEFAULT ON (verified walk 0 inside-car frames, drive pushes), =0 off
        if !on || !self.enabled {
            for (id, dv) in physics.take_obstacle_pushes() { if id >= crate::props_dyn::ID_BASE || bike132(id) { extra_pushes.push((id, dv)); } } // world27 // crash132: + bike boxes
            if physics.obstacle_count() > 0 || !extra.is_empty() { physics.set_obstacles(extra); } // world27: + props
            return extra_pushes;
        }
        for (id, dv) in physics.take_obstacle_pushes() {
            if id >= crate::props_dyn::ID_BASE || bike132(id) { extra_pushes.push((id, dv)); continue; } // world27: a prop box // crash132: + bike boxes
            if let Some(c) = self.director.cars.iter_mut().find(|c| c.id == id) {
                let dv_raw = dv; // drive37
                // drive37: RAM37 - the obstacle push (sr-physics obstacle_push, momentum share by both masses) is
                // applied in the ground plane only: the box contact normal tilts when the bonnet meets the AI car's
                // sill / roof edge and the vertical part launched the AI car (qa36: car 27 flew onto a planter, car 7
                // stood on its nose; cop car 51 launched to 50 m/s). Per-frame dv is also capped at the closing speed
                // that a full plastic share can give (ram37_cap). STILWATER_RAM37=0 = old (full 3D dv).
                let dv = if ram37_on() { ram37_dv(dv) } else { dv };
                c.sim.velocity += dv;
                if ram37_on() { ram37_trace_start(c.id); } // drive37
                // a hard hit spins the car a little (yaw from the off-centre push, GUESSED arcade)
                c.sim.angular_velocity += Vec3::Y * (dv.length() * 0.05).min(0.6) * if dv.dot(c.sim.rotation * Vec3::X) > 0.0 { 1.0 } else { -1.0 };
                c.blocked_time = c.blocked_time.max(1.0);
                // traffic24: a real hit from the player's car: the driver honks and speeds off.
                if dv.length() > 1.5 { c.panic_t = c.panic_t.max(7.0); c.panic_from = c.sim.position - dv; }
                self.push_log.0 += 1;
                self.push_log.1 = self.push_log.1.max(dv.length());
                if dv.length() > 1.0 { log::info!("veh21 push: car {} {} dv {:.2} m/s raw ({:.2},{:.2},{:.2}) mass {:.0}", c.id, c.resource, dv.length(), dv_raw.x, dv_raw.y, dv_raw.z, c.sim.mass); } // drive37: + raw vector, mass // traffic23: no per-frame spam for tiny nudges
                if crate::vdmg33::on() && dv.length() > 1.0 { self.vis33_hits.push((c.id, dv)); } // car33
            }
        }
        self.qa_slope177(focus); // fix177 QA only (#281)
        ram37_trace(&self.director.cars); // drive37
        // world175 SLOPE175 (#281): off-lane physics cars near the player get the guard all the time, sloped prop faces included.
        let off175: Vec<u32> = if ram37_on() && slope175() > 0 {
            self.director.cars.iter().filter(|c| !c.kinematic && c.sim.position.distance_squared(focus) < 90.0 * 90.0 && (slope175() > 1 || self.director.lane_off143(c) > SLOPE175_OFF)).map(|c| c.id).collect()
        } else { Vec::new() };
        if ram37_on() { ram37_walls(&mut self.director.cars, physics, &mut self.chassis, &off175); } // drive37 // world175
        let mut boxes = Vec::with_capacity(self.director.cars.len());
        for c in &self.director.cars {
            if c.sim.position.distance_squared(focus) > 90.0 * 90.0 { continue; }
            let cb = *self.chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
            // veh21: down to 0.25 m above the lowest point (sills): peds' knee rays and the player capsule meet the body.
            let lo_y = (c.model.bbox_min.y + 0.25).min(cb.center.y - cb.half.y);
            let hi_y = cb.center.y + cb.half.y;
            let center = Vec3::new(cb.center.x, (lo_y + hi_y) * 0.5, cb.center.z);
            let half = Vec3::new(cb.half.x, (hi_y - lo_y) * 0.5, cb.half.z);
            boxes.push(sr_physics::ObstacleBox { id: c.id, center: c.sim.position + c.sim.rotation * center, rotation: c.sim.rotation, half, velocity: c.sim.velocity, mass: c.sim.mass });
            // veh55: collider follows the drawn body (STILWATER_CARCOL55=0 = old box)
            if sr_physics::carcol55_on() && !physics.has_obstacle_shape55(c.id) {
                if let Some(s) = self.shape55.entry(c.resource.clone()).or_insert_with(|| sr_physics::CarShape55::from_car(&c.model, lo_y, center)) {
                    physics.set_obstacle_shape55(c.id, s);
                }
            }
        }
        self.collider_count = boxes.len();
        boxes.extend_from_slice(extra); // world27: knockable props
        physics.set_obstacles(&boxes);
        extra_pushes
    }

    /// fix177 QA (#281, look test of SLOPE175=1 with the normal lanes): STILWATER_SLOPE177_QA="<s>,<x>,<z>,<dx>,<dz>,<m/s>[;...]": <s> s
    /// after the first frame the nearest free physics car stands at (x, z), rolling along (dx, dz) as if the player had rammed it off its
    /// lane (same trace start as a real ram); after that its own driver goes on. No effect without the variable.
    fn qa_slope177(&mut self, focus: Vec3) {
        static Q: std::sync::Mutex<Option<(std::time::Instant, Vec<[f32; 6]>)>> = std::sync::Mutex::new(None);
        thread_local! { static USED: std::cell::RefCell<Vec<(u32, f32)>> = const { std::cell::RefCell::new(Vec::new()) }; }
        let mut g = Q.lock().unwrap_or_else(|e| e.into_inner());
        let (t0, list) = g.get_or_insert_with(|| (std::time::Instant::now(), std::env::var("STILWATER_SLOPE177_QA").unwrap_or_default().split(';')
            .filter_map(|e| <[f32; 6]>::try_from(e.split(',').filter_map(|x| x.trim().parse().ok()).collect::<Vec<f32>>()).ok()).collect()));
        let t = t0.elapsed().as_secs_f32();
        USED.with(|u| for (id, next) in u.borrow_mut().iter_mut().filter(|u| t >= u.1) {
            *next += 1.0;
            if let Some(c) = self.director.cars.iter().find(|c| c.id == *id) {
                let up = c.sim.rotation * Vec3::Y;
                log::info!("slope177: car {} at {:.1} v {:.1} up.y {:.2} kin {} off_lane {:.1}", c.id, c.sim.position, c.sim.velocity.length(), up.y, c.kinematic, self.director.lane_off143(c));
            }
        });
        let Some(i) = list.iter().position(|q| t >= q[0]) else { return };
        let q = list[i];
        let taken = USED.with(|u| u.borrow().iter().map(|x| x.0).collect::<Vec<_>>());
        let Some(c) = self.director.cars.iter_mut().filter(|c| !c.kinematic && !c.hijacked && !c.is_wreck() && !taken.contains(&c.id) && c.sim.position.distance(focus) < 200.0)
            .min_by(|a, b| a.sim.position.distance(focus).total_cmp(&b.sim.position.distance(focus))) else { return }; // none near yet: next frame
        list.remove(i);
        let d = Vec3::new(q[3], 0.0, q[4]).normalize_or(Vec3::Z);
        c.sim.position = Vec3::new(q[1], focus.y - c.model.bbox_min.y + 0.05, q[2]);
        c.sim.rotation = glam::Quat::from_rotation_y(d.x.atan2(d.z));
        c.sim.velocity = d * q[5];
        c.sim.angular_velocity = Vec3::ZERO;
        ram37_trace_start(c.id);
        USED.with(|u| u.borrow_mut().push((c.id, t)));
        log::info!("slope177: car {} {} put at {:.1} dir {:.2} at {:.1} m/s", c.id, c.resource, c.sim.position, d, q[5]);
    }

    /// fix176 HITCAR176 (#116): a car that pushes the on-foot player brakes to a stop. Retail (exe sub_82451C98, VERIFIED): under 30 mph its
    /// hit handler does nothing at all (no damage, no knockdown). fix177: the driver stands on the brake (12 m/s2, GUESSED) and holds for
    /// 1.5 s after the last touch (GUESSED); s176's drag alone settled at 2.7 m/s because the driver kept accelerating against it.
    fn contact_brake176(&mut self, id: u32) {
        let v = self.director.cars.iter().find(|c| c.id == id).map_or(0.0, |c| c.sim.velocity.with_y(0.0).length());
        HOLD177.with(|h| { let mut h = h.borrow_mut(); if let Some(e) = h.iter_mut().find(|e| e.0 == id) { e.2 = 1.5; } else { h.push((id, v, 1.5)); log::info!("fix177 HITCAR176: car {id} touches the player at {v:.1} m/s, driver brakes"); } });
    }
    /// fix177: every frame: the braking cars of `contact_brake176` (id, highest speed now, seconds left).
    fn brake_hold177(&mut self, dt: f32) {
        HOLD177.with(|h| h.borrow_mut().retain_mut(|(id, v, t)| {
            *t -= dt;
            *v = (*v - 12.0 * dt).max(0.0);
            let Some(c) = self.director.cars.iter_mut().find(|c| c.id == *id) else { return false };
            let sp = c.sim.velocity.with_y(0.0).length();
            if sp > *v { let k = *v / sp; c.sim.velocity.x *= k; c.sim.velocity.z *= k; }
            *t > 0.0
        }));
    }

    /// traffic124 CARHIT124 (#116): the traffic car whose body box (chassis box + 0.35 m capsule radius, feet..head height)
    /// overlaps the on-foot player at `feet` (velocity `pv`). The car's box was only a FIXED collider teleported each frame,
    /// so the player's kinematic capsule never got pushed: a car drove right through him. Returns the push out of the box
    /// (shallowest face, horizontal) and the closing speed; a hit car slows down and its driver holds (blocked).
    pub(crate) fn foot_hit124(&mut self, feet: Vec3, pv: Vec3) -> Option<FootHit124> {
        if !self.enabled { return None; }
        const R: f32 = 0.35; // GUESSED capsule radius (= player character radius)
        let mut best: Option<FootHit124> = None;
        for c in self.director.cars.iter_mut() {
            if c.hijacked || c.sim.position.distance_squared(feet) > 12.0 * 12.0 { continue; }
            let cb = *self.chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
            let lo_y = (c.model.bbox_min.y + 0.25).min(cb.center.y - cb.half.y);
            let hi_y = cb.center.y + cb.half.y;
            let l = c.sim.rotation.inverse() * (feet - c.sim.position);
            if l.y + 1.8 < lo_y || l.y > hi_y { continue; }
            let (dx, dz) = (l.x - cb.center.x, l.z - cb.center.z);
            let (px, pz) = (cb.half.x + R - dx.abs(), cb.half.z + R - dz.abs());
            if px <= 0.0 || pz <= 0.0 { continue; }
            let (nl, depth) = if px < pz { (Vec3::X * if dx >= 0.0 { 1.0 } else { -1.0 }, px) } else { (Vec3::Z * if dz >= 0.0 { 1.0 } else { -1.0 }, pz) };
            let n = (c.sim.rotation * nl).with_y(0.0).normalize_or_zero();
            if n == Vec3::ZERO { continue; }
            let cv = c.sim.velocity.with_y(0.0);
            // car125 CARHIT125 (#120): knockdown speed = the CAR's own speed toward the player (USER log c125_dir1: 'car 51 KNOCKS
            // the player at 10.5 m/s (car 0.0 m/s)' = the player's own sprint into a standing car). Walking into a car = just blocked.
            let impact = if carhit125_on() { cv.dot(n).max(0.0) } else { (cv - pv.with_y(0.0)).dot(n).max(0.0) };
            if let Some(top) = TOP150.get() && (top || (c.sim.velocity.length() < 1.0 && feet.y > c.sim.position.y + c.model.bbox_min.y + 0.3)) { continue; } // life150 CARTOP150 (#209)
            if best.as_ref().is_some_and(|b| b.impact >= impact) { continue; }
            best = Some(FootHit124 { id: c.id, push: n * (depth + 0.02), impact, vel: cv, speed: cv.length() });
        }
        if let Some(h) = best.as_ref() && let Some(c) = self.director.cars.iter_mut().find(|c| c.id == h.id) {
            c.blocked_time = c.blocked_time.max(1.0);
            if h.impact >= CARHIT124_KNOCK { c.sim.velocity *= 0.8; } // GUESSED: the body takes some of the car's speed
        }
        best
    }

    /// traffic124 CARACT124 (#97): body boxes of the traffic cars within 60 m of `focus` + the physics cars (the player's car,
    /// parked / mission physics cars): (centre, rotation, half extents, velocity), for the mission-NPC car-hit test.
    pub(crate) fn car_boxes124(&mut self, focus: Vec3, physics: &PhysicsWorld) -> Vec<(Vec3, glam::Quat, Vec3, Vec3)> {
        let mut out = physics.vehicle_boxes124();
        if !self.enabled { return out; }
        for c in &self.director.cars {
            if c.hijacked || c.sim.position.distance_squared(focus) > 60.0 * 60.0 { continue; }
            let cb = *self.chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
            let lo_y = (c.model.bbox_min.y + 0.25).min(cb.center.y - cb.half.y);
            let hi_y = cb.center.y + cb.half.y;
            let center = Vec3::new(cb.center.x, (lo_y + hi_y) * 0.5, cb.center.z);
            let half = Vec3::new(cb.half.x, (hi_y - lo_y) * 0.5, cb.half.z);
            out.push((c.sim.position + c.sim.rotation * center, c.sim.rotation, half, c.sim.velocity));
        }
        out
    }

    /// car33: dent the traffic cars the player's car hit (velocity change `dv` -> closing speed
    /// ~ dv * 1.6 for similar masses, GUESSED), then upload / rewrite their dented bodies.
    /// Returns world contact points + normals for crash fx.
    pub fn sync_damage33(&mut self, renderer: &mut sr_render::Renderer) -> Vec<(Vec3, Vec3, bool)> {
        let mut fx = Vec::new();
        if !crate::vdmg33::on() {
            return fx;
        }
        for (id, dv) in std::mem::take(&mut self.vis33_hits) {
            let Some(c) = self.director.cars.iter().find(|c| c.id == id) else { continue };
            let speed = dv.length() * 1.6;
            if speed < crate::vdmg33::DENT_MIN_SPEED {
                continue;
            }
            if !self.vis33.contains_key(&id) {
                let on_wheel: HashSet<usize> = crate::drive::wheel_parts(&c.model).into_iter().flatten().collect();
                match crate::vdmg33::BodyDamage::new(&c.model, &on_wheel, format!("{}#tdmg{id}", c.resource)) {
                    Some(b) => { self.vis33.insert(id, Box::new(b)); }
                    None => continue,
                }
            }
            let Some(vis) = self.vis33.get_mut(&id) else { continue };
            let inv = c.sim.rotation.inverse();
            let (cl, broke) = vis.hit(inv * dv, None, speed);
            fx.push((c.sim.position + c.sim.rotation * cl, -dv.normalize_or_zero(), broke > 0));
        }
        let live: HashSet<u32> = self.director.cars.iter().map(|c| c.id).collect();
        self.vis33.retain(|id, _| live.contains(id));
        for v in self.vis33.values_mut() {
            v.sync(renderer);
        }
        fx
    }

    /// world27: chassis boxes + velocities of the traffic cars near `focus` (they shove props by overlap).
    pub fn shover_boxes(&mut self, focus: Vec3, r: f32) -> Vec<crate::props_dyn::Shover> {
        let mut out = Vec::new();
        if !self.enabled { return out; }
        for c in &self.director.cars {
            if c.sim.position.distance_squared(focus) > r * r { continue; }
            let cb = *self.chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
            out.push(crate::props_dyn::Shover { center: c.sim.position + c.sim.rotation * cb.center, rotation: c.sim.rotation, half: cb.half, velocity: c.sim.velocity, strong: true });
        }
        out
    }

    /// traffic23: pose the drivers of the cars near `focus` (after the cars moved).
    pub(crate) fn update_drivers(&mut self, presets: &[crate::entities::GpuChar], focus: Vec3, dt: f32, phys: Option<&PhysicsWorld>) { // car138 SOLID138: + phys
        let phys = phys.filter(|_| crate::peds::solid138_on()); // car138 SOLID138 (#180): run-offs go round parked / player cars
        if !self.enabled { return; }
        self.clock158 += dt; // car132 KILL158T132
        if !self.dead158t.is_empty() { let cars = &self.director.cars; self.dead158t.retain(|k, _| cars.iter().any(|c| c.id == k.0)); }
        self.exits136(focus, dt); // car136 EXIT136
        // sr2anim44: SR2 cars get SR2 drivers once those are loaded (SR1 drivers skip them).
        let sr2d = self.sr2_drivers44.ready();
        let mut taken53: HashSet<u32> = HashSet::new(); // cars53
        if sr2d {
            let s2: Vec<crate::sr2_drivers::Sr2Seat> = self.director.cars.iter()
                .filter(|c| c.sim.position.distance_squared(focus) < 60.0 * 60.0 && self.models.contains_key(&c.resource))
                .filter(|c| !special34(&c.resource) && (crate::sr2_cars::is_sr2(&c.resource) || crate::sr2_cars::sr1jack53_on())) // cars53: + SR1 cars (SR1JACK53)
                .filter(|c| !self.dead158t.contains_key(&(c.id, 0))) /* car132 KILL158T132: a dead driver is drawn by the SR1 drivers (retail death clip) */
                .filter(|c| !self.drivers.left136.contains(&c.id)) /* car136 EXIT136: the driver got out */
                .filter_map(|c| crate::sr2_drivers::seat_of(&c.model).map(|(seat, seat_h)| crate::sr2_drivers::Sr2Seat {
                    id: c.id, car: Mat4::from_rotation_translation(c.sim.rotation, c.sim.position), seat, seat_h, steer: c.steer, speed: c.sim.forward_speed(),
                })).collect();
            // cars53: SR1 cars the SR2 drivers will draw (mirror of sr2_drivers RADIUS 55 m / MAX_DRIVERS 12, nearest
            // first); the other SR1 cars keep their SR1 drivers (no empty seats beyond the SR2 cap).
            if crate::sr2_cars::sr1jack53_on() {
                let mut d: Vec<(f32, u32)> = s2.iter().map(|s| (s.car.w_axis.truncate().distance_squared(focus), s.id)).filter(|x| x.0 < 55.0 * 55.0).collect();
                d.sort_by(|a, b| a.0.total_cmp(&b.0));
                taken53 = d.into_iter().take(12).map(|x| x.1).collect();
            }
            self.sr2_drivers44.update(&s2, focus, dt, phys); // entern86d: no physics here (old run-off) // car138 SOLID138: phys (None when =0)
        }
        let seats: Vec<crate::traffic_drivers::Seat> = self.director.cars.iter()
            .filter(|c| c.sim.position.distance_squared(focus) < 60.0 * 60.0 && self.models.contains_key(&c.resource))
            .filter(|c| !special34(&c.resource)) // coord34: no civilian behind the wheel of a police car
            .filter(|c| !(sr2d && (crate::sr2_cars::is_sr2(&c.resource) || taken53.contains(&c.id))) || self.dead158t.contains_key(&(c.id, 0))) // sr2anim44 // cars53: SR1 cars drawn by SR2 drivers // car132: + a dead driver (SR2 drivers skip him)
            .map(|c| crate::traffic_drivers::Seat {
                id: c.id,
                car: Mat4::from_rotation_translation(c.sim.rotation, c.sim.position),
                seat: crate::traffic_drivers::seat_of(&c.model),
                steer: c.steer,
                speed: c.sim.forward_speed(),
                lo: c.model.bbox_min, hi: c.model.bbox_max, // traffic24
                dead: self.dead158t.get(&(c.id, 0)).map(|t| self.clock158 - *t), pass: false, // car132
            }).collect();
        self.drivers.update(presets, focus, &seats, dt, phys); // car138 SOLID138
    }

    /// car136 EXIT136 (#161 rest): the driver of a traffic car that stopped for good (wreck) or stands still for STOP136 s while
    /// fleeing (traffic24 panic) gets out with the retail door + get-out clips (SR1 body: traffic_drivers eject136; SR2 body:
    /// sr2_drivers eject) and runs; the car is left without input (car132 dead158 coast). Triggers GUESSED (retail drivers bail out
    /// of burning / blocked cars when scared).
    fn exits136(&mut self, focus: Vec3, dt: f32) {
        if !crate::traffic_drivers::exit136_on() { return; }
        const STOP136: f32 = 1.5; /* GUESSED */
        { let cars = &self.director.cars; self.drivers.left136.retain(|id| cars.iter().any(|c| c.id == *id)); self.stop136.retain(|id, _| cars.iter().any(|c| c.id == *id)); }
        let mut go: Vec<(u32, Mat4, bool)> = Vec::new();
        for c in &self.director.cars {
            if c.hijacked || special34(&c.resource) || self.drivers.left136.contains(&c.id) || self.dead158t.contains_key(&(c.id, 0)) { continue; }
            if c.sim.position.distance_squared(focus) > 55.0 * 55.0 { continue; }
            let wreck = c.is_wreck();
            let still = c.panic_t > 0.0 && c.sim.velocity.with_y(0.0).length() < 0.5;
            let t = self.stop136.entry(c.id).or_insert(0.0);
            if still { *t += dt; } else { *t = 0.0; }
            if wreck || *t >= STOP136 { go.push((c.id, Mat4::from_rotation_translation(c.sim.rotation, c.sim.position), wreck)); }
        }
        for (id, m, wreck) in go {
            let Some(c) = self.director.cars.iter().find(|c| c.id == id) else { continue };
            let sr1 = self.drivers.eject136(id, m, &c.model, false);
            let sr2 = !sr1 && self.sr2_drivers44.eject(id, m, &c.model);
            if !sr1 && !sr2 { continue; }
            self.drivers.left136.insert(id);
            self.director.dead158.insert(id);
            log::info!("exit136: car {id} {} {} - driver out ({} body)", c.resource, if wreck { "wrecked" } else { "stopped while fleeing" }, if sr1 { "SR1" } else { "SR2" });
        }
    }

    /// coord34: police response car of `kind` (SPECIAL_CARS name) on a lane 60-140 m from `goal`, out of
    /// sight when possible, routed to the goal. None = type not loaded / no lane reaches the goal.
    pub fn spawn_police34(&mut self, kind: &str, goal: Vec3, physics: &PhysicsWorld) -> Option<u32> {
        if !self.enabled { return None; }
        let id = self.director.spawn34(kind, goal, 60.0, 140.0, physics, &mut self.factory)
            .or_else(|| self.director.spawn34(kind, goal, 35.0, 200.0, physics, &mut self.factory))?;
        self.cop_cars34.insert(id);
        log::info!("coord34: police car {id} ({kind}) spawned at {:.1} for goal {goal:.1}", self.director.car(id).map(|c| c.sim.position).unwrap_or_default());
        Some(id)
    }
    /// police35: a roadblock: `n` cars of `kind` parked across the road 45-90 m ahead of `goal` along
    /// `dir` (the player's travel direction; any street when he stands). Returns the car ids.
    pub fn spawn_block35(&mut self, kind: &str, goal: Vec3, dir: Vec3, n: usize, physics: &PhysicsWorld) -> Vec<u32> {
        if !self.enabled { return Vec::new(); }
        let ids = self.director.spawn_block35(kind, goal, dir, n, physics, &mut self.factory);
        if !ids.is_empty() { log::info!("police35: roadblock {ids:?} ({kind}) at {:.1} for goal {goal:.1}", self.director.car(ids[0]).map(|c| c.sim.position).unwrap_or_default()); }
        ids
    }
    /// coord34: street spots for on-foot officers: points on road lanes 30-60 m from `near`, on the
    /// ground (static collision) within 2.5 m of the player's height, facing him. At most 24.
    pub fn foot_spots34(&self, near: Vec3, physics: &PhysicsWorld) -> Vec<(Vec3, f32)> {
        let mut out = Vec::new();
        let g = &self.director.graph;
        for (e, edge) in g.edges.iter().enumerate() {
            let (Some(a), Some(b)) = (edge.polyline.first(), edge.polyline.last()) else { continue };
            let len = stilwater_traffic2::LaneGraph::polyline_length(&edge.polyline);
            if a.lerp(*b, 0.5).distance(near) > 60.0 + len * 0.5 { continue; }
            let mut along = 4.0;
            while along < len - 2.0 && out.len() < 64 {
                if let Some((p, _)) = g.sample_edge(e, along) {
                    let d = p.with_y(0.0).distance(near.with_y(0.0));
                    if (30.0..=60.0).contains(&d) && (p.y - near.y).abs() < 4.0 {
                        if let Some(h) = physics.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 5.0) {
                            let q = p + Vec3::Y * (2.0 - h.distance);
                            if (q.y - near.y).abs() < 2.5 {
                                let to = near - q;
                                out.push((q, to.x.atan2(to.z)));
                            }
                        }
                    }
                }
                along += 8.0;
            }
        }
        while out.len() > 24 { out = out.into_iter().step_by(2).collect(); }
        out
    }

    /// car132 KILL158T132 (#158 rest): the player's shot rays of `Combat::shots` not seen yet (origin, dir, distance to what they hit)
    /// vs the seated occupants of the traffic cars (civilian drivers; police driver + front passenger) - capsule like KILL158
    /// (feet 0.95 m under the seat locator, GUESSED), reached through the car's own hull within HULL158 m (GUESSED). Health 100
    /// per occupant (GUESSED), `dmg` per hit. Killed -> held retail death clip in the seat; a dead driver's car coasts (director).
    pub(crate) fn shots158(&mut self, shots: &[(Vec3, Vec3, f32)], dmg: f32) {
        if self.seen158 > shots.len() { self.seen158 = 0; }
        let start = self.seen158;
        self.seen158 = shots.len();
        if !self.enabled || !kill158t_on() || start >= shots.len() { return; }
        for &(o, d, dist) in &shots[start..] {
            let lim = dist + crate::mission::actors::car128::HULL158;
            let mut best: Option<(f32, u32, u8)> = None;
            for c in &self.director.cars {
                if c.hijacked || c.sim.position.distance_squared(o) > (lim + 6.0) * (lim + 6.0) { continue; }
                let cop = self.cop_cars34.contains(&c.id);
                let gang178 = self.crews178.get(&c.id).filter(|_| !self.out178.contains(&c.id)).map(|g| usize::from(g.riders)); // gang178: gang crews can be shot in their seats too
                if special34(&c.resource) && !cop && gang178.is_none() { continue; }
                let n = if let Some(g) = gang178 { g.clamp(1, 2) } else if cop { self.cop_riders158.get(&c.id).copied().unwrap_or(1).clamp(1, 2) } else { 1 };
                let m = Mat4::from_rotation_translation(c.sim.rotation, c.sim.position);
                for k in 0..n as u8 {
                    if self.dead158t.contains_key(&(c.id, k)) { continue; }
                    let seat = if k == 0 { crate::traffic_drivers::seat_of(&c.model) } else { crate::traffic_drivers::seat_of_pass(&c.model) };
                    let p = (m * seat).w_axis.truncate();
                    if let Some((t, _)) = crate::combat::ray_capsule(o, d, crate::combat::Capsule::standing(p - Vec3::Y * 0.95), lim)
                        && best.is_none_or(|b| t < b.0) { best = Some((t, c.id, k)); }
                }
            }
            let Some((t, id, k)) = best else { continue };
            let hp = self.hp158t.entry((id, k)).or_insert(100.0);
            *hp -= dmg;
            log::info!("kill158t: shot hit the {} of car {id} at {t:.2} m (hull hit {dist:.2} m), health {:.0}", if k == 0 { "driver" } else { "front passenger" }, hp.max(0.0));
            if *hp <= 0.0 {
                self.dead158t.insert((id, k), self.clock158);
                if k == 0 { self.director.dead158.insert(id); }
                log::info!("kill158t: {} of car {id} killed in the seat{}", if k == 0 { "driver" } else { "front passenger" }, if k == 0 { " - the car coasts" } else { "" });
            }
        }
    }

    /// coord34: (position, rotation, speed m/s, wrecked) of a traffic car.
    pub fn car_pose34(&self, id: u32) -> Option<(Vec3, glam::Quat, f32, bool)> {
        self.director.car(id).map(|c| (c.sim.position, c.sim.rotation, c.sim.velocity.length(), c.is_wreck()))
    }
    /// police35: (position, rotation, roof height above the car origin, half width) for the light bar / siren.
    pub fn car_roof35(&self, id: u32) -> Option<(Vec3, glam::Quat, f32, f32)> {
        self.director.car(id).map(|c| (c.sim.position, c.sim.rotation, c.model.bbox_max.y, ((c.model.bbox_max.x - c.model.bbox_min.x).abs() * 0.5).clamp(0.7, 1.5)))
    }
    /// coord34: car half width (m) from its model bounds.
    pub fn car_half_width34(&self, id: u32) -> f32 {
        self.director.car(id).map_or(1.0, |c| ((c.model.bbox_max.x - c.model.bbox_min.x).abs() * 0.5).clamp(0.7, 1.5))
    }
    /// gang178: a gang response car of `kind` ('car@variant'), placed and routed like a police car.
    pub(crate) fn spawn_gang178(&mut self, kind: &str, goal: Vec3, physics: &PhysicsWorld, crew: crate::gang178::Crew178) -> Option<u32> {
        if !self.enabled || !self.models.contains_key(kind) { return None; }
        let id = self.director.spawn34(kind, goal, 60.0, 140.0, physics, &mut self.factory)
            .or_else(|| self.director.spawn34(kind, goal, 35.0, 200.0, physics, &mut self.factory))?;
        self.crews178.insert(id, crew);
        Some(id)
    }
    /// gang178: is seat `k` of car `id` held by someone shot dead?
    pub(crate) fn dead178(&self, id: u32, k: u8) -> bool { self.dead158t.contains_key(&(id, k)) }
    pub(crate) fn crew_out178(&mut self, id: u32, out: bool) { if out { self.out178.insert(id); } else { self.out178.remove(&id); } }
    pub(crate) fn set_riders178(&mut self, id: u32, n: u8) { if let Some(c) = self.crews178.get_mut(&id) { c.riders = n; } }
    /// gang178: the people in the gang cars near `focus` (one `Drivers` per body, its clips shared with the police drivers).
    pub(crate) fn update_gang_drivers178(&mut self, actors: &crate::mission::actors::Actors, focus: Vec3, dt: f32) {
        if !self.enabled || (self.crews178.is_empty() && self.gang_drivers178.is_empty()) { return; }
        let mut by: HashMap<&str, Vec<crate::traffic_drivers::Seat>> = HashMap::new();
        for (id, g) in &self.crews178 {
            let Some(c) = self.director.car(*id).filter(|c| c.sim.position.distance_squared(focus) < 60.0 * 60.0) else { continue };
            for k in 0..g.riders.min(4) {
                let dead = self.dead158t.get(&(*id, k)).map(|t| self.clock158 - *t);
                if self.out178.contains(id) && dead.is_none() { continue; }
                let seat = match k { 0 => crate::traffic_drivers::seat_of(&c.model), 1 => crate::traffic_drivers::seat_of_pass(&c.model), _ => match crate::traffic_drivers::seat_rear178(&c.model, k == 3) { Some(s) => s, None => continue } };
                by.entry(g.npc.as_str()).or_default().push(crate::traffic_drivers::Seat { id: *id, car: Mat4::from_rotation_translation(c.sim.rotation, c.sim.position), seat, steer: c.steer, speed: c.sim.forward_speed(), lo: c.model.bbox_min, hi: c.model.bbox_max, dead, pass: k > 0 });
            }
        }
        for (npc, d) in self.gang_drivers178.iter_mut() { if !by.contains_key(npc.as_str()) { d.update(&[], focus, &[], dt, None); } }
        for (npc, seats) in by {
            let Some(body) = actors.gpu_char(npc) else { continue };
            if !self.gang_drivers178.contains_key(npc) { let Some(d) = self.cop_drivers34.sibling178() else { continue }; self.gang_drivers178.insert(npc.to_owned(), d); }
            if let Some(d) = self.gang_drivers178.get_mut(npc) { d.update(std::slice::from_ref(body), focus, &seats, dt, None); }
        }
    }
    pub(crate) fn gang_driver_instances178<'a>(&'a self, actors: &'a crate::mission::actors::Actors) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        if self.enabled { for (npc, d) in &self.gang_drivers178 { if let Some(b) = actors.gpu_char(npc) { d.instances(std::slice::from_ref(b), &mut out); } } }
        out
    }
    /// coord34: cop drivers (officer preset from the police actors) in police cars still occupied.
    pub(crate) fn update_cop_drivers34(&mut self, officer: Option<&crate::entities::GpuChar>, focus: Vec3, dt: f32) {
        let Some(o) = officer.filter(|_| self.enabled) else { self.cop_drivers34.update(&[], focus, &[], dt, None); return }; // car138: + phys None
        /* car132 KILL158T132: + the front passenger officer (2 riders) and occupants killed in the seat (stay after the unload) */
        let k158 = kill158t_on();
        let (cops, riders, deadm, clock) = (&self.cop_cars34, &self.cop_riders158, &self.dead158t, self.clock158);
        let seats: Vec<crate::traffic_drivers::Seat> = self.director.cars.iter()
            .filter(|c| c.sim.position.distance_squared(focus) < 60.0 * 60.0)
            .flat_map(|c| {
                let live = cops.contains(&c.id);
                let n = if k158 && live { riders.get(&c.id).copied().unwrap_or(1).clamp(1, 2) } else { 1 };
                (0..2u8).filter_map(move |k| {
                    let dead = deadm.get(&(c.id, k)).map(|t| clock - *t);
                    if !((live && (k as usize) < n) || dead.is_some()) { return None; }
                    Some(crate::traffic_drivers::Seat {
                        id: c.id,
                        car: Mat4::from_rotation_translation(c.sim.rotation, c.sim.position),
                        seat: if k == 0 { crate::traffic_drivers::seat_of(&c.model) } else { crate::traffic_drivers::seat_of_pass(&c.model) },
                        steer: c.steer,
                        speed: c.sim.forward_speed(),
                        lo: c.model.bbox_min, hi: c.model.bbox_max,
                        dead, pass: k == 1,
                    })
                })
            }).collect();
        self.cop_drivers34.update(std::slice::from_ref(o), focus, &seats, dt, None); // car138: + phys None (cops: COPOUT131 path)
    }
    pub(crate) fn cop_driver_instances34<'a>(&'a self, officer: Option<&'a crate::entities::GpuChar>) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        if let (true, Some(o)) = (self.enabled, officer) { self.cop_drivers34.instances(std::slice::from_ref(o), &mut out); }
        out
    }

    /// traffic23: the drivers to draw.
    pub(crate) fn driver_instances<'a>(&'a self, presets: &'a [crate::entities::GpuChar]) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        if self.enabled { self.drivers.instances(presets, &mut out); }
        if self.enabled { self.sr2_drivers44.instances(&mut out); } // sr2anim44
        out
    }

    /// Cars to draw.
    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        if !self.enabled {
            return out;
        }
        for c in &self.director.cars {
            let Some(m) = self.models.get(&c.resource) else { continue };
            let paint = self.paint.get(&c.id).copied().unwrap_or(PAINT[0]);
            let car = Mat4::from_rotation_translation(c.sim.rotation, c.sim.position);
            // traffic24: STILWATER_T24_NOBODY=1 hides the car bodies (debug: see the drivers vs the wheels).
            static NOBODY: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if !*NOBODY.get_or_init(|| std::env::var("STILWATER_T24_NOBODY").is_ok_and(|v| v.trim() == "1")) {
                let body = self.vis33.get(&c.id).and_then(|v| v.model()).unwrap_or(&m.body); // car33: dented copy
                // world175 STEERNPC175 (#205): near NPC cars turn the wheel with the drivers' hands (same curve as traffic_drivers.rs STEER141); the
                // door-less body has no wheel in it at all, so it always gets one. Default ON (LOOKED s176), STILWATER_STEERNPC175=0 = old.
                let dented175 = self.vis33.get(&c.id).is_some_and(|v| v.model().is_some());
                let wheel175 = m.steer173.as_ref().filter(|_| steernpc175() && !dented175 && self.director.view.is_none_or(|v| v.position.distance_squared(c.sim.position) < 30.0 * 30.0)).map(|s| {
                    let x = (c.steer.abs() * 2.0).min(1.0);
                    let a = (x * x * (3.0 - 2.0 * x)).copysign(c.steer) * crate::drive::WHEEL173_MAX;
                    (s, car * Mat4::from_translation(s.pivot) * Mat4::from_quat(glam::Quat::from_axis_angle(s.axis, a)))
                });
                if let Some((s, t)) = wheel175 { out.push(EntityInstance { model: &s.wheel, transform: t, palette: None, paint }); }
                let body = match wheel175 { Some((s, _)) => &s.nowheel, None => body };
                // car131b COPOUT131: officers getting out swing the front doors (door-less body + door parts, drive.rs push_body; not on a dented copy)
                if let (Some(dr), Some(nb), false) = (crate::mission::actors::car128::traffic_doors131(c.id), m.nodoor.as_ref(), self.vis33.get(&c.id).is_some_and(|v| v.model().is_some())) {
                    out.push(EntityInstance { model: nb, transform: car, palette: None, paint });
                    let geo = crate::veh_enter::front_doors(&c.model);
                    for (part, dm) in &m.doors {
                        if let Some(g) = geo.iter().find(|g| g.part == *part) {
                            out.push(EntityInstance { model: dm, transform: car * g.transform(if g.side > 0.0 { dr[0] } else { dr[1] }), palette: None, paint });
                        }
                    }
                } else {
                out.push(EntityInstance { model: body, transform: car, palette: None, paint });
                } // car131b
            }
            // traffic28: far LOD - no wheel draws beyond 110 m from the camera (a wheel is ~3 px there; 40 cars x 4 wheels).
            if stilwater_traffic2::director::t28_on() && self.director.view.is_some_and(|v| v.position.distance_squared(c.sim.position) > 110.0 * 110.0) { continue; }
            for (wi, rest, model) in &m.wheels {
                let t = car * Mat4::from(c.sim.wheel_offset(*wi)) * *rest;
                out.push(EntityInstance { model, transform: t, palette: None, paint });
            }
        }
        out
    }

    /// crowd22: loaded car types (name, car, handling) for parked cars (parked.rs), and their GPU models.
    pub fn parked_types(&self) -> Vec<(&str, &Car, &HandlingParams)> {
        if !self.enabled { return Vec::new(); }
        self.factory.types.iter().filter(|t| self.models.contains_key(&t.0) && !special34(&t.0)).map(|t| (t.0.as_str(), &t.1, &t.2)).collect()
    }
    pub fn car_models(&self) -> &HashMap<String, CarModels> { &self.models }

    /// sr2cars44: remove the moving car whose body is nearest `p` (<= `radius` m outside its chassis box)
    /// for a player hijack -> (resource, car, handling, sim state, paint, old id). Only loaded types
    /// (Drive draws it with the borrowed model); its driver / collider drop out next frame.
    pub(crate) fn take_car44(&mut self, p: Vec3, radius: f32) -> Option<(String, Car, HandlingParams, sr_vehicle::sim::VehicleSim, [f32; 3], u32)> {
        if !self.enabled { return None; }
        let mut best: Option<(f32, usize)> = None;
        for (i, c) in self.director.cars.iter().enumerate() {
            if c.is_wreck() || c.kinematic || !self.models.contains_key(&c.resource) { continue; }
            let cb = *self.chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
            let local = c.sim.rotation.inverse() * (p - (c.sim.position + c.sim.rotation * cb.center));
            let out = (local.abs() - cb.half).max(Vec3::ZERO);
            let d = Vec3::new(out.x, 0.0, out.z).length();
            if d <= radius && local.y.abs() < cb.half.y + 2.5 && best.is_none_or(|(b, _)| d < b) { best = Some((d, i)); }
        }
        let (_, i) = best?;
        let params = self.factory.types.iter().find(|t| t.0 == self.director.cars[i].resource).map(|t| t.2.clone())?;
        let c = self.director.cars.remove(i);
        let paint = self.paint.remove(&c.id).unwrap_or(PAINT[0]);
        self.vis33.remove(&c.id);
        self.cop_cars34.remove(&c.id);
        self.tracks.remove(&c.id);
        Some((c.resource, c.model, params, c.sim, paint, c.id))
    }

    /// Positions of the cars (for the screenshot camera).
    pub fn positions(&self) -> Vec<(Vec3, Vec3)> {
        self.director.cars.iter().map(|c| (c.sim.position, c.sim.forward())).collect()
    }
}

/// `--traffic-demo` screenshot: after the walk wait, run traffic for `secs`
/// seconds and put the camera behind/above the car nearest the player.
pub fn screenshot_demo(
    traffic: &mut TrafficRuntime,
    player: &mut crate::player::Player,
    cam: &mut sr_render::FlyCamera,
    world: &crate::world::World,
    renderer: &mut Renderer,
    secs: f32,
) -> Option<u32> {
    let focus = if player.active { player.position() } else { cam.pos };
    traffic.sync_lanes(world);
    traffic.director.rebuild_blocking(std::time::Duration::from_secs(10)); // traffic16
    let t0 = std::time::Instant::now();
    while traffic.loading() && t0.elapsed().as_secs() < 120 {
        traffic.receive(renderer);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let dt = 1.0 / 30.0;
    let steps = (secs / dt) as usize;
    traffic.director.fit_budget_ms = 8.0; // traffic17: headless demo - fit lanes faster
    let mut tracks: HashMap<u32, Vec<Vec3>> = HashMap::new();
    // traffic17: time-averaged drive metrics over the run (after a 3 s settle).
    let (mut n_m, mut s_err, mut s_head, mut s_speed, mut max_err, mut max_head, mut s_across, mut s_off, mut s_cars) = (0u32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32, 0usize, 0usize, 0usize);
    for i in 0..steps {
        traffic.update(dt, focus, 12.0, player.physics(), renderer);
        if i as f32 * dt > 3.0 && i % 3 == 0 {
            let m = traffic.director.metrics();
            if m.cars > 0 {
                n_m += 1; s_err += m.lane_err_avg; s_head += m.head_err_avg; s_speed += m.avg_speed;
                max_err = max_err.max(m.lane_err_max); max_head = max_head.max(m.head_err_max);
                s_across += m.across; s_off += m.off_lane; s_cars += m.cars;
            }
        }
        if i % 3 == 0 {
            for c in &traffic.director.cars {
                tracks.entry(c.id).or_default().push(c.sim.position);
            }
        }
        if i % 150 == 0 {
            log::info!("traffic-demo t={:.0}s: {}", i as f32 * dt, traffic.stats(focus));
        }
    }
    log::info!("traffic-demo done: {}", traffic.stats(focus));
    let k = n_m.max(1) as f32;
    log::info!(
        "traffic17 DRIVE SUMMARY over {:.0} s: lane err avg {:.2} m (max {:.2}), heading err avg {:.1} deg (max {:.0}), across {:.2}% off-lane {:.2}% of car-samples, avg speed {:.1} m/s, cars avg {:.1}",
        secs, s_err / k, max_err, s_head / k, max_head, 100.0 * s_across as f32 / s_cars.max(1) as f32, 100.0 * s_off as f32 / s_cars.max(1) as f32, s_speed / k, s_cars as f32 / k
    );
    let path = std::env::var("TRAFFIC_MAP").unwrap_or_else(|_| "out/traffic_map.ppm".into());
    write_map(&path, &traffic.director.graph, &tracks, focus);
    for c in &traffic.director.cars {
        log::info!(
            "traffic-demo car {} {} at ({:.1},{:.1},{:.1}) speed {:.1} up {:.2} stuck {:.1} kin {} wait {} dead-end {}",
            c.id, c.resource, c.sim.position.x, c.sim.position.y, c.sim.position.z, c.sim.velocity.length(), c.sim.up().y, c.stuck_time, c.kinematic, c.waiting, c.dead_end
        );
    }
    // Camera: behind and above the nearest car with a clear line of sight (traffic16: was often inside a tree/wall).
    let mut cars: Vec<(Vec3, Vec3, u32)> = traffic.director.cars.iter().filter(|c| c.sim.velocity.length() > 2.0 || std::env::var("TRAFFIC_DEMO_ANY").is_ok()).map(|c| (c.sim.position, c.sim.forward(), c.id)).collect();
    cars.sort_by(|a, b| a.0.distance(focus).total_cmp(&b.0.distance(focus)));
    let ground = player.physics();
    let clear = |from: Vec3, to: Vec3| {
        let d = to - from;
        let len = d.length();
        len < 0.1 || sr_vehicle::sim::Ground::raycast(ground, from, d / len, len).is_none()
    };
    let pick = cars.iter().find_map(|&(p, f, id)| {
        let f = f.with_y(0.0).normalize_or_zero();
        [(14.0f32, 6.0f32), (10.0, 4.0), (18.0, 9.0)].iter().map(|&(back, up)| p - f * back + Vec3::Y * up).find(|&c| clear(p + Vec3::Y * 1.2, c)).map(|c| (p, f, c, id))
    });
    let tracked = pick.map(|x| x.3);
    if let Some((p, f, c, _)) = pick {
        cam.pos = c;
        let look = (p - c).normalize_or_zero();
        cam.yaw_deg = (-look.x).atan2(-look.z).to_degrees().rem_euclid(360.0);
        cam.pitch_deg = look.y.asin().to_degrees();
        let _ = f;
        log::info!("traffic-demo camera behind car at {p:?}");
    }
    tracked
}

/// traffic17: `STILWATER_TRAFFIC_SEQ="N,dt"` after `--traffic-demo`: keep simulating and put the camera
/// behind/above car `id` (chase cam, smoothed) for each of N frames `dt` seconds apart.
pub fn seq_step(traffic: &mut TrafficRuntime, id: Option<u32>, focus: Vec3, physics: &PhysicsWorld, renderer: &mut Renderer, cam: &mut sr_render::FlyCamera, secs: f32) {
    let dt = 1.0 / 30.0;
    let steps = (secs / dt).round().max(1.0) as usize;
    for _ in 0..steps {
        traffic.update(dt, focus, 12.0, physics, renderer);
    }
    let Some(c) = id.and_then(|id| traffic.director.car(id)) else { return };
    let p = c.sim.position;
    let f = c.sim.forward().with_y(0.0).normalize_or_zero();
    cam.pos = p - f * 13.0 + Vec3::Y * 6.0;
    let look = (p + Vec3::Y * 0.8 - cam.pos).normalize_or_zero();
    cam.yaw_deg = (-look.x).atan2(-look.z).to_degrees().rem_euclid(360.0);
    cam.pitch_deg = look.y.asin().to_degrees();
    // traffic17: road cross-profile under the car (curb steps?) + fit state of its lane.
    let r = Vec3::new(-f.z, 0.0, f.x);
    let prof: Vec<String> = (-24..=24).map(|k| {
        let q = p + r * (k as f32 * 0.5);
        sr_vehicle::sim::Ground::raycast(physics, q + Vec3::Y * 4.0, Vec3::NEG_Y, 10.0).map_or("--".to_string(), |h| format!("{:.0}", (q.y + 4.0 - h.distance - p.y) * 100.0))
    }).collect();
    log::info!("traffic17 profile (cm, -12..+12 m right of car, fit {}): {}", traffic.director.fit_state(c.edge), prof.join(" "));
    log::info!("traffic17 seq: car {} at ({:.1},{:.1},{:.1}) speed {:.1} kin {} wait {} | {}", c.id, p.x, p.y, p.z, c.sim.velocity.length(), c.kinematic, c.waiting, traffic.drive_line());
}

/// Debug map (PPM, 0.5 m per pixel, 400 m around `focus`): lane edges grey,
/// lane start points dark, car tracks red (start green).
fn write_map(path: &str, graph: &stilwater_traffic2::LaneGraph, tracks: &HashMap<u32, Vec<Vec3>>, focus: Vec3) {
    const N: usize = 800;
    let mut img = vec![255u8; N * N * 3];
    let px = |p: Vec3| -> Option<(usize, usize)> {
        let x = ((p.x - focus.x) * 2.0 + N as f32 / 2.0) as i64;
        let y = ((p.z - focus.z) * 2.0 + N as f32 / 2.0) as i64;
        (x >= 0 && y >= 0 && (x as usize) < N && (y as usize) < N).then_some((x as usize, y as usize))
    };
    let mut put = |img: &mut Vec<u8>, p: Vec3, c: [u8; 3]| {
        if let Some((x, y)) = px(p) {
            let i = (y * N + x) * 3;
            img[i..i + 3].copy_from_slice(&c);
        }
    };
    for e in &graph.edges {
        for w in e.polyline.windows(2) {
            for k in 0..8 {
                put(&mut img, w[0].lerp(w[1], k as f32 / 8.0), [150, 150, 150]);
            }
        }
        if let Some(p) = e.polyline.first() {
            put(&mut img, *p, [60, 60, 200]);
        }
    }
    for t in tracks.values() {
        for (i, p) in t.iter().enumerate() {
            put(&mut img, *p, if i == 0 { [0, 200, 0] } else { [220, 0, 0] });
        }
    }
    put(&mut img, focus, [0, 0, 0]);
    let mut out = format!("P6\n{N} {N}\n255\n").into_bytes();
    out.extend_from_slice(&img);
    match std::fs::write(path, out) {
        Ok(()) => log::info!("traffic-demo: map written to {path}"),
        Err(e) => log::warn!("traffic-demo: map {path}: {e}"),
    }
}

// drive37: RAM37 - rammed AI car stays on its wheels (see sync_colliders).
pub fn ram37_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RAM37").map_or(true, |v| v.trim() != "0"))
}

/// drive37: the push an AI car takes from a physics car: horizontal only (no vertical launch from a
/// tilted box normal; gravity / suspension handle y), and at most RAM37_MAX m/s in one frame
/// (a 20 m/s ram on an equal-mass car gives (1+e)/2*20 = 11.5 m/s; 2 pushes in a frame no more).
pub fn ram37_dv(dv: Vec3) -> Vec3 {
    const RAM37_MAX: f32 = 14.0; // GUESSED: > 1.15 * 0.6 * 20 m/s (light car hit by a heavier one)
    let h = dv.with_y(0.0);
    let l = h.length();
    if l > RAM37_MAX { h * (RAM37_MAX / l) } else { h }
}

static RAM37_TRACE: std::sync::Mutex<Vec<(u32, f32, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());

fn ram37_trace_start(id: u32) {
    if let Ok(mut g) = RAM37_TRACE.lock() {
        if let Some(e) = g.iter_mut().find(|e| e.0 == id) { e.1 = 0.0; } else { g.push((id, 0.0, std::time::Instant::now())); }
    }
}

/// drive37 diag: 4 s after a push, log the hit car's height / up.y / speed every 0.25 s ('ram37 trace').
fn ram37_trace(cars: &[stilwater_traffic2::TrafficCar]) {
    let Ok(mut g) = RAM37_TRACE.lock() else { return };
    let now = std::time::Instant::now();
    g.retain_mut(|e| {
        let dt = now.duration_since(e.2).as_secs_f32();
        e.2 = now;
        let before = e.1;
        e.1 += dt;
        let Some(c) = cars.iter().find(|c| c.id == e.0) else { return false };
        if (e.1 / 0.25) as i32 != (before / 0.25) as i32 || before == 0.0 {
            let v = c.sim.velocity;
            log::info!("ram37 trace: car {} t {:.2} pos ({:.1},{:.2},{:.1}) up.y {:.2} v ({:.1},{:.1},{:.1}) |v| {:.1} angv {:.2} kin {}", c.id, e.1, c.sim.position.x, c.sim.position.y, c.sim.position.z, c.sim.up().y, v.x, v.y, v.z, v.length(), c.sim.angular_velocity.length(), c.kinematic);
        }
        e.1 < 4.0
    });
}

// ---------------------------------------------------------------------------------------------------------------------------
// bugs143 FENCE143 (#222 USER s141 'a police car drove straight THROUGH a fence, not knocked over').
// CAUSE (VERIFIED code): traffic / police cars near the player ride on wheel rays only (VehicleSim::step), their body never touches
// the static city; knockable fence panels are shoved (props_dyn shovers), but SOLID fences / walls had no effect. And a chasing police
// car within 45 m steers straight at the player (police35), across yards and fences.
// NOW: (1) a chasing car steers straight only while the line to the player is free of solid statics (3 rays, bumper height), else it
// follows the lanes; (2) a near car that is off its lane (> LANE_OFF143, chasing, fleeing or shoved) is stopped by walls like RAM37.
// On-lane traffic is left alone (props standing in retail lanes would jam it). Numbers GUESSED. DEFAULT OFF (unproven at the s143 wrap), STILWATER_FENCE143=1 = on.
// ---------------------------------------------------------------------------------------------------------------------------
const LANE_OFF143: f32 = 1.5;
fn fence143_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FENCE143").is_ok_and(|v| v.trim() == "1") || fence152_on())
}
/// npc152 FENCE152 (#222): FENCE143 that really runs: a CHASING police car is tested whatever its distance to a lane (the s143 gate
/// 'more than 1.5 m off the lane' skipped it at roadside fences) and the rays also see soft statics. STILWATER_FENCE152=0 = old.
fn fence152_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FENCE152").map_or(true, |v| v.trim() != "0"))
}
fn wall_ray152(p: &PhysicsWorld, o: Vec3, d: Vec3, m: f32) -> Option<sr_physics::RayHit> { if fence152_on() { p.raycast_walls152(o, d, m) } else { p.raycast_static(o, d, m) } }
/// life150 QA (#205, STILWATER_STEERCAM150=1): render camera in front of the windscreen of the near traffic car that turns hardest
/// (kept 3 s), so the NPC driver's arms can be looked at.
fn steercam150(d: &TrafficDirector, focus: Vec3, dt: f32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_STEERCAM150").is_ok_and(|v| v.trim() == "1")) { return; }
    static S: std::sync::Mutex<(Option<u32>, f32)> = std::sync::Mutex::new((None, 0.0));
    let Ok(mut s) = S.lock() else { return };
    s.1 += dt;
    if s.1 > 3.0 || s.0.is_none_or(|id| !d.cars.iter().any(|c| c.id == id)) {
        s.0 = d.cars.iter().filter(|c| !c.hijacked && !c.is_wreck() && c.sim.position.distance(focus) < 45.0 && c.steer.abs() > 0.12 && !crate::sr2_cars::is_sr2(&c.resource)).max_by(|a, b| a.steer.abs().total_cmp(&b.steer.abs())).map(|c| c.id);
        s.1 = 0.0;
    }
    let Some(c) = s.0.and_then(|id| d.cars.iter().find(|c| c.id == id)) else { return };
    let (mn, mx) = (c.model.bbox_min, c.model.bbox_max);
    let at = c.sim.position + c.sim.rotation * Vec3::new(0.35 * mx.x, mn.y + (mx.y - mn.y) * 0.72, 0.0);
    let cam = c.sim.position + c.sim.rotation * Vec3::new(0.35 * mx.x, mx.y + 0.15, mx.z * 0.95);
    let l = at - cam;
    if let Ok(mut v) = crate::mission::actors::VQA_CAM124.lock() { *v = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees())); }
    static T: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if T.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 20 == 0 { log::info!("steercam150: car {} {} steer {:+.2} speed {:.1}", c.id, c.resource, c.steer, c.sim.velocity.length()); }
}
/// life150 QA (#222, STILWATER_FENCE150_QA=1): every 9 s (4 times) a near traffic car is put 8-22 m in front of a thin solid wall / fence
/// with open ground behind it and gets a 'chase' goal 12 m behind that wall (= police car chasing a player who stands behind a fence);
/// fixed side camera at the wall; logs on which side of the wall the car is 4 s later.
fn fence150_qa(d: &mut TrafficDirector, physics: &PhysicsWorld, focus: Vec3, dt: f32) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_FENCE150_QA").is_ok_and(|v| v.trim() == "1")) { return; }
    #[derive(Default)]
    struct Q { t: f32, n: u32, run: Option<(u32, Vec3, Vec3, f32)>, used: Vec<Vec3> }
    static S: std::sync::Mutex<Option<Q>> = std::sync::Mutex::new(None);
    let Ok(mut g) = S.lock() else { return };
    let q = g.get_or_insert_with(Q::default);
    q.t += dt;
    if let Some((id, wall, dir, t)) = q.run {
        let t2 = t + dt;
        q.run = Some((id, wall, dir, t2));
        if let Some(c) = d.cars.iter().find(|c| c.id == id) {
            if (t * 2.0) as i32 != (t2 * 2.0) as i32 || (t < 4.0 && t2 >= 4.0) {
                let s = (c.sim.position - wall).dot(dir);
                log::info!("fence150 qa: trial {} t {t2:.1} car {id} {:.1} m {} the wall, speed {:.1}", q.n, s.abs(), if s > 0.0 { "BEHIND (went through)" } else { "before" }, c.sim.velocity.length());
            }
        }
        if t2 > 5.0 { d.pursue34.remove(&id); q.run = None; q.t = 6.0; if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; } }
        return;
    }
    if q.t < 10.0 || q.n >= 4 { return; }
    q.t = 8.0;
    let mut best: Option<(f32, usize, Vec3, Vec3)> = None;
    for (i, c) in d.cars.iter().enumerate().filter(|(_, c)| !c.kinematic && !c.hijacked && !c.is_wreck() && c.sim.position.distance(focus) < 80.0) {
        let a = bumper143(c);
        for k in 0..24 {
            let an = k as f32 * std::f32::consts::TAU / 24.0;
            let dir = Vec3::new(an.sin(), 0.0, an.cos());
            let Some(h) = physics.raycast_static(a, dir, 22.0).filter(|h| h.normal.y.abs() < 0.3 && h.distance > 8.0 && h.normal.dot(dir).abs() > 0.8) else { continue };
            if q.used.iter().any(|u| u.distance(h.point) < 6.0) { continue; }
            let b = h.point + dir * 1.2;
            let thin = physics.raycast_static(b, -dir, 1.19).is_some();
            let open = physics.raycast_static(b, dir, 9.0).is_none();
            let gnd = physics.raycast_static(b + dir * 3.0 + Vec3::Y, Vec3::NEG_Y, 3.0).is_some_and(|g| (g.point.y - (a.y - 0.7)).abs() < 1.0);
            let smooth = (1..6).all(|s| physics.raycast_static(a + dir * (h.distance * s as f32 / 6.0), Vec3::NEG_Y, 2.5).is_some_and(|g| (g.point.y - (a.y - 0.7)).abs() < 0.5));
            let sc = (h.distance - 13.0).abs();
            let sd = Vec3::new(dir.z, 0.0, -dir.x); // npc152: the wall must go on 4 m to both sides (no driving round its end)
            let broad = [-4.0f32, -2.0, 2.0, 4.0].iter().all(|o| physics.raycast_static(h.point - dir * 2.0 + sd * *o, dir, 4.0).is_some_and(|g| (g.distance - 2.0).abs() < 1.5));
            if thin && open && gnd && smooth && broad && best.is_none_or(|b| sc < b.0) { best = Some((sc, i, h.point, dir)); }
        }
    }
    let Some((_, i, wall, dir)) = best else { log::info!("fence150 qa: no thin wall near a traffic car"); return };
    q.n += 1; q.used.push(wall);
    let c = &mut d.cars[i];
    c.sim.rotation = glam::Quat::from_rotation_y(dir.x.atan2(dir.z));
    c.sim.velocity = dir * 12.0; // npc152: was 8
    c.sim.angular_velocity = Vec3::ZERO;
    let (id, y) = (c.id, c.sim.position.y);
    let goal = wall + dir * 12.0;
    d.pursue34.insert(id, stilwater_traffic2::director::pursuit34::Pursuit34 { goal: Vec3::new(goal.x, y, goal.z), planned_goal: goal, replan: 99.0, reach: 0.0, chase: true, goal_vel: Vec3::ZERO });
    q.run = Some((id, wall, dir, 0.0));
    let side = Vec3::new(dir.z, 0.0, -dir.x);
    let side = if physics.raycast_static(wall - dir * 2.0, side, 9.0).is_none() { side } else { -side };
    let cam = wall - dir * 5.0 + side * 8.0 + Vec3::Y * 2.5;
    let l = wall - cam;
    if let Ok(mut v) = crate::mission::actors::VQA_CAM124.lock() { *v = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees())); }
    log::info!("fence150 qa: trial {} car {id} at {:.1?} chases through the wall at {wall:.1?} dir {dir:.2?}", q.n, d.cars[i].sim.position);
}
/// bumper height point of a traffic car (0.7 m above the road under it).
fn bumper143(c: &stilwater_traffic2::TrafficCar) -> Vec3 { c.sim.position + Vec3::Y * (0.7 - c.ride) }
/// Direct-chase line test; returns the bumper points of the near physics cars (pass-through count in `fence143_after`).
fn fence143_before(d: &mut TrafficDirector, physics: &PhysicsWorld) -> HashMap<u32, Vec3> {
    d.no_direct143.clear();
    if fence143_on() {
        for c in d.cars.iter().filter(|c| !c.kinematic) {
            let Some(p) = d.pursue34.get(&c.id).filter(|p| p.chase) else { continue };
            let a = bumper143(c);
            let to = (p.goal - c.sim.position).with_y(0.0);
            let len = to.length();
            if !(3.0..60.0).contains(&len) { continue; }
            let dir = Vec3::new(to.x, p.goal.y - c.sim.position.y, to.z) / len;
            let side = Vec3::new(to.z, 0.0, -to.x) / len;
            if [0.0f32, -0.9, 0.9].iter().any(|k| wall_ray152(physics, a + side * *k, dir, len - 2.0).is_some_and(|h| h.normal.y.abs() < 0.6)) { d.no_direct143.insert(c.id); }
        }
    }
    d.cars.iter().filter(|c| !c.kinematic && !c.hijacked).map(|c| (c.id, bumper143(c))).collect()
}
fn fence143_after(d: &mut TrafficDirector, physics: &PhysicsWorld, chassis: &mut HashMap<String, sr_physics::ChassisBox>, before: &HashMap<u32, Vec3>, dt: f32) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    static THROUGH: AtomicU32 = AtomicU32::new(0);
    static WALLS: AtomicU32 = AtomicU32::new(0);
    let off: Vec<bool> = d.cars.iter().map(|c| !c.kinematic && !c.hijacked && before.contains_key(&c.id) && (d.lane_off143(c) > LANE_OFF143 || (fence152_on() && d.pursue34.get(&c.id).is_some_and(|p| p.chase)))).collect(); // npc152
    for (c, off) in d.cars.iter_mut().zip(off) {
        if fence152_diag() && let Some(a) = before.get(&c.id) { // npc152: evidence for every near car, both switch states
            let (b, v) = (bumper143(c), bumper143(c) - *a);
            let l = v.length();
            if l > 0.01 && l < 3.0 && let Some(h) = physics.raycast_walls152(*a, v / l, l) && h.normal.y.abs() < 0.6 {
                log::info!("fence152 diag: car {} {} centre THROUGH a wall at ({:.1},{:.1},{:.1}) -> {b:.1?} (chasing {}, gated {off})", c.id, c.resource, h.point.x, h.point.y, h.point.z, d.pursue34.contains_key(&c.id));
            }
        }
        if !off { continue; }
        let vh = c.sim.velocity.with_y(0.0);
        let sp = vh.length();
        if sp < 0.3 { continue; }
        let dir = vh / sp;
        if fence143_on() {
            let cb = *chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
            let (right, fwd) = ((c.sim.rotation * Vec3::X).with_y(0.0).normalize_or_zero(), (c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or_zero());
            let ext = dir.dot(right).abs() * cb.half.x + dir.dot(fwd).abs() * cb.half.z;
            let side = Vec3::new(-dir.z, 0.0, dir.x);
            let wide = side.dot(right).abs() * cb.half.x + side.dot(fwd).abs() * cb.half.z;
            let base = bumper143(c) + (c.sim.rotation * cb.center).with_y(0.0);
            let reach = ext + 0.15 + sp * dt;
            let hit = [0.0f32, -0.8, 0.8].iter().filter_map(|k| wall_ray152(physics, base + side * (k * wide), dir, reach).filter(|h| h.normal.y.abs() < 0.6)).min_by(|a, b| a.distance.total_cmp(&b.distance));
            if let Some(h) = hit {
                let mut n = h.normal.with_y(0.0).normalize_or_zero();
                if n.dot(dir) > 0.0 { n = -n; }
                let vn = c.sim.velocity.dot(n);
                if vn < 0.0 {
                    c.sim.velocity -= n * vn * 1.1;
                    if h.distance < ext { c.sim.position += n * (ext - h.distance).min(0.5) * (-n.dot(dir)).max(0.0); }
                    if c.sim.velocity.y > 0.0 { c.sim.velocity.y = 0.0; }
                    c.sim.angular_velocity = Vec3::Y * c.sim.angular_velocity.y * 0.5;
                    if -vn > 2.0 { let k = WALLS.fetch_add(1, Relaxed); if k < 60 { log::info!("fence143: car {} {} stopped by a wall at ({:.1},{:.1},{:.1}) at {:.1} m/s (chasing {})", c.id, c.resource, h.point.x, h.point.y, h.point.z, -vn, d.pursue34.contains_key(&c.id)); } }
                }
            }
        }
        // evidence (both switch states): the car's centre crossed a solid wall this frame
        if let Some(a) = before.get(&c.id) {
            let (b, v) = (bumper143(c), bumper143(c) - *a);
            let l = v.length();
            if l > 0.01 && l < 3.0 && let Some(h) = physics.raycast_static(*a, v / l, l) && h.normal.y.abs() < 0.6 {
                let k = THROUGH.fetch_add(1, Relaxed) + 1;
                if k <= 60 { log::info!("fence143: car {} {} PASSED THROUGH a wall at ({:.1},{:.1},{:.1}) speed {sp:.1} (chasing {}) count {k} -> {b:.1?}", c.id, c.resource, h.point.x, h.point.y, h.point.z, d.pursue34.contains_key(&c.id)); }
            }
        }
    }
}

/// npc152 QA: STILWATER_FENCE152_DIAG=1 logs every near AI car whose centre crosses a wall / fence (one ray per near car).
fn fence152_diag() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FENCE152_DIAG").is_ok_and(|v| v.trim() == "1"))
}

/// drive37: RAM37 wall guard. Near traffic cars ride on wheel rays only (no chassis-vs-city collision),
/// so a car shoved sideways by a ram slid into planters / building walls and its wheels climbed them.
/// For 4 s after a push: three level rays at sill height (0.45 m above the car's lowest point) along the
/// car's horizontal velocity; a wall within the box extent + 0.3 m takes the velocity into it away
/// (almost plastic, e 0.1, GUESSED) and the roll / pitch spin with it.
/// world175 STEERNPC175 switch (#205).
fn steernpc175() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STEERNPC175").map_or(true, |v| v.trim() != "0")) // world176: LOOKED 18453, default ON, =0 = old
}

/// world175 SLOPE175 (#281 'a car drove up something, then glitched through the ground'): a near AI car has no chassis-vs-city
/// collision, so once shoved off its lane its wheels climbed the sloped end of a roll-off dumpster in < 0.3 m steps (under the
/// RAM37 step filter) and then dropped into the box. The wall guard now runs for every off-lane physics car (not only 4 s after
/// a push) and takes faces up to SLOPE175_NY as walls. Default OFF (only =2 was LOOKED, s176), STILWATER_SLOPE175=1 = on, =2 = every physics car (QA, with LOT155=0).
fn slope175() -> u8 {
    static ON: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SLOPE175").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)) // world176: default OFF: =2 LOOKED good (18454), =1 (off-lane cars only) never seen acting
}
/// Metres off the lane centre from which a car counts as off its lane (GUESSED: more than a lane wobble).
const SLOPE175_OFF: f32 = 1.5;
/// Faces steeper than 35 deg are walls for an off-lane car (GUESSED: steeper than any Stilwater road or drivable ramp).
const SLOPE175_NY: f32 = 0.82;
fn ram37_walls(cars: &mut [stilwater_traffic2::TrafficCar], physics: &PhysicsWorld, chassis: &mut HashMap<String, sr_physics::ChassisBox>, off175: &[u32]) {
    let ids: Vec<u32> = match RAM37_TRACE.lock() { Ok(g) => g.iter().map(|e| e.0).collect(), Err(_) => return };
    for c in cars.iter_mut().filter(|c| (ids.contains(&c.id) || off175.contains(&c.id)) && !c.kinematic) {
        let ny175 = if off175.contains(&c.id) { SLOPE175_NY } else { 0.6 };
        let vh = c.sim.velocity.with_y(0.0);
        let sp = vh.length();
        if sp < 0.3 { continue; }
        let d = vh / sp;
        let cb = *chassis.entry(c.resource.clone()).or_insert_with(|| sr_physics::ChassisBox::from_car(&c.model));
        let (right, fwd) = ((c.sim.rotation * Vec3::X).with_y(0.0).normalize_or_zero(), (c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or_zero());
        let ext = d.dot(right).abs() * cb.half.x + d.dot(fwd).abs() * cb.half.z;
        let side = Vec3::new(-d.z, 0.0, d.x);
        let wide = side.dot(right).abs() * cb.half.x + side.dot(fwd).abs() * cb.half.z;
        let base = c.sim.position + c.sim.rotation * Vec3::new(cb.center.x, c.model.bbox_min.y + 0.45, cb.center.z);
        let mut best: Option<sr_physics::RayHit> = None;
        for k in [0.0f32, -0.8, 0.8] {
            if let Some(h) = physics.raycast_static(base + side * (k * wide), d, ext + 0.3) {
                if h.normal.y.abs() < ny175 && best.as_ref().is_none_or(|b| h.distance < b.distance) { best = Some(h); }
            }
        }
        let Some(h) = best else { continue };
        let mut n = h.normal.with_y(0.0).normalize_or_zero();
        if n.dot(d) > 0.0 { n = -n; }
        let vn = c.sim.velocity.dot(n);
        // world176 (#281, 18453): the engine kept pushing at 0.3 m/s, so the car crept into the face and its wheels climbed it: push it back out.
        if off175.contains(&c.id) && h.distance < ext { c.sim.position += n * ((ext - h.distance) * -d.dot(n)).clamp(0.0, 0.05); }
        if vn >= 0.0 { continue; }
        c.sim.velocity -= n * vn * 1.1;
        if c.sim.velocity.y > 0.0 { c.sim.velocity.y = 0.0; }
        let yaw = c.sim.angular_velocity.y;
        c.sim.angular_velocity = Vec3::Y * yaw * 0.5;
        if -vn > 1.0 { log::info!("ram37 wall: car {} {} hit wall at {:.2} m (ext {:.2}) n ({:.2},{:.2}) vn {:.1} -> v {:.1}", c.id, c.resource, h.distance, ext, n.x, n.z, -vn, c.sim.velocity.length()); } // world176: no line per frame for a car that leans on a wall
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// traffic124 CARHIT124 (#116 USER s123 'a car drove straight into / through the player's body while walking').
// CAUSE (VERIFIED code): AI traffic cars are fixed physics colliders moved by teleport each frame (sync_colliders); the player's
// kinematic character controller only stops itself when IT walks into them and is never pushed by a moving box -> a car
// driving at the player passed straight through him. NOW: each frame a traffic car overlapping the on-foot player
//  - closing >= CARHIT124_KNOCK: the player is knocked down = physics ragdoll + retail SR1 get-up clip (the bike53 crash
//    sequence, now also for the on-foot player), damage = SR2 retail gameplay_constants hit_by_car medium_vel_damage_pct 0.15
//    of max health (>= 40 mph high 0.25; VERIFIED SR2 dump, rag92.md - SR1 values not decoded, GUESSED the same);
//  - slower: pushed out of the car body (no walking through / being driven through).
// Threshold = SR2 hit_by_car ragdoll_vel_threshold_mph_playa 15 mph = 6.7 m/s (VERIFIED SR2, GUESSED for SR1).
// STILWATER_CARHIT124=0 = old.
// ---------------------------------------------------------------------------------------------------------------------------
pub(crate) const CARHIT124_KNOCK: f32 = 15.0 * 0.44704;
const CARHIT124_HIGH: f32 = 40.0 * 0.44704;
/// fix176 HITCAR176 (#116): the SR1 values, gameplay_constants.xtbl hit_by_car (VERIFIED): player ragdoll from 30 mph (13.4 m/s), 25 % of
/// max health, 50 % from 40 mph (the s124 values were SR2's: 15 mph, 15 % / 25 %). DEFAULT OFF, STILWATER_HITCAR176=1 = on (not proven better: below 30 mph a car only pushes him).
fn hitcar176_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HITCAR176").is_ok_and(|v| v.trim() == "1"))
}

/// car125 CARHIT125 (#120): STILWATER_CARHIT125=0 = old (closing speed incl. the player's own walk/sprint).
pub(crate) fn carhit125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT125").map_or(true, |v| v.trim() != "0"))
}

pub(crate) fn carhit124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT124").map_or(true, |v| v.trim() != "0"))
}

/// traffic124: one traffic car touching the on-foot player (see `TrafficRuntime::foot_hit124`).
pub(crate) struct FootHit124 {
    pub id: u32,
    /// horizontal push out of the car body (m)
    pub push: Vec3,
    /// closing speed along the push (m/s)
    pub impact: f32,
    pub vel: Vec3,
    pub speed: f32,
}

thread_local! { static HOLD177: std::cell::RefCell<Vec<(u32, f32, f32)>> = const { std::cell::RefCell::new(Vec::new()) }; } // fix177
thread_local! { static HIT124_LOG: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) }; }

thread_local! { static TOP150: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) }; }
/// life150 CARTOP150 (#209 USER s139 'cannot climb / jump on top of cars'): CARHIT124 pushed the player out sideways whenever his feet
/// were inside the car's body box, which reaches up to the ROOF everywhere - so a player landing on the hood / trunk (below roof
/// height) was shoved off at once. Now no push while he stands on the car, nor beside a standing car with his feet off the ground (the
/// car's solid shape collider blocks him there anyway). STILWATER_CARTOP150=0 = old.
fn cartop150_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARTOP150").map_or(true, |v| v.trim() != "0"))
}

/// traffic124 CARHIT124: app.rs hook after sync_colliders (player on foot only).
pub(crate) fn player_frame124(traffic: &mut TrafficRuntime, player: &mut crate::player::Player, bikes: &mut crate::bike::Bikes, entities: &crate::entities::Entities, combat: &mut crate::combat::Combat, dt: f32, cam_fwd: Vec3, actors: &mut crate::mission::actors::Actors) {
    if !player.active || player.in_vehicle() || bikes.riding() { return; }
    sr_physics::CARTOP150.store(cartop150_on(), std::sync::atomic::Ordering::Relaxed); // life150
    if hitcar176_on() { traffic.brake_hold177(dt); } // fix177
    qa124(traffic, player, dt, cam_fwd, actors);
    qa125(traffic, player, dt, cam_fwd); // car125
    qa158t(traffic, player, dt); // car132 KILL158T132 QA
    qa136(traffic, player, dt); // car136 EXIT136 QA
    qa125b(bikes, player, dt, cam_fwd); // car125
    qa125c(bikes, player, dt, cam_fwd); // car125b
    qa127(bikes, player, dt); /* verify127 QA only */
    if !carhit124_on() { return; }
    let feet = player.position();
    let pv = player.velocity();
    TOP150.set(cartop150_on().then(|| {
        /* standing on a car: something solid right under the feet (ray 0.5 m above them down to 0.3 m below) that is not the city ground */
        player.physics().raycast(feet + Vec3::Y * 0.5, Vec3::NEG_Y, 0.8).is_some_and(|h| h.normal.y > 0.5 && h.distance > 0.2
            && player.physics().raycast_static(feet + Vec3::Y * 0.5, Vec3::NEG_Y, 0.8).is_none_or(|g| g.point.y < h.point.y - 0.15))
    })); // life150 CARTOP150
    let hit150 = traffic.foot_hit124(feet, pv);
    TOP150.set(None);
    let Some(h) = hit150.or_else(|| crate::train176::foot_hit(feet)).or_else(|| crate::mission::mover185::foot_hit(feet)).or_else(|| bikes.foot_hit125(feet)) else { return }; // car125 BIKEBOX125 (#121): + bikes // fix176: + the El train
    let sr1 = hitcar176_on(); // fix176 HITCAR176 (#116)
    let knock = if crate::train176::is_train(h.id) { 10.0 * 0.44704 } else if sr1 { 30.0 * 0.44704 } else { CARHIT124_KNOCK };
    let hp = &mut combat.ctl.health;
    if hp.health.is_dead() { return; }
    if h.impact < knock {
        player.shove124(h.push);
        if sr1 && h.impact > 0.5 { traffic.contact_brake176(h.id); } // fix176
        HIT124_LOG.with(|l| { let mut v = l.get(); v.0 += 1; if v.0 % 30 == 1 { log::info!("traffic124 CARHIT124: car {} pushes the player {:.2} m (closing {:.1} m/s, pushes {})", h.id, h.push.length(), h.impact, v.0); } l.set(v); });
        return;
    }
    let pct = match (sr1 || crate::train176::is_train(h.id), h.impact >= CARHIT124_HIGH - 0.01) { (true, true) => 0.5, (true, false) => 0.25, (false, true) => 0.25, (false, false) => 0.15 }; // fix176
    let amount = hp.health.maximum * pct;
    let packet = sr_gameplay::DamagePacket { amount, kind: sr_gameplay::DamageKind::Vehicle, target: sr_gameplay::DamageTarget::Player, impulse: h.vel, cause: sr_gameplay::DeathCause::Damage };
    let e = sr_gameplay::apply_damage(hp, packet, feet + Vec3::Y * 1.0);
    HIT124_LOG.with(|l| { let mut v = l.get(); v.1 += 1; l.set(v); });
    log::info!("traffic124 CARHIT124: car {} KNOCKS the player at {:.1} m/s (car {:.1} m/s) dmg {:.0} -> hp {:.0}/{:.0}{}", h.id, h.impact, h.speed, amount, hp.health.current, hp.health.maximum, if e.killed { " KILLED (death33 ragdoll)" } else { "" });
    player.shove124(h.push);
    if e.killed { return; } // death33 takes the body
    // launch: most of the car's speed along its travel + away from the body + up (GUESSED, ragdoll.rs caps 9 m/s per body)
    let n = h.push.normalize_or_zero();
    let vel = h.vel * 0.6 + n * 1.5 + Vec3::Y * 2.0;
    let (Some(g), model) = (entities.player_global(), entities.player_model()) else { return };
    if !bikes.foot_crash124(g.to_vec(), model, vel, player) {
        log::warn!("traffic124 CARHIT124: crash sequence not started (bike crash53 off?) - player only pushed");
    }
}

thread_local! { static QA124: std::cell::Cell<(f32, u32)> = const { std::cell::Cell::new((0.0, 0)) }; }

thread_local! { static QA125: std::cell::Cell<(f32, u32)> = const { std::cell::Cell::new((0.0, 0)) }; }

/// crash132 CRASH132 (#174): a bike obstacle box id (0xB000_0000 | bike id, app.rs / Bikes::boxes132): its push goes back to the
/// caller (old: dropped - the bike never moved and stopped the player's car like a wall).
fn bike132(id: u32) -> bool {
    crate::bike::crash132_on() && (id & 0xF000_0000) == 0xB000_0000
}

/// car125 QA (#121 look test only): STILWATER_BIKEBOX125_QA=<s> - from <s> s on, every 10 s (max 3x) the player is put 3 m back
/// (along the camera view) from where the nearest ridden bike will be in 0.9 s, so the QA_LIVE walk route sprints him into it.
fn qa125b(bikes: &crate::bike::Bikes, player: &mut crate::player::Player, dt: f32, cam_fwd: Vec3) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    thread_local! { static T: std::cell::Cell<(f32, u32)> = const { std::cell::Cell::new((0.0, 0)) }; }
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_BIKEBOX125_QA").ok().and_then(|v| v.trim().parse().ok())) else { return };
    let (mut t, n) = T.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    T.with(|c| c.set((t, n)));
    if n >= 3 || t < at + n as f32 * 10.0 || !player.on_ground() { return; }
    let me = player.position();
    let Some(b) = bikes.bikes.iter().filter(|b| matches!(b.sim.state, sr_vehicle::bike::BikeState::Ridden) && b.sim.position.distance(me) < 120.0)
        .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))) else { return };
    let cf = cam_fwd.with_y(0.0).normalize_or(Vec3::NEG_Z);
    let hit = b.sim.position + b.sim.forward() * b.sim.speed.max(0.0) * 0.9;
    let pp = hit - cf * 3.0;
    let py = player.physics().raycast_static(pp + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(b.sim.position.y, |h| h.point.y);
    player.place(Vec3::new(pp.x, py + 0.05, pp.z), (-cf.x).atan2(-cf.z));
    T.with(|q| q.set((t, n + 1)));
    log::info!("car125 QA: player put 3 m before ridden bike {} {} ({:.1} m/s) path at {:.1?}", b.id, b.name, b.sim.speed, hit);
}

/// verify127 QA (#121 MOVING bike look only): STILWATER_BIKEBOX127_QA=<s> - at <s> s the player is put standing in the path of the
/// nearest MOVING ridden traffic bike (> 4 m/s), ~1.1 s ahead of it, facing it; for 5 s the render camera looks side-on at that spot
/// (mission::actors::VQA_CAM124). Use with QA_ROUTE=stand. No effect without the env.
fn qa127(bikes: &crate::bike::Bikes, player: &mut crate::player::Player, dt: f32) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    thread_local! { static T: std::cell::Cell<(f32, f32)> = const { std::cell::Cell::new((0.0, -1.0)) }; }
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_BIKEBOX127_QA").ok().and_then(|v| v.trim().parse().ok())) else { return };
    let (mut t, done) = T.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    if done >= 0.0 && t > done + 5.0 { if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; } T.with(|c| c.set((t, f32::MAX - 10.0))); return; }
    T.with(|c| c.set((t, done)));
    if done >= 0.0 || t < at || !player.on_ground() { return; }
    let me = player.position();
    let Some(b) = bikes.bikes.iter().filter(|b| matches!(b.sim.state, sr_vehicle::bike::BikeState::Ridden) && b.sim.speed > 4.0 && b.sim.position.distance(me) < 150.0)
        .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))) else { return };
    let fwd = b.sim.forward().with_y(0.0).normalize_or(Vec3::Z);
    // STILWATER_BIKEBOX127_QA_SIDE=1: the player stands 0.55 m beside the bike's line ~0.5 s ahead (the passing bike brushes him;
    // traffic does not brake for him), camera ahead of the bike looking back at the meeting spot.
    let side_mode = std::env::var("STILWATER_BIKEBOX127_QA_SIDE").is_ok_and(|v| v.trim() == "1");
    let side = Vec3::new(fwd.z, 0.0, -fwd.x);
    let w = if side_mode { b.sim.position + fwd * (b.sim.speed * 0.5).clamp(3.0, 8.0) + side * 0.55 } else { b.sim.position + fwd * (b.sim.speed * 1.1).clamp(5.0, 14.0) };
    let gy = player.physics().raycast_static(w + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(b.sim.position.y, |h| h.point.y);
    let spot = Vec3::new(w.x, gy + 0.05, w.z);
    player.place(spot, fwd.x.atan2(fwd.z));
    let cam = if side_mode { spot + fwd * 5.0 - side * 1.5 + Vec3::Y * 2.2 } else { spot + side * 6.0 - fwd * 1.5 + Vec3::Y * 1.8 };
    let look = spot + Vec3::Y * 0.8 - cam;
    if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
    T.with(|c| c.set((t, t)));
    log::info!("verify127 QA: player put in the path of MOVING ridden bike {} {} ({:.1} m/s) at {:.1?}", b.id, b.name, b.sim.speed, spot);
}

/// car125b QA (#121 look test only): STILWATER_BIKEBOX125_QA2=<s> - at <s> s the nearest RIDDEN traffic bike (rider on) is put
/// 4 m ahead of the player across his walk line and held there (speed 0, still Ridden) for 10 s, so the QA_LIVE walk route walks
/// the on-foot player into a ridden bike (old = walks through, BIKEBOX125 = blocked).
fn qa125c(bikes: &mut crate::bike::Bikes, player: &mut crate::player::Player, dt: f32, cam_fwd: Vec3) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    thread_local! { static H: std::cell::Cell<(f32, u64, Vec3, f32)> = const { std::cell::Cell::new((0.0, u64::MAX, Vec3::ZERO, 0.0)) }; }
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_BIKEBOX125_QA2").ok().and_then(|v| v.trim().parse().ok())) else { return };
    let (mut t, mut id, mut pos, mut yaw) = H.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    if id == u64::MAX && t >= at {
        let me = player.position();
        if let Some(b) = bikes.bikes.iter().filter(|b| matches!(b.sim.state, sr_vehicle::bike::BikeState::Ridden) && b.sim.position.distance(me) < 200.0)
            .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))) {
            let cf = cam_fwd.with_y(0.0).normalize_or(Vec3::NEG_Z);
            let w = me + cf * 4.0;
            let gy = player.physics().raycast_static(w + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(me.y, |h| h.point.y);
            id = b.id; pos = Vec3::new(w.x, gy, w.z); yaw = cf.x.atan2(cf.z) + std::f32::consts::FRAC_PI_2;
            log::info!("car125b QA: ridden bike {} {} ({:.1} m/s) held across the player's path at {:.1?}", b.id, b.name, b.sim.speed, pos);
        }
    }
    if id != u64::MAX && t < at + 10.0 {
        if let Some(b) = bikes.bikes.iter_mut().find(|b| b.id == id) { b.sim.position = pos; b.sim.yaw = yaw; b.sim.speed = 0.0; }
    }
    H.with(|c| c.set((t, id, pos, yaw)));
}

thread_local! { static QA158T: std::cell::Cell<(f32, u32, u32, f32)> = const { std::cell::Cell::new((0.0, 0, 0, 0.0)) }; }

/// car132 KILL158T132 QA (look test only, not a mouse bullet): STILWATER_KILL158T_QA=<s> - at <s> s the nearest moving civilian
/// traffic car (> 3 m/s, < 45 m) gets one lethal shot ray from the player's chest at its driver (through `shots158`, the same
/// code the player's bullets go through; hull distance = seat distance - 1 m, GUESSED); STILWATER_KILL158T_QA_COP=<s> - from
/// <s> s the first police car within 40 m: driver + front passenger shot. The POLICE40_CAM stand camera follows the car 14 s.
fn qa158t(traffic: &mut TrafficRuntime, player: &mut crate::player::Player, dt: f32) {
    static AT: std::sync::OnceLock<(Option<f32>, Option<f32>)> = std::sync::OnceLock::new();
    let (civ, cop) = *AT.get_or_init(|| {
        let f = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<f32>().ok());
        (f("STILWATER_KILL158T_QA"), f("STILWATER_KILL158T_QA_COP"))
    });
    if civ.is_none() && cop.is_none() { return; }
    let (mut t, mut car, mut done, mut t_hit) = QA158T.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    let me = player.position() + Vec3::Y * 1.4;
    let due_civ = civ.is_some_and(|a| t >= a) && done & 1 == 0;
    let due_cop = cop.is_some_and(|a| t >= a) && done & 2 == 0;
    if due_civ || due_cop {
        let pick = traffic.director.cars.iter().filter(|c| !c.hijacked && !c.is_wreck() && if due_cop { traffic.cop_cars34.contains(&c.id) && c.sim.position.distance(me) < 50.0 } else { !special34(&c.resource) && c.sim.forward_speed().abs() > 2.0 && c.sim.position.distance(me) < 50.0 })
            .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me)));
        if let Some(c) = pick {
            let n = if due_cop { traffic.cop_riders158.get(&c.id).copied().unwrap_or(1).clamp(1, 2) } else { 1 };
            let m = Mat4::from_rotation_translation(c.sim.rotation, c.sim.position);
            let mut shots = Vec::new();
            for k in 0..n {
                let seat = if k == 0 { crate::traffic_drivers::seat_of(&c.model) } else { crate::traffic_drivers::seat_of_pass(&c.model) };
                let p = (m * seat).w_axis.truncate() + Vec3::Y * 0.35;
                let d = (p - me).normalize_or_zero();
                shots.push((me, d, (p - me).length() - 1.0));
            }
            let id = c.id;
            log::info!("kill158t QA {t:.1}s: {} car {id} ({}, {:.1} m/s, {:.1} m) - {} lethal shot ray(s) at its seat(s)", if due_cop { "police" } else { "civilian" }, c.resource, c.sim.velocity.length(), c.sim.position.distance(me), shots.len());
            let keep = traffic.seen158;
            traffic.seen158 = 0;
            traffic.shots158(&shots, 1000.0);
            traffic.seen158 = keep;
            car = id; t_hit = t;
            done |= if due_cop { 2 } else { 1 };
        } else if (t * 0.5).fract() < (dt * 0.5).clamp(0.0, 0.05) {
            log::info!("kill158t QA {t:.1}s: no {} car in reach yet", if due_cop { "police" } else { "moving civilian" });
        }
    }
    if car != 0 && t - t_hit < 14.0 && let Some(c) = traffic.director.car(car) {
        /* the player stands 4.5 m off the driver's door (beside the car as it moves), facing it, so the seat is in view */
        let ds = crate::traffic_drivers::seat_of(&c.model).w_axis.x;
        let side = (c.sim.rotation * Vec3::X * if ds < 0.0 { -1.0 } else { 1.0 }).with_y(0.0).normalize_or(Vec3::X);
        let fwd = (c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or(Vec3::Z);
        let pp = c.sim.position + side * 2.6 + fwd * 5.5; /* ahead of the car on the driver's side: the windshield shows the driver (side glass renders dark) */
        let py = player.physics().raycast_static(pp + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(c.sim.position.y - 0.4, |h| h.point.y);
        player.place(Vec3::new(pp.x, py + 0.05, pp.z), side.x.atan2(side.z));
        let to = c.sim.position - player.position();
        let ts = (Mat4::from_rotation_translation(c.sim.rotation, c.sim.position) * crate::traffic_drivers::seat_of(&c.model)).w_axis.truncate() - player.position();
        crate::police::set_qa_look158((-ts.x).atan2(-ts.z).to_degrees() + 10.0); /* the seat beside the player on screen */
        { /* hud133 QA: STILWATER_KILL158T_QA_CAM=1 render camera in the front passenger head spot looking at the driver, =2 outside the driver window (close-up slump LOOK) */
            static CAM133: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
            let mode = *CAM133.get_or_init(|| std::env::var("STILWATER_KILL158T_QA_CAM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
            if mode > 0 {
                let ws = ts + player.position();
                let half = ds.abs().max(0.3);
                let cam = if mode == 1 { ws - side * (half * 2.0) + Vec3::Y * 0.75 - fwd * 0.15 } else { ws + side * 1.7 + Vec3::Y * 0.75 + fwd * 0.4 };
                let look = ws + Vec3::Y * 0.35 - cam;
                if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
            }
        }
        if ((t - t_hit) * 2.0).fract() < (dt * 2.0).clamp(0.0, 0.1) { log::info!("kill158t QA {t:.1}s: car {car} at {:.1} m, {:.1} m/s", to.length(), c.sim.velocity.length()); }
    }
    QA158T.with(|c| c.set((t, car, done, t_hit)));
}

thread_local! { static QA136: std::cell::Cell<(f32, u32, f32)> = const { std::cell::Cell::new((0.0, 0, 0.0)) }; }
/// car136 EXIT136 QA (look test only): STILWATER_EXIT136_QA=<s> - at <s> s the nearest moving civilian car within 50 m whose SR1
/// driver is drawn is scared (panic 20 s) and braked to a halt (halt34) = 'stops while fleeing'; the render camera (VQA_CAM124)
/// watches its driver door from 8 m for 12 s.
fn qa136(traffic: &mut TrafficRuntime, player: &mut crate::player::Player, dt: f32) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_EXIT136_QA").ok().and_then(|v| v.trim().parse::<f32>().ok())) else { return };
    let (mut t, mut car, mut t0) = QA136.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    let me = player.position();
    if car == 0 && t >= at {
        let sr2q = std::env::var("STILWATER_EXIT136_QA_SR2").is_ok_and(|v| v.trim() == "1"); // veh156 QA only (#224): SR2-driver cars too (traffic is SR2 bodies now)
        let pick = traffic.director.cars.iter().filter(|c| !c.hijacked && !c.is_wreck() && !special34(&c.resource) && c.sim.forward_speed().abs() > 2.0 && c.sim.position.distance(me) < 50.0 && (traffic.drivers.drawn136(c.id) || (sr2q && traffic.sr2_drivers44.drawn156(c.id))) && std::env::var("STILWATER_EXIT136_QA_CAR").map_or(true, |n| c.resource.to_ascii_lowercase().contains(&n.to_ascii_lowercase()))) /* veh156 QA: only cars whose name has <n> */
            .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))).map(|c| (c.id, c.resource.clone()));
        if let Some((id, name)) = pick {
            if let Some(c) = traffic.director.cars.iter_mut().find(|c| c.id == id) { c.panic_t = 20.0; c.panic_from = me; }
            traffic.director.halt34.insert(id);
            log::info!("exit136 QA {t:.1}s: car {id} {name} scared + halted");
            car = id; t0 = t;
        } else if (t * 0.5).fract() < (dt * 0.5).clamp(0.0, 0.05) { log::info!("exit136 QA {t:.1}s: no moving SR1-driver car within 50 m"); }
    }
    if car != 0 && car != u32::MAX && !crate::traffic_drivers::FLEE139_QA_ON.load(std::sync::atomic::Ordering::Relaxed) { // car139 FLEE139 QA camera wins
        if t - t0 < 12.0 && let Some(c) = traffic.director.car(car) {
            let ds = if traffic.drivers.drawn136(car) || !std::env::var("STILWATER_EXIT136_QA_SR2").is_ok_and(|v| v.trim() == "1") { crate::traffic_drivers::seat_of(&c.model).w_axis.x } else { -crate::sr2_drivers::seat_of(&c.model).map_or(1.0, |s| s.0.x) }; // veh156 QA: SR2 driver gets out at the passenger door
            let side = (c.sim.rotation * Vec3::X * if ds < 0.0 { -1.0 } else { 1.0 }).with_y(0.0).normalize_or(Vec3::X);
            let fwd = (c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or(Vec3::Z);
            let cam = c.sim.position + side * 7.0 + fwd * 3.0 + Vec3::Y * 1.8;
            let look = c.sim.position + side * 1.0 + Vec3::Y * 0.6 - cam;
            if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
            if ((t - t0) * 2.0).fract() < (dt * 2.0).clamp(0.0, 0.1) { log::info!("exit136 QA {t:.1}s: car {car} {:.1} m/s, driver drawn {}, exits {}", c.sim.velocity.length(), traffic.drivers.drawn136(car), traffic.drivers.exiting136()); }
        } else if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = None; car = u32::MAX; }
    }
    QA136.with(|c| c.set((t, car, t0)));
}

/// car125 QA (#120 look test only): STILWATER_CARHIT125_QA=<s> - from <s> s on, every 10 s (max 3x) the player is put 5 m in
/// front of (along the camera view) the nearest STANDING traffic car (< 0.5 m/s), so the QA_LIVE walk route (QA_SPRINT=1)
/// sprints him straight into it = the USER's 'walking into a standing car ragdolls me'. Traffic is NOT made blind.
fn qa125(traffic: &TrafficRuntime, player: &mut crate::player::Player, dt: f32, cam_fwd: Vec3) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let Some(at) = *AT.get_or_init(|| std::env::var("STILWATER_CARHIT125_QA").ok().and_then(|v| v.trim().parse().ok())) else { return };
    let (mut t, n) = QA125.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    QA125.with(|c| c.set((t, n)));
    if n >= 3 || t < at + n as f32 * 10.0 || !player.on_ground() { return; }
    let me = player.position();
    let Some(c) = traffic.director.cars.iter().filter(|c| !c.hijacked && !c.is_wreck() && c.sim.velocity.with_y(0.0).length() < 0.5 && c.sim.position.distance(me) < 80.0)
        .min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))) else { return };
    let cf = cam_fwd.with_y(0.0).normalize_or(Vec3::NEG_Z);
    let pp = c.sim.position - cf * 5.0;
    let py = player.physics().raycast_static(pp + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(c.sim.position.y - 0.4, |h| h.point.y);
    player.place(Vec3::new(pp.x, py + 0.05, pp.z), (-cf.x).atan2(-cf.z));
    QA125.with(|q| q.set((t, n + 1)));
    log::info!("car125 QA: player put 5 m before STANDING car {} ({:.2} m/s) at {:.1?}, sprinting into it", c.id, c.sim.velocity.length(), pp);
}

/// traffic124 QA (look test only): STILWATER_CARHIT124_QA=<s> - from <s> s on, every 12 s (max 3x) the player is put in the
/// lane 1.6 s ahead of the nearest fast physics traffic car, facing it (traffic is blind to the player under this env).
fn qa124(traffic: &TrafficRuntime, player: &mut crate::player::Player, dt: f32, cam_fwd: Vec3, actors: &mut crate::mission::actors::Actors) {
    static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    static ACT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // STILWATER_CARACT124_QA=<s>: the nearest living on-foot mission actor goes into the lane, the player 4.5 m back from it (watching)
    let act = *ACT.get_or_init(|| std::env::var("STILWATER_CARACT124_QA").is_ok_and(|v| !v.trim().is_empty()));
    let Some(at) = *AT.get_or_init(|| std::env::var(if act { "STILWATER_CARACT124_QA" } else { "STILWATER_CARHIT124_QA" }).ok().and_then(|v| v.trim().parse().ok())) else { return };
    let (mut t, mut n) = QA124.with(|c| c.get());
    t += dt.clamp(0.0, 0.1);
    let due = n < 3 && t >= at + n as f32 * 12.0;
    QA124.with(|c| c.set((t, n)));
    if !due || !player.on_ground() { return; }
    let me = player.position();
    let pick = traffic.director.cars.iter().filter(|c| !c.kinematic && !c.hijacked && !c.is_wreck() && c.sim.velocity.with_y(0.0).length() > 7.0)
        // prefer cars crossing the (fixed QA) view: the follow camera behind the player sees the car come in from the side
        .map(|c| (c, c.sim.position.distance(me) + 40.0 * c.sim.velocity.with_y(0.0).normalize_or_zero().dot(cam_fwd.with_y(0.0).normalize_or_zero()).abs())).filter(|(c, _)| c.sim.position.distance(me) < 90.0).min_by(|a, b| a.1.total_cmp(&b.1));
    let Some((c, _)) = pick else { return };
    let v = c.sim.velocity.with_y(0.0);
    let f = v.normalize_or_zero();
    let at_p = c.sim.position + f * (v.length() * 1.6);
    let gy = player.physics().raycast_static(at_p + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(c.sim.position.y - 0.4, |h| h.point.y);
    if act {
        let me = player.position();
        let Some(a) = actors.list.iter_mut().filter(|a| a.alive && !a.in_car && a.seat40.is_none()).min_by(|x, y| x.pos.distance(me).total_cmp(&y.pos.distance(me))) else { return };
        a.pos = Vec3::new(at_p.x, gy, at_p.z);
        log::info!("traffic124 QA: actor {} put in the lane", a.name);
        let cf = cam_fwd.with_y(0.0).normalize_or(Vec3::NEG_Z);
        let pp = at_p - cf * 4.5;
        let py = player.physics().raycast_static(pp + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(gy, |h| h.point.y);
        player.place(Vec3::new(pp.x, py + 0.05, pp.z), (-cf.x).atan2(-cf.z));
    } else {
    player.place(Vec3::new(at_p.x, gy + 0.05, at_p.z), f.x.atan2(f.z));
    }
    QA124.with(|q| q.set((t, n + 1)));
    log::info!("traffic124 QA: player put {:.1} m ahead of car {} ({:.1} m/s) at {:.1?}", v.length() * 1.6, c.id, v.length(), Vec3::new(at_p.x, gy, at_p.z));
}

/// traffic124 CARACT124 (#97 #66 #68 USER: 'cars drive through the followers', 'no collision when driving into gang members'):
/// mission actors (followers, gang members, foot cops) are pushed out of car bodies and knocked down (retail kd114 lie +
/// get-up) at >= SR2 hit_by_car ragdoll_vel_threshold_mph_npc 5 mph (VERIFIED SR2, GUESSED SR1), enemies killed at >= 40 mph
/// (SR2 'NPCs die instantly when struck at high velocity'). STILWATER_CARACT124=0 = old.
pub(crate) fn caract124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARACT124").map_or(true, |v| v.trim() != "0"))
}
pub(crate) const CARACT124_KNOCK: f32 = 5.0 * 0.44704;
pub(crate) const CARACT124_KILL: f32 = CARHIT124_HIGH;

/// traffic124: a standing body (feet `feet`, radius `r`, 1.8 m tall, velocity `v`) inside car box `b` (centre, rotation,
/// half, car velocity): (horizontal push out through the shallowest side, closing speed m/s).
pub(crate) fn body_box_hit124(feet: Vec3, v: Vec3, r: f32, b: &(Vec3, glam::Quat, Vec3, Vec3)) -> Option<(Vec3, f32)> {
    let (c, q, h, cv) = *b;
    if (c - feet).with_y(0.0).length_squared() > 8.0 * 8.0 { return None; }
    let l = q.inverse() * (feet - c);
    if l.y > h.y || l.y + 1.8 < -h.y { return None; }
    let (px, pz) = (h.x + r - l.x.abs(), h.z + r - l.z.abs());
    if px <= 0.0 || pz <= 0.0 { return None; }
    let (nl, depth) = if px < pz { (Vec3::X * if l.x >= 0.0 { 1.0 } else { -1.0 }, px) } else { (Vec3::Z * if l.z >= 0.0 { 1.0 } else { -1.0 }, pz) };
    let n = (q * nl).with_y(0.0).normalize_or_zero();
    if n == Vec3::ZERO { return None; }
    Some((n * (depth + 0.02), (cv - v).with_y(0.0).dot(n).max(0.0)))
}
