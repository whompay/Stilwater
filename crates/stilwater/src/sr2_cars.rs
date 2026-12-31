// SPDX-License-Identifier: Apache-2.0
//! sr2cars41: SR2 (Saints Row 2) cars in traffic and at the curbs. DEFAULT ON since sr2cars43 (STILWATER_SR2CARS41=0 = off).
//!
//! An SR2 car model (mesh + materials + wheel points from the SR2 readers) is turned into an
//! `sr_vehicle::Car` in ENGINE space (Y up, front = +Z, driver side = +X), so the whole SR1 car
//! pipeline works unchanged: `drive::prepare_car` -> `CarUpload` (GPU), `VehicleSim::new` (wheel
//! mounts / radius from the SR2 wheel points, body box from the SR2 bbox), `ChassisBox::from_car`
//! (collider), parked cars (`parked_types`), drivers (`driver` locator).
//! Traffic resource names are `sr2_<sr2 name>` (no clash with SR1 names).
//! Switches: STILWATER_SR2CARS41=1 on; STILWATER_SR2CARS41_SHARE=<0..1> share of random ambient
//! picks that take an SR2 type once one is loaded (default 1.0); STILWATER_SR2CARS41_STUB=1 forces
//! the procedural stub cars (plumbing test without the SR2 readers); STILWATER_SR2CARS41_TEMPLATE=
//! <SR1 car> handling template (default car_4dr_standard08, GUESSED until sr2tbl41 handling lands).
use glam::{Affine3A, Vec3};
use sr_vehicle::assemble::{CarPart, WheelDesc};
use sr_vehicle::car::PartKind;
use sr_vehicle::material::{self, Material};
use sr_vehicle::mesh::{Geometry, Locator};
use sr_vehicle::{Car, HandlingParams};

use crate::drive::CarData;
use crate::entities::Rgba;

pub const PREFIX: &str = "sr2_";

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // sr2cars43: DEFAULT ON (qa43 green 01:05Z/01:10Z); STILWATER_SR2CARS41=0 = SR1 traffic only
    *ON.get_or_init(|| !std::env::var("STILWATER_SR2CARS41").is_ok_and(|v| v.trim() == "0")
        && (stub_forced() || sr_formats::sr2_vpp::find_sr2_install().is_some())) // inst53: no SR2 install -> SR1 traffic only (was: stub cars)
}
fn stub_forced() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(stub_forced_raw146); } stub_forced_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn stub_forced_raw146() -> bool {
    std::env::var("STILWATER_SR2CARS41_STUB").is_ok_and(|v| v.trim() == "1")
}
/// Share of random ambient picks that take an SR2 type (once any is loaded).
/// sr2cars43: carry Sr2Draw.tint into the car materials (STILWATER_SR2CARS43_TINT=0 = off).
fn tint43() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| !std::env::var("STILWATER_SR2CARS43_TINT").is_ok_and(|v| v.trim() == "0"))
}
pub fn share() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    // cars53 (U2): with STILWATER_CARMIX53 the default is a real SR1+SR2 mix (0.5, GUESSED: no retail
    // evidence - SR2 retail has no SR1 cars); STILWATER_CARMIX53=<0..1> sets the SR2 share directly.
    // An explicit STILWATER_SR2CARS41_SHARE still wins.
    *V.get_or_init(|| {
        let v = std::env::var("STILWATER_SR2CARS41_SHARE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(mix53_default());
        let v = v.clamp(0.0, 1.0);
        log::info!("cars53: SR2 share of ambient car picks {v:.2} (carmix53 {})", carmix53_on());
        v
    })
}
/// cars53 (U2): STILWATER_CARMIX53=1 (or a share 0<x<1) = mixed SR1 + SR2 traffic and parked cars;
/// =0 = old (every ambient pick SR2 once loaded). DEFAULT ON since qa53 GREEN 16:47Z.
pub fn carmix53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_CARMIX53").is_ok_and(|v| v.trim() == "0"))
}
/// cars53 QA: STILWATER_CARCAM53_QA=<secs per car> - the camera frames the k-th nearest traffic car
/// (k cycles) from 6 m off its side, logging 'cars53 carcam t .. car <resource> SR1|SR2' each switch, so
/// qa_live shots (STILWATER_QA_EVERY = same period) show one known car each.
fn carcam53_qa(dt: f32, traffic: &crate::traffic::TrafficRuntime, player: &crate::player::Player, camera: &mut sr_render::FlyCamera) {
    static EVERY: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    static ST: std::sync::Mutex<(f32, usize, Option<u32>)> = std::sync::Mutex::new((0.0, 0, None));
    let every = *EVERY.get_or_init(|| std::env::var("STILWATER_CARCAM53_QA").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0));
    if every <= 0.0 || !player.active { return; }
    let Ok(mut g) = ST.lock() else { return };
    g.0 += dt;
    let p = player.position();
    let cars = &traffic.director.cars;
    if g.0 >= every || g.2.is_none_or(|id| !cars.iter().any(|c| c.id == id)) {
        if g.0 >= every { g.0 = 0.0; g.1 += 1; }
        let mut near: Vec<(f32, usize)> = cars.iter().enumerate().filter(|(_, c)| !c.is_wreck()).map(|(i, c)| (c.sim.position.distance(p), i)).filter(|(d, _)| *d < 80.0).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        if near.is_empty() { g.2 = None; return; }
        let c = &cars[near[g.1 % near.len().min(8)].1];
        g.2 = Some(c.id);
        log::info!("cars53 carcam #{} car {} {} at {:.0} m", g.1, c.resource, if is_sr2(&c.resource) { "SR2" } else { "SR1" }, c.sim.position.distance(p));
    }
    let Some(c) = g.2.and_then(|id| cars.iter().find(|c| c.id == id)) else { return };
    let side = c.sim.rotation * Vec3::X;
    let fwd = c.sim.rotation * Vec3::Z;
    let pos = c.sim.position + side * 5.5 + fwd * 2.5 + Vec3::Y * 1.8;
    camera.pos = pos;
    let d = (c.sim.position + Vec3::Y * 0.6 - pos).normalize_or_zero();
    camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
    camera.pitch_deg = d.y.asin().to_degrees();
}
/// veh55 QA: screenshot label for veh27_live to capture this frame.
static CAP55: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub(crate) fn take_cap55() -> Option<String> { CAP55.lock().ok()?.take() }

/// veh55 QA: STILWATER_VEH55_TROOF=1 - every 3 s the player is dropped 0.8 m over the roof / hood / trunk of the
/// slowest traffic car within 40 m (< 0.5 m/s); after 2 s the feet height (car space) is logged against the drawn
/// mesh top and the old box top, side shot out/<STILWATER_VEH27_TAG>_t<n>.png.
fn troof55_qa(dt: f32, traffic: &crate::traffic::TrafficRuntime, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static ST: std::sync::Mutex<(f32, usize, Option<(u32, f32)>, bool, bool)> = std::sync::Mutex::new((0.0, 0, None, false, false));
    if !*ON.get_or_init(|| std::env::var("STILWATER_VEH55_TROOF").is_ok_and(|v| v.trim() == "1")) || !player.active { return; }
    let Ok(mut g) = ST.lock() else { return };
    g.0 += dt;
    if g.0 < 8.0 { return; } // let traffic settle
    let cars = &traffic.director.cars;
    let p = player.position();
    if g.2.is_none_or(|(id, _)| !cars.iter().any(|c| c.id == id)) || g.2.is_some_and(|(_, t0)| g.0 - t0 > 3.0) {
        let pick = cars.iter().filter(|c| !c.is_wreck() && c.sim.velocity.length() < 0.5 && c.sim.position.distance(p) < 40.0).min_by(|a, b| a.sim.position.distance(p).total_cmp(&b.sim.position.distance(p)));
        let Some(c) = pick else { g.2 = None; return };
        g.1 += 1;
        g.2 = Some((c.id, g.0));
        g.3 = false;
        g.4 = false;
        let (lo, hi) = (c.model.bbox_min, c.model.bbox_max);
        let zf = [-0.05f32, 0.33, -0.40][g.1 % 3];
        let z = (lo.z + hi.z) * 0.5 + zf * (hi.z - lo.z);
        let fwd = (c.sim.rotation * Vec3::Z).with_y(0.0).normalize_or_zero();
        player.place(c.sim.position + c.sim.rotation * Vec3::new(0.0, hi.y + 0.8, z), fwd.x.atan2(fwd.z));
        log::info!("veh55 troof: #{} car {} {} spot z {z:.2}", g.1, c.id, c.resource);
    }
    let Some((id, t0)) = g.2 else { return };
    let Some(c) = cars.iter().find(|c| c.id == id) else { return };
    let lt = g.0 - t0;
    let out = (c.sim.rotation * Vec3::X).with_y(0.0).normalize_or_zero();
    let feet_w = player.position();
    let cpos = feet_w.with_y(c.sim.position.y + 0.9) - out * 7.0;
    let d = (feet_w.with_y(c.sim.position.y + 0.4) - cpos).normalize_or_zero();
    camera.pos = cpos;
    camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
    camera.pitch_deg = d.y.asin().to_degrees();
    if lt >= 2.0 && !g.3 {
        g.3 = true;
        let feet = c.sim.rotation.inverse() * (feet_w - c.sim.position);
        let mesh = sr_physics::mesh_top55(&c.model, feet.x, feet.z);
        let cb = sr_physics::ChassisBox::from_car(&c.model);
        log::info!("veh55 troof: #{} car {} {} feet local ({:.2},{:.3},{:.2}) mesh top {} old box top {:.3} -> above mesh {} speed {:.2} carcol55 {}", g.1, c.id, c.resource, feet.x, feet.y, feet.z,
            mesh.map_or("none".into(), |m| format!("{m:.3}")), cb.center.y + cb.half.y, mesh.map_or("?".into(), |m| format!("{:+.3}", feet.y - m)), c.sim.velocity.length(), sr_physics::carcol55_on());
        // polish57: collider top under the feet axis + a 0.3 m ring around it (car space): is the extra height the
        // collider (bridged hull) or the capsule's round bottom resting on a nearby slope?
        let ray = |dx: f32, dz: f32| { let q = feet_w + c.sim.rotation * Vec3::new(dx, 0.0, dz); player.physics().raycast(q + Vec3::Y * 1.5, Vec3::NEG_Y, 3.0).map(|h| (c.sim.rotation.inverse() * (h.point - c.sim.position)).y) };
        let f = |v: Option<f32>| v.map_or("-".to_string(), |y| format!("{y:.3}"));
        log::info!("polish57 troof: #{} {} collider top at feet {} | z+0.3 {} z-0.3 {} x+0.3 {} x-0.3 {} | mesh z+0.3 {} z-0.3 {}", g.1, c.resource, f(ray(0.0, 0.0)), f(ray(0.0, 0.3)), f(ray(0.0, -0.3)), f(ray(0.3, 0.0)), f(ray(-0.3, 0.0)),
            f(sr_physics::mesh_top55(&c.model, feet.x, feet.z + 0.3)), f(sr_physics::mesh_top55(&c.model, feet.x, feet.z - 0.3)));
    }
    if lt >= 2.2 && !g.4 {
        g.4 = true;
        let tag = std::env::var("STILWATER_VEH27_TAG").unwrap_or_else(|_| "s55/veh55/t".into());
        if let Ok(mut c) = CAP55.lock() { *c = Some(format!("{tag}_t{:02}", g.1)); }
    }
}

/// cars53: STILWATER_SR1JACK53=1 - SR1 traffic cars get the SR2 drivers too (SR2 civilian bodies, retail
/// SR2 ride clips on the SR1 'driver' locator), so a car-jacked SR1 car's driver is pulled out and runs
/// instead of vanishing (SR1 traffic_drivers have no exit). DEFAULT ON (qa53/coord53 GREEN 22:41Z); =0 old.
pub fn sr1jack53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_SR1JACK53").is_ok_and(|v| v.trim() == "0"))
}
/// cars53: count traffic picks by game (log every 20 picks: totals + the last 20 names).
pub fn note_pick53(name: &str) {
    static G: std::sync::Mutex<(u32, u32, Vec<String>)> = std::sync::Mutex::new((0, 0, Vec::new()));
    let Ok(mut g) = G.lock() else { return };
    if is_sr2(name) { g.1 += 1 } else { g.0 += 1 }
    g.2.push(name.to_string());
    if g.2.len() >= 20 {
        log::info!("cars53 picks: SR1 {} SR2 {} (share {:.2}) last 20: {:?}", g.0, g.1, share(), g.2);
        g.2.clear();
    }
}
fn mix53_default() -> f32 {
    if !carmix53_on() { return 1.0; }
    std::env::var("STILWATER_CARMIX53").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|x| *x > 0.0 && *x < 1.0).unwrap_or(0.5)
}
pub fn is_sr2(resource: &str) -> bool {
    resource.starts_with(PREFIX)
}

/// One material of an SR2 car, already resolved to texture names (lower case, as uploaded).
#[derive(Clone, Debug, Default)]
pub struct Sr2CarMat {
    pub diffuse: Option<String>,
    pub normal: Option<String>,
    pub spec: Option<String>,
    /// body paint (tinted by the traffic paint colour)
    pub paint: bool,
    pub glass: bool,
    /// sr2tex45: retail material constants (SR1 look26 hashes) from sr2_assets::Sr2Draw.car_consts
    pub consts: Vec<(u32, [f32; 4])>, // sr2tex45
    /// esc71 LIVERY71: retail decal layers (Decal_map_1 + _2 composited, sampled on uv1) texture key
    pub decal: Option<String>,
}

/// One wheel: centre in car space (engine space), size, and its geometry centred on the wheel
/// (spin axis X).
#[derive(Clone, Debug, Default)]
pub struct Sr2Wheel {
    pub center: Vec3,
    pub radius: f32,
    pub width: f32,
    pub steered: bool,
    pub geometry: Geometry,
}

/// sr2cars42: one hinged part (door / hood / trunk + its windows, handles), ENGINE car space.
#[derive(Clone, Debug, Default)]
pub struct Sr2Hinged {
    pub name: String,
    pub door: bool,
    /// car space (not part-local)
    pub geometry: Geometry,
    pub pivot: Vec3,
    /// unit; positive rotation opens
    pub axis: Vec3,
    pub max_angle: f32,
}

