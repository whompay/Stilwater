// SPDX-License-Identifier: Apache-2.0
//! veh65: SR2 mission vehicles as real cars (user item 4 "No cars in the first mission", tss01).
//! Every wheeled cts `$Vehicle` of the running SR2 mission (sr2_mission Io.vehicles, retail start nav pos/yaw) that
//! the script shows (group_create / group_show / vehicle_enter / teleport_vehicle) becomes an sr-physics vehicle in
//! the SR2 walk map's PhysicsWorld: retail SR2 mesh (sr2_cars::load_model -> build_car -> CarData::new_sr2, the
//! sr2cars41 traffic path) with its own SR2 handling row (sr2_cars::car_data), chassis collider (the walking player
//! bumps into it), wheels on the suspension, drawn here. Hidden / destroyed (group_destroy) = removed.
//! Script moves (vehicle_pathfind_to, teleport_vehicle) are applied to the physics car; otherwise the physics pose is
//! written back to Io.vehicles so vehicle natives / distances / riders follow the real car.
//! F within 3 m = get in and drive (W/S/A/D, Space handbrake = SR1 drive keys, GUESSED for SR2 PC), F = get out
//! (driver side). The player counts as rider '#player1#' (character_is_in_vehicle).
//! Boats / helicopters (no wheel hubs) stay sr2_flow62 draws (static). STILWATER_MISSIONVEH65=0 = old.

use crate::sr2_mission::Io;
use glam::{Mat4, Quat, Vec3};
use sr_physics::{PhysicsWorld, VehicleId};
use sr_render::{EntityInstance, FlyCamera, Renderer};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, channel};
use winit::keyboard::KeyCode;

/// veh65: STILWATER_MISSIONVEH65=0 = old (mission cars only via flow62 static draw).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MISSIONVEH65").map_or(true, |v| v.trim() != "0")) // esc66: default ON (7780 docks checkpoint + skip-ahead run: roadblock, T-in-road, run_gun cars; =0 old)
}

/// veh65: QA: STILWATER_MISSIONVEH65_SHOWALL=1 shows every wheeled cts vehicle at mission start (tour shots).
fn showall() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(showall_raw146); } showall_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn showall_raw146() -> bool { std::env::var("STILWATER_MISSIONVEH65_SHOWALL").is_ok_and(|v| v.trim() == "1") }
/// veh65: QA: STILWATER_MISSIONVEH65_QA="<secs>:<vehicle>;..." teleports the player next to a vehicle at mission time secs
/// and "<secs>:drive=<vehicle>" gets him in (scripted test drive with STILWATER_QA_KEYS61 W/A/D).
fn qa_plan() -> Vec<(f32, String)> {
    std::env::var("STILWATER_MISSIONVEH65_QA").unwrap_or_default().split(';').filter_map(|e| { let (t, v) = e.split_once(':')?; Some((t.trim().parse().ok()?, v.trim().to_ascii_lowercase())) }).collect()
}

/// Get in when the player is this close to a car body (m; SR1 drive.rs ENTER_RADIUS, GUESSED for SR2).
const ENTER_RADIUS: f32 = 3.0;
/// Police paint (GUESSED: no retail mission variant paint lookup yet; same as flow62).
const PAINT: [f32; 3] = [0.85, 0.85, 0.85];

/// kinds known to be wheeled (loaded here) - flow62 skips drawing these.
static OWNED: std::sync::Mutex<Option<HashSet<String>>> = std::sync::Mutex::new(None);
/// veh65: flow62 must not draw this kind (veh65 draws it as a physics car).
pub(crate) fn owns(kind: &str) -> bool { on() && OWNED.lock().ok().and_then(|g| g.as_ref().map(|s| s.contains(&kind.to_ascii_lowercase()))).unwrap_or(false) }

type Loaded = (String, anyhow::Result<Option<crate::drive::CarData>>);

struct Kind {
    car: sr_vehicle::Car,
    params: sr_vehicle::HandlingParams,
    m: crate::drive::CarModels,
}

struct Live {
    id: VehicleId,
    kind: String,
    /// physics body origin height above the cts nav (m)
    lift: f32,
    /// last game pos/yaw written to Io (script moves are detected against it)
    last: (Vec3, f32),
    /// float78: body origin height over the ground at rest (NaN = unknown) + retail spawn pos (engine)
    r78: f32,
    home78: Vec3,
}

/// What sr2_map applies this frame.
#[derive(Default)]
pub(crate) struct Out65 {
    /// driving: (player feet = seat, facing)
    pub ride: Option<(Vec3, f32)>,
    /// got out: walker feet
    pub exit: Option<Vec3>,
    /// jack77: player facing after the get-out clip (no camera snap)
    pub facing77: Option<f32>,
    /// jack77: walk to the car door (move input direction, engine)
    pub walk77: Option<Vec3>,
}

pub(crate) struct Veh65 {
    tx: Sender<Loaded>,
    rx: Receiver<Loaded>,
    asked: HashSet<String>,
    kinds: HashMap<String, Kind>,
    live: HashMap<String, Live>,
    io_ptr: usize,
    driving: Option<String>,
    want_toggle: bool,
    /// car positions (engine) of last frame for key()
    near: Vec<(String, Vec3)>,
    cam: Option<(Vec3, Vec3)>,
    log_t: f32,
    t: f32,
    qa: Vec<(f32, String)>,
    showall_done: bool,
    /// QA 'cam=<vehicle>': fixed camera on that car for 10 s (engine eye, look-at)
    qa_cam: Option<(String, f32)>,
    /// esc72 QA 'eye=x,y,z,lx,ly,lz' (engine): fixed world camera for 12 s (gate crash framing)
    qa_fix72: Option<(Vec3, Vec3, f32)>,
    qa_eye: Option<(Vec3, Vec3)>,
    /// jack77: animated get-in / jack / get-out sequence on this car (STILWATER_JACK77)
    j77: Option<(String, crate::sr2_jack77::Jack77)>,
    /// jack77: driver door opening per car (left open after the get-out, GUESSED closes when the car drives off)
    door77: HashMap<String, f32>,
    j77_seated: bool,
    /// jack77 CAM77: car box (body world, chassis centre, half) + player feet while getting in / out (camera kept outside the car)
    j77_box: Option<(Mat4, Vec3, Vec3, Vec3)>,
    /// jack77 QA 'w=<s>': hold throttle until this mission time
    qa_w77: f32,
}

