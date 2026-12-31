// SPDX-License-Identifier: Apache-2.0
//! Drivable cars in the physics world.
//!
//! Each car is an `sr_vehicle::sim::VehicleSim` (raycast vehicle: suspension
//! rays, tyres, engine) plus a *chassis box* collider in the rapier world.
//! The chassis is kinematic: the sim proposes a move, the box is swept from
//! the old to the new pose against everything else (city trimeshes and the
//! other cars), stops at the first contact and slides along it (up to three
//! slide iterations). Velocity into the contact is removed, plus a speed loss
//! that grows with the impact speed; hitting another car exchanges momentum
//! (mass-weighted, small restitution).
//!
//! The chassis box covers the car from the wheel centres up to the roof, so
//! the street and curbs are left to the wheel rays and the box only meets
//! walls, poles, buildings, steep ramps and other cars. Wheel rays ignore the
//! car's own box but do hit other cars (you can drive onto them).
//!
//! Safety nets: a car whose ground is not loaded (no static hit within
//! [`NO_GROUND_FREEZE`] m below) is frozen until collision streams in; a car
//! that sank below the street (wheel bottoms under the surface found by a
//! down ray from the chassis centre) is lifted back; a car resting on its roof
//! or side for [`FLIP_RECOVER_SECS`] s is put back on its wheels (arcade).
//! Parked cars sleep (no simulation) until they get controls or are hit.

use crate::{PhysicsWorld, gl, na};
use glam::{Quat, Vec3};
use rapier3d::na::{Quaternion, Translation3, UnitQuaternion};
use rapier3d::parry::query::{QueryDispatcher, ShapeCastOptions};
use rapier3d::prelude::*;
use sr_vehicle::Car;
use sr_vehicle::sim::{Controls, Ground, RayHit as SimRayHit, VehicleSim};

/// No static surface this far below the car: freeze it (collision not streamed in yet).
pub const NO_GROUND_FREEZE: f32 = 60.0;
/// Upside down / on the side and slow this long: put back on the wheels.
pub const FLIP_RECOVER_SECS: f32 = 2.5;
/// Gap kept between the chassis box and what it touches.
const SKIN: f32 = 0.02;
/// Restitution of car-wall and car-car impacts.
const RESTITUTION: f32 = 0.15;
/// crash133 CRASH133 (#174): retail SR1 crash damage rules (attacker flag here, formula in stilwater drive.rs). STILWATER_CRASH133=0 = old.
pub fn crash133_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CRASH133").map_or(true, |v| v.trim() != "0"))
}
/// crash133: retail gameplay_constants.xtbl vehicle_collision/damage_attacker_bonus_speed_diff (m/s, VERIFIED, read at 0x8225A3C8).
const ATTACK133_DV: f32 = 5.0;
/// crash132 CRASH132 (#174): car-vs-car hits spin both cars when off-centre. STILWATER_CRASH132=0 = old (linear exchange only).
pub fn crash132_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CRASH132").map_or(true, |v| v.trim() != "0"))
}
/// Extra loss of the sliding (tangential) speed per m/s of impact speed.
const IMPACT_SPEED_LOSS: f32 = 0.03;
/// Spin kept after a hard hit (multiplier on angular velocity per impact).
const IMPACT_SPIN_KEEP: f32 = 0.6;
const SLEEP_SECS: f32 = 1.0;
/// drive40: a car on its roof that stays this close to one spot for SLEEP_SECS goes to sleep. GUESSED.
const ROOF_REST_RADIUS: f32 = 0.1;
/// drive34: STILWATER_DRIVE34=0 = old car collision / handling.
pub fn drive34_on() -> bool {
    sr_vehicle::sim::drive34_on()
}
/// drive36: a car resting on its ROOF stays there (retail SR1 has no auto-right: the driver gets out
/// with anim_actions 'vehicle exit overturned' / gml1_dr_clm_ovr). On its side the old arcade recovery
/// stays (our box sim cannot tip it over by itself; GUESSED). STILWATER_FLIP36=0 = old (roof too).
/// drive36: STILWATER_DRIVE36_DIAG=1 prints the safety-net lifts (wall climb hunt).
fn diag36() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRIVE36_DIAG").is_ok_and(|v| v.trim() == "1"))
}
/// drive40: STILWATER_ROOFSLEEP40=0 = old (a car on its roof never sleeps).
pub fn roofsleep40_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROOFSLEEP40").map_or(true, |v| v.trim() != "0"))
}
pub fn flip36_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLIP36").map_or(true, |v| v.trim() != "0"))
}
thread_local! { static CAR33_HARD: std::cell::RefCell<Vec<(ColliderHandle, f32, Vec3, Vec3)>> = const { std::cell::RefCell::new(Vec::new()) }; }

/// Handle to a car in a [`PhysicsWorld`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VehicleId(pub usize);

/// Chassis collision box in car (body) space.
#[derive(Clone, Copy, Debug)]
pub struct ChassisBox {
    pub center: Vec3,
    pub half: Vec3,
}

