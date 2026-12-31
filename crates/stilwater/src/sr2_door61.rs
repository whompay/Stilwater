// SPDX-License-Identifier: Apache-2.0
//! door61: real doors in SR2 interiors (tss01 prison): door leaves split out of their chunk mesh, swing about a hinge,
//! per-door collision while closed. Behind STILWATER_DOOR61.

use glam::{Quat, Vec3};
use sr_physics::PhysicsWorld;
use sr_render::{GpuMesh, MeshData, Renderer};
use std::collections::{HashMap, HashSet};

/// door61: STILWATER_DOOR61=0 = old behaviour (door leaves baked into the chunk mesh + collision, never move).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DOOR61").map_or(true, |v| v.trim() != "0"))
}

/// door62: STILWATER_DOOR62=0 = door61 behaviour (no collision while a door is open). Default ON.
pub(crate) fn on62() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_DOOR62").map_or(true, |v| v.trim() != "0"))
}

/// door63: STILWATER_DOOR63=0 = door62 behaviour. ON: E/F opens the nearest door within INTERACT63 m, push reach 1.0 m with a
/// softer 'toward' test, locked doors answer a push/E with a toast + clunk (no more silent doors).
pub(crate) fn on63() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_DOOR63").map_or(true, |v| v.trim() != "0"))
}
const INTERACT63: f32 = 1.5;
/// door63: message for the SR2 toast line (gamesel56 shows it)
static MSG63: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);
pub(crate) fn take_msg63() -> Option<String> { MSG63.lock().ok().and_then(|mut g| g.take()) }

// GUESSED feel values (retail door physics constants not found): open 90 deg in 0.45 s, close after 4 s with nobody near.
const OPEN_ANGLE: f32 = std::f32::consts::FRAC_PI_2;
const OPEN_SPEED: f32 = OPEN_ANGLE / 0.45;
const CLOSE_SPEED: f32 = OPEN_ANGLE / 0.9;
const CLOSE_AFTER: f32 = 4.0;
/// player within this of the leaf (horizontal, m) and moving toward it pushes it open (task: ~0.8 m)
const PUSH_REACH: f32 = 0.8;
/// npcs walk through doors: within this of the leaf opens it (GUESSED)
const NPC_REACH: f32 = 1.0;

/// One door leaf (engine space).
pub(crate) struct Leaf {
    pub name: String,
    pub chunk: String,
    pub inst: usize,
    /// hinge = the instance origin (VERIFIED: every prison door leaf origin lies on one vertical edge of its bbox)
    pub hinge: Vec3,
    /// leaf direction hinge -> free edge (horizontal, unit) and width
    pub along: Vec3,
    pub width: f32,
    pub height: f32,
    pub cell: bool,
    pub locked: bool,
    pub angle: f32,
    pub target: f32,
    /// opened by the mission script (door_open): stays open until door_close
    pub held: bool,
    /// last mission door_is_open state seen (script open/close act on its edges only)
    seen_open: bool,
    idle: f32,
    base: MeshData,
    gpu: Option<GpuMesh>,
    _tex: Vec<std::sync::Arc<sr_render::GpuTexture>>,
    shown_angle: f32,
    col: bool,
    /// door62: leaf angle the current collider was built at
    col_angle: f32,
    tris: Vec<[u32; 3]>,
    /// door65: level-object record flags word (@64); 0x2000 = usable door (see sr2_door65::usable)
    pub flags65: u32,
    /// story67: script mesh mover this leaf belongs to (lowercase cts mover name, e.g. tss01_$mmcourtyard_door): opened /
    /// closed by door_open / door_close only, slower swing (gate)
    pub mover67: Option<String>,
    /// esc72 GATE72: car-rammed leaf dynamics: angular velocity (rad/s) and phase (0 none, 1 flung open, 2 rebounding off the end stop)
    vel72: f32,
    crash72: u8,
}

impl Leaf {
    fn col_name(&self) -> String { format!("door61:{}:{}", self.chunk, self.inst) }
    fn far_edge(&self, a: f32) -> Vec3 { self.hinge + Quat::from_rotation_y(a) * self.along * self.width }
    /// horizontal distance from p to the leaf segment at its current angle (inf when outside its height band)
    fn dist(&self, p: Vec3) -> f32 {
        if p.y < self.hinge.y - self.height * 0.5 - 0.6 || p.y > self.hinge.y + self.height * 0.5 { return f32::INFINITY; }
        let (a, b) = (self.hinge.with_y(0.0), self.far_edge(self.angle).with_y(0.0));
        let q = p.with_y(0.0);
        let t = ((q - a).dot(b - a) / (b - a).length_squared().max(1e-6)).clamp(0.0, 1.0);
        q.distance(a + (b - a) * t)
    }
    fn closest(&self, p: Vec3) -> Vec3 {
        let (a, b) = (self.hinge.with_y(0.0), self.far_edge(self.angle).with_y(0.0));
        let q = p.with_y(0.0);
        let t = ((q - a).dot(b - a) / (b - a).length_squared().max(1e-6)).clamp(0.0, 1.0);
        a + (b - a) * t
    }
    /// open away from `from` (engine pos): rotation sign so the free edge moves away from the pusher.
    fn open_from(&mut self, from: Vec3) {
        if self.target != 0.0 { self.idle = 0.0; return; }
        let n = Vec3::new(self.along.z, 0.0, -self.along.x); // d(edge)/d(angle) at angle 0
        let s = (from - self.hinge).with_y(0.0).dot(n);
        self.target = if s > 0.0 { -OPEN_ANGLE } else { OPEN_ANGLE };
        self.idle = 0.0;
    }
    /// door62: collision vertices at the current angle
    fn posed_positions(&self) -> Vec<[f32; 3]> {
        let q = Quat::from_rotation_y(self.angle);
        self.base.positions.iter().map(|p| (self.hinge + q * (Vec3::from(*p) - self.hinge)).into()).collect()
    }
    fn posed(&self) -> MeshData {
        let mut m = self.base.clone();
        let q = Quat::from_rotation_y(self.angle);
        for p in m.positions.iter_mut() { let v = self.hinge + q * (Vec3::from(*p) - self.hinge); *p = v.into(); }
        for n in m.normals.iter_mut() { *n = (q * Vec3::from(*n)).into(); }
        m
    }
}

#[derive(Default)]
pub(crate) struct Doors61 {
    pub leaves: Vec<Leaf>,
    scanned: HashSet<String>,
    /// mission door (lowercase cts name) -> leaf index (None = no leaf found)
    resolved: HashMap<String, Option<usize>>,
    /// leaves of unlocked mission doors with an on_door_opened callback (QA autopilot pushes them)
    cb_leaf: HashSet<usize>,
    log_t: f32,
    /// door63: E/F pressed near a door (player pos) - handled in the next frame()
    interact63: Option<Vec3>,
    /// door63: seconds until the next 'locked' feedback
    locked_cd63: f32,
    /// door65: the player's last move direction (facing proxy for the prompt)
    face65: Vec3,
    /// story67: seconds the player has stood at a closed script gate (assist)
    assist67: f32,
    /// story69: seconds left of a car-rammed (fast) gate swing
    car69: f32,
}