/// What the SR2 readers give us for one car (engine space).
#[derive(Default)]
pub struct Sr2CarModel {
    pub name: String,
    /// body without the wheels; draws index `mats`
    pub body: Geometry,
    pub mats: Vec<Sr2CarMat>,
    pub wheels: Vec<Sr2Wheel>,
    /// (locator name, position): at least "driver"
    pub seats: Vec<(String, Vec3)>,
    pub textures: Vec<Rgba>,
    /// vehicle mass from the SR2 table, if known
    pub mass: Option<f32>,
    /// sr2cars42: doors / hood / trunk (sr2rig42 hinges)
    pub hinged: Vec<Sr2Hinged>,
    /// sr2cars43: per `mats` entry: LINEAR colour multiplier from sr2_assets Sr2Draw.tint
    /// (sr2-cardiffuse1 trims etc.), None = none (shorter vec = None). Carried as the
    /// Diffuse_Color constant (gamma) that drive::car_tint decodes.
    pub mat_tints: Vec<Option<[f32; 3]>>,
}

/// sr2cars41: SR2 tables (sr2tbl41 Sr2Tables), parsed once from the install on first use.
pub fn sr2_tables() -> Option<&'static sr_formats::sr2_tables::Sr2Tables> {
    static T: std::sync::OnceLock<Option<sr_formats::sr2_tables::Sr2Tables>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        if stub_forced() { return None; }
        let t0 = std::time::Instant::now();
        let t = sr_formats::sr2_tables::Sr2Tables::load_default();
        match &t {
            Some(t) => log::info!("sr2cars41: SR2 tables {} vehicles {} groups in {} ms", t.vehicles.len(), t.groups.len(), t0.elapsed().as_millis()),
            None => log::warn!("sr2cars41: SR2 install/tables not found - stub cars"),
        }
        t
    })
    .as_ref()
}

static WEIGHTS: std::sync::Mutex<Vec<(String, f32)>> = std::sync::Mutex::new(Vec::new());
/// Spawn weight of a loaded SR2 resource (`sr2_<name>`), 1.0 when unknown.
pub fn weight(resource: &str) -> f32 {
    let n = resource.strip_prefix(PREFIX).unwrap_or(resource);
    WEIGHTS.lock().ok().and_then(|w| w.iter().find(|x| x.0.eq_ignore_ascii_case(n)).map(|x| x.1)).unwrap_or(1.0)
}

/// SR2 cars to load for traffic (names without the prefix): STILWATER_SR2CARS41_LIST=a,b,c, else
/// the SR2 "Default Spawn" day road cars by table weight (top STILWATER_SR2CARS41_N, default 12),
/// else the stubs.
/// mil115 (#23): military / armed vehicles never drive as ambient traffic. STILWATER_MIL115=0 = old.
pub fn mil115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_MIL115").is_ok_and(|v| v.trim() == "0"))
}
/// mil115: SR2 types seen as armed in our traffic (USER shot 05 gun truck = sr2_suv_4dr_luxury05: 3.2 m tall bbox with the roof gun).
const MIL115_NAMES: [&str; 1] = ["suv_4dr_luxury05"];
/// mil115: military by table text (name / display name / group / class mentions an army, a tank, a turret or a gun).
fn military115(v: &sr_formats::sr2_tables::Sr2Vehicle) -> bool {
    let t = format!("{} {} {} {}", v.name, v.display_name, v.group, v.vehicle_class).to_ascii_lowercase();
    ["military", "army", "tank", "turret", "apc", "national guard", "gun"].iter().any(|k| t.contains(k))
}
/// mil115: a loaded SR2 car whose model is taller than 2.6 m (roof gun / turret) - kept out of the random picks too.
pub fn tall115(bbox_h: f32) -> bool { mil115_on() && bbox_h > 2.6 }