impl ChassisBox {
    /// From the car's bounds: full length and width (shrunk by 5 cm), from
    /// 10 cm above the wheel centres (at least 25 cm above the lowest point)
    /// up to the roof.
    pub fn from_car(car: &Car) -> Self {
        let (mn, mx) = (car.bbox_min, car.bbox_max);
        let wheel_y = car.wheels.iter().map(|w| w.position.y).fold(f32::MAX, f32::min);
        // 10 cm above the wheel centres: better approach angle on ramps.
        let mut bottom = if wheel_y.is_finite() { wheel_y + 0.1 } else { mn.y + 0.45 };
        bottom = bottom.max(mn.y + 0.25);
        let top = (mx.y - 0.05).max(bottom + 0.3);
        let lo = Vec3::new(mn.x + 0.05, bottom, mn.z + 0.05);
        let hi = Vec3::new(mx.x - 0.05, top, mx.z - 0.05);
        let half = ((hi - lo) * 0.5).max(Vec3::splat(0.1));
        Self { center: (lo + hi) * 0.5, half }
    }
}

/// One contact of a chassis during the last step.
#[derive(Clone, Copy, Debug)]
pub struct Impact {
    /// Closing speed along the contact normal (m/s, >= 0).
    pub speed: f32,
    /// Contact normal, pointing away from what was hit.
    pub normal: Vec3,
    pub point: Vec3,
    /// The other car, when it was a car.
    pub other: Option<VehicleId>,
    /// crash133 CRASH133 (#174): this car was struck by an 'attacker' car = the other car's speed exceeded ours by more than
    /// retail damage_attacker_bonus_speed_diff 5 m/s before the hit (SR1 0x8225A3C8, VERIFIED) -> the damage pass doubles it.
    pub attacker133: bool,
}

/// A car: the raycast-vehicle sim plus its chassis collider.
pub struct Vehicle {
    pub sim: VehicleSim,
    pub chassis: ChassisBox,
    pub controls: Controls,
    /// Not simulated (parked and at rest). Cleared by controls or impacts.
    pub asleep: bool,
    /// Waiting for collision under the car.
    pub frozen: bool,
    /// Contacts of the chassis during the last [`PhysicsWorld::step_vehicles`].
    pub impacts: Vec<Impact>,
    collider: ColliderHandle,
    still: f32,
    flipped: f32,
    /// drive40: where a roof-resting car was when its rest window started.
    roof_anchor: Option<Vec3>,
    /// mission51b: cars whose boxes this car's chassis sweep and wheel rays pass through (a semi and the trailer /
    /// carried cars attached to it: the trailer box overlaps the cab's rear, the wheels stood on it and ratcheted
    /// the semi up 60 m in wr01). Empty = old behaviour.
    pub ignore51: Vec<VehicleId>,
    /// mission51b: retail vehicle_infinite_mass(v, true) (vk06b chariot): car-car contacts do not change its velocity
    /// (the other car takes the whole exchange). Walls and traffic boxes as before. false = old.
    pub infinite_mass51: bool,
}

impl Vehicle {
    /// Yaw in radians (0 = facing +Z, positive turns towards +X).
    pub fn yaw(&self) -> f32 {
        let f = self.sim.forward();
        f.x.atan2(f.z)
    }

    /// veh55: the chassis collider handle (for the car-shape swap).
    pub(crate) fn collider_handle55(&self) -> ColliderHandle {
        self.collider
    }

    /// World transform of the chassis box.
    fn box_iso(&self, pos: Vec3, rot: Quat) -> Isometry<Real> {
        iso(pos + rot * self.chassis.center, rot)
    }

    /// Lowest wheel-bottom height in world space with the suspension fully
    /// compressed (the highest the road can be under a wheel that still
    /// stands on it).
    fn wheel_bottom(&self) -> f32 {
        self.wheel_bottoms().map(|p| p.y).fold(f32::MAX, f32::min)
    }

    /// World-space tyre bottoms with the suspension fully compressed.
    fn wheel_bottoms(&self) -> impl Iterator<Item = Vec3> + '_ {
        let s = &self.sim;
        s.wheels.iter().map(|w| s.position + s.rotation * (w.mount + Vec3::Y * (w.axle.spring_length.max(0.05) * 0.5 - w.radius)))
    }
}

fn iso(p: Vec3, q: Quat) -> Isometry<Real> {
    Isometry::from_parts(
        Translation3::new(p.x, p.y, p.z),
        UnitQuaternion::new_normalize(Quaternion::new(q.w, q.x, q.y, q.z)),
    )
}

/// Suspension rays for one car: everything except its own chassis.
struct CarGround<'a> {
    q: QueryPipeline<'a>,
}

impl Ground for CarGround<'_> {
    fn raycast(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<SimRayHit> {
        ray(&self.q, origin, dir, max_distance)
    }
}

fn ray(q: &QueryPipeline<'_>, origin: Vec3, dir: Vec3, max: f32) -> Option<SimRayHit> {
    let d = dir.normalize_or_zero();
    if d == Vec3::ZERO {
        return None;
    }
    let r = Ray::new(point![origin.x, origin.y, origin.z], na(d));
    let (_, hit) = q.cast_ray_and_get_normal(&r, max, true)?;
    let mut n = gl(&hit.normal);
    // Triangle meshes are two-sided: face the normal against the ray.
    if n.dot(d) > 0.0 {
        n = -n;
    }
    Some(SimRayHit { distance: hit.time_of_impact, normal: n })
}

