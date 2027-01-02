// SPDX-License-Identifier: Apache-2.0
//! bike42: SR2 motorbikes the player can ride (default ON since bike44; STILWATER_BIKE42=0 = off).
//!
//! - Physics: `sr_vehicle::bike::BikeSim` (arcade lean model, retail `bike_*_veh.xtbl` values via
//!   `sr_formats::sr2_tables`, loaded once on a thread).
//! - Body: a stub two-wheel model (frame, tank, seat, bars, wheels) until sr2veh42 parses `bike_*`
//!   car_pc meshes; then the real mesh through sr2cars42's path (NEXT).
//! - Rider: stub pose = the retail seated car clip `gml1_dr_dr` placed on the seat and leaned with
//!   the bike, until sr2rig42 posts `rider_pose(state, lean, speed)` (SR2 clip sets anim_moto_*).
//! - Keys: F near a bike (2.5 m) gets on / off (before the car toggle), W/S throttle/brake+reverse,
//!   A/D steer, Space brake.
//! - Demo: on first spawn, the 9 SR2 bikes are parked in a row 4 m in front of the player.
//! - QA: STILWATER_BIKE42_AUTO=1 mounts the nearest bike after 2 s and weaves (throttle 0.8, steer
//!   sin). STILWATER_BIKE42_AUTO=fall = ride 4 s then jump off at speed (bike falls over).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, channel};

use glam::{Mat4, Vec3};
use sr_physics::PhysicsWorld;
use sr_render::{EntityDraw, EntityInstance, FlyCamera, GpuModel, ModelVertex, Renderer};
use sr_vehicle::bike::{BikeControls, BikeEvent, BikeParams, BikeSim, BikeState};
use sr_vehicle::sim::{Ground, RayHit};
use winit::keyboard::KeyCode;

use crate::player::Player;
use sr_anim::sr2_rider::{Sr2BikeFamily, Sr2Rider, Sr2RiderClips, Sr2RiderState};

/// SR2 rider: rig, clip sets of the 4 families, stub mannequin body (bones as boxes; sr2peds42's
/// stub_body) - loaded on a thread. STILWATER_BIKE42_RIDER=0 = old seated SR1 car clip.
struct RiderAssets {
    rig: sr_anim::Rig,
    sets: HashMap<Sr2BikeFamily, Sr2RiderClips>,
    /// bike45: the same sets with MountL/R replaced by the retail hijack pull CRSR_EntrL/R_Extct_Pull
    /// ('Enter Left/Right Extract Pull', anim_moto_cruiser, inherited by every bike set - codex s25-sr2_bikejack44).
    pull_sets: HashMap<Sr2BikeFamily, Sr2RiderClips>,
    /// bike124 (#115): the sets with MountL/R replaced by the retail pick-up clips CRSR_EntrL/R_Pkup_Near / _Far
    /// ('Enter Left/Right PickUp Near/Far', anim_moto_cruiser, inherited by every bike set) - key (family, near).
    pk124: HashMap<(Sr2BikeFamily, bool), Sr2RiderClips>,
    body: crate::sr2_peds::CpuBody,
}

/// Real SR2 bike body (sr2veh42 reader via sr2cars42 load_model/build_car, textures via sr2tex42).
/// STILWATER_BIKE42_MESH=0 = stub body only.
fn mesh_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(mesh_on_raw146); } mesh_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn mesh_on_raw146() -> bool {
    std::env::var("STILWATER_BIKE42_MESH").map_or(true, |v| v.trim() != "0")
}

/// bike42: real SR2 bike (sr2veh42 car_pc reader + sr2tex42 textures) as an `Sr2CarModel` for
/// sr2cars42's `build_car`. Bikes differ from cars: the wheels `wheel_F` (kind 2) / `wheel_B`
/// (kind 3) are parts WITH a mesh (cars: mesh-less hubs), so they are cut out of the body and
/// re-centred on their part origin (VERIFIED retail dump _engine_scratch/s42/sr2/bike42/bike_parts.txt).
/// SR2 space x right -> engine x mirrored; ground = lowest wheel vertex.
fn load_bike_model(name: &str) -> anyhow::Result<crate::sr2_cars::Sr2CarModel> {
    use crate::sr2_cars::{Sr2CarMat, Sr2CarModel, Sr2Wheel};
    use sr_formats::sr2_vehicle as sv;
    use sr_vehicle::Geometry;
    let v = sv::load_sr2_vehicle(name).map_err(|e| anyhow::anyhow!("{e}"))?;
    let wheel_parts: Vec<(usize, String, bool)> = v
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.block.is_some() && (p.kind == 2 || p.kind == 3))
        .map(|(i, p)| (i, p.name.clone(), p.kind == 2))
        .collect();
    if wheel_parts.len() < 2 {
        anyhow::bail!("{} wheel parts", wheel_parts.len());
    }
    let wheel_names: HashSet<String> = wheel_parts.iter().map(|w| w.1.clone()).collect();
    let body_lod = v.assemble(0, &|n: &str| !wheel_names.contains(n));
    if body_lod.indices.is_empty() {
        anyhow::bail!("no triangles");
    }
    // wheel lods (car space) + centre + radius
    let mut wl = Vec::new();
    let mut ground = f32::MAX;
    for (i, n, steered) in &wheel_parts {
        let lod = v.assemble(0, &|x: &str| x == n);
        let c = v.part_world(*i).1;
        let r = lod.vertices.iter().map(|x| ((x.pos[1] - c[1]).powi(2) + (x.pos[2] - c[2]).powi(2)).sqrt()).fold(0.0f32, f32::max).clamp(0.15, 0.6);
        ground = ground.min(c[1] - r);
        wl.push((lod, c, r, *steered));
    }
    let draws = crate::sr2_assets::mesh_file(&format!("{name}.car_pc")).and_then(|d| crate::sr2_assets::car_draws(&d)).map(|x| x.1);
    let grey = format!("sr2grey_{name}");
    let mut mats: Vec<Sr2CarMat> = Vec::new();
    let mut mat_of: Vec<(u16, u16)> = Vec::new();
    let mut tex_keys: Vec<String> = Vec::new();
    let mut conv = |lod: &sv::Sr2Lod, shift: Vec3| -> Geometry {
        let mut g = Geometry::default();
        for x in &lod.vertices {
            g.positions.push([-x.pos[0] - shift.x, x.pos[1] - shift.y, x.pos[2] - shift.z]);
            g.normals.push([-x.normal[0], x.normal[1], x.normal[2]]);
            g.uvs.push(x.uv);
            g.uvs1.push(x.uv1);
        }
        for sm in &lod.submeshes {
            let d = draws.as_ref().and_then(|d| d.get(sm.material as usize));
            if d.is_some_and(|d| d.skip) {
                continue;
            }
            let mi = match mat_of.iter().find(|m| m.0 == sm.material) {
                Some(m) => m.1,
                None => {
                    let mut m = Sr2CarMat { diffuse: Some(grey.clone()), ..Default::default() };
                    if let Some(d) = d {
                        for k in [&d.diffuse, &d.normal, &d.spec].into_iter().flatten() {
                            if !tex_keys.contains(k) { tex_keys.push(k.clone()); }
                        }
                        m = Sr2CarMat { diffuse: d.diffuse.clone().or(m.diffuse), normal: d.normal.clone(), spec: d.spec.clone(), paint: d.paint, glass: d.glass, ..Default::default() }; // sr2tex45: + Sr2CarMat.consts
                        if m.glass && d.diffuse.is_none() { m.diffuse = None; }
                    }
                    mats.push(m);
                    mat_of.push((sm.material, (mats.len() - 1) as u16));
                    (mats.len() - 1) as u16
                }
            };
            let first = g.indices.len() as u32;
            let (a, b) = (sm.first_index as usize, (sm.first_index + sm.index_count) as usize);
            for t in lod.indices[a.min(lod.indices.len())..b.min(lod.indices.len())].chunks_exact(3) {
                g.indices.extend_from_slice(&[t[0], t[2], t[1]]); // mirrored x flips the winding
            }
            g.draws.push((first, g.indices.len() as u32 - first, mi));
        }
        g
    };
    let body = conv(&body_lod, Vec3::new(0.0, ground, 0.0));
    let eng = |p: [f32; 3]| Vec3::new(-p[0], p[1] - ground, p[2]);
    let wheels = wl
        .iter()
        .map(|(lod, c, r, steered)| {
            let ce = eng(*c);
            // centred on the wheel: engine pos - engine centre
            Sr2Wheel { center: ce, radius: *r, width: 0.15, steered: *steered, geometry: conv(lod, Vec3::new(-c[0], c[1], c[2])) }
        })
        .collect();
    let seats = v.points.iter().filter(|p| ["driver", "driver_l_foot", "driver_r_foot"].iter().any(|n| p.name.eq_ignore_ascii_case(n))).map(|p| (p.name.to_ascii_lowercase(), eng(p.pos))).collect();
    let mut textures = vec![crate::entities::Rgba { name: grey.clone(), w: 1, h: 1, rgba: vec![150, 150, 155, 255] }];
    let mut missing = 0;
    for k in &tex_keys {
        match crate::sr2_assets::rgba(k, &[name]) {
            Some((w, h, rgba)) => textures.push(crate::entities::Rgba { name: k.to_ascii_lowercase(), w, h, rgba }),
            None => missing += 1,
        }
    }
    if missing > 0 {
        let have: HashSet<String> = textures.iter().map(|t| t.name.clone()).collect();
        for m in &mut mats {
            for t in [&mut m.diffuse, &mut m.normal, &mut m.spec] {
                if t.as_ref().is_some_and(|n| !have.contains(&n.to_ascii_lowercase())) { *t = None; }
            }
            if m.diffuse.is_none() && !m.glass { m.diffuse = Some(grey.clone()); }
        }
    }
    log::info!("bike42: {name} REAL SR2 mesh: {} verts, {} mats, wheels {:?}, textures {}/{}", body_lod.vertices.len(), mats.len(), wl.iter().map(|w| (w.1, w.2)).collect::<Vec<_>>(), tex_keys.len() - missing, tex_keys.len());
    Ok(Sr2CarModel { name: name.to_string(), body, mats, wheels, seats, textures, mass: None, ..Default::default() })
}

/// Uploaded real bike: models + the bike-space alignment (model origin -> ground between wheels).
struct BikeMesh {
    models: crate::drive::CarModels,
    /// car space -> bike space
    align: Mat4,
    /// wheel index -> is front
    front: Vec<bool>,
    wheelbase: f32,
    wheel_radius: f32,
    /// retail car_pc 'driver' point in bike space (rider pelvis, sr2rig42).
    seat: Option<Vec3>,
    /// bike55: retail car_pc 'driver_l_foot' / 'driver_r_foot' points (footpegs) in bike space.
    pegs55: Option<[Vec3; 2]>,
}

/// Car-space alignment of an SR2 bike: wheels on the ground at y 0, centred between them in z.
fn bike_align(car: &sr_vehicle::Car) -> (Mat4, Vec<bool>, f32, f32) {
    if car.wheels.len() >= 2 {
        let zf = car.wheels.iter().map(|w| w.position.z).fold(f32::MIN, f32::max);
        let zr = car.wheels.iter().map(|w| w.position.z).fold(f32::MAX, f32::min);
        let low = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
        let r = car.wheels.iter().map(|w| w.radius).sum::<f32>() / car.wheels.len() as f32;
        let front = car.wheels.iter().map(|w| w.position.z > (zf + zr) * 0.5).collect();
        (Mat4::from_translation(Vec3::new(0.0, -low, -(zf + zr) * 0.5)), front, (zf - zr).max(0.8), r.max(0.15))
    } else {
        let mid = (car.bbox_min + car.bbox_max) * 0.5;
        (Mat4::from_translation(Vec3::new(-mid.x, -car.bbox_min.y, -mid.z)), Vec::new(), 1.5, 0.33)
    }
}

fn rider_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(rider_on_raw146); } rider_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn rider_on_raw146() -> bool {
    std::env::var("STILWATER_BIKE42_RIDER").map_or(true, |v| v.trim() != "0")
}

fn load_rider() -> Option<RiderAssets> {
    let rig = crate::sr2_peds::load_rig2()?;
    let dir = sr_formats::sr2_vpp::find_sr2_install()?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
    let mut sets = HashMap::new();
    for fam in Sr2BikeFamily::ALL {
        let set = Sr2RiderClips::load(&rig, fam, |n| {
            let f = format!("{n}.anim_pc");
            vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())
        });
        log::info!("bike42: rider clips {fam:?}: {} found, seat height {:.3}", set.found(), set.seat_height());
        sets.insert(fam, set);
    }
    // bike45: hijack pull clips (player side), one copy of each set with the mount clips swapped.
    let mut pull_sets = HashMap::new();
    let pull: Vec<Option<sr_anim::sr2_pose::Sr2Clip>> = ["CRSR_EntrL_Extct_Pull", "CRSR_EntrR_Extct_Pull"].iter().map(|n| {
        let f = format!("{n}.anim_pc");
        let d = vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())?;
        let k = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).ok().filter(|k| k.anim.ticks > 0 && k.mapped >= 30);
        log::info!("bike45: hijack clip {n}: {}", k.as_ref().map_or("NOT FOUND".to_string(), |k| format!("{} ticks {:.3} s, {} tracks, root motion {:?}", k.anim.ticks, k.duration(), k.mapped, k.anim.root_motion_translation)));
        k
    }).collect();
    if let (Some(l), Some(r)) = (pull[0].clone(), pull[1].clone()) {
        let (il, ir) = (sr_anim::sr2_rider::Sr2RiderClip::ALL.iter().position(|c| *c == sr_anim::sr2_rider::Sr2RiderClip::MountL).unwrap(), sr_anim::sr2_rider::Sr2RiderClip::ALL.iter().position(|c| *c == sr_anim::sr2_rider::Sr2RiderClip::MountR).unwrap());
        for (fam, set) in &sets {
            let mut p = set.clone();
            p.clips[il] = Some(l.clone());
            p.clips[ir] = Some(r.clone());
            p.names[il] = "crsr_entrl_extct_pull".into();
            p.names[ir] = "crsr_entrr_extct_pull".into();
            pull_sets.insert(*fam, p);
        }
    }
    // bike124 (#115): retail pick-up clips for a bike lying on the ground (cruiser set, all bikes inherit it)
    let mut pk124 = HashMap::new();
    if pickup124_on() {
        let load = |n: &str| -> Option<sr_anim::sr2_pose::Sr2Clip> {
            let f = format!("{n}.anim_pc");
            let d = vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())?;
            let k = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).ok().filter(|k| k.anim.ticks > 0 && k.mapped >= 30);
            log::info!("bike124: pick-up clip {n}: {}", k.as_ref().map_or("NOT FOUND".to_string(), |k| format!("{:.3} s, {} tracks, root motion {:?} rot {:?}", k.duration(), k.mapped, k.anim.root_motion_translation, k.anim.root_motion_rotation)));
            k
        };
        use sr_anim::sr2_rider::Sr2RiderClip as C;
        let (il, ir) = (C::ALL.iter().position(|c| *c == C::MountL).unwrap(), C::ALL.iter().position(|c| *c == C::MountR).unwrap());
        for near in [true, false] {
            let nf = if near { "Near" } else { "Far" };
            let (l, r) = (load(&format!("CRSR_EntrL_Pkup_{nf}")), load(&format!("CRSR_EntrR_Pkup_{nf}")));
            if let (Some(l), Some(r)) = (l, r) {
                for (fam, set) in &sets {
                    let mut p = set.clone();
                    p.clips[il] = Some(l.clone());
                    p.clips[ir] = Some(r.clone());
                    p.names[il] = format!("crsr_entrl_pkup_{}", nf.to_ascii_lowercase());
                    p.names[ir] = format!("crsr_entrr_pkup_{}", nf.to_ascii_lowercase());
                    pk124.insert((*fam, near), p);
                }
            }
        }
    }
    // bike43: real SR2 NPC body (sr2peds43 load_one_body: cmesh + one outfit + colours + textures);
    // STILWATER_BIKE43_RIDER_CHAR = character (default npc_business_male, GUESSED choice); stub mannequin fallback.
    let ch = std::env::var("STILWATER_BIKE43_RIDER_CHAR").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "npc_business_male".into());
    let body = if ch == "stub" { None } else { crate::sr2_peds::load_one_body(&rig, ch.trim(), 7) };
    log::info!("bike43: rider body {ch}: {}", if body.is_some() { "REAL SR2 mesh" } else { "not found -> mannequin" });
    let body = body.unwrap_or_else(|| crate::sr2_peds::stub_body(&rig, "bike42_rider", [0.85, 0.7, 0.55]));
    Some(RiderAssets { rig, sets, pull_sets, pk124, body })
}

/// The 9 retail SR2 motorcycles (vehicles.xtbl group "Motorcycle", VERIFIED job 4470).
pub const SR2_BIKES: [&str; 9] = [
    "bike_standard01", "bike_standard02", "bike_rocket01", "bike_rocket02", "bike_exotic01",
    "bike_chopper01", "bike_moped01", "bike_dirt01", "bike_pocket01",
];
const ENTER_RADIUS: f32 = 2.5;
/// Seat point in bike space where the seated clip's root goes (GUESSED, tuned from shots).
const SEAT: Vec3 = Vec3::new(0.0, 0.42, -0.2);

pub fn bike42_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // bike44: DEFAULT ON (qa44 rounds 1+2 green: ride, get-off, traffic bikes moving). STILWATER_BIKE42=0 = off.
    *ON.get_or_init(|| std::env::var("STILWATER_BIKE42").map_or(true, |v| v.trim() != "0"))
}

fn auto_mode() -> Option<String> {
    std::env::var("STILWATER_BIKE42_AUTO").ok().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty() && s != "0")
}

/// Static world collision as the bike's ground (rays ignore cars / peds).
pub struct PhysGround<'a>(pub &'a PhysicsWorld);

impl Ground for PhysGround<'_> {
    fn raycast(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<RayHit> {
        self.0.raycast_static(origin, dir, max_distance).map(|h| RayHit { distance: h.distance, normal: h.normal })
    }
}

pub struct Bike {
    pub id: BikeId, // bike43
    pub name: String,
    pub sim: BikeSim,
    /// Traffic rider (None = parked / player bike).
    ai: Option<BikeAi>,
    /// bike44: linear body paint (retail Variant/Color_Chance pick once the tables load; GUESSED palette before).
    pub paint: [f32; 3],
    /// crash132: sideways slide velocity from a car push (m/s, world, decays at SLIDE132).
    pub shove132: Vec3,
}