/// door61: level-object 80-byte records of a chunk (VERIFIED layout, see sr2_cutscene::chunk_hide_instances):
/// [u32 index][u32][u32 -1][u32 -1][bbox min 3 f32][f32][bbox max 3 f32][f32][u32 0][u32 crc(name)], drawn instance = index + 1.
/// doorcol65: settled door leaves always collide (see frame()). STILWATER_DOORCOL65=0 = old proximity drop.
/// story66: STILWATER_DOOR66 (default ON, =0 = only sr2_int* chunks): door leaves are also split out of the prison's exterior
/// city chunk sr2_chunk151. VERIFIED retail (story66_probe dump): sr2_chunk151 holds PI_vkp_jail_FDoor29 (1632.71 33.23 -1081.59,
/// flags 0x18022000 = usable) exactly at the tss01 run & gun nav tss01_$courtyard3 (1632.82 31.92 -1081.70) - the exit to the
/// yard on the way to the docks - and PI_vkp_jail_FDoor28 above it (y 41.2). Before, the leaf stayed static chunk geometry:
/// solid, no prompt -> user stuck (USER s66 item 9). Only chunk151 (GUESSED scope: other city doors not checked).
pub(crate) fn door66_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(door66_on_raw146); } door66_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn door66_on_raw146() -> bool { std::env::var("STILWATER_DOOR66").map_or(true, |v| v.trim() != "0") }
/// story66: chunks whose door leaves door61 splits out (sr2_map install)
pub(crate) fn scan_chunk66(name: &str) -> bool { name.starts_with("sr2_int") || (door66_on() && name == "sr2_chunk151") || (mover67_on() && MOVERS67.iter().any(|m| m.1 == name)) }
/// story67: STILWATER_MOVER67 (default ON since s68; =0 = old static gate).
pub(crate) fn mover67_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(mover67_on_raw146); } mover67_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn mover67_on_raw146() -> bool { std::env::var("STILWATER_MOVER67").map_or(true, |v| v.trim() != "0") } // s68: default ON (verified job tex16_7946)
/// story67: script mesh movers whose meshes are plain chunk instances: (cts mover name lowercase, chunk, instance, retail origin).
/// VERIFIED retail geometry (story67_probe, job 7942): the iron double gate right in front of tss01_$wp11 (1600.07 24.97 -1023.15,
/// the gate the player stopped at in story66 job 7762 / the user's c65_3 run) = sr2_chunk140 instances 2441 (east leaf,
/// x 1600.17..1603.27) + 2442 (west leaf, 1597.13..1600.17), y 25.12..29.78, plane z -1026.97; posts 2438/2440 stay static.
/// GUESSED link to tss01_$MMcourtyard_door (cts $Mover UID 35388, Chunk sr2_chunk151 = chunk151 mover table rec 0
/// 'PI_jail_MeshMover14'): the mover table holds no transform/mesh ref we can decode; it is the only script mover near wp11
/// (door_set_1, opened by tss01_player_entering_bridge). Leaves hinge on their outer edge (bbox edge away from the gate
/// centre) - GUESSED like the swing direction (away from the player) and the 2.5 s swing.
const MOVERS67: &[(&str, &str, usize, [f32; 3])] = &[
    ("tss01_$mmcourtyard_door", "sr2_chunk140", 2441, [1601.72, 27.38, -1026.97]),
    ("tss01_$mmcourtyard_door", "sr2_chunk140", 2442, [1598.65, 27.38, -1026.97]),
    // s68: 2nd iron double gate 9.4 m north (plane z -1017.6, same leaf size/flags 0x302; probe story68_gate2 job tex16_7948) that blocked
    // the player after wp11 on the way to the docks. No tss01 script mover drives it -> pseudo name, opened by ASSIST only (GUESSED).
    ("s68_$courtyard_gate2", "sr2_chunk140", 2444, [1601.75, 27.38, -1017.62]),
    ("s68_$courtyard_gate2", "sr2_chunk140", 2445, [1598.68, 27.38, -1017.63]),
];
/// story67: gate swing time (GUESSED; retail mover keyframe 'start' spans 0..0xfa0 = 4000 units, unit unknown)
const MOVER67_SWING: f32 = 2.5;
pub(crate) fn doorcol65_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(doorcol65_on_raw146); } doorcol65_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn doorcol65_on_raw146() -> bool { std::env::var("STILWATER_DOORCOL65").map_or(true, |v| v.trim() != "0") }