impl Default for Veh65 {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { tx, rx, asked: HashSet::new(), kinds: HashMap::new(), live: HashMap::new(), io_ptr: 0, driving: None, want_toggle: false, near: Vec::new(), cam: None, log_t: 0.0, t: 0.0, qa: qa_plan(), showall_done: false, qa_cam: None, qa_fix72: None, qa_eye: None, j77: None, door77: HashMap::new(), j77_seated: false, j77_box: None, qa_w77: 0.0 }
    }
}

/// CPU load of one kind (thread): Some = wheeled car (>= 2 wheel hubs), None = boat / heli (flow62 draws it).
fn load(kind: &str) -> anyhow::Result<Option<crate::drive::CarData>> {
    let v = sr_formats::sr2_vehicle::load_sr2_vehicle(kind).map_err(|e| anyhow::anyhow!("{e}"))?;
    let hubs = v.parts.iter().filter(|p| p.block.is_none() && (p.kind == 2 || p.kind == 3)).count();
    if hubs < 2 { return Ok(None); }
    // SR2 handling row of the vehicle over the SR1 template (sr2cars41 traffic path); SR1 tables needed for the template.
    // esc67: the SR1 packfiles dir as the rest of the game finds it (SR1_PACKFILES / beside the exe / cwd); was the relative
    // 'packfiles' dir only -> on the user's PC (c66_1 log) every mission police car stayed a static flow62 prop.
    let opened = match crate::find_packfiles(None) { Some(d) if crate::sr2_esc67::on() => sr_formats::vpp::PackSet::open_dir(&d).map(|p| sr_tables::TableSet::from_packset(std::sync::Arc::new(p))).map_err(|e| anyhow::anyhow!("{} ({e})", d.display())), _ => sr_tables::TableSet::open_default().map_err(|e| anyhow::anyhow!("{e}")) };
    match opened {
        Ok(t) => { crate::sr2_cars::LIVERY71_SCOPE.with(|c| c.set(true)); let r = crate::sr2_cars::car_data(&t, kind); crate::sr2_cars::LIVERY71_SCOPE.with(|c| c.set(false)); Ok(Some(r?)) } // esc71 LIVERY71: retail livery for mission cars
        Err(e) => anyhow::bail!("veh65: SR1 tables (handling template) not found: {e}"),
    }
}

fn game_to_engine(p: Vec3) -> Vec3 { Vec3::new(-p.x, p.y, p.z) }

/// float78: STILWATER_FLOAT78=0 = old: (1) col65 gave the docks blob-shadow card planes (y 0) a collider, (2) mission cars rested on the
/// first surface under retail pos + 2 m and were never re-seated when better collision streamed in (sunk in / floating over the deck).
pub(crate) fn float78_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_FLOAT78").map_or(true, |v| v.trim() != "0"); log::info!("flags85: float78 {} (STILWATER_FLOAT78=0 off)", if on { "on" } else { "off" }); on }) // flags85: default ON (was env ==1 only; verified float78 9708, in PLAY_S78..S84)
}
/// float78: retail blob-shadow card material (sr2-simplediffuse1_s, diffuse genshadowcircle.tga).
pub(crate) fn blob_card78(m: &sr_formats::sr2_material::Sr2Material, names: &[String]) -> bool {
    m.shader == sr_hash::volition_crc(b"sr2-simplediffuse1_s")
        && matches!(m.slots.first(), Some(Some(sr_formats::sr2_material::Sr2TexSlot::Index(i))) if names.get((*i & 0xffff) as usize).is_some_and(|n| n.contains("genshadowcircle")))
}

/// float78: diagnostic: static surfaces under `p` (engine) from 3 m above, top down: "y name" (name = static collider whose skip changes the hit).
pub(crate) fn ground78(physics: &PhysicsWorld, p: Vec3) -> String {
    let mut o = p + Vec3::Y * 3.0;
    let mut out = Vec::new();
    for _ in 0..4 {
        let Some(h) = physics.raycast_static(o, Vec3::NEG_Y, 40.0) else { break };
        let name = physics.static_names().find(|n| physics.raycast_static_skip(o, Vec3::NEG_Y, 40.0, n).is_none_or(|k| (k.distance - h.distance).abs() > 0.01)).unwrap_or("?").to_string();
        out.push(format!("{:.2} {name} n{:.2}", h.point.y, h.normal.y));
        o = h.point - Vec3::Y * 0.05;
    }
    out.join(" | ")
}
static STATICS78: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// float78: STILWATER_FLOAT78_DIAG=1 = log the surfaces under each mission car at spawn + when collision streams (slow: name lookup).
fn diag78() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_FLOAT78_DIAG").is_ok_and(|v| v.trim() == "1")) }
thread_local! { static REST78: RefCell<HashMap<String, f32>> = RefCell::new(HashMap::new()); }
/// float78: the surface a parked car at retail engine pos `e` stands on: first static under e + 0.6 m (surfaces higher than that
/// above the retail height are roofs / cards / overpasses, not this car's ground).
fn ground_near78(physics: &PhysicsWorld, e: Vec3) -> Option<f32> { physics.raycast_static(e + Vec3::Y * 0.6, Vec3::NEG_Y, 50.0).map(|h| h.point.y) }
/// float78: after spawn_vehicle (rests on the first surface under e + 2 m): rest offset of this kind, then re-place the body on the
/// surface at the retail height. Returns (body pos, lift, rest offset).
fn snap78(physics: &mut PhysicsWorld, id: VehicleId, kind: &str, e: Vec3, sp: Vec3, lift: f32, yaw: f32, name: &str) -> (Vec3, f32, f32) {
    if !float78_on() { return (sp, lift, f32::NAN); }
    let r = match physics.raycast_static(e + Vec3::Y * 2.0, Vec3::NEG_Y, 50.0) {
        Some(g) => { let r = sp.y - g.point.y; REST78.with(|m| m.borrow_mut().insert(kind.to_string(), r)); r }
        None => REST78.with(|m| m.borrow().get(kind).copied()).unwrap_or(f32::NAN),
    };
    let Some(g) = ground_near78(physics, e) else { return (sp, lift, r) };
    if r.is_nan() { return (sp, lift, r); }
    let want = g + r;
    if (want - sp.y).abs() > 0.1 {
        physics.place_vehicle(id, Vec3::new(sp.x, want, sp.z), yaw);
        physics.set_controls(id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() });
        log::info!("float78: {name} spawn body y {:.2} -> {want:.2} (ground {g:.2} at retail y {:.2}, rest {r:.2})", sp.y, e.y);
        let p = Vec3::new(sp.x, want, sp.z);
        return (p, p.y - e.y, r);
    }
    (sp, lift, r)
}