/// bike42: an ambient motorbike rider following the traffic lane graph (TrafficRuntime director
/// graph): pure-pursuit steering 6-9 m ahead on the lane polyline, edge speed x 0.8, slows behind
/// traffic cars / the player in a 30 deg cone (GUESSED rules; retail bike AI not recovered).
struct BikeAi {
    edge: usize,
    along: f32,
    rider: Option<Sr2Rider>,
    pals: Vec<Vec<Mat4>>,
    rider_m: Mat4,
    target: Vec3,
    want: f32,
    /// bike43: externally driven (bike_traffic.rs API): held controls, no built-in lane follow / despawn.
    ext: Option<BikeControls>,
}

/// bike43: stable handle of a bike (index-free; survives despawns).
pub type BikeId = u64;

/// bike43: read-only state of a bike for the Bikes API.
#[derive(Clone, Copy, Debug)]
pub struct BikeView {
    pub pos: Vec3,
    pub yaw: f32,
    pub forward: Vec3,
    pub speed: f32,
    pub lean: f32,
    pub state: BikeState,
}

/// Wanted ambient traffic motorbikes (STILWATER_BIKE42_TRAFFIC, default 3).
fn traffic_target() -> usize {
    // bike45: 0 when bike_traffic.rs runs the traffic motorbikes (biketraffic44 ask); the env still wins.
    std::env::var("STILWATER_BIKE42_TRAFFIC").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(if crate::bike_traffic::on() { 0 } else { 3 })
}
/// Bikes ridden by traffic (pocket bikes stay off the roads - GUESSED).
pub const TRAFFIC_BIKES: [&str; 8] = ["bike_standard01", "bike_standard02", "bike_rocket01", "bike_rocket02", "bike_exotic01", "bike_chopper01", "bike_moped01", "bike_dirt01"];

pub struct Bikes {
    rx: Option<Receiver<HashMap<String, BikeParams>>>,
    params: Option<HashMap<String, BikeParams>>,
    pub bikes: Vec<Bike>,
    riding: Option<usize>,
    toggle: bool,
    steer: f32,
    seat_t: f32,
    model: Option<GpuModel>,
    demo_done: bool,
    cam_yaw: Option<f32>,
    auto_t: f32,
    log_t: f32,
    spawn_t: f32,
    rng: u64,
    rider_rx: Option<Receiver<Option<RiderAssets>>>,
    rider_assets: Option<RiderAssets>,
    /// Uploaded rider chunks (model, SR2 bone per palette slot).
    rider_gpu: Vec<(GpuModel, Vec<u16>)>,
    rider: Option<Sr2Rider>,
    rider_state: Sr2RiderState,
    /// This frame's rider transform + per-chunk palettes.
    rider_draw: Option<(Mat4, Vec<Vec<Mat4>>)>,
    mesh_rx: Option<Receiver<(String, crate::drive::CarData)>>,
    meshes: HashMap<String, BikeMesh>,
    next_id: BikeId, // bike43
    /// bike43: animated get-off in progress (Dismount clip; player placed where the clip ends).
    leaving: bool,
    leave_at: Option<Vec3>,
    demo_row_done: bool,
    crash_pending: bool,
    /// bike44: retail body paint choices per bike (rgb 0-255 gamma, weight) from vehicle_cust_color_* xtbls.
    paints: HashMap<String, Vec<([f32; 3], f32)>>,
    paint_rx: Option<Receiver<HashMap<String, Vec<([f32; 3], f32)>>>>,
    /// bike44: push direction of the last Bikes::crash on the player bike (rider thrown along it).
    throw_dir: Option<Vec3>,
    /// bike44: frame() already stepped the world bikes this tick (step_world skips).
    stepped: bool,
    /// bike45: this frame's SR2 rider pose (local TRS on the SR2 rig) + world model matrix, drawn on the
    /// PLAYER character (player_pose45 hook) instead of the SR2 rider body.
    player_local45: Option<(Vec<(glam::Quat, Vec3)>, Mat4)>,
    /// bike45: the mount in progress is a hijack (retail pull clip).
    pull45: bool,
    /// bike45: last ridden bike taken by the player: (bike id, NPC rider world matrix at that moment, time s).
    jacked45: Option<(BikeId, Mat4, f32)>,
    clock45: f32,
    /// bike45: last rider pose held on the player for a moment after the animated get-off (the first
    /// on-foot frames drew a crouch/sit pose, shots o2_16 / o4_32), seconds left.
    hold45: Option<(Vec<(glam::Quat, Vec3)>, Mat4, f32)>,
    /// bike53: player thrown off in a crash (ragdoll -> get-up), None = not crashing.
    crash53: Option<Crash53>,
    /// bike53: rider launch velocity of the last Bikes::crash on the player bike (bike velocity + push).
    hit53: Option<Vec3>,
    /// bike53: chase camera distance after the wall pull-in (STILWATER_BIKECAM53=1)
    cam_dist53: f32,
    /// bike55: analog stick steer this frame (> 0 = left), set by app.rs from drive.pad_steer35.
    pub pad55: Option<f32>,
    /// bike55 RIDERIK55: ankle targets on the player bike's footpegs in rider rig space (left, right) + weight.
    peg55: Option<([Vec3; 2], f32)>,
    /// bike55 RIDERIK55: SR2 rider pose before the turn blend (hands on the bars) = hand IK source.
    hands55: Option<Vec<(glam::Quat, Vec3)>>,
    /// bike55 QA (AUTO slalom55 / fit55): start heading, emulated key steer, log timer.
    qa55_h0: Option<f32>,
    qa55_st: f32,
    qa55_log: f32,
    /// bike55 STOPLEAN55: stopped lean that puts the clip's down foot on the road (applied next sim step).
    stop55: Option<f32>,
    /// bike55: diag log timers (stop lean, traffic rider IK).
    log55: f32,
    tlog55: f32,
    /// bike124 (#115): engine audio of the player bike + nearby traffic bikes; last throttle of the player bike.
    snd124: crate::bike_snd124::BikeSnd124,
    thr124: f32,
    /// bike124 (#115) PICKUP124: picking up a fallen bike: (lean when picked up, clip progress 0..1, near clip).
    pick124: Option<(f32, f32, bool)>,
    qa124_knocked: bool,
}