/// mix118 (#22): SR1 car types whose name is also in SR2's 'Default Spawn' ambient table (SR2 shipped the same car), filled by
/// ambient_names(). An SR1 car of this kind reads as an SR2 car on the street.
pub static SHARED118: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
/// mix118: an SR1 type that SR2 also has (see SHARED118).
pub fn shared118(name: &str) -> bool { !is_sr2(name) && SHARED118.lock().is_ok_and(|v| v.iter().any(|n| n.eq_ignore_ascii_case(name))) }
/// mix118: the car LOOKS like an SR2 car: an SR2 model, or (STILWATER_MIX118 on) an SR1 type SR2 also has.
pub fn looks2_118(name: &str) -> bool { is_sr2(name) || (crate::parked::mix118_on() && shared118(name)) }
pub fn ambient_names() -> Vec<String> {
    if let Ok(v) = std::env::var("STILWATER_SR2CARS41_LIST") {
        return v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    if let Some(t) = sr2_tables() {
        let n: usize = std::env::var("STILWATER_SR2CARS41_N").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(12);
        let mut cars = t.ambient_cars(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, false);
        // sr2cars42: special sp_* (shortbus = prison-bus variant parts all drawn, looked wrong in
        // d1p_03) and bikes (own sim, bike42) out of the car pool; STILWATER_SR2CARS42_SP=1 keeps sp_*.
        let keep_sp = std::env::var("STILWATER_SR2CARS42_SP").is_ok_and(|v| v.trim() == "1");
        cars.retain(|a| (keep_sp || !a.name.starts_with("sp_")) && !t.vehicle(&a.name).is_some_and(|v| v.is_bike())); // sr2cars42
        // mil115 (#23): no military / armed vehicles in ambient traffic. STILWATER_MIL115=0 = old.
        if mil115_on() {
            for a in &cars {
                if let Some(v) = t.vehicle(&a.name) { log::info!("mil115: SR2 ambient candidate {} '{}' group '{}' class '{}' military {}", a.name, v.display_name, v.group, v.vehicle_class, military115(v)); }
            }
            cars.retain(|a| !t.vehicle(&a.name).is_some_and(military115) && !MIL115_NAMES.iter().any(|m| a.name.eq_ignore_ascii_case(m)));
        }
        // dedup115 (#22): SR2 remakes of SR1 cars with the SAME name (taxi01, lowrider01, wagon_4dr_01 ...) are left out of SR1
        // traffic: the SR1 original drives instead (USER: 'SR1 cars almost never appear'). STILWATER_DEDUP115=0 = old.
        if let Ok(mut sh) = SHARED118.lock() { // mix118: SR1 traffic types that SR2's own ambient table also has (same car name)
            *sh = cars.iter().filter(|a| crate::traffic::sr1_name115(&a.name)).map(|a| a.name.to_ascii_lowercase()).collect();
            log::info!("mix118: {} SR1 traffic types also in SR2's ambient table (look like SR2 cars): {:?}", sh.len(), *sh);
        }
        if !std::env::var("STILWATER_DEDUP115").is_ok_and(|v| v.trim() == "0") {
            let before = cars.len();
            cars.retain(|a| !crate::traffic::sr1_name115(&a.name));
            log::info!("dedup115: {} SR2 types with an SR1 namesake left out ({} -> {})", before - cars.len(), before, cars.len());
        }
        // GUESSED: buses (sp_shortbus01 1/6 of the table share) capped to the mean share, so a
        // 12-type sample is not a bus parade.
        let mean = 1.0 / cars.len().max(1) as f32;
        // sr2cars42: the table is sorted by weight, then name - most fillers tie, so take(n) gave
        // only car_2dr_* (no 4-doors). Keep the heavier ones, then spread evenly over the tied rest.
        let cut = cars.get(n.saturating_sub(1)).map(|a| a.weight).unwrap_or(0.0);
        let mut sel: Vec<usize> = (0..cars.len()).filter(|&i| cars[i].weight > cut + 1e-6).take(n).collect(); // sr2cars42
        let ties: Vec<usize> = (0..cars.len()).filter(|&i| (cars[i].weight - cut).abs() <= 1e-6).collect(); // sr2cars42
        let want = n.saturating_sub(sel.len()).min(ties.len());
        for k in 0..want { sel.push(ties[k * ties.len() / want.max(1)]); } // sr2cars42
        let picked: Vec<(String, f32)> = sel.iter().map(|&i| (cars[i].name.clone(), cars[i].weight.min(2.0 * mean))).collect();
        log::info!("sr2cars41: {} SR2 ambient road cars in the table, loading {}: {:?}", cars.len(), picked.len(), picked);
        if !picked.is_empty() {
            if let Ok(mut w) = WEIGHTS.lock() { *w = picked.clone(); }
            return picked.into_iter().map(|p| p.0).collect();
        }
    }
    STUBS.iter().map(|s| s.0.to_string()).collect()
}

/// (name, length, width, height, wheel radius, body rgb) of the procedural stub cars.
const STUBS: [(&str, f32, f32, f32, f32, [u8; 3]); 3] = [
    ("stub_sedan", 4.8, 1.85, 1.45, 0.34, [200, 200, 205]),
    ("stub_compact", 3.9, 1.7, 1.4, 0.31, [230, 230, 230]),
    ("stub_pickup", 5.3, 2.0, 1.8, 0.40, [210, 210, 200]),
];

/// Load one SR2 car model (real reader when present, else the stub).
pub fn load_model(name: &str) -> anyhow::Result<Sr2CarModel> {
    if stub_forced() || name.starts_with("stub_") {
        return stub_model(name);
    }
    // sr2cars42: REAL SR2 body from sr2veh42's reader; stub only if it fails.
    match real_model(name) {
        Ok(m) => return Ok(m),
        Err(e) => log::warn!("sr2cars42: {name}: SR2 mesh failed ({e}) - stub"),
    }
    let mut m = stub_model(match name { n if n.contains("compact") => "stub_compact", n if n.starts_with("truck") || n.starts_with("suv") || n.starts_with("van") || n.starts_with("sp_") => "stub_pickup", _ => "stub_sedan" })?;
    m.name = name.to_string();
    Ok(m)
}

/// sr2cars42: which non-body parts to draw. Parts with flag 0x2 are optional variants
/// (taxi TopperV1/V2/_On, Ariel01..03, Exhaust_L1..R3): keep the first of each name stem.
/// GUESSED from taxi flags (0x10003/0x10023 optional, 0x10021/0x10001 always).
fn sr2_part_keep(v: &sr_formats::sr2_vehicle::Sr2Vehicle) -> std::collections::HashSet<String> {
    let mut keep = std::collections::HashSet::new();
    let mut stems = std::collections::HashSet::new();
    for p in &v.parts {
        if p.block.is_none() { continue; }
        if p.flags & 0x2 == 0 { keep.insert(p.name.clone()); continue; }
        let mut st = p.name.to_ascii_lowercase();
        if let Some(x) = st.strip_suffix("_on") { st = x.to_string(); }
        let st: String = st.trim_end_matches(|c: char| c.is_ascii_digit() || c == '_').to_string();
        let st = st.strip_suffix('v').map(|x| x.to_string()).unwrap_or(st);
        let st: String = st.trim_end_matches(|c: char| c == 'l' || c == 'r' || c == '_').to_string();
        if stems.insert(st) { keep.insert(p.name.clone()); }
    }
    keep
}

/// sr2cars42: wheel radius GUESSED from the TOP of the wheel arch: nearest body vertex within
/// 0.2 m of the wheel's x and within 35 deg of straight up from the centre (y-z plane) = arch
/// radius; tyre = 0.82 x arch (taxi arch top 0.436 -> 0.357). 0.34 if no arch found.
/// (s42 first try used the whole upper half: bumpers/skirts gave 0.26 on muscle cars - looked at.)
fn sr2_wheel_radius(lod: &sr_formats::sr2_vehicle::Sr2Lod, c: [f32; 3]) -> f32 {
    let mut d = f32::MAX;
    let cos35 = 35f32.to_radians().cos();
    for v in &lod.vertices {
        let p = v.pos;
        if (p[0] - c[0]).abs() >= 0.2 { continue; }
        let (dy, dz) = (p[1] - c[1], p[2] - c[2]);
        let r = (dy * dy + dz * dz).sqrt();
        if r > 0.2 && dy / r > cos35 { d = d.min(r); }
    }
    if d == f32::MAX { 0.34 } else { (d * 0.82).clamp(0.26, 0.6) }
}

// ---------------------------------------------------------------------------------------------
// esc71 LIVERY71: retail mission-car liveries. User s71 shot 5: the tss01 gate police car (car_4dr_police01) was plain grey:
// every carpaint material drew the grey stub x veh65's fixed paint. Retail: <car>.xtbl Variant (highest Weight) -> Colors
// (Color_Choice Slot 'Body Color1' -> Color_Pool 'Gloss Jet Black') and Components 'Decals'/'Digit n' groups; <car>_cust.xtbl
// Slot -> Color_slot Material_list (Body_1, Body_1a) / Texture_component (Material_list Body_2, Texture_var_name Decal_map_2,
// Texture_bmp_name dcl_policelogo.tga); car_pc material record name crc = volition_crc(material name) (VERIFIED police01:
// Body_1 Body_1a Body_2 Body_4 Trim_1 Trim_2 Glass Interior). vehicle_cust_color_pool Base_Paint_Color 0..255 (gamma).
// Decal UV channel = TEXCOORD1 (GUESSED; entity shader samples the decal on uv1). STILWATER_LIVERY71=0 = old grey.
/// car73 DECAL73: retail Decal_map_2 layers (police logo on the doors, city logo, car number) drawn on TEXCOORD2 as an
/// alpha-tested overlay of the same triangles. OPT-IN STILWATER_DECAL73=1 (not yet seen in game, wrap-up 18:19Z) (sr2-carpaint1_s VS bytecode VERIFIED: Decal_Map_1 uv = c24.xy * TEXCOORD1,
/// Decal_Map_2 uv = c24.zw * TEXCOORD2, c24 = consts_a = 1; job 8980 dump _engine_scratch/s73/car73). STILWATER_DECAL73=0 = old.
pub(crate) fn decal73_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_DECAL73").map_or(true, |v| v.trim() != "0") /* coord74 ON */) // car73: OPT-IN until verified in game
}
pub(crate) fn livery71_on() -> bool {
    static V: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_LIVERY71").map_or(true, |v| v.trim() != "0"))
}
thread_local! {
    /// esc71: set by the loader thread of mission cars (veh65) - traffic keeps its random paint.
    pub(crate) static LIVERY71_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
/// esc71: car name (lower case) -> linear instance paint of its retail body colour group.
pub(crate) static LIVERY71_PAINT: std::sync::Mutex<Option<std::collections::HashMap<String, [f32; 3]>>> = std::sync::Mutex::new(None);
pub(crate) fn livery71_paint(kind: &str) -> Option<[f32; 3]> {
    LIVERY71_PAINT.lock().ok()?.as_ref()?.get(&kind.to_ascii_lowercase()).copied()
}
fn sr2_inst71() -> Option<&'static sr_formats::sr2_tables::Sr2Install> {
    static I: std::sync::OnceLock<Option<sr_formats::sr2_tables::Sr2Install>> = std::sync::OnceLock::new();
    I.get_or_init(sr_formats::sr2_tables::Sr2Install::find_default).as_ref()
}
fn colors71() -> Option<&'static sr_formats::sr2_tables::Sr2ColorTables> {
    static C: std::sync::OnceLock<Option<sr_formats::sr2_tables::Sr2ColorTables>> = std::sync::OnceLock::new();
    C.get_or_init(|| sr_formats::sr2_tables::Sr2ColorTables::load(sr2_inst71()?).ok()).as_ref()
}
fn vcrc71(s: &str) -> u32 {
    s.bytes().fold(0u32, |mut h, b| {
        h ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 { h = if h & 1 != 0 { (h >> 1) ^ 0xEDB8_8320 } else { h >> 1 }; }
        h
    })
}
#[derive(Default, Debug, Clone)]
pub(crate) struct Livery71 {
    /// material name (lower case) -> colour (gamma 0..1)
    pub colors: std::collections::HashMap<String, [f32; 3]>,
    /// material name (lower case) -> [Decal_map_1, Decal_map_2]
    pub decals: std::collections::HashMap<String, [Option<String>; 2]>,
    /// volition_crc(material name) -> material name (lower case)
    pub names: std::collections::HashMap<u32, String>,
}
/// esc71: retail default livery of an SR2 vehicle (None = no tables / install).
pub(crate) fn livery71(name: &str) -> Option<Livery71> { livery71v(name, None) }
/// look81: livery of a named retail Variant (mission vehicle 'Variant', e.g. tss01 boat_speed01 'Police'); None / not found = heaviest.
pub(crate) fn livery71v(name: &str, want: Option<&str>) -> Option<Livery71> {
    use sr_formats::sr2_tables::XElem;
    let inst = sr2_inst71()?;
    let veh = inst.xtbl(name).ok()?;
    let cust = inst.xtbl(&format!("{name}_cust")).ok()?;
    let pools = colors71()?;
    fn variants<'a>(e: &'a XElem, out: &mut Vec<&'a XElem>) { for c in &e.children { if c.name.eq_ignore_ascii_case("Variant") { out.push(c) } else { variants(c, out) } } }
    let mut vs = Vec::new();
    variants(&veh.root, &mut vs);
    let w = |e: &XElem| e.f32("Weight").unwrap_or(0.0);
    let var = vs.iter().copied().fold(None::<&XElem>, |b, v| match b { Some(b) if w(b) >= w(v) => Some(b), _ => Some(v) })?;
    let var = want.and_then(|n| vs.iter().copied().find(|v| v.str("Name").is_some_and(|x| x.eq_ignore_ascii_case(n)))).unwrap_or(var); // look81: named variant
    let slots: Vec<&XElem> = cust.records().iter().filter_map(|r| r.child("Component_Slots")).flat_map(|s| s.children_named("Slot")).collect();
    let slot = |n: &str| slots.iter().copied().find(|s| s.str("Name").is_some_and(|x| x.eq_ignore_ascii_case(n)));
    // look81: colour slots ('Body Color1' -> Color_slot 'Paint' -> Material_list body_1) live in the _cust table's Color_Slots,
    // not Component_Slots (VERIFIED boat_speed01_cust probe 10122) -> livery71 never resolved a colour. Named-variant path only.
    let cslots: Vec<&XElem> = if want.is_some() { cust.records().iter().filter_map(|r| r.child("Color_Slots")).flat_map(|s| s.children_named("Slot")).collect() } else { Vec::new() };
    let cslot81 = |n: &str| cslots.iter().copied().find(|s| s.str("Name").is_some_and(|x| x.eq_ignore_ascii_case(n))).or_else(|| slot(n));
    // look81: pool colours are on a 0..~128 scale (Gloss Satin Bright White 127, Ultra Bright White 138, VERIFIED colors probe), the
    // same scale as the materials' own Base_Paint_Color (boat_yacht02 white 0.94 = 120/128) -> /128 (old /255 = half-dark).
    let scale: f32 = if want.is_some() { 128.0 } else { 255.0 };
    let mats = |l: &str| -> Vec<String> { l.split(',').map(|m| m.trim().to_ascii_lowercase()).filter(|m| !m.is_empty()).collect() };
    let mut out = Livery71::default();
    let seed = vcrc71(name) as usize;
    // pick the heaviest chance (equal weights: by the car name crc, deterministic)
    fn pick<'a>(chances: Vec<&'a XElem>, k: usize, seed: usize) -> Option<&'a XElem> {
        let w = |e: &XElem| e.f32("Weight").unwrap_or(0.0);
        let top = chances.iter().map(|c| w(c)).fold(f32::MIN, f32::max);
        let best: Vec<&XElem> = chances.into_iter().filter(|c| (w(c) - top).abs() < 1e-3).collect();
        if best.is_empty() { None } else { Some(best[(seed / 7 + k * 3) % best.len()]) }
    }
    if let Some(cols) = var.child("Colors") {
        for (gi, g) in cols.children_named("Color_Group").enumerate() {
            let Some(ch) = g.child("Color_Chances").and_then(|c| pick(c.children_named("Color_Chance").collect(), gi, seed)) else { continue };
            for cc in ch.child("Color_Choices").map(|c| c.children_named("Color_Choice").collect::<Vec<_>>()).unwrap_or_default() {
                let (Some(sn), Some(cs)) = (cc.str("Slot"), cc.str("Color_Slot")) else { continue };
                let pool = cc.str("Color/Color_Pool").map(|p| p.to_ascii_lowercase()).or_else(|| cc.str("Color/Color_Set").and_then(|s| pools.sets.get(&s.to_ascii_lowercase())?.first().cloned()));
                let Some(rgb) = pool.as_ref().and_then(|p| pools.pool.get(p)) else { continue };
                let Some(sl) = cslot81(sn) else { continue }; // look81
                for c in sl.at("Components").map(|c| c.children_named("Component").collect::<Vec<_>>()).unwrap_or_default() {
                    for cslot in c.at("Color_slots").map(|c| c.children_named("Color_slot").collect::<Vec<_>>()).unwrap_or_default() {
                        if !cslot.str("Name").is_some_and(|n| n.eq_ignore_ascii_case(cs)) { continue; }
                        for m in mats(cslot.str("Material_list").unwrap_or("")) { let k = scale.max(if want.is_some() { rgb[0].max(rgb[1]).max(rgb[2]) } else { 0.0 }); out.colors.insert(m, [(rgb[0] / k).min(1.0), (rgb[1] / k).min(1.0), (rgb[2] / k).min(1.0)]); } // look81: scale (hue kept above 128)
                    }
                }
            }
        }
    }
    if let Some(comps) = var.child("Components") {
        for (gi, g) in comps.children_named("Component_Group").enumerate() {
            let Some(ch) = g.child("Component_Chances").and_then(|c| pick(c.children_named("Component_Chance").collect(), gi, seed)) else { continue };
            for el in ch.child("Components").map(|c| c.children_named("Component_Element").collect::<Vec<_>>()).unwrap_or_default() {
                let (Some(sn), Some(cn)) = (el.str("Slot"), el.str("Component")) else { continue };
                let Some(sl) = slot(sn) else { continue };
                let Some(c) = sl.at("Components").and_then(|c| c.children_named("Component").find(|c| c.str("Name").is_some_and(|n| n.eq_ignore_ascii_case(cn)))) else { continue };
                let Some(tc) = c.at("Properties/Texture_component") else { continue };
                if tc.str("Null_Component").is_some_and(|n| n.eq_ignore_ascii_case("yes")) { continue; }
                let (Some(var_name), Some(bmp)) = (tc.str("Texture_var_name"), tc.str("Texture_bmp_name")) else { continue };
                let k = if var_name.ends_with('2') { 1 } else { 0 };
                for m in mats(tc.str("Material_list").unwrap_or("")) { out.decals.entry(m).or_default()[k] = Some(bmp.to_ascii_lowercase()); }
            }
        }
    }
    for n in out.colors.keys().chain(out.decals.keys()) { out.names.insert(vcrc71(n), n.clone()); }
    if out.names.is_empty() { None } else { Some(out) }
}
/// esc71: Decal_map_2 over Decal_map_1 (straight alpha, nearest resample to the larger size).
fn composite71(key: &str, parts: &[String], car: &str) -> Option<Rgba> {
    let imgs: Vec<(u32, u32, Vec<u8>)> = parts.iter().filter_map(|p| crate::sr2_assets::rgba(p, &[car])).filter(|i| i.0 > 0 && i.1 > 0 && i.2.len() >= (i.0 * i.1 * 4) as usize).collect();
    if imgs.is_empty() { return None; }
    let w = imgs.iter().map(|i| i.0).max()?;
    let h = imgs.iter().map(|i| i.1).max()?;
    let mut acc = vec![[0.0f32; 4]; (w * h) as usize];
    for (iw, ih, px) in &imgs {
        for y in 0..h {
            for x in 0..w {
                let s = (((y * ih / h) * iw + x * iw / w) * 4) as usize;
                let a = px[s + 3] as f32 / 255.0;
                let o = &mut acc[(y * w + x) as usize];
                for c in 0..3 { o[c] = px[s + c] as f32 / 255.0 * a + o[c] * (1.0 - a); }
                o[3] = a + o[3] * (1.0 - a);
            }
        }
    }
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for o in &acc {
        let a = o[3].max(1e-4);
        for c in 0..3 { rgba.push(((o[c] / a).clamp(0.0, 1.0) * 255.0).round() as u8); }
        rgba.push((o[3].clamp(0.0, 1.0) * 255.0).round() as u8);
    }
    log::info!("livery71: {key}: {} layers {w}x{h} from {parts:?}", imgs.len());
    Some(Rgba { name: key.to_ascii_lowercase(), w, h, rgba })
}