/// jack77: the car as sr2_jack77 sees it this frame.
fn jack_car77(car: &sr_vehicle::Car, kind: &str, x: &sr_physics::Vehicle) -> crate::sr2_jack77::JackCar {
    let (seat, seat_h) = crate::sr2_drivers::seat_of(car).unwrap_or((Vec3::new(0.45, -0.3, 0.3), 0.65));
    let k = kind.to_ascii_lowercase();
    crate::sr2_jack77::JackCar { car_w: Mat4::from_rotation_translation(x.sim.rotation, x.sim.position), seat, seat_h, truck: k.contains("truck") || k.contains("pickup"), speed: x.sim.forward_speed(), steer: -x.controls.steer, vel: x.sim.velocity, half: x.chassis.half, center: x.chassis.center } // enterp86d: + chassis box
}

/// jack77: non-player riders of a car (name, seat index; party members who follow the player stay inside).
fn riders77(s: &Io, vn: &str) -> Vec<(String, usize)> {
    let Some(v) = s.vehicles.get(vn) else { return Vec::new() };
    v.riders.iter().filter(|r| !r.starts_with('#')).enumerate().map(|(i, r)| (r.clone(), s.seat62.get(r).copied().unwrap_or(i))).filter(|(r, _)| s.actors.get(r).is_none_or(|a| !a.follow && !a.dead)).collect()
}

impl Veh65 {
    pub(crate) fn driving(&self) -> bool { self.driving.is_some() }
    /// enter91: the player's mission car (enter / seated / exit) for sr2_combat::ride91 (car pushes / knocks fighters)
    pub(crate) fn car91(&self, physics: &PhysicsWorld) -> Option<crate::sr2_combat::Car91> { let vn = self.driving.as_ref()?; let x = physics.vehicle(self.live.get(vn)?.id)?; Some(crate::sr2_combat::Car91 { w: Mat4::from_rotation_translation(x.sim.rotation, x.sim.position), center: x.chassis.center, half: x.chassis.half, vel: x.sim.velocity }) } // enter91
    /// jack77: the player body is not drawn (old teleport drive only; the jack77 body sits in the car).
    pub(crate) fn hide_player(&self) -> bool { self.driving.is_some() && self.j77.is_none() }
    /// jack77 / cam77: the driving camera runs (seated; during the get-in / get-out the follow camera stays on the player).
    pub(crate) fn cam_on(&self) -> bool { self.driving.is_some() && self.j77.as_ref().is_none_or(|(_, j)| j.seated() && !j.exiting) }
    /// radio181: (name, vehicles.xtbl name) of the mission car the player sits in.
    pub(crate) fn radio181(&self) -> Option<(String, String)> { let n = self.driving.as_ref().filter(|_| self.cam_on())?; Some((n.clone(), self.live.get(n)?.kind.clone())) }
    /// traffic77: did frame() step the vehicle physics this frame (traffic77 then does not step twice)
    pub(crate) fn stepped77(&self) -> bool { on() && !self.live.is_empty() } // traffic77

    /// key F (walk mode): true = used (get in / out of a mission car).
    pub(crate) fn key(&mut self, code: KeyCode, feet: Vec3) -> bool {
        if !on() || code != KeyCode::KeyF { return false; }
        if self.driving.is_some() || self.near.iter().any(|(_, p)| p.distance(feet) < ENTER_RADIUS + 2.0) { self.want_toggle = true; return true; }
        false
    }

    /// chase camera while driving (GUESSED: behind + above the car, SR1 chase feel).
    pub(crate) fn camera(&self, camera: &mut FlyCamera) {
        if let Some((p, l)) = self.qa_eye { camera.pos = p; camera.look_at(l); camera.fov_y_deg = 60.0; return; }
        if crate::sr2_drivecam77::apply77(camera) { self.cam_out77(camera); return; } // cam77: STILWATER_DRIVECAM77=1 mouse-orbit driving camera
        if !self.cam_on() { self.cam_out77(camera); return; } // jack77: was driving.is_none()
        if let Some((p, l)) = self.cam { camera.pos = p; camera.look_at(l); camera.fov_y_deg = 65.0; }
    }

    /// jack77 CAM77: while the player gets in / out (or pulls a driver out) the follow camera must not sit inside the car body
    /// (9500 shots a_60..a_66) or behind it on the far side: keep it at least 0.6 m outside the chassis box on the player's
    /// side (GUESSED retail feel: camera stays behind/beside the player at the door), aimed at the player's chest.
    fn cam_out77(&self, camera: &mut FlyCamera) {
        let Some((cw, c, h, feet)) = self.j77_box else { return };
        let inv = cw.inverse();
        let mut lp = inv.transform_point3(camera.pos) - c;
        let pl = inv.transform_point3(feet) - c;
        let e = h + Vec3::splat(0.6);
        let side = if pl.x >= 0.0 { 1.0 } else { -1.0 };
        let inside = lp.x.abs() < e.x && lp.y.abs() < e.y && lp.z.abs() < e.z;
        let far_side = lp.x * side < e.x && lp.z.abs() < e.z && lp.y < e.y; // over / behind the car body from the player's view
        if !(inside || far_side) { return; }
        lp.x = side * e.x.max(pl.x * side + 1.2);
        lp.y = lp.y.max(pl.y + 1.4);
        camera.pos = cw.transform_point3(lp + c);
        camera.look_at(feet + Vec3::Y * 1.1);
    }

    fn despawn_all(&mut self, physics: &mut PhysicsWorld) {
        for (_, l) in self.live.drain() { physics.remove_vehicle(l.id); }
        self.driving = None;
        self.j77 = None; self.j77_seated = false; self.door77.clear(); // jack77
    }