impl Bikes {
    pub fn new() -> Self {
        let mut b = Self {
            rx: None, params: None, bikes: Vec::new(), riding: None, toggle: false, steer: 0.0, seat_t: 0.0, model: None, demo_done: false, cam_yaw: None,
            auto_t: 0.0, log_t: 0.0, spawn_t: 0.0, rng: 0x9E37_79B9_7F4A_7C15, rider_rx: None, rider_assets: None, rider_gpu: Vec::new(), rider: None, rider_state: Sr2RiderState::Ride, rider_draw: None, mesh_rx: None, meshes: HashMap::new(), next_id: 1, leaving: false, leave_at: None, demo_row_done: false, crash_pending: false, stepped: false, throw_dir: None, paints: HashMap::new(), paint_rx: None, player_local45: None, pull45: false, jacked45: None, clock45: 0.0, hold45: None, crash53: None, hit53: None, cam_dist53: 5.0, pad55: None, peg55: None, hands55: None, qa55_h0: None, qa55_st: 0.0, qa55_log: 0.0, stop55: None, log55: 0.0, tlog55: 0.0, snd124: crate::bike_snd124::BikeSnd124::new(), thr124: 0.0, pick124: None, qa124_knocked: false, // bike124
        };
        sr_vehicle::bike::set_steer55(steer55_on()); // bike55
        sr_anim::sr2_rider::set_fit55(riderfit55_on()); // bike55
        if bike42_on() {
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let t0 = std::time::Instant::now();
                let mut map = HashMap::new();
                if let Some(t) = sr_formats::sr2_tables::Sr2Tables::load_default() {
                    for v in t.vehicles.iter().filter(|v| v.is_bike()) {
                        map.insert(v.name.clone(), BikeParams::from_sr2(v));
                    }
                }
                log::info!("bike42: {} SR2 bike handling records in {:.0} ms", map.len(), t0.elapsed().as_secs_f32() * 1000.0);
                let _ = tx.send(map);
            });
            b.rx = Some(rx);
            if paint44_on() {
                // bike44: retail paint choices (Codex s25-sr2_bikepaint44; test sr-formats bike44_bike_paints)
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let mut map = HashMap::new();
                    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default()
                        && let Ok(t) = sr_formats::sr2_tables::Sr2ColorTables::load(&inst)
                    {
                        for name in SR2_BIKES {
                            if let Ok(x) = inst.xtbl(name) {
                                map.insert(name.to_string(), t.body_paints(&x));
                            }
                        }
                    }
                    log::info!("bike44: retail paint choices for {} bikes ({:?})", map.len(), map.iter().map(|(k, v): (&String, &Vec<_>)| (k.clone(), v.len())).collect::<Vec<_>>());
                    let _ = tx.send(map);
                });
                b.paint_rx = Some(rx);
            }
            if mesh_on() {
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    for name in SR2_BIKES {
                        let t0 = std::time::Instant::now();
                        match load_bike_model(name) {
                            Ok(m) => {
                                let (car, tex) = crate::sr2_cars::build_car(name, m);
                                log::info!("bike42: mesh {name}: {} wheels, bbox {:?}..{:?}, {} tex, {:.0} ms", car.wheels.len(), car.bbox_min, car.bbox_max, tex.len(), t0.elapsed().as_secs_f32() * 1000.0);
                                if tx.send((name.to_string(), crate::drive::CarData::new_sr2(car, Default::default(), tex))).is_err() { return; }
                            }
                            Err(e) => log::warn!("bike42: mesh {name}: {e}"),
                        }
                    }
                });
                b.mesh_rx = Some(rx);
            }
            if rider_on() {
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(load_rider());
                });
                b.rider_rx = Some(rx);
            }
        }
        b
    }

    pub fn riding(&self) -> bool {
        self.riding.is_some() || self.crash53.is_some() // bike53: the crash sequence still owns the player
    }

    /// car125 BIKEBOX125 (#121 USER s125 'player on foot can walk straight through a bike someone is riding'): bikes had NO
    /// collider for the on-foot player (only solid boxes for the traffic cars). Upright bikes (ridden or parked, not the
    /// player's own) within 60 m of `focus` as physics obstacle boxes (player capsule, peds, bullets): (id, centre, rotation,
    /// half, velocity). Box = the biketraffic43 car-avoid box 0.45 x 0.6 x 1.1 half (GUESSED, bike + rider lower body).
    pub(crate) fn boxes125(&self, focus: Vec3) -> Vec<(u64, Vec3, glam::Quat, Vec3, Vec3)> {
        if !bikebox125_on() { return Vec::new(); }
        self.bikes.iter().enumerate().filter(|(i, b)| Some(*i) != self.riding && matches!(b.sim.state, BikeState::Ridden | BikeState::Parked) && b.sim.position.distance_squared(focus) < 60.0 * 60.0)
            .map(|(_, b)| (b.id, b.sim.position + Vec3::Y * 0.6, glam::Quat::from_rotation_y(b.sim.yaw), Vec3::new(0.45, 0.6, 1.1), b.sim.forward() * b.sim.speed)).collect()
    }

    /// crash132 CRASH132 (#174): bike id of an obstacle box id (low 28 bits, see boxes132).
    pub(crate) fn id132(&self, id28: u32) -> Option<BikeId> {
        self.bikes.iter().find(|b| (b.id as u32 & 0x0FFF_FFFF) == id28).map(|b| b.id)
    }

    /// crash132 CRASH132 (#174 USER s132 'drove into a bike and it stopped me like a truck'): the bike obstacle boxes
    /// (ids 0xB000_0000 | id) with the RETAIL bike mass (bike_*_veh.xtbl Mass 300-400 kg VERIFIED, + RIDER132 when ridden)
    /// and the bike's slide in the box velocity. `car` (player in a physics car): + lying / falling bikes as a low box, so
    /// the car keeps shoving a knocked bike instead of driving through it.
    pub(crate) fn boxes132(&self, focus: Vec3, car: bool) -> Vec<sr_physics::ObstacleBox> {
        let mut out: Vec<sr_physics::ObstacleBox> = self.boxes125(focus).into_iter().filter_map(|(id, center, rotation, half, velocity)| {
            let b = self.bikes.iter().find(|b| b.id == id)?;
            let mass = b.sim.params.mass + if b.sim.state == BikeState::Ridden { RIDER132 } else { 0.0 };
            Some(sr_physics::ObstacleBox { id: 0xB000_0000 | (id as u32 & 0x0FFF_FFFF), center, rotation, half, velocity: velocity + b.shove132, mass })
        }).collect();
        if car && bikebox125_on() {
            for (i, b) in self.bikes.iter().enumerate() {
                if Some(i) == self.riding || !matches!(b.sim.state, BikeState::Falling | BikeState::Down) || b.sim.position.distance_squared(focus) > 60.0 * 60.0 { continue; }
                out.push(sr_physics::ObstacleBox { id: 0xB000_0000 | (b.id as u32 & 0x0FFF_FFFF), center: b.sim.position + Vec3::Y * 0.3, rotation: glam::Quat::from_rotation_y(b.sim.yaw), half: Vec3::new(0.45, 0.3, 1.0), velocity: b.sim.forward() * b.sim.speed + b.shove132, mass: b.sim.params.mass });
            }
        }
        out
    }

    /// crash132: apply a car push `h` (horizontal dv, m/s) to bike `id`. `knocked` = Some(speed before) when the push just knocked
    /// it over (Bikes::crash ran): the bike takes the whole push - along its wheels as rolling speed, the rest as a sideways slide.
    pub(crate) fn push132(&mut self, id: BikeId, h: Vec3, knocked: Option<f32>) {
        let riding = self.riding;
        let Some((i, b)) = self.bikes.iter_mut().enumerate().find(|(_, b)| b.id == id) else { return };
        if Some(i) == riding { return; }
        let f = b.sim.forward();
        // (the push is an increment against the box velocity; app.rs sets the box velocity right after each push via
        // PhysicsWorld::set_obstacle_velocity132, so the same contact is not counted twice)
        let along = h.dot(f);
        match (knocked, b.sim.state) {
            (Some(s0), _) => { b.sim.speed = s0 + along; b.shove132 += h - f * along; }
            (None, BikeState::Falling | BikeState::Down) => { b.sim.speed += along; b.shove132 += h - f * along; }
            (None, BikeState::Parked) => { b.shove132 += h; }
            (None, BikeState::Ridden) => {}
        }
    }

    /// crash132: velocity of bike box `id28` now (rolling + slide), for PhysicsWorld::set_obstacle_velocity132.
    pub(crate) fn box_vel132(&self, id28: u32) -> Option<Vec3> {
        self.bikes.iter().find(|b| (b.id as u32 & 0x0FFF_FFFF) == id28).map(|b| b.sim.forward() * b.sim.speed + b.shove132)
    }

    /// crash132: per frame - pushed bikes slide (SLIDE132 decel), stop at walls, follow the ground.
    pub(crate) fn step132(&mut self, dt: f32, physics: &PhysicsWorld) {
        for b in self.bikes.iter_mut() {
            let s = b.shove132.length();
            if s < 1e-3 { b.shove132 = Vec3::ZERO; continue; }
            let d = b.shove132 / s;
            if physics.raycast_static(b.sim.position + Vec3::Y * 0.4, d, s * dt + 0.4).is_some_and(|r| r.normal.y.abs() < 0.6) {
                b.shove132 = Vec3::ZERO;
                continue;
            }
            b.sim.position += b.shove132 * dt;
            if let Some(g) = physics.raycast_static(b.sim.position + Vec3::Y * 1.0, Vec3::NEG_Y, 3.0) && (g.point.y - b.sim.position.y).abs() < 0.5 { b.sim.position.y = g.point.y; }
            b.shove132 *= (s - SLIDE132 * dt).max(0.0) / s;
        }
    }

    /// car125 BIKEBOX125: a moving bike box overlapping the on-foot player (feet `feet`): push out through the shallowest side +
    /// the BIKE's own speed toward the player (same rule as CARHIT125: knockdown only from the vehicle's speed).
    pub(crate) fn foot_hit125(&self, feet: Vec3) -> Option<crate::traffic::FootHit124> {
        const R: f32 = 0.35;
        let mut best: Option<crate::traffic::FootHit124> = None;
        for (_, c, q, h, v) in self.boxes125(feet) {
            let l = q.inverse() * (feet - c);
            if l.y + 1.8 < -h.y || l.y > h.y { continue; }
            let (px, pz) = (h.x + R - l.x.abs(), h.z + R - l.z.abs());
            if px <= 0.0 || pz <= 0.0 { continue; }
            let (nl, depth) = if px < pz { (Vec3::X * l.x.signum(), px) } else { (Vec3::Z * l.z.signum(), pz) };
            let n = (q * nl).with_y(0.0).normalize_or_zero();
            if n == Vec3::ZERO { continue; }
            let impact = v.dot(n).max(0.0);
            if best.as_ref().is_some_and(|b| b.impact >= impact) { continue; }
            best = Some(crate::traffic::FootHit124 { id: u32::MAX, push: n * (depth + 0.02), impact, vel: v, speed: v.length() });
        }
        best
    }

    /// Params of a retail bike (default Shard values while the tables load / without SR2).
    pub fn params(&self, name: &str) -> BikeParams {
        self.params.as_ref().and_then(|m| m.get(name).cloned()).unwrap_or_else(|| BikeParams { name: name.to_string(), ..BikeParams::default() })
    }

    /// Add a parked bike (traffic / parked spawn hook for sr2cars42). Returns its index.
    pub fn spawn(&mut self, name: &str, ground: Vec3, yaw: f32) -> usize {
        let mut p = self.params(name);
        if let Some(m) = self.meshes.get(name) {
            p.wheelbase = m.wheelbase;
            p.wheel_radius = m.wheel_radius;
        }
        let mut sim = BikeSim::new(p, ground, yaw);
        sim.wheelie = sr_vehicle::bike::WheelieParams::for_bike(name); // bike53: retail Wheelie block
        let id = self.next_id; // bike43
        self.next_id += 1;
        let paint = pick_paint(&self.paints, name, id).unwrap_or(BIKE_PAINTS[(id as usize * 7 + name.len()) % BIKE_PAINTS.len()]); // bike44
        self.bikes.push(Bike { id, name: name.to_string(), sim, ai: None, paint, shove132: Vec3::ZERO }); // crash132: + shove132
        self.bikes.len() - 1
    }

    // ---- bike43: Bikes API for bike_traffic.rs (biketraffic43) ----
    /// Handling table loaded (spawns before this use default Shard params).
    pub fn ready(&self) -> bool {
        self.params.is_some()
    }
    /// Spawn a bike with an SR2 rider on board, standing still, driven by set_controls.
    /// yaw: front = (sin yaw, 0, cos yaw).
    pub fn spawn_ridden(&mut self, name: &str, ground: Vec3, yaw: f32) -> Option<BikeId> {
        if !bike42_on() {
            return None;
        }
        let i = self.spawn(name, ground, yaw);
        let rider = self.rider_assets.as_ref().map(|_| Sr2Rider::new(Sr2RiderState::Ride));
        let b = &mut self.bikes[i];
        b.sim.mount();
        b.sim.lean = 0.0;
        b.ai = Some(BikeAi { edge: 0, along: 0.0, rider, pals: Vec::new(), rider_m: Mat4::IDENTITY, target: ground, want: 0.0, ext: Some(BikeControls::default()) });
        Some(b.id)
    }
    /// Hold these controls (steer > 0 = left) until changed. false = unknown id / not external.
    pub fn set_controls(&mut self, id: BikeId, c: BikeControls) -> bool {
        match self.bikes.iter_mut().find(|b| b.id == id).and_then(|b| b.ai.as_mut()).filter(|a| a.ext.is_some()) {
            Some(a) => {
                a.ext = Some(c);
                true
            }
            None => false,
        }
    }
    pub fn view(&self, id: BikeId) -> Option<BikeView> {
        self.bikes.iter().find(|b| b.id == id).map(|b| BikeView { pos: b.sim.position, yaw: b.sim.yaw, forward: b.sim.forward(), speed: b.sim.speed, lean: b.sim.lean, state: b.sim.state })
    }
    /// Externally driven bikes still alive.
    pub fn ids_external(&self) -> Vec<BikeId> {
        self.bikes.iter().filter(|b| b.ai.as_ref().is_some_and(|a| a.ext.is_some())).map(|b| b.id).collect()
    }
    /// Knock a bike over (bike-vs-car hit): it falls, the rider vanishes (no ragdoll yet, GUESSED);
    /// `dir` = push direction (world), `speed` = impact speed m/s. Player bike: player thrown off next frame.
    pub fn crash(&mut self, id: BikeId, dir: Vec3, speed: f32) -> bool {
        let Some(i) = self.bikes.iter().position(|b| b.id == id) else { return false };
        let b = &mut self.bikes[i];
        // bike44: (f.z, 0, -f.x) is the bike's LEFT (Y up; steer>0 turns -X -> +Z = left). bike43 called it
        // `right`, so the bike fell TOWARD the car. dir = push direction (car -> bike): fall along it.
        let left = Vec3::new(b.sim.forward().z, 0.0, -b.sim.forward().x);
        let v0 = b.sim.forward() * b.sim.speed; // bike53: bike velocity before the hit
        b.sim.state = BikeState::Falling;
        // lean > 0 = left: fall away from the hit
        b.sim.lean = if dir.dot(left) > 0.0 { 0.08 } else { -0.08 };
        b.sim.speed = (b.sim.speed + dir.dot(b.sim.forward()) * speed * 0.5).max(0.0);
        if let Some(a) = b.ai.as_mut() {
            a.rider = None;
            a.pals.clear();
        }
        if self.riding == Some(i) {
            self.crash_pending = true;
            self.throw_dir = Some(dir); // bike44
            // bike53: rider keeps the bike's momentum + 60% of the closing speed along the push (GUESSED, = biketraffic45 victims' 0.6)
            self.hit53 = Some(v0 + Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero() * speed * 0.6);
        }
        log::info!("bike43: crash {} id {id} at {speed:.1} m/s | bike44: falls {}", b.name, if b.sim.lean > 0.0 { "LEFT" } else { "RIGHT" });
        true
    }
    /// Remove a bike (refused for the bike the player rides).
    pub fn despawn(&mut self, id: BikeId) -> bool {
        let Some(i) = self.bikes.iter().position(|b| b.id == id) else { return false };
        if self.riding == Some(i) {
            return false;
        }
        self.bikes.remove(i);
        if let Some(r) = self.riding.as_mut()
            && *r > i
        {
            *r -= 1;
        }
        true
    }

    /// F pressed: true when a bike takes it (riding, or a bike within reach and not in a car).
    pub fn request_toggle(&mut self, player: &Player) -> bool {
        if !bike42_on() {
            return false;
        }
        if self.crash53.is_some() {
            return true; // bike53: thrown off / getting up - F does nothing (no car entry either)
        }
        let take = self.riding.is_some() || (!player.in_vehicle() && self.nearest(player.position()).is_some_and(|(_, d)| d < ENTER_RADIUS));
        if take {
            self.toggle = true;
        }
        take
    }

    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    /// bike42: ambient motorbikes on the traffic lane graph.
    fn traffic(&mut self, t: &crate::traffic::TrafficRuntime, pp: Vec3, dt: f32, physics: &PhysicsWorld) {
        let g = &t.director.graph;
        if g.edges.is_empty() {
            return;
        }
        // despawn far / fallen traffic bikes (not the one the player rides)
        let riding = self.riding;
        let mut k = 0;
        let mut removed_before_riding = 0;
        self.bikes.retain(|b| {
            let keep = b.ai.as_ref().is_none_or(|a| a.ext.is_some()) || (b.sim.position.distance(pp) < 160.0 && b.sim.state == BikeState::Ridden);
            if !keep && riding.is_some_and(|r| k < r) { removed_before_riding += 1; }
            k += 1;
            keep
        });
        if let Some(r) = self.riding.as_mut() { *r -= removed_before_riding; }
        // spawn (40..110 m away, at most one every 0.5 s)
        self.spawn_t -= dt;
        let have = self.bikes.iter().filter(|b| b.ai.as_ref().is_some_and(|a| a.ext.is_none())).count();
        if have < traffic_target() && self.spawn_t <= 0.0 && self.params.is_some() {
            self.spawn_t = 0.5;
            let pts = g.spawn_points(pp, 40.0, 110.0);
            if !pts.is_empty() {
                let sp = &pts[((self.rand() * pts.len() as f32) as usize).min(pts.len() - 1)];
                let free = !self.bikes.iter().any(|b| b.sim.position.distance(sp.position) < 12.0) && !t.positions().iter().any(|c| c.0.distance(sp.position) < 10.0);
                let ground = physics.raycast_static(sp.position + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map(|h| h.point);
                if free && let Some(gp) = ground {
                    let name = TRAFFIC_BIKES[((self.rand() * TRAFFIC_BIKES.len() as f32) as usize).min(TRAFFIC_BIKES.len() - 1)];
                    let i = self.spawn(name, gp, sp.heading.x.atan2(sp.heading.z));
                    let b = &mut self.bikes[i];
                    b.sim.mount();
                    b.sim.lean = 0.0;
                    b.sim.speed = 8.0;
                    let rider = self.rider_assets.as_ref().map(|_| Sr2Rider::new(Sr2RiderState::Ride));
                    b.ai = Some(BikeAi { edge: sp.edge, along: sp.along, rider, pals: Vec::new(), rider_m: Mat4::IDENTITY, target: gp, want: 0.0, ext: None });
                    log::info!("bike42: traffic {name} spawned at {gp:?} edge {} ({} traffic motorbikes)", sp.edge, have + 1);
                }
            }
        }
        // path following targets + rider poses
        let tlog55 = { self.tlog55 -= dt; if self.tlog55 <= 0.0 { self.tlog55 = 2.0; true } else { false } }; // bike55 diag
        for b in self.bikes.iter_mut() {
            let Some(ai) = b.ai.as_mut() else { continue };
            let look = 6.0 + b.sim.speed.max(0.0) * 0.3;
            let mut guard = 0;
            while ai.ext.is_none() { // bike43: external bikes are driven by bike_traffic.rs
                guard += 1;
                let Some(e) = g.edges.get(ai.edge) else { break };
                let len = sr_ai::roads::LaneGraph::polyline_length(&e.polyline);
                if ai.along >= len {
                    let next = g.next_lanes(ai.edge, e.to);
                    if next.is_empty() || guard > 60 { break; }
                    let n = next[(ai.along as usize + ai.edge) % next.len()];
                    ai.edge = n;
                    ai.along = 0.0;
                    continue;
                }
                let Some((p, _)) = g.sample_edge(ai.edge, ai.along) else { break };
                ai.target = p;
                ai.want = e.speed_mps.clamp(6.0, 20.0) * 0.8;
                if Vec3::new(p.x - b.sim.position.x, 0.0, p.z - b.sim.position.z).length() > look || guard > 60 { break; }
                ai.along += 1.0;
            }
            if let (Some(a), Some(r)) = (self.rider_assets.as_ref(), ai.rider.as_mut())
                && b.sim.position.distance(pp) < 80.0
            {
                let fam = b.sim.params.anim_set.as_deref().and_then(Sr2BikeFamily::for_anim_set).unwrap_or_else(|| Sr2BikeFamily::for_vehicle(&b.name));
                if let Some(set) = a.sets.get(&fam) {
                    let lean = (b.sim.lean / b.sim.params.max_lean.max(1e-3)).clamp(-1.0, 1.0); let lean = if sr_anim::sr2_rider::fit55() { -lean } else { lean }; // bike55: cruiser lean clips (RIDERFIT55): TrnL leans the torso to the rider's left (probe 6506 head x -0.24) -> left lean = TrnL = -1 | bike43: sign flipped - shots lean2_l/r showed the rider hanging OUTSIDE the turn with the old sign
                    let seat = self.meshes.get(&b.name).and_then(|bm| bm.seat).unwrap_or(Vec3::new(0.0, set.seat_height(), SEAT.z));
                    let (pal, root) = {
                        // bike55 RIDERIK55: traffic riders (SR2 rig) get the same hand / footpeg IK as the player
                        let pose = r.rider_pose(set, &a.rig, Sr2RiderState::Ride, lean, b.sim.speed, dt);
                        let mut local = pose.local.clone();
                        if sr_anim::sr2_rider::fit55() && riderik55_on() {
                            let pegs = self.meshes.get(&b.name).and_then(|bm| bm.pegs55).map(|p| peg_targets55(p, seat, b.sim.speed));
                            fit55_ik(&a.rig, &mut local, &a.rig, &pose.local, pegs, r.base55.as_deref());
                            if tlog55 && b.sim.position.distance(pp) < 40.0 {
                                // bike55 diag: traffic rider ankles vs footpeg targets, hands vs pre-turn hands (rig space, m)
                                let (g0, g1) = (sr_anim::sr2_pose::global_from_local(&a.rig, &pose.local), sr_anim::sr2_pose::global_from_local(&a.rig, &local));
                                let gh = r.base55.as_deref().filter(|h| h.len() == local.len()).map(|h| sr_anim::sr2_pose::global_from_local(&a.rig, h));
                                let at = |g: &[Mat4], n: &str| a.rig.find(n).and_then(|k| g.get(k)).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                                let (pl, pr, w) = pegs.map_or((Vec3::ZERO, Vec3::ZERO, 0.0), |(p, w)| (p[0], p[1], w));
                                let hd = |n: &str| gh.as_deref().map_or(-1.0, |h| at(&g1, n).distance(at(h, n)));
                                log::debug!("bike55 trider {} speed {:.1} lean {:.1}: peg w {:.2} | L ankle->peg before {:.3} after {:.3} | R before {:.3} after {:.3} | hands->bars L {:.3} R {:.3} (no IK L {:.3} R {:.3})", b.name, b.sim.speed, b.sim.lean.to_degrees(), w, at(&g0, "L-Foot").distance(pl), at(&g1, "L-Foot").distance(pl), at(&g0, "R-Foot").distance(pr), at(&g1, "R-Foot").distance(pr), hd("L-Hand"), hd("R-Hand"), gh.as_deref().map_or(-1.0, |h| at(&g0, "L-Hand").distance(at(h, "L-Hand"))), gh.as_deref().map_or(-1.0, |h| at(&g0, "R-Hand").distance(at(h, "R-Hand"))));
                            }
                        }
                        let gl = sr_anim::sr2_pose::global_from_local(&a.rig, &local);
                        (sr_anim::sr2_pose::skin_matrices_mirror_x(&a.rig, &gl), pose.root)
                    };
                    ai.rider_m = b.sim.transform() * Mat4::from_translation(seat) * mirror_root(root); // bike43
                    ai.pals = self.rider_gpu.iter().map(|(_, slots)| slots.iter().map(|&s| pal.get(s as usize).copied().unwrap_or(Mat4::IDENTITY)).collect()).collect();
                }
            } else {
                ai.pals.clear();
            }
        }
    }

    /// bike45 API (biketraffic45): world matrix the NPC rider of bike `id` is drawn with (None = no rider).
    pub fn rider_m(&self, id: BikeId) -> Option<Mat4> {
        self.bikes.iter().find(|b| b.id == id)?.ai.as_ref().filter(|a| a.rider.is_some() && !a.pals.is_empty()).map(|a| a.rider_m)
    }
    /// bike45 API: last ridden bike the player took (bike id, NPC rider world matrix at that moment,
    /// Bikes clock s - compare with clock45()).
    pub fn jacked45(&self) -> Option<(BikeId, Mat4, f32)> {
        self.jacked45
    }
    pub fn clock45(&self) -> f32 {
        self.clock45
    }

    /// bike45: hook in app.rs after the combat pose: the player character plays this frame's SR2 rider
    /// pose (local rotations copied by bone-name hash onto the SR1 rig; translations = SR1 bind offset +
    /// the SR2 clip's offset from its own bind, same rule as sr_anim::sr2_retarget).
    pub(crate) fn player_pose45(&self, entities: &mut crate::entities::Entities) {
        let cur = self.player_local45.as_ref().map(|(l, m)| (l, m)).or(self.hold45.as_ref().map(|(l, m, _)| (l, m)));
        let Some((local, model)) = cur else { return };
        let Some(g) = self.sr1_global45(entities, local) else { return };
        // bike55: diagnostic 'bike55 fit' log (SR1 vs SR2 hand/foot positions) removed after RIDERIK55 was verified (job 6509).
        entities.override_player_pose(&g, *model);
    }

    /// bike45 retarget (split out by bike53): SR2 rider local TRS -> SR1 player rig-space pose.
    fn sr1_global45(&self, entities: &crate::entities::Entities, local: &[(glam::Quat, Vec3)]) -> Option<Vec<Mat4>> {
        let a = self.rider_assets.as_ref()?;
        let body = entities.player_body()?;
        let r1 = &body.ch.rig;
        let r2 = &a.rig;
        let l1: Vec<(glam::Quat, Vec3)> = r1.bones.iter().map(|b1| match r2.bones.iter().position(|b2| b2.name_hash == b1.name_hash) {
            Some(i) if i < local.len() => (local[i].0, b1.local_offset + (local[i].1 - r2.bones[i].local_offset)),
            _ => (glam::Quat::IDENTITY, b1.local_offset),
        }).collect();
        let mut l1 = l1;
        if sr_anim::sr2_rider::fit55() && riderik55_on() {
            fit55_ik(r1, &mut l1, r2, local, self.peg55, self.hands55.as_deref()); // bike55
        }
        Some(sr_anim::sr2_pose::global_from_local(r1, &l1))
    }

    /// bike53: app.rs hook (replaces the player_pose45 call): crash sequence pose (ragdoll / get-up), else bike45.
    /// bike124 (#115): retail SR2 engine loops (bike_snd124.rs) for the player's bike and the nearest running traffic bikes;
    /// the car radio plays while the player rides (sfx::bike_radio124).
    fn sound124(&mut self, player: &Player, dt: f32) {
        let mine = self.riding.filter(|_| self.crash53.is_none() && bike42_on());
        crate::sfx::set_bike_radio124(mine.is_some() && player.active);
        if !crate::bike_snd124::on() { return; }
        let thr = self.thr124;
        let list: Vec<crate::bike_snd124::BikeIn> = self.bikes.iter().enumerate().map(|(i, b)| crate::bike_snd124::BikeIn {
            id: b.id, kind: &b.name, pos: b.sim.position, speed: b.sim.speed, wheel_r: b.sim.params.wheel_radius,
            mine: Some(i) == mine,
            throttle: if Some(i) == mine { thr } else if b.sim.speed.abs() > 1.0 { 0.4 } else { 0.0 }, // GUESSED traffic throttle (stopped = idle)
            running: b.ai.is_some() && b.sim.ridden(),
        }).collect();
        let ear = player.position();
        self.snd124.frame(&list, ear, player.active || mine.is_some(), dt);
    }

    pub(crate) fn player_pose53(&mut self, entities: &mut crate::entities::Entities, ragdolls: &mut crate::ragdoll::Ragdolls, player: &mut Player, dt: f32) {
        self.sound124(player, dt); // bike124 (#115): engine audio + radio on bikes
        crate::bike_traffic::ragdoll53(ragdolls, player.physics_mut(), dt); // bike53: thrown traffic riders
        let Some(mut c) = self.crash53.take() else {
            self.player_pose45(entities);
            return;
        };
        if self.crash53_step(&mut c, entities, ragdolls, player, dt) {
            self.crash53 = Some(c);
        }
    }

    /// traffic124 CARHIT124 (#116): an AI car knocked the on-foot player down - run the bike53 crash sequence (physics
    /// ragdoll from this frame's body pose, retail gml1_fl_*_getup, chase camera) for him. false = not started.
    pub(crate) fn foot_crash124(&mut self, global: Vec<Mat4>, model: Mat4, vel: Vec3, player: &mut Player) -> bool {
        if !crash53_on() || self.crash53.is_some() || self.riding.is_some() || global.is_empty() { return false; }
        let fwd = Vec3::new(vel.x, 0.0, vel.z).normalize_or(Vec3::Z);
        self.crash53 = Some(Crash53 { phase: Crash53Phase::Start, t: 0.0, total: 0.0, vel, fwd, src: None, g124: Some(global), model, world: Vec::new(), from: Vec::new(), local_fwd: Vec3::Z, last_pel: None, safe188: model.w_axis.truncate() + Vec3::Y * 0.9, held188: false, pel_dt: 0.0, still: 0.0, focus: model.w_axis.truncate(), cam: None, look: None, yaw: 0.0, clip: String::new(), dur: 1.5 });
        player.set_in_vehicle(true);
        player.set_vehicle_body(Some((idle_anim53(0.0), model)));
        log::info!("traffic124 CARHIT124: player knocked down, launch {vel:.2?} -> crash53 ragdoll + get-up");
        true
    }

    /// act145 (#254): the player's body while he is down: (pelvis, still a ragdoll = not getting up yet).
    pub(crate) fn limp145(&self) -> Option<(Vec3, bool)> {
        let c = self.crash53.as_ref()?;
        Some((c.last_pel.unwrap_or(c.model.w_axis.truncate() + Vec3::Y * 0.9), c.phase != Crash53Phase::Getup))
    }

    /// bike53: one frame of the crash sequence; false = finished (player back on foot).
    fn crash53_step(&self, c: &mut Crash53, entities: &mut crate::entities::Entities, ragdolls: &mut crate::ragdoll::Ragdolls, player: &mut Player, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.1);
        c.total += dt;
        if !player.active {
            ragdolls.player_stop();
            crash53_end(c, player, false);
            return false;
        }
        let (pi, hi) = match entities.player_body().map(|b| (b.ch.rig.find("Pelvis"), b.ch.rig.find("Head"))) {
            Some((Some(p), Some(h))) => (p, h),
            _ => {
                crash53_end(c, player, false);
                return false;
            }
        };
        match c.phase {
            Crash53Phase::Start => {
                let (g, model) = if let Some(g) = c.g124.take() { (g, c.model) } else { // traffic124 CARHIT124: on-foot player hit by a car
                let Some((local, model)) = c.src.take() else { crash53_end(c, player, false); return false };
                let Some(g) = self.sr1_global45(entities, &local) else { crash53_end(c, player, false); return false };
                (g, model) };
                let ok = match entities.player_body() {
                    Some(body) => ragdolls.player_start(&body.ch.rig, player.physics_mut(), model, &g, c.vel * CRASH53_IMP),
                    None => false,
                };
                log::info!("bike53: player ragdoll {} at {:.2?} launch {:.2?}", if ok { "STARTED" } else { "FAILED -> old instant get-off" }, model.w_axis.truncate(), c.vel);
                if !ok {
                    crash53_end(c, player, false);
                    return false;
                }
                c.model = model;
                entities.override_player_pose(&g, model);
                c.phase = Crash53Phase::Rag;
                c.t = 0.0;
                true
            }
            Crash53Phase::Rag => {
                match ragdolls.player_pose(dt) {
                    Some(mut w) if w.len() > pi.max(hi) => {
                        if crate::veh_enter::eject188_on() { hold188(c, &mut w, pi, player.physics()); } // eject188
                        let pel = w[pi].w_axis.truncate();
                        if c.world.is_empty() {
                            c.local_fwd = w[pi].inverse().transform_vector3(c.fwd).normalize_or(Vec3::Z);
                        }
                        // speed over >= 0.1 s windows (a frame without a physics substep reads 0 m/s - job 6010 trace)
                        c.pel_dt += dt;
                        let v = c.last_pel.map_or(0.0, |l| (pel - l).length() / c.pel_dt.max(1e-4));
                        if c.last_pel.is_none() || c.pel_dt >= 0.1 {
                            c.still = if c.last_pel.is_some() && v < CRASH53_STILL_MPS { c.still + c.pel_dt } else { 0.0 };
                            c.last_pel = Some(pel);
                            c.pel_dt = 0.0;
                        }
                        c.focus = pel;
                        // bike53 (job 6003 c2_15..17: body vanished / drawn wrong while 5 m from the impact model):
                        // keep the body's model origin under the pelvis so culling / LOD see where the body is.
                        c.model.w_axis = (pel - Vec3::Y * 0.9).extend(1.0);
                        let g = crate::peds::rag_global(c.model, &w);
                        entities.override_player_pose(&g, c.model);
                        c.world = w;
                        let q = (c.t * 2.0) as i32;
                        c.t += dt;
                        if (c.t * 2.0) as i32 != q {
                            log::info!("bike53: ragdoll t {:.2} pelvis {pel:.2?} speed {v:.2} still {:.2}", c.t, c.still);
                        }
                        if c.t >= CRASH53_MAX_S || (c.t >= CRASH53_MIN_S && c.still >= CRASH53_STILL_S) {
                            ragdolls.player_stop();
                            self.crash53_getup(c, entities, player, pi, hi);
                        }
                        true
                    }
                    _ => {
                        log::warn!("bike53: player ragdoll gone after {:.2} s", c.t);
                        ragdolls.player_stop();
                        if c.world.len() > pi.max(hi) {
                            self.crash53_getup(c, entities, player, pi, hi);
                            true
                        } else {
                            crash53_end(c, player, false);
                            false
                        }
                    }
                }
            }
            Crash53Phase::Getup => {
                c.t += dt;
                let anim = stilwater_move::Animation { name: c.clip.clone(), time: c.t.min(c.dur), duration: c.dur, looping: false, blend: 0.0 };
                player.set_vehicle_body(Some((anim, c.model)));
                // entities sampled the get-up clip this frame (veh_body); fade in from the ragdoll's last pose
                let k = (c.t / CRASH53_XFADE).clamp(0.0, 1.0);
                let k = k * k * (3.0 - 2.0 * k);
                let pose = match entities.player_global() {
                    Some(g) if k < 1.0 && g.len() == c.from.len() => crate::entities::blend_global(&c.from, g, k),
                    Some(g) => g.to_vec(),
                    None => c.from.clone(),
                };
                entities.override_player_pose(&pose, c.model);
                c.focus = c.model.w_axis.truncate() + Vec3::Y * (0.3 + 0.6 * (c.t / c.dur).min(1.0));
                if c.t >= c.dur {
                    if let Some(p) = pose.get(pi) {
                        let pw = c.model.transform_point3(Vec3::new(-p.w_axis.x, p.w_axis.y, p.w_axis.z));
                        let o = c.model.w_axis.truncate();
                        log::info!("bike53: stood up after {:.2} s total, pelvis {:.2} m from the get-up origin (height {:.2})", c.total, Vec3::new(pw.x - o.x, 0.0, pw.z - o.z).length(), pw.y - o.y);
                    }
                    crash53_end(c, player, true);
                    return false;
                }
                true
            }
        }
    }

    /// bike53: ragdoll settled -> retail SR1 get-up clip (back / front, same rule as peds rag_settle).
    fn crash53_getup(&self, c: &mut Crash53, _entities: &crate::entities::Entities, player: &mut Player, pi: usize, hi: usize) {
        let w = &c.world;
        let pel = w[pi];
        let p = pel.w_axis.truncate();
        let p = if crate::veh_enter::eject188_on() { stand188(p, player.physics()) } else { p }; // eject188
        let head = w[hi].w_axis.truncate();
        let face_up = pel.transform_vector3(c.local_fwd).y >= 0.0;
        let along = Vec3::new(head.x - p.x, 0.0, head.z - p.z).normalize_or(c.fwd);
        // fell on the back = head behind the feet: the get-up ends facing away from the head
        let fwd = if face_up { -along } else { along };
        c.yaw = fwd.x.atan2(fwd.z);
        let gy = player.physics().raycast_static(p + Vec3::Y * 0.5, Vec3::NEG_Y, 4.0).map_or(p.y - 0.15, |h| h.point.y);
        c.model = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(c.yaw), Vec3::new(p.x, gy, p.z));
        c.from = crate::peds::rag_global(c.model, w);
        c.clip = (if face_up { "gml1_fl_bk_getup" } else { "gml1_fl_fr_getup" }).to_string();
        let info = crate::movement::clip_info().and_then(|ci| ci.clips.iter().find(|x| x.0 == c.clip).map(|x| x.1));
        c.dur = info.unwrap_or(1.5);
        log::info!("bike53: ragdoll settled after {:.2} s (still {:.2} s) pelvis {p:.2?} face_up {face_up} -> {} {:.2} s ({})", c.t, c.still, c.clip, c.dur, if info.is_some() { "loaded" } else { "NOT in the move clips" });
        let anim = stilwater_move::Animation { name: c.clip.clone(), time: 0.0, duration: c.dur, looping: false, blend: 0.0 };
        player.set_vehicle_body(Some((anim, c.model)));
        c.phase = Crash53Phase::Getup;
        c.t = 0.0;
    }

    pub(crate) fn nearest(&self, p: Vec3) -> Option<(usize, f32)> { // cars53: pub(crate) for F nearest-vehicle pick
        self.bikes.iter().enumerate().map(|(i, b)| (i, b.sim.position.distance(p))).min_by(|a, b| a.1.total_cmp(&b.1))
    }

    fn mount(&mut self, i: usize, player: &mut Player) {
        self.riding = Some(i);
        self.steer = 0.0;
        self.seat_t = 0.0;
        self.cam_yaw = None;
        self.bikes[i].sim.mount();
        // bike45: a bike with an NPC rider on it = hijack: retail pull clip + hand the rider over (jacked45)
        self.pull45 = false;
        if let Some(a) = self.bikes[i].ai.as_ref().filter(|a| a.rider.is_some()) {
            self.pull45 = pull45_on() && self.rider_assets.as_ref().is_some_and(|r| !r.pull_sets.is_empty());
            self.jacked45 = Some((self.bikes[i].id, a.rider_m, self.clock45));
            log::info!("bike45: HIJACK of ridden {} id {} at {:.1} m/s -> player pull clip {}", self.bikes[i].name, self.bikes[i].id, self.bikes[i].sim.speed, self.pull45);
        }
        self.bikes[i].ai = None; // a traffic motorbike taken by the player
        // bike53: get on from the side the player stands on (retail *_EntrR_* clips + CRSR_EntrR_Extct_Pull exist);
        // default ON (STILWATER_BIKE53_RSIDE=0 = always left, bike45). (f.z, 0, -f.x) = the bike's LEFT (bike44).
        let f = self.bikes[i].sim.forward();
        let left = !rside53_on() || (player.position() - self.bikes[i].sim.position).dot(Vec3::new(f.z, 0.0, -f.x)) >= 0.0;
        if rside53_on() {
            log::info!("bike53: mount from the {} side", if left { "LEFT" } else { "RIGHT" });
        }
        // bike124 (#115) PICKUP124: a bike lying on the ground -> retail pick-up clip (Enter Left/Right PickUp Near/Far) first,
        // the bike is lifted from the clip's 'pickup item' trigger (Anim_Files frame 19) to the clip end, then the plain mount.
        // near = the bike's top (seat / bars) lies toward the player (GUESSED meaning of Near/Far; STILWATER_BIKE124_PKSWAP=1 swaps).
        self.pick124 = None;
        let lean0 = self.bikes[i].sim.lean;
        let down = lean0.abs() > 0.6;
        if pickup124_on() && down && !self.pull45 && self.rider_assets.as_ref().is_some_and(|a| !a.pk124.is_empty()) {
            let top_left = lean0 > 0.0; // lean > 0 = top to the bike's LEFT (rotation_z(-lean), +X = left)
            let near = (top_left == left) != std::env::var("STILWATER_BIKE124_PKSWAP").is_ok_and(|v| v.trim() == "1");
            self.pick124 = Some((lean0, 0.0, near));
            log::info!("bike124: PICK UP {} lying on its {} (lean {:.0} deg), player on the {} -> pick-up {} clip", self.bikes[i].name, if top_left { "LEFT side (top to its left)" } else { "RIGHT side (top to its right)" }, lean0.to_degrees(), if left { "LEFT" } else { "RIGHT" }, if near { "NEAR" } else { "FAR" });
        }
        self.rider_state = Sr2RiderState::Mount { left };
        self.rider = self.rider_assets.as_ref().map(|_| Sr2Rider::new(Sr2RiderState::Mount { left }));
        player.set_in_vehicle(true);
        log::info!("bike42: got on {} ({:?}) at {:?}", self.bikes[i].name, self.bikes[i].sim.params.anim_set, self.bikes[i].sim.position);
    }

    fn dismount(&mut self, player: &mut Player) {
        self.peg55 = None; // bike55
        self.stop55 = None; // bike55
        self.pick124 = None; // bike124
        self.hands55 = None;
        let Some(i) = self.riding.take() else { return };
        self.leaving = false;
        let leave_at = self.leave_at.take(); // bike43: where the get-off clip put the rider
        self.rider = None;
        self.rider_draw = None;
        let last45 = self.player_local45.take(); // bike45
        self.hold45 = last45.filter(|_| leave_at.is_some() && matches!(self.rider_state, Sr2RiderState::Dismount { .. })).map(|(l, m)| (l, m, HOLD45));
        self.pull45 = false;
        let b = &mut self.bikes[i];
        let speed = b.sim.speed;
        b.sim.dismount();
        player.set_vehicle_body(None);
        let f = b.sim.forward();
        let right = Vec3::new(-f.z, 0.0, f.x) * -1.0; // bike44: this is the bike's LEFT (= +X bike space); instant jump-off lands left like SR2
        let side = leave_at.map_or(b.sim.position + right * 0.9, |p| Vec3::new(p.x, b.sim.position.y, p.z)) + Vec3::Y * 1.2;
        // eject188: riding along a wall, the spot beside the bike can be behind it
        let side = if crate::veh_enter::eject188_on() {
            let ph = player.physics();
            crate::veh_enter::sweep188(b.sim.position, side - Vec3::Y * 1.2, &|o, d, m| ph.raycast_walls152(o, d, m).map(|h| (h.distance, h.normal))) + Vec3::Y * 1.2
        } else { side };
        let feet = player.physics().raycast_static(side, Vec3::NEG_Y, 4.0).map_or(b.sim.position, |g| g.point + Vec3::Y * 0.05);
        player.place(feet, (-f.x).atan2(-f.z));
        player.set_in_vehicle(false);
        let left = Vec3::new(f.z, 0.0, -f.x); // bike44: left of forward (Y up, right = f x up)
        let side_m = (feet - b.sim.position).dot(left);
        log::info!("bike42: got off {} at {speed:.1} m/s -> {:?} | bike44: player {:.2} m to the {} (anim end {})", b.name, b.sim.state, side_m.abs(), if side_m >= 0.0 { "LEFT" } else { "RIGHT" }, leave_at.is_some());
    }

    /// bike44: step the world bikes (traffic / external bike_traffic.rs / falling) when frame() did not
    /// run this tick: player in a car (app.rs skips frame), fly camera (!player.active), cutscene.
    /// Called every tick from app.rs after bike_traffic::frame; a no-op when frame() already stepped.
    pub fn step_world(&mut self, dt: f32, focus: Vec3, physics: &PhysicsWorld, traffic: Option<&crate::traffic::TrafficRuntime>) {
        if !bike42_on() || std::mem::take(&mut self.stepped) {
            return;
        }
        if let Some(t) = traffic.filter(|t| t.enabled) {
            self.traffic(t, focus, dt, physics);
        }
        let ground = PhysGround(physics);
        let riding = self.riding;
        for (i, b) in self.bikes.iter_mut().enumerate() {
            if Some(i) == riding {
                continue;
            }
            let active = b.ai.is_some() || b.sim.speed.abs() > 0.01 || matches!(b.sim.state, BikeState::Falling);
            if !active {
                continue;
            }
            let c = b.ai.as_ref().map(|_| ai_ctl(b, traffic, focus)).unwrap_or_default();
            for e in b.sim.step(dt, c, &ground) {
                if let BikeEvent::FellOver = e {
                    log::info!("bike42: {} fell over at {:?}", b.name, b.sim.position);
                }
            }
        }
        self.log_t += dt;
        if self.log_t > 2.0 {
            self.log_t = 0.0;
            let moving = self.bikes.iter().filter(|b| b.ai.is_some() && b.sim.speed > 0.5).count();
            log::info!("bike44: world step (player off-bike frame skipped): {} bikes, {moving} moving", self.bikes.len());
        }
    }

    /// One frame: tables, demo spawn, enter/exit, ride controls, physics of every bike, camera, rider.
    pub fn frame(&mut self, keys: &HashSet<KeyCode>, dt: f32, camera: &mut FlyCamera, player: &mut Player, renderer: &mut Renderer, traffic: Option<&crate::traffic::TrafficRuntime>) {
        if !bike42_on() {
            return;
        }
        self.clock45 += dt; // bike45
        if let Some(h) = self.hold45.as_mut() {
            h.2 -= dt;
            if h.2 <= 0.0 || self.riding.is_some() {
                self.hold45 = None;
            }
        }
        if let Some(rx) = &self.rx
            && let Ok(m) = rx.try_recv()
        {
            for b in &mut self.bikes {
                if let Some(p) = m.get(&b.name) {
                    let (wb, r) = (b.sim.params.wheelbase, b.sim.params.wheel_radius);
                    b.sim.params = BikeParams { wheelbase: wb, wheel_radius: r, ..p.clone() };
                }
            }
            self.params = Some(m);
            self.rx = None;
        }
        if let Some(rx) = &self.paint_rx
            && let Ok(m) = rx.try_recv()
        {
            self.paints = m; // bike44
            self.paint_rx = None;
            for b in &mut self.bikes {
                if let Some(c) = pick_paint(&self.paints, &b.name, b.id) {
                    b.paint = c;
                }
            }
        }
        if self.model.is_none() {
            self.model = stub_model(renderer);
        }
        // One real bike body upload per frame.
        if let Some(rx) = &self.mesh_rx
            && let Ok((name, mut d)) = rx.try_recv()
        {
            let (align, front, wb, r) = bike_align(&d.car);
            let seat = d.car.locators.iter().find(|l| l.name.eq_ignore_ascii_case("driver")).map(|l| align.transform_point3(Vec3::from(l.position)));
            let peg = |n: &str| d.car.locators.iter().find(|l| l.name.eq_ignore_ascii_case(n)).map(|l| align.transform_point3(Vec3::from(l.position)));
            let pegs55 = peg("driver_l_foot").zip(peg("driver_r_foot")).map(|(l, r)| [l, r]); // bike55
            let front = d.car.wheels.iter().zip(front.iter().chain(std::iter::repeat(&false))).map(|(_, f)| *f).collect();
            if let Some(models) = crate::drive::upload(renderer, &mut d) {
                log::info!("bike42: uploaded {name} body ({} wheel models) wheelbase {wb:.2} wheel r {r:.2}", models.wheels.len());
                for b in self.bikes.iter_mut().filter(|b| b.name == name) {
                    b.sim.params.wheelbase = wb;
                    b.sim.params.wheel_radius = r;
                }
                self.meshes.insert(name, BikeMesh { models, align, front, wheelbase: wb, wheel_radius: r, seat, pegs55 });
            }
        }
        if let Some(rx) = &self.rider_rx
            && let Ok(a) = rx.try_recv()
        {
            self.rider_rx = None;
            match a {
                Some(mut a) => {
                    // bike43: textured upload via sr2peds43 upload_body (keeps the CpuBody's LOD0 parts only)
                    let real = !a.body.textures.is_empty();
                    if real {
                        let mut b = std::mem::replace(&mut a.body, crate::sr2_peds::stub_body(&a.rig, "bike43_none", [1.0; 3]));
                        b.lods.truncate(1);
                        if let Some(g) = crate::sr2_peds::upload_body(renderer, b) {
                            for part in g.lods.into_iter().next().into_iter().flatten() {
                                self.rider_gpu.push((part.model, part.slots));
                            }
                        }
                    }
                    for p in a.body.lods.first().into_iter().flatten().filter(|_| !real) {
                        for (k, (verts, idx, draws, slots)) in crate::sr2_peds::split_part(p, sr_render::MAX_BONES).into_iter().enumerate() {
                            let draws: Vec<EntityDraw> = draws.iter().map(|d| EntityDraw { first: d.first, count: d.count, shade: d.shade, tint: d.tint, ..Default::default() }).collect();
                            if let Some(m) = renderer.upload_skinned(&format!("bike42_rider:{k}"), bytemuck::cast_slice(&verts), &idx, &draws) {
                                self.rider_gpu.push((m, slots));
                            }
                        }
                    }
                    log::info!("bike42: SR2 rider ready ({} chunks)", self.rider_gpu.len());
                    self.rider_assets = Some(a);
                }
                None => log::warn!("bike42: SR2 rider assets not found - seated SR1 clip stub"),
            }
        }
        if !player.active {
            if self.riding.is_some() {
                self.dismount(player);
            }
            return;
        }
        if !self.demo_done && player.ready() && !player.in_vehicle() && self.params.is_some() {
            self.demo_done = true;
        }
        if self.demo_done && (std::env::var("STILWATER_BIKE43_DEMO").is_ok_and(|v| v.trim() == "1") || auto_mode().is_some()) && !self.demo_row_done {
            self.demo_row_done = true; // bike43: parked row only with STILWATER_BIKE43_DEMO=1 (or a QA _AUTO mode)
            let p = player.position();
            let fy = player.facing(); // 0 = -Z
            let fwd = Vec3::new(-fy.sin(), 0.0, -fy.cos());
            let right = Vec3::new(-fwd.z, 0.0, fwd.x);
            let yaw = fwd.x.atan2(fwd.z) + std::f32::consts::FRAC_PI_2; // side-on to the player
            let yaw = yaw + if std::env::var("STILWATER_BIKE53_QA_FLIP").is_ok_and(|v| v.trim() == "1") { std::f32::consts::PI } else { 0.0 }; // bike53 QA: row turned round (player on the other side)
            for (k, name) in SR2_BIKES.iter().enumerate() {
                let at = p + fwd * 4.0 + right * ((k as f32 - 4.0) * 2.2);
                let g = player.physics().raycast_static(at + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map_or(at, |h| h.point);
                self.spawn(name, g, yaw);
            }
            log::info!("bike42: parked {} SR2 bikes in front of the player at {p:?}", SR2_BIKES.len());
        }
        // QA auto ride.
        let auto = auto_mode();
        let mut auto_ctl = None;
        // bike53: wheelie / stoppie lean input (STILWATER_BIKEWHEELIE53=1). Retail PC actions 'Lean Backward' /
        // 'Lean Forward' exist, default keys NOT FOUND -> GUESSED Left Shift = lean back, Left Ctrl = lean forward.
        let mut trick53 = if wheelie53_on() { keys.contains(&KeyCode::ShiftLeft) as i32 as f32 - keys.contains(&KeyCode::ControlLeft) as i32 as f32 } else { 0.0 };
        if let Some(mode) = auto.as_deref() {
            if self.demo_done { self.auto_t += dt; }
            let delay = std::env::var("STILWATER_BIKE42_AUTO_DELAY").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(2.0);
            if mode == "pickup124" && !self.qa124_knocked && self.auto_t > delay - 1.5 && let Some((i, _)) = self.nearest(player.position()) {
                // bike124 QA: the nearest bike lies on its side (STILWATER_BIKE124_QA_LEAN=+1 top left / -1 top right), F 1.5 s later
                self.qa124_knocked = true;
                let sg = std::env::var("STILWATER_BIKE124_QA_LEAN").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0).signum();
                let b = &mut self.bikes[i].sim;
                b.state = BikeState::Down;
                b.lean = sr_vehicle::bike::DOWN_LEAN * sg;
                b.speed = 0.0;
                log::info!("bike124 QA pickup124: {} knocked over (lean {:.0} deg)", self.bikes[i].name, (sr_vehicle::bike::DOWN_LEAN * sg).to_degrees());
            }
            if self.riding.is_none() && self.auto_t > delay && self.auto_t < delay + 0.5 && !player.in_vehicle() {
                // bike55 QA: STILWATER_BIKE55_QA_BIKE=<name> mounts that bike of the demo row instead of the nearest
                let pick = std::env::var("STILWATER_BIKE55_QA_BIKE").ok().and_then(|n| self.bikes.iter().position(|b| b.name.eq_ignore_ascii_case(n.trim()) && b.ai.is_none()));
                if let Some(i) = pick {
                    self.mount(i, player);
                } else if let Some((i, _)) = self.nearest(player.position()) {
                    self.mount(i, player);
                }
            }
            let t = self.auto_t - delay - 0.5;
            if self.riding.is_some() && t > 0.0 {
                if mode == "pickup124" {
                    auto_ctl = Some(BikeControls { throttle: if t > 6.0 { 0.3 } else { 0.0 }, brake: 0.0, steer: 0.0 }); // bike124 QA: pick up, sit, ride off slowly
                } else if mode == "fall" && t > 4.0 {
                    self.dismount(player);
                } else if mode == "crashr" {
                    // bike44: QA - ride straight 2.5 s, then a car "hits" from the bike's right (push to its left) -> expect it falls LEFT
                    auto_ctl = Some(BikeControls { throttle: 0.5, brake: 0.0, steer: 0.0 });
                    if t > 2.5 && let Some(i) = self.riding {
                        let (id, f) = (self.bikes[i].id, self.bikes[i].sim.forward());
                        self.crash(id, Vec3::new(f.z, 0.0, -f.x), 8.0);
                    }
                } else if mode == "wheelie55" {
                    // bike55 QA: 1.5-4 s wheelie, 5-6.5 s stoppie (lean forward + brake), on the road (wheelie53 left it at t 8)
                    let (thr, br, tr) = if t < 1.5 { (0.6, 0.0, 0.0) } else if t < 4.0 { (0.3, 0.0, 1.0) } else if t < 5.0 { (0.5, 0.0, 0.0) } else if t < 6.5 { (0.0, 0.4, -1.0) } else { (0.0, 0.3, 0.0) };
                    auto_ctl = Some(BikeControls { throttle: thr, brake: br, steer: 0.0 });
                    trick53 = tr;
                    self.qa55_log -= dt;
                    if self.qa55_log <= 0.0 && let Some(i) = self.riding {
                        self.qa55_log = 0.25;
                        let s = &self.bikes[i].sim;
                        log::info!("bike55 qa wheelie55: t {t:.2} speed {:.1} trick {:.1} deg input {tr} state {:?} pos ({:.1},{:.2},{:.1})", s.speed, s.trick_pitch.to_degrees(), s.state, s.position.x, s.position.y, s.position.z);
                    }
                } else if mode == "wheelie53" {
                    // bike53 QA: ride; 2-5 s lean back (wheelie); 7-9 s lean forward + brake (stoppie)
                    let (thr, br, tr) = if t < 3.0 { (0.45, 0.0, 0.0) } else if t < 6.0 { (0.3, 0.0, 1.0) } else if t < 8.0 { (0.5, 0.0, 0.0) } else if t < 10.0 { (0.0, 0.4, -1.0) } else { (0.0, 0.0, 0.0) };
                    auto_ctl = Some(BikeControls { throttle: thr, brake: br, steer: 0.0 });
                    if wheelie53_on() { trick53 = tr; }
                } else if mode == "drop53" {
                    // bike53 QA: ride, then the bike is lifted STILWATER_BIKE53_QA_DROP m (default 6) once -> falls -> landing
                    static DROPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    auto_ctl = Some(BikeControls { throttle: 0.6, brake: 0.0, steer: 0.0 });
                    if t > 2.5 && let Some(i) = self.riding && !DROPPED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        let h = std::env::var("STILWATER_BIKE53_QA_DROP").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(6.0);
                        self.bikes[i].sim.position.y += h;
                        log::info!("bike53 QA drop53: bike lifted {h:.1} m at {:.1} m/s", self.bikes[i].sim.speed);
                    }
                } else if mode == "back53" {
                    // bike53 QA (BIKECAM53): back to the nearest wall 1-12 m away, ride slowly away from it -> the chase
                    // camera starts behind the wall (pulled in) and eases out to 5 m
                    static AIMED_B: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if let Some(i) = self.riding && !AIMED_B.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        let o = self.bikes[i].sim.position + Vec3::Y * 1.3;
                        let mut best: Option<(f32, f32)> = None;
                        for k in 0..72 {
                            let a = k as f32 * std::f32::consts::TAU / 72.0;
                            let dir = Vec3::new(a.sin(), 0.0, a.cos());
                            let side = Vec3::new(dir.z, 0.0, -dir.x) * 0.8;
                            // a real wall: rays 0.8 m to each side hit it too at about the same distance (not a tree trunk / pole)
                            let wide = |d: f32| [side, -side].iter().all(|o2| player.physics().raycast_static(o + *o2, dir, 22.0).is_some_and(|h2| (h2.distance - d).abs() < 0.5));
                            if let Some(h) = player.physics().raycast_static(o, dir, 20.0)
                                && h.distance > 1.0 && h.normal.y.abs() < 0.6 && best.is_none_or(|b| h.distance < b.0) && wide(h.distance)
                            {
                                best = Some((h.distance, a));
                            }
                        }
                        if let Some((d, a)) = best {
                            self.bikes[i].sim.yaw = a + std::f32::consts::PI;
                            self.bikes[i].sim.position += Vec3::new(a.sin(), 0.0, a.cos()) * (d - 2.5).max(0.0); // wall 2.5 m behind
                            self.cam_yaw = None;
                            log::info!("bike53 QA back53: wall {d:.1} m behind the bike");
                        }
                    }
                    auto_ctl = Some(BikeControls { throttle: if t > 2.0 { 0.25 } else { 0.0 }, brake: 0.0, steer: 0.0 });
                } else if mode == "wall53" {
                    // bike53 QA: aim at the nearest wall 15-45 m away, full throttle straight -> wall crash (BikeEvent::Crash)
                    static AIMED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if let Some(i) = self.riding && !AIMED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        let o = self.bikes[i].sim.position + Vec3::Y * 0.6;
                        let mut best: Option<(f32, f32)> = None;
                        for k in 0..72 {
                            let a = k as f32 * std::f32::consts::TAU / 72.0;
                            if let Some(h) = player.physics().raycast_static(o, Vec3::new(a.sin(), 0.0, a.cos()), 45.0)
                                && h.distance > 15.0 && h.normal.y.abs() < 0.6 && best.is_none_or(|b| h.distance < b.0)
                            {
                                best = Some((h.distance, a));
                            }
                        }
                        if let Some((d, a)) = best {
                            self.bikes[i].sim.yaw = a;
                            log::info!("bike53 QA wall53: aimed at a wall {d:.1} m away (yaw {:.0} deg)", a.to_degrees());
                        }
                    }
                    auto_ctl = Some(BikeControls { throttle: 1.0, brake: 0.0, steer: 0.0 });
                } else if mode == "off" {
                    // bike43: ride 3 s, brake to a stop, then the animated get-off (F)
                    let spd = self.riding.map_or(0.0, |i| self.bikes[i].sim.speed.abs());
                    auto_ctl = Some(BikeControls { throttle: if t < 3.0 { 0.5 } else { 0.0 }, brake: if t < 3.0 { 0.0 } else { 1.0 }, steer: 0.0 });
                    if t > 3.0 && spd < 0.3 && !self.leaving {
                        self.toggle = true;
                    }
                } else if mode == "slalom55" || mode == "fit55" {
                    // bike55 QA: keyboard-like driver (A/D bang-bang through the real key ramp). slalom55: heading target
                    // +-20 deg around the start heading, switching every 1.5 s, throttle to ~15 m/s (STILWATER_BIKE55_QA_SPEED).
                    // fit55 (rider-fit shots): 0-3 s straight, 3-4.5 full left, 6-7.5 full right (straight between), 9+ s brake to a stop.
                    let i = self.riding.unwrap_or(0);
                    let b = &self.bikes[i].sim;
                    let h0 = *self.qa55_h0.get_or_insert(b.yaw);
                    let vt = std::env::var("STILWATER_BIKE55_QA_SPEED").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(if mode == "fit55" { 6.0 } else { 15.0 });
                    let (want, brk) = if mode == "slalom55" {
                        let tgt = if t < 3.0 { 0.0 } else if (((t - 3.0) / 1.5) as i32) % 2 == 0 { 20f32.to_radians() } else { -20f32.to_radians() };
                        let e = (tgt - (b.yaw - h0) + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                        (if e > 0.035 { 1.0 } else if e < -0.035 { -1.0 } else { 0.0 }, false)
                    } else if t < 3.0 || (4.5..6.0).contains(&t) || (7.5..9.0).contains(&t) { (0.0, false) } else if t < 4.5 { (1.0, false) } else if t < 7.5 { (-1.0, false) } else { (0.0, true) }; // bike55: S-curve (fit55 shots)
                    self.qa55_st = sr_vehicle::bike::key_steer55(self.qa55_st, want, dt, sr_vehicle::bike::steer55_default());
                    let dv = vt - b.speed;
                    auto_ctl = Some(BikeControls { throttle: if brk { 0.0 } else { (dv * 0.5).clamp(0.0, 1.0) }, brake: if brk { 1.0 } else { (-dv * 0.3).clamp(0.0, 1.0) }, steer: self.qa55_st });
                    self.qa55_log += dt;
                    if self.qa55_log >= 0.1 {
                        self.qa55_log = 0.0;
                        log::info!("bike55 qa {mode}: t {t:.1} speed {:.1} heading {:.1} deg yaw_rate {:.1} deg/s lean {:.1} deg steer_in {:.2} key {want}", b.speed, (b.yaw - h0).to_degrees(), b.yaw_rate.to_degrees(), b.lean.to_degrees(), self.qa55_st);
                    }
                } else if mode == "vehspd127" {
                    // drive127 QA (#122): put the ridden bike at the STILWATER_VEHSPD127_QA start (heading to the first
                    // waypoint), full throttle from t 1 s along the waypoints, 'drive127 qa bike' speed log.
                    static Q127: std::sync::Mutex<Option<crate::vehspd127::Qa127>> = std::sync::Mutex::new(None);
                    static PLACED127: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if let Some(i) = self.riding {
                        let mut g = Q127.lock().unwrap_or_else(|e| e.into_inner());
                        if !PLACED127.swap(true, std::sync::atomic::Ordering::Relaxed) && let Some(q) = crate::vehspd127::parse() {
                            let gp = player.physics().raycast_static(q.start + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0).map_or(q.start, |h| h.point);
                            let b = &mut self.bikes[i].sim;
                            b.position = gp;
                            b.yaw = q.yaw0();
                            b.speed = 0.0;
                            self.cam_yaw = None;
                            log::info!("drive127 qa bike: {} placed at {gp:.1?} yaw {:.1} deg (qa name {})", self.bikes[i].name, q.yaw0().to_degrees(), q.name);
                            *g = Some(q);
                        }
                        let b = &self.bikes[i].sim;
                        let (pos, yaw, sp) = (b.position, b.yaw, b.speed);
                        let st = match g.as_mut() {
                            Some(q) if t > 1.0 => { let s = q.steer(pos, yaw).unwrap_or(0.0); q.tick(dt, "bike", pos, sp, 0, 0.0); s }
                            _ => 0.0,
                        };
                        auto_ctl = Some(BikeControls { throttle: if t > 1.0 { 1.0 } else { 0.0 }, brake: 0.0, steer: st });
                    }
                } else if mode == "left" || mode == "right" {
                    // bike43: steady turn for the lean-sign shots (steer > 0 = left)
                    let sg = if mode == "left" { 1.0 } else { -1.0 };
                    auto_ctl = Some(BikeControls { throttle: if t < 2.5 { 0.6 } else { 0.15 }, brake: 0.0, steer: if t > 2.0 { 0.3 * sg } else { 0.0 } });
                } else {
                    auto_ctl = Some(BikeControls { throttle: if t < 6.0 { 0.7 } else { 0.0 }, brake: 0.0, steer: (t * 0.9).sin() * if t > 1.5 { 0.35 } else { 0.0 } });
                }
            }
        }
        if std::mem::take(&mut self.toggle) {
            if let Some(i) = self.riding {
                // bike43: slow + SR2 rider -> play the retail get-off clip first (STILWATER_BIKE43_ANIMOFF=0 = instant)
                let anim_off = std::env::var("STILWATER_BIKE43_ANIMOFF").map_or(true, |v| v.trim() != "0");
                if anim_off && self.rider.is_some() && self.bikes[i].sim.speed.abs() < 3.0 && matches!(self.rider_state, Sr2RiderState::Ride) {
                    if !self.leaving {
                        self.leaving = true;
                        self.rider_state = Sr2RiderState::Dismount { left: true };
                        log::info!("bike43: get-off clip started on {}", self.bikes[i].name);
                    }
                } else {
                    self.dismount(player);
                }
            } else if let Some((i, d)) = self.nearest(player.position())
                && d < ENTER_RADIUS
            {
                self.mount(i, player);
            }
        }
        // Controls.
        let k = |c: KeyCode| keys.contains(&c);
        let axis = |a: bool, b: bool| a as i32 as f32 - b as i32 as f32;
        let want_steer = axis(k(KeyCode::KeyA) || k(KeyCode::ArrowLeft), k(KeyCode::KeyD) || k(KeyCode::ArrowRight));
        // bike55: shared key ramp (sr_vehicle::bike::key_steer55); analog stick (app.rs sets pad55 from drive.pad_steer35)
        // steers proportionally instead of being turned into A/D keys at 30 % deflection.
        let s55 = sr_vehicle::bike::steer55_default();
        match self.pad55.filter(|s| s55 && s.abs() > 0.01) {
            Some(x) => self.steer = crate::sr1fix57::bike_pad58(x), // sr1polish58 PADDZ58: no 2nd dead zone on the already dead-zoned stick
            None => self.steer = sr_vehicle::bike::key_steer55(self.steer, want_steer, dt, s55),
        }
        let ctl = if self.leaving { Some(BikeControls { throttle: 0.0, brake: 1.0, steer: 0.0 }) } else { auto_ctl }; // bike43
        let ctl = ctl.unwrap_or(BikeControls {
            throttle: axis(k(KeyCode::KeyW) || k(KeyCode::ArrowUp), k(KeyCode::KeyS) || k(KeyCode::ArrowDown)),
            brake: if k(KeyCode::Space) { 1.0 } else { 0.0 },
            steer: self.steer,
        });
        self.thr124 = ctl.throttle.max(0.0); // bike124: engine sound rpm
        // Traffic motorbikes: spawn / despawn / steer.
        let pp = player.position();
        if let Some(t) = traffic.filter(|t| t.enabled && player.ready()) {
            self.traffic(t, pp, dt, player.physics());
        }
        // Physics (bikes far from the player sleep).
        let mut crash = if std::mem::take(&mut self.crash_pending) { Some(0.0) } else { None }; // bike43: Bikes::crash on the player bike
        self.stepped = true; // bike44
        {
            let ground = PhysGround(player.physics());
            let mounting = self.rider.is_some() && matches!(self.rider_state, Sr2RiderState::Mount { .. });
            for (i, b) in self.bikes.iter_mut().enumerate() {
                let active = Some(i) == self.riding || b.ai.is_some() || b.sim.speed.abs() > 0.01 || matches!(b.sim.state, BikeState::Falling);
                if !active && b.sim.position.distance(pp) > 5.0 {
                    continue;
                }
                b.sim.trick_input = if Some(i) == self.riding && !mounting { trick53 } else { 0.0 }; // bike53
                if Some(i) == self.riding { b.sim.stop_lean55 = self.stop55.filter(|_| stoplean55_on()).unwrap_or(sr_vehicle::bike::STOP_LEAN55); } // bike55
                let c = if Some(i) == self.riding && !mounting { ctl } else if Some(i) == self.riding && self.pull45 { BikeControls { throttle: 0.0, brake: 1.0, steer: 0.0 } } else { b.ai.as_ref().map(|_| ai_ctl(b, traffic, pp)).unwrap_or_default() }; // bike45: the hijacked bike brakes during the pull (GUESSED)
                for e in b.sim.step(dt, c, &ground) {
                    match e {
                        BikeEvent::Crash(s) if Some(i) == self.riding => crash = Some(s),
                        // bike53: hard landing throws the rider (GUESSED threshold, retail NOT FOUND - cx5 sr2_bike_thrown53)
                        BikeEvent::Landed(vy, gs) if Some(i) == self.riding && crash53_on() && land53_on() => {
                            if vy >= CRASH53_LAND_MPS {
                                log::info!("bike53: HARD LANDING {vy:.1} m/s down ({gs:.1} m/s along) -> rider thrown");
                                self.hit53 = Some(b.sim.forward() * gs.max(0.0) * 0.8);
                                b.sim.state = BikeState::Falling;
                                if b.sim.lean.abs() < 0.05 { b.sim.lean = 0.05; }
                                crash = Some(vy);
                            } else if vy > 4.0 {
                                log::info!("bike53: landed {vy:.1} m/s down (< {CRASH53_LAND_MPS} m/s: rider stays on)");
                            }
                        }
                        BikeEvent::FellOver => log::info!("bike42: {} fell over at {:?}", b.name, b.sim.position),
                        _ => {}
                    }
                }
            }
        }
        // bike124 PICKUP124: the fallen bike is lifted by the pick-up clip (held down before the 'pickup item' trigger, then
        // eased upright to the clip end; GUESSED curve), not snapped up by the ridden balance.
        if let (Some((l0, k, _)), Some(i)) = (self.pick124, self.riding) {
            let dur = self.rider_assets.as_ref().and_then(|a| a.pk124.values().next()).and_then(|s| s.get(sr_anim::sr2_rider::Sr2RiderClip::MountL)).map_or(1.5, |c| c.duration());
            let k0 = (PICKUP124_TRIGGER_S / dur.max(0.1)).min(0.9);
            let u = ((k - k0) / (1.0 - k0)).clamp(0.0, 1.0);
            let b = &mut self.bikes[i].sim;
            b.lean = l0 * (1.0 - u * u * (3.0 - 2.0 * u));
            b.speed = 0.0;
        }
        // bike53: the player's bike vs cars (traffic AI cars + physics cars). The sim's wall ray sees only the
        // static world, so the bike drove through cars. Closing speed >= CRASH_SPEED (8 m/s, GUESSED - retail
        // threshold NOT FOUND, cx5_bike53_sr2_bike_crash53) = crash, rider thrown; slower = the bike stops (bump).
        if crash53_on() && crash.is_none() && let Some(i) = self.riding && matches!(self.rider_state, Sr2RiderState::Ride) {
            if let Some((dir, closing)) = car_hit53(&self.bikes[i].sim, traffic, player.physics()) {
                let id = self.bikes[i].id;
                if closing >= sr_vehicle::bike::CRASH_SPEED {
                    log::info!("bike53: player bike hit a car at {closing:.1} m/s closing -> crash");
                    self.crash(id, dir, closing);
                    self.crash_pending = false;
                    crash = Some(closing);
                } else if closing > 0.3 {
                    self.bikes[i].sim.speed = 0.0; // bump: stop at the car (GUESSED)
                }
            }
        }
        if let Some(s) = crash {
            log::info!("bike42: CRASH at {s:.1} m/s - rider thrown off (GUESSED, no ragdoll yet)");
            if let Some(i) = self.riding {
                // bike53: launch velocity (wall: impact speed s along the bike; car: Bikes::crash hit53) + up (GUESSED)
                let f53 = self.bikes[i].sim.forward();
                let vel53 = self.hit53.take().unwrap_or(f53 * s) + Vec3::Y * CRASH53_UP;
                if crash53_on() && let Some(src) = self.player_local45.clone() {
                    log::info!("bike53: CRASH -> player thrown, launch {vel53:.2?} ({:.1} m/s)", vel53.length());
                    self.crash53 = Some(Crash53 { phase: Crash53Phase::Start, t: 0.0, total: 0.0, vel: vel53, fwd: f53, src: Some(src.clone()), g124: None, model: src.1, world: Vec::new(), from: Vec::new(), local_fwd: Vec3::Z, last_pel: None, safe188: src.1.w_axis.truncate() + Vec3::Y * 0.3, held188: false, pel_dt: 0.0, still: 0.0, focus: src.1.w_axis.truncate(), cam: None, look: None, yaw: 0.0, clip: String::new(), dur: 1.5 });
                }
                if let Some(d) = self.throw_dir.take() {
                    // bike44: hit by a car -> rider lands 1.8 m along the push, clear of the falling bike (GUESSED distance)
                    self.leave_at = Some(self.bikes[i].sim.position + Vec3::new(d.x, 0.0, d.z).normalize_or_zero() * 1.8);
                }
                self.dismount(player);
                // Thrown off: the bike goes down too (GUESSED).
                let b = &mut self.bikes[i].sim;
                b.state = BikeState::Falling;
                if b.lean.abs() < 0.05 { b.lean = 0.05; }
                if let Some(c) = self.crash53.as_ref() {
                    // bike53: the crash sequence owns the body: no walking, drawn at the rider transform until the ragdoll takes over
                    player.set_in_vehicle(true);
                    player.set_vehicle_body(Some((idle_anim53(0.0), c.model)));
                    // the bike keeps sliding (GUESSED: at least 60% of its pre-crash speed when the wall did not stop it)
                }
            }
        }
        self.hit53 = None;
        if let Some(c) = self.crash53.as_mut() {
            c.camera(camera, dt, player.physics()); // bike53: follow the thrown body
            return;
        }
        if self.leave_at.is_some() {
            self.dismount(player); // bike43: get-off clip finished last frame
        }
        let Some(i) = self.riding else { return };
        let b = &self.bikes[i];
        let m = b.sim.transform();
        // Streaming + minimap follow the bike.
        player.place(b.sim.position, (-b.sim.forward().x).atan2(-b.sim.forward().z));
        // SR2 rider (sr2rig42 sr2_rider): mount clip, then ride clips chosen by speed / lean.
        self.rider_draw = None;
        self.player_local45 = None;
        if let (Some(a), Some(r)) = (self.rider_assets.as_ref(), self.rider.as_mut()) {
            let fam = b.sim.params.anim_set.as_deref().and_then(Sr2BikeFamily::for_anim_set).unwrap_or_else(|| Sr2BikeFamily::for_vehicle(&b.name));
            let pick = self.pick124.filter(|_| matches!(self.rider_state, Sr2RiderState::Mount { .. })); // bike124
            let pulling = (self.pull45 || pick.is_some()) && matches!(self.rider_state, Sr2RiderState::Mount { .. }); // bike45 (+ bike124 pick-up: same chain)
            if let Some(set) = if let Some(p) = pick { a.pk124.get(&(fam, p.2)) } else if pulling { a.pull_sets.get(&fam) } else { a.sets.get(&fam) } {
                let want = self.rider_state;
                // lean > 0 = left; rider_pose -1 = TrnL (sign vs side NOT SEEN by sr2rig42 - GUESSED).
                let rest55 = if stoplean55_on() && b.sim.steer55 && b.sim.grounded { let still = 1.0 - (b.sim.speed.abs() / 1.5).clamp(0.0, 1.0); b.sim.stop_lean55 * still * still } else { 0.0 }; // bike55 STOPLEAN55: the stopped rest lean is not a turn (no TrnL torso roll; job 6517 the turn blend lifted the down foot -> lean ran to the 15 deg clamp)
                let lean = ((b.sim.lean - rest55) / b.sim.params.max_lean.max(1e-3)).clamp(-1.0, 1.0); let lean = if sr_anim::sr2_rider::fit55() { -lean } else { lean }; // bike55: cruiser lean clips (RIDERFIT55): TrnL leans the torso to the rider's left (probe 6506 head x -0.24) -> left lean = TrnL = -1 | bike43: sign flipped - shots lean2_l/r showed the rider hanging OUTSIDE the turn with the old sign
                // bike45: pose once, then either the SR2 rider palette or the player character (player_pose45)
                r.stunt = b.sim.trick_pitch / b.sim.wheelie.balance.max(0.1); // bike53: wheelie / endo rider loop
                let pose = r.rider_pose(set, &a.rig, want, if pick.is_some() { 0.0 } else { lean }, b.sim.speed, dt);
                if let Some(p) = self.pick124.as_mut() { p.1 = r.phase; } // bike124: clip progress drives the bike lift
                self.hands55 = if pulling { None } else { r.base55.clone() }; // bike55
                let (mut root, done) = (pose.root, pose.done);
                let gl = sr_anim::sr2_pose::global_from_local(&a.rig, &pose.local);
                let pal = sr_anim::sr2_pose::skin_matrices_mirror_x(&a.rig, &gl);
                if pulling {
                    // bike45: retail pull = a STANDING clip (probe 4971: pelvis 0.94 over the root, feet on it, ~0
                    // root motion) whose last frame == the first frame of the side's plain mount clip
                    // (CRSR_EntrL_Drvr k=0 pelvis (0.03,0.97,-0.03) = pull k=1). So: play it where the plain
                    // mount starts (mount clip header root motion, start of the mount), feet on the ground,
                    // then chain into the plain mount clip.
                    let left = matches!(want, Sr2RiderState::Mount { left: true });
                    if let Some(n) = a.sets.get(&fam)
                        && let Some(k) = n.get(if left { sr_anim::sr2_rider::Sr2RiderClip::MountL } else { sr_anim::sr2_rider::Sr2RiderClip::MountR })
                    {
                        let q = k.anim.root_motion_rotation.inverse();
                        root = Mat4::from_rotation_translation(q, -(q * k.anim.root_motion_translation));
                        let y = |nm: &str| a.rig.find(nm).map(|i| gl[i].w_axis.y);
                        if let (Some(pel), Some(lf), Some(rf)) = (y("Pelvis"), y("L-Foot"), y("R-Foot")) {
                            root.w_axis.y = (-n.seat_height() - (lf.min(rf) - sr_anim::sr2_rider::SR2_RIDER_ANKLE)).max(-pel);
                        }
                        // bike124: the pick-up clip carries header root motion (VERIFIED probe 13100: Near +0.66 m forward = steps
                        // toward the bike while lifting it, Far -0.68 m = pulls it toward himself) and ENDS on the plain mount's first
                        // frame (same pose, VERIFIED) -> walk the root linearly (GUESSED, as mount_root) into the mount start.
                        if pick.is_some() && let Some(pk) = set.get(if left { sr_anim::sr2_rider::Sr2RiderClip::MountL } else { sr_anim::sr2_rider::Sr2RiderClip::MountR }) {
                            root = root * Mat4::from_translation(-pk.anim.root_motion_translation * (1.0 - r.phase));
                        }
                    }
                }
                if done && matches!(want, Sr2RiderState::Mount { .. }) {
                    if pulling {
                        // bike45: pull done -> plain mount clip from its first frame (same pose, no fade needed)
                        *r = Sr2Rider::new(want);
                        log::info!("bike45: pull clip done -> plain mount clip{}", if pick.is_some() { " (bike124 pick-up)" } else { "" });
                        if pick.is_some() { self.pick124 = None; }
                    } else {
                        self.rider_state = Sr2RiderState::Ride;
                    }
                    self.pull45 = false;
                }
                let dismount_done = done && matches!(want, Sr2RiderState::Dismount { .. }); // bike43
                let seat = self.meshes.get(&b.name).and_then(|bm| bm.seat).unwrap_or(Vec3::new(0.0, set.seat_height(), SEAT.z));
                // bike124: during the pick-up the rider stands in the bike's UPRIGHT frame (the leaned bike frame would tip him over)
                let m_r = if pick.is_some() { Mat4::from_rotation_translation(glam::Quat::from_rotation_y(b.sim.yaw) * glam::Quat::from_rotation_x(-b.sim.pitch), b.sim.position) } else { m };
                let model = m_r * Mat4::from_translation(seat) * mirror_root(root); // bike43
                // bike55 STOPLEAN55: stopped (Ride state, < 1.5 m/s) the bike leans onto the clip's down (left) foot until
                // that ankle is SR2_RIDER_ANKLE above the road: bike space foot (x > 0 = left), lean t: y cos t - x sin t = ankle.
                if matches!(want, Sr2RiderState::Ride) && b.sim.speed.abs() < 1.5 && b.sim.grounded {
                    let inv = m.inverse();
                    let foot = |n: &str| a.rig.find(n).map(|k| { let g = gl[k].w_axis.truncate(); inv.transform_point3(model.transform_point3(Vec3::new(-g.x, g.y, g.z))) });
                    if let (Some(lf), Some(rf)) = (foot("L-Foot"), foot("R-Foot")) {
                        let p = if lf.y <= rf.y { lf } else { rf };
                        let r = p.x.hypot(p.y);
                        let want_t = if p.x > 0.05 && r > sr_anim::sr2_rider::SR2_RIDER_ANKLE { (sr_anim::sr2_rider::SR2_RIDER_ANKLE / r).clamp(-1.0, 1.0).acos() - p.x.atan2(p.y) } else { sr_vehicle::bike::STOP_LEAN55 };
                        let t = want_t.clamp(sr_vehicle::bike::STOP_LEAN55, 0.26);
                        self.stop55 = Some(t);
                        self.log55 -= dt;
                        if self.log55 <= 0.0 {
                            self.log55 = 1.0;
                            log::debug!("bike55 stoplean {}: speed {:.2} lean {:.1} deg want {:.1} -> {:.1} deg | down foot bike-space ({:.2},{:.2},{:.2}) other ({:.2},{:.2},{:.2}) seat {:.2} | foot height at lean {:.3} m", b.name, b.sim.speed, b.sim.lean.to_degrees(), want_t.to_degrees(), t.to_degrees(), p.x, p.y, p.z, if lf.y <= rf.y { rf.x } else { lf.x }, if lf.y <= rf.y { rf.y } else { lf.y }, if lf.y <= rf.y { rf.z } else { lf.z }, seat.y, p.y * b.sim.lean.cos() - p.x * b.sim.lean.sin());
                        }
                    }
                }
                // bike55 RIDERIK55: footpegs in rider rig space (seat frame, x mirrored: rig -X = rider left = bike +X), ankle
                // 0.05 m above / 0.02 m ahead of the peg (mean clip-ankle vs peg offset over the 7 bikes whose clips fit,
                // probe 6506); weight = riding pose (0 stopped / mounting -> clip feet, foot down kept).
                self.peg55 = self.meshes.get(&b.name).and_then(|bm| bm.pegs55).filter(|_| matches!(want, Sr2RiderState::Ride)).map(|p| peg_targets55(p, seat, b.sim.speed));
                let pals = self.rider_gpu.iter().map(|(_, slots)| slots.iter().map(|&s| pal.get(s as usize).copied().unwrap_or(Mat4::IDENTITY)).collect()).collect();
                if player45_on() {
                    // bike45: the player's own character rides: SR1 body made visible at the rider transform
                    // (seated clip as a base pose), its pose replaced by the SR2 rider pose in player_pose45.
                    // base clip = standing idle (gml1_bs_sd): the on-foot clips cross-fade from it after the get-off /
                    // crash (with gml1_dr_dr the player sat on the road for ~0.5 s, shot o2_16).
                    self.seat_t += dt;
                    let name = "gml1_bs_sd";
                    let duration = crate::movement::clip_info().and_then(|ci| ci.clips.iter().find(|c| c.0 == name).map(|c| c.1)).unwrap_or(1.0);
                    let anim = stilwater_move::Animation { name: name.to_string(), time: self.seat_t % duration.max(0.01), duration, looping: true, blend: 0.0 };
                    player.set_vehicle_body(Some((anim, model)));
                    self.player_local45 = Some((pose.local, model));
                } else {
                    self.rider_draw = Some((model, pals));
                    player.set_vehicle_body(None);
                }
                if dismount_done {
                    self.leave_at = Some(model.w_axis.truncate());
                }
            }
        }
        if self.rider_draw.is_none() {
            // Stub rider: seated car clip on the seat, leaned with the bike.
            self.seat_t += dt;
            let name = "gml1_dr_dr";
            let duration = crate::movement::clip_info().and_then(|ci| ci.clips.iter().find(|c| c.0 == name).map(|c| c.1)).unwrap_or(1.0);
            let anim = stilwater_move::Animation { name: name.to_string(), time: self.seat_t % duration.max(0.01), duration, looping: true, blend: 0.0 };
            player.set_vehicle_body(Some((anim, m * Mat4::from_translation(SEAT))));
        }
        // Chase camera: behind the bike, smoothed yaw (FlyCamera yaw 0 looks along -Z).
        let behind = b.sim.yaw.to_degrees() + 180.0 + qa_camyaw47(); // bike47: QA yaw offset (0 = unchanged)
        let cy = self.cam_yaw.get_or_insert(behind);
        let d = (behind - *cy + 540.0).rem_euclid(360.0) - 180.0;
        *cy += d * (1.0 - (-dt / 0.25).exp());
        let (y53, p53) = crate::veh_enter::bike_cam53(camera, *cy, -12.0, dt); // cars53 U7: mouse / stick look while mounting + riding (STILWATER_ENTERCAM53)
        camera.yaw_deg = y53.rem_euclid(360.0);
        camera.pitch_deg = p53;
        let target = b.sim.position + Vec3::Y * 1.3;
        let mut dist = 5.0;
        if bikecam53_on() {
            // bike53: walls between bike and chase camera pull it in (in fast, out slowly; margin 0.3 m, min 1.2 m GUESSED,
            // like camera_follow.rs); retail bike camera constants NOT FOUND (cx5_bike53_bike_ride_feel53).
            let back = -camera.forward();
            let want = player.physics().raycast_static(target, back, 5.3).map_or(5.0, |h| (h.distance - 0.3).clamp(1.2, 5.0));
            let k = if want < self.cam_dist53 { 1.0 } else { 1.0 - (-dt / 0.6).exp() };
            let was = self.cam_dist53;
            self.cam_dist53 += (want - self.cam_dist53) * k;
            dist = self.cam_dist53;
            if (was >= 4.9) != (dist >= 4.9) {
                log::info!("bike53: chase cam {} ({dist:.2} m) at {:.1?}", if dist < 4.9 { "PULLED IN by a wall" } else { "back out to 5 m" }, b.sim.position);
            }
        }
        camera.pos = target - camera.forward() * dist;
        if dist < 4.9 {
            // bike53 (qa53 render12_6022: a pulled-in camera sat in the bushes / tree crowns by the wall - foliage has no
            // collision): rise 0.4 m per metre pulled in (GUESSED). Yaw / pitch untouched: cars53 bike_cam53 reads a
            // changed yaw / pitch as user look input.
            camera.pos += Vec3::Y * (5.0 - dist) * 0.4;
        }
        if let Ok(v) = std::env::var("STILWATER_BIKE55_QA_CAM") {
            // bike55 QA: fixed camera on the bike for rider-fit shots: side (rider's left) / right / front / rear, 3.2 m, 1.0 m up
            let f = b.sim.forward();
            let left = Vec3::new(f.z, 0.0, -f.x);
            let d = match v.trim() { "front" => f, "rear" => -f, "right" => -left, _ => left };
            let dist = std::env::var("STILWATER_BIKE55_QA_DIST").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(3.2);
            camera.pos = b.sim.position + d * dist + Vec3::Y * 1.0;
            let look = -d;
            camera.yaw_deg = (look.x.atan2(look.z).to_degrees() + 180.0).rem_euclid(360.0);
            camera.pitch_deg = -3.0;
        }
        self.log_t += dt;
        if self.log_t > 1.0 {
            self.log_t = 0.0;
            log::info!("bike42: ride {} speed {:.1} m/s lean {:.1} deg yaw {:.0} steer {:.2} state {:?} rider {:?} pos {:?} | bike53 trick {:.0} deg", b.name, b.sim.speed, b.sim.lean.to_degrees(), b.sim.yaw.to_degrees(), b.sim.steer_angle, b.sim.state, self.rider.as_ref().map(|_| self.rider_state), b.sim.position, b.sim.trick_pitch.to_degrees());
        }
    }

    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        for b in &self.bikes {
            let t = b.sim.transform();
            if let Some(m) = self.meshes.get(&b.name) {
                let car = t * m.align;
                out.push(EntityInstance { model: &m.models.body, transform: car, palette: None, paint: b.paint }); // bike44: per-bike retail paint (bike43 GUESSED palette until tables load)
                for (wi, rest, model) in &m.models.wheels {
                    let front = m.front.get(*wi).copied().unwrap_or(false);
                    let steer = if front { Mat4::from_rotation_y(b.sim.steer_angle) } else { Mat4::IDENTITY };
                    // rest = translation to the wheel centre; spin about the axle (X), steer about Y.
                    out.push(EntityInstance { model, transform: car * *rest * steer * Mat4::from_rotation_x(b.sim.wheel_spin), palette: None, paint: [1.0, 1.0, 1.0] });
                }
            } else if let Some(model) = self.model.as_ref() {
                out.push(EntityInstance { model, transform: t, palette: None, paint: [1.0, 1.0, 1.0] });
            }
        }
        for ai in self.bikes.iter().filter_map(|b| b.ai.as_ref()).filter(|a| !a.pals.is_empty()) {
            for ((model, _), pal) in self.rider_gpu.iter().zip(&ai.pals) {
                out.push(EntityInstance { model, transform: ai.rider_m, palette: Some(pal), paint: [0.7, 0.8, 1.0] });
            }
        }
        if let Some((t, pals)) = self.rider_draw.as_ref() {
            for ((model, _), pal) in self.rider_gpu.iter().zip(pals) {
                out.push(EntityInstance { model, transform: *t, palette: Some(pal), paint: [1.0, 1.0, 1.0] });
            }
        }
        out
    }
}