/// roads54: STILWATER_ROADCOL54=0 = old (traffic suspension rays hit soft props).
fn roadcol54_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROADCOL54").map_or(true, |v| v.trim() != "0"))
}

/// The whole physics world (city + cars) as suspension ground.
impl Ground for PhysicsWorld {
    fn raycast(&self, origin: Vec3, dir: Vec3, max_distance: f32) -> Option<SimRayHit> {
        // veh21: traffic cars ride on this; their own / other traffic boxes are not ground.
        // roads54: nor are soft props (breakable fences / benches / patio chairs: the player's car suspension
        // already ignores them, col18) - traffic wheels and far lane-riding cars climbed their boxes.
        // STILWATER_ROADCOL54=0 = old.
        let skip_soft = roadcol54_on() && !self.soft.is_empty();
        if self.obstacle_of.is_empty() && !skip_soft {
            return ray(&self.queries(), origin, dir, max_distance);
        }
        let pred = |h: ColliderHandle, _: &Collider| !self.obstacle_of.contains_key(&h) && !(skip_soft && self.soft.contains(&h));
        ray(&self.queries().with_filter(QueryFilter::exclude_dynamic() /* rag23 */.predicate(&pred)), origin, dir, max_distance)
    }
}

impl PhysicsWorld {
    /// Add a car (its sim already placed) with a chassis collider.
    pub fn add_vehicle(&mut self, sim: VehicleSim, chassis: ChassisBox) -> VehicleId {
        let c = ColliderBuilder::cuboid(chassis.half.x, chassis.half.y, chassis.half.z)
            .position(iso(sim.position + sim.rotation * chassis.center, sim.rotation))
            .friction(0.5)
            .build();
        let collider = self.colliders.insert(c);
        let v = Vehicle {
            sim,
            chassis,
            controls: Controls::default(),
            asleep: false,
            frozen: false,
            impacts: Vec::new(),
            collider,
            still: 0.0,
            flipped: 0.0,
            roof_anchor: None, // drive40
            ignore51: Vec::new(), // mission51b
            infinite_mass51: false, // mission51b
        };
        let slot = match self.vehicles.iter().position(Option::is_none) {
            Some(i) => {
                self.vehicles[i] = Some(v);
                i
            }
            None => {
                self.vehicles.push(Some(v));
                self.vehicles.len() - 1
            }
        };
        self.car_colliders.insert(collider, slot);
        self.dirty = true;
        VehicleId(slot)
    }

    /// Build a car standing on whatever is below `pos` (static city only),
    /// wheels touching, facing `yaw` (0 = +Z, positive towards +X). Without
    /// ground below, the car is placed at `pos` and frozen until it arrives.
    pub fn spawn_vehicle(&mut self, car: &Car, params: &sr_vehicle::HandlingParams, pos: Vec3, yaw: f32) -> VehicleId {
        let mut sim = VehicleSim::new(car, params, pos);
        sim.rotation = Quat::from_rotation_y(yaw);
        let chassis = ChassisBox::from_car(car);
        // Rest height: wheel bottoms at the ground (half suspension travel).
        let low = sim
            .wheels
            .iter()
            .map(|w| w.mount.y - w.radius - w.axle.spring_length.max(0.05) * 0.5)
            .fold(f32::MAX, f32::min);
        let low = if low.is_finite() { low } else { car.bbox_min.y };
        let ground = self.raycast_static(pos + Vec3::Y * 2.0, Vec3::NEG_Y, 50.0);
        let frozen = ground.is_none();
        let y = ground.map_or(pos.y, |h| h.point.y);
        sim.position = Vec3::new(pos.x, y - low + 0.05, pos.z);
        let id = self.add_vehicle(sim, chassis);
        if let Some(v) = self.vehicle_mut(id) {
            v.frozen = frozen;
        }
        // veh55: collider follows the drawn body (STILWATER_CARCOL55=0 = old box)
        if crate::carcol55_on() {
            let shape = self.car_shape_cache55.entry(car.name.clone()).or_insert_with(|| crate::CarShape55::from_car(car, chassis.center.y - chassis.half.y, chassis.center)).clone();
            if let Some(s) = shape {
                self.set_vehicle_shape55(id, &s);
            }
        }
        id
    }

    pub fn remove_vehicle(&mut self, id: VehicleId) -> Option<Vehicle> {
        let v = self.vehicles.get_mut(id.0)?.take()?;
        self.car_colliders.remove(&v.collider);
        self.colliders.remove(v.collider, &mut self.islands, &mut self.bodies, false);
        self.removed113 += 1; // bvh113
        self.dirty = true;
        Some(v)
    }

    pub fn vehicle(&self, id: VehicleId) -> Option<&Vehicle> {
        self.vehicles.get(id.0)?.as_ref()
    }