pub(crate) fn door_records(d: &[u8]) -> Vec<(String, usize, Vec3, Vec3, u32)> { // c65d: pub(crate) for the sweep test
    let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let f = |o: usize| f32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    // candidate names: ascii runs that look like door level objects
    let mut names: HashMap<u32, String> = HashMap::new();
    let mut s = 0;
    for i in 0..=d.len() {
        let ok = i < d.len() && (d[i].is_ascii_alphanumeric() || d[i] == b'_');
        if !ok {
            if i - s >= 5 && i - s < 64 {
                let n = String::from_utf8_lossy(&d[s..i]).to_string();
                let l = n.to_ascii_lowercase();
                if (l.contains("door") || l.contains("meshmover")) && !l.contains("fake") && !l.contains("power") && !l.contains("grate") {
                    names.insert(sr_formats::sr2_charmesh::sr2_name_crc(&n), n);
                }
            }
            s = i + 1;
        }
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut o = 0;
    while o + 56 <= d.len() {
        if u(o + 12) == u32::MAX && u(o + 8) == u32::MAX && let Some(n) = names.get(&u(o + 52)) && seen.insert(n.clone()) {
            let (lo, hi) = (Vec3::new(f(o + 16), f(o + 20), f(o + 24)), Vec3::new(f(o + 32), f(o + 36), f(o + 40)));
            if lo.is_finite() && hi.is_finite() { out.push((n.clone(), u(o) as usize + 1, lo, hi, d.get(o + 64..o + 68).map_or(0, |_| u(o + 64)))); } // door65: + record flags word @64
        }
        o += 4;
    }
    out
}

impl Doors61 {
    /// door63: interact key (E/F). True = a door leaf is within reach (key used).
    pub(crate) fn interact63(&mut self, player: Vec3) -> bool {
        if !on63() { return false; }
        let near = self.leaves.iter().filter(|l| !crate::sr2_door65::fixed(l.flags65)).map(|l| l.dist(player)).fold(f32::INFINITY, f32::min);
        if near > INTERACT63 { return false; }
        self.interact63 = Some(player);
        true
    }

    /// door61: called by sr2_map install() for an interior chunk: builds the door leaves once per chunk (their state is kept
    /// across re-installs) and returns the instances to leave out of the static chunk mesh + collision.
    pub(crate) fn scan(&mut self, renderer: &mut Renderer, chunk: &str, cpu: &[u8], gpu: &[u8]) -> HashSet<usize> {
        if self.scanned.contains(chunk) {
            return self.leaves.iter().filter(|l| l.chunk == chunk).map(|l| l.inst).collect();
        }
        self.scanned.insert(chunk.to_string());
        let t0 = std::time::Instant::now();
        let ipos = crate::sr2_cutscene::chunk_instance_positions(cpu);
        let mut out = HashSet::new();
        let mut n = 0;
        for (name, idx, lo, hi, flags65) in door_records(cpu) {
            let size = hi - lo;
            let diag = (size.x * size.x + size.z * size.z).sqrt();
            let Some(&org) = ipos.get(idx) else { continue };
            if crate::sr2_door93::city(chunk) && !crate::sr2_door93::is_leaf(lo, hi, org, flags65) { continue; } // door93: city chunks: usable leaves only
            let inbox = org.cmpge(lo - 0.25).all() && org.cmple(hi + 0.25).all();
            // a door leaf: 1.9..2.7 m tall, 0.8..1.7 m wide (bbox diagonal), origin on its edge
            if !inbox || !(1.9..2.7).contains(&size.y) || !(0.8..1.7).contains(&diag) { log::info!("door61: {chunk} {name} inst {idx} not a door leaf (size {size:.2}, origin in box {inbox})"); continue; }
            let only: HashSet<usize> = [idx].into_iter().collect();
            let c = match crate::sr2_chunk::decode_only(cpu, gpu, chunk, &only) { Ok(c) => c, Err(e) => { log::warn!("door61: {chunk} {name}: {e:#}"); continue } };
            if c.mesh.indices.is_empty() || c.mesh.indices.len() / 3 > 4000 { continue; }
            let hinge = Vec3::new(-org.x, org.y, org.z);
            // free edge = bbox corner farthest from the hinge (engine space)
            let (elo, ehi) = (Vec3::new(-hi.x, lo.y, lo.z), Vec3::new(-lo.x, hi.y, hi.z));
            let mut far = hinge;
            for x in [elo.x, ehi.x] { for z in [elo.z, ehi.z] { let p = Vec3::new(x, hinge.y, z); if p.with_y(0.0).distance(hinge.with_y(0.0)) > far.with_y(0.0).distance(hinge.with_y(0.0)) { far = p; } } }
            let along = (far - hinge).with_y(0.0).normalize_or(Vec3::X);
            let width = (far - hinge).with_y(0.0).length().clamp(0.6, 1.6);
            let l = name.to_ascii_lowercase();
            let cell = l.contains("celldoor") || l.starts_with("jaildoor") || l.contains("_jaildoor"); // GUESSED: barred cell doors stay locked unless the script unlocks them
            let tex = crate::sr2_assets::world_textures(renderer, &c.mesh, chunk.trim_end_matches("_al"), &c.colors);
            let tris: Vec<[u32; 3]> = c.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
            let gpu_mesh = renderer.upload_mesh(&c.mesh);
            log::info!("door61: {chunk} door {name} inst {idx} hinge {hinge:.2} along {along:.2} width {width:.2} tris {} cell {cell} flags65 {flags65:08x} usable {}", tris.len(), crate::sr2_door65::usable(flags65));
            self.leaves.push(Leaf { name, chunk: chunk.to_string(), inst: idx, hinge, along, width, height: size.y, cell, locked: cell, angle: 0.0, target: 0.0, held: false, seen_open: false, idle: 0.0, base: c.mesh, gpu: gpu_mesh, _tex: tex, shown_angle: 0.0, col: false, col_angle: 0.0, tris, flags65, mover67: None, vel72: 0.0, crash72: 0 });
            out.insert(idx);
            n += 1;
        }
        // story67: script mesh movers that are plain instances of this chunk (gate leaves): hinge on the outer bbox edge
        if mover67_on() {
            for (mname, mch, idx, rorg) in MOVERS67.iter().copied().filter(|m| m.1 == chunk) {
                let Some(&org) = ipos.get(idx) else { log::warn!("mover67: {chunk} has no instance {idx}"); continue };
                if org.distance(Vec3::from(rorg)) > 0.05 { log::warn!("mover67: {chunk} inst {idx} origin {org:.2} != {rorg:?} (data differs) - skipped"); continue; }
                let only: HashSet<usize> = [idx].into_iter().collect();
                let c = match crate::sr2_chunk::decode_only(cpu, gpu, chunk, &only) { Ok(c) => c, Err(e) => { log::warn!("mover67: {chunk} {idx}: {e:#}"); continue } };
                if c.mesh.indices.is_empty() { continue; }
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                for q in &c.mesh.positions { lo = lo.min(Vec3::from(*q)); hi = hi.max(Vec3::from(*q)); }
                // gate centre (engine) = mean origin of the mover's instances
                let parts: Vec<Vec3> = MOVERS67.iter().filter(|m| m.0 == mname).map(|m| Vec3::new(-m.3[0], m.3[1], m.3[2])).collect();
                let centre = parts.iter().copied().sum::<Vec3>() / parts.len().max(1) as f32;
                let size = hi - lo;
                let ymid = (lo.y + hi.y) * 0.5;
                // long horizontal axis = leaf width; hinge = the end of it farther from the gate centre
                let (a, b) = if size.x >= size.z { (Vec3::new(lo.x, ymid, (lo.z + hi.z) * 0.5), Vec3::new(hi.x, ymid, (lo.z + hi.z) * 0.5)) } else { (Vec3::new((lo.x + hi.x) * 0.5, ymid, lo.z), Vec3::new((lo.x + hi.x) * 0.5, ymid, hi.z)) };
                let (hinge, far) = if a.with_y(0.0).distance(centre.with_y(0.0)) >= b.with_y(0.0).distance(centre.with_y(0.0)) { (a, b) } else { (b, a) };
                let along = (far - hinge).with_y(0.0).normalize_or(Vec3::X);
                let width = (far - hinge).with_y(0.0).length();
                let tex = crate::sr2_assets::world_textures(renderer, &c.mesh, chunk.trim_end_matches("_al"), &c.colors);
                let tris: Vec<[u32; 3]> = c.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                let gpu_mesh = renderer.upload_mesh(&c.mesh);
                log::info!("mover67: {chunk} inst {idx} = mover {mname} leaf hinge {hinge:.2} along {along:.2} width {width:.2} height {:.2} tris {}", size.y, tris.len());
                self.leaves.push(Leaf { name: format!("{mname}#{idx}"), chunk: chunk.to_string(), inst: idx, hinge, along, width, height: size.y, cell: false, locked: true, angle: 0.0, target: 0.0, held: false, seen_open: false, idle: 0.0, base: c.mesh, gpu: gpu_mesh, _tex: tex, shown_angle: 0.0, col: false, col_angle: 0.0, tris, flags65: 0, mover67: Some(mname.to_string()), vel72: 0.0, crash72: 0 });
                out.insert(idx);
                n += 1;
            }
        }
        self.resolved.clear();
        log::info!("door61: {chunk}: {n} door leaves split out ({:.0} ms)", t0.elapsed().as_secs_f32() * 1000.0);
        out
    }

    /// door93: leaves of a city chunk decoded by a stream86 worker (sr2_door93::leaves): same leaf geometry as scan().
    pub(crate) fn add93(&mut self, renderer: &mut Renderer, chunk: &str, list: Vec<crate::sr2_door93::Leaf93>) {
        if list.is_empty() || self.scanned.contains(chunk) { return; }
        self.scanned.insert(chunk.to_string());
        let n = list.len();
        for d in list {
            let (lo, hi, org) = (d.lo, d.hi, d.org);
            let size = hi - lo;
            let hinge = Vec3::new(-org.x, org.y, org.z);
            let (elo, ehi) = (Vec3::new(-hi.x, lo.y, lo.z), Vec3::new(-lo.x, hi.y, hi.z));
            let mut far = hinge;
            for x in [elo.x, ehi.x] { for z in [elo.z, ehi.z] { let p = Vec3::new(x, hinge.y, z); if p.with_y(0.0).distance(hinge.with_y(0.0)) > far.with_y(0.0).distance(hinge.with_y(0.0)) { far = p; } } }
            let along = (far - hinge).with_y(0.0).normalize_or(Vec3::X);
            let width = (far - hinge).with_y(0.0).length().clamp(0.6, 1.6);
            let tex = crate::sr2_assets::world_textures(renderer, &d.mesh, chunk.trim_end_matches("_al"), &d.colors);
            let tris: Vec<[u32; 3]> = d.mesh.indices.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
            let gpu_mesh = renderer.upload_mesh(&d.mesh);
            log::info!("door93: {chunk} door {} inst {} hinge {hinge:.2} along {along:.2} width {width:.2} tris {} flags65 {:08x} (push door)", d.name, d.idx, tris.len(), d.flags);
            self.leaves.push(Leaf { name: d.name, chunk: chunk.to_string(), inst: d.idx, hinge, along, width, height: size.y, cell: false, locked: false, angle: 0.0, target: 0.0, held: false, seen_open: false, idle: 0.0, base: d.mesh, gpu: gpu_mesh, _tex: tex, shown_angle: 0.0, col: false, col_angle: 0.0, tris, flags65: d.flags, mover67: None, vel72: 0.0, crash72: 0 });
        }
        self.resolved.clear();
        log::info!("door93: {chunk}: {n} door leaves added (async)");
    }

    /// door61: chunks no longer resident -> drop their leaves (+ collision).
    pub(crate) fn retain_chunks(&mut self, keep: impl Fn(&str) -> bool, physics: &mut PhysicsWorld) {
        let before = self.leaves.len();
        self.leaves.retain(|l| { let k = keep(&l.chunk); if !k && l.col { physics.remove_static(&l.col_name()); } k });
        if self.leaves.len() != before {
            self.scanned.retain(|c| keep(c));
            self.resolved.clear();
        }
    }

    fn resolve(&mut self, io: &crate::sr2_mission::Io) {
        let mut names: Vec<&String> = io.doors.keys().filter(|n| !self.resolved.contains_key(*n)).collect();
        names.sort(); // deterministic: level-object names first pass below, nearest second
        for pass in 0..2 {
        for name in names.iter().copied() {
            let d = &io.doors[name];
            if self.resolved.contains_key(name) { continue; }
            if self.leaves.iter().any(|l| l.mover67.as_deref() == Some(name.as_str())) { self.resolved.insert(name.clone(), None); log::info!("door61: mission door {name} -> mover67 leaves"); continue; } // story67
            let base = name.split_once('_').map_or(name.as_str(), |(_, b)| b).trim_start_matches('_');
            let mut c = vec![base.to_string()];
            if let Some(b) = base.strip_suffix('0') { c.insert(0, b.to_string()); }
            let mut r = self.leaves.iter().position(|l| c.iter().any(|x| l.name.eq_ignore_ascii_case(x)));
            let how = if r.is_some() { "level object" } else { "nearest" };
            if r.is_none() && pass == 0 { continue; }
            let claimed: HashSet<usize> = self.resolved.values().flatten().copied().collect();
            if r.is_none() && let Some(p) = d.pos {
                // GUESSED: mesh movers without a level object: the closest leaf within 2.5 m of the door's nav
                let e = Vec3::new(-p.x, p.y, p.z);
                r = self.leaves.iter().enumerate().filter(|(i, _)| !claimed.contains(i)).filter(|(_, l)| (l.hinge.y - l.height * 0.5 - e.y).abs() < 2.0).map(|(i, l)| (i, l.dist(e.with_y(l.hinge.y)))).filter(|(_, x)| *x < 2.5).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i);
            }
            log::info!("door61: mission door {name} -> {} ({how})", r.map_or("none".to_string(), |i| format!("{}:{}", self.leaves[i].chunk, self.leaves[i].name)));
            self.resolved.insert(name.clone(), r);
        }
        }
    }

    /// door61: one step: mission door state <-> leaves, pushes (player moving into a door, npcs walking through),
    /// swing animation, collision while closed. Positions engine space; `push` = the player's move input (engine, xz).
    pub(crate) fn frame(&mut self, renderer: &mut Renderer, physics: &mut PhysicsWorld, player: Vec3, push: Vec3, io: Option<&mut crate::sr2_mission::Io>, dt: f32) {
        crate::sr2_door65::set_prompt(0); // door65
        if self.leaves.is_empty() { return; }
        if push.with_y(0.0).length_squared() > 0.01 { self.face65 = push.with_y(0.0).normalize(); } // door65
        let on65 = crate::sr2_door65::on65();
        let mut npcs: Vec<Vec3> = Vec::new();
        let mut io = io;
        let mut cbs = HashSet::new();
        if let Some(io) = io.as_deref_mut() {
            self.resolve(io);
            npcs = io.actors.values().filter(|a| !a.dead && !a.removed).map(|a| Vec3::new(-a.pos.x, a.pos.y, a.pos.z)).collect();
            for (name, d) in io.doors.iter_mut() {
                let Some(Some(i)) = self.resolved.get(name).copied() else { continue };
                d.leaf61 = true;
                if !d.cb.is_empty() && !d.locked { cbs.insert(i); }
                let l = &mut self.leaves[i];
                l.locked = d.locked;
                let (rise, fall) = (d.open && !l.seen_open, !d.open && l.seen_open);
                l.seen_open = d.open;
                if fall && l.held { l.held = false; l.target = 0.0; log::info!("door61: {} closed by script ({name})", l.name); }
                if rise && l.target == 0.0 { l.open_from(player); l.held = true; log::info!("door61: {} opened by script ({name})", l.name); crate::sr2_door61::sound(true, l.hinge); }
            }
        }
        self.cb_leaf = cbs;
        // story67: script mesh movers (gate leaves): door_open / door_close drive every leaf of the mover
        if let Some(io) = io.as_deref_mut() {
            // story67 ASSIST (GUESSED, STILWATER_MOVER67_ASSIST=0 = off): retail opens the courtyard gate only from the bridge
            // trigger (tss01_$open_doors, 2nd floor). A player who walked out through FDoor29 at ground level never crosses it and
            // stood at the closed gate for good (user c65_3, story66 7762). After 2 s pressed against a closed gate leaf the
            // mission opens it the same way (door_open on the mover).
            // story69 CAR69: retail tss01_courtyard_showdown (player enters tss01_$rush in the courtyard) sends cop car tss01_$v009 with
            // infinite mass along tss01_$path005 = n049 (outside) -> n050 (in the gate) -> n144: the car rams the gate leaves open
            // (havok bodies, flags 0x302), then c039/c040 get out. Here: a shown mission vehicle within 3.5 m of a closed leaf swings
            // that mover open away from the car. STILWATER_CAR69=0 = off.
            let mut car_from: Option<Vec3> = None;
            let mut car_v72 = 0.0f32; // esc72 GATE72: ramming car speed (m/s)
            self.car69 = (self.car69 - dt).max(0.0);
            if std::env::var("STILWATER_CAR69").map_or(true, |v| v.trim() != "0") {
                let cars: Vec<(String, Vec3)> = io.vehicles.iter().filter(|(_, v)| v.shown && !v.destroyed).map(|(n, v)| (n.clone(), Vec3::new(-v.pos.x, v.pos.y, v.pos.z))).collect();
                if let Some((m, cn, cp)) = self.leaves.iter().filter(|l| l.mover67.is_some() && l.target == 0.0).find_map(|l| cars.iter().find(|(_, c)| l.dist(*c) < 3.5).map(|(n, c)| (l.mover67.clone().unwrap(), n.clone(), *c))) {
                    let d = io.doors.entry(m.clone()).or_default();
                    if !d.open { d.open = true; car_from = Some(cp); self.car69 = 3.0; car_v72 = crate::sr2_esc67::cars_near69(cp, 3.0).iter().find(|c| c.0 == cn).map_or(10.0, |c| c.2.abs()); log::info!("mover67: CAR69 {cn} at {cp:.1} ({car_v72:.1} m/s) rams {m} open (retail tss01_courtyard_showdown path005)"); }
                }
            }
            // ASSIST fallback (GUESSED): s69 default = only after 12 s pressed against the gate (=1: old 2 s, =0 off) until the car is verified.
            let assist_s = match std::env::var("STILWATER_MOVER67_ASSIST").ok().as_deref().map(str::trim) { Some("0") => f32::MAX, Some("1") => 2.0, _ => 12.0 };
            let at_gate = self.leaves.iter().filter(|l| l.mover67.is_some() && l.target == 0.0 && l.angle == 0.0).find(|l| l.dist(player) < 1.6).and_then(|l| l.mover67.clone());
            self.assist67 = if at_gate.is_some() { self.assist67 + dt } else { 0.0 };
            let assist_s = if at_gate.as_deref().is_some_and(|m| m.to_ascii_lowercase().contains("mmcourtyard")) || assist_s == f32::MAX { assist_s } else { assist_s.min(2.0) }; // gate2: no retail opener known
            if self.assist67 > assist_s && let Some(m) = at_gate {
                self.assist67 = 0.0;
                let d = io.doors.entry(m.clone()).or_default();
                if !d.open { d.open = true; log::info!("mover67: ASSIST (GUESSED) player waited at the closed {m} -> opened"); }
            }
            for l in self.leaves.iter_mut().filter(|l| l.mover67.is_some()) {
                let Some(d) = io.doors.get_mut(l.mover67.as_deref().unwrap()) else { continue };
                d.leaf61 = true;
                let (rise, fall) = (d.open && !l.seen_open, !d.open && l.seen_open);
                l.seen_open = d.open;
                if fall && l.held { l.held = false; l.target = 0.0; log::info!("mover67: {} closing (door_close)", l.name); }
                if rise && l.target == 0.0 { l.open_from(car_from.unwrap_or(player)); l.held = true; log::info!("mover67: {} OPENING (door_open) player {player:.2}", l.name); crate::sr2_door61::sound(true, l.hinge);
                    // esc72 GATE72: rammed by the car -> the leaf is flung open (free edge faster than the car), bangs into its
                    // end stop, rebounds and comes to rest part-open on hinge friction (GUESSED physics; retail = havok bodies 0x302)
                    if car_from.is_some() && gate72_on() {
                        l.crash72 = 1;
                        l.vel72 = l.target.signum() * (car_v72.max(6.0) * 1.4 / (0.5 * l.width).max(0.5)).clamp(4.0, 12.0);
                        crate::sr2_sfx61::door_kick61(l.hinge); // GUESSED crash cue (DOOR_KICK_ME bang)
                        if let Some(cp) = car_from { crate::sr2_carfx73::ram73(cp, car_v72); } // carfx73: IMP_CAR_HARD + sparks + damage
                        log::info!("gate72: {} rammed at {car_v72:.1} m/s -> flung open at {:.1} rad/s", l.name, l.vel72);
                    }
                }
            }
        }
        let mut opened: Vec<usize> = Vec::new();
        let auto = std::env::var("STILWATER_SR2_AUTO57").is_ok_and(|v| v.trim() == "1");
        // door63: E/F = the nearest leaf in reach; locked feedback (rate limited)
        let key63 = self.interact63.take().and_then(|p| self.leaves.iter().enumerate().filter(|(_, l)| !crate::sr2_door65::fixed(l.flags65)).map(|(i, l)| (i, l.dist(p))).filter(|x| x.1 <= INTERACT63).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0));
        self.locked_cd63 = (self.locked_cd63 - dt).max(0.0);
        let (reach0, cosmin) = if on63() { (1.2, 0.1) } else { (PUSH_REACH, 0.3) };
        let mut locked63: Option<(String, Vec3)> = None;
        for (i, l) in self.leaves.iter_mut().enumerate() {
            // player pushes: close to the leaf and moving toward it
            let dp = l.dist(player);
            let keyed = key63 == Some(i);
            let fixed65 = crate::sr2_door65::fixed(l.flags65); // door65: not a usable door in retail (flag 0x2000 clear): never opened by the player / npcs
            // door65: the player no longer pushes doors open; only the action key (E/F) opens them
            let toward = keyed || (!on65 || crate::sr2_door93::push(&l.chunk) /* door93: city doors swing when walked into */) && push.with_y(0.0).length_squared() > 0.01 && push.with_y(0.0).normalize().dot((l.closest(player) - player.with_y(0.0)).normalize_or_zero()) > cosmin;
            let reach = if keyed { INTERACT63 } else { reach0 };
            if !fixed65 && l.locked && toward && (keyed || dp < 0.6) && dp < reach && l.target == 0.0 && locked63.is_none() { locked63 = Some((l.name.clone(), l.hinge)); }
            // door63: E on an open (not script-held) door closes it again
            if keyed && !on65 && !l.locked && l.target != 0.0 && !l.held { l.target = 0.0; l.idle = 0.0; log::info!("door63: {} closed by the player (E)", l.name); }
            let mut npc = if fixed65 { None } else { npcs.iter().find(|p| l.dist(**p) < NPC_REACH).copied() };
            // QA autopilot (AUTO57 teleports, no move input): standing next to a mission door with a callback = push
            if auto && npc.is_none() && dp < 1.5 && self.cb_leaf.contains(&i) { npc = Some(player); }
            if !fixed65 && l.target == 0.0 && !l.locked && !(keyed && l.angle != 0.0) && ((dp < reach && toward) || npc.is_some()) {
                let from = if dp < reach && toward { player } else { npc.unwrap() };
                l.open_from(from);
                opened.push(i);
                log::info!("door61: {} OPENED by {} (dist {:.2})", l.name, if dp < reach && toward { if keyed { "the player (E)" } else { "the player" } } else { "an npc" }, if dp < reach { dp } else { l.dist(from) });
                sound(true, l.hinge);
            }
            // auto close: nobody near for CLOSE_AFTER seconds (script-held doors stay open)
            if l.target != 0.0 && !l.held {
                let near = dp < 1.6 || npcs.iter().any(|p| l.dist(*p) < 1.6) || l.hinge.with_y(0.0).distance(player.with_y(0.0)) < l.width + 0.5;
                l.idle = if near { 0.0 } else { l.idle + dt };
                if l.idle > CLOSE_AFTER { l.target = 0.0; l.idle = 0.0; log::info!("door61: {} closing", l.name); }
            }
            // esc72 GATE72: rammed leaf dynamics (flung -> end stop bounce -> friction rest)
            if l.crash72 != 0 && l.target == 0.0 { l.crash72 = 0; l.vel72 = 0.0; } // door_close meanwhile
            if l.crash72 != 0 {
                let stop = l.target.abs();
                let s = l.target.signum();
                if l.crash72 == 1 { l.vel72 *= (-0.6 * dt).exp(); } else { let f = (3.5 + 1.8 * l.vel72.abs()) * dt; l.vel72 = if l.vel72.abs() <= f { 0.0 } else { l.vel72 - l.vel72.signum() * f }; }
                l.angle += l.vel72 * dt;
                if l.angle * s >= stop && l.vel72 * s > 0.0 {
                    l.angle = l.target;
                    let hit = l.vel72.abs();
                    l.vel72 = -l.vel72 * 0.25;
                    if l.crash72 == 1 { crate::sr2_sfx61::door_locked63(l.far_edge(l.angle)); log::info!("gate72: {} hit its end stop at {hit:.1} rad/s, rebounds", l.name); }
                    l.crash72 = 2;
                }
                // never swing back into the car's way (rammed): rest at least 0.82 x open (74 deg; job 8761: 45 deg leaves of the 6.1 m
                // gate2 left a 1.8 m gap and the car wedged on their colliders)
                if l.crash72 == 2 && l.angle * s < stop * 0.82 { l.angle = s * stop * 0.82; l.vel72 = 0.0; }
                if l.crash72 == 2 && l.vel72.abs() < 0.12 && self.car69 <= 0.0 /* no collider while the car still drives through */ {
                    l.crash72 = 0; l.vel72 = 0.0; l.target = l.angle;
                    log::info!("gate72: {} settled at {:.0} deg", l.name, l.angle.to_degrees());
                }
            } else
            // swing
            if l.angle != l.target {
                let sp = if l.mover67.is_some() && self.car69 > 0.0 && l.target != 0.0 { OPEN_ANGLE / 0.6 /* story69: rammed open by the car (GUESSED 0.6 s) */ } else if l.mover67.is_some() { OPEN_ANGLE / MOVER67_SWING } else if l.target == 0.0 { CLOSE_SPEED } else { OPEN_SPEED }; // story67: gates swing slower
                let d = l.target - l.angle;
                l.angle += d.signum() * (sp * dt).min(d.abs());
                if l.target == 0.0 && l.angle.abs() < 1e-3 { l.angle = 0.0; sound(false, l.hinge); }
            }
            // collision only while fully closed (and nobody standing in the doorway)
            if on62() {
                // door62: the leaf collides in every settled pose (closed or held open), rebuilt at the new angle; no collider
                // while it swings or while someone stands inside it (no pops/traps)
                let clear = dp > 0.35 && npcs.iter().all(|p| l.dist(*p) > 0.35);
                let want = l.angle == l.target && clear;
                let fresh = l.col && (l.col_angle - l.angle).abs() < 1e-4;
                // doorcol65: a settled leaf keeps its collider even with someone close (old: dropped within 0.35 m of the
                // leaf line = right where the 0.3 m player capsule stops -> walk through closed doors). STILWATER_DOORCOL65=0 = old.
                let keep65 = doorcol65_on() && fresh && l.angle == l.target;
                if keep65 && dp < 0.12 && (l.idle * 10.0).fract() < dt * 10.0 { log::info!("doorcol65: player inside closed leaf {} (dist {dp:.2})", l.name); }
                if l.col && !keep65 && (!want || !fresh) { physics.remove_static(&l.col_name()); l.col = false; physics.sync(); }
                if want && !l.col {
                    let pos = if l.angle == 0.0 { l.base.positions.clone() } else { l.posed_positions() };
                    if let Err(e) = physics.add_static_mesh(&l.col_name(), &pos, &l.tris) { log::warn!("door62: {} collision: {e}", l.name); }
                    l.col = true;
                    l.col_angle = l.angle;
                    physics.sync();
                    if l.angle != 0.0 { log::info!("door62: {} collider at open angle {:.0}", l.name, l.angle.to_degrees()); }
                }
            } else {
            let want_col = l.angle == 0.0 && l.target == 0.0 && dp > 0.35;
            if want_col != l.col {
                if want_col { match physics.add_static_mesh(&l.col_name(), &l.base.positions, &l.tris) { Ok(_) => l.col = true, Err(e) => { log::warn!("door61: {} collision: {e}", l.name); l.col = true; } } }
                else { physics.remove_static(&l.col_name()); l.col = false; }
                physics.sync();
            }
            } // door62
            if (l.angle - l.shown_angle).abs() > 1e-4 {
                l.gpu = renderer.upload_mesh(&l.posed());
                l.shown_angle = l.angle;
            }
        }
        // door95: E on one leaf of a city double door (gun store GSDoor01/02) opens its partner leaf too (same chunk, collinear,
        // centres < 2.2 m apart) - GUESSED retail feel (no retail double-door link decoded); old: the 2nd leaf stayed shut + prompt stayed.
        if crate::sr2_door93::on95() && let Some(k) = key63 && opened.contains(&k) && crate::sr2_door93::city(&self.leaves[k].chunk) {
            let (ck, ak, chunk) = { let l = &self.leaves[k]; (l.hinge + l.along * l.width * 0.5, l.along, l.chunk.clone()) };
            for j in 0..self.leaves.len() {
                let l = &mut self.leaves[j];
                if j == k || l.chunk != chunk || l.target != 0.0 || l.locked || crate::sr2_door65::fixed(l.flags65) { continue; }
                let c = l.hinge + l.along * l.width * 0.5;
                if c.with_y(0.0).distance(ck.with_y(0.0)) < 2.2 && (c.y - ck.y).abs() < 1.0 && l.along.dot(ak).abs() > 0.9 {
                    l.open_from(player);
                    opened.push(j);
                    log::info!("door95: {} OPENED with its double-door partner (E)", l.name);
                }
            }
        }
        // door65: retail action prompt 'Press %ls to open the door' for the closed, unlocked leaf the player faces in reach
        if on65 && !(crate::sr2_door93::on95() && crate::sr2_store89::open89()) /* door95: no door prompt over a store screen */ && let Some((_, _)) = self.leaves.iter().map(|l| (l, l.dist(player))).filter(|(l, d)| *d <= crate::sr2_door65::PROMPT_REACH && !crate::sr2_door65::fixed(l.flags65) && !l.locked && l.target == 0.0 && l.angle == 0.0 && !crate::sr2_door93::push(&l.chunk) /* door93 */)
            .filter(|(l, d)| *d < 0.3 || self.face65 == Vec3::ZERO || self.face65.dot((l.closest(player) - player.with_y(0.0)).normalize_or_zero()) > crate::sr2_door65::FACE_COS)
            .min_by(|a, b| a.1.total_cmp(&b.1)) {
            crate::sr2_door65::set_prompt(crate::sr2_door65::OPEN_DOOR_PROMPT);
        }
        if let Some((name, at)) = locked63 && self.locked_cd63 <= 0.0 {
            self.locked_cd63 = 2.0;
            log::info!("door63: {name} is LOCKED (push/E ignored)");
            crate::sr2_sfx61::door_locked63(at);
            if let Ok(mut g) = MSG63.lock() { *g = Some("Locked".into()); }
        }
        // pushed-open mission doors: door_is_open + on_door_opened (retail fires the callback when the door opens)
        if let Some(io) = io {
            for (name, d) in io.doors.iter_mut() {
                let Some(Some(i)) = self.resolved.get(name).copied() else { continue };
                if opened.contains(&i) && !d.open {
                    d.open = true;
                    self.leaves[i].seen_open = true;
                    if !d.cb.is_empty() {
                        let orig = io.orig.get(name).cloned().unwrap_or_else(|| name.clone());
                        log::info!("door61: mission door {orig} OPENED -> {}", d.cb);
                        io.fire.push((d.cb.clone(), vec![orig]));
                    }
                }
                let l = &mut self.leaves[i];
                if d.open && !l.held && l.target == 0.0 { d.open = false; l.seen_open = false; } // closing again by itself
            }
        }
        self.log_t += dt;
        if self.log_t > 2.0 {
            self.log_t = 0.0;
            if let Some((l, dd)) = self.leaves.iter().map(|l| (l, l.dist(player))).min_by(|a, b| a.1.total_cmp(&b.1)) && dd < 4.0 {
                log::info!("door61: nearest {} dist {dd:.2} angle {:.0} locked {} col {} player {player:.2}", l.name, l.angle.to_degrees(), l.locked, l.col);
            }
        }
    }

    /// door61: leaf meshes to draw (cutscene 'Level Object Hide' instances stay hidden).
    pub(crate) fn meshes<'a>(&'a self, hidden: &'a HashMap<String, HashSet<usize>>) -> impl Iterator<Item = &'a GpuMesh> + 'a {
        self.leaves.iter().filter(move |l| !hidden.get(&l.chunk).is_some_and(|h| h.contains(&l.inst))).filter_map(|l| l.gpu.as_ref())
    }

    /// door61: which side of the door plane `p` is on (QA log: the player passed the door).
    pub(crate) fn side(&self, name: &str, p: Vec3) -> Option<f32> {
        self.leaves.iter().find(|l| l.name.eq_ignore_ascii_case(name)).map(|l| (p - l.hinge).with_y(0.0).dot(Vec3::new(l.along.z, 0.0, -l.along.x)))
    }
}

