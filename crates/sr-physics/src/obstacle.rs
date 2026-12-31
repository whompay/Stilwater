// SPDX-License-Identifier: Apache-2.0
//! veh21: moving *obstacle boxes* (AI traffic cars) in the physics world.
//!
//! The traffic director simulates its own cars (no rapier bodies). Every
//! frame the game hands their chassis boxes to [`PhysicsWorld::set_obstacles`];
//! they become collider cuboids (no body = kinematic, moved by hand), so
//! - the walking character (rapier character controller) cannot walk through them,
//! - ped / bullet / probe rays ([`PhysicsWorld::raycast`]) hit them,
//! - the player's car sweep stops at them and exchanges momentum: the velocity
//!   change of the obstacle is collected and read back with
//!   [`PhysicsWorld::take_obstacle_pushes`] (applied to the traffic car's sim).
//! Ground-like queries (raycast_static, suspension rays of traffic cars via the
//! `Ground` impl, the camera ray) ignore them.

use crate::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::na::{Quaternion, Translation3, UnitQuaternion};
use rapier3d::prelude::*;

/// One obstacle box for a frame (world space).
#[derive(Clone, Copy, Debug)]
pub struct ObstacleBox {
    /// Stable id (traffic car id).
    pub id: u32,
    /// Box centre (world space).
    pub center: Vec3,
    pub rotation: Quat,
    pub half: Vec3,
    pub velocity: Vec3,
    pub mass: f32,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct ObstacleState {
    pub collider: ColliderHandle,
    pub velocity: Vec3,
    pub mass: f32,
    pub half: Vec3,
    pub center: Vec3,
    pub rotation: Quat,
    pub seen: bool,
}

pub(crate) fn iso(p: Vec3, q: Quat) -> Isometry<Real> {
    Isometry::from_parts(Translation3::new(p.x, p.y, p.z), UnitQuaternion::new_normalize(Quaternion::new(q.w, q.x, q.y, q.z)))
}

impl PhysicsWorld {
    /// veh21: replace the obstacle set with `boxes` (moved / added / removed by id).
    pub fn set_obstacles(&mut self, boxes: &[ObstacleBox]) {
        for s in self.obstacles.values_mut() {
            s.seen = false;
        }
        for b in boxes {
            if !(b.center.is_finite() && b.rotation.is_finite() && b.half.is_finite()) {
                continue;
            }
            let half = b.half.max(Vec3::splat(0.05));
            match self.obstacles.get_mut(&b.id) {
                Some(s) if (s.half - half).abs().max_element() < 1e-3 => {
                    if let Some(c) = self.colliders.get_mut(s.collider) {
                        c.set_position(iso(b.center, b.rotation));
                    }
                    s.velocity = b.velocity;
                    s.mass = b.mass.max(1.0);
                    s.center = b.center;
                    s.rotation = b.rotation;
                    s.seen = true;
                }
                _ => {
                    if let Some(old) = self.obstacles.remove(&b.id) {
                        self.obstacle_of.remove(&old.collider);
                        self.colliders.remove(old.collider, &mut self.islands, &mut self.bodies, false);
                        self.removed113 += 1; // bvh113
                    }
                    let c = match self.obstacle_shape55.get(&b.id) { Some(s) => ColliderBuilder::new(s.clone()), None => ColliderBuilder::cuboid(half.x, half.y, half.z) }.position(iso(b.center, b.rotation)).friction(0.5).build(); // veh55: car shape if set
                    let h = self.colliders.insert(c);
                    self.obstacle_of.insert(h, b.id);
                    self.obstacles.insert(b.id, ObstacleState { collider: h, velocity: b.velocity, mass: b.mass.max(1.0), half, center: b.center, rotation: b.rotation, seen: true });
                }
            }
        }
        let gone: Vec<u32> = self.obstacles.iter().filter(|(_, s)| !s.seen).map(|(&id, _)| id).collect();
        for id in gone {
            self.obstacle_shape55.remove(&id); // veh55
            if let Some(s) = self.obstacles.remove(&id) {
                self.obstacle_of.remove(&s.collider);
                self.colliders.remove(s.collider, &mut self.islands, &mut self.bodies, false);
                self.removed113 += 1; // bvh113
            }
        }
        self.dirty = true;
        self.sync();
    }

    /// crash132 (#174): the owner already applied a push to obstacle `id` after this frame's set_obstacles: its box velocity
    /// now (so the next car step does not see the old velocity and push a second time = car slowed twice).
    pub fn set_obstacle_velocity132(&mut self, id: u32, velocity: Vec3) {
        if let Some(s) = self.obstacles.get_mut(&id) && velocity.is_finite() {
            s.velocity = velocity;
        }
    }

    /// veh21: velocity changes the player's car (and other physics cars) gave obstacles since the last call.
    pub fn take_obstacle_pushes(&mut self) -> Vec<(u32, Vec3)> {
        self.obstacle_dv.drain().collect()
    }

    /// drive38: obstacle boxes that are anchored breakable props: (id, damage left before they dislodge). Replaces the set.
    pub fn set_obstacle_breakables(&mut self, list: &[(u32, f32)]) {
        self.obstacle_break.clear();
        self.obstacle_break.extend(list.iter().copied());
    }

    /// drive38: car hits on breakable obstacle boxes since the last call: (id, damage, dislodged).
    pub fn take_obstacle_hits(&mut self) -> Vec<(u32, f32, bool)> {
        std::mem::take(&mut self.obstacle_hits)
    }

    /// veh21: is `collider` an obstacle box (traffic car)?
    pub fn is_obstacle(&self, collider: ColliderHandle) -> bool {
        self.obstacle_of.contains_key(&collider)
    }