    pub fn vehicle_mut(&mut self, id: VehicleId) -> Option<&mut Vehicle> {
        self.vehicles.get_mut(id.0)?.as_mut()
    }

    pub fn vehicle_ids(&self) -> impl Iterator<Item = VehicleId> + '_ {
        self.vehicles.iter().enumerate().filter(|(_, v)| v.is_some()).map(|(i, _)| VehicleId(i))
    }

    /// Set a car's driver input (wakes it up).
    pub fn set_controls(&mut self, id: VehicleId, controls: Controls) {
        if let Some(v) = self.vehicle_mut(id) {
            let active = controls.throttle != 0.0 || controls.brake != 0.0 || controls.steer != 0.0;
            if active {
                v.asleep = false;
            }
            v.controls = controls;
        }
    }

    /// Teleport a car (at rest, upright, facing `yaw`).
    pub fn place_vehicle(&mut self, id: VehicleId, position: Vec3, yaw: f32) {
        if let Some(v) = self.vehicle_mut(id) {
            v.sim.position = position;
            v.sim.rotation = Quat::from_rotation_y(yaw);
            v.sim.velocity = Vec3::ZERO;
            v.sim.angular_velocity = Vec3::ZERO;
            v.asleep = false;
            v.frozen = false;
        }
        self.dirty = true;
    }

    /// Chassis collider of the car `handle` belongs to.
    /// drive34: does a car-sized box (body-space `center`, `half` extents) at `pos` / `yaw` overlap anything
    /// solid (city statics, cars, obstacle boxes; soft props pass)? Used to keep spawned cars out of walls.
    pub fn car_box_blocked(&self, pos: Vec3, yaw: f32, center: Vec3, half: Vec3) -> bool {
        let soft = &self.soft;
        let pred = |h: ColliderHandle, _: &Collider| !soft.contains(&h);
        let q = self.queries().with_filter(QueryFilter::exclude_dynamic().predicate(&pred));
        let rot = Quat::from_rotation_y(yaw);
        let shape = Cuboid::new(na(half));
        q.intersect_shape(iso(pos + rot * center, rot), &shape).next().is_some()
    }

    pub fn vehicle_of_collider(&self, handle: ColliderHandle) -> Option<VehicleId> {
        self.car_colliders.get(&handle).map(|&i| VehicleId(i))
    }

    /// Simulate every car by `dt` (split into steps of at most 1/60 s), then
    /// refresh the query structures so ray casts and the walking character
    /// see the moved chassis boxes.
    pub fn step_vehicles(&mut self, dt: f32) {
        self.sync();
        let ids: Vec<usize> = (0..self.vehicles.len()).filter(|&i| self.vehicles[i].is_some()).collect();
        for &i in &ids {
            if let Some(v) = self.vehicles[i].as_mut() {
                v.impacts.clear();
            }
        }
        // motion12: equal steps from the real frame time.
        // motion14: <= 1/240 s (was 1/60): the chassis sweep / car-car push ran at
        // 1/60 at 30-60 fps but 1/240 at 240 fps, so a car pushing a parked car
        // moved at 2.1 vs 1.2 m/s depending on fps. Now 30/60/120/240 fps all step
        // exactly 1/240 s (144/180 fps: 1/288, 1/360) = same driving at any fps.
        let total = dt.clamp(0.0, 0.1);
        if total > 1e-5 {
            // motion14: STILWATER_VEH_HZ=60 restores the old step for A/B tests.
            static HZ: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
            let hz = *HZ.get_or_init(|| std::env::var("STILWATER_VEH_HZ").ok().and_then(|v| v.trim().parse().ok()).filter(|h: &f32| (30.0..=1000.0).contains(h)).unwrap_or(240.0));
            let steps = (total * hz - 1e-3).ceil().max(1.0) as usize;
            let h = total / steps as f32;
            for _ in 0..steps {
                for &i in &ids {
                    self.step_one(i, h);
                }
            }
        }
        if !ids.is_empty() {
            self.dirty = true;
            self.step(dt.max(1e-4));
        }
    }

    fn step_one(&mut self, slot: usize, dt: f32) {
        let Some(mut v) = self.vehicles[slot].take() else { return };
        let own = v.collider;
        let mut pushes: Vec<(usize, Vec3)> = Vec::new();
        let mut ob_hits: Vec<(ColliderHandle, Vec3)> = Vec::new(); // veh21: traffic boxes hit
        {
            let soft = &self.soft;
            // mission51b: + the cars in ignore51 (attached trailer / carried cars).
            let ign: Vec<ColliderHandle> = v.ignore51.iter().filter_map(|o| self.vehicles.get(o.0).and_then(Option::as_ref)).map(|o| o.collider).collect();
            let pred = |h: ColliderHandle, _: &Collider| h != own && !soft.contains(&h) && !ign.contains(&h); // col18: cars pass soft props
            let q = self.queries().with_filter(QueryFilter::exclude_dynamic() /* rag23 */.predicate(&pred));
            let pred_static = |h: ColliderHandle, _: &Collider| !self.car_colliders.contains_key(&h) && !soft.contains(&h) && !self.obstacle_of.contains_key(&h); // veh21
            let qs = self.queries().with_filter(QueryFilter::exclude_dynamic() /* rag23 */.predicate(&pred_static));
            simulate(&mut v, slot, dt, &q, &qs, self.narrow_phase.query_dispatcher(), &self.car_colliders, &mut pushes, &self.obstacle_of, &mut ob_hits, &self.obstacle_break); // drive38: + breakables
        }
        // car33: what did a hard static hit hit (collider bounds; finds invisible blockers).
        for (h, closing, at, n) in CAR33_HARD.with(|c| std::mem::take(&mut *c.borrow_mut())) {
            if let Some(c) = self.colliders.get(h) {
                let a = c.compute_aabb();
                eprintln!("car33 hard static hit {closing:.1} m/s: collider {:?} aabb min ({:.1},{:.1},{:.1}) max ({:.1},{:.1},{:.1}) user {}", h, a.mins.x, a.mins.y, a.mins.z, a.maxs.x, a.maxs.y, a.maxs.z, c.user_data);
                // drive34: where, and which triangle (finds invisible blockers inside a chunk mesh).
                // Rays from the box centre (3 heights) against the contact normal: first solid point.
                let mut best: Option<(f32, Vec3, u32)> = None;
                let side = n.cross(Vec3::Y).normalize_or_zero();
                for (dy, ds) in [(-0.4f32, 0.0f32), (0.0, 0.0), (0.4, 0.0), (0.0, -0.8), (0.0, 0.8), (-0.4, -0.8), (-0.4, 0.8)] {
                    let o = at + Vec3::Y * dy + side * ds;
                    let ray = Ray::new(rapier3d::na::Point3::new(o.x, o.y, o.z), na(-n));
                    if let Some(hit) = c.shape().cast_ray_and_get_normal(c.position(), &ray, 4.0, true) {
                        let f = match hit.feature { rapier3d::parry::shape::FeatureId::Face(f) => f, _ => u32::MAX };
                        if best.is_none_or(|b| hit.time_of_impact < b.0) {
                            best = Some((hit.time_of_impact, o - n * hit.time_of_impact, f));
                        }
                    }
                }
                let tri = best.map(|b| b.2).unwrap_or(u32::MAX);
                let t = c.shape().as_trimesh().filter(|_| tri != u32::MAX).and_then(|m| { let k = m.num_triangles() as u32; (k > 0).then(|| m.triangle(tri % k).transformed(c.position())) });
                eprintln!("drive34 hard hit: box centre ({:.1},{:.1},{:.1}) normal ({:.2},{:.2},{:.2}) solid at {:?} triangle {tri} {:?}", at.x, at.y, at.z, n.x, n.y, n.z, best.map(|b| b.1), t.map(|t| [[t.a.x, t.a.y, t.a.z], [t.b.x, t.b.y, t.b.z], [t.c.x, t.c.y, t.c.z]]));
            }
        }
        // veh21: momentum exchange with traffic cars (obstacle boxes).
        for (h, n) in ob_hits {
            if let Some((dv, closing)) = self.obstacle_push(h, n, v.sim.velocity, v.sim.mass, RESTITUTION) {
                v.sim.velocity += dv;
                if closing > 2.0 {
                    v.sim.angular_velocity *= IMPACT_SPIN_KEEP;
                }
                v.impacts.push(Impact { speed: closing, normal: n, point: v.sim.position, other: None, attacker133: false });
            }
        }
        // Momentum exchange with the cars we hit (n points from the other car to us).
        for (other, n) in pushes {
            let Some(o) = self.vehicles.get_mut(other).and_then(Option::as_mut) else { continue };
            let vrel = (v.sim.velocity - o.sim.velocity).dot(n);
            if vrel >= 0.0 {
                continue;
            }
            // mission51b: an infinite-mass car has 1/m = 0 (both infinite: plain exchange).
            // crash133 CRASH133 (#174): retail SR1 0x8225A3C8 - speed(hitter) - speed(struck) > damage_attacker_bonus_speed_diff
            // (gameplay_constants 0x838F83DC = 5 m/s, VERIFIED) before the exchange -> the struck car takes the attacker bonus.
            let att133 = crash133_on() && v.sim.velocity.length() - o.sim.velocity.length() > ATTACK133_DV;
            let (im1, im2) = match (v.infinite_mass51, o.infinite_mass51) { (true, false) => (0.0, 1.0 / o.sim.mass), (false, true) => (1.0 / v.sim.mass, 0.0), _ => (1.0 / v.sim.mass, 1.0 / o.sim.mass) };
            let j = -(1.0 + RESTITUTION) * vrel / (im1 + im2);
            v.sim.velocity += n * (j * im1);
            o.sim.velocity -= n * (j * im2);
            // crash132 CRASH132 (#174 'pretty much nothing happens when crashing'): car vs car was a pure linear exchange - an
            // off-centre hit (clipping a corner, T-bone near the bumper) now also spins both cars (angular impulse r x J about
            // each centre of mass, contact = point of the other car's box nearest the hitter's centre; same scaling as the
            // drive33 wall spin: 0.6, roll/pitch x0.3, max 3 rad/s - GUESSED). Head-on / centred hits stay straight.
            // crash133: still GUESSED - retail is a full Havok rigid-body response (no scale) damped by Collision_Spin_Damping 3 above
            // Collision_Spin_Threshold 230 deg/s (already sr-vehicle SPIN53); our kinematic chassis has no solver to copy it 1:1.
            if crash132_on() && -vrel > 1.5 {
                let oc = o.sim.position + o.sim.rotation * o.chassis.center;
                let vc = v.sim.position + v.sim.rotation * v.chassis.center;
                let ql = o.sim.rotation.inverse() * (vc - oc);
                let p = oc + o.sim.rotation * ql.clamp(-o.chassis.half, o.chassis.half);
                let spin = |c: &mut Vehicle, imp: Vec3| {
                    if c.infinite_mass51 { return; }
                    let inv = c.sim.rotation.inverse();
                    let r = inv * (p - c.sim.position) - c.sim.com;
                    let dw = r.cross(inv * imp) / c.sim.inertia * 0.6;
                    let dw = Vec3::new(dw.x * 0.3, dw.y, dw.z * 0.3).clamp_length_max(3.0);
                    if dw.is_finite() { c.sim.angular_velocity += c.sim.rotation * dw; }
                };
                spin(&mut v, n * j);
                spin(o, -n * j);
            }
            o.asleep = false;
            o.impacts.push(Impact { speed: -vrel, normal: -n, point: o.sim.position, other: Some(VehicleId(slot)), attacker133: att133 }); // crash133: + attacker flag
        }
        // Move the chassis collider.
        if let Some(c) = self.colliders.get_mut(own) {
            c.set_position(v.box_iso(v.sim.position, v.sim.rotation));
        }
        self.vehicles[slot] = Some(v);
    }
}