/// sr2cars42: real SR2 car (untextured grey until sr2tex42's sr2_assets lands).
/// SR2 car space: x right (driver = -x), y up, z forward -> ENGINE space mirrors x (driver +X),
/// and the origin is moved down to the ground under the wheels (as the stubs / SR1 cars).
fn real_model(name: &str) -> anyhow::Result<Sr2CarModel> {
    use sr_formats::sr2_vehicle as sv;
    let v = sv::load_sr2_vehicle(name).map_err(|e| anyhow::anyhow!("{e}"))?;
    // sr2cars42: stock look = sr2veh42 default_vids (<car>_cust.xtbl first component per slot,
    // VERIFIED taxi: 1 topper/antenna/exhaust); old flag-0x2 stem guess only if no _cust table.
    let keep: std::collections::HashSet<String> = match &v.default_vids {
        Some(vids) => (0..v.parts.len()).filter(|&i| v.parts[i].block.is_some() && v.part_visible(i, vids)).map(|i| v.parts[i].name.clone()).collect(),
        None => sr2_part_keep(&v),
    };
    let lod = v.assemble(0, &|n: &str| n == "Body" || keep.contains(n));
    // glass = materials used by the window parts (win_*), GUESSED until sr2tex42 maps shaders
    let mut glass_mats: std::collections::HashSet<u16> = std::collections::HashSet::new();
    for p in v.parts.iter().filter(|p| p.block.is_some() && p.name.to_ascii_lowercase().starts_with("win") && keep.contains(&p.name)) {
        for sm in v.assemble(0, &|n: &str| n == p.name).submeshes { glass_mats.insert(sm.material); }
    }
    if lod.indices.is_empty() { anyhow::bail!("no triangles"); }
    // wheels (car_pc has centres only; meshes are shared in vcomp_pc -> procedural for now)
    let mut wheels_raw: Vec<(String, [f32; 3], f32)> = Vec::new();
    let mut wheel_rots: Vec<[f32; 9]> = Vec::new(); // sr2cars42: anchor rotation (FR/BR 180 deg about y)
    // wheel hubs = parts without a mesh of kind 2 (front, steered) / 3 (rear), whatever their
    // name (PD_wheel_FL, PD_ExternalizedWheelFR, PD_externilizedWheel_BLeeer...) - taxi VERIFIED.
    for (i, p) in v.parts.iter().enumerate() {
        if p.block.is_some() || (p.kind != 2 && p.kind != 3) { continue; }
        let (rot, pos) = v.part_world(i);
        wheel_rots.push(rot);
        let tag = if p.kind == 2 { "_fl" } else { "_bl" };
        wheels_raw.push((format!("{}{tag}", p.name.to_ascii_lowercase()), pos, sr2_wheel_radius(&lod, pos)));
    }
    if wheels_raw.len() < 2 { anyhow::bail!("{} wheels", wheels_raw.len()); }
    let radii: Vec<f32> = wheels_raw.iter().map(|w| { let same: Vec<f32> = wheels_raw.iter().filter(|o| (o.1[2] - w.1[2]).abs() < 0.3).map(|o| o.2).collect(); same.iter().sum::<f32>() / same.len() as f32 }).collect();
    // the arch guess is noisy per axle (muscle rear 0.26, classic01 rear 0.47): one radius per car
    // = median, 0.30..0.55. GUESSED until sr2veh42's vcomp wheel meshes give the real tyre size.
    let mut sorted = radii.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let r_arch = sorted[sorted.len() / 2];
    // sr2cars42: real tyre = sr2veh42 vcomp stock wheel (tire 000 r 0.317, rim R100; stock pick
    // GUESSED by sr2veh42). Arch guess > 1.25 x tyre on suv/truck/van -> scale the wheel up (GUESSED;
    // on cars the arch guess was noise: classic01/exotic03/sports05 0.46-0.55).
    let vc = sr_formats::sr2_vcomp::load_sr2_vcomp().ok();
    let tyre = vc.and_then(|vc| vc.tire_radius(sr_formats::sr2_vcomp::SR2_STOCK_TIRE)).unwrap_or(0.317);
    let r_car = if vc.is_some() { if r_arch > tyre * 1.25 && ["suv", "truck", "van", "sp_"].iter().any(|k| name.starts_with(k)) { r_arch.min(0.55) } else { tyre } } else { r_arch.clamp(0.30, 0.55) };
    let wheel_scale = r_car / tyre;
    for w in wheels_raw.iter_mut() { w.2 = r_car; }
    let ground = wheels_raw.iter().map(|w| w.1[1] - w.2).sum::<f32>() / wheels_raw.len() as f32;
    let eng = |p: [f32; 3]| Vec3::new(-p[0], p[1] - ground, p[2]);
    let grey = format!("sr2grey_{name}");
    let white = format!("sr2white_{name}"); // sr2cars43
    // sr2cars42: textures via sr2tex42's sr2_assets (car_pc material index -> Sr2Draw); grey if
    // that fails or STILWATER_SR2CARS42_TEX=0.
    let draws: Option<Vec<crate::sr2_assets::Sr2Draw>> = if std::env::var("STILWATER_SR2CARS42_TEX").is_ok_and(|v| v.trim() == "0") {
        None
    } else {
        crate::sr2_assets::mesh_file(&format!("{name}.car_pc")).and_then(|d| crate::sr2_assets::car_draws(&d)).map(|x| x.1)
    };
    // esc71 LIVERY71: retail colour scheme + decals of the vehicle's default variant (mission cars only)
    let liv71 = if livery71_on() && LIVERY71_SCOPE.with(|c| c.get()) { livery71(name) } else { None };
    let names71: Vec<Option<String>> = match (&liv71, crate::sr2_assets::mesh_file(&format!("{name}.car_pc"))) {
        (Some(l), Some(d)) => sr_formats::sr2_material::parse_car_pc_materials(&d).map(|c| c.block.materials.iter().map(|m| l.names.get(&m.name_crc).cloned()).collect()).unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut composites71: Vec<(String, Vec<String>)> = Vec::new();
    let mut tex_keys: Vec<String> = Vec::new();
    let mut mats: Vec<Sr2CarMat> = Vec::new();
    let mut mat_of: Vec<(u16, u16)> = Vec::new();
    let mut mat_tints: Vec<Option<[f32; 3]>> = Vec::new(); // sr2cars43
    let mut ov73: Vec<(u16, u16)> = Vec::new(); // car73 DECAL73: (material, its Decal_map_2 overlay material)
    // one SR2 LOD (car space) -> engine Geometry: mirror x (flips winding -> swap 2 indices),
    // one Sr2CarMat per SR2 material used (shared by body + hinged parts)
    let mut conv = |lod: &sv::Sr2Lod| -> Geometry {
        let mut body = Geometry::default();
        for vx in &lod.vertices {
            body.positions.push(eng(vx.pos).into());
            body.normals.push([-vx.normal[0], vx.normal[1], vx.normal[2]]);
            body.uvs.push(vx.uv);
            body.uvs1.push(vx.uv1);
        }
        for sm in &lod.submeshes {
            let mi = match mat_of.iter().find(|m| m.0 == sm.material) {
                Some(m) => m.1,
                None => {
                    let glass = glass_mats.contains(&sm.material);
                    let d = draws.as_ref().and_then(|d| d.get(sm.material as usize));
                    if d.is_some_and(|d| d.skip) { continue; } // shadow volume / helper: not drawn
                    let mut m = Sr2CarMat { diffuse: if glass { None } else { Some(grey.clone()) }, glass, ..Default::default() };
                    let mut ov_tex73: Option<String> = None; // car73
                    if let Some(d) = d {
                        for k in [&d.diffuse, &d.normal, &d.spec].into_iter().flatten() { if !tex_keys.contains(k) { tex_keys.push(k.clone()); } }
                        let tint = if tint43() && !d.paint && d.tint.iter().any(|c| (c - 1.0).abs() > 0.01) { Some(d.tint) } else { None }; // sr2cars43
                        // sr2cars43: untextured tinted part (sr2-cardiffuse1) -> white so the tint is the colour
                        let base = if tint.is_some() && d.diffuse.is_none() { Some(white.clone()) } else { m.diffuse };
                        m = Sr2CarMat { diffuse: d.diffuse.clone().or(base), normal: d.normal.clone(), spec: d.spec.clone(), paint: d.paint, glass: d.glass || glass, consts: d.car_consts.clone(), decal: None }; // sr2tex45 consts
                        while mat_tints.len() < mats.len() { mat_tints.push(None); }
                        mat_tints.push(tint);
                        if m.glass && d.diffuse.is_none() { m.diffuse = None; }
                        // esc71 LIVERY71: body / trim colour slot -> Base_Paint_Color on white; decal slots -> one composite
                        if let (true, Some(l), Some(ln)) = (d.paint, liv71.as_ref(), names71.get(sm.material as usize).cloned().flatten()) {
                            if let Some(c) = l.colors.get(&ln) {
                                m.consts.retain(|(h, _)| *h != 0x3e34_4564);
                                m.consts.push((0x3e34_4564, [c[0], c[1], c[2], 1.0]));
                                m.diffuse = Some(white.clone());
                            }
                            if let Some(ds) = l.decals.get(&ln) {
                                if decal73_on() { ov_tex73 = ds[1].as_ref().map(|n| crate::sr2_assets::key(n)); } // car73 DECAL73
                                // esc72 LIVERY72: STILWATER_LIVERY72_LAYERS = decal layers composited on uv1. Default '1' = Decal_map_1 only
                                // (VERIFIED job 8763 shot d_20: checkers + rear slogan land right). Decal_map_2 (police logo / city logo)
                                // smeared blue over the rear quarter on uv1 (job 8762 c_20) -> it must use another UV set (uv2?, not loaded). '12' = s71 WIP.
                                let lay72 = std::env::var("STILWATER_LIVERY72_LAYERS").unwrap_or_else(|_| "1".into());
                                let parts: Vec<String> = ds.iter().enumerate().filter(|(i, _)| lay72.contains(char::from(b'1' + *i as u8))).filter_map(|(_, d)| d.clone()).collect();
                                if !parts.is_empty() {
                                    let key = format!("sr2dcl71_{name}_{ln}");
                                    if !composites71.iter().any(|c| c.0 == key) { composites71.push((key.clone(), parts)); }
                                    m.decal = Some(key);
                                }
                            }
                        }
                    }
                    mats.push(m);
                    mat_of.push((sm.material, (mats.len() - 1) as u16));
                    let mi = (mats.len() - 1) as u16;
                    if let Some(k) = ov_tex73 {
                        // car73 DECAL73: overlay = the decal alone (alpha-tested, untinted trim shading) on TEXCOORD2
                        if !tex_keys.contains(&k) { tex_keys.push(k.clone()); }
                        mats.push(Sr2CarMat { diffuse: Some(k), ..Default::default() });
                        ov73.push((mi, (mats.len() - 1) as u16));
                    }
                    mi
                }
            };
            let first = body.indices.len() as u32;
            let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
            for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
                body.indices.extend_from_slice(&[t[0], t[2], t[1]]);
            }
            body.draws.push((first, body.indices.len() as u32 - first, mi));
            // car73 DECAL73: the triangles that carry the Decal_map_2 (uv2 inside the decal, not the far-away 'off' uvs)
            if let Some(&(_, om)) = ov73.iter().find(|o| o.0 == mi).filter(|_| crate::drive::decal130_on()) {
                // car130 DECAL130: the Decal_map_2 overlay CLIPPED to the decal square (boat79 overlay79, retail clamp + clear border);
                // whole triangles wrapped the police logo / car number ('POLICEPO'). STILWATER_DECAL130=0 = old whole triangles.
                crate::sr2_flow62::overlay79(&mut body, lod, a, b, om, &|p| eng(p).to_array());
            } else if let Some(&(_, om)) = ov73.iter().find(|o| o.0 == mi) {
                let inside = |u: [f32; 2]| u[0] >= -0.02 && u[0] <= 1.02 && u[1] >= -0.02 && u[1] <= 1.02;
                let first = body.indices.len() as u32;
                for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
                    let vs = [&lod.vertices[t[0] as usize], &lod.vertices[t[1] as usize], &lod.vertices[t[2] as usize]];
                    if !vs.iter().any(|v| inside(v.uv2)) { continue; }
                    let (lo, hi) = vs.iter().fold(([f32::MAX; 2], [f32::MIN; 2]), |(lo, hi), v| ([lo[0].min(v.uv2[0]), lo[1].min(v.uv2[1])], [hi[0].max(v.uv2[0]), hi[1].max(v.uv2[1])]));
                    if hi[0] - lo[0] > 1.5 || hi[1] - lo[1] > 1.5 { continue; }
                    let base = body.positions.len() as u32;
                    for vx in vs {
                        body.positions.push(eng(vx.pos).into());
                        body.normals.push([-vx.normal[0], vx.normal[1], vx.normal[2]]);
                        body.uvs.push(vx.uv2);
                        body.uvs1.push(vx.uv2);
                    }
                    body.indices.extend_from_slice(&[base, base + 2, base + 1]);
                }
                let n = body.indices.len() as u32 - first;
                if n > 0 { body.draws.push((first, n, om)); }
            }
        }
        body
    };
    // sr2cars42: doors/hood/trunk from sr2rig42's sr2_vehicle_hinges (part origin = hinge, VERIFIED
    // by geometry on 130 cars) -> own hinged parts in ENGINE car space (mirror_x, ground shift);
    // the rest (incl. kind-4 bumpers "Other") stays in the body. STILWATER_SR2CARS42_DOORS=0 = off.
    let mut hinged: Vec<Sr2Hinged> = Vec::new();
    let mut in_hinge: std::collections::HashSet<String> = std::collections::HashSet::new();
    if !std::env::var("STILWATER_SR2CARS42_DOORS").is_ok_and(|x| x.trim() == "0") {
        for h in sr_anim::sr2_pose::sr2_vehicle_hinges(&v) {
            let door = matches!(h.kind, sr_anim::sr2_pose::Sr2HingeKind::Door { .. });
            if !door && !matches!(h.kind, sr_anim::sr2_pose::Sr2HingeKind::Hood | sr_anim::sr2_pose::Sr2HingeKind::Trunk) { continue; }
            let names: std::collections::HashSet<String> = h.subtree.iter().filter_map(|&i| v.parts.get(i)).filter(|p| keep.contains(&p.name)).map(|p| p.name.clone()).collect();
            if names.is_empty() || names.iter().any(|n| in_hinge.contains(n)) { continue; }
            let sub = v.assemble(0, &|n: &str| names.contains(n));
            if sub.indices.is_empty() { continue; }
            let m = h.mirror_x();
            let geometry = conv(&sub);
            in_hinge.extend(names);
            hinged.push(Sr2Hinged { name: h.name.clone(), door, geometry, pivot: m.pivot - Vec3::new(0.0, ground, 0.0), axis: m.axis, max_angle: m.max_angle });
        }
    }
    let body_lod = v.assemble(0, &|n: &str| n == "Body" || (keep.contains(n) && !in_hinge.contains(n)));
    let body = conv(&body_lod);
    let wheel_mat = mats.len() as u16;
    mats.push(Sr2CarMat { diffuse: Some(format!("sr2stub_wheel_{name}")), ..Default::default() });
    // real wheel mesh (wheel space, axle x) rotated by the anchor (rims face out), scaled, x mirrored
    let stock = vc.map(|vc| vc.stock_wheel(0)).filter(|l| !l.indices.is_empty());
    // sr2cars43: wheel materials from the vcomp material block (sr2veh42: submesh material & 0x7fff
    // -> vc.materials -> vc.textures), drawn via sr2_assets::draw_for like the body. Off:
    // STILWATER_SR2CARS43_WHEELTEX=0 (dark checker as before).
    let mut wheel_mat_of: Vec<(u16, u16)> = Vec::new();
    if !std::env::var("STILWATER_SR2CARS43_WHEELTEX").is_ok_and(|x| x.trim() == "0") {
        if let (Some(vc), Some(l)) = (vc, stock.as_ref()) {
            if let Some(blk) = vc.materials.as_ref() {
                for sm in &l.submeshes {
                    let vm = sm.material & 0x7fff;
                    if wheel_mat_of.iter().any(|m| m.0 == vm) { continue; }
                    let Some(m) = blk.materials.get(vm as usize) else { continue };
                    let d = crate::sr2_assets::draw_for(m, &vc.textures);
                    log::info!("sr2cars43: {name} wheel mat {vm}: {} diffuse {:?} normal {:?} tint {:?} colour {:?} kind {}", d.shader_name, d.diffuse, d.normal, d.tint, d.colour, d.car_kind);
                    if d.skip { wheel_mat_of.push((vm, u16::MAX)); continue; }
                    for k in [&d.diffuse, &d.normal, &d.spec].into_iter().flatten() { if !tex_keys.contains(k) { tex_keys.push(k.clone()); } }
                    let tint = if tint43() && d.tint.iter().any(|c| (c - 1.0).abs() > 0.01) { Some(d.tint) } else { None };
                    // sr2cars44: the rim submesh is sr2-carpaint1 (paint=true, no diffuse, VERIFIED log mat 0) - drawn as a
                    // dark checker before. Stock SR2 rims read silver in retail: silver tint on white (value GUESSED).
                    // STILWATER_SR2CARS44_RIM=0 = old.
                    let tint = if d.paint && !std::env::var("STILWATER_SR2CARS44_RIM").is_ok_and(|x| x.trim() == "0") { Some(RIM_SILVER44) } else { tint };
                    let diffuse = d.diffuse.clone().or_else(|| Some(if tint.is_some() { white.clone() } else { format!("sr2stub_wheel_{name}") }));
                    while mat_tints.len() < mats.len() { mat_tints.push(None); }
                    mat_tints.push(tint);
                    mats.push(Sr2CarMat { diffuse, normal: d.normal.clone(), spec: d.spec.clone(), paint: false, glass: d.glass, consts: Vec::new(), decal: None }); // sr2tex45
                    wheel_mat_of.push((vm, (mats.len() - 1) as u16));
                }
            }
        }
    }
    log::info!("sr2cars43: {name} wheel materials {:?}", wheel_mat_of);
    let wheel_geo_real = |rot: &[f32; 9]| -> Option<Geometry> {
        let l = stock.as_ref()?;
        let mut g = Geometry::default();
        let rm = |a: [f32; 3]| [rot[0] * a[0] + rot[1] * a[1] + rot[2] * a[2], rot[3] * a[0] + rot[4] * a[1] + rot[5] * a[2], rot[6] * a[0] + rot[7] * a[1] + rot[8] * a[2]];
        for vx in &l.vertices {
            let p = rm(vx.pos);
            let n = rm(vx.normal);
            g.positions.push([-p[0] * wheel_scale, p[1] * wheel_scale, p[2] * wheel_scale]);
            g.normals.push([-n[0], n[1], n[2]]);
            g.uvs.push(vx.uv);
            g.uvs1.push(vx.uv1);
        }
        if wheel_mat_of.is_empty() {
            for t in l.indices.chunks_exact(3) { g.indices.extend_from_slice(&[t[0], t[2], t[1]]); }
            g.draws.push((0, g.indices.len() as u32, wheel_mat));
        } else {
            // sr2cars43: one draw per vcomp submesh with its own material
            for sm in &l.submeshes {
                let mi = wheel_mat_of.iter().find(|m| m.0 == sm.material & 0x7fff).map_or(wheel_mat, |m| m.1);
                if mi == u16::MAX { continue; }
                let first = g.indices.len() as u32;
                let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
                for t in l.indices[a.min(l.indices.len())..b.min(l.indices.len())].chunks_exact(3) { g.indices.extend_from_slice(&[t[0], t[2], t[1]]); }
                g.draws.push((first, g.indices.len() as u32 - first, mi));
            }
        }
        Some(g)
    };
    let wheels = wheels_raw
        .iter()
        .zip(wheel_rots.iter())
        .map(|((n, p, r), rot)| Sr2Wheel { center: eng(*p), radius: *r, width: 0.24, steered: n.ends_with("_fl") || n.ends_with("_fr"), geometry: wheel_geo_real(rot).unwrap_or_else(|| wheel_geo(*r, 0.24, wheel_mat)) })
        .collect();
    let seats = v.points.iter().filter(|p| p.name.eq_ignore_ascii_case("driver") || p.name.starts_with("passenger") || p.name.to_ascii_lowercase().starts_with("siren_")).map(|p| (p.name.to_ascii_lowercase(), eng(p.pos))).collect(); // esc69: + retail light-bar points (siren_*) for police light bars
    let mass = sr2_tables().and_then(|t| t.vehicle(name)).and_then(|h| h.handling.mass);
    let mut textures = vec![solid(&grey, [150, 150, 155], false), solid(&format!("sr2stub_wheel_{name}"), [35, 35, 35], true), solid(&white, [255, 255, 255], false)]; // sr2cars43: + white
    let mut missing = 0;
    for k in &tex_keys {
        match crate::sr2_assets::rgba(k, &[name]) {
            Some((w, h, rgba)) => textures.push(Rgba { name: k.to_ascii_lowercase(), w, h, rgba }),
            None => missing += 1,
        }
    }
    // esc71 LIVERY71: decal composites (Decal_map_1 under Decal_map_2)
    for (key, parts) in &composites71 {
        match composite71(key, parts, name) {
            Some(t) => textures.push(t),
            None => { log::warn!("livery71: {name}: decals {parts:?} did not decode"); for m in &mut mats { if m.decal.as_deref() == Some(key.as_str()) { m.decal = None; } } }
        }
    }
    if let Some(l) = liv71.as_ref() {
        // body group = the coloured carpaint colour with most triangles -> instance paint (linear) for veh65
        let mut groups: Vec<([f32; 3], usize)> = Vec::new();
        let mut add = |g: &Geometry| for &(_, count, mi) in &g.draws {
            let Some(m) = mats.get(mi as usize) else { continue };
            if !m.paint || m.decal.is_none() && m.diffuse.as_deref() != Some(white.as_str()) { continue; }
            let Some((_, c)) = m.consts.iter().find(|(h, _)| *h == 0x3e34_4564) else { continue };
            let c = [c[0], c[1], c[2]];
            match groups.iter_mut().find(|g| (0..3).all(|i| (g.0[i] - c[i]).abs() < 0.01)) { Some(g) => g.1 += count as usize, None => groups.push((c, count as usize)) }
        };
        add(&body);
        for h in &hinged { add(&h.geometry); }
        if let Some(g) = groups.iter().max_by_key(|g| g.1) {
            let lin = [g.0[0].max(0.0).powf(2.2), g.0[1].max(0.0).powf(2.2), g.0[2].max(0.0).powf(2.2)];
            if let Ok(mut p) = LIVERY71_PAINT.lock() { p.get_or_insert_with(Default::default).insert(name.to_ascii_lowercase(), lin); }
        }
        log::info!("livery71: {name}: colours {:?} decals {:?} body paint groups {:?} composites {}", l.colors, l.decals, groups, composites71.len());
    }
    if missing > 0 {
        // a texture that did not decode -> drop it from the materials (grey / untextured instead)
        let have: std::collections::HashSet<String> = textures.iter().map(|t| t.name.clone()).collect();
        for m in &mut mats {
            for t in [&mut m.diffuse, &mut m.normal, &mut m.spec] {
                if t.as_ref().is_some_and(|n| !have.contains(&n.to_ascii_lowercase())) { *t = None; }
            }
            if m.diffuse.is_none() && !m.glass { m.diffuse = Some(grey.clone()); }
        }
    }
    log::info!("sr2cars42: {name} real SR2 mesh: {} verts {} tris {} mats, {} wheels r {:?}, ground {:.2}, textures {}/{} draws {}, hinged {:?}", lod.vertices.len(), lod.indices.len() / 3, mats.len(), wheels_raw.len(), wheels_raw.iter().map(|w| (w.2 * 100.0).round() / 100.0).collect::<Vec<_>>(), ground, tex_keys.len() - missing, tex_keys.len(), draws.is_some(), hinged.iter().map(|h| (h.name.as_str(), h.door)).collect::<Vec<_>>());
    Ok(Sr2CarModel {
        name: name.to_string(),
        body,
        mats,
        wheels,
        seats,
        textures,
        mass,
        hinged,
        mat_tints,
    })
}

