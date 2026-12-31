// SPDX-License-Identifier: Apache-2.0
//! Physics world (rapier) for the city: static triangle-mesh colliders per
//! chunk, ray casts, and a kinematic walking character.
//!
//! Coordinates are the engine's world space (right-handed, Y up, metres), the
//! same as `sr_chunk` / `sr_collision` output, so collision soups go in as-is.
//!
//! Streaming: build a [`StaticShape`] on any thread ([`StaticShape::build`] is
//! the expensive part: it builds the triangle BVH), then
//! [`PhysicsWorld::insert_static`] it under the chunk's name on the main
//! thread; [`PhysicsWorld::remove_static`] drops it again. [`PhysicsWorld::step`]
//! must run once after inserts/removals (and each frame) so ray casts and the
//! character controller see the change.

use glam::Vec3;
use rapier3d::control::{CharacterLength, KinematicCharacterController};
use rapier3d::prelude::*;
use std::collections::HashMap;

pub use rapier3d;

pub mod vehicle;
pub use vehicle::{ChassisBox, Impact, Vehicle, VehicleId};
pub mod obstacle; // veh21: traffic car boxes
pub use obstacle::ObstacleBox;
pub mod ragdoll; // rag23: articulated ped ragdolls
pub mod carshape55; // veh55: car collider that follows the drawn body
pub use carshape55::{carcol55_on, mesh_top55, CarShape55};
pub use ragdoll::{RagBody, RagJoint, RagJointKind, RagdollId};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("empty triangle mesh")]
    Empty,
    #[error("triangle mesh: {0}")]
    TriMesh(String),
}

fn na(v: Vec3) -> Vector<Real> {
    vector![v.x, v.y, v.z]
}
fn gl(v: &Vector<Real>) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// A ready-to-insert static collision shape (cheap to clone, `Send + Sync`).
#[derive(Clone)]
pub struct StaticShape {
    shape: SharedShape,
    pub triangles: usize,
    pub min: Vec3,
    pub max: Vec3,
}

impl StaticShape {
    /// Build a triangle mesh shape (with its BVH) from a world-space soup.
    /// Degenerate and non-finite triangles are dropped first.
    pub fn build(vertices: &[[f32; 3]], triangles: &[[u32; 3]]) -> Result<Self, Error> {
        let nv = vertices.len() as u32;
        let ok = |i: u32| i < nv && vertices[i as usize].iter().all(|c| c.is_finite());
        let tris: Vec<[u32; 3]> = triangles
            .iter()
            .copied()
            .filter(|t| {
                if !t.iter().all(|&i| ok(i)) || t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                    return false;
                }
                let p = |i: u32| Vec3::from(vertices[i as usize]);
                (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length_squared() > 1e-12
            })
            .collect();
        if tris.is_empty() {
            return Err(Error::Empty);
        }
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        let pts: Vec<Point<Real>> = vertices
            .iter()
            .map(|v| {
                if v.iter().all(|c| c.is_finite()) {
                    min = min.min(Vec3::from(*v));
                    max = max.max(Vec3::from(*v));
                    point![v[0], v[1], v[2]]
                } else {
                    Point::origin()
                }
            })
            .collect();
        let n = tris.len();
        let shape = SharedShape::trimesh(pts, tris).map_err(|e| Error::TriMesh(format!("{e:?}")))?;
        Ok(Self { shape, triangles: n, min, max })
    }
}

/// Result of a ray cast.
#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    /// Distance along the (normalised) ray direction.
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
}

