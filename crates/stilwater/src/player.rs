// SPDX-License-Identifier: Apache-2.0
//! Walk mode: a capsule character on the city collision with a third-person
//! camera. V (or F1) toggles between the free camera and walk mode.
//!
//! Walk controls: WASD move relative to the camera yaw (run), Alt walk, Shift
//! sprint, C crouch, Space jump (climbs an obstacle ahead), mouse (right
//! button held or captured) orbits the camera. adopt1: the SR1 move state
//! machine (movement.rs) picks states, speeds and clips.
//!
//! Collision is streamed on its own worker thread: every chunk whose streaming
//! box is within [`COLLISION_RADIUS`] of the player gets its MOPP collision
//! decoded (`sr-collision`, fallback: render geometry) and inserted into the
//! physics world (`sr-physics`); chunks beyond [`DROP_RADIUS`] are removed.
//! While the ground under the player is not loaded yet the player is frozen.
//!
//! The player is drawn as a placeholder: a body box plus a small box on the
//! side it faces, rebuilt as a world-space mesh when it moves.

use crate::assets::{Assets, lower};
use crate::world::World;
use glam::Vec3;
use sr_physics::{Character, CharacterConfig, MoveInput, PhysicsWorld, StaticShape};
use sr_render::{DrawKind, DrawRange, FlyCamera, GpuMesh, MeshData, Renderer};
use stilwater_move::sr1::Sr1State;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use winit::keyboard::KeyCode;

/// Load collision for chunks whose box is this close (metres, horizontal).
pub const COLLISION_RADIUS: f32 = 200.0;
/// Drop collision for chunks farther than this.
pub const DROP_RADIUS: f32 = 320.0;
/// Third-person camera distance (move6: camera_follow.rs places the camera).
#[cfg(test)]
const CAM_DIST: f32 = crate::camera_follow::DISTANCE + 1.0;

/// Movement keys for one frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct WalkKeys {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub run: bool,
    pub jump: bool,
    pub walk: bool,   // adopt1: Alt = walk
    pub crouch: bool, // adopt1: C = crouch toggle
}

impl WalkKeys {
    pub fn from_keys(keys: &HashSet<KeyCode>) -> Self {
        let k = |c: KeyCode| keys.contains(&c);
        let arrows = !crate::pers159::emotekey165_on(); // pers165 EMOTEKEY165: Left / Right arrow = taunt / compliment on foot, not strafe
        Self {
            forward: k(KeyCode::KeyW) || k(KeyCode::ArrowUp),
            back: k(KeyCode::KeyS) || k(KeyCode::ArrowDown),
            left: k(KeyCode::KeyA) || (arrows && k(KeyCode::ArrowLeft)),
            right: k(KeyCode::KeyD) || (arrows && k(KeyCode::ArrowRight)),
            run: k(KeyCode::ShiftLeft) || k(KeyCode::ShiftRight),
            jump: k(KeyCode::Space),
            walk: k(KeyCode::AltLeft) || k(KeyCode::AltRight), // adopt1
            crouch: k(KeyCode::KeyC),                          // adopt1
        }
    }
}

enum CollState {
    Pending,
    Loaded(usize),
    Empty,
}

struct Built {
    name: String,
    shape: Result<StaticShape, String>,
    source: &'static str,
    millis: u128,
    waited: u128, // col33: ms in the queue before a worker took it
    /// col18: breakable-prop collider (people collide, cars pass), `<name>#soft`.
    soft: Option<StaticShape>,
    extras: String,
}

/// Background collision builder (one thread).
struct CollisionLoader {
    tx: Sender<String>,
    rx: Receiver<Built>,
    q33: Option<crate::col33::Queue>, // col33: N-worker priority queue (None = old single thread)
}

impl CollisionLoader {
    fn new(assets: Arc<Assets>) -> Self {
        hwy32_scan(assets.clone()); // world32
        let (tx, jobs) = channel::<String>();
        let (done, rx) = channel::<Built>();
        if crate::col33::on() {
            // col33: N builders share one re-rankable queue (the old FIFO thread is not started).
            let q = crate::col33::new_queue();
            let n = crate::col33::workers();
            log::info!("col33: {n} collision workers");
            for i in 0..n {
                let (assets, q, done) = (assets.clone(), q.clone(), done.clone());
                std::thread::Builder::new()
                    .name(format!("collision-{i}"))
                    .spawn(move || loop {
                        let job = crate::col33::pop(&q);
                        let waited = job.queued.elapsed().as_millis();
                        let t = Instant::now();
                        let (shape, source, soft, extras) = build_collision(&assets, &job.name);
                        let b = Built { name: job.name, shape, source, millis: t.elapsed().as_millis(), waited, soft, extras };
                        if done.send(b).is_err() {
                            return;
                        }
                    })
                    .ok();
            }
            drop(jobs);
            return Self { tx, rx, q33: Some(q) };
        }
        std::thread::Builder::new()
            .name("collision".into())
            .spawn(move || {
                while let Ok(name) = jobs.recv() {
                    let t = Instant::now();
                    let (shape, source, soft, extras) = build_collision(&assets, &name);
                    let b = Built { name, shape, source, millis: t.elapsed().as_millis(), waited: 0, soft, extras };
                    if done.send(b).is_err() {
                        return;
                    }
                }
            })
            .ok();
        Self { tx, rx, q33: None }
    }
}

/// world32 (user s32 item 7: "some places on the map have no collider on the roads"): the freeway
/// decks drawn by the exterior chunks (`tw_freeway*`, flag 0x001 = render only) have NO collision
/// there - retail keeps it in the highway chunks `sr_hwyNN*` (sr-collision road_audit32: 100 % of
/// the uncovered freeway area in sr_chunk02/04/05/08/12 is covered by sr_hwy collision), which the
/// engine never streamed (exterior chunks only). Their collision now streams like a chunk's (render
/// stays with the exterior chunks). OFF by default, `STILWATER_HWYCOL32=1` = on (see hwy32_on).
static HWY32: OnceLock<Vec<(String, (Vec3, Vec3))>> = OnceLock::new();

/// world32: `STILWATER_COLNEAR32=0` = old (chunk collision built in city-table order).
fn colnear32_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COLNEAR32").map_or(true, |v| v != "0"))
}

fn hwy32_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    // OFF by default (opt-in =1): road_audit32 found NO road area that only sr_hwy collision covers - the
    // neighbouring exterior chunks' MOPP already holds the freeway decks; hwy adds ~1M duplicate triangles.
    *ON.get_or_init(|| std::env::var("STILWATER_HWYCOL32").is_ok_and(|v| v == "1"))
}

/// Background: engine-space bounds of every highway chunk (header walk, once).
fn hwy32_scan(assets: Arc<Assets>) {
    if !hwy32_on() || HWY32.get().is_some() {
        return;
    }
    let _ = std::thread::Builder::new().name("hwy32".into()).spawn(move || {
        let mut out = Vec::new();
        for n in assets.names() {
            if !n.starts_with("sr_hwy") || !n.ends_with(".bbchunk_xbox2") || n.contains("_al.") {
                continue;
            }
            let Ok(d) = assets.read(&n) else { continue };
            let Ok(l) = sr_chunk::layout::walk(&d) else { continue };
            let (a, b) = (l.bounds_min, l.bounds_max);
            if !a.iter().chain(b.iter()).all(|v| v.is_finite()) || a[0] > b[0] {
                continue;
            }
            // game -> engine: X mirrored.
            let bx = (Vec3::new(-b[0], a[1], a[2]), Vec3::new(-a[0], b[1], b[2]));
            log::info!("world32 HWYCOL {n} bounds {:.0?}..{:.0?}", bx.0, bx.1);
            out.push((n, bx));
        }
        let _ = HWY32.set(out);
    });
}