/// Build the CarData (Car + handling + textures) for traffic from an SR2 model.
pub fn car_data(tables: &sr_tables::TableSet, name: &str) -> anyhow::Result<CarData> {
    let m = load_model(name)?;
    let template = std::env::var("STILWATER_SR2CARS41_TEMPLATE").unwrap_or_else(|_| "car_4dr_standard08".into());
    let mut params = HandlingParams::get(tables, &template).map_err(|e| anyhow::anyhow!("sr2cars41 handling template {template}: {e}"))?;
    params.name = format!("{PREFIX}{name}");
    if let Some(mass) = m.mass.filter(|m| *m > 100.0) {
        params.mass = mass;
    }
    if let Some(h) = sr2_tables().and_then(|t| t.vehicle(name)) {
        if let Some(mass) = h.handling.mass.filter(|m| *m > 100.0) { params.mass = mass; }
        if sr_vehicle::sim::handling53_on() { params.apply_sr2(&h.handling); params.apply_sr2_steering(&h.group, h.raw.as_ref()); } // drive53: own SR2 retail handling row + group steering rates, not the SR1 template
    }
    let (car, textures) = build_car(&format!("{PREFIX}{name}"), m);
    Ok(CarData::new_sr2(car, params, textures))
}

/// SR2 model -> sr_vehicle::Car (engine space). Parts = one per wheel (kind SteeredWheel / Wheel,
/// local = translation to the wheel centre, geometry centred on it).
pub fn build_car(resource: &str, m: Sr2CarModel) -> (Car, Vec<Rgba>) {
    let mut texture_names: Vec<String> = Vec::new();
    let mut tex = |n: &Option<String>| -> Option<u32> {
        let n = n.as_ref()?.to_ascii_lowercase();
        Some(match texture_names.iter().position(|t| *t == n) {
            Some(i) => i as u32,
            None => { texture_names.push(n); (texture_names.len() - 1) as u32 }
        })
    };
    let materials: Vec<Material> = m
        .mats
        .iter()
        .enumerate()
        .map(|(mi, s)| {
            let mut t = Vec::new();
            if let Some(i) = tex(&s.diffuse) { t.push((material::DIFFUSE, i)); }
            if let Some(i) = tex(&s.normal) { t.push((material::NORMAL, i)); }
            if let Some(i) = tex(&s.spec) { t.push((material::SPECULAR, i)); }
            if let Some(i) = tex(&s.decal) { t.push((material::DECAL, i)); } // esc71 LIVERY71
            let shader = if s.glass { material::WINDOW_SHADER } else if s.paint { material::PAINT_SHADER } else { 0 };
            // sr2cars43: tint -> Diffuse_Color (gamma; drive::car_tint decodes ^2.2)
            let mut constants = match m.mat_tints.get(mi).copied().flatten() { Some(c) if !s.glass && !s.paint => vec![(0x03e0_b860u32, [c[0].max(0.0).powf(1.0 / 2.2), c[1].max(0.0).powf(1.0 / 2.2), c[2].max(0.0).powf(1.0 / 2.2), 1.0])], _ => Vec::new() };
            if !s.glass || crate::sr2_assets::tex47_glass() { constants.extend(s.consts.iter().copied()); } // sr2tex45 // sr2tex47: glass gets its SR2 glass consts
            Material { shader, id: 0, textures: t, constants }
        })
        .collect();
    let mut parts = Vec::new();
    let mut wheels = Vec::new();
    for (i, w) in m.wheels.iter().enumerate() {
        let local = Affine3A::from_translation(w.center);
        parts.push(CarPart {
            index: i,
            kind: if w.steered { PartKind::SteeredWheel } else { PartKind::Wheel },
            parent: None,
            flags: 0,
            local,
            world: local,
            geometry: w.geometry.clone(),
            hinge: None,
            bbox_min: Vec3::new(-0.5 * w.width, -w.radius, -w.radius),
            bbox_max: Vec3::new(0.5 * w.width, w.radius, w.radius),
            collision_shapes: 1,
            visible: true,
        });
        wheels.push(WheelDesc { part: i, position: w.center, radius: w.radius, width: w.width, steered: w.steered, left: w.center.x > 0.0, axle: 0, hubs: Vec::new() });
    }
    // sr2cars42: hinged parts (kind Hinged, geometry in car space, local = world = identity,
    // hinge pivot/axis in car space = parent space since parent None)
    let mut doors = Vec::new();
    for h in &m.hinged {
        let i = parts.len();
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for p in &h.geometry.positions { lo = lo.min(Vec3::from(*p)); hi = hi.max(Vec3::from(*p)); }
        parts.push(CarPart {
            index: i,
            kind: PartKind::Hinged,
            parent: None,
            flags: 0,
            local: Affine3A::IDENTITY,
            world: Affine3A::IDENTITY,
            geometry: h.geometry.clone(),
            hinge: Some(sr_vehicle::car::Hinge { axis: h.axis.into(), pivot: h.pivot.into(), max_angle: h.max_angle }),
            bbox_min: lo,
            bbox_max: hi,
            collision_shapes: 0,
            visible: true,
        });
        if h.door { doors.push(i); }
    }
    // axles front (+Z) first, as Car::from_car_file
    let mut zs: Vec<f32> = wheels.iter().map(|w| w.position.z).collect();
    zs.sort_by(|a, b| b.total_cmp(a));
    let mut axle_z: Vec<f32> = Vec::new();
    for z in zs {
        if axle_z.last().is_none_or(|&l| (l - z).abs() > 0.3) { axle_z.push(z); }
    }
    for w in &mut wheels {
        w.axle = axle_z.iter().position(|&z| (z - w.position.z).abs() <= 0.3).unwrap_or(0);
    }
    wheels.sort_by(|a, b| a.axle.cmp(&b.axle).then(b.left.cmp(&a.left)));
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in m.body.positions.iter().chain(m.hinged.iter().flat_map(|h| h.geometry.positions.iter())) { lo = lo.min(Vec3::from(*p)); hi = hi.max(Vec3::from(*p)); } // sr2cars42: + hinged
    for w in &m.wheels {
        lo = lo.min(w.center - Vec3::new(0.5 * w.width, w.radius, w.radius));
        hi = hi.max(w.center + Vec3::new(0.5 * w.width, w.radius, w.radius));
    }
    if lo.x > hi.x { lo = Vec3::new(-0.9, 0.0, -2.3); hi = Vec3::new(0.9, 1.5, 2.3); }
    let mut seats = m.seats.clone();
    if !seats.iter().any(|s| s.0.eq_ignore_ascii_case("driver")) {
        // GUESSED: driver seat 0.37 m to the driver side, slightly behind the centre, at 40% height.
        let c = (lo + hi) * 0.5;
        seats.push(("driver".into(), Vec3::new(c.x + 0.2 * (hi.x - lo.x), lo.y + 0.4 * (hi.y - lo.y), c.z - 0.1 * (hi.z - lo.z))));
    }
    let locators = seats.iter().map(|(n, p)| Locator { name: n.clone(), flags: 0, position: (*p).into(), rotation: [0.0, 0.0, 0.0, 1.0] }).collect();
    let mut car = Car {
        name: resource.to_string(),
        body: m.body,
        parts,
        wheels,
        alternate_wheels: Vec::new(),
        locators,
        materials,
        texture_names,
        doors,
        bbox_min: lo,
        bbox_max: hi,
        paint_choices: Vec::new(), // rend150
        variant: None,
    };
    // veh55: SR2 meshes have triangles whose winding disagrees with their vertex normals (whole materials on one
    // door side, e.g. luxury02 / compact03 / wagon01, log 'veh55 doorfaces' audio12_6517). The entity shader is
    // two-sided and flips the normal on back faces, so those faces were lit from behind (dark door panels).
    // STILWATER_SR2WIND55 (DEFAULT ON, =0 old): turn such triangles round so the winding matches the normals.
    if sr2wind55_on() {
        let mut n = wind55(&mut car.body);
        let total: usize = car.body.indices.len() / 3 + car.parts.iter().map(|p| p.geometry.indices.len() / 3).sum::<usize>();
        for p in &mut car.parts { n += wind55(&mut p.geometry); }
        log::info!("veh55 sr2wind: {resource} turned {n} of {total} triangles");
    }
    (car, m.textures)
}