/// Rapier sets plus a name -> collider map of static chunk meshes.
pub struct PhysicsWorld {
    pub gravity: Vec3,
    params: IntegrationParameters,
    pipeline: PhysicsPipeline,
    islands: IslandManager,
    broad_phase: BroadPhaseBvh,
    narrow_phase: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    impulse_joints: ImpulseJointSet,
    multibody_joints: MultibodyJointSet,
    ccd: CCDSolver,
    statics: HashMap<String, ColliderHandle>,
    dirty: bool,
    /// Cars (see [`vehicle`]); slots are reused after removal.
    vehicles: Vec<Option<Vehicle>>,
    /// Chassis collider -> vehicle slot.
    car_colliders: HashMap<ColliderHandle, usize>,
    /// col18: "soft" statics (breakable props): characters collide, cars ignore them.
    pub(crate) soft: std::collections::HashSet<ColliderHandle>,
    /// veh21: traffic car boxes (see [`obstacle`]).
    pub(crate) obstacles: HashMap<u32, obstacle::ObstacleState>,
    pub(crate) obstacle_of: HashMap<ColliderHandle, u32>,
    pub(crate) obstacle_dv: HashMap<u32, Vec3>,
    /// drive38: breakable obstacle boxes (anchored street props, retail Streetlight): id -> damage left before it dislodges.
    pub(crate) obstacle_break: HashMap<u32, f32>,
    /// drive38: car hits on breakable obstacles since the last take: (id, damage, dislodged).
    pub(crate) obstacle_hits: Vec<(u32, f32, bool)>,
    /// rag23: ragdoll body sets + fixed-step accumulator (see [`ragdoll`]).
    pub(crate) rag: ragdoll::RagState,
    /// veh55: obstacle id -> car shape; car name -> built shape (physics cars).
    pub(crate) obstacle_shape55: HashMap<u32, SharedShape>,
    pub(crate) car_shape_cache55: HashMap<String, Option<carshape55::CarShape55>>,
    /// bvh113: collider removals since the last pipeline step (see [`Self::bvh113_rebuild`]).
    pub(crate) removed113: usize,
    /// stab114: enabled colliders (= broad-phase leaves) after the last step (see [`Self::bvh113_rebuild`]).
    pub(crate) leaves114: usize,
}

impl Default for PhysicsWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl PhysicsWorld {
    pub fn new() -> Self {
        Self {
            gravity: Vec3::new(0.0, -9.81, 0.0),
            params: IntegrationParameters::default(),
            pipeline: PhysicsPipeline::new(),
            islands: IslandManager::new(),
            broad_phase: BroadPhaseBvh::new(),
            narrow_phase: NarrowPhase::new(),
            bodies: RigidBodySet::new(),
            colliders: ColliderSet::new(),
            impulse_joints: ImpulseJointSet::new(),
            multibody_joints: MultibodyJointSet::new(),
            ccd: CCDSolver::new(),
            statics: HashMap::new(),
            dirty: false,
            vehicles: Vec::new(),
            car_colliders: HashMap::new(),
            soft: Default::default(), // col18
            obstacles: HashMap::new(), obstacle_of: HashMap::new(), obstacle_dv: HashMap::new(), obstacle_break: HashMap::new(), obstacle_hits: Vec::new(), // veh21 // drive38
            rag: Default::default(), // rag23
            obstacle_shape55: HashMap::new(), car_shape_cache55: HashMap::new(), // veh55
            removed113: 0, // bvh113
            leaves114: 0, // stab114
        }
    }

    /// Insert (or replace) the static collider called `name`.
    pub fn insert_static(&mut self, name: &str, shape: StaticShape) {
        self.remove_static(name);
        let c = ColliderBuilder::new(shape.shape).friction(0.8).build();
        let h = self.colliders.insert(c);
        self.statics.insert(name.to_owned(), h);
        self.dirty = true;
    }

    /// col18: like [`Self::insert_static`] but a "soft" collider (breakable props):
    /// the walking character collides with it, cars (sweep + suspension rays) do not.
    pub fn insert_static_soft(&mut self, name: &str, shape: StaticShape) {
        self.insert_static(name, shape);
        if let Some(&h) = self.statics.get(name) {
            self.soft.insert(h);
        }
    }

    /// Build and insert in one call (blocking; see [`StaticShape::build`]).
    pub fn add_static_mesh(&mut self, name: &str, vertices: &[[f32; 3]], triangles: &[[u32; 3]]) -> Result<usize, Error> {
        let s = StaticShape::build(vertices, triangles)?;
        let n = s.triangles;
        self.insert_static(name, s);
        Ok(n)
    }

    /// Remove the static collider called `name`. Returns whether it existed.
    pub fn remove_static(&mut self, name: &str) -> bool {
        for k in 0.. { /* phys131 PROPBOX131: + the solid boxes added with this name (add_static_box131) */
            let Some(h) = self.statics.remove(&format!("{name}#b{k}")) else { break };
            self.colliders.remove(h, &mut self.islands, &mut self.bodies, false);
            self.dirty = true;
        }
        let Some(h) = self.statics.remove(name) else { return false };
        self.soft.remove(&h); // col18
        self.colliders.remove(h, &mut self.islands, &mut self.bodies, false);
        self.removed113 += 1; // bvh113
        self.dirty = true;
        true
    }