/// col18: props / poles / fences / tree trunks the MOPP instance rule leaves out
/// (`sr_collision::extract_extras`). Env STILWATER_COL18=0 turns them off (A/B).
fn col18_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COL18").map_or(true, |v| v != "0"))
}

/// traffic124 TRUNK124 (#104): STILWATER_TRUNK124=0 = old trunk box size.
fn trunk124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRUNK124").map_or(true, |v| v.trim() != "0"))
}

/// col18: add solid extras + tree trunks to `cm`; returns the soft soup and a log line.
fn col18_extras(data: &[u8], cm: &mut sr_collision::CollisionMesh, assets: &Assets) -> (Option<StaticShape>, String) {
    if !col18_on() {
        return (None, String::new());
    }
    let Ok(l) = sr_chunk::layout::walk(data) else { return (None, String::new()) };
    let ex = match sr_collision::extract_extras(data, &l) {
        Ok(e) => e,
        Err(e) => return (None, format!("extras failed: {e}")),
    };
    sr_collision::append(cm, &ex.solid);
    let mut trees = 0;
    if let Ok(tp) = sr_props::tree_placements(data) {
        let mut trunks = sr_collision::CollisionMesh::default();
        for t in tp {
            let s = t.transform.scale;
            if s < 5.0 {
                continue; // shrubs / small bushes: walk-through
            }
            let p = t.transform.position;
            let r = (s * 0.012).clamp(0.12, 0.45);
            // traffic124 TRUNK124 (#104 USER s122 shot 07: ped standing inside the church-yard tree, drawn trunk r 0.74 m vs this box
            // 0.33 m): the box follows the drawn trunk of the tree model (median radius 0.5..1.5 m above the base x scale, max 1.1 m).
            // STILWATER_TRUNK124=0 = old (scale x 0.012, 0.12..0.45).
            let r = if trunk124_on() { crate::trees::trunk_ratio124(assets, t.tree).filter(|k| *k > 0.004).map_or(r, |k| (k * s).clamp(0.12, 1.1)) } else { r };
            sr_collision::push_aabb(&mut trunks, [p.x - r, p.y - 0.5, p.z - r], [p.x + r, p.y + 3.0, p.z + r]);
            trees += 1;
        }
        sr_collision::append(cm, &trunks);
    }
    let soft = (!ex.soft.triangles.is_empty()).then(|| StaticShape::build(&ex.soft.vertices, &ex.soft.triangles).ok()).flatten();
    let line = format!(
        "col18 extras: solid {} tris, soft {} tris, {} mopp props, {} box props, {} small skipped, {} tree trunks",
        ex.solid.triangles.len(),
        ex.soft.triangles.len(),
        ex.mopp_instances,
        ex.box_instances,
        ex.skipped_small,
        trees
    );
    (soft, line)
}

/// Decode a chunk's MOPP collision; fall back to its render geometry.
fn build_collision(assets: &Assets, name: &str) -> (Result<StaticShape, String>, &'static str, Option<StaticShape>, String) {
    let data = match assets.read(name) {
        Ok(d) => d,
        Err(e) => return (Err(e.to_string()), "none", None, String::new()),
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match sr_collision::extract(&data) {
        Ok((mut cm, _)) => {
            let (soft, line) = col18_extras(&data, &mut cm, assets); // col18 // traffic124: + assets (TRUNK124)
            crate::bldmod::collision(name, &data, &mut cm); // bldmod (USER s160): replaced building's collision
            (StaticShape::build(&cm.vertices, &cm.triangles).map_err(|e| e.to_string()), "mopp", soft, line)
        }
        Err(e) => {
            log::warn!("{name}: collision decode failed ({e}); using render geometry");
            match sr_chunk::parse(&data) {
                Ok(c) => {
                    let cm = sr_collision::from_render(&c);
                    (StaticShape::build(&cm.vertices, &cm.triangles).map_err(|e| e.to_string()), "render", None, String::new())
                }
                Err(e) => (Err(e.to_string()), "none", None, String::new()),
            }
        }
    }));
    result.unwrap_or_else(|_| (Err("panic while building collision".into()), "none", None, String::new()))
}

/// Walk-mode state; lives next to the free camera in the app.
pub struct Player {
    pub active: bool,
    physics: PhysicsWorld,
    character: Character,
    loader: CollisionLoader,
    chunks: HashMap<String, CollState>,
    /// Waiting for collision under the player before simulating.
    frozen: bool,
    spawned: bool,
    last_plan: Option<Instant>,
    jump_held: bool,
    facing: f32,
    last_safe: Vec3,
    swim_safe118: Vec3, // swim118: last swim spot with open sky (no land sheet above)
    swim_log118: f32,   // swim118
    /// coord8: seconds spent frozen after the spawn (stuck-in-ground recovery).
    frozen_for: f32,
    mesh: Option<GpuMesh>,
    mesh_key: Option<(Vec3, f32)>,
    /// drive: sitting in a car (no walking, body hidden; drive.rs moves us).
    in_vehicle: bool,
    // adopt1: SR1 move state machine (movement.rs); move6: root-motion controller
    mover: stilwater_move::sr1::Sr1Move,
    move_out: Option<stilwater_move::sr1::Sr1Output>,
    cam: crate::camera_follow::FollowCam, // move6: third-person follow camera
    combat_ready: bool,                   // move6: weapon ready (strafe, face the camera)
    combat_aiming: bool,                  // move6: aim view
    move_ready: bool,
    water_y: Option<f32>,
    crouch: bool,
    crouch_held: bool,
    pub move_demo: Option<crate::movement::MoveDemo>,
    pub move_demo_keys: Option<WalkKeys>,
    entering: Option<(stilwater_move::Animation, Vec3, f32)>,
    /// veh27: vehicle enter/exit/seated body (clip, world transform), set by drive.rs every frame.
    veh_body: Option<(stilwater_move::Animation, glam::Mat4)>,
    /// play141b STEER141: the driven car's steer (-1..1, > 0 = left) for the seated arms.
    steer141: f32,
    /// melee18: an unarmed attack is playing: (held facing, horizontal
    /// velocity from the clip's root motion that replaces stick movement).
    melee_lock: Option<(f32, Vec3)>,
    stick_held: bool, // melee18: movement keys held this frame
    stick_dir: Vec3, // melee33: world stick direction this frame (zero = none)
    col33: crate::col33::State, // col33: look-ahead streaming + hold ground
    /// peds35: feet of the humans the player cannot walk through this frame (set by app.rs before frame()).
    solid35: Vec<Vec3>,
    /// peds35 QA: (frames pushed out of a solid human, frames stopped by the swept test).
    pub solid35_hits: (u64, u64),
    /// mods175: collision builds in flight that belong to an old mod set.
    stale175: HashSet<String>,
}

impl Player {
    pub fn new(assets: Arc<Assets>) -> Self {
        Self {
            stale175: HashSet::new(), // mods175
            active: false,
            physics: PhysicsWorld::new(),
            // adopt1: the move state machine owns acceleration; the body follows it
            // move6: the controller gives the exact horizontal velocity (root motion); Rapier adds gravity + collision
            character: Character::new(
                Vec3::ZERO,
                CharacterConfig { accel_ground: 1.0e4, accel_air: 1.0e4, gravity: stilwater_move::sr1::Sr1Tuning::default().gravity, ..CharacterConfig::default() },
            ),
            loader: CollisionLoader::new(assets),
            col33: Default::default(), // col33
            chunks: HashMap::new(),
            frozen: true,
            spawned: false,
            last_plan: None,
            jump_held: false,
            facing: 0.0,
            last_safe: Vec3::ZERO,
            swim_safe118: Vec3::ZERO, // swim118
            swim_log118: 0.0, // swim118
            frozen_for: 0.0,
            mesh: None,
            mesh_key: None,
            in_vehicle: false, // drive
            mover: crate::movement::new_controller(), // adopt1
            move_out: None,
            cam: Default::default(), // move6
            combat_ready: false,
            combat_aiming: false,
            move_ready: false,
            water_y: None,
            crouch: false,
            crouch_held: false,
            move_demo: None,
            move_demo_keys: None,
            entering: None,
            veh_body: None, // veh27
            steer141: 0.0, // play141b
            melee_lock: None, // melee18
            stick_held: false,
            stick_dir: Vec3::ZERO, // melee33
            solid35: Vec::new(), // peds35
            solid35_hits: (0, 0), // peds35
        }
    }