/// bike43: body paints per bike (linear RGB, GUESSED - retail bike colour lists not decoded).
const BIKE_PAINTS: [[f32; 3]; 8] = [[0.6, 0.08, 0.08], [0.05, 0.05, 0.06], [0.08, 0.18, 0.55], [0.75, 0.75, 0.72], [0.65, 0.45, 0.05], [0.1, 0.35, 0.12], [0.35, 0.05, 0.4], [0.9, 0.35, 0.05]];

/// bike45: seconds the get-off clip's last pose stays on the player (GUESSED, covers the landing frames).
const HOLD45: f32 = 0.3;
/// bike45: STILWATER_BIKE45_PLAYER=0 = the old SR2 business male draws the player's rider.
fn player45_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(player45_on_raw146); } player45_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn player45_on_raw146() -> bool {
    std::env::var("STILWATER_BIKE45_PLAYER").map_or(true, |v| v.trim() != "0")
}
/// bike45: STILWATER_BIKE45_PULL=0 = plain mount clip on a hijack.
/// bike47 QA: STILWATER_BIKE47_CAMYAW=<deg> swings the riding chase camera around the bike (to film
/// the pulled rider beside it). Unset = 0 = normal camera.
fn qa_camyaw47() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| std::env::var("STILWATER_BIKE47_CAMYAW").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0))
}