/// door61: QA walk target `door61=<leaf name>[:front|:back]` (sr2_qa55 goto): the doorway centre 2.5 m in front of / 3 m
/// behind the door, sides fixed at the first call (the player's side = front), engine space.
pub(crate) fn qa_target(d: &Doors61, spec: &str, player: Vec3) -> Option<Vec3> {
    static SIDE: std::sync::Mutex<Option<HashMap<String, f32>>> = std::sync::Mutex::new(None);
    let (name, part) = spec.split_once(':').unwrap_or((spec, "back"));
    let l = d.leaves.iter().find(|l| l.name.eq_ignore_ascii_case(name))?;
    let n = Vec3::new(l.along.z, 0.0, -l.along.x);
    let centre = l.hinge + l.along * l.width * 0.5;
    let mut g = SIDE.lock().ok()?;
    let side = *g.get_or_insert_with(HashMap::new).entry(name.to_ascii_lowercase()).or_insert_with(|| if (player - l.hinge).dot(n) >= 0.0 { 1.0 } else { -1.0 });
    // door65: ':at' = just past the door plane, so a goto walks the player up against the closed leaf (then press E)
    Some(if part == "front" { centre + n * side * 2.5 } else if part == "at" { centre - n * side * 0.3 } else { centre - n * side * 3.0 }.with_y(player.y))
}