#[allow(clippy::too_many_arguments)]
fn simulate(
    v: &mut Vehicle,
    slot: usize,
    dt: f32,
    q: &QueryPipeline<'_>,
    qs: &QueryPipeline<'_>,
    dispatcher: &dyn QueryDispatcher,
    car_colliders: &std::collections::HashMap<ColliderHandle, usize>,
    pushes: &mut Vec<(usize, Vec3)>,
    obstacle_of: &std::collections::HashMap<ColliderHandle, u32>,
    ob_hits: &mut Vec<(ColliderHandle, Vec3)>,
    breakable: &std::collections::HashMap<u32, f32>, // drive38
) {
    let centre = v.sim.position + v.sim.rotation * v.chassis.center;
    // Ground not streamed in: wait. A wheel on the ground or ground under
    // the centre or any wheel counts (small holes in the collision under
    // the middle of the car must not freeze it).
    let has_ground = v.sim.wheels.iter().any(|w| w.contact)
        || qs_ray(qs, centre + Vec3::Y * 1.0, Vec3::NEG_Y, NO_GROUND_FREEZE).is_some()
        || v.wheel_bottoms().any(|p| qs_ray(qs, p + Vec3::Y * 1.5, Vec3::NEG_Y, NO_GROUND_FREEZE).is_some());
    if !has_ground {
        v.frozen = true;
        v.sim.velocity = Vec3::ZERO;
        v.sim.angular_velocity = Vec3::ZERO;
        return;
    }
    v.frozen = false;
    if v.asleep {
        return;
    }
    let (p0, r0) = (v.sim.position, v.sim.rotation);
    let ground = CarGround { q: q.clone() };
    v.sim.step(dt, v.controls, &ground);
    if !(v.sim.position.is_finite() && v.sim.velocity.is_finite() && v.sim.rotation.is_finite()) {
        v.sim.position = p0;
        v.sim.rotation = r0;
        v.sim.velocity = Vec3::ZERO;
        v.sim.angular_velocity = Vec3::ZERO;
        return;
    }
    let (p1, mut r1) = (v.sim.position, v.sim.rotation);
    let shape = Cuboid::new(na(v.chassis.half));

    // 1. Rotation in place: push out of anything it rotated into; give up the
    //    rotation if that does not work.
    let mut pos = p0;
    if let Some(fix) = depenetrate(q, dispatcher, &shape, v.chassis.center, pos, r1) {
        pos += fix;
    } else {
        r1 = r0;
        v.sim.angular_velocity *= 0.5;
        if let Some(fix) = depenetrate(q, dispatcher, &shape, v.chassis.center, pos, r1) {
            pos += fix;
        }
    }

    // 2. Sweep the translation and slide.
    let mut remaining = p1 - p0;
    let mut vel = v.sim.velocity;
    let mut hits: Vec<(Vec3, Option<usize>, Vec3)> = Vec::new();
    for _ in 0..3 {
        if remaining.length_squared() < 1e-10 {
            break;
        }
        let opts = ShapeCastOptions {
            max_time_of_impact: 1.0,
            target_distance: SKIN,
            stop_at_penetration: false,
            compute_impact_geometry_on_penetration: true,
        };
        let start = iso(pos + r1 * v.chassis.center, r1);
        let Some((h, hit)) = q.cast_shape(&start, &na(remaining), &shape, opts) else {
            pos += remaining;
            break;
        };
        let t = hit.time_of_impact.clamp(0.0, 1.0);
        pos += remaining * t;
        remaining *= 1.0 - t;
        let mut n = gl(&hit.normal1).normalize_or_zero();
        if n.dot(remaining) > 0.0 || (n == Vec3::ZERO) {
            n = if n == Vec3::ZERO { -remaining.normalize_or_zero() } else { -n };
        }
        let rem_full = remaining; // car33
        remaining -= n * remaining.dot(n).min(0.0);
        // drive34: touching at t = 0 the box sits inside the cast's SKIN target distance, so every
        // later cast (even straight along the wall) hit again at t = 0 and the car stuck to walls
        // with the throttle held (stopped dead beside low walls / curbs). Back off by SKIN so the slide
        // along the surface can move. STILWATER_DRIVE34=0 = old.
        if t <= 1e-4 && drive34_on() && !obstacle_of.contains_key(&h) {
            pos += n * SKIN;
        }
        if obstacle_of.contains_key(&h) {
            ob_hits.push((h, n)); // veh21: resolved with both masses in `step_one`
            // car33: already overlapping an obstacle box (spawned on a prop / a traffic car moved
            // into us): the sweep returned t = 0 every step, the car stood still while the sim
            // kept integrating speed (then launched). Let it move; the push separates them.
            // drive38: not through a standing lamp post (a wall until it breaks): slide along it like a wall.
            let wall38 = obstacle_of.get(&h).is_some_and(|id| breakable.contains_key(id));
            if wall38 {
                if t <= 1e-4 {
                    pos += n * SKIN;
                }
                continue;
            }
            if t <= 1e-4 && sr_vehicle::sim::drive33_on() {
                pos += rem_full;
                break;
            }
            continue;
        }
        hits.push((n, car_colliders.get(&h).copied(), gl(&hit.witness1.coords)));
        if car_colliders.get(&h).is_none() && -v.sim.velocity.dot(n) > 8.0 {
            CAR33_HARD.with(|c| c.borrow_mut().push((h, -v.sim.velocity.dot(n), pos + r1 * v.chassis.center, n))); // car33 diagnostics // drive34: + box centre, triangle
        }
    }

    // 3. Velocity response per distinct contact normal.
    for (n, other, point) in hits {
        let vn = vel.dot(n);
        if vn >= 0.0 {
            continue;
        }
        let closing = -vn;
        match other {
            Some(o) if o != slot => {
                // Car vs car: resolved with both masses in `step_one`.
                pushes.push((o, n));
            }
            _ => {
                // Ground-like surfaces (ramps, slopes) do not bounce the car.
                let e = if n.y > 0.6 { 0.0 } else { RESTITUTION };
                vel -= n * vn * (1.0 + e);
                // Scrape: lose tangential speed in proportion to the impact.
                let vt = vel - n * vel.dot(n);
                let keep = (1.0 - IMPACT_SPEED_LOSS * closing).clamp(0.3, 1.0);
                vel = n * vel.dot(n) + vt * keep;
            }
        }
        if closing > 2.0 {
            v.sim.angular_velocity *= IMPACT_SPIN_KEEP;
        }
        // car33: an off-centre wall hit spins the car (angular impulse r x J about the centre of
        // mass; contact = chassis box surface towards the wall). Head-on hits stay straight,
        // clipping a corner yaws the car round. Strength GUESSED (0.6). STILWATER_DRIVE33=0 = old.
        if other.is_none() && n.y.abs() < 0.6 && closing > 1.5 && sr_vehicle::sim::drive33_on() {
            let inv = r1.inverse();
            let d = inv * -n;
            let half = v.chassis.half;
            let t = (0..3).filter(|&k| d[k].abs() > 1e-4).map(|k| half[k] / d[k].abs()).fold(f32::MAX, f32::min).min(half.length());
            let contact = v.chassis.center + d * t;
            let r = contact - v.sim.com;
            let j = (inv * n) * closing * (1.0 + RESTITUTION) * v.sim.mass;
            let dw = r.cross(j) / v.sim.inertia * 0.6;
            let dw = Vec3::new(dw.x * 0.3, dw.y, dw.z * 0.3).clamp_length_max(3.0);
            v.sim.angular_velocity += r1 * dw;
        }
        v.impacts.push(Impact { speed: closing, normal: n, point, other: other.map(VehicleId), attacker133: false });
    }
    v.sim.position = pos;
    v.sim.rotation = r1;
    v.sim.velocity = vel;

    // 4. Sunk below the street (e.g. a crack between chunk meshes): lift.
    //    Compared per wheel (fully compressed tyre bottom against the surface
    //    right under that wheel), so slopes do not trigger it.
    let up = v.sim.up();
    if up.y > 0.5 {
        let mut deficit: Option<f32> = None;
        for p in v.wheel_bottoms() {
            if let Some(g) = qs_ray(qs, p + Vec3::Y * 1.5, Vec3::NEG_Y, 3.0) {
                if g.normal.y > 0.7 {
                    let d = p.y + 1.5 - g.distance;
                    let d = d - p.y;
                    deficit = Some(deficit.map_or(d, |m: f32| m.max(d)));
                }
            }
        }
        if let Some(d) = deficit.filter(|&d| d > 0.12) {
            if diag36() { eprintln!("drive36 diag: sunk-lift {d:.2} m at {:.2?} up.y {:.2}", v.sim.position, up.y); }
            v.sim.position.y += d;
            v.sim.velocity.y = v.sim.velocity.y.max(0.0);
        } else if deficit.is_none() {
            let c = v.sim.position + v.sim.rotation * v.chassis.center;
            if qs_ray(qs, c, Vec3::NEG_Y, 10.0).is_none() {
                if let Some(g) = qs_ray(qs, c + Vec3::Y * 4.0, Vec3::NEG_Y, 4.0) {
                    // Centre already below a surface that is right above it.
                    let surface = c.y + 4.0 - g.distance;
                    if g.normal.y > 0.7 && surface - v.wheel_bottom() < 2.5 {
                        if diag36() { eprintln!("drive36 diag: centre-lift {:.2} m at {:.2?}", surface - v.wheel_bottom(), v.sim.position); }
                        v.sim.position.y += surface - v.wheel_bottom();
                        v.sim.velocity.y = v.sim.velocity.y.max(0.0);
                    }
                }
            }
        }
    }

    // 5. Flip recovery and sleeping.
    let speed = v.sim.velocity.length();
    if up.y < 0.3 && speed < 1.5 && !(flip36_on() && up.y < -0.5) { // drive36: not from the roof
        v.flipped += dt;
        if v.flipped > FLIP_RECOVER_SECS {
            let f = v.sim.forward();
            let yaw = f.x.atan2(f.z);
            v.sim.rotation = Quat::from_rotation_y(yaw);
            v.sim.position.y += 1.5;
            v.sim.velocity = Vec3::ZERO;
            v.sim.angular_velocity = Vec3::ZERO;
            v.flipped = 0.0;
        }
    } else {
        v.flipped = 0.0;
    }
    let idle = v.controls.throttle == 0.0 && v.controls.steer == 0.0;
    let all_down = v.sim.wheels.iter().all(|w| w.contact);
    // drive40: a car resting on its ROOF never slept (no wheel contact; the box sim leaves 0-1.5 m/s of
    // velocity noise while the collision passes keep the position put). On the roof judge rest by the
    // real displacement instead. STILWATER_ROOFSLEEP40=0 = old.
    // Per-step displacement bounces by ~1 cm on the roof, so the window keeps an anchor: still while the
    // car stays within ROOF_REST_RADIUS of where the window started (= under ~0.1 m/s on average).
    let roof_rest = if roofsleep40_on() && up.y < -0.5 && idle {
        let a = *v.roof_anchor.get_or_insert(v.sim.position);
        if (v.sim.position - a).length() < ROOF_REST_RADIUS && v.sim.angular_velocity.length() < 0.3 {
            true
        } else {
            v.roof_anchor = Some(v.sim.position);
            false
        }
    } else {
        v.roof_anchor = None;
        false
    };
    if idle && ((all_down && speed < 0.08 && v.sim.angular_velocity.length() < 0.08) || roof_rest) {
        v.still += dt;
        if v.still > SLEEP_SECS {
            v.asleep = true;
            v.sim.velocity = Vec3::ZERO;
            v.sim.angular_velocity = Vec3::ZERO;
        }
    } else {
        v.still = 0.0;
    }
}