    /// peds35: humans the player cannot walk through (mission NPCs, cops, clerks, homies, pinned peds).
    pub(crate) fn set_solid35(&mut self, feet: Vec<Vec3>) {
        self.solid35 = feet;
    }

    /// traffic124 CARHIT124 (#116): a traffic car body pushes the player by `d` (horizontal), stopped short of a static wall.
    pub(crate) fn shove124(&mut self, d: Vec3) {
        let d = Vec3::new(d.x, 0.0, d.z);
        let len = d.length();
        if !(len > 1e-4) || !len.is_finite() { return; }
        let dir = d / len;
        let r = self.character.config.radius;
        let p = self.character.position;
        let go = match self.physics.raycast_static(p + Vec3::Y * 0.9, dir, len + r) { Some(h) => (h.distance - r).clamp(0.0, len), None => len };
        self.character.position.x += dir.x * go;
        self.character.position.z += dir.z * go;
    }

    /// fix176 TRAIN176: the ground under the player (train roof) moved by `d`.
    pub(crate) fn carry176(&mut self, d: Vec3) {
        if !d.is_finite() || d.length() > 5.0 { return; }
        self.character.position += d;
    }

    /// peds35: keep the capsule out of every solid human after the move. A move that passed through one
    /// (sprint / low FPS) stops where it touched and slides along its rim; a remaining overlap is pushed
    /// out sideways unless a wall is in the way. Horizontal only; humans > 1.2 m above/below are ignored.
    fn push_out35(&mut self, from: Vec3) {
        let r = crate::peds::PLAYER_PED_R35;
        let flat = |v: Vec3| Vec3::new(v.x, 0.0, v.z);
        let mut p = self.character.position;
        let mut hit = false;
        for q in self.solid35.iter().filter(|q| (q.y - from.y).abs() < 1.2) {
            let seg = flat(p - from);
            let f = flat(from - *q);
            let a = seg.length_squared();
            let c = f.length_squared() - r * r;
            if a > 1e-8 && c > 0.0 {
                let b = 2.0 * f.dot(seg);
                let disc = b * b - 4.0 * a * c;
                if disc >= 0.0 {
                    let t0 = (-b - disc.sqrt()) / (2.0 * a);
                    if (0.0..1.0).contains(&t0) {
                        let entry = from + seg * t0;
                        let n = flat(entry - *q).normalize_or_zero();
                        let rest = seg * (1.0 - t0);
                        let slide = rest - n * rest.dot(n).min(0.0);
                        p = Vec3::new(entry.x + slide.x, p.y, entry.z + slide.z);
                        self.solid35_hits.1 += 1;
                        hit = true;
                    }
                }
            }
        }
        for _ in 0..2 {
            for q in self.solid35.iter().filter(|q| (q.y - from.y).abs() < 1.2) {
                let d = flat(p - *q);
                let l = d.length();
                if l >= r {
                    continue;
                }
                let n = if l > 1e-3 { d / l } else { flat(p - from).normalize_or(Vec3::X) * -1.0 };
                let np = Vec3::new(q.x + n.x * r, p.y, q.z + n.z * r);
                let step = flat(np - p);
                let wall = self.physics.raycast_static(p + Vec3::Y * 0.9, step.normalize_or_zero(), step.length() + self.character.config.radius).is_some();
                if !wall {
                    p = np;
                    self.solid35_hits.0 += 1;
                    hit = true;
                }
            }
        }
        if hit {
            self.character.position.x = p.x;
            self.character.position.z = p.z;
        }
    }

    pub fn position(&self) -> Vec3 {
        self.character.position
    }

    /// Horizontal speed in m/s (drives the body's locomotion clip).
    pub fn horizontal_speed(&self) -> f32 {
        // move6: the controller's root-motion speed (the clip rate follows it;
        // the capsule's velocity jitters on stairs and curbs).
        if let Some(o) = self.move_out.as_ref().filter(|_| self.active && !self.in_vehicle && !self.frozen) {
            return o.speed;
        }
        Vec3::new(self.character.velocity.x, 0.0, self.character.velocity.z).length()
    }

    pub fn grounded(&self) -> bool {
        self.character.grounded || self.frozen
    }

    /// Facing angle in radians (0 = -Z).
    pub fn facing(&self) -> f32 {
        self.facing
    }

    /// trainer184: infinite sprint keeps the meter full.
    pub(crate) fn refill_stamina184(&mut self) { self.mover.stamina = 1.0; self.mover.exhausted = false; }
    pub(crate) fn stamina184(&self) -> f32 { self.mover.stamina }

    /// Walk mode is on and the player stands on loaded collision.
    /// curb8a: spawned and not waiting for collision (airborne is fine).
    /// The ped world uses this; on_ground() paused it on every ungrounded frame.
    pub fn ready(&self) -> bool {
        self.active && self.spawned && !self.frozen
    }

    pub fn on_ground(&self) -> bool {
        self.active && self.spawned && !self.frozen && (self.character.grounded || self.mover.owns_body()) // adopt1: swimming
    }

    pub(crate) fn swimming(&self) -> bool {
        self.ready() && !self.in_vehicle && self.mover.owns_body()
            && self.move_out.as_ref().is_some_and(|out| matches!(out.state, Sr1State::Tread | Sr1State::Swim))
    }