/// door61: door sound (sound61's sr2_sfx61 API once it exists; log only until then).
/// esc72 GATE72 (STILWATER_GATE72, =0 old 0.6 s linear swing): a car-rammed gate leaf is flung open, rebounds off its end stop
/// and settles part-open, with a bang. User s71: 'make the gate crash look good'.
pub(crate) fn gate72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GATE72").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn sound(open: bool, at: Vec3) {
    if crate::sr2_sfx61::on62() { crate::sr2_sfx61::door61(at, open); } // sound62: SFX_DOOR_OPEN / SFX_DOOR_CLOSE at the hinge
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use std::io::Write;

    fn w(d: &[u8], o: usize) -> u32 { u32::from_le_bytes(d[o..o + 4].try_into().unwrap()) }
    fn f(d: &[u8], o: usize) -> f32 { f32::from_le_bytes(d[o..o + 4].try_into().unwrap()) }

    /// door61: door level objects of the prison chunks (records, instances, mesh size), mover table, collision near doors.
    #[test]
    fn door61_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("door61: no SR2 install"); return };
        let mut log = String::new();
        for ch in ["sr2_intsrmisprison", "sr2_intsrmisprison02"] {
            let Some(d) = inst.read(&format!("{ch}.chunk_pc")) else { continue };
            let Some(g) = inst.read(&format!("{ch}.g_chunk_pc")) else { continue };
            let ipos = crate::sr2_cutscene::chunk_instance_positions(&d);
            // door62: raw chunk copy for offline decoding of the mover table
            if std::env::var("STILWATER_DOOR62_DUMP").is_ok() { let _ = std::fs::create_dir_all("../../_engine_scratch/s62"); let _ = std::fs::write(format!("../../_engine_scratch/s62/{ch}.chunk_pc"), &d); }
            // instance table offset (model word at +88)
            let mut pos = 256; let n = w(&d, pos) as usize; pos += 4 + n * 4;
            for _ in 0..n { let l = d[pos..].iter().position(|&x| x == 0).unwrap(); pos += l + 1; }
            pos = (pos + 15) & !15; let models = w(&d, pos) as usize; let inst_at = ((pos + 32 + models * 24) + 15) & !15;
            let mut runs = Vec::new(); let mut s = 0;
            for i in 0..=d.len() {
                let ok = i < d.len() && (d[i].is_ascii_alphanumeric() || b"_-. $".contains(&d[i]));
                if !ok { if i - s >= 5 { runs.push((s, String::from_utf8_lossy(&d[s..i]).to_string())); } s = i + 1; }
            }
            let names: Vec<String> = runs.iter().filter(|r| { let l = r.1.to_ascii_lowercase(); (l.contains("door") || l.contains("gate") || l.contains("mover")) && !l.ends_with(".tga") && !l.ends_with(".tgn") }).map(|r| r.1.clone()).collect();
            log += &format!("== {ch}: {} door-ish names, {} instances\n", names.len(), ipos.len());
            let t0 = std::time::Instant::now();
            for nm in &names {
                let h = sr_formats::sr2_charmesh::sr2_name_crc(nm).to_le_bytes();
                let mut i = 0; let mut found = false;
                while let Some(k) = d[i..].windows(4).position(|x| x == h) {
                    let at = i + k; i = at + 1;
                    if at < 52 || at % 4 != 0 { continue; }
                    let o = at - 52;
                    if w(&d, o + 12) != u32::MAX { continue; }
                    found = true;
                    let (lo, hi) = (Vec3::new(f(&d, o + 16), f(&d, o + 20), f(&d, o + 24)), Vec3::new(f(&d, o + 32), f(&d, o + 36), f(&d, o + 40)));
                    let idx = w(&d, o) as usize + 1;
                    let ip = ipos.get(idx).copied();
                    let inb = ip.is_some_and(|p| p.cmpge(lo - 0.25).all() && p.cmple(hi + 0.25).all());
                    let model = if idx < ipos.len() { w(&d, inst_at + idx * 96 + 88) } else { u32::MAX };
                    let rot = if idx < ipos.len() { (0..9).map(|j| (f(&d, inst_at + idx * 96 + 12 + j * 4) * 100.0).round() / 100.0).collect::<Vec<_>>() } else { vec![] };
                    let only: std::collections::HashSet<usize> = [idx].into_iter().collect();
                    let (tris, mlo, mhi) = match crate::sr2_chunk::decode_only(&d, &g, ch, &only) {
                        Ok(c) => { let mut a = Vec3::splat(1e9); let mut b = Vec3::splat(-1e9); for p in &c.mesh.positions { a = a.min(Vec3::from(*p)); b = b.max(Vec3::from(*p)); } (c.mesh.indices.len() / 3, a, b) }
                        Err(e) => { log += &format!("   decode err {e}\n"); (0, Vec3::ZERO, Vec3::ZERO) }
                    };
                    log += &format!("  {nm} rec@{o} w0..3 {:?} bbox {lo:.2}..{hi:.2} size {:.2} inst {idx} at {ip:?} inbox {inb} model {model} rot {rot:?} | mesh tris {tris} engine bbox {mlo:.2}..{mhi:.2} | tail {:?}\n", (0..4).map(|j| w(&d, o + j * 4) as i64).collect::<Vec<_>>(), hi - lo, (11..20).map(|j| w(&d, o + j * 4)).collect::<Vec<_>>());
                }
                if !found { log += &format!("  {nm}: no 80-byte record\n"); }
            }
            log += &format!("  decode_only total {:.0} ms\n", t0.elapsed().as_secs_f32() * 1000.0);
            // door61: world positions (prison range) as f32 triplets anywhere after the instances (mover position blocks)
            if ch == "sr2_intsrmisprison" {
                let mut hits = Vec::new();
                let mut o = 1060000;
                while o + 12 <= d.len().min(1140000) {
                    let (x, y, z) = (f(&d, o), f(&d, o + 4), f(&d, o + 8));
                    if (1590.0..1700.0).contains(&x) && (15.0..50.0).contains(&y) && (-1120.0..-1020.0).contains(&z) { hits.push(o); o += 12; } else { o += 4; }
                }
                log += &format!("  POS hits {} first {:?}\n", hits.len(), hits.iter().take(200).collect::<Vec<_>>());
                for &h in hits.iter().take(400) { if h >= 1100000 { log += &format!("   @{h} {:?} prev16 {:?}\n", (0..12).map(|j| (f(&d, h + j * 4) * 100.0).round() / 100.0).collect::<Vec<_>>(), (1..=4).map(|j| w(&d, h - j * 4)).collect::<Vec<_>>()); } }
                // names block
                let nb = 1133396; log += &format!("  NAMES {:?}\n", String::from_utf8_lossy(&d[nb - 40..nb + 1600]).replace('\0', "|"));
                log += &format!("  after table {:?}\n", (0..120).map(|j| (f(&d, 1112604 + j * 4) * 100.0).round() / 100.0).collect::<Vec<_>>());
            }
            if ch == "sr2_intsrmisprison" {
                let base = 1111288;
                for k in 0..47 { let o = base + k * 28; log += &format!("  MOVER[{k}] {:?}\n", (0..7).map(|j| w(&d, o + j * 4) as i64).collect::<Vec<_>>()); }
            }
        }
        println!("{log}");
        let _ = std::fs::create_dir_all("../../_engine_scratch/s61");
        let _ = std::fs::write("../../_engine_scratch/s61/door61_probe.txt", &log);
        let _ = std::io::stdout().flush();
    }
}