fn qs_ray(q: &QueryPipeline<'_>, origin: Vec3, dir: Vec3, max: f32) -> Option<SimRayHit> {
    ray(q, origin, dir, max)
}

/// Translation that moves the box at (`pos`, `rot`) out of everything it
/// overlaps (`Some(ZERO)` when already free); `None` when it is still stuck
/// after a few iterations or the push is implausibly large.
fn depenetrate(q: &QueryPipeline<'_>, dispatcher: &dyn QueryDispatcher, shape: &Cuboid, center: Vec3, pos: Vec3, rot: Quat) -> Option<Vec3> {
    let mut fix = Vec3::ZERO;
    for _ in 0..4 {
        let at = iso(pos + fix + rot * center, rot);
        let mut deepest: Option<(f32, Vec3)> = None;
        for (_, co) in q.intersect_shape(at, shape) {
            let pos12 = at.inv_mul(co.position());
            let Ok(Some(c)) = dispatcher.contact(&pos12, shape, co.shape(), 0.0) else { continue };
            if c.dist >= 0.0 {
                continue;
            }
            // normal1: box-local outward normal towards the other shape.
            let n = at.rotation * c.normal1.into_inner();
            let n = gl(&n);
            if deepest.is_none_or(|(d, _)| c.dist < d) {
                deepest = Some((c.dist, n));
            }
        }
        let Some((d, n)) = deepest else { return Some(fix) };
        fix += n * (d - SKIN);
        if fix.length() > 0.6 {
            return None;
        }
    }
    let at = iso(pos + fix + rot * center, rot);
    q.intersect_shape(at, shape).next().is_none().then_some(fix)
}