    /// per frame (after the mission script): load kinds, spawn / remove / sync physics cars, drive.
    pub(crate) fn frame(&mut self, renderer: &mut Renderer, physics: &mut PhysicsWorld, io: Option<&Rc<RefCell<Io>>>, keys: &std::collections::HashSet<KeyCode>, feet: Vec3, dt: f32) -> Out65 {
        let mut out = Out65::default();
        crate::sr2_esc66::tick(io, dt); // esc66: chase goals, cops exit cars, skip catch-up
        if !on() { return out; }
        if crate::sr2_jack77::on() { let _ = crate::sr2_jack77::lib77(); } // jack77: background clip load
        let Some(io) = io else { crate::sr2_carfx73::frame73(&[], feet, dt); /* carfx73 */ crate::sr2_esc67::tick(None, dt); if !self.live.is_empty() { self.despawn_all(physics); log::info!("veh65: mission gone -> mission cars removed"); } self.near.clear(); return out; };
        let ptr = Rc::as_ptr(io) as usize;
        if ptr != self.io_ptr {
            if !self.live.is_empty() { log::info!("veh65: new mission instance (restart) -> {} cars removed", self.live.len()); }
            self.despawn_all(physics);
            self.io_ptr = ptr;
            self.t = 0.0;
            self.showall_done = false;
            self.qa = qa_plan();
            let s = io.borrow();
            let mut l: Vec<_> = s.vehicles.iter().map(|(n, v)| format!("{n}={}@({:.1} {:.1} {:.1}) yaw {:.0} group {}", v.kind, v.pos.x, v.pos.y, v.pos.z, v.yaw.to_degrees(), v.group)).collect();
            l.sort();
            log::info!("veh65: mission has {} cts vehicles: {}", l.len(), l.join(", "));
        }
        self.t += dt;
        let mut s = io.borrow_mut();
        if showall() && !self.showall_done && self.t > 1.0 {
            self.showall_done = true;
            let mut k = 0;
            for v in s.vehicles.values_mut() { if !v.destroyed && !v.shown { v.shown = true; k += 1; } }
            log::info!("veh65: QA SHOWALL: {k} vehicles shown");
        }
        // kinds to load
        for v in s.vehicles.values() {
            if !v.shown || v.kind.is_empty() { continue; }
            let k = v.kind.to_ascii_lowercase();
            if !self.asked.insert(k.clone()) { continue; }
            let tx = self.tx.clone();
            log::info!("veh65: loading vehicle kind {k}");
            std::thread::spawn(move || { let r = load(&k); let _ = tx.send((k, r)); });
        }
        while let Ok((k, r)) = self.rx.try_recv() {
            match r {
                Ok(Some(mut d)) => match crate::drive::upload(renderer, &mut d) {
                    Some(m) => {
                        log::info!("veh65: {k} uploaded as a physics car: {} wheels, mass {:.0} kg, max speed {:.1}, bbox {:?}..{:?}", m.wheels.len(), d.params.mass, d.params.max_speed, d.car.bbox_min, d.car.bbox_max);
                        OWNED.lock().unwrap().get_or_insert_with(HashSet::new).insert(k.clone());
                        self.kinds.insert(k, Kind { car: d.car.clone(), params: d.params.clone(), m });
                    }
                    None => log::warn!("veh65: {k}: upload failed"),
                },
                Ok(None) => log::info!("veh65: {k}: no wheel hubs (boat / heli) -> flow62 draws it (STILWATER_FLOW62)"),
                Err(e) => log::warn!("veh65: {k}: {e:#}"),
            }
        }
        // remove hidden / destroyed
        let gone: Vec<String> = self.live.keys().filter(|n| s.vehicles.get(*n).is_none_or(|v| !v.shown || v.destroyed)).cloned().collect();
        for n in gone {
            if let Some(l) = self.live.remove(&n) { physics.remove_vehicle(l.id); log::info!("veh65: {n} removed (hidden / destroyed)"); }
            if self.driving.as_deref() == Some(n.as_str()) { self.driving = None; }
            if self.j77.as_ref().is_some_and(|(v, _)| *v == n) { self.j77 = None; self.j77_seated = false; log::warn!("jack77: car {n} gone during the sequence"); } // jack77
        }
        // spawn newly shown
        let mut names: Vec<String> = s.vehicles.iter().filter(|(n, v)| v.shown && !v.destroyed && !self.live.contains_key(*n) && self.kinds.contains_key(&v.kind.to_ascii_lowercase())).map(|(n, _)| n.clone()).collect();
        names.sort();
        for n in names {
            let v = &s.vehicles[&n];
            let k = v.kind.to_ascii_lowercase();
            let kd = &self.kinds[&k];
            let e = game_to_engine(v.pos);
            let id = physics.spawn_vehicle(&kd.car, &kd.params, e, -v.yaw);
            physics.set_controls(id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() }); // parked: brakes on (GUESSED; 7500 v004 rolled 3.6 m without)
            let (sp, frozen) = physics.vehicle(id).map(|x| (x.sim.position, x.frozen)).unwrap_or((e, true));
            let lift = sp.y - e.y;
            let (sp, lift, r78) = snap78(physics, id, &k, e, sp, lift, -v.yaw, &n); // float78: rest on the surface at the retail height
            log::info!("veh65: SPAWN {n} ({k}) group {} at game ({:.2} {:.2} {:.2}) yaw {:.1} -> engine body ({:.2} {:.2} {:.2}) lift {lift:.2} frozen {frozen}", v.group, v.pos.x, v.pos.y, v.pos.z, v.yaw.to_degrees(), sp.x, sp.y, sp.z);
            if diag78() { log::info!("float78: SPAWN {n} ground under retail pos: {}", ground78(physics, e)); }
            if std::env::var("STILWATER_MISSIONVEH65_QACAM").is_ok_and(|x| x.trim() == "1") && !showall() && self.qa_cam.is_none() { self.qa_cam = Some((n.clone(), self.t + 6.0)); log::info!("veh65 QA: camera on new car {n}"); }
            crate::sr2_esc67::set_lights(&n, &kd.car); // esc69: retail light-bar points
            self.live.insert(n, Live { id, kind: k, lift, last: (v.pos, v.yaw), r78, home78: e });
        }
        // float78: diag: static set changed (collision streamed in / out) -> each live car body y vs the surfaces under it
        let sc = physics.static_count();
        if STATICS78.swap(sc, std::sync::atomic::Ordering::Relaxed) != sc && !self.live.is_empty() {
            if float78_on() { self.reseat78(physics); }
            if diag78() { for (n, l) in self.live.iter() { if let Some(x) = physics.vehicle(l.id) { log::info!("float78: statics {sc}: {n} body y {:.2} frozen {} asleep {} ground: {}", x.sim.position.y, x.frozen, x.asleep, ground78(physics, x.sim.position)); } } }
        }
        // script moves -> physics; else physics -> Io
        for (n, l) in self.live.iter_mut() {
            let Some(v) = s.vehicles.get_mut(n) else { continue };
            let driven = self.driving.as_deref() == Some(n.as_str());
            if !driven && let Some((xp, xf, xs, xy)) = physics.vehicle(l.id).map(|x| (x.sim.position, x.sim.forward(), x.sim.forward_speed(), x.yaw())) && crate::sr2_esc67::on() && let Some(c) = crate::sr2_esc67::path_frame(n, v, xp, xf, xs, dt) {
                // esc67: script path (vehicle_pathfind_to) driven as a physics car; physics pose -> Io
                physics.set_controls(l.id, c);
                let p = xp - Vec3::Y * l.lift;
                v.pos = Vec3::new(-p.x, p.y, p.z);
                v.yaw = -xy;
                l.last = (v.pos, v.yaw);
                continue;
            }
            if !driven && (v.moving || v.pos.distance(l.last.0) > 0.05 || (v.yaw - l.last.1).abs() > 0.01) {
                physics.place_vehicle(l.id, game_to_engine(v.pos) + Vec3::Y * l.lift, -v.yaw);
                l.last = (v.pos, v.yaw);
            } else if let Some(x) = physics.vehicle(l.id) {
                let p = x.sim.position - Vec3::Y * l.lift;
                v.pos = Vec3::new(-p.x, p.y, p.z);
                v.yaw = -x.yaw();
                l.last = (v.pos, v.yaw);
            }
        }
        // QA plan: teleport beside / get in
        while let Some((t, what)) = self.qa.first().cloned() && t <= self.t {
            self.qa.remove(0);
            if let Some(c) = what.strip_prefix("near=") {
                // QA: move that cts vehicle 6 m beside the player (collider / drive tests without leaving Carlos)
                if let Some(v) = s.vehicles.get_mut(c) { let e = feet + Vec3::new(6.0, 0.5, 0.0); v.pos = Vec3::new(-e.x, e.y, e.z); v.yaw = 0.0; v.shown = true; log::info!("veh65 QA: {c} moved beside the player to game {:?}", v.pos); }
                continue;
            }
            if let Some(e) = what.strip_prefix("eye=") { let v: Vec<f32> = e.split(',').filter_map(|x| x.trim().parse().ok()).collect(); if v.len() == 6 { self.qa_fix72 = Some((Vec3::new(v[0], v[1], v[2]), Vec3::new(v[3], v[4], v[5]), self.t + 12.0)); log::info!("veh65 QA: fixed camera {v:?}"); } continue; } // esc72
            if let Some(w) = what.strip_prefix("w=").and_then(|v| v.parse::<f32>().ok()) { self.qa_w77 = self.t + w; log::info!("jack77 QA: throttle {w} s"); continue; } // jack77 QA: hold W (bail test)
            if what == "f" { self.want_toggle = true; log::info!("jack77 QA: F"); continue; } // jack77: QA key F (get in / jack / get out)
            if let Some(c) = what.strip_prefix("cam=") { self.qa_cam = Some((c.to_string(), self.t + 10.0)); log::info!("veh65 QA: camera on {c}"); continue; }
            let (drive, vn) = match what.strip_prefix("drive=") { Some(v) => (true, v.to_string()), None => (false, what.clone()) };
            let Some(l) = self.live.get(&vn) else { log::warn!("veh65 QA: {vn} not live"); continue };
            if drive { if self.driving.is_none() { self.enter(&mut s, &vn); } } else if let Some(x) = physics.vehicle(l.id) {
                let side = x.sim.rotation * Vec3::new(x.chassis.center.x + x.chassis.half.x + 2.5, 0.0, 1.5);
                let p = x.sim.position + side;
                let f = physics.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 10.0).map_or(p, |h| h.point + Vec3::Y * 0.08);
                out.exit = Some(f);
                log::info!("veh65 QA: player beside {vn} at {f:?}");
            }
        }
        // enter / exit
        if std::mem::take(&mut self.want_toggle) {
            if crate::sr2_jack77::on() && let Some((vn, j)) = self.j77.as_mut() {
                // jack77: F seated = get out (animated / bail); F while getting in = ignored
                if let Some(l) = self.live.get(vn.as_str()) && let Some(x) = physics.vehicle(l.id) && let Some(kd) = self.kinds.get(&l.kind) {
                    let c = jack_car77(&kd.car, &l.kind, x);
                    if j.exit(&c) {
                        if j.phase == crate::sr2_jack77::Phase77::Bail { physics.set_controls(l.id, sr_vehicle::sim::Controls::default()); } else { physics.set_controls(l.id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() }); }
                        for v in s.vehicles.values_mut() { v.riders.retain(|r| r != "#player1#"); }
                    }
                }
            } else if let Some(vn) = self.driving.clone() {
                if let Some(l) = self.live.get(&vn) && let Some(x) = physics.vehicle(l.id) {
                    let side = x.sim.rotation * Vec3::new(x.chassis.center.x + x.chassis.half.x + 0.6, 0.0, 0.3);
                    let p = x.sim.position + side;
                    let f = physics.raycast_static(p + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map_or(p, |h| h.point + Vec3::Y * 0.08);
                    out.exit = Some(f);
                    physics.set_controls(l.id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() });
                }
                for v in s.vehicles.values_mut() { v.riders.retain(|r| r != "#player1#"); }
                log::info!("veh65: player gets out of {vn} -> {:?}", out.exit);
                self.driving = None;
            } else {
                let best = self.live.iter().filter_map(|(n, l)| physics.vehicle(l.id).map(|x| (n.clone(), x.sim.position.distance(feet)))).filter(|(_, d)| *d < ENTER_RADIUS + 2.0).min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((vn, _)) = best {
                    // jack77: animated get-in; a driver NPC inside = car-jack (pull him out)
                    let started = crate::sr2_jack77::on() && self.live.get(&vn).and_then(|l| physics.vehicle(l.id).zip(self.kinds.get(&l.kind)).map(|(x, kd)| jack_car77(&kd.car, &l.kind, x))).and_then(|c| {
                        let rs = riders77(&s, &vn);
                        log::info!("jack77: F at {vn}: riders {rs:?}");
                        crate::sr2_jack77::Jack77::start(&c, rs.iter().any(|(_, k)| *k == 0), feet, physics) // enterp86d: + feet / physics
                    }).map(|j| { self.j77 = Some((vn.clone(), j)); self.j77_seated = false; self.driving = Some(vn.clone()); }).is_some();
                    if !started { self.enter(&mut s, &vn); }
                }
            }
        }
        // jack77: run the get-in / jack / get-out sequence
        self.j77_box = None; // jack77 CAM77
        if let Some((vn, j)) = self.j77.as_mut() {
            let vn = vn.clone();
            match self.live.get(&vn).and_then(|l| physics.vehicle(l.id).zip(self.kinds.get(&l.kind)).map(|(x, kd)| jack_car77(&kd.car, &l.kind, x))) {
                Some(c) => {
                    let pr = j.update(&c, physics, feet, 0.0, dt);
                    self.j77_box = self.live.get(&vn).and_then(|l| physics.vehicle(l.id)).filter(|_| !(pr.seated && !j.exiting)).map(|x| (c.car_w, x.chassis.center, x.chassis.half, if pr.walk.is_some() { feet } else { pr.feet })); // jack77 CAM77
                    if pr.began {
                        // riders leave now: the driver is pulled out (victim clip), the others get out (cops fight, civilians flee)
                        let jacking = j.jacking();
                        for (r, k) in riders77(&s, &vn) { crate::sr2_esc66::exit77(&mut s, &r, k, jacking && k == 0); }
                    }
                    self.door77.insert(vn.clone(), if pr.door_r01 > 1e-3 { -pr.door_r01 } else { pr.door01 }); // enterp86d: < 0 = passenger door
                    if pr.seated && !self.j77_seated {
                        self.j77_seated = true;
                        for v in s.vehicles.values_mut() { v.riders.retain(|r| r != "#player1#"); }
                        if let Some(v) = s.vehicles.get_mut(&vn) { v.riders.push("#player1#".into()); }
                        log::info!("jack77: player seated in {vn} (drives it)");
                    }
                    if pr.out {
                        out.exit = Some(pr.feet);
                        out.facing77 = Some(pr.facing);
                        for v in s.vehicles.values_mut() { v.riders.retain(|r| r != "#player1#"); }
                        self.j77 = None; self.j77_seated = false; self.driving = None;
                        log::info!("jack77: player out of {vn} at {:?}", pr.feet);
                    } else if let Some(w) = pr.walk {
                        out.walk77 = Some(w);
                    } else {
                        out.ride = Some((pr.feet, pr.facing - std::f32::consts::PI));
                    }
                }
                None => { self.j77 = None; self.j77_seated = false; self.driving = None; }
            }
        }
        // jack77: an open driver door closes once the car drives off (GUESSED)
        for (n, d) in self.door77.iter_mut() {
            if self.j77.as_ref().is_some_and(|(v, _)| v == n) { continue; }
            if let Some(l) = self.live.get(n) && physics.vehicle(l.id).is_some_and(|x| x.sim.velocity.length() > 3.0) { *d = d.signum() * (d.abs() - 2.0 * dt).max(0.0); } // enterp86d: signed
        }
        drop(s);
        // drive
        if let Some(vn) = self.driving.clone() && let Some(l) = self.live.get(&vn) {
            let j = self.j77.as_ref().map(|(_, j)| (j.seated() && !j.exiting, j.phase == crate::sr2_jack77::Phase77::Bail)); // jack77
            let qa_w = self.qa_w77 > self.t; // jack77 QA 'w='
            let c = match j { None | Some((true, _)) => { let mut c = crate::app::sr2_pad187::steer187(crate::drive::DriveKeys::from_keys(keys).controls()); if qa_w { c.throttle = 1.0; c.brake = 0.0; c.handbrake = false; } c } Some((_, true)) => sr_vehicle::sim::Controls::default(), _ => sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() } };
            let c = crate::sr2_drive91::shape(crate::sr2_drive91::key_of(&vn), c, matches!(j, None | Some((true, _))) && !qa_w, physics, l.id, dt); // drive91
            physics.set_controls(l.id, c);
            if j.is_none() && let Some(x) = physics.vehicle(l.id) {
                let seat = crate::sr2_drivers::seat_of(&self.kinds[&l.kind].car).map(|s| s.0).unwrap_or(Vec3::new(0.45, -0.3, 0.3));
                out.ride = Some((x.sim.position + x.sim.rotation * seat, x.yaw()));
            }
        } else {
            for (n, l) in self.live.iter() { if crate::sr2_esc67::owns_path(n) { continue; } /* esc67 */ if physics.vehicle(l.id).is_some_and(|x| x.controls.throttle != 0.0 || x.controls.steer != 0.0) { physics.set_controls(l.id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() }); } }
        }
        // esc66: chase cars (vehicle_chase) steer to their target with the physics sim
        for (n, g) in crate::sr2_esc66::chase_goals() {
            if self.driving.as_deref() == Some(n.as_str()) { continue; }
            if let Some(l) = self.live.get(&n) && let Some(xp) = physics.vehicle(l.id).map(|x| x.sim.position) && let Some((p, y)) = crate::sr2_esc67::warp69(&n, xp, feet) {
                physics.place_vehicle(l.id, p + Vec3::Y * (l.lift.max(0.2) + 0.3), y); // esc69: off-road chase start -> onto the road (GUESSED)
            }
            if let Some(l) = self.live.get(&n) && let Some(x) = physics.vehicle(l.id) {
                let c = if crate::sr2_esc67::on() { crate::sr2_esc67::chase(&n, x.sim.position, x.sim.forward(), x.sim.forward_speed(), game_to_engine(g), dt) } else { crate::sr2_esc66::pursue(x.sim.position, x.sim.forward(), x.sim.forward_speed(), game_to_engine(g)) }; // esc67: road-lane chase
                physics.set_controls(l.id, c);
            }
        }
        for (n, l) in self.live.iter() { if self.driving.as_deref() != Some(n.as_str()) && crate::sr2_esc66::busy_veh86(n) { physics.set_controls(l.id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() }); } } // entern86d STOP86: no driving off while npcs get in / out
        if !self.live.is_empty() { physics.step_vehicles(dt); }
        if crate::sr2_carfx73::on() { let s = io.borrow(); let cars: Vec<crate::sr2_carfx73::Car73> = self.live.iter().filter_map(|(n, l)| physics.vehicle(l.id).map(|x| crate::sr2_carfx73::Car73 { name: n.clone(), kind: l.kind.clone(), pos: x.sim.position, rot: x.sim.rotation, vel: x.sim.velocity, rpm: x.sim.rpm, gear: x.sim.gear, throttle: x.controls.throttle, center: x.chassis.center, half: x.chassis.half, running: self.driving.as_deref() == Some(n.as_str()) || x.sim.velocity.length() > 1.0 || s.vehicles.get(n).is_some_and(|v| !v.riders.is_empty()) })).collect(); drop(s); crate::sr2_carfx73::frame73(&cars, feet, dt); } // carfx73: engine audio + effects
        for (n, l) in self.live.iter() { if let Some(x) = physics.vehicle(l.id) { crate::sr2_esc67::pose(n, x.sim.position, x.sim.rotation, x.chassis.center.y + x.chassis.half.y, x.chassis.half.x); } } // esc67: light bars / sirens
        crate::sr2_esc67::tick(Some(io), dt); // esc67: notoriety, sirens
        // camera + near list
        self.near = self.live.iter().filter_map(|(n, l)| physics.vehicle(l.id).map(|x| (n.clone(), x.sim.position))).collect();
        self.cam = self.driving.as_ref().and_then(|vn| self.live.get(vn)).and_then(|l| physics.vehicle(l.id)).map(|x| {
            let f = x.sim.forward();
            let f = Vec3::new(f.x, 0.0, f.z).normalize_or_zero();
            let want = x.sim.position - f * 7.0 + Vec3::Y * 2.6;
            let p = match self.cam { Some((p, _)) => p.lerp(want, 1.0 - (-6.0 * dt).exp()), None => want };
            (p, x.sim.position + Vec3::Y * 1.0)
        });
        crate::sr2_drivecam77::frame77(self.driving.as_ref().and_then(|vn| self.live.get(vn)).and_then(|l| physics.vehicle(l.id).map(|x| crate::sr2_drivecam77::Car77 { kind: l.kind.clone(), pos: x.sim.position, rot: x.sim.rotation, vel: x.sim.velocity, half: x.chassis.half, center: x.chassis.center, seated: self.cam_on() })), physics, keys, dt); // cam77: SR2 driving camera (mouse orbit)
        if self.qa_cam.as_ref().is_some_and(|c| c.1 < self.t) { self.qa_cam = None; }
        self.qa_eye = self.qa_cam.as_ref().and_then(|(c, _)| self.live.get(c)).and_then(|l| physics.vehicle(l.id)).map(|x| {
            let off = x.sim.rotation * Vec3::new(6.0, 0.0, 6.5) + Vec3::Y * 5.5; // front-left, above (GUESSED QA framing)
            // car73 QA: STILWATER_CAR73_ORBIT="r,h,deg/s,start deg" = close orbit round the car (look at the paint / glass / decals)
            if let Some(o) = std::env::var("STILWATER_CAR73_ORBIT").ok().map(|v| v.split(',').filter_map(|t| t.trim().parse::<f32>().ok()).collect::<Vec<_>>()).filter(|o| o.len() >= 4) {
                let a = (o[3] + o[2] * self.t).to_radians();
                let off = x.sim.rotation * Vec3::new(o[0] * a.sin(), 0.0, o[0] * a.cos()) + Vec3::Y * o[1];
                return (x.sim.position + off, x.sim.position + Vec3::Y * 0.5);
            }
            (x.sim.position + off, x.sim.position + Vec3::Y * 0.6)
        });
        if self.qa_fix72.is_some_and(|f| f.2 < self.t) { self.qa_fix72 = None; } // esc72
        if let Some((e, l, _)) = self.qa_fix72 { self.qa_eye = Some((e, l)); }
        self.log_t += dt;
        if self.log_t > 2.0 && !self.live.is_empty() {
            self.log_t = 0.0;
            let mut l: Vec<String> = self.live.iter().filter_map(|(n, l)| physics.vehicle(l.id).map(|x| format!("{n} ({:.1} {:.1} {:.1}) v {:.1}{}{}", x.sim.position.x, x.sim.position.y, x.sim.position.z, x.sim.velocity.length(), if x.frozen { " FROZEN" } else { "" }, if self.driving.as_deref() == Some(n.as_str()) { " DRIVEN" } else { "" }))).collect();
            l.sort();
            log::info!("veh65: {} live cars (player feet {feet:?}): {}", l.len(), l.join(", "));
        }
        out
    }

    /// float78: collision streamed in / out: parked cars (still at their retail spot, at rest, not driven) whose body is not at
    /// rest height over the surface at their retail height are re-placed there (sunk into the deck that arrived later / left
    /// floating on a surface that went away). A sleeping car never re-checked its ground before.
    fn reseat78(&mut self, physics: &mut PhysicsWorld) {
        for (n, l) in self.live.iter_mut() {
            if l.r78.is_nan() { l.r78 = REST78.with(|m| m.borrow().get(&l.kind).copied()).unwrap_or(f32::NAN); } // spawned frozen (no ground yet): rest offset of the kind
            if self.driving.as_deref() == Some(n.as_str()) || self.j77.as_ref().is_some_and(|(v, _)| v == n) || l.r78.is_nan() { continue; }
            let Some((p, yaw, sp)) = physics.vehicle(l.id).map(|x| (x.sim.position, x.yaw(), x.sim.velocity.length())) else { continue };
            if sp > 0.3 || Vec3::new(p.x - l.home78.x, 0.0, p.z - l.home78.z).length() > 1.0 { continue; }
            let Some(g) = ground_near78(physics, Vec3::new(p.x, l.home78.y, p.z)) else { continue };
            let want = g + l.r78;
            if (want - p.y).abs() > 0.5 { // settled cars sit ~0.27 m under the spawn rest height (suspension): only real sunk / floating cases
                physics.place_vehicle(l.id, Vec3::new(p.x, want, p.z), yaw);
                physics.set_controls(l.id, sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() });
                l.lift = want - l.home78.y;
                log::info!("float78: {n} re-seated after collision streaming: body y {:.2} -> {want:.2} (ground {g:.2})", p.y);
            }
        }
    }

    fn enter(&mut self, s: &mut Io, vn: &str) {
        self.driving = Some(vn.to_string());
        for v in s.vehicles.values_mut() { v.riders.retain(|r| r != "#player1#"); }
        if let Some(v) = s.vehicles.get_mut(vn) { v.riders.push("#player1#".into()); }
        log::info!("veh65: player gets in {vn} (drives it)");
    }

    /// draw every live mission car (body + wheels on the suspension).
    pub(crate) fn push<'a>(&'a self, physics: &PhysicsWorld, out: &mut Vec<EntityInstance<'a>>) {
        if !on() { return; }
        for (n, l) in self.live.iter() {
            let (Some(kd), Some(x)) = (self.kinds.get(&l.kind), physics.vehicle(l.id)) else { continue };
            let car = Mat4::from_rotation_translation(x.sim.rotation, x.sim.position);
            let paint = if crate::sr2_cars::livery71_on() { crate::sr2_cars::livery71_paint(&l.kind).unwrap_or(PAINT) } else { PAINT }; // esc71 LIVERY71
            // esc71 EXIT71: front doors swing open while (and after) the crew gets out
            let d77 = self.door77.get(n).copied(); // jack77: the player's driver door overrides the crew-exit value
            let d71 = match (crate::sr2_esc66::doors71(n), d77) { (Some(mut d), Some(x)) => { if x >= 0.0 { d[0] = x } else { d[1] = -x } Some(d) } (None, Some(x)) => Some(if x >= 0.0 { [x, 0.0] } else { [0.0, -x] }), (d, None) => d }; // enterp86d: < 0 = passenger door
            match (d71.filter(|d| d[0].max(d[1]) > 1e-3), kd.m.nodoor.as_ref()) {
                (Some(d), Some(nb)) => {
                    out.push(EntityInstance { model: nb, transform: car, palette: None, paint });
                    let geo = crate::veh_enter::front_doors(&kd.car);
                    for (part, dm) in &kd.m.doors {
                        if let Some(g) = geo.iter().find(|g| g.part == *part) {
                            let f = if g.side > 0.0 { d[0] } else { d[1] };
                            out.push(EntityInstance { model: dm, transform: car * g.transform(f), palette: None, paint });
                        }
                    }
                }
                _ => out.push(EntityInstance { model: &kd.m.body, transform: car, palette: None, paint }),
            }
            for (wi, rest, gm) in &kd.m.wheels { out.push(EntityInstance { model: gm, transform: car * Mat4::from(x.sim.wheel_offset(*wi)) * *rest, palette: None, paint }); }
        }
        let _ = Quat::IDENTITY;
    }
}