    pub fn obstacle_count(&self) -> usize {
        self.obstacles.len()
    }

    /// veh21 (for peds / AI): the obstacle box or physics car chassis that a circle of
    /// `radius` at `p` (feet, y used for a 0..2 m height band) overlaps, as
    /// (id, push-out vector in XZ). id = traffic car id, or u32::MAX - slot for physics cars.
    pub fn car_overlap(&self, p: Vec3, radius: f32) -> Option<(u32, Vec3)> {
        let test = |c: Vec3, r: Quat, h: Vec3| -> Option<Vec3> {
            let l = r.inverse() * (p - c);
            if l.y < -h.y - 2.0 || l.y > h.y + 0.5 {
                return None;
            }
            let (ex, ez) = (h.x + radius, h.z + radius);
            if l.x.abs() >= ex || l.z.abs() >= ez {
                return None;
            }
            let (dx, dz) = (ex - l.x.abs(), ez - l.z.abs());
            let push = if dx < dz { Vec3::X * dx * l.x.signum() } else { Vec3::Z * dz * l.z.signum() };
            Some((r * push).with_y(0.0))
        };
        for (&id, s) in &self.obstacles {
            if let Some(v) = test(s.center, s.rotation, s.half) {
                return Some((id, v));
            }
        }
        for (i, v) in self.vehicles.iter().enumerate() {
            let Some(v) = v else { continue };
            let c = v.sim.position + v.sim.rotation * v.chassis.center;
            if let Some(push) = test(c, v.sim.rotation, v.chassis.half) {
                return Some((u32::MAX - i as u32, push));
            }
        }
        None
    }

    /// veh21: all car boxes (traffic obstacles + physics cars) as (centre, rotation, half extents).
    pub fn car_boxes(&self) -> Vec<(Vec3, Quat, Vec3)> {
        let mut out: Vec<(Vec3, Quat, Vec3)> = self.obstacles.values().map(|s| (s.center, s.rotation, s.half)).collect();
        for v in self.vehicles.iter().flatten() {
            out.push((v.sim.position + v.sim.rotation * v.chassis.center, v.sim.rotation, v.chassis.half));
        }
        out
    }

    /// veh21: physics car chassis boxes only (player car, parked cars).
    /// traffic124 CARACT124: as `vehicle_boxes` + each car's velocity (NPC car-hit test).
    pub fn vehicle_boxes124(&self) -> Vec<(Vec3, Quat, Vec3, Vec3)> {
        self.vehicles.iter().flatten().map(|v| (v.sim.position + v.sim.rotation * v.chassis.center, v.sim.rotation, v.chassis.half, v.sim.velocity)).collect()
    }

    pub fn vehicle_boxes(&self) -> Vec<(Vec3, Quat, Vec3)> {
        self.vehicles.iter().flatten().map(|v| (v.sim.position + v.sim.rotation * v.chassis.center, v.sim.rotation, v.chassis.half)).collect()
    }

    pub(crate) fn obstacle_push(&mut self, collider: ColliderHandle, n: Vec3, my_vel: Vec3, my_mass: f32, restitution: f32) -> Option<(Vec3, f32)> {
        let id = *self.obstacle_of.get(&collider)?;
        let s = self.obstacles.get_mut(&id)?;
        let vrel = (my_vel - s.velocity).dot(n);
        if vrel >= 0.0 {
            return None;
        }
        let (m1, m2) = (my_mass.max(1.0), s.mass);
        // drive38: a breakable anchored prop (retail Streetlight: 100 HP, Dislodge_Hitpoints 20, Dislodged_By cars) is a
        // wall until one hit's damage reaches what is left before it dislodges; then it breaks loose and this same
        // contact is the normal momentum exchange (the car drives on, the pole flies). Damage from the hit = the car
        // crash formula of sr-vehdamage (impulse m*closing - 1000) / 100: GUESSED, retail has no impulse->damage field.
        if let Some(left) = self.obstacle_break.get(&id).copied() {
            let closing = -vrel;
            let dmg = ((m1 * closing - 1000.0) / 100.0).max(0.0);
            let broke = dmg >= left;
            if dmg > 0.0 || broke {
                self.obstacle_hits.push((id, dmg, broke));
            }
            if broke {
                self.obstacle_break.remove(&id);
                // The breaking contact: a free pole hit near its end resists with a quarter of its mass (rigid rod,
                // m/4), retail Streetlight Restitution 0.
                let m2 = (s.mass * 0.25).max(1.0);
                let j = -vrel / (1.0 / m1 + 1.0 / m2);
                let dv_o = -n * (j / m2);
                s.velocity += dv_o;
                *self.obstacle_dv.entry(id).or_insert(Vec3::ZERO) += dv_o;
                return Some((n * (j / m1), closing * (2.0 * m2 / (m1 + m2)).min(1.0)));
            } else {
                if dmg > 0.0 {
                    self.obstacle_break.insert(id, left - dmg);
                }
                return Some((-n * vrel * (1.0 + restitution), closing));
            }
        }
        let j = -(1.0 + restitution) * vrel / (1.0 / m1 + 1.0 / m2);
        let dv_o = -n * (j / m2);
        s.velocity += dv_o;
        *self.obstacle_dv.entry(id).or_insert(Vec3::ZERO) += dv_o;
        // world27: a light obstacle (street prop: trash can, cone) is no crash for the car: the reported impact
        // speed (crash sound, car damage, spin damping) scales with its share of the mass. Cars (>= 1000 kg) unchanged.
        let closing = if m2 < 1000.0 { -vrel * (2.0 * m2 / (m1 + m2)).min(1.0) } else { -vrel };
        Some((n * (j / m1), closing))
    }
}