/// bike124 (#115) PICKUP124: retail pick-up clip for a fallen bike (STILWATER_PICKUP124=0 = old: plain mount, bike snaps up).
fn pickup124_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(pickup124_on_raw146); } pickup124_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn pickup124_on_raw146() -> bool {
    std::env::var("STILWATER_PICKUP124").map_or(true, |v| v.trim() != "0")
}
/// bike124: retail Anim_Files 'pickup item' trigger of crsr_entrl/r_pkup_near/far = frame 19 (VERIFIED) at 30 fps (GUESSED rate).
const PICKUP124_TRIGGER_S: f32 = 19.0 / 30.0;

fn pull45_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(pull45_on_raw146); } pull45_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn pull45_on_raw146() -> bool {
    std::env::var("STILWATER_BIKE45_PULL").map_or(true, |v| v.trim() != "0")
}

/// bike44: STILWATER_BIKE44_PAINT=0 = bike43 GUESSED palette only.
fn paint44_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(paint44_on_raw146); } paint44_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn paint44_on_raw146() -> bool {
    std::env::var("STILWATER_BIKE44_PAINT").map_or(true, |v| v.trim() != "0")
}

/// bike44: weighted retail pick (deterministic per bike id). Gamma 0-255 -> linear (rgb/255)^2.2 (car_tint rule),
/// times STILWATER_BIKE44_PAINT_GAIN (default 1.0; GUESSED knob - retail paint shader brightness not decoded).
fn pick_paint(paints: &HashMap<String, Vec<([f32; 3], f32)>>, name: &str, id: BikeId) -> Option<[f32; 3]> {
    let list = paints.get(name).filter(|l| !l.is_empty())?;
    let total: f32 = list.iter().map(|c| c.1).sum();
    let u = ((id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / (1u64 << 24) as f32 * total;
    let mut acc = 0.0;
    let rgb = list.iter().find(|c| { acc += c.1; acc >= u }).unwrap_or(list.last()?).0;
    let gain = std::env::var("STILWATER_BIKE44_PAINT_GAIN").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0);
    Some(rgb.map(|c| ((c / 255.0).max(0.0).powf(2.2) * gain).min(1.0)))
}

/// bike43: the rider palette is X-mirrored (SR2 rig: left = -X, bike space: left = +X), so the
/// mount/dismount root motion must be mirrored too (was unmirrored: 'extl' clip ended on the right).
fn mirror_root(root: Mat4) -> Mat4 {
    let m = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    m * root * m
}

/// bike42: controls of a traffic motorbike (pure pursuit to its lane target, speed keeping,
/// brake for a car / the player within 14 m ahead in a 30 deg cone - GUESSED).
fn ai_ctl(b: &Bike, traffic: Option<&crate::traffic::TrafficRuntime>, player: Vec3) -> BikeControls {
    let Some(ai) = b.ai.as_ref() else { return BikeControls::default() };
    if let Some(c) = ai.ext {
        return c; // bike43
    }
    let fwd = b.sim.forward();
    let to = Vec3::new(ai.target.x - b.sim.position.x, 0.0, ai.target.z - b.sim.position.z);
    let ld = to.length().max(0.5);
    let alpha = fwd.cross(to / ld).y.atan2(fwd.dot(to / ld));
    let delta = (2.0 * b.sim.params.wheelbase * alpha.sin() / ld).atan();
    let steer = b.sim.params.steer_for_angle(delta, b.sim.speed); // bike55 (bike42 mapping when STILWATER_BIKESTEER55=0)
    let mut want = ai.want * if alpha.abs() > 0.5 { 0.5 } else { 1.0 };
    let blocked = |p: Vec3| {
        let d = Vec3::new(p.x - b.sim.position.x, 0.0, p.z - b.sim.position.z);
        let l = d.length();
        l > 0.5 && l < 14.0 && fwd.dot(d / l) > 0.87 && (p.y - b.sim.position.y).abs() < 3.0
    };
    if blocked(player) || traffic.is_some_and(|t| t.positions().iter().any(|c| blocked(c.0))) {
        want = 0.0;
    }
    let dv = want - b.sim.speed;
    BikeControls { throttle: (dv * 0.5).clamp(0.0, 1.0), brake: (-dv * 0.3).clamp(0.0, 1.0), steer }
}

/// Stub bike body (bike space: ground origin, front +Z, left +X): boxes, double-sided.
fn stub_model(renderer: &mut Renderer) -> Option<GpuModel> {
    let mut v: Vec<ModelVertex> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    let mut draws: Vec<EntityDraw> = Vec::new();
    let mut part = |boxes: &[(Vec3, Vec3)], tint: [f32; 3], v: &mut Vec<ModelVertex>, idx: &mut Vec<u32>| {
        let first = idx.len() as u32;
        for &(c, h) in boxes {
            push_box(v, idx, c, h);
        }
        draws.push(EntityDraw { first, count: idx.len() as u32 - first, tint, ..Default::default() });
    };
    let r = 0.33;
    // Wheels: two crossed boxes each (reads as a round-ish tyre from the side).
    let wheel = |z: f32| {
        let s = r * 0.7071;
        [(Vec3::new(0.0, r, z), Vec3::new(0.06, r, s)), (Vec3::new(0.0, r, z), Vec3::new(0.06, s, r))]
    };
    let mut w = wheel(0.75).to_vec();
    w.extend(wheel(-0.75));
    part(&w, [0.05, 0.05, 0.05], &mut v, &mut idx);
    // Frame / tank / seat / tail.
    part(&[(Vec3::new(0.0, 0.62, 0.15), Vec3::new(0.16, 0.14, 0.38)), (Vec3::new(0.0, 0.5, -0.45), Vec3::new(0.12, 0.08, 0.35))], [0.7, 0.05, 0.05], &mut v, &mut idx);
    part(&[(Vec3::new(0.0, 0.78, -0.25), Vec3::new(0.15, 0.04, 0.28)), (Vec3::new(0.0, 0.42, 0.0), Vec3::new(0.14, 0.12, 0.3))], [0.08, 0.08, 0.08], &mut v, &mut idx);
    // Fork + handlebar + rear swing arm (metal).
    part(&[(Vec3::new(0.0, 0.7, 0.68), Vec3::new(0.05, 0.38, 0.04)), (Vec3::new(0.0, 1.05, 0.6), Vec3::new(0.36, 0.025, 0.025)), (Vec3::new(0.0, 0.36, -0.4), Vec3::new(0.05, 0.04, 0.35))], [0.6, 0.6, 0.62], &mut v, &mut idx);
    renderer.upload_model("bike42_stub", &v, &idx, &draws)
}

fn push_box(v: &mut Vec<ModelVertex>, idx: &mut Vec<u32>, c: Vec3, h: Vec3) {
    let faces = [(Vec3::X, Vec3::Y, Vec3::Z), (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z), (Vec3::Y, Vec3::Z, Vec3::X), (Vec3::NEG_Y, Vec3::Z, Vec3::NEG_X), (Vec3::Z, Vec3::Y, Vec3::NEG_X), (Vec3::NEG_Z, Vec3::Y, Vec3::X)];
    for (n, a, b) in faces {
        let base = v.len() as u32;
        let ctr = c + n * h;
        for (sa, sb) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = ctr + a * h * sa + b * h * sb;
            v.push(ModelVertex { pos: p.to_array(), normal: n.to_array(), uv: [0.5, 0.5], uv1: [0.0, 0.0], uv2: [0.0; 2] }); // car131c: uv2
        }
        // both windings: the stub is drawn regardless of the cull mode
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3, base, base + 2, base + 1, base, base + 3, base + 2]);
    }
}