#[cfg(test)]
mod tests78 {
    use glam::Vec3;
    use std::collections::HashSet;
    /// float78: which collision surface (static coll / col65 prop instance) lies under the tss01 roadblock cop cars (y -1.3 deck vs y 0 plane).
    #[test]
    #[ignore = "requires retail SR2 PC archives"]
    fn float78_probe() {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("no SR2 install");
        // SAFETY: test process, set before any docks77_on() read (render skip of the blob card off -> see its draws)
        unsafe { std::env::set_var("STILWATER_DOCKS77", "0"); }
        {
            let ch = "sr2_chunk140";
            let (cpu, gpu) = (inst.read(&format!("{ch}.chunk_pc")).unwrap(), inst.read(&format!("{ch}.g_chunk_pc")).unwrap());
            let list = crate::sr2_col65::instances(&cpu, &HashSet::new()).unwrap_or_default();
            // flat + huge col65 meshes anywhere in the chunk
            for e in list.iter().filter(|e| !e.tris.is_empty()) {
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for v in &e.verts { lo = lo.min(Vec3::from(*v)); hi = hi.max(Vec3::from(*v)); }
                let ext = hi - lo;
                if ext.y < 0.05 && ext.x.max(ext.z) > 8.0 {
                    let only: HashSet<usize> = [e.index].into_iter().collect();
                    let draws = crate::sr2_chunk::decode_only(&cpu, &gpu, ch, &only).map(|c| c.mesh.draws.iter().map(|d| format!("{:?} {:?} tris {}", d.kind, d.texture, d.index_count / 3)).collect::<Vec<_>>()).unwrap_or_default();
                    println!("float78f {ch} FLAT col65 inst {} model {} flags {:#x} phys tris {} mesh {lo:.1}..{hi:.1} render {draws:?}", e.index, e.model, e.flags, e.tris.len());
                }
            }
        }
        let pts = [(-1477.19f32, -951.73f32), (-1474.58, -956.22), (-1528.7, -1048.43), (-1499.12, -1010.57), (-1460.0, -930.0), (-1440.0, -915.0)];
        let hit = |o: Vec3, a: Vec3, b: Vec3, c: Vec3| -> Option<f32> {
            let (v0, v1, v2) = (b - a, c - a, o - a);
            let den = v0.x * v1.z - v1.x * v0.z; if den.abs() < 1e-9 { return None; }
            let u = (v2.x * v1.z - v1.x * v2.z) / den; let v = (v0.x * v2.z - v2.x * v0.z) / den;
            (u >= 0.0 && v >= 0.0 && u + v <= 1.0).then(|| a.y + u * (b.y - a.y) + v * (c.y - a.y))
        };
        for ch in ["sr2_chunk140", "sr2_chunk140_al", "sr2_chunk140_props"] {
            let (Some(cpu), Some(gpu)) = (inst.read(&format!("{ch}.chunk_pc")), inst.read(&format!("{ch}.g_chunk_pc"))) else { println!("float78p {ch}: missing"); continue };
            let c = crate::sr2_chunk::decode(&cpu, &gpu, ch).expect("decode");
            let list = crate::sr2_col65::instances(&cpu, &HashSet::new()).unwrap_or_default();
            println!("float78p {ch}: static coll tris {} instances {} with col65 mesh {}", c.collision_triangles.len(), list.len(), list.iter().filter(|e| !e.tris.is_empty()).count());
            for (x, z) in pts {
                let o = Vec3::new(x, 50.0, z);
                let mut ys: Vec<String> = Vec::new();
                for t in &c.collision_triangles {
                    let q = |i: u32| Vec3::from(c.collision_vertices[i as usize]);
                    if let Some(y) = hit(o, q(t[0]), q(t[1]), q(t[2])) && y < 20.0 { ys.push(format!("{y:.2} static")); }
                }
                for e in &list {
                    for t in &e.tris {
                        let q = |i: u32| Vec3::from(e.verts[i as usize]);
                        if let Some(y) = hit(o, q(t[0]), q(t[1]), q(t[2])) && y < 20.0 { ys.push(format!("{y:.2} col65 inst {} model {} flags {:#x} visible {} box {:.1}..{:.1}", e.index, e.model, e.flags, e.visible, e.lo, e.hi)); }
                    }
                }
                // render tris (top 4) with texture
                let mut rs: Vec<(f32, String)> = Vec::new();
                let p = |i: u32| Vec3::from(c.mesh.positions[i as usize]);
                for d in &c.mesh.draws {
                    let r = d.first_index as usize..(d.first_index + d.index_count) as usize;
                    for t in c.mesh.indices[r].chunks_exact(3) {
                        if let Some(y) = hit(o, p(t[0]), p(t[1]), p(t[2])) && y < 20.0 { rs.push((y, format!("{:?} {:?}", d.kind, d.texture))); }
                    }
                }
                rs.sort_by(|a, b| b.0.total_cmp(&a.0)); rs.dedup_by(|a, b| (a.0 - b.0).abs() < 0.02);
                ys.sort(); ys.dedup();
                println!("float78p {ch} ({x:.0},{z:.0}) coll [{}] render [{}]", ys.join("; "), rs.iter().take(5).map(|(y, k)| format!("{y:.2} {k}")).collect::<Vec<_>>().join("; "));
            }
        }
    }
}