/// veh55: STILWATER_SR2WIND55 switch (DEFAULT ON, =0 = old winding).
pub fn sr2wind55_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2WIND55").map_or(true, |v| v.trim() != "0"))
}

/// veh55: swap the winding of triangles whose face normal points against their summed vertex normals.
fn wind55(g: &mut Geometry) -> usize {
    let mut n = 0;
    let (pos, nrm) = (&g.positions, &g.normals);
    for t in g.indices.chunks_exact_mut(3) {
        let p = |i: u32| pos.get(i as usize).map_or(Vec3::ZERO, |v| Vec3::from(*v));
        let q = |i: u32| nrm.get(i as usize).map_or(Vec3::ZERO, |v| Vec3::from(*v));
        let f = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
        let vn = q(t[0]) + q(t[1]) + q(t[2]);
        if f.dot(vn) < 0.0 && vn.length_squared() > 1e-6 {
            t.swap(1, 2);
            n += 1;
        }
    }
    n
}

// ---------------------------------------------------------------- stub cars (plumbing)

fn push_box(g: &mut Geometry, lo: Vec3, hi: Vec3, mat: u16) {
    let first = g.indices.len() as u32;
    let faces: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::Y, Vec3::Z), (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
        (Vec3::Y, Vec3::Z, Vec3::X), (Vec3::NEG_Y, Vec3::NEG_Z, Vec3::X),
        (Vec3::Z, Vec3::X, Vec3::Y), (Vec3::NEG_Z, Vec3::NEG_X, Vec3::Y),
    ];
    let c = (lo + hi) * 0.5;
    let h = (hi - lo) * 0.5;
    for (n, u, v) in faces {
        let base = g.positions.len() as u32;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = c + n * h + u * h * a + v * h * b;
            g.positions.push(p.into());
            g.normals.push(n.into());
            g.uvs.push([(a + 1.0) * 0.5, (b + 1.0) * 0.5]);
            g.uvs1.push([(a + 1.0) * 0.5, (b + 1.0) * 0.5]);
        }
        // counter-clockwise seen from outside (u x v = n)
        g.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    g.draws.push((first, g.indices.len() as u32 - first, mat));
}

fn wheel_geo(radius: f32, width: f32, mat: u16) -> Geometry {
    let mut g = Geometry::default();
    let n = 16;
    for side in [-1.0f32, 1.0] {
        let x = side * width * 0.5;
        let c = g.positions.len() as u32;
        g.positions.push([x, 0.0, 0.0]); g.normals.push([side, 0.0, 0.0]); g.uvs.push([0.5, 0.5]); g.uvs1.push([0.5, 0.5]);
        for k in 0..n {
            let a = k as f32 / n as f32 * std::f32::consts::TAU;
            g.positions.push([x, radius * a.cos(), radius * a.sin()]);
            g.normals.push([side, 0.0, 0.0]);
            g.uvs.push([0.5 + 0.5 * a.cos(), 0.5 + 0.5 * a.sin()]);
            g.uvs1.push([0.5, 0.5]);
        }
        for k in 0..n as u32 {
            let (a, b) = (c + 1 + k, c + 1 + (k + 1) % n as u32);
            if side > 0.0 { g.indices.extend_from_slice(&[c, b, a]); } else { g.indices.extend_from_slice(&[c, a, b]); }
        }
    }
    // tread
    let base = g.positions.len() as u32;
    for k in 0..=n {
        let a = k as f32 / n as f32 * std::f32::consts::TAU;
        for side in [-1.0f32, 1.0] {
            g.positions.push([side * width * 0.5, radius * a.cos(), radius * a.sin()]);
            g.normals.push([0.0, a.cos(), a.sin()]);
            g.uvs.push([k as f32 / n as f32 * 4.0, (side + 1.0) * 0.5]);
            g.uvs1.push([0.0, 0.0]);
        }
    }
    for k in 0..n as u32 {
        let (a0, a1, b0, b1) = (base + 2 * k, base + 2 * k + 1, base + 2 * k + 2, base + 2 * k + 3);
        g.indices.extend_from_slice(&[a0, b0, a1, a1, b0, b1]);
    }
    g.draws.push((0, g.indices.len() as u32, mat));
    g
}

fn solid(name: &str, rgb: [u8; 3], checker: bool) -> Rgba {
    let (w, h) = (8u32, 8u32);
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let d = if checker && ((x / 2 + y / 2) % 2 == 0) { 0.55 } else { 1.0 };
            rgba.extend_from_slice(&[(rgb[0] as f32 * d) as u8, (rgb[1] as f32 * d) as u8, (rgb[2] as f32 * d) as u8, 255]);
        }
    }
    Rgba { name: name.to_string(), w, h, rgba }
}

/// Procedural box car with 4 wheels (body paint + glass cabin + black wheels with a checker so the
/// spin is visible). Shape GUESSED; exists only to prove the plumbing.
pub fn stub_model(name: &str) -> anyhow::Result<Sr2CarModel> {
    let &(_, len, wid, hgt, r, rgb) = STUBS.iter().find(|s| s.0 == name).unwrap_or(&STUBS[0]);
    let mut body = Geometry::default();
    let (hl, hw) = (len * 0.5, wid * 0.5);
    let floor = r * 0.6;
    push_box(&mut body, Vec3::new(-hw, floor, -hl), Vec3::new(hw, r * 2.2, hl), 0);
    push_box(&mut body, Vec3::new(-hw * 0.9, r * 2.2, -hl * 0.45), Vec3::new(hw * 0.9, hgt, hl * 0.25), 1);
    let tb = format!("sr2stub_body_{name}");
    let tw = format!("sr2stub_wheel_{name}");
    let mats = vec![
        Sr2CarMat { diffuse: Some(tb.clone()), paint: true, ..Default::default() },
        Sr2CarMat { glass: true, ..Default::default() },
        Sr2CarMat { diffuse: Some(tw.clone()), ..Default::default() },
    ];
    let wz = hl - r * 2.6;
    let wx = hw - 0.12;
    let wheels = [(wx, wz, true), (-wx, wz, true), (wx, -wz, false), (-wx, -wz, false)]
        .iter()
        .map(|&(x, z, steered)| Sr2Wheel { center: Vec3::new(x, r, z), radius: r, width: 0.22, steered, geometry: wheel_geo(r, 0.22, 2) })
        .collect();
    Ok(Sr2CarModel {
        name: name.to_string(),
        body,
        mats,
        wheels,
        seats: vec![("driver".into(), Vec3::new(0.37, r * 2.0, -0.2))],
        textures: vec![solid(&tb, rgb, false), solid(&tw, [40, 40, 40], true)],
        mass: None,
        hinged: Vec::new(),
        mat_tints: Vec::new(), // sr2cars43
    })
}

// ---------------------------------------------------------------------------------------------
// sr2cars44: HIJACK MOVING TRAFFIC CARS (any type, SR1 or SR2). F on foot next to a moving traffic car
// (within drive::ENTER_RADIUS of its body, and no Drive-owned car nearer) moves it from the traffic
// director into Drive (Drive::adopt_moving44 = park() + the traffic sim state + paint), then the normal
// veh27 animated enter runs on it (handbrake on -> it slows while the player climbs in; GUESSED vs retail
// which stops the car / pulls the driver - Codex cx5_sr2cars44_sr2_jack44 asked).
// STILWATER_HIJACK44: DEFAULT ON since s47 (drivers47), =0 off.
// QA: STILWATER_HIJACK44_QA=<secs> - after <secs> the player is put beside the nearest moving traffic car's
// driver door (within 80 m) and F is pressed (once; STILWATER_HIJACK44_QA_EVERY=<s> repeats after exit).

/// polish56: the player's car-jack pull clip is running (diag).
pub(crate) fn jacking56() -> bool {
    HIJACK44.lock().map(|g| g.as_ref().is_some_and(|h| h.jack45.is_some())).unwrap_or(false)
}

/// sr2cars44: stock rim colour (LINEAR, GUESSED light metallic grey).
const RIM_SILVER44: [f32; 3] = [0.62, 0.63, 0.66];

pub fn hijack44_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_HIJACK44").is_ok_and(|v| v.trim() == "0") || std::env::var("STILWATER_HIJACK44_QA").is_ok()) // drivers47: DEFAULT ON (qa47 GREEN 12:53Z); =0 = off
}

fn env_f32_44(name: &str) -> Option<f32> { std::env::var(name).ok().and_then(|v| v.trim().parse().ok()) }

static HIJACK44: std::sync::Mutex<Option<Hijack44>> = std::sync::Mutex::new(None);

/// sr2cars44: app.rs hook, once per gameplay frame right before Drive::frame.
pub(crate) fn hijack_frame44(dt: f32, traffic: &mut crate::traffic::TrafficRuntime, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) {
    carcam53_qa(dt, traffic, player, camera); // cars53 QA
    troof55_qa(dt, traffic, player, camera); // veh55 QA
    if !hijack44_on() { return; }
    let mut g = HIJACK44.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(Hijack44::default).frame(dt, traffic, drive, player, camera);
}

#[derive(Default)]
pub struct Hijack44 {
    t: f32,
    qa_next: Option<f32>,
    /// (traffic id, resource, speed m/s) of the last hijack (log / QA).
    pub last: Option<(u32, String, f32)>,
    pub count: u32,
    /// QA: fixed camera (pos, look-at) while the enter sequence runs, seconds left.
    qa_cam: Option<(Vec3, Vec3, f32)>,
    /// The hijacked car brakes to a stop (straight line, HIJACK_DECEL44) while the player climbs in.
    braking: Option<sr_physics::VehicleId>,
    /// sr2cars45: (traffic id, Drive vehicle, seconds left) - the hijacked car's transform is fed to
    /// sr2_drivers44.exit_car every frame so the old driver's exit follows the real car.
    exit_track45: Option<(u32, sr_physics::VehicleId, f32)>,
    /// sr2cars45: the player's car-jack pull clip running (AUTO_EntrL_Extct_Pull).
    jack45: Option<Jack45>,
}

/// sr2cars45: player side of the retail car-jack ('Enter Left Extract Pull', anim_auto.xtbl).
/// VERIFIED (test sr2cars45_jack_probe): AUTO_EntrL_Extct_Pull 2.033 s standing, root motion
/// (-0.21,0,0.91) yaw +30 deg, ends in the AUTO_EntrL_opn start pose (= start of EntrL_<size>), so
/// the clip is anchored with its END at the EntrL_<size> start frame (seat * (T(rm) R(rq))^-1 of
/// that clip). Root motion applied linearly in time (GUESSED, as sr2_carride). Door opens over
/// 10..45% of the clip (GUESSED, no door markers decoded). Then the normal veh_enter get-in.
struct Jack45 {
    vid: sr_physics::VehicleId,
    t: f32,
    clip: usize,
    seat: Vec3,
    /// start frame, SR2 seat-local space (mirrored to engine with mirror_root_x)
    p0: glam::Mat4,
    /// this frame's body model matrix (world) + clip time, for player_pose45
    model: glam::Mat4,
    /// polish57: smoothed ground-fitted model Y (JACKHOP56)
    fit_y: Option<f32>,
}

/// polish57: STILWATER_JACKHOP56 (default ON, =0 old) - the jack pull body is ground-fitted: the SR2 pull path is
/// anchored at the SR2 seat, so the SR1 body's feet sat 0.19-0.26 m under the street (cars) or +0.33 m above it
/// (trucks) and the get-in after the pull started with a 0.145 m one-frame hop. Model Y follows the static ground
/// under the body (snap on the first frame, then a 15/s low-pass so a curb is a short step, not a pop).
pub(crate) fn jackhop56() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_JACKHOP56").is_ok_and(|v| v.trim() == "0"))
}
fn jack_fit57(physics: &sr_physics::PhysicsWorld, model: &mut glam::Mat4, fit: &mut Option<f32>, dt: f32) {
    if !jackhop56() { return; }
    let p = model.w_axis.truncate();
    let Some(h) = physics.raycast_static(p + Vec3::Y * 1.2, Vec3::NEG_Y, 3.5) else { return };
    let y = match *fit { Some(f) => f + (h.point.y - f) * (1.0 - (-15.0 * dt).exp()), None => h.point.y };
    *fit = Some(y);
    model.w_axis.y = y;
}

/// sr2cars45: STILWATER_JACK45=0 = old hijack enter (no pull clip). Only with hijack44_on().
pub fn jack45_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_JACK45").is_ok_and(|v| v.trim() == "0"))
}

struct JackClip45 { anim: sr_anim::Anim, rm: Vec3, rq: glam::Quat, dur: f32 }
struct JackLib45 {
    rig2: sr_anim::Rig,
    /// AUTO_EntrL_Extct_Pull, _Hi, _Trck
    pull: Vec<JackClip45>,
    /// AUTO_EntrL_Low, _Med, _Hi, _Trck header root motion (anchor of the pull end)
    entr: Vec<(Vec3, glam::Quat)>,
}

static JACKLIB45: std::sync::OnceLock<Option<JackLib45>> = std::sync::OnceLock::new();