#[cfg(test)]
mod tests45 {
    /// bike45: probe of the hijack pull clips vs the plain mount (root / pelvis / feet over time, rig space).
    #[test]
    #[ignore]
    fn bike55_rider_probe() {
        // bike55: where the retail rider clips put pelvis / head / hands / feet (SR2 rig, clip space = seat frame,
        // +Z forward, left = -X in rig space), and how much they roll the body; plus the bike mesh points.
        let rig = crate::sr2_peds::load_rig2().expect("sr2 rig");
        let names: Vec<String> = rig.bones.iter().map(|b| b.name.clone()).collect();
        eprintln!("bike55 probe bones: {}", names.join(","));
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("sr2 install");
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let y = |n: &str| rig.find(n);
        use sr_anim::sr2_rider::Sr2RiderClip as C;
        use super::{SR2_BIKES, Sr2BikeFamily, Sr2RiderClips};
        for fam in Sr2BikeFamily::ALL {
            let set = Sr2RiderClips::load(&rig, fam, |n| {
                let f = format!("{n}.anim_pc");
                vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())
            });
            for c in [C::Stopped, C::Drive, C::DriveFast, C::TurnL, C::TurnR] {
                let Some(k) = set.get(c) else { eprintln!("bike55 probe {fam:?} {c:?}: none"); continue };
                let l = k.sample_local_trs(&rig, 0.0);
                let g = sr_anim::sr2_pose::global_from_local(&rig, &l);
                let p = |n: &str| y(n).map_or(glam::Vec3::NAN, |i| g[i].w_axis.truncate());
                let up = |n: &str| y(n).map_or(glam::Vec3::NAN, |i| g[i].transform_vector3(glam::Vec3::Y));
                let f = |v: glam::Vec3| format!("({:.2},{:.2},{:.2})", v.x, v.y, v.z);
                let (pel, head) = (p("Pelvis"), p("Head"));
                let tilt = (head - pel).normalize_or_zero();
                eprintln!("bike55 probe {fam:?} {c:?} [{}] dur {:.2}: pel {} head {} roll(head-pel x) {:.1} deg | Lhand {} Rhand {} | Lfoot {} Rfoot {} | spine1 up {}",
                    set.names[C::ALL.iter().position(|x| *x == c).unwrap()], k.duration(), f(pel), f(head), tilt.x.atan2(tilt.y).to_degrees(), f(p("L-Hand")), f(p("R-Hand")), f(p("L-Foot")), f(p("R-Foot")), f(up("Spine1")));
            }
        }
        for b in SR2_BIKES {
            if let Ok(v) = sr_formats::sr2_vehicle::load_sr2_vehicle(b) {
                let pts: Vec<String> = v.points.iter().map(|q| format!("{} ({:.2},{:.2},{:.2})", q.name, q.pos[0], q.pos[1], q.pos[2])).collect();
                eprintln!("bike55 probe mesh {b}: {}", pts.join(" "));
            }
        }
    }

    #[test]
    #[ignore]
    fn bike45_pull_probe() {
        let rig = crate::sr2_peds::load_rig2().expect("sr2 rig");
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("sr2 install");
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let y = |n: &str| rig.find(n);
        for n in ["CRSR_EntrL_Extct_Pull", "CRSR_EntrL_Drvr", "RCKT_EntrL_DR", "CRSR_ExtL_Extctd_Pull_Drvr", "CRSR_Drvr", "CRSR_EntrL_Extct_Pull_Ridr", "CRSR_ExtL_ClmOff_Drvr"] {
            let f = format!("{n}.anim_pc");
            let Some(d) = vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok()) else { eprintln!("bike45 probe {n}: NOT FOUND"); continue };
            let k = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig).unwrap();
            let mut line = format!("bike45 probe {n}: ticks {} dur {:.3} rm {:?} rmrot {:?} |", k.anim.ticks, k.duration(), k.anim.root_motion_translation, k.anim.root_motion_rotation);
            for s in [0.0f32, 0.2, 0.4, 0.6, 0.8, 1.0] {
                let l = k.sample_local_trs(&rig, s * k.duration());
                let g = sr_anim::sr2_pose::global_from_local(&rig, &l);
                let p = |i: Option<usize>| i.map_or(glam::Vec3::NAN, |i| g[i].w_axis.truncate());
                let (r, pel, lf, rf) = (p(Some(0)), p(y("Pelvis")), p(y("L-Foot")), p(y("R-Foot")));
                line += &format!(" {s}: root ({:.2},{:.2},{:.2}) pel ({:.2},{:.2},{:.2}) lf ({:.2},{:.2},{:.2}) rf y {:.2} |", r.x, r.y, r.z, pel.x, pel.y, pel.z, lf.x, lf.y, lf.z, rf.y);
            }
            eprintln!("{line}");
        }
    }
}