    /// peds: stream collision around `at` while walk mode is off (free camera).
    pub fn plan_at<'a>(&mut self, at: Vec3, boxes: impl Iterator<Item = (&'a str, Option<(Vec3, Vec3)>)>) {
        if self.active {
            return;
        }
        self.receive(); // adopt1: finished collision lands here too (menus / creator)
        let keep = self.character.position;
        self.character.position = at;
        self.plan(boxes);
        self.character.position = keep;
    }

    /// Height of the first surface under `p` (searched from 3 m above it).
    pub fn ground_at(&self, p: Vec3) -> Option<f32> {
        self.physics.raycast(p + Vec3::Y * 3.0, Vec3::NEG_Y, 20.0).map(|h| h.point.y)
    }

    /// V / F1: switch between free camera and walk mode. Walk mode starts
    /// below the camera (on the first surface under it once loaded).
    pub fn toggle(&mut self, camera: &FlyCamera) {
        self.active = !self.active;
        if self.active {
            self.character.teleport(camera.pos);
            self.facing = camera.yaw_deg.to_radians();
            self.mover.reset(camera.pos, self.facing); // move6
            self.cam.snap();
            self.frozen = true;
            self.spawned = false;
            self.last_plan = None;
            log::info!("walk mode on at {:?} (V / F1: back to free camera)", camera.pos);
        } else {
            self.mesh = None;
            self.mesh_key = None;
            let (loaded, pending) = self.collision_stats();
            let tris: usize = self.chunks.values().map(|c| if let CollState::Loaded(n) = c { *n } else { 0 }).sum();
            log::info!("walk mode off at {:?} (collision: {loaded} chunks, {tris} triangles, {pending} pending)", self.position());
        }
    }

    /// col33: temporary ground under the player / car while the collision near it is still being
    /// built and no real ground is under it (see col33.rs). One short ray per frame, only while a
    /// nearby chunk is Pending; insert/remove (+ sync) only when the hold starts, moves or ends.
    fn hold33(&mut self) {
        if self.loader.q33.is_none() {
            return;
        }
        let p = self.character.position;
        let release = |me: &mut Self, why: &str| {
            if me.physics.remove_static(crate::col33::HOLD) {
                me.physics.sync();
                let secs = me.col33.hold_since.take().map_or(0.0, |t| t.elapsed().as_secs_f32());
                me.col33.hold_secs += secs;
                log::info!("col33: hold released ({why}) after {secs:.2} s at ({:.1},{:.1},{:.1})", p.x, p.y, p.z);
            }
            me.col33.hold_at = None;
        };
        // In a car: any Pending chunk near (freeway decks are collided by the NEIGHBOUR chunk). On foot:
        // only when the chunk under the feet itself is not built (never hold someone off a real ledge).
        let wanted = if self.in_vehicle { self.col33.pend_near } else { self.col33.pend_near && self.col33.under.is_some() };
        if !self.active || !self.spawned || !wanted || self.mover.owns_body() {
            release(self, "nothing pending near");
            return;
        }
        let real = self.physics.raycast_static_skip(p + Vec3::Y * 1.5, Vec3::NEG_Y, 4.5, crate::col33::HOLD);
        if let Some(h) = real {
            if h.normal.y > 0.5 {
                self.col33.ground = Some((h.point.y, Instant::now()));
            }
            release(self, "real ground");
            return;
        }
        let Some((gy, at)) = self.col33.ground else { return };
        if at.elapsed().as_secs_f32() > 4.0 || p.y < gy - 3.0 {
            if self.col33.hold_at.is_some() {
                self.col33.hold_expired += 1;
                log::warn!("col33: hold EXPIRED (collision still not built after 4 s)");
            }
            release(self, "expired");
            return;
        }
        let moved = self.col33.hold_at.is_none_or(|c| Vec3::new(c.x - p.x, 0.0, c.z - p.z).length() > 6.0);
        if moved {
            let c = p + self.col33.vel * 0.4;
            if let Some(shape) = crate::col33::hold_shape(c, gy) {
                self.physics.insert_static(crate::col33::HOLD, shape);
                self.physics.sync();
                if self.col33.hold_at.is_none() {
                    self.col33.holds += 1;
                    self.col33.hold_since = Some(Instant::now());
                    log::info!("col33: HOLD on at ({:.1},{:.1},{:.1}) ground y {gy:.2} (speed {:.1} m/s, under {:?})", p.x, p.y, p.z, self.col33.vel.length(), self.col33.under.as_ref().map(|u| &u.0));
                }
                self.col33.hold_at = Some(c);
            }
        }
    }

    /// col33: streaming summary for QA logs.
    pub fn col33_summary(&self) -> String {
        let (l, pnd) = self.collision_stats();
        format!("{} | chunks loaded {l} pending {pnd} hold {}", self.col33.summary(), self.col33.hold_at.is_some())
    }

    /// col33: a hold slab is in place right now.
    pub fn col33_holding(&self) -> bool {
        self.col33.hold_at.is_some()
    }

    /// Chunks with collision loaded / still being built.
    pub fn collision_stats(&self) -> (usize, usize) {
        let loaded = self.chunks.values().filter(|s| matches!(s, CollState::Loaded(_))).count();
        let pending = self.chunks.values().filter(|s| matches!(s, CollState::Pending)).count();
        (loaded, pending)
    }

    /// mods175: the buildings changed: drop the collision of these chunks (lower-case stems); it streams in again.
    pub fn drop_collision175(&mut self, stems: &HashSet<String>) {
        let hit: Vec<String> = self.chunks.keys().filter(|n| lower(n).split('.').next().is_some_and(|s| stems.contains(s) || stems.contains("auto") /* mods176: a building that finds its chunk itself */)).cloned().collect();
        for n in hit {
            if matches!(self.chunks.get(&n), Some(CollState::Pending)) {
                self.stale175.insert(n); // being built from the old set: thrown away when it arrives
            } else {
                self.physics.remove_static(&n);
                self.physics.remove_static(&format!("{n}#soft"));
                self.chunks.remove(&n);
            }
        }
        self.last_plan = None;
    }

    /// Stream collision around the player. `boxes`: (file name, streaming box)
    /// of every known chunk.
    pub fn plan<'a>(&mut self, boxes: impl Iterator<Item = (&'a str, Option<(Vec3, Vec3)>)>) {
        let col33 = self.loader.q33.is_some();
        let every = if col33 && self.col33.vel.length() > 10.0 { 0.25 } else { 0.5 }; // col33: replan faster at speed
        if self.last_plan.is_some_and(|t| t.elapsed().as_secs_f32() < every) {
            return;
        }
        self.last_plan = Some(Instant::now());
        let p = self.character.position;
        // col33: stream velocity from successive plan positions (drive.rs place() keeps us with the car).
        let now = Instant::now();
        if col33 {
            if let Some((t0, p0)) = self.col33.last {
                let dt = now.duration_since(t0).as_secs_f32();
                if dt > 0.05 {
                    let v = (p - p0) / dt;
                    let v = Vec3::new(v.x, 0.0, v.z);
                    self.col33.vel = if v.is_finite() && v.length() < 120.0 { v } else { Vec3::ZERO }; // teleport = no velocity
                }
            }
            self.col33.last = Some((now, p));
        }
        let vel = self.col33.vel;
        let mut prio33: HashMap<String, f32> = HashMap::new();
        let mut pend_near = false;
        let mut under: Option<String> = None;
        let mut keep = HashSet::new();
        let mut new32: Vec<(f32, String)> = Vec::new();
        let hwy = HWY32.get().filter(|_| hwy32_on()).into_iter().flatten().map(|(n, b)| (n.as_str(), Some(*b))); // world32
        for (name, bx) in boxes.map(|(n, b)| (n, b)).chain(hwy) {
            if !lower(name).ends_with(".bbchunk_xbox2") {
                continue;
            }
            let Some((mn, mx)) = bx else { continue };
            let c = Vec3::new(p.x.clamp(mn.x, mx.x), 0.0, p.z.clamp(mn.z, mx.z));
            let d0 = (c - Vec3::new(p.x, 0.0, p.z)).length();
            // col33: rank (and admit) by where the player / car will be in the next 3 s.
            let d = if col33 { crate::col33::prio(p, vel, mn, mx).min(d0) } else { d0 };
            if col33 && matches!(self.chunks.get(name), Some(CollState::Pending)) {
                prio33.insert(name.to_owned(), d);
                let grow = Vec3::new(25.0, 0.0, 25.0);
                if crate::col33::box_dist(p, mn - grow, mx + grow) == 0.0 || crate::col33::box_dist(p + vel * 0.5, mn - grow, mx + grow) == 0.0 {
                    pend_near = true;
                }
                if d0 == 0.0 && under.is_none() {
                    under = Some(name.to_owned());
                }
            }
            if d <= DROP_RADIUS {
                keep.insert(name.to_owned());
            }
            if d <= COLLISION_RADIUS && !self.chunks.contains_key(name) {
                self.chunks.insert(name.to_owned(), CollState::Pending);
                if col33 {
                    new32.push((d, name.to_owned())); // col33: queued below with its look-ahead priority
                    let grow = Vec3::new(25.0, 0.0, 25.0);
                    if crate::col33::box_dist(p, mn - grow, mx + grow) == 0.0 {
                        pend_near = true;
                    }
                    if d0 == 0.0 && under.is_none() {
                        under = Some(name.to_owned());
                    }
                } else if colnear32_on() {
                    new32.push((d, name.to_owned()));
                } else {
                    let _ = self.loader.tx.send(name.to_owned());
                }
            }
        }
        // world32: the single collision thread builds in send order (300-500 ms per city chunk): send the
        // nearest first, so the chunk under the player / car is not queued behind ones 200 m away.
        new32.sort_by(|a, b| a.0.total_cmp(&b.0));
        if let Some(q) = &self.loader.q33 {
            // col33: re-rank what is still waiting, then add the new chunks.
            crate::col33::rerank(q, &prio33);
            crate::col33::push(q, new32);
            self.col33.pend_near = pend_near;
            match (&under, &self.col33.under) {
                (Some(n), Some((m, _))) if n == m => {}
                (Some(n), _) => {
                    log::info!("col33: under-player chunk {n} not built yet (speed {:.1} m/s)", vel.length());
                    self.col33.under = Some((n.clone(), now));
                }
                (None, Some(_)) => {} // resolved in receive() (or we left it: kept until it lands)
                (None, None) => {}
            }
        } else {
            for (_, n) in new32 {
                let _ = self.loader.tx.send(n);
            }
        }
        let drop: Vec<String> =
            self.chunks.iter().filter(|(n, s)| !keep.contains(*n) && !matches!(s, CollState::Pending)).map(|(n, _)| n.clone()).collect();
        for n in drop {
            self.physics.remove_static(&n);
            self.physics.remove_static(&format!("{n}#soft")); // col18
            self.chunks.remove(&n);
            log::info!("collision: dropped {n}");
        }
    }

    fn receive(&mut self) {
        while let Ok(b) = self.loader.rx.try_recv() {
            if self.stale175.remove(&b.name) { // mods175
                self.chunks.remove(&b.name);
                self.last_plan = None;
                continue;
            }
            let wanted = self.chunks.contains_key(&b.name);
            match b.shape {
                Ok(s) if wanted => {
                    log::info!("collision: {} {} triangles ({}, {} ms, queued {} ms) {}", b.name, s.triangles, b.source, b.millis, b.waited, b.extras);
                    self.col33.built += 1; // col33
                    self.col33.build_ms_sum += b.millis;
                    self.col33.wait_ms_max = self.col33.wait_ms_max.max(b.waited);
                    self.chunks.insert(b.name.clone(), CollState::Loaded(s.triangles));
                    self.physics.insert_static(&b.name, s);
                    if let Some(soft) = b.soft {
                        self.physics.insert_static_soft(&format!("{}#soft", b.name), soft); // col18
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    log::info!("collision: {} none ({e})", b.name);
                    self.chunks.insert(b.name.clone(), CollState::Empty);
                }
            }
            // col33: ground-ready time of the chunk the player was waiting on.
            if self.col33.under.as_ref().is_some_and(|(n, _)| *n == b.name) {
                let (n, t0) = self.col33.under.take().unwrap_or_else(|| (String::new(), Instant::now()));
                let ms = t0.elapsed().as_millis();
                self.col33.under_events += 1;
                self.col33.under_max_ms = self.col33.under_max_ms.max(ms);
                self.col33.under_sum_ms += ms;
                log::info!("col33: under-player chunk {n} ready after {ms} ms (build {} ms, queued {} ms)", b.millis, b.waited);
            }
        }
        self.physics.sync();
    }

    /// One frame of walk mode: move the character and put the camera behind it.
    pub fn update(&mut self, keys: WalkKeys, dt: f32, camera: &mut FlyCamera) {
        self.receive();
        // adopt1: car entry clip plays out at the door
        if let Some((a, _, _)) = &mut self.entering {
            a.time += dt;
            if a.time >= a.duration || !self.in_vehicle {
                self.entering = None;
            }
        }
        let keys = match self.move_demo_keys {
            Some(k) if self.active && !self.frozen => k, // adopt1: --move-demo
            _ => keys,
        };
        if !self.active || self.in_vehicle {
            return; // drive: in a car, drive.rs owns position and camera
        }
        let pos = self.character.position;
        if self.frozen {
            // Spawn on the first surface below the start point (or the top one).
            // coord8: after the spawn, look from 1.5 m up and from the capsule
            // rim too: one ray from 0.5 m up missed when the feet had sunk into a
            // curb / slipped into the slit between curb and road, and the player
            // then stayed frozen for good (feet in the ground, nothing moving).
            let below = if self.spawned {
                let r = self.character.config.radius * 0.8;
                [Vec3::ZERO, Vec3::X * r, -Vec3::X * r, Vec3::Z * r, -Vec3::Z * r]
                    .iter()
                    .filter_map(|o| self.physics.raycast(pos + *o + Vec3::Y * 1.5, Vec3::NEG_Y, 2000.0))
                    .find(|h| h.normal.y > 0.5)
            } else {
                self.physics.raycast(pos + Vec3::Y * 0.5, Vec3::NEG_Y, 2000.0)
            };
            let top = || self.physics.raycast(Vec3::new(pos.x, pos.y + 2000.0, pos.z), Vec3::NEG_Y, 4000.0);
            if let Some(h) = below.or_else(|| if self.spawned { None } else { top() }) {
                if !self.spawned {
                    self.character.teleport(h.point + Vec3::Y * 0.05);
                    self.spawned = true;
                    log::info!("walk mode: on the ground at {:?}", h.point);
                } else if h.point.y > pos.y && h.point.y - pos.y < 1.5 {
                    self.character.teleport(Vec3::new(pos.x, h.point.y + 0.02, pos.z)); // coord8: out of the ground
                }
                self.frozen = false;
                self.frozen_for = 0.0;
            } else if let (false, Some(wy)) = (self.spawned, self.water_y) {
                // adopt1: open water with no sea floor collision: start swimming
                self.character.teleport(Vec3::new(pos.x, wy - stilwater_move::sr1::Sr1Tuning::default().swim_float, pos.z)); // move6: float at the surface
                self.spawned = true;
                self.frozen = false;
                log::info!("walk mode: in the water at {:?}", self.character.position);
            } else if self.spawned {
                // coord8: never stay frozen mid-street: after 1 s go back to
                // the last ground we stood on (its collision is loaded).
                self.frozen_for += dt;
                let wait = if self.collision_stats().1 > 0 { 4.0 } else { 1.0 }; // still streaming: give it longer
                if self.frozen_for > wait && self.last_safe != Vec3::ZERO {
                    log::warn!("stuck frozen at {pos:?} for {:.1}s; back to {:?}", self.frozen_for, self.last_safe);
                    self.character.teleport(self.last_safe + Vec3::Y * 0.05);
                    self.frozen = false;
                    self.frozen_for = 0.0;
                }
            }
        } else {
            let fwd = Vec3::new(-camera.yaw_deg.to_radians().sin(), 0.0, -camera.yaw_deg.to_radians().cos());
            let right = Vec3::new(fwd.z * -1.0, 0.0, fwd.x);
            let mut dir = Vec3::ZERO;
            if keys.forward {
                dir += fwd;
            }
            if keys.back {
                dir -= fwd;
            }
            if keys.right {
                dir += right;
            }
            if keys.left {
                dir -= right;
            }
            let dir = dir.normalize_or_zero();
            let jump = (keys.jump && !self.jump_held || crate::qa_live::jump145_qa()) && !crate::grab36::holding(); // sr2grab36: no jump with a hostage; play145 QA
            self.jump_held = keys.jump;
            // move6: the SR1 root-motion controller picks state, speed and clip;
            // the Rapier controller moves the capsule (except climb / swim).
            if !self.move_ready {
                self.move_ready = crate::movement::configure(&mut self.mover);
            }
            if keys.crouch && !self.crouch_held {
                self.crouch = !self.crouch;
            }
            self.crouch_held = keys.crouch;
            if keys.run || jump {
                self.crouch = false;
            }
            let probe = crate::movement::PhysProbe { physics: &self.physics, water: self.water_y };
            self.stick_held = dir != Vec3::ZERO; // melee18
            self.stick_dir = dir; // melee33
            let lock_scale = if self.melee_lock.is_some() { 0.0 } else { 1.0 }; // melee18: no steering mid-punch
            let rooted159 = crate::grab36::rooted159(); // grab159 #292: blocking grab clip = no move, no turn
            let face159 = self.facing; // grab159
            let input = stilwater_move::sr1::Sr1Input {
                stick: crate::grab36::wall_stick37(dir * if keys.walk { 0.5 } else { 1.0 } * lock_scale * crate::grab36::stick_scale(), self.position(), self.facing, &self.physics), // sr2grab36: HS run speed; sr2grab37: no walking the hostage into a wall
                sprint: keys.run && !crate::combat::reload_blocks_sprint33() && !crate::grab36::holding(), // anim33: retail has no sprint reload; sr2grab36: nor with a hostage
                crouch: self.crouch,
                jump,
                aim: (!rooted159 && (self.combat_ready || crate::grab36::face_cam39())).then(|| camera.yaw_deg.to_radians()), // sr2_39: an unarmed holder strafes too (HS Lft/Rgt/Bck pairs); grab159: not mid grab clip
            };
            let owned_before = self.mover.owns_body();
            let out = self.mover.update(input, pos, self.character.velocity.y, self.character.grounded, &probe, dt);
            if matches!(out.state, Sr1State::Tread | Sr1State::Swim) {
                self.set_melee_lock(None);
                self.set_combat(false, false);
            }
            if out.owns_body {
                self.character.teleport(out.position);
                self.character.velocity = Vec3::ZERO;
                if matches!(out.state, Sr1State::Tread | Sr1State::Swim) {
                    self.swim_guard118(out.position, dt); // swim118: never under the map
                }
            } else {
                if owned_before {
                    self.character.teleport(out.position);
                }
                let hv = Vec3::new(out.velocity.x, 0.0, out.velocity.z);
                let hv = self.melee_lock.map_or(hv, |l| Vec3::new(l.1.x, 0.0, l.1.z)); // melee18: attack root motion
                let hv = if rooted159 { Vec3::ZERO } else { hv }; // grab159: rooted for the whole grab clip
                let speed = hv.length();
                self.character.config.run_speed = speed;
                self.character.config.walk_speed = speed;
                if let Some(v) = out.jump_velocity {
                    self.character.config.jump_speed = v;
                    if stilwater_move::sr1::jump145_on() { self.character.grounded = true; } // play145: the 0.1 s wind-up may end just past a curb
                }
                let input = MoveInput { direction: hv.normalize_or_zero(), run: true, jump: out.jump_velocity.is_some() };
                self.character.update(&self.physics, &input, dt);
            }
            self.facing = out.facing;
            if let Some(f) = crate::grab36::hold_face159(rooted159, face159) { self.facing = f; self.mover.set_facing(f); } // grab159: facing held mid grab clip
            if std::env::var("STILWATER_JUMP145_QA").is_ok_and(|v| !v.is_empty()) { // play145 QA: height / state / clip per frame
                log::info!("jump145 qa: t {:.3} y {:.3} vy {:.2} ground {} {} {} {:.3}{}", crate::qa_live::QA_T145.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1000.0,
                    self.character.position.y, self.character.velocity.y, self.character.grounded, out.state.name(), out.animation.name, out.animation.time, if jump { " JUMP" } else { "" });
            }
            if let Some((f, _)) = self.melee_lock {
                self.facing = f; // melee18: the attack holds the body's facing
                self.mover.set_facing(f);
            }
            crate::hit178::SPRINT.store(out.state == stilwater_move::sr1::Sr1State::Sprint, std::sync::atomic::Ordering::Relaxed); // fix178 BUMP178
            self.move_out = Some(out);
            if crate::peds::pedsolid35_on() && !self.mover.owns_body() && !self.solid35.is_empty() {
                self.push_out35(pos); // peds35: humans are solid
            }
            // coord8: feet sunk into a curb / sidewalk (the capsule ended up
            // under a walkable top): lift it onto that surface. Anything that high
            // above the feet would intersect the capsule anyway.
            if !self.mover.owns_body() && self.character.velocity.y <= 0.1 {
                let p = self.character.position;
                if let Some(h) = self.physics.raycast_static(p + Vec3::Y * 0.6, Vec3::NEG_Y, 0.6) {
                    let sunk = h.point.y - p.y;
                    if h.normal.y > 0.7 && sunk > 0.03 && h.distance > 0.01 {
                        self.character.position.y = h.point.y + 0.01;
                        self.character.velocity.y = 0.0;
                        self.character.grounded = true;
                    }
                }
            }
            // curb8a: bottomless slit between road and curb meshes (~0.5 m wide,
            // runs along the curb). The capsule's bottom sphere sagged ~0.16 m into
            // it (feet in the ground), Rapier reported "not grounded" and every
            // centre ray fell through -> state air + the no-collision teleport
            // loop below (player, peds and camera frozen). When nothing is under
            // the centre but walkable ground is on two opposite sides just past
            // the capsule rim, stand on the slit edges.
            let r = self.character.config.radius;
            let mut rim_hit = false;
            if !self.mover.owns_body() && self.character.velocity.y <= 0.1 {
                let p = self.character.position;
                let walk_y = |o: Vec3| {
                    self.physics
                        .raycast_static(p + o + Vec3::Y * 0.6, Vec3::NEG_Y, 1.2)
                        .filter(|h| h.normal.y > 0.7)
                        .map(|h| h.point.y)
                };
                let centre = walk_y(Vec3::ZERO).filter(|y| *y > p.y - 0.4);
                if centre.is_none() {
                    let d = r * 1.15;
                    let dirs = [Vec3::X, Vec3::Z, Vec3::new(0.7071, 0.0, 0.7071), Vec3::new(0.7071, 0.0, -0.7071)];
                    let mut target: Option<f32> = None;
                    for v in dirs {
                        if let (Some(a), Some(b)) = (walk_y(v * d), walk_y(-v * d)) {
                            let lo = a.min(b);
                            // move9 (s9-rev-move): only a usable rim height counts as ground.
                            if (lo - p.y).abs() <= 0.02 || (lo > p.y + 0.02 && lo - p.y < 0.45) {
                                rim_hit = true;
                                target = Some(target.map_or(lo, |t: f32| t.max(lo)));
                            }
                        }
                    }
                    if let Some(t) = target {
                        if t > p.y + 0.02 && t - p.y < 0.45 {
                            self.character.position.y = t + 0.01;
                            self.character.velocity.y = 0.0;
                            self.character.grounded = true;
                        } else if (t - p.y).abs() <= 0.02 {
                            self.character.grounded = true;
                        }
                    }
                }
            }
            let p = self.character.position;
            // No collision under us (left the loaded area): wait for it.
            // move6: five rays (centre + capsule rim): a single centre ray fell
            // through slits between curb and road meshes and froze the player.
            let rr = r * 0.8;
            let centre_hit = self.physics.raycast(p + Vec3::Y, Vec3::NEG_Y, 2000.0).is_some();
            let below = centre_hit
                || rim_hit // curb8a: slit edges count as ground
                || [Vec3::X * rr, -Vec3::X * rr, Vec3::Z * rr, -Vec3::Z * rr]
                    .iter()
                    .any(|o| self.physics.raycast(p + *o + Vec3::Y, Vec3::NEG_Y, 2000.0).is_some());
            let in_water = self.water_y.is_some_and(|w| p.y < w + 0.5); // move6: swimming has no floor
            if !self.mover.owns_body() && !self.character.grounded && !below && !in_water {
                // coord8: within 6 m of the last ground the collision there is
                // loaded, so a miss is a gap in the mesh (curb / road slit), not
                // streaming: step back instead of freezing.
                let near_safe = self.last_safe != Vec3::ZERO && (p - self.last_safe).length() < 6.0;
                if self.collision_stats().1 > 0 && !near_safe {
                    self.frozen = true;
                } else {
                    // Everything near is loaded: a hole in the collision. Back to the last ground.
                    log::warn!("no collision under {p:?} (all loaded); back to {:?}", self.last_safe);
                    self.character.teleport(self.last_safe + Vec3::Y * 0.05);
                }
                self.character.velocity = Vec3::ZERO;
            }
            // curb8a: only ray-confirmed ground is a safe spot (a last_safe inside
            // a slit made the "back to last_safe" teleport repeat every frame).
            if self.character.grounded && centre_hit {
                self.last_safe = p;
            }
            if p.y < -500.0 {
                log::warn!("fell out of the world at {p:?}; back to {:?}", self.last_safe);
                self.character.teleport(self.last_safe + Vec3::Y * 0.5);
            }
        }
        // move6: SR1 third-person follow camera (lag, wall pull-in / back-away,
        // crouch drop, swing back behind, aim / sprint views).
        let (speed, sprinting) = self.move_out.as_ref().map_or((0.0, false), |o| (o.speed, o.state == stilwater_move::sr1::Sr1State::Sprint));
        let target = crate::camera_follow::FollowTarget {
            feet: self.character.position,
            facing: self.facing,
            speed,
            crouched: self.crouch,
            sprinting,
            aiming: self.combat_aiming,
        };
        self.cam.update(camera, target, Some(&self.physics), dt);
    }

    /// swim118 (SR1_ISSUES #29): a swimmer under the land (the canal water plane runs on under the streets) goes back to the
    /// last open-sky swim spot. Ground sits above the water everywhere on land, so from water level 'something above' means
    /// a bridge or the land. Under the land = (a) a LOW one-sided top sheet over the head (< 4.5 m over the water, a ray down
    /// from 6 m above it hits it first within 0.2 m; quay / street tops are ~3 m over the canal, VERIFIED 11800), or (b) covered
    /// here AND at all 8 points 12 m around (up rays from water level) = deeper than 12 m under cover, i.e. not under a bridge
    /// (bridges up to ~24 m wide stay swimmable). 4.5 m / 0.2 m / 12 m GUESSED. STILWATER_SWIM118=0 = off,
    /// STILWATER_SWIM118_LOG=1 logs the probe.
    fn swim_guard118(&mut self, p: Vec3, dt: f32) {
        let log118 = std::env::var("STILWATER_SWIM118_LOG").is_ok_and(|v| v.trim() == "1");
        if !stilwater_move::sr1::swim118_on() && !log118 {
            return;
        }
        let head = p + Vec3::Y * 0.3;
        let up = self.physics.raycast_static(head, Vec3::Y, 12.0);
        let top = up.and_then(|h| self.physics.raycast_static(h.point + Vec3::Y * 6.0, Vec3::NEG_Y, 6.5));
        let surface = self.water_y.unwrap_or(p.y);
        let low_sheet = match (up, top) {
            (Some(u), Some(t)) => (t.point.y - u.point.y).abs() < 0.2 && u.point.y - surface < 4.5,
            (Some(u), None) => u.point.y - surface < 4.5,
            _ => false,
        };
        let deep = up.is_some()
            && (0..8).all(|i| {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let q = head + Vec3::new(a.cos(), 0.0, a.sin()) * 12.0;
                self.physics.raycast_static(q, Vec3::Y, 30.0).is_some()
            });
        let under = low_sheet || deep;
        self.swim_log118 -= dt;
        if self.swim_log118 <= 0.0 && log118 {
            self.swim_log118 = 0.25;
            log::info!(
                "swim118: pos {:.2} {:.2} {:.2} water {:?} up {:?} top {:?} low_sheet {low_sheet} deep {deep} safe {:?}",
                p.x, p.y, p.z, self.water_y,
                up.map(|h| (h.distance, h.normal.y)), top.map(|h| (h.point.y, h.normal.y)), self.swim_safe118
            );
            let f = stilwater_move::sr1::forward(self.facing);
            for (dn, d) in [("fwd", f), ("right", Vec3::new(-f.z, 0.0, f.x)), ("back", -f), ("left", Vec3::new(f.z, 0.0, -f.x))] {
                for hy in [-0.25f32, 0.1, 0.45] {
                    if let Some(h) = self.physics.raycast(p + Vec3::Y * hy, d, 1.5) {
                        log::info!("swim118 ray {dn} y{hy:+.2}: dist {:.2} normal {:.2} {:.2} {:.2} at {:.2} {:.2} {:.2}", h.distance, h.normal.x, h.normal.y, h.normal.z, h.point.x, h.point.y, h.point.z);
                    }
                }
            }
        }
        if !stilwater_move::sr1::swim118_on() {
            return;
        }
        if up.is_none() {
            self.swim_safe118 = p; // open sky
        }
        if under && self.swim_safe118 != Vec3::ZERO && (self.swim_safe118 - p).length() < 50.0 {
            log::warn!("swim118: under the land at {p:?}; back to {:?}", self.swim_safe118);
            let back = self.swim_safe118;
            self.mover.place118(back);
            self.character.teleport(back);
        }
    }

    /// Everything walk mode does in one app frame: stream collision around
    /// the player, move it, place the camera, rebuild the body mesh.
    pub fn frame(&mut self, keys: &HashSet<KeyCode>, dt: f32, camera: &mut FlyCamera, world: &World, renderer: &mut Renderer) {
        if self.active {
            self.plan(world.collision_boxes());
        }
        let p = self.character.position;
        self.water_y = world.water_height_at(p.x, p.z); // adopt1: swimming
        self.update(WalkKeys::from_keys(keys), dt, camera);
        self.hold33(); // col33
        if !self.active {
            return;
        }
        let key = (self.character.position, self.facing);
        if self.mesh_key.is_none_or(|k| (k.0 - key.0).length() > 0.005 || (k.1 - key.1).abs() > 0.01) {
            let mut m = body_mesh(self.character.position, self.facing, self.character.config.height);
            m.sanitize();
            self.mesh = renderer.upload_mesh(&m);
            self.mesh_key = Some(key);
        }
    }

    /// The placeholder body to draw (walk mode only).
    pub fn mesh(&self) -> Option<&GpuMesh> {
        self.mesh.as_ref().filter(|_| self.active && !self.in_vehicle)
    }

    // ---- adopt1: move state machine hooks

    /// The clip the move state machine picked this frame (or the car entry clip).
    pub(crate) fn move_animation(&self) -> Option<&stilwater_move::Animation> {
        if let Some((a, _)) = &self.veh_body {
            return Some(a); // veh27
        }
        if let Some((a, _, _)) = &self.entering {
            return Some(a);
        }
        self.move_out.as_ref().filter(|_| self.active && !self.in_vehicle).map(|o| &o.animation)
    }

    /// Last controller output (state, stamina, ...).
    pub(crate) fn move_output(&self) -> Option<&stilwater_move::sr1::Sr1Output> {
        self.move_out.as_ref()
    }

    /// Where the body is drawn: the feet and facing, or the car door while
    /// the entry clip plays.
    pub(crate) fn body_pose(&self) -> (Vec3, f32) {
        match &self.entering {
            Some((_, feet, facing)) => (*feet, *facing),
            None => (self.character.position, self.facing),
        }
    }

    /// The car entry clip is playing (body still drawn at the door).
    pub(crate) fn entering_vehicle(&self) -> bool {
        self.entering.is_some() || self.veh_body.is_some() // veh27: + enter/exit/seated body
    }

    /// veh27: body clip + world transform while getting in / out / seated (None = normal).
    pub(crate) fn set_vehicle_body(&mut self, b: Option<(stilwater_move::Animation, glam::Mat4)>) {
        self.veh_body = b;
    }

    /// play141b STEER141: steer of the car the player drives (seated arms).
    pub(crate) fn set_steer141(&mut self, s: f32) { self.steer141 = if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 }; }
    pub(crate) fn steer141(&self) -> f32 { self.steer141 }

    /// veh27: world transform of the body while it is driven by the vehicle sequence.
    pub(crate) fn body_transform(&self) -> Option<glam::Mat4> {
        self.veh_body.as_ref().map(|b| b.1)
    }

    /// Start the car entry clip at `feet` facing `facing` (call right after
    /// `set_in_vehicle(true)`).
    pub(crate) fn begin_vehicle_anim(&mut self, feet: Vec3, facing: f32) {
        let name = crate::movement::CAR_ENTER_CLIPS[0];
        let duration = crate::movement::clip_info()
            .and_then(|i| i.clips.iter().find(|c| c.0 == name).map(|c| c.1))
            .unwrap_or(1.5);
        let anim = stilwater_move::Animation { name: name.to_string(), time: 0.0, duration, looping: false, blend: 0.0 };
        self.entering = Some((anim, feet, facing));
    }

    /// combat: turn the body (aiming faces the camera). 0 = -Z.
    pub(crate) fn set_facing(&mut self, facing: f32) {
        if facing.is_finite() {
            self.facing = facing;
            self.mover.set_facing(facing); // move6
        }
    }

    /// melee18: while an unarmed attack plays, hold the body facing and scale
    /// the movement stick (retail: standing attacks root the body, moving
    /// attacks keep their run-in). None = normal control.
    pub(crate) fn stick_held(&self) -> bool {
        self.stick_held // melee18
    }

    /// melee33: world movement-stick direction this frame (zero = none).
    pub(crate) fn stick_dir(&self) -> Vec3 {
        self.stick_dir
    }

    pub(crate) fn set_melee_lock(&mut self, lock: Option<(f32, Vec3)>) {
        self.melee_lock = lock.filter(|l| l.0.is_finite() && l.1.is_finite());
    }

    /// move6: combat state for the controller and the camera: `ready` =
    /// weapon up (strafe, face the camera), `aiming` = aim view.
    /// vox19: (weapon ready, aiming) for ped reactions (ped_audio.rs).
    pub(crate) fn combat_state(&self) -> (bool, bool) {
        (self.combat_ready, self.combat_aiming)
    }

    pub(crate) fn set_combat(&mut self, ready: bool, aiming: bool) {
        self.combat_ready = ready;
        self.combat_aiming = aiming;
    }

    /// move6: the follow camera (move-script logging).
    pub(crate) fn follow_cam(&self) -> &crate::camera_follow::FollowCam {
        &self.cam
    }

    /// move6: crouch toggle state.
    pub(crate) fn crouched(&self) -> bool {
        self.crouch
    }

    /// combat: current velocity (strafe clip choice).
    pub(crate) fn velocity(&self) -> Vec3 {
        self.character.velocity
    }

    // ---- drive: hooks for drive.rs

    pub(crate) fn physics(&self) -> &PhysicsWorld {
        &self.physics
    }

    pub(crate) fn physics_mut(&mut self) -> &mut PhysicsWorld {
        &mut self.physics
    }

    pub(crate) fn in_vehicle(&self) -> bool {
        self.in_vehicle
    }

    /// Enter (true) or leave a car. While inside, `update` only streams
    /// collision around [`Player::position`] (set with [`Player::place`]).
    pub(crate) fn set_in_vehicle(&mut self, on: bool) {
        self.in_vehicle = on;
        self.character.velocity = Vec3::ZERO;
    }

    /// Put the player at `feet` facing `facing` (0 = -Z); waits for ground
    /// below before walking on.
    pub(crate) fn place(&mut self, feet: Vec3, facing: f32) {
        self.mover.reset(feet, facing); // adopt1
        self.cam.snap(); // move6
        self.character.teleport(feet);
        self.facing = facing;
        self.last_safe = feet;
        self.spawned = true;
        self.frozen = true;
    }
}