    pub fn has_static(&self, name: &str) -> bool {
        self.statics.contains_key(name)
    }

    pub fn static_names(&self) -> impl Iterator<Item = &str> {
        self.statics.keys().map(String::as_str)
    }

    pub fn static_count(&self) -> usize {
        self.statics.len()
    }

    /// Advance the simulation (also refreshes the query structures after
    /// inserts/removals). Static-only worlds cost almost nothing per step.
    pub fn step(&mut self, dt: f32) {
        self.bvh113_rebuild(); // bvh113
        self.params.dt = dt.clamp(1e-4, 0.1);
        self.pipeline.step(
            &na(self.gravity),
            &self.params,
            &mut self.islands,
            &mut self.broad_phase,
            &mut self.narrow_phase,
            &mut self.bodies,
            &mut self.colliders,
            &mut self.impulse_joints,
            &mut self.multibody_joints,
            &mut self.ccd,
            &(),
            &(),
        );
        self.dirty = false;
    }

    /// bvh113 (session 113): STILWATER_BVH113 (default ON, =0 old). After a burst of collider removals (a long teleport
    /// drops ~13 chunk meshes + obstacle boxes at once) the incrementally updated parry3d 0.25.3 BVH inside rapier's
    /// BroadPhaseBvh could end up corrupt: either the panic `bvh_insert.rs:314 key not present` (s108 tss04, s113 lc10
    /// with MISSION76=0) or endless recursion in its refit / optimize = `thread 'main' has overflowed its stack` (s113
    /// sweep lc10, 4 of 5 runs 12:56-13:00, timing dependent). Here the broad phase is thrown away and rebuilt from all
    /// live colliders instead: this frame's removals then hit an empty tree (no-ops) and every live collider is inserted
    /// fresh. Cheap (a few thousand AABBs, ms) and rare (threshold GUESSED: 8 removals in one step; normal streaming
    /// drops 1-3 chunks). Contact pairs already in the narrow phase are kept (the new tree re-reports overlaps).
    fn bvh113_rebuild(&mut self) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        // bvh113 diagnostic: a non-finite collider position (NaN AABB) is the other known way to wreck the BVH.
        let mut live114 = 0usize; // stab114: enabled colliders = leaves the broad phase will hold after this step
        {
            static BAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            for (h, c) in self.colliders.iter() {
                if c.is_enabled() { live114 += 1; }
                let t = c.position().translation.vector;
                if !(t.x.is_finite() && t.y.is_finite() && t.z.is_finite()) && BAD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
                    let what = if self.statics.values().any(|x| *x == h) { "static" } else if self.obstacle_of.contains_key(&h) { "obstacle" } else if self.car_colliders.contains_key(&h) { "car" } else if c.parent().is_some() { "body (ragdoll / other)" } else { "other" };
                    log::warn!("bvh113: collider {h:?} ({what}) has a non-finite position {t:?}");
                }
            }
        }
        let n = std::mem::take(&mut self.removed113);
        // stab114: STILWATER_BVH114 (default ON, =0 old) - the REAL cause (proven by tests/bvh114.rs): parry3d 0.25.3
        // Bvh::optimize_incremental, on its root pass (every other step), with a tree reduced to ONE leaf by this step's
        // removals: the removals leave orphan wide nodes (cleaned only by the refit that runs after the optimize), so its
        // `nodes.len() < 2` guard passes and the partial root's empty right child (BvhNode::zeros, children 0) is rebuilt
        // as a pseudo-leaf -> the root gets a child pointing at the root itself. Then bvh_insert.rs:314 'key not present'
        // or endless refit recursion (stack overflow). Game: the bot's in-car teleport drops every chunk + traffic box in
        // one step, only the car collider stays. Fix: when the broad phase would go from > 1 leaf to <= 1 leaf, start a
        // fresh BroadPhaseBvh (one leaf, no orphans: the guard works). Collider disables count too (rapier removes them).
        static ON114: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        let prev114 = std::mem::replace(&mut self.leaves114, live114);
        let drop114 = live114 <= 1 && prev114 > 1 && *ON114.get_or_init(|| std::env::var("STILWATER_BVH114").map_or(true, |v| v.trim() != "0"));
        if !drop114 && (n < 8 || !*ON.get_or_init(|| std::env::var("STILWATER_BVH113").map_or(true, |v| v.trim() != "0"))) {
            return;
        }
        if drop114 {
            static LOGS114: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if LOGS114.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 50 {
                log::info!("bvh114: broad phase {prev114} -> {live114} leaves this step -> fresh broad phase (parry 0.25.3 1-leaf root-pass bug)");
            }
        }
        self.broad_phase = BroadPhaseBvh::new();
        let mut count = 0usize;
        for (_, c) in self.colliders.iter_mut() {
            // re-setting the shape flags SHAPE = needs_broad_phase_update; iter_mut re-lists every collider as modified
            let s = c.shared_shape().clone();
            c.set_shape(s);
            count += 1;
        }
        static LOGS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        if LOGS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 50 {
            log::info!("bvh113: {n} collider removals in one step -> broad phase rebuilt from {count} live colliders");
        }
    }

    /// Make inserts/removals visible to queries without advancing time.
    pub fn sync(&mut self) {
        if self.dirty {
            if self.rag.sets.is_empty() {
                self.step(1e-4);
            } else {
                // rag23: a 1e-4 s step turns any contact / joint error into a huge correction
                // velocity (error / dt) = ragdolls exploded every frame traffic synced its boxes.
                self.sync_keep_ragdolls();
            }
        }
    }

    fn queries(&self) -> QueryPipeline<'_> {
        self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.bodies,
            &self.colliders,
            QueryFilter::exclude_dynamic() /* rag23 */,
        )
    }

    /// Nearest hit along `dir` (normalised internally) within `max` metres.
    pub fn raycast(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<RayHit> {
        let d = dir.normalize_or_zero();
        if d == Vec3::ZERO {
            return None;
        }
        let ray = Ray::new(point![origin.x, origin.y, origin.z], na(d));
        let (_, hit) = self.queries().cast_ray_and_get_normal(&ray, max, true)?;
        Some(RayHit { distance: hit.time_of_impact, point: origin + d * hit.time_of_impact, normal: gl(&hit.normal) })
    }

    /// col18: like [`Self::raycast`] but ignoring soft props (breakable lamp posts,
    /// fences, trash cans...): for the follow camera, so it does not pop in at every pole.
    pub fn raycast_no_soft(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<RayHit> {
        let d = dir.normalize_or_zero();
        if d == Vec3::ZERO {
            return None;
        }
        let pred = |h: ColliderHandle, _: &Collider| !self.soft.contains(&h) && !self.obstacle_of.contains_key(&h); // veh21: camera ignores traffic boxes
        let q = self.queries().with_filter(QueryFilter::exclude_dynamic() /* rag23 */.predicate(&pred));
        let ray = Ray::new(point![origin.x, origin.y, origin.z], na(d));
        let (_, hit) = q.cast_ray_and_get_normal(&ray, max, true)?;
        Some(RayHit { distance: hit.time_of_impact, point: origin + d * hit.time_of_impact, normal: gl(&hit.normal) })
    }

    /// col33: like [`Self::raycast_static`] but also ignoring the static collider called `skip`
    /// (the temporary hold slab under a car whose road collision is still being built).
    pub fn raycast_static_skip(&self, origin: Vec3, dir: Vec3, max: f32, skip: &str) -> Option<RayHit> {
        let d = dir.normalize_or_zero();
        if d == Vec3::ZERO {
            return None;
        }
        let sk = self.statics.get(skip).copied();
        let pred = |h: ColliderHandle, _: &Collider| Some(h) != sk && !self.car_colliders.contains_key(&h) && !self.soft.contains(&h) && !self.obstacle_of.contains_key(&h);
        let q = self.queries().with_filter(QueryFilter::exclude_dynamic().predicate(&pred));
        let ray = Ray::new(point![origin.x, origin.y, origin.z], na(d));
        let (_, hit) = q.cast_ray_and_get_normal(&ray, max, true)?;
        Some(RayHit { distance: hit.time_of_impact, point: origin + d * hit.time_of_impact, normal: gl(&hit.normal) })
    }

    /// npc152 FENCE152 (#222): what stops a car body: the static city + soft statics (breakable fences too big for a knockable prop);
    /// not cars, traffic boxes or knockable prop boxes (those are shoved by props_dyn).
    pub fn raycast_walls152(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<RayHit> {
        let d = dir.normalize_or_zero();
        if d == Vec3::ZERO { return None; }
        let pred = |h: ColliderHandle, _: &Collider| !self.car_colliders.contains_key(&h) && !self.obstacle_of.contains_key(&h);
        let q = self.queries().with_filter(QueryFilter::exclude_dynamic().predicate(&pred));
        let ray = Ray::new(point![origin.x, origin.y, origin.z], na(d));
        let (_, hit) = q.cast_ray_and_get_normal(&ray, max, true)?;
        Some(RayHit { distance: hit.time_of_impact, point: origin + d * hit.time_of_impact, normal: gl(&hit.normal) })
    }

    /// Like [`Self::raycast`] but ignoring every car chassis (static city only).
    pub fn raycast_static(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<RayHit> {
        let d = dir.normalize_or_zero();
        if d == Vec3::ZERO {
            return None;
        }
        let pred = |h: ColliderHandle, _: &Collider| !self.car_colliders.contains_key(&h) && !self.soft.contains(&h) && !self.obstacle_of.contains_key(&h); // col18: + soft props; veh21: + traffic boxes
        let q = self.queries().with_filter(QueryFilter::exclude_dynamic() /* rag23 */.predicate(&pred));
        let ray = Ray::new(point![origin.x, origin.y, origin.z], na(d));
        let (_, hit) = q.cast_ray_and_get_normal(&ray, max, true)?;
        Some(RayHit { distance: hit.time_of_impact, point: origin + d * hit.time_of_impact, normal: gl(&hit.normal) })
    }
}

/// life150 CARTOP150: the walker may climb onto a car's hood / trunk / roof out of a jump (set by the game).
pub static CARTOP150: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Walking character tuning (metres, seconds).
#[derive(Clone, Debug)]
pub struct CharacterConfig {
    /// Total capsule height (feet to head).
    pub height: f32,
    pub radius: f32,
    pub walk_speed: f32,
    pub run_speed: f32,
    /// Initial upward speed of a jump.
    pub jump_speed: f32,
    /// Downward acceleration (positive).
    pub gravity: f32,
    pub step_height: f32,
    pub max_slope_deg: f32,
    /// Ground snap distance when walking down slopes/steps.
    pub snap: f32,
    /// Horizontal acceleration (m/s²) on the ground and in the air.
    pub accel_ground: f32,
    pub accel_air: f32,
    /// Terminal fall speed.
    pub max_fall_speed: f32,
}

impl Default for CharacterConfig {
    fn default() -> Self {
        Self {
            height: 1.8,
            radius: 0.3,
            walk_speed: 2.2,
            run_speed: 6.0,
            jump_speed: 6.0,
            gravity: 20.0,
            step_height: 0.45,
            max_slope_deg: 50.0,
            snap: 0.35,
            accel_ground: 30.0,
            accel_air: 5.0,
            max_fall_speed: 50.0,
        }
    }
}

/// Per-frame movement request.
#[derive(Clone, Copy, Debug, Default)]
pub struct MoveInput {
    /// Wanted horizontal direction (world space; Y ignored; length clamped to 1).
    pub direction: Vec3,
    pub run: bool,
    pub jump: bool,
}

/// A kinematic capsule character. `position` is at the feet.
pub struct Character {
    pub config: CharacterConfig,
    pub position: Vec3,
    pub velocity: Vec3,
    pub grounded: bool,
    controller: KinematicCharacterController,
    /// Same settings without ground snapping or sliding, for the step-up probe moves.
    probe: KinematicCharacterController,
    shape: SharedShape,
}

impl Character {
    pub fn new(feet: Vec3, config: CharacterConfig) -> Self {
        let half = ((config.height - 2.0 * config.radius) * 0.5).max(0.01);
        let controller = KinematicCharacterController {
            offset: CharacterLength::Absolute(0.02),
            slide: true,
            // Rapier's own autostep refuses steps when the capsule already rests
            // within `offset` of the riser; see `step_up` instead.
            autostep: None,
            max_slope_climb_angle: config.max_slope_deg.to_radians(),
            min_slope_slide_angle: (config.max_slope_deg + 5.0).to_radians(),
            snap_to_ground: Some(CharacterLength::Absolute(config.snap)),
            ..Default::default()
        };
        let probe = KinematicCharacterController { snap_to_ground: None, slide: false, ..controller };
        Self {
            shape: SharedShape::capsule_y(half, config.radius),
            probe,
            config,
            position: feet,
            velocity: Vec3::ZERO,
            grounded: false,
            controller,
        }
    }

    /// Capsule centre (world space).
    pub fn center(&self) -> Vec3 {
        self.position + Vec3::Y * (self.config.height * 0.5)
    }

    /// Put the character down at `feet`, at rest.
    pub fn teleport(&mut self, feet: Vec3) {
        self.position = feet;
        self.velocity = Vec3::ZERO;
        self.grounded = false;
    }

    /// Advance by `dt` (split into steps of at most 1/60 s).
    pub fn update(&mut self, world: &PhysicsWorld, input: &MoveInput, dt: f32) {
        // motion12: equal steps of <= 1/60 s (Havok step fix: 1 step per frame at 60+, 2 between 30 and 60),
        // no tiny remainder step.
        let total = dt.clamp(0.0, 0.25);
        if total <= 1e-5 {
            return;
        }
        let steps = (total * 60.0 - 1e-3).ceil().max(1.0) as usize;
        let h = total / steps as f32;
        let mut jump = input.jump;
        for _ in 0..steps {
            self.substep(world, input, jump, h);
            jump = false;
        }
    }

    fn substep(&mut self, world: &PhysicsWorld, input: &MoveInput, jump: bool, dt: f32) {
        let c = &self.config;
        let mut dir = Vec3::new(input.direction.x, 0.0, input.direction.z);
        if dir.length_squared() > 1.0 {
            dir = dir.normalize();
        }
        let target = dir * if input.run { c.run_speed } else { c.walk_speed };
        let accel = if self.grounded { c.accel_ground } else { c.accel_air };
        let mut hv = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        let dv = target - hv;
        let step = accel * dt;
        hv += if dv.length() <= step { dv } else { dv.normalize() * step };
        let mut vy = self.velocity.y;
        if self.grounded && jump {
            vy = c.jump_speed;
            self.grounded = false;
        }
        vy = (vy - c.gravity * dt).max(-c.max_fall_speed);

        let desired = hv * dt + Vec3::Y * (vy * dt);
        let pos = Isometry::translation(self.center().x, self.center().y, self.center().z);
        let q = world.queries();
        let was_grounded = self.grounded;
        let mv = self.controller.move_shape(dt, &q, &*self.shape, &pos, na(desired), |_| {});
        let mut moved = gl(&mv.translation);
        self.grounded = mv.grounded;
        let want_h = Vec3::new(desired.x, 0.0, desired.z);
        let got_h = Vec3::new(moved.x, 0.0, moved.z);
        if was_grounded && want_h.length() > 1e-4 && got_h.dot(want_h) < 0.5 * want_h.length_squared() {
            if let Some(m) = self.step_up(&q, dt, want_h) {
                if Vec3::new(m.x, 0.0, m.z).dot(want_h) > got_h.dot(want_h) + 1e-4 {
                    moved = m;
                    self.grounded = true;
                }
            }
        }
        // life150 CARTOP150 (#209 'cannot jump on top of cars'): the retail jump (0.85 m) ends just below most hoods (0.9-1.05 m). In the air,
        // pushing against a CAR whose top is at most 0.35 m above the feet = climb over the edge (upward speed for the missing height).
        let mut climb150 = None;
        if !was_grounded && !self.grounded && vy < 2.5 && want_h.length() > 1e-5 && got_h.dot(want_h) < 0.5 * want_h.length_squared() && CARTOP150.load(std::sync::atomic::Ordering::Relaxed) {
            let d = if dir.length_squared() > 1e-4 { dir.normalize() } else { want_h.normalize() };
            let o = self.position + moved + d * (c.radius + 0.15) + Vec3::Y * 0.4;
            let ray = Ray::new(point![o.x, o.y, o.z], -Vector::y());
            if let Some((h, hit)) = q.cast_ray_and_get_normal(&ray, 0.38, true)
                && hit.time_of_impact > 0.05 && hit.normal.y > c.max_slope_deg.to_radians().cos()
                && (world.car_colliders.contains_key(&h) || world.obstacle_of.get(&h).is_some_and(|id| *id < 0xB000_0000))
            {
                let rise = 0.4 - hit.time_of_impact;
                vy = vy.max((2.0 * c.gravity * (rise + 0.08)).sqrt());
                climb150 = Some(d * 2.0);
            }
        }
        self.position += moved;
        if self.grounded && vy < 0.0 {
            vy = 0.0;
        }
        // Bumped the head: stop rising.
        if vy > 0.0 && moved.y < desired.y * 0.5 {
            vy = 0.0;
        }
        // Blocked horizontally: keep only the part of the velocity that moved.
        if dt > 0.0 {
            let hm = Vec3::new(moved.x, 0.0, moved.z) / dt;
            if hm.length_squared() < hv.length_squared() {
                hv = hm;
            }
        }
        if let Some(d) = climb150 { hv = d; }
        self.velocity = Vec3::new(hv.x, vy, hv.z);
    }

    /// Blocked while walking: try up `step_height`, forward, then back down.
    /// Returns the total translation when it ends on walkable ground no higher
    /// than the step height.
    fn step_up(&self, q: &QueryPipeline<'_>, dt: f32, want_h: Vec3) -> Option<Vec3> {
        let c = self.center();
        let at = |p: Vec3| Isometry::translation(p.x, p.y, p.z);
        let sh = &*self.shape;
        let up = gl(&self.probe.move_shape(dt, q, sh, &at(c), na(Vec3::Y * self.config.step_height), |_| {}).translation);
        if up.y < 0.05 {
            return None;
        }
        let fwd = gl(&self.probe.move_shape(dt, q, sh, &at(c + up), na(want_h), |_| {}).translation);
        if fwd.dot(want_h) < 0.25 * want_h.length_squared() {
            return None;
        }
        // The step top must be walkable a bit beyond the capsule's front.
        let dir = want_h.normalize();
        let probe_at = c + up + dir * (self.config.radius + 0.1);
        let ray = Ray::new(point![probe_at.x, probe_at.y, probe_at.z], -Vector::y());
        let (_, hit) = q.cast_ray_and_get_normal(&ray, self.config.height, true)?;
        let rise = probe_at.y - hit.time_of_impact - self.position.y;
        if rise < 0.02 || rise > self.config.step_height + 0.01 || hit.normal.y < self.config.max_slope_deg.to_radians().cos() {
            return None;
        }
        let down = self.probe.move_shape(dt, q, sh, &at(c + up + fwd), na(Vec3::NEG_Y * (up.y + self.config.snap)), |_| {});
        // Stopped by something before going all the way down (no sliding).
        if -down.translation.y >= up.y + self.config.snap - 1e-3 {
            return None;
        }
        let total = up + fwd + gl(&down.translation);
        (total.y <= self.config.step_height + 0.01).then_some(total)
    }
}

// stuck93: player-vs-world resolve helpers (used by the game's sr2_stuck93.rs; the walker's own update is unchanged).
impl Character {
    /// stuck93: move by the horizontal part of `delta` through the controller's shape sweep (slides along walls, stops at
    /// props / cars / traffic boxes like walking does). Velocity is not touched. Returns the translation applied.
    pub fn sweep93(&mut self, world: &PhysicsWorld, delta: Vec3, dt: f32) -> Vec3 {
        let d = Vec3::new(delta.x, 0.0, delta.z);
        if d.length_squared() < 1e-10 {
            return Vec3::ZERO;
        }
        let ctl = KinematicCharacterController { snap_to_ground: None, ..self.controller };
        let c = self.center();
        let pos = Isometry::translation(c.x, c.y, c.z);
        let q = world.queries();
        let mv = ctl.move_shape(dt.max(1e-4), &q, &*self.shape, &pos, na(d), |_| {});
        let m = gl(&mv.translation);
        let m = Vec3::new(m.x, 0.0, m.z);
        self.position += m;
        m
    }

    /// stuck93: horizontal push that moves the body capsule out of every collider it overlaps (shortest exit, a few
    /// iterations), `None` when it overlaps nothing. The tested capsule is the walker's capsule `shrink` m thinner and
    /// starts `lift` m above the feet (kerbs / steps / the ground are not walls). Contacts whose normal is mostly vertical
    /// (floor / ceiling / standing on a car roof) are ignored. Returns (push, deepest penetration, colliders touched).
    pub fn overlap93(&self, world: &PhysicsWorld, shrink: f32, lift: f32) -> Option<(Vec3, f32, usize)> {
        self.overlap93_at(world, self.position, shrink, lift)
    }

    /// stuck93: [`Self::overlap93`] for the capsule standing at `feet`.
    pub fn overlap93_at(&self, world: &PhysicsWorld, feet: Vec3, shrink: f32, lift: f32) -> Option<(Vec3, f32, usize)> {
        let r = (self.config.radius - shrink).max(0.05);
        let (lo, hi) = (lift, self.config.height - 0.05);
        let half = ((hi - lo) * 0.5 - r).max(0.01);
        let shape = Capsule::new_y(half, r);
        use rapier3d::parry::query::QueryDispatcher as _;
        let q = world.queries();
        let disp = world.narrow_phase.query_dispatcher();
        let mut fix = Vec3::ZERO;
        let (mut deepest, mut touched, mut any) = (0.0f32, 0usize, false);
        for _ in 0..6 {
            let c = feet + fix + Vec3::Y * ((lo + hi) * 0.5);
            let at = Isometry::translation(c.x, c.y, c.z);
            let mut best: Option<(f32, Vec3)> = None;
            let mut n_hit = 0usize;
            for (_, co) in q.intersect_shape(at, &shape) {
                let pos12 = at.inv_mul(co.position());
                let Ok(Some(ct)) = disp.contact(&pos12, &shape, co.shape(), 0.0) else { continue };
                if ct.dist >= -0.005 {
                    continue;
                }
                let n = gl(&ct.normal1.into_inner());
                let h = Vec3::new(n.x, 0.0, n.z);
                if h.length() < 0.35 {
                    continue;
                }
                n_hit += 1;
                if best.is_none_or(|(d, _)| ct.dist < d) {
                    best = Some((ct.dist, h));
                }
            }
            touched = touched.max(n_hit);
            let Some((d, h)) = best else { break };
            any = true;
            deepest = deepest.max(-d);
            let hl = h.length();
            fix -= h / hl * ((-d) / hl + 0.01).min(0.6);
            if fix.length() > 1.5 {
                break;
            }
        }
        any.then_some((fix, deepest, touched))
    }
}

/// phys130 INSIDE130 (#159 #155): horizontal push that moves an upright body capsule (`radius`, feet .. feet + `height`, tested
/// from `lift` m up so the ground / kerbs / steps do not count) out of the static city + soft props + prop obstacle boxes
/// (ids >= `prop_id_min`); cars and traffic boxes are ignored. None = free. Returns (push, deepest penetration).
impl PhysicsWorld {
    pub fn overlap_push130(&self, feet: Vec3, radius: f32, height: f32, lift: f32, prop_id_min: u32) -> Option<(Vec3, f32)> {
        use rapier3d::parry::query::QueryDispatcher as _;
        let r = radius.max(0.05);
        let (lo, hi) = (lift, height - 0.05);
        let half = ((hi - lo) * 0.5 - r).max(0.01);
        let shape = Capsule::new_y(half, r);
        let pred = |h: ColliderHandle, _: &Collider| !self.car_colliders.contains_key(&h) && self.obstacle_of.get(&h).is_none_or(|id| *id >= prop_id_min);
        let q = self.queries().with_filter(QueryFilter::exclude_dynamic().predicate(&pred));
        let disp = self.narrow_phase.query_dispatcher();
        let mut fix = Vec3::ZERO;
        let (mut deepest, mut any) = (0.0f32, false);
        for _ in 0..6 {
            let c = feet + fix + Vec3::Y * ((lo + hi) * 0.5);
            let at = Isometry::translation(c.x, c.y, c.z);
            let mut best: Option<(f32, Vec3)> = None;
            for (_, co) in q.intersect_shape(at, &shape) {
                let pos12 = at.inv_mul(co.position());
                let Ok(Some(ct)) = disp.contact(&pos12, &shape, co.shape(), 0.0) else { continue };
                if ct.dist >= -0.005 { continue; }
                let n = gl(&ct.normal1.into_inner());
                let h = Vec3::new(n.x, 0.0, n.z);
                if h.length() < 0.35 { continue; }
                if best.is_none_or(|(d, _)| ct.dist < d) { best = Some((ct.dist, h)); }
            }
            let Some((d, h)) = best else { break };
            any = true;
            deepest = deepest.max(-d);
            let hl = h.length();
            fix -= h / hl * ((-d) / hl + 0.01).min(0.6);
            if fix.length() > 1.5 { break; }
        }
        any.then_some((fix, deepest))
    }
}