// ======================================================================================
// bike53 (U5): proper motorbike CRASH for the player. A hard hit (wall faster than CRASH_SPEED, or a car
// via Bikes::crash) throws the player character off as a physics ragdoll (ragdoll.rs player body, the
// same one death33 uses), built from the SR2 rider pose shown on the SR1 rig at the impact and launched
// with the rider's momentum; it tumbles, lies until still, then plays the retail SR1 get-up clip
// (gml1_fl_bk_getup on the back / gml1_fl_fr_getup face down, rule = peds rag_settle) and walks on.
// The bike falls and slides on by itself (sr-vehicle Falling/Down). STILWATER_BIKECRASH53=0 = old
// (instant get-off beside the bike).
// ======================================================================================

/// GUESSED: extra upward launch speed (m/s) when thrown (ragdoll.rs caps body launch at 9 m/s, up at 2.5).
const CRASH53_UP: f32 = 1.5;
/// ragdoll.rs gives each body impulse x (0.25 + 0.9 w), w = 0.15..1 by height from the hit point (1.2 m over the
/// model origin): the pelvis/legs got ~0.39 x -> a 8.8 m/s rider slid 1.5 m (job 6000). x2.5 = every body near
/// the rider's own speed (ragdoll.rs caps 9 m/s per body, 2.5 up).
pub(crate) const CRASH53_IMP: f32 = 2.5;
/// GUESSED: a landing faster than this (m/s downward; bike sim gravity 1.5 g -> ~4.4 m drop) throws the rider off.
const CRASH53_LAND_MPS: f32 = 11.5;
/// Lie still rule (GUESSED, = ragdoll.rs peds: still 0.35 s, at least 1.4 s, at most 6 s).
const CRASH53_STILL_MPS: f32 = 0.35;
const CRASH53_STILL_S: f32 = 0.35;
const CRASH53_MIN_S: f32 = 1.4;
const CRASH53_MAX_S: f32 = 6.0;
/// Ragdoll -> get-up cross-fade (s, = ped_react RAG_XFADE).
const CRASH53_XFADE: f32 = 0.3;