/// Background load (first call starts it); None until loaded or when the install is missing.
fn jack_lib45() -> Option<&'static JackLib45> {
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let _ = std::thread::Builder::new().name("sr2cars45-jack".into()).spawn(|| {
            let t0 = std::time::Instant::now();
            let lib = (|| {
                let rig2 = crate::sr2_peds::load_rig2()?;
                let dir = sr_formats::sr2_vpp::find_sr2_install()?;
                let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
                let load = |n: &str| -> Option<JackClip45> {
                    let e = vpp.find(&format!("{n}.anim_pc"))?;
                    let a = sr_anim::sr2_anim::Sr2Anim::parse(&vpp.read(e).ok()?).ok()?;
                    let (anim, _) = a.to_sr1(&rig2, &rig2);
                    let dur = anim.duration().max(0.05);
                    Some(JackClip45 { anim, rm: a.root_motion_translation, rq: a.root_motion_rotation, dur })
                };
                let pull: Vec<JackClip45> = ["AUTO_EntrL_Extct_Pull", "AUTO_EntrL_Extct_Pull_Hi", "AUTO_EntrL_Extct_Pull_Trck"].iter().map(|n| load(n)).collect::<Option<_>>()?;
                let entr: Vec<(Vec3, glam::Quat)> = ["AUTO_EntrL_Low", "AUTO_EntrL_Med", "AUTO_EntrL_Hi", "AUTO_EntrL_Trck"].iter().map(|n| load(n).map(|c| (c.rm, c.rq))).collect::<Option<_>>()?;
                Some(JackLib45 { rig2, pull, entr })
            })();
            log::info!("sr2cars45: jack clips {} in {:.2} s", if lib.is_some() { "loaded" } else { "NOT loaded" }, t0.elapsed().as_secs_f32());
            let _ = JACKLIB45.set(lib);
        });
    });
    JACKLIB45.get().and_then(|o| o.as_ref())
}

/// sr2cars45: app.rs hook after the other pose overrides - the player body plays the pull clip.
pub(crate) fn player_pose45(entities: &mut crate::entities::Entities) {
    if !hijack44_on() { return; }
    let g = HIJACK44.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(j), Some(lib)) = (g.as_ref().and_then(|h| h.jack45.as_ref()), JACKLIB45.get().and_then(|o| o.as_ref())) else { return };
    let Some(body) = entities.player_body() else { return };
    let c = &lib.pull[j.clip];
    let local = c.anim.sample_local_trs(&lib.rig2, j.t.min(c.dur));
    let (r1, r2) = (&body.ch.rig, &lib.rig2);
    // bike45 retarget: SR2 local rotation + offset delta onto the SR1 bone of the same name.
    let l1: Vec<(glam::Quat, Vec3)> = r1.bones.iter().map(|b1| match r2.bones.iter().position(|b2| b2.name_hash == b1.name_hash) {
        Some(i) if i < local.len() => (local[i].0, b1.local_offset + (local[i].1 - r2.bones[i].local_offset)),
        _ => (glam::Quat::IDENTITY, b1.local_offset),
    }).collect();
    let gl = sr_anim::sr2_pose::global_from_local(r1, &l1);
    entities.override_player_pose(&gl, j.model);
}

/// sr2cars44: deceleration of a hijacked car while the player gets in (m/s^2, GUESSED ~1 g, retail
/// stops the car for the jack - Codex sr2_jack44 asked). The NPC driver gets out at the stop point.
const HIJACK_DECEL44: f32 = 9.0;

impl Hijack44 {
    /// Once per frame before Drive::frame (consumes nothing: Drive::update still handles the F toggle).
    pub(crate) fn frame(&mut self, dt: f32, traffic: &mut crate::traffic::TrafficRuntime, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) {
        if !hijack44_on() || !player.active { return; }
        self.t += dt;
        if jack45_on() { let _ = jack_lib45(); } // sr2cars45: start the background clip load early
        if let Some(id) = self.braking {
            let busy = (drive.in_sequence() && !drive.driving()) || self.jack45.is_some(); // sr2cars45: + jack pull
            match player.physics_mut().vehicle_mut(id) {
                Some(v) if busy => {
                    let h = Vec3::new(v.sim.velocity.x, 0.0, v.sim.velocity.z);
                    let sp = h.length();
                    let ns = (sp - HIJACK_DECEL44 * dt).max(0.0);
                    if sp > 1e-4 { v.sim.velocity = h * (ns / sp) + Vec3::Y * v.sim.velocity.y; }
                    v.sim.angular_velocity *= (1.0 - 6.0 * dt).max(0.0);
                }
                _ => self.braking = None,
            }
        }
        // sr2cars45: exit follows the real (braking / driven) car while the old driver climbs out.
        if let Some((tid, vid, left)) = self.exit_track45.as_mut() {
            *left -= dt;
            match player.physics().vehicle(*vid) {
                Some(v) if *left > 0.0 => { let m = glam::Mat4::from_rotation_translation(v.sim.rotation, v.sim.position); traffic.sr2_drivers44.exit_car(*tid, m); traffic.drivers.exit_car136(*tid, m); } // car136 EXIT136: + SR1 victim
                _ => self.exit_track45 = None,
            }
        }
        if let Some((pos, at, left)) = self.qa_cam.as_mut() {
            *left -= dt;
            let d = (*at - *pos).normalize_or_zero();
            camera.pos = *pos;
            camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
            camera.pitch_deg = d.y.asin().to_degrees();
            if *left <= 0.0 { self.qa_cam = None; drive.set_cam_locked(false); }
        }
        // sr2cars45: the jack pull clip (player frozen at the door, F swallowed), then the normal get-in.
        if let Some(j) = self.jack45.as_mut() {
            drive.cancel_toggle45();
            j.t += dt;
            let lib = jack_lib45();
            match (player.physics().vehicle(j.vid).map(|v| glam::Mat4::from_rotation_translation(v.sim.rotation, v.sim.position)), lib) {
                (Some(car_w), Some(lib)) => {
                    let c = &lib.pull[j.clip];
                    let u = (j.t / c.dur).clamp(0.0, 1.0);
                    let f = j.p0 * glam::Mat4::from_rotation_translation(glam::Quat::IDENTITY.slerp(c.rq, u), c.rm * u);
                    j.model = car_w * glam::Mat4::from_translation(j.seat) * sr_anim::sr2_carride::Sr2CarRider::mirror_root_x(f);
                    jack_fit57(player.physics(), &mut j.model, &mut j.fit_y, dt); // polish57 JACKHOP56
                    let door = ((u - 0.10) / 0.35).clamp(0.0, 1.0);
                    drive.set_door45(j.vid, 0, door * door * (3.0 - 2.0 * door));
                    // veh55: the jacker plays the retail SR1 pull-out clip gml1_dr_plout_a over the pull (was a frozen
                    // first frame of the enter clip sliding along the SR2 pull path). STILWATER_ENTER55=0 = old.
                    let plout = crate::veh_enter::enter55_on().then(|| crate::movement::clip_info().and_then(|i| i.clips.iter().find(|c| c.0 == "gml1_dr_plout_a").map(|c| c.1))).flatten();
                    let anim = match plout {
                        Some(len) => stilwater_move::Animation { name: "gml1_dr_plout_a".to_string(), time: u * len, duration: len, looping: false, blend: 0.0 },
                        None => stilwater_move::Animation { name: crate::movement::CAR_ENTER_CLIPS[0].to_string(), time: 0.0, duration: 1.0, looping: false, blend: 0.0 },
                    };
                    player.set_vehicle_body(Some((anim, j.model)));
                    drive.orbit_jack53(player.physics(), j.model.w_axis.truncate(), dt, camera); // cars53: free-look orbit during the pull
                    if j.t >= c.dur {
                        let feet = j.model.w_axis.truncate();
                        let fw = j.model.z_axis.truncate();
                        player.set_vehicle_body(None);
                        player.set_in_vehicle(false);
                        // veh55: player facing is 0 = -Z (the body's +Z = model forward): was 180 deg off -> the player
                        // spun 140-190 deg on the spot before getting in. STILWATER_ENTER55=0 = old.
                        player.place(feet, fw.x.atan2(fw.z) - if crate::veh_enter::enter55_on() { std::f32::consts::PI } else { 0.0 });
                        log::info!("sr2cars45: jack pull done ({:.2} s) - player at {feet:?}, get in", j.t);
                        self.jack45 = None;
                        drive.request_toggle();
                    }
                }
                _ => {
                    player.set_vehicle_body(None);
                    player.set_in_vehicle(false);
                    log::warn!("sr2cars45: jack aborted (car gone / clips missing)");
                    self.jack45 = None;
                }
            }
            return;
        }
        if self.qa_next.is_none() { self.qa_next = env_f32_44("STILWATER_HIJACK44_QA"); }
        if let Some(at) = self.qa_next && self.t >= at && !drive.driving() && !drive.in_sequence() {
            self.qa_next = env_f32_44("STILWATER_HIJACK44_QA_EVERY").map(|e| self.t + e).or(Some(f32::INFINITY));
            if self.qa_place(traffic, player) { drive.request_toggle(); } else { self.qa_next = Some(self.t + 1.0); } // retry each 1 s
        }
        if !drive.enter_pending44() { return; }
        let p = player.position();
        let r = crate::drive::ENTER_RADIUS;
        if drive.car_near44(player.physics(), p, r) { return; }
        let Some((name, car, params, sim, paint, tid)) = traffic.take_car44(p, r) else { return };
        let speed = sim.velocity.length();
        // stop point: straight-line braking at HIJACK_DECEL44 from the current speed (s = v^2 / 2a).
        let hv = Vec3::new(sim.velocity.x, 0.0, sim.velocity.z);
        let stop = sim.position + hv.normalize_or_zero() * (hv.length_squared() / (2.0 * HIJACK_DECEL44));
        let car_m = glam::Mat4::from_rotation_translation(sim.rotation, stop);
        // sr2anim44 API: the SR2 NPC driver gets out on the driver side (car frame at the hijack moment).
        // sr2cars45: with the player pull clip the victim plays the paired retail AUTO_ExtL_Extctd_Pull
        // (sr2anim45 eject_pull45, same frame); else the plain exit.
        let will_jack = jack45_on() && jack_lib45().is_some() && crate::sr2_drivers::seat_of(&car).is_some();
        let ejected = if will_jack { traffic.sr2_drivers44.eject_pull45(tid, car_m, &car) } else { traffic.sr2_drivers44.eject(tid, car_m, &car) };
        // car136 EXIT136 (#161): an SR1-body driver (traffic_drivers, no SR2 rider) is pulled out with the retail gml1_dr_pdout_a (was: vanished)
        let ejected = ejected || traffic.drivers.eject136(tid, car_m, &car, true);
        if std::env::var("STILWATER_HIJACK44_QA").is_ok() {
            // QA camera: 7 m off the driver side, a little ahead, looking at the door (veh27_live style).
            let pos = car_m.transform_point3(Vec3::new(7.0, 1.8, 3.0));
            self.qa_cam = Some((pos, car_m.transform_point3(Vec3::new(0.8, 0.9, 0.0)), 5.0));
            drive.set_cam_locked(true);
        }
        let physics = player.physics_mut();
        physics.set_obstacles(&[]); // the traffic car's collider box would overlap its own new body this frame
        match drive.adopt_moving44(physics, &name, &car, &params, sim, paint) {
            Some(id) => {
                self.count += 1;
                self.braking = Some(id);
                if ejected { self.exit_track45 = Some((tid, id, 6.0)); } // sr2cars45 (exit clips <= 1.2 s; exit_car is a no-op once out)
                if ejected && will_jack && let Some(lib) = jack_lib45() && let Some((seat, h)) = crate::sr2_drivers::seat_of(&car) {
                    // sr2cars45: pull clip by size; its END = the EntrL_<size> start frame (seat * (T R)^-1).
                    let size = if name.contains("truck") || name.contains("pickup") { 3 } else { match sr_anim::sr2_carride::Sr2CarSize::for_seat_height(h) { sr_anim::sr2_carride::Sr2CarSize::Low => 0, sr_anim::sr2_carride::Sr2CarSize::Hi => 2, _ => 1 } };
                    let clip = match size { 3 => 2, 2 => 1, _ => 0 };
                    let (erm, erq) = lib.entr[size];
                    let e0 = glam::Mat4::from_rotation_translation(erq, erm).inverse();
                    let c = &lib.pull[clip];
                    let p0 = e0 * glam::Mat4::from_rotation_translation(c.rq, c.rm).inverse();
                    let mut model = car_m * glam::Mat4::from_translation(seat) * sr_anim::sr2_carride::Sr2CarRider::mirror_root_x(p0);
                    let mut fit_y = None;
                    jack_fit57(player.physics(), &mut model, &mut fit_y, 0.0); // polish57 JACKHOP56
                    drive.cancel_toggle45();
                    player.set_in_vehicle(true);
                    player.set_vehicle_body(Some((stilwater_move::Animation { name: crate::movement::CAR_ENTER_CLIPS[0].to_string(), time: 0.0, duration: 1.0, looping: false, blend: 0.0 }, model)));
                    log::info!("sr2cars45: JACK pull clip {clip} (size {size}, seat h {h:.2}, {:.2} s) starts at {:?}", c.dur, model.w_axis.truncate());
                    self.jack45 = Some(Jack45 { vid: id, t: 0.0, clip, seat, p0, model, fit_y });
                }
                log::info!("sr2cars44 hijack: traffic car {tid} {name} at {speed:.1} m/s -> Drive vehicle {id:?} (paint {paint:?}) sr2 driver out {ejected}");
                self.last = Some((tid, name, speed));
            }
            None => log::warn!("sr2cars44 hijack: traffic car {tid} {name} taken but Drive refused it"),
        }
    }