/// A box from `min` to `max` in a local frame (x right, z back), placed at
/// `origin` turned by `yaw` (0 = facing -Z).
fn add_box(m: &mut MeshData, origin: Vec3, yaw: f32, min: Vec3, max: Vec3) {
    let (s, c) = yaw.sin_cos();
    let xf = |v: Vec3| origin + Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c);
    let rot = |v: Vec3| Vec3::new(v.x * c + v.z * s, v.y, -v.x * s + v.z * c);
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    let centre = (min + max) * 0.5;
    let half = (max - min) * 0.5;
    for (n, u, v) in faces {
        let base = m.positions.len() as u32;
        let fc = centre + n * half;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = fc + u * half * a + v * half * b;
            m.positions.push(xf(p).to_array());
            m.normals.push(rot(n).to_array());
            m.uvs.push([(a + 1.0) * 0.5, (b + 1.0) * 0.5]);
        }
        // u x v = n: counter-clockwise seen from outside.
        m.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

fn body_mesh(feet: Vec3, yaw: f32, height: f32) -> MeshData {
    let mut m = MeshData { name: "player".into(), ..Default::default() };
    add_box(&mut m, feet, yaw, Vec3::new(-0.25, 0.0, -0.15), Vec3::new(0.25, height - 0.25, 0.15));
    add_box(&mut m, feet, yaw, Vec3::new(-0.12, height - 0.25, -0.12), Vec3::new(0.12, height, 0.12));
    // Nose: shows which way the player faces.
    add_box(&mut m, feet, yaw, Vec3::new(-0.05, height - 0.17, -0.22), Vec3::new(0.05, height - 0.1, -0.12));
    let n = m.indices.len() as u32;
    m.draws.push(DrawRange { first_index: 0, index_count: n, texture: None, kind: DrawKind::Opaque, ..Default::default() });
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pers165_arrows_do_not_strafe() {
        // pers165 EMOTEKEY165 default ON: Left / Right arrow are emote keys on foot, A / D still strafe, Up still walks
        let keys: HashSet<KeyCode> = [KeyCode::ArrowLeft, KeyCode::ArrowRight, KeyCode::ArrowUp].into_iter().collect();
        let w = WalkKeys::from_keys(&keys);
        assert!(!w.left && !w.right && w.forward);
        let keys: HashSet<KeyCode> = [KeyCode::KeyA].into_iter().collect();
        assert!(WalkKeys::from_keys(&keys).left);
    }

    /// Headless walk mode on real collision (`SR1_PACKFILES`; skips when unset).
    #[test]
    fn walk_mode_streams_collision_and_walks() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let assets = Arc::new(Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets"));
        // Chunk boxes from their render bounds (the app uses the city index).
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
        while player.frozen && t.elapsed().as_secs() < 60 {
            player.plan(boxes.iter().copied());
            player.update(WalkKeys::default(), 1.0 / 60.0, &mut cam);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!player.frozen, "collision never arrived");
        let start = player.position();
        println!("spawned at {start:?}, collision {:?}", player.collision_stats());
        let keys = WalkKeys { forward: true, ..Default::default() };
        for f in 0..600 {
            cam.yaw_deg = f as f32 * 0.3;
            player.update(keys, 1.0 / 60.0, &mut cam);
        }
        let end = player.position();
        println!("after 10 s: {end:?} grounded {} camera {:?}", player.character.grounded, cam.pos);
        assert!(player.character.grounded);
        assert!((end - start).length() > 5.0);
        assert!(end.y > start.y - 3.0);
        assert!((cam.pos - end).length() < CAM_DIST + 3.0);
    }

    #[test]
    fn box_faces_point_outwards() {
        let m = body_mesh(Vec3::ZERO, 0.7, 1.8);
        let centre = Vec3::new(0.0, 0.8, 0.0);
        for t in m.indices.chunks_exact(3).take(12) {
            let p = |i: u32| Vec3::from(m.positions[i as usize]);
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(n.dot(p(t[0]) - centre) > 0.0);
        }
    }
}