/// bike53: mount / hijack-pull from the player's side. DEFAULT ON (qa53 GREEN 10:29Z render12_6020);
/// STILWATER_BIKE53_RSIDE=0 = old (always the left side).
fn rside53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BIKE53_RSIDE").map_or(true, |v| v.trim() != "0"))
}

/// bike53: wheelie (Left Shift) / stoppie (Left Ctrl + brake). DEFAULT ON since bike55 (=0 off).
fn wheelie53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BIKEWHEELIE53").map_or(true, |v| v.trim() != "0")) // bike55: DEFAULT ON (jobs 6517/6519: wheelie 45 deg, stoppie 25 deg, no loop-out)
}

/// bike53: hard-landing eject. DEFAULT ON (qa53 GREEN 11:05Z render12_6022); STILWATER_BIKELAND53=0 = off.
fn land53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BIKELAND53").map_or(true, |v| v.trim() != "0"))
}

/// bike53: chase camera wall pull-in. OPT-IN until qa53 green (STILWATER_BIKECAM53=1).
fn bikecam53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BIKECAM53").is_ok_and(|v| v.trim() == "1"))
}

/// bike55: STILWATER_BIKESTEER55 (default ON, =0 = bike42 steering model + key ramp + stick as A/D keys).
/// bike55 (RIDERFIT55 + RIDERIK55): the player's SR1 body takes the SR2 rider clip rotations with its own (shorter)
/// bone offsets: job 6507 log (same rig space) pelvis 0.06 m low in the seat, hands 0.14 m below / 0.08 m outside /
/// up to 0.15 m behind the SR2 rider's (grip) hands, feet 0.07 m outside. Fix: move the pose so the pelvis = SR2 pelvis,
/// then 2-bone IK of both arms (UpperArmTwist1 -> ForeTwist -> Hand) and legs (Thigh -> Calf -> Foot) onto the SR2
/// rider's hand / foot positions + rotations; while riding the feet go onto the bike's footpegs (`pegs`).
fn fit55_ik(r1: &sr_anim::rig::Rig, l1: &mut [(glam::Quat, Vec3)], r2: &sr_anim::rig::Rig, l2: &[(glam::Quat, Vec3)], pegs: Option<([Vec3; 2], f32)>, hands: Option<&[(glam::Quat, Vec3)]>) {
    use glam::Quat;
    let g2 = sr_anim::sr2_pose::global_from_local(r2, l2);
    // hands: from the pre-turn pose when riding (the cruiser lean clips move the hands to cruiser bar height - on the
    // chopper's high bars the arm hung in the air in a turn, shot fr_chopper01_17)
    let g2h = hands.filter(|h| h.len() == l2.len()).map(|h| sr_anim::sr2_pose::global_from_local(r2, h));
    let g1 = sr_anim::sr2_pose::global_from_local(r1, l1);
    let at = |r: &sr_anim::rig::Rig, g: &[Mat4], n: &str| r.find(n).and_then(|i| g.get(i).map(|m| (i, *m)));
    if let (Some((_, p1)), Some((_, p2))) = (at(r1, &g1, "Pelvis"), at(r2, &g2, "Pelvis")) {
        let d = p2.w_axis.truncate() - p1.w_axis.truncate();
        if let Some(top) = r1.bones.iter().position(|b| b.parent.is_none()) { l1[top].1 += d; }
    }
    let rot = |m: &Mat4| Quat::from_mat4(m).normalize();
    for (a, b, c) in [("L-UpperArmTwist1", "L-ForeTwist", "L-Hand"), ("R-UpperArmTwist1", "R-ForeTwist", "R-Hand"), ("L-Thigh", "L-Calf", "L-Foot"), ("R-Thigh", "R-Calf", "R-Foot")] {
        let g = sr_anim::sr2_pose::global_from_local(r1, l1);
        let (Some((ia, ma)), Some((ib, mb)), Some((ic, mc)), Some((_, tc))) = (at(r1, &g, a), at(r1, &g, b), at(r1, &g, c), at(r2, if c.ends_with("Hand") { g2h.as_deref().unwrap_or(&g2) } else { &g2 }, c)) else { continue };
        let (pa, pb, pc, mut t) = (ma.w_axis.truncate(), mb.w_axis.truncate(), mc.w_axis.truncate(), tc.w_axis.truncate());
        if let Some((p, w)) = pegs
            && c.ends_with("Foot")
        {
            t = t.lerp(p[if c.starts_with('L') { 0 } else { 1 }], w); // riding: ankle onto the footpeg
        }
        let (la, lb) = ((pb - pa).length(), (pc - pb).length());
        if la < 1e-3 || lb < 1e-3 { continue; }
        let d = (t - pa).length().clamp((la - lb).abs() + 1e-3, la + lb - 1e-3);
        let (u, v) = ((pa - pb) / la, (pc - pb) / lb);
        let cur = u.dot(v).clamp(-1.0, 1.0).acos();
        let want = ((la * la + lb * lb - d * d) / (2.0 * la * lb)).clamp(-1.0, 1.0).acos();
        let axis = u.cross(v);
        let qb = if axis.length() > 1e-4 { Quat::from_axis_angle(axis.normalize(), want - cur) } else { Quat::IDENTITY };
        let pc2 = pb + qb * (pc - pb);
        let (from, to) = ((pc2 - pa).normalize_or_zero(), (t - pa).normalize_or_zero());
        let qa = if from.length() > 0.5 && to.length() > 0.5 { Quat::from_rotation_arc(from, to) } else { Quat::IDENTITY };
        let par = |i: usize| r1.bones[i].parent.map_or(Quat::IDENTITY, |p| rot(&g[p]));
        l1[ia].0 = (par(ia).inverse() * qa * rot(&ma)).normalize();
        l1[ib].0 = ((qa * par(ib)).inverse() * qa * qb * rot(&mb)).normalize();
        l1[ic].0 = ((qa * qb * par(ic)).inverse() * rot(&tc)).normalize();
    }
}

/// bike55 RIDERIK55: footpegs (bike space) -> ankle targets in rider rig space (seat frame, x mirrored: rig -X = rider
/// left = bike +X), ankle 0.05 m above / 0.02 m ahead of the peg (mean clip-ankle vs peg offset over the 7 bikes whose
/// clips fit, probe 6506), sorted (left, right); weight = riding pose (0 when stopped -> clip feet, foot down kept).
fn peg_targets55(p: [Vec3; 2], seat: Vec3, speed: f32) -> ([Vec3; 2], f32) {
    let rig = |q: Vec3| { let d = q - seat; Vec3::new(-d.x, d.y + 0.05, d.z + 0.02) };
    let (a, c) = (rig(p[0]), rig(p[1]));
    let w = (speed.abs() / sr_anim::sr2_rider::SR2_RIDER_DRIVE_SPEED).clamp(0.0, 1.0);
    (if a.x <= c.x { [a, c] } else { [c, a] }, w * w * (3.0 - 2.0 * w))
}

/// bike55: STILWATER_RIDERIK55 (=0 off): arm / leg IK of the player's SR1 body onto the SR2 rider's grips / the footpegs.
fn stoplean55_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(stoplean55_on_raw146); } stoplean55_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn stoplean55_on_raw146() -> bool {
    std::env::var("STILWATER_STOPLEAN55").map_or(true, |v| v.trim() != "0")
}

fn riderik55_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(riderik55_on_raw146); } riderik55_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn riderik55_on_raw146() -> bool {
    std::env::var("STILWATER_RIDERIK55").map_or(true, |v| v.trim() != "0")
}

fn riderfit55_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(riderfit55_on_raw146); } riderfit55_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn riderfit55_on_raw146() -> bool {
    std::env::var("STILWATER_RIDERFIT55").map_or(true, |v| v.trim() != "0")
}

/// bike55: STILWATER_BIKESTEER55
fn steer55_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(steer55_on_raw146); } steer55_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn steer55_on_raw146() -> bool {
    std::env::var("STILWATER_BIKESTEER55").map_or(true, |v| v.trim() != "0")
}

pub(crate) fn crash53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // bike53: DEFAULT ON (qa53 GREEN 17:40Z render12_6011: car-push, wall, traffic knock-offs). STILWATER_BIKECRASH53=0 = old
    // (instant get-off beside the bike; traffic riders on the s45 ballistic arc).
    *ON.get_or_init(|| std::env::var("STILWATER_BIKECRASH53").map_or(true, |v| v.trim() != "0"))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Crash53Phase {
    /// build the ragdoll from `src` this frame
    Start,
    /// flying / tumbling / lying
    Rag,
    /// retail get-up clip
    Getup,
}

struct Crash53 {
    phase: Crash53Phase,
    t: f32,
    total: f32,
    vel: Vec3,
    fwd: Vec3,
    /// SR2 rider pose + model at the impact
    src: Option<(Vec<(glam::Quat, Vec3)>, Mat4)>,
    /// traffic124 CARHIT124: SR1 global pose (rig space under `model`) of the on-foot player hit by a car (instead of `src`)
    g124: Option<Vec<Mat4>>,
    /// body model matrix (ragdoll: the impact model; get-up: re-rooted at the pelvis)
    model: Mat4,
    /// last ragdoll world bone matrices
    world: Vec<Mat4>,
    /// get-up fade source (rig space under `model`)
    from: Vec<Mat4>,
    local_fwd: Vec3,
    last_pel: Option<Vec3>,
    /// eject188: last pelvis spot with no wall between it and the start of the flight; a body behind a wall is held there
    safe188: Vec3,
    held188: bool,
    pel_dt: f32,
    still: f32,
    focus: Vec3,
    cam: Option<Vec3>,
    /// smoothed camera look-at point
    look: Option<Vec3>,
    yaw: f32,
    clip: String,
    dur: f32,
}

impl Crash53 {
    /// Chase the body: camera keeps its side, 4.5 m away, 2 m up, looking at the pelvis (GUESSED, like death33).
    fn camera(&mut self, camera: &mut FlyCamera, dt: f32, physics: &PhysicsWorld) {
        // 6004 shots: 4.5 m / +2 m sat in tree crowns -> 3.6 m / +1.3 m. Get-up: ease into the on-foot follow
        // camera's own pose (pivot feet + 1.55 m, 3.6 m back at -12 deg, camera_follow.rs) so the hand-over is no cut.
        let getup = self.phase == Crash53Phase::Getup;
        let target = if getup { self.model.w_axis.truncate() + Vec3::Y * crate::camera_follow::PIVOT_HEIGHT } else { self.focus + Vec3::Y * 0.3 };
        let k = 1.0 - (-4.0 * dt.max(0.0)).exp();
        let focus = match self.look { Some(l) => l + (target - l) * k, None => target };
        self.look = Some(focus);
        let cam = self.cam.get_or_insert(camera.pos);
        let away = Vec3::new(cam.x - focus.x, 0.0, cam.z - focus.z).normalize_or(-self.fwd);
        let (d, p) = (crate::camera_follow::DISTANCE, crate::camera_follow::DEFAULT_PITCH.to_radians().abs());
        let want = if getup { focus + away * d * p.cos() + Vec3::Y * d * p.sin() } else { focus + away * d + Vec3::Y * 1.3 };
        *cam += (want - *cam) * (1.0 - (-3.0 * dt.max(0.0)).exp());
        // keep the static world (walls) between body and camera out of the view (pull in to the hit)
        let d = *cam - focus;
        let len = d.length();
        camera.pos = match physics.raycast_static(focus, d / len.max(1e-3), len) {
            Some(h) if len > 0.5 => focus + d / len * (h.distance - 0.3).max(0.5),
            _ => *cam,
        };
        camera.look_at(focus);
    }
}

/// eject188: a wall of the static city between two points (floors and ramps do not count).
fn wall188(physics: &PhysicsWorld, a: Vec3, b: Vec3) -> bool {
    physics.raycast_static(a, b - a, (b - a).length()).is_some_and(|h| h.normal.y.abs() < 0.6)
}

/// eject188: the thrown body slipped through a wall -> it is shown (and gets up) at its last spot in front of the wall.
fn hold188(c: &mut Crash53, w: &mut [Mat4], pi: usize, physics: &PhysicsWorld) {
    let pel = w[pi].w_axis.truncate();
    if !wall188(physics, c.safe188, pel) {
        c.safe188 = pel;
        c.held188 = false;
        return;
    }
    let s = c.safe188;
    let floor = physics.raycast_static(s + Vec3::Y * 0.3, Vec3::NEG_Y, 6.0).map_or(s.y, |h| h.point.y + 0.15);
    let by = Vec3::new(s.x, pel.y.clamp(floor.min(s.y), s.y.max(floor)), s.z) - pel;
    for m in w.iter_mut() { m.w_axis += by.extend(0.0); }
    if !std::mem::replace(&mut c.held188, true) { log::info!("eject188: thrown body went through a wall at {pel:.2?} -> held at {s:.2?}"); }
}

/// eject188: the get-up spot: 0.4 m clear of walls (GUESSED; the walking capsule has a 0.3 m radius), never across one.
fn stand188(p: Vec3, physics: &PhysicsWorld) -> Vec3 {
    let mut at = p;
    for k in 0..8 {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        let o = at + Vec3::Y * 0.4;
        let Some(h) = physics.raycast_static(o, Vec3::new(a.sin(), 0.0, a.cos()), 0.4) else { continue };
        let n = h.normal.with_y(0.0).normalize_or_zero();
        if h.normal.y.abs() >= 0.6 || n == Vec3::ZERO { continue; }
        let gap = (o - h.point).dot(n);
        at += n * (0.4 * gap.signum() - gap);
    }
    if wall188(physics, p + Vec3::Y * 0.4, at + Vec3::Y * 0.4) { p } else { at }
}

fn idle_anim53(t: f32) -> stilwater_move::Animation {
    let name = "gml1_bs_sd";
    let duration = crate::movement::clip_info().and_then(|ci| ci.clips.iter().find(|c| c.0 == name).map(|c| c.1)).unwrap_or(1.0);
    stilwater_move::Animation { name: name.to_string(), time: t % duration.max(0.01), duration, looping: true, blend: 0.0 }
}

/// bike53: hand the body back to walking (got = stood up via the get-up clip; else stay where dismount put him).
fn crash53_end(c: &Crash53, player: &mut Player, got: bool) {
    player.set_vehicle_body(None);
    player.set_in_vehicle(false);
    if got {
        let feet = c.model.w_axis.truncate() + Vec3::Y * 0.05;
        player.place(feet, c.yaw - std::f32::consts::PI);
    }
    log::info!("bike53: crash sequence done after {:.2} s ({})", c.total, if got { "got up" } else { "aborted" });
}

/// bike53: first car box the bike touches it is closing on: (push dir car -> bike, closing speed m/s).
fn car_hit53(b: &BikeSim, traffic: Option<&crate::traffic::TrafficRuntime>, physics: &PhysicsWorld) -> Option<(Vec3, f32)> {
    let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
    let rb = glam::Quat::from_rotation_y(b.yaw);
    let bc = b.position + Vec3::Y * 0.6;
    let bvel = b.forward() * b.speed;
    let mut boxes: Vec<(Vec3, glam::Quat, Vec3, Vec3)> = Vec::new();
    if let Some(t) = traffic {
        for c in &t.director.cars {
            let h = (c.model.bbox_max - c.model.bbox_min) * 0.5;
            boxes.push((c.sim.position + c.sim.rotation * ((c.model.bbox_max + c.model.bbox_min) * 0.5), c.sim.rotation, h, c.sim.velocity));
        }
    }
    for vid in physics.vehicle_ids() {
        if let Some(v) = physics.vehicle(vid) {
            boxes.push((v.sim.position + v.sim.rotation * v.chassis.center, v.sim.rotation, v.chassis.half, v.sim.velocity));
        }
    }
    for (cc, cr, h, cv) in boxes {
        if (cc.y - bc.y).abs() > 3.0 || flat(cc - bc).length() > 8.0 {
            continue;
        }
        if stilwater_traffic2::director::obb_overlap_xz(bc, rb, Vec3::new(0.4, 0.6, 1.05), cc, cr, h).is_none() {
            continue;
        }
        let d = flat(bc - cc).normalize_or_zero();
        let closing = (flat(cv) - bvel).dot(d);
        if closing > 0.0 {
            return Some((d, closing));
        }
    }
    None
}

/// crash132 CRASH132 (#174): bikes hit by the player's car are pushed / knocked over with the retail bike mass (old: the push was
/// dropped, the bike box stayed put and stopped the car like a wall). STILWATER_CRASH132=0 = old.
pub fn crash132_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CRASH132").map_or(true, |v| v.trim() != "0"))
}
/// crash132: rider mass added to a ridden bike's box (kg, GUESSED). crash133: no retail human mass exists in the SR1/SR2 tables or
/// recomp (anim_simulation masses are 0..1 bone weights; sr2_rag91 BODY_KG91 77 is GUESSED too) -> stays GUESSED.
const RIDER132: f32 = 80.0;
/// crash132: push (m/s) that knocks an upright bike over: parked / ridden (GUESSED). crash133: stays GUESSED - SR1 has no bikes
/// (recomp has no bike code) and the SR2 bike / gameplay_constants tables carry no knock-over value (nearest retail: SR2 hit_by_car
/// ragdoll_vel_threshold_mph_npc 5 mph = 2.2 m/s, a pedestrian rule).
pub(crate) const KNOCK132_PARKED: f32 = 1.0;
pub(crate) const KNOCK132_RIDDEN: f32 = 2.5;
/// crash132: slide deceleration of a pushed bike (m/s^2, GUESSED ~0.5 g, metal on asphalt). crash133: stays GUESSED (no retail
/// lying-bike friction; SR2 Wheel_Friction 0.5/0.7 are tyre values).
const SLIDE132: f32 = 5.0;

/// car125 BIKEBOX125 (#121): STILWATER_BIKEBOX125=0 = old (bikes not solid for the on-foot player).
pub(crate) fn bikebox125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BIKEBOX125").map_or(true, |v| v.trim() != "0"))
}