    /// QA: stand the player beside the driver door (+X) of the nearest moving traffic car.
    fn qa_place(&self, traffic: &crate::traffic::TrafficRuntime, player: &mut crate::player::Player) -> bool {
        let p = player.position();
        let best = traffic.director.cars.iter()
            .filter(|c| !c.kinematic && !c.is_wreck() && c.sim.forward_speed() > 3.0 && c.sim.position.distance(p) < 80.0)
            .filter(|c| match std::env::var("STILWATER_HIJACK53_QA_GAME").as_deref() { Ok("sr1") => !is_sr2(&c.resource), Ok("sr2") => is_sr2(&c.resource), _ => true }) // cars53 QA: SR1 / SR2 car only
            .min_by(|a, b| a.sim.position.distance(p).total_cmp(&b.sim.position.distance(p)));
        let Some(c) = best else { log::info!("sr2cars44 QA: no moving traffic car within 80 m"); return false };
        let hx = (c.model.bbox_max.x - c.model.bbox_min.x) * 0.5;
        let side = c.sim.position + c.sim.rotation * Vec3::new(hx + 0.6, 0.0, 0.3);
        let feet = player.physics().raycast_static(side + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0).map_or(side, |g| g.point + Vec3::Y * 0.05);
        let f = c.sim.rotation * Vec3::NEG_X; // face the door
        log::info!("sr2cars44 QA: player put beside traffic car {} {} ({:.1} m/s) at {feet:?}", c.id, c.resource, c.sim.forward_speed());
        player.place(feet, f.x.atan2(f.z));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sr2cars41_stub_car() {
        for (n, ..) in STUBS {
            let m = stub_model(n).unwrap();
            let (car, tex) = build_car(&format!("{PREFIX}{n}"), m);
            assert_eq!(car.wheels.len(), 4);
            assert_eq!(car.wheels.iter().filter(|w| w.steered).count(), 2);
            assert_eq!(car.wheels[0].axle, 0);
            assert!(car.wheels[0].position.z > 0.0, "front axle first");
            assert!(car.locator("driver").is_some());
            assert_eq!(tex.len(), 2);
            assert!(car.diffuse_texture(0).is_some());
            let cb = sr_physics::ChassisBox::from_car(&car);
            let size = car.bbox_max - car.bbox_min;
            eprintln!("sr2cars41 {n}: bbox {:?}..{:?} size {size:?} chassis c {:?} half {:?} wheels {:?}", car.bbox_min, car.bbox_max, cb.center, cb.half, car.wheels.iter().map(|w| (w.position, w.radius, w.steered)).collect::<Vec<_>>());
            assert!(size.z > 3.5 && size.z < 6.0 && size.x > 1.5 && size.x < 2.3);
            assert!(cb.half.x > 0.5 && cb.half.z > 1.5);
            for w in &car.wheels {
                let bc = car.parts[w.part].geometry.positions.iter().fold(Vec3::ZERO, |a, p| a + Vec3::from(*p)) / car.parts[w.part].geometry.positions.len() as f32;
                assert!(bc.length() < 0.05, "wheel geometry centred on the wheel point");
            }
        }
    }

    /// sr2cars45: which retail car-jack clips exist (anims.vpp_pc names with Extct / AUTO_, plus the
    /// anim_auto.xtbl lines that mention Extct). Writes _engine_scratch/s45/sr2/scene12/jack45.txt.
    #[test]
    fn sr2cars45_jack_clips() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { eprintln!("sr2cars45: no SR2 install - skipped"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s45/sr2/scene12");
        let _ = std::fs::create_dir_all(&out);
        let mut o = String::new();
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        o += &format!("# anims.vpp_pc {} entries\n", vpp.entries.len());
        for e in &vpp.entries {
            let l = e.name.to_ascii_lowercase();
            if l.starts_with("auto_") || l.contains("extct") || l.contains("jack") { o += &format!("{} {}\n", e.name, e.size); }
        }
        let common = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).unwrap();
        for e in common.entries.iter().filter(|e| e.name.to_ascii_lowercase().starts_with("anim_auto") || e.name.to_ascii_lowercase().starts_with("anim_")) {
            o += &format!("# common {} {}\n", e.name, e.size);
            if !e.name.to_ascii_lowercase().starts_with("anim_auto") { continue; }
            let t = String::from_utf8_lossy(&common.read(e).unwrap()).to_string();
            let lines: Vec<&str> = t.lines().collect();
            for (i, ln) in lines.iter().enumerate() {
                let l = ln.to_ascii_lowercase();
                if l.contains("extct") || l.contains("extract") || l.contains("jack") {
                    let lo = i.saturating_sub(3);
                    for k in lo..(i + 2).min(lines.len()) { o += &format!("{}: {}\n", k, lines[k].trim()); }
                    o += "--\n";
                }
            }
            let _ = std::fs::write(out.join(format!("{}.txt", e.name)), &t);
        }
        std::fs::write(out.join("jack45.txt"), &o).unwrap();
        eprintln!("sr2cars45: wrote jack45.txt ({} bytes)", o.len());
    }

    /// sr2cars45: jack clip timing / root path probe (SR2 rig space) + anim_actions.xtbl copy.
    #[test]
    fn sr2cars45_jack_probe() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { eprintln!("sr2cars45: no SR2 install - skipped"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s45/sr2/scene12");
        let _ = std::fs::create_dir_all(&out);
        let common = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).unwrap();
        if let Some(e) = common.find("anim_actions.xtbl") { let _ = std::fs::write(out.join("anim_actions.xtbl.txt"), common.read(e).unwrap()); }
        let rig = crate::sr2_peds::load_rig2().expect("rig2");
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let bones = ["pelvis", "head", "Bip01 Pelvis", "Bip01 Head", "Bip01 L Hand", "Bip01 R Hand"];
        let idx: Vec<(&str, usize)> = bones.iter().filter_map(|b| rig.find(b).map(|i| (*b, i))).collect();
        let mut o = format!("# rig2 {} bones; probe bones {idx:?}; first bones {:?}\n", rig.bones.len(), rig.bones.iter().take(4).map(|b| &b.name).collect::<Vec<_>>());
        for n in ["AUTO_EntrL_Extct_Pull", "AUTO_EntrL_Extct_Pull_Hi", "AUTO_EntrL_Extct_Pull_Trck", "AUTO_ExtL_Extctd_Pull", "AUTO_ExtL_Extctd_Pull_Trck", "AUTO_EntrL_opn", "AUTO_EntrL_Med", "AUTO_ExtL_Med", "AUTO_Drv"] {
            let Some(e) = vpp.find(&format!("{n}.anim_pc")) else { o += &format!("{n}: MISSING\n"); continue };
            let a = sr_anim::sr2_anim::Sr2Anim::parse(&vpp.read(e).unwrap()).unwrap();
            let (c, mapped) = a.to_sr1(&rig, &rig);
            let d = c.duration();
            o += &format!("{n}: ticks {} dur {d:.3} (sr2 {:.3}) mapped {mapped} rm {:?} rot {:?}\n", a.ticks, a.duration(), a.root_motion_translation, a.root_motion_rotation);
            for k in 0..=8 {
                let t = d * k as f32 / 8.0;
                let g = c.sample(&rig, t);
                let mut line = format!("  t {t:.2}: b0 {:.2?}", g[0].w_axis.truncate());
                for (bn, i) in &idx { line += &format!(" {bn} {:.2?}", g[*i].w_axis.truncate()); }
                o += &line; o += "\n";
            }
        }
        std::fs::write(out.join("jackprobe45.txt"), &o).unwrap();
        eprintln!("{o}");
    }

    /// sr2cars42: real SR2 bodies -> Car for every ambient car + taxi; dumps engine-space OBJ
    /// (body + wheel discs) into _engine_scratch/s42/sr2/scene12 to look at. Skips without install.
    #[test]
    fn sr2cars42_real_cars() {
        if sr2_tables().is_none() { eprintln!("sr2cars42: no SR2 install - skipped"); return; }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s42/sr2/scene12");
        let _ = std::fs::create_dir_all(&dir);
        let mut names = vec!["car_4dr_taxi01".to_string(), "car_4dr_std01".into(), "truck_2dr_pickup01".into()];
        names.extend(sr2_tables().unwrap().ambient_cars(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, false).into_iter().map(|a| a.name));
        let (mut ok, mut bad) = (0, Vec::new());
        for n in &names {
            match real_model(n) {
                Ok(m) => {
                    let (car, _) = build_car(&format!("{PREFIX}{n}"), m);
                    let size = car.bbox_max - car.bbox_min;
                    eprintln!("sr2cars42 {n}: doors {} hinged {} size {size:.2?} wheels {:?} mats {} driver {:?}", car.doors.len(), car.parts.iter().filter(|p| p.hinge.is_some()).count(), car.wheels.iter().map(|w| (w.position, w.radius, w.steered)).collect::<Vec<_>>(), car.materials.len(), car.locator("driver").map(|l| l.position));
                    if size.x > 2.4 || size.y > 2.5 {
                        if let Ok(v) = sr_formats::sr2_vehicle::load_sr2_vehicle(n) {
                            let keep = sr2_part_keep(&v);
                            for p in v.parts.iter().filter(|p| p.block.is_some()) {
                                if let Some((lo, hi)) = v.assemble(0, &|x: &str| x == p.name).bbox() {
                                    if hi[1] > 1.2 || lo[0] < -1.2 || hi[0] > 1.2 { eprintln!("   big part {} flags {:#x} kind {} keep {} {lo:?}..{hi:?}", p.name, p.flags, p.kind, keep.contains(&p.name)); }
                                }
                            }
                            if let Some((lo, hi)) = v.assemble(0, &|x: &str| x == "Body").bbox() { eprintln!("   Body {lo:?}..{hi:?}"); }
                        }
                    }
                    assert!(car.wheels.len() >= 2 && size.z > 2.0 && size.z < 20.0, "{n}");
                    if ok < 6 {
                        let mut o = String::new();
                        let mut g = car.body.clone();
                        for p in &car.parts { let mut w = p.geometry.clone(); for q in &mut w.positions { *q = (Vec3::from(*q) + Vec3::from(p.local.translation)).into(); } g.append(&w); }
                        for q in &g.positions { o += &format!("v {} {} {}\n", q[0], q[1], q[2]); }
                        for t in g.indices.chunks_exact(3) { o += &format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1); }
                        let _ = std::fs::write(dir.join(format!("{n}.obj")), o);
                    }
                    ok += 1;
                }
                Err(e) => {
                    if let Ok(v) = sr_formats::sr2_vehicle::load_sr2_vehicle(n) {
                        eprintln!("sr2cars42 {n} wheels {:?} parts {:?}", v.wheels.iter().map(|w| &w.name).collect::<Vec<_>>(), v.parts.iter().filter(|p| p.block.is_none()).map(|p| (&p.name, p.kind)).collect::<Vec<_>>());
                    }
                    bad.push(format!("{n}: {e}"))
                }
            }
        }
        eprintln!("sr2cars42: {ok}/{} real cars ok; failed {bad:?}", names.len());
        assert!(ok * 10 >= names.len() * 9);
    }

    /// car73: police01 (gate car) research dump (#[ignore]): VB layout (uv sets), materials (family, slots, consts,
    /// livery name), per-material uv0/uv1/uv2 ranges, livery71 -> _engine_scratch/s73/car73/<car>.txt. // car73
    #[test]
    #[ignore]
    fn car73_dump() {
        use sr_formats::sr2_material::{Sr2TexSlot, parse_car_pc_materials};
        let cars = std::env::var("CAR73_CARS").unwrap_or_else(|_| "car_4dr_police01".into());
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s73/car73");
        let _ = std::fs::create_dir_all(&out);
        for name in cars.split(',') {
            let mut t = String::new();
            let Some(cpu) = crate::sr2_assets::mesh_file(&format!("{name}.car_pc")) else { eprintln!("car73 {name} missing"); continue };
            t += &sr_formats::sr2_vehicle::debug_layout(&cpu).lines().filter(|l| l.starts_with('M') || l.starts_with("models")).collect::<Vec<_>>().join("\n");
            t += "\n";
            let liv = livery71(name);
            t += &format!("LIVERY colors {:?}\nLIVERY decals {:?}\n", liv.as_ref().map(|l| &l.colors), liv.as_ref().map(|l| &l.decals));
            let cm = parse_car_pc_materials(&cpu).unwrap();
            for (k, m) in cm.block.materials.iter().enumerate() {
                let sl: Vec<String> = m.slots.iter().map(|x| match x { Some(Sr2TexSlot::Index(i)) => cm.textures.get(*i as usize).cloned().unwrap_or_default(), _ => "-".into() }).collect();
                let ln = liv.as_ref().and_then(|l| l.names.get(&m.name_crc).cloned()).unwrap_or_default();
                t += &format!("MAT #{k} '{ln}' crc {:08x} {} slots {sl:?}\n   a {:?}\n   b {:?}\n", m.name_crc, crate::sr2_assets::family(m.shader), m.consts_a, m.consts_b);
            }
            let v = sr_formats::sr2_vehicle::load_sr2_vehicle(name).unwrap();
            for p in &v.parts { t += &format!("PART {} kind {} block {:?}\n", p.name, p.kind, p.block.is_some()); }
            for lodi in 0..3 {
                let lod = v.assemble(lodi, &|_| true);
                t += &format!("LOD {lodi}: {} verts {} tris\n", lod.vertices.len(), lod.indices.len() / 3);
                if lodi > 0 { continue; }
                let mut seen: Vec<u16> = Vec::new();
                for sm in &lod.submeshes {
                    if seen.contains(&sm.material) { continue; }
                    seen.push(sm.material);
                    let mut r = [[f32::MAX, f32::MIN, f32::MAX, f32::MIN]; 3];
                    let mut n = 0;
                    for s2 in lod.submeshes.iter().filter(|x| x.material == sm.material) {
                        for &i in &lod.indices[s2.first_index as usize..(s2.first_index + s2.index_count) as usize] {
                            let vx = &lod.vertices[i as usize];
                            n += 1;
                            for (j, u) in [vx.uv, vx.uv1, vx.uv2].iter().enumerate() { r[j] = [r[j][0].min(u[0]), r[j][1].max(u[0]), r[j][2].min(u[1]), r[j][3].max(u[1])]; }
                        }
                    }
                    t += &format!("UV mat {} idx {n} uv0 {:.3?} uv1 {:.3?} uv2 {:.3?}\n", sm.material, r[0], r[1], r[2]);
                }
            }
            std::fs::write(out.join(format!("{name}.txt")), &t).unwrap();
            eprintln!("car73 {name}: {} lines", t.lines().count());
        }
    }
}
