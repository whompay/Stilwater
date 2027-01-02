// SPDX-License-Identifier: Apache-2.0
//! rag23: articulated ragdoll bodies (dynamic capsules + limited joints) in the
//! same Rapier world as the streamed city statics, so a falling ped lands on
//! the real ground / walls / props / traffic boxes.
//!
//! Ragdoll colliders are in their own collision group: they never collide with
//! each other (no self-collision jitter, two bodies in a pile pass through), and
//! every world query (rays, the walking character, cars) excludes dynamic bodies,
//! so the player, the camera and the cars ignore them.
//!
//! The API is glam-only (callers need no nalgebra). Poses are world space,
//! right-handed, Y up, proper rotations (no mirroring).

use crate::{PhysicsWorld, na};
use glam::{Quat, Vec3};
use rapier3d::prelude::*;
use rapier3d::na::{Quaternion, Translation3, UnitQuaternion};

/// One rigid body of a ragdoll.
#[derive(Clone, Debug)]
pub struct RagBody {
    /// World pose of the body frame at spawn.
    pub position: Vec3,
    pub rotation: Quat,
    /// Total mass (kg), split over the capsules.
    pub mass: f32,
    /// Capsules in the body frame: (end a, end b, radius).
    pub capsules: Vec<(Vec3, Vec3, f32)>,
    /// Initial linear / angular velocity (world).
    pub linvel: Vec3,
    pub angvel: Vec3,
}

/// Joint limits. Angles in radians, relative to the joint frame (identity
/// relative rotation = angle 0).
#[derive(Clone, Copy, Debug)]
pub enum RagJointKind {
    /// Ball-and-socket with per-axis angular limits [min, max] around the frame's X, Y, Z.
    Ball { limits: [[f32; 2]; 3] },
    /// Hinge around the frame's X axis with an angle range.
    Hinge { limits: [f32; 2] },
}

#[derive(Clone, Copy, Debug)]
pub struct RagJoint {
    pub parent: usize,
    pub child: usize,
    /// Pivot in the parent / child body frames.
    pub anchor_parent: Vec3,
    pub anchor_child: Vec3,
    /// Joint frame rotation in the parent body frame / in the child body frame
    /// (the frames coincide when the joint angle is 0).
    pub frame_parent: Quat,
    pub frame_child: Quat,
    pub kind: RagJointKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RagdollId(pub u32);

/// Per-world ragdoll bookkeeping (lives on [`PhysicsWorld`]).
#[derive(Default)]
pub(crate) struct RagState {
    pub(crate) next: u32,
    pub(crate) sets: std::collections::HashMap<u32, Vec<RigidBodyHandle>>,
    pub(crate) acc: f32,
    /// rag24: wall time of the last step_ragdolls call (ms) and its slowest substep.
    pub(crate) last_ms: f32,
    pub(crate) worst_sub_ms: f32,
    /// rag92: kinematic car bodies in a ragdoll world (id -> body) and a per-world linear velocity clamp (0 = RAG_MAX_LIN).
    pub(crate) cars92: std::collections::HashMap<u32, RigidBodyHandle>,
    pub(crate) max_lin92: f32,
}

/// rag24: velocity clamps after every substep (a body can never fly off / spin up and blow up).
pub const RAG_MAX_LIN: f32 = 14.0;
pub const RAG_MAX_ANG: f32 = 22.0;
/// feedback55: angular damping of new ragdoll bodies (f32 bits; default 0.8). RAG55 sets a lower value (limper bodies).
pub static RAG_ANG_DAMPING: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F4C_CCCD);
/// phys130 RAGCOL130: soft-CCD prediction distance (m, f32 bits) of new ragdoll bodies; 0 = off (old).
pub static RAG_SOFTCCD130: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// phys131 PROPBOX131: ragdoll_patch130 leaves the prop obstacle boxes out (the caller adds them as solid boxes).
pub static PATCH_SKIP_BOX131: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// life150 RAGFRIC150: friction of the kinematic car boxes (f32 bits, combined with MIN); 0 = old 0.6 averaged with the body's 0.9.
pub static RAG_CAR_FRICTION150: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// rag24: substeps per fixed step (stiffer joints, same cost class: the ragdoll world is tiny).
const RAG_SUBSTEPS: usize = 2;

/// Fixed ragdoll step and the most steps per frame (slow frames lose time instead of exploding).
pub const RAG_STEP: f32 = 1.0 / 60.0;
const RAG_MAX_STEPS: usize = 2; // rag23: never more than 2 steps a frame (no spiral)

fn groups() -> InteractionGroups {
    InteractionGroups::new(Group::GROUP_30, Group::ALL ^ Group::GROUP_30)
}

fn quat_na(q: Quat) -> UnitQuaternion<Real> {
    UnitQuaternion::new_normalize(Quaternion::new(q.w, q.x, q.y, q.z))
}

fn iso(p: Vec3, q: Quat) -> Isometry<Real> {
    Isometry::from_parts(Translation3::new(p.x, p.y, p.z), quat_na(q))
}

impl PhysicsWorld {
    /// phys131 PROPBOX131: a solid static box `name#b<k>` (removed with `remove_static(name)`): a ragdoll limb that starts
    /// inside it is pushed out (a hollow trimesh box traps it = bodies inside dock crates).
    pub fn add_static_box131(&mut self, name: &str, k: usize, center: Vec3, rot: Quat, half: Vec3) {
        if !(center.is_finite() && rot.is_finite() && half.is_finite()) { return; }
        let c = ColliderBuilder::cuboid(half.x.max(0.02), half.y.max(0.02), half.z.max(0.02)).position(iso(center, rot.normalize())).friction(0.8).build();
        let h = self.colliders.insert(c);
        self.statics.insert(format!("{name}#b{k}"), h);
        self.dirty = true;
    }

    /// Build a ragdoll. Bodies / joints are taken as given; non-finite input is rejected (None).
    pub fn spawn_ragdoll(&mut self, bodies: &[RagBody], joints: &[RagJoint]) -> Option<RagdollId> {
        let finite = |v: Vec3| v.is_finite();
        if bodies.is_empty() || bodies.iter().any(|b| !finite(b.position) || !b.rotation.is_finite() || !finite(b.linvel) || !finite(b.angvel)) {
            return None;
        }
        let mut handles = Vec::with_capacity(bodies.len());
        for b in bodies {
            let rb = RigidBodyBuilder::dynamic()
                .pose(iso(b.position, b.rotation.normalize()))
                .linvel(na(b.linvel))
                .angvel(na(b.angvel))
                .linear_damping(0.1)
                .angular_damping(f32::from_bits(RAG_ANG_DAMPING.load(std::sync::atomic::Ordering::Relaxed))) // feedback55: settable (default 0.8 = old)
                .ccd_enabled(false) // rag23: CCD vs city trimesh was the 03:31Z step spiral suspect
                .soft_ccd_prediction(f32::from_bits(RAG_SOFTCCD130.load(std::sync::atomic::Ordering::Relaxed))) // phys130: thin walls / rails at speed (0 = off = old)
                .build();
            let h = self.bodies.insert(rb);
            let n = b.capsules.len().max(1) as f32;
            for &(a, e, r) in &b.capsules {
                let c = ColliderBuilder::capsule_from_endpoints(point![a.x, a.y, a.z], point![e.x, e.y, e.z], r.max(0.02))
                    .mass((b.mass / n).max(0.1))
                    .friction(0.9)
                    .restitution(0.05)
                    .collision_groups(groups())
                    .build();
                self.colliders.insert_with_parent(c, h, &mut self.bodies);
            }
            // rag24: inertia floor - thin limb capsules have a tiny twist inertia, so the joint
            // solver spun forearms / shins up to 80-290 rad/s in 3 steps (s23 blow-up guard).
            // A non-colliding ball at the capsule centre adds mass * 0.4 r^2 to every axis.
            let mid = if b.capsules.is_empty() {
                Vec3::ZERO
            } else {
                b.capsules.iter().map(|(a, e, _)| (*a + *e) * 0.5).sum::<Vec3>() / n
            };
            let ball = ColliderBuilder::capsule_from_endpoints(point![mid.x, mid.y, mid.z], point![mid.x, mid.y + 0.001, mid.z], 0.16)
                .mass((b.mass * 0.6).max(0.1))
                .collision_groups(InteractionGroups::new(Group::NONE, Group::NONE))
                .build();
            self.colliders.insert_with_parent(ball, h, &mut self.bodies);
            handles.push(h);
        }
        for j in joints {
            let (Some(&p), Some(&c)) = (handles.get(j.parent), handles.get(j.child)) else { continue };
            let mask = match j.kind {
                RagJointKind::Ball { .. } => JointAxesMask::LOCKED_SPHERICAL_AXES,
                RagJointKind::Hinge { .. } => JointAxesMask::LOCKED_REVOLUTE_AXES,
            };
            let mut g = GenericJointBuilder::new(mask)
                .local_frame1(iso(j.anchor_parent, j.frame_parent))
                .local_frame2(iso(j.anchor_child, j.frame_child))
                .contacts_enabled(false);
            match j.kind {
                RagJointKind::Ball { limits } => {
                    g = g.limits(JointAxis::AngX, limits[0]).limits(JointAxis::AngY, limits[1]).limits(JointAxis::AngZ, limits[2]);
                }
                RagJointKind::Hinge { limits } => {
                    g = g.limits(JointAxis::AngX, limits);
                }
            }
            self.impulse_joints.insert(p, c, g.build(), true);
        }
        let id = self.rag.next;
        self.rag.next = self.rag.next.wrapping_add(1);
        self.rag.sets.insert(id, handles);
        self.dirty = true;
        Some(RagdollId(id))
    }

    /// rag23: refresh the query structures (after static / obstacle inserts) without
    /// touching the ragdolls: their poses and velocities are put back after the tiny step.
    pub(crate) fn sync_keep_ragdolls(&mut self) {
        let saved: Vec<(RigidBodyHandle, Isometry<Real>, Vector<Real>, Vector<Real>)> = self
            .rag
            .sets
            .values()
            .flatten()
            .filter_map(|h| self.bodies.get(*h).map(|b| (*h, *b.position(), *b.linvel(), *b.angvel())))
            .collect();
        self.step(1e-4);
        for (h, p, lv, av) in saved {
            if let Some(b) = self.bodies.get_mut(h) {
                b.set_position(p, false);
                b.set_linvel(lv, false);
                b.set_angvel(av, false);
            }
        }
    }

    /// Remove a ragdoll (bodies, colliders, joints).
    pub fn remove_ragdoll(&mut self, id: RagdollId) {
        if let Some(hs) = self.rag.sets.remove(&id.0) {
            for h in hs {
                self.bodies.remove(h, &mut self.islands, &mut self.colliders, &mut self.impulse_joints, &mut self.multibody_joints, true);
                self.removed113 += 1; // bvh113
            }
            self.dirty = true;
        }
    }

    pub fn ragdoll_count(&self) -> usize {
        self.rag.sets.len()
    }

    /// World pose of each body (same order as spawned).
    pub fn ragdoll_poses(&self, id: RagdollId) -> Option<Vec<(Vec3, Quat)>> {
        let hs = self.rag.sets.get(&id.0)?;
        Some(
            hs.iter()
                .map(|h| {
                    self.bodies.get(*h).map_or((Vec3::ZERO, Quat::IDENTITY), |b| {
                        let p = b.position();
                        let q = p.rotation;
                        (Vec3::new(p.translation.x, p.translation.y, p.translation.z), Quat::from_xyzw(q.i, q.j, q.k, q.w))
                    })
                })
                .collect(),
        )
    }

    /// (fastest body speed m/s, fastest spin rad/s, all bodies asleep).
    pub fn ragdoll_motion(&self, id: RagdollId) -> Option<(f32, f32, bool)> {
        let hs = self.rag.sets.get(&id.0)?;
        let mut lv = 0.0f32;
        let mut av = 0.0f32;
        let mut sleeping = true;
        for h in hs {
            if let Some(b) = self.bodies.get(*h) {
                lv = lv.max(b.linvel().norm());
                av = av.max(b.angvel().norm());
                sleeping &= b.is_sleeping();
            }
        }
        Some((lv, av, sleeping))
    }

    /// phys142 RAGEDGE142 (#223): move a whole ragdoll by `d` (a body found below the ground is lifted back on it);
    /// `stop_down` also clears the downward speed of every body.
    pub fn ragdoll_shift142(&mut self, id: RagdollId, d: Vec3, stop_down: bool) {
        let Some(hs) = self.rag.sets.get(&id.0).cloned() else { return };
        if !d.is_finite() { return; }
        for h in hs {
            if let Some(b) = self.bodies.get_mut(h) {
                let mut p = *b.position();
                p.translation.vector += vector![d.x, d.y, d.z];
                b.set_position(p, true);
                if stop_down {
                    let mut v = *b.linvel();
                    if v.y < 0.0 { v.y = 0.0; }
                    b.set_linvel(v, true);
                }
            }
        }
        self.dirty = true;
    }

    /// life150 FLOOR150 (#223): lift ONE body of a ragdoll by `dy` (a limb pressed through the ground), downward speed cleared.
    pub fn ragdoll_body_lift150(&mut self, id: RagdollId, body: usize, dy: f32) {
        let Some(h) = self.rag.sets.get(&id.0).and_then(|hs| hs.get(body).copied()) else { return };
        if !dy.is_finite() { return; }
        if let Some(b) = self.bodies.get_mut(h) {
            let mut p = *b.position();
            p.translation.vector.y += dy;
            b.set_position(p, true);
            let mut v = *b.linvel();
            if v.y < 0.0 { v.y = 0.0; }
            b.set_linvel(v, true);
        }
    }

    /// corpse188: move ONE body of a ragdoll by `d`; its speed into the wall (against the unit normal `n`) is cleared.
    pub fn ragdoll_body_shift188(&mut self, id: RagdollId, body: usize, d: Vec3, n: Vec3) {
        let Some(h) = self.rag.sets.get(&id.0).and_then(|hs| hs.get(body).copied()) else { return };
        if !(d.is_finite() && n.is_finite()) { return; }
        if let Some(b) = self.bodies.get_mut(h) {
            let mut p = *b.position();
            p.translation.vector += vector![d.x, d.y, d.z];
            b.set_position(p, true);
            let v = *b.linvel();
            let into = v.x * n.x + v.y * n.y + v.z * n.z;
            if into < 0.0 { b.set_linvel(v - vector![n.x, n.y, n.z] * into, true); }
        }
    }

    /// act145 (#254): add `dv` (m/s) to every body of a ragdoll (a car hits a limp body).
    pub fn ragdoll_add_vel145(&mut self, id: RagdollId, dv: Vec3) {
        let Some(hs) = self.rag.sets.get(&id.0).cloned() else { return };
        if !dv.is_finite() { return; }
        for h in hs {
            if let Some(b) = self.bodies.get_mut(h) {
                let v = *b.linvel() + vector![dv.x, dv.y, dv.z];
                b.set_linvel(v, true);
            }
        }
    }

    /// act145 (#254): velocity of body 0 (pelvis) of a ragdoll.
    pub fn ragdoll_vel145(&self, id: RagdollId) -> Option<Vec3> {
        let h = *self.rag.sets.get(&id.0)?.first()?;
        let v = self.bodies.get(h)?.linvel();
        Some(Vec3::new(v.x, v.y, v.z))
    }

    /// Push one body of a ragdoll (impulse in kg*m/s at a world point).
    pub fn ragdoll_impulse(&mut self, id: RagdollId, body: usize, impulse: Vec3, at: Vec3) {
        let Some(h) = self.rag.sets.get(&id.0).and_then(|hs| hs.get(body).copied()) else { return };
        if !impulse.is_finite() || !at.is_finite() {
            return;
        }
        if let Some(b) = self.bodies.get_mut(h) {
            b.apply_impulse_at_point(na(impulse), point![at.x, at.y, at.z], true);
        }
    }

    /// Advance the ragdolls by `dt` in fixed [`RAG_STEP`] steps (at most 4 per call).
    /// Returns the number of steps taken. Does nothing (and costs nothing) without ragdolls.
    pub fn step_ragdolls(&mut self, dt: f32) -> usize {
        if self.rag.sets.is_empty() {
            self.rag.acc = 0.0;
            return 0;
        }
        let t0 = std::time::Instant::now();
        self.rag.worst_sub_ms = 0.0;
        self.rag.acc = (self.rag.acc + dt.clamp(0.0, 0.1)).min(RAG_STEP * RAG_MAX_STEPS as f32);
        let mut n = 0;
        while self.rag.acc >= RAG_STEP && n < RAG_MAX_STEPS {
            self.rag.acc -= RAG_STEP;
            for _ in 0..RAG_SUBSTEPS {
                let ts = std::time::Instant::now();
                self.step(RAG_STEP / RAG_SUBSTEPS as f32);
                self.clamp_ragdoll_velocities();
                self.rag.worst_sub_ms = self.rag.worst_sub_ms.max(ts.elapsed().as_secs_f32() * 1000.0);
            }
            n += 1;
        }
        self.rag.last_ms = t0.elapsed().as_secs_f32() * 1000.0;
        n
    }

    /// rag92: kinematic (velocity based) car body `id` in this (ragdoll) world: car-local boxes (centre, half extents),
    /// placed at `pos`/`rot` now and moving with `vel`/`angvel` during the next steps, so ragdolls hit by the car land on /
    /// roll over its hood. Created on first use.
    pub fn rag_car92(&mut self, id: u32, boxes: &[(Vec3, Vec3)], pos: Vec3, rot: Quat, vel: Vec3, angvel: Vec3) {
        if !(pos.is_finite() && rot.is_finite() && vel.is_finite() && angvel.is_finite()) {
            return;
        }
        let h = match self.rag.cars92.get(&id) {
            Some(h) if self.bodies.get(*h).is_some() => *h,
            _ => {
                let rb = RigidBodyBuilder::kinematic_velocity_based().pose(iso(pos, rot.normalize())).build();
                let h = self.bodies.insert(rb);
                for &(c, e) in boxes {
                    let col = ColliderBuilder::cuboid(e.x.max(0.05), e.y.max(0.05), e.z.max(0.05)).translation(vector![c.x, c.y, c.z]).restitution(0.05);
                    let fr150 = f32::from_bits(RAG_CAR_FRICTION150.load(std::sync::atomic::Ordering::Relaxed)); // life150 RAGFRIC150
                    let col = if fr150 > 0.0 { col.friction(fr150).friction_combine_rule(CoefficientCombineRule::Min) } else { col.friction(0.6) }.build();
                    self.colliders.insert_with_parent(col, h, &mut self.bodies);
                }
                self.rag.cars92.insert(id, h);
                self.dirty = true;
                h
            }
        };
        if let Some(b) = self.bodies.get_mut(h) {
            b.set_position(iso(pos, rot.normalize()), true);
            b.set_linvel(na(vel), true);
            b.set_angvel(na(angvel), true);
        }
    }

    /// rag92: remove kinematic car body `id` (see [`Self::rag_car92`]).
    pub fn rag_car_remove92(&mut self, id: u32) {
        if let Some(h) = self.rag.cars92.remove(&id) {
            self.bodies.remove(h, &mut self.islands, &mut self.colliders, &mut self.impulse_joints, &mut self.multibody_joints, true);
            self.dirty = true;
        }
    }

    /// rag92: linear velocity clamp of this world's ragdoll bodies (m/s; <= 0 = default RAG_MAX_LIN).
    pub fn set_rag_max_lin92(&mut self, v: f32) {
        self.rag.max_lin92 = v;
    }

    /// rag24: (ms of the last [`Self::step_ragdolls`], slowest substep ms).
    pub fn ragdoll_step_ms(&self) -> (f32, f32) {
        (self.rag.last_ms, self.rag.worst_sub_ms)
    }

    /// rag24: clamp every ragdoll body to [`RAG_MAX_LIN`] / [`RAG_MAX_ANG`]; non-finite -> 0.
    fn clamp_ragdoll_velocities(&mut self) {
        for hs in self.rag.sets.values() {
            for h in hs {
                let Some(b) = self.bodies.get_mut(*h) else { continue };
                let lv = *b.linvel();
                let av = *b.angvel();
                let l = lv.norm();
                let a = av.norm();
                if !l.is_finite() || !a.is_finite() {
                    b.set_linvel(Vector::zeros(), true);
                    b.set_angvel(Vector::zeros(), true);
                    continue;
                }
                let ml = if self.rag.max_lin92 > 0.0 { self.rag.max_lin92 } else { RAG_MAX_LIN }; // rag92
                if l > ml {
                    b.set_linvel(lv * (ml / l), true);
                }
                if a > RAG_MAX_ANG {
                    b.set_angvel(av * (RAG_MAX_ANG / a), true);
                }
            }
        }
    }

    /// rag24: a small static collision patch around `center` sampled from THIS (city) world,
    /// for a separate ragdoll world: ground = a height grid of down rays (`half` m each way,
    /// `cell` m spacing, rays from `top` down), walls = upright boxes where horizontal rays at
    /// knee / chest height hit a steep surface within `half`. Static city only (no cars /
    /// props / traffic boxes). Returns (vertices, triangles) or None if no ground was found.
    pub fn ragdoll_patch(&self, center: Vec3, top: f32, half: f32, cell: f32) -> Option<(Vec<[f32; 3]>, Vec<[u32; 3]>)> {
        let n = ((2.0 * half / cell).round() as i32).clamp(2, 40);
        let side = n + 1;
        let mut verts: Vec<[f32; 3]> = Vec::new();
        let mut idx: Vec<Option<u32>> = Vec::with_capacity((side * side) as usize);
        let mut ground_y = Vec::new();
        for iz in 0..side {
            for ix in 0..side {
                let x = center.x - half + ix as f32 * cell;
                let z = center.z - half + iz as f32 * cell;
                let o = Vec3::new(x, top, z);
                match self.raycast_static(o, Vec3::NEG_Y, 6.0) {
                    Some(h) if h.normal.y > 0.3 => {
                        idx.push(Some(verts.len() as u32));
                        verts.push([x, h.point.y, z]);
                        ground_y.push(h.point.y);
                    }
                    _ => idx.push(None),
                }
            }
        }
        if ground_y.is_empty() {
            return None;
        }
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let at = |ix: i32, iz: i32| idx[(iz * side + ix) as usize];
        for iz in 0..n {
            for ix in 0..n {
                let (a, b, c, d) = (at(ix, iz), at(ix + 1, iz), at(ix + 1, iz + 1), at(ix, iz + 1));
                // Up-facing winding (+Y normal): a(x,z) -> d(x,z+1) -> c(x+1,z+1).
                if let (Some(a), Some(c), Some(d)) = (a, c, d) {
                    tris.push([a, d, c]);
                }
                if let (Some(a), Some(b), Some(c)) = (a, b, c) {
                    tris.push([a, c, b]);
                }
            }
        }
        ground_y.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let gy = ground_y[ground_y.len() / 2];
        // Walls (rag24 13:25Z): 32 directions x 3 heights, the nearest steep hit per direction;
        // the box top follows the real wall top (a down ray just behind the face) so low brick
        // walls stay low (bodies drape over them) and the box width covers the gap to the
        // neighbouring direction (2407/2408: a flung body slipped between 0.9 m boxes).
        const DIRS: usize = 32;
        for k in 0..DIRS {
            let a = k as f32 / DIRS as f32 * std::f32::consts::TAU;
            let dir = Vec3::new(a.cos(), 0.0, a.sin());
            let mut best: Option<crate::RayHit> = None; // npc24: build fix (RayHit not in scope)
            for hgt in [0.25f32, 0.7, 1.3] {
                let o = Vec3::new(center.x, gy + hgt, center.z);
                let Some(h) = self.raycast_static(o, dir, half) else { continue };
                if h.normal.y.abs() > 0.5 {
                    continue;
                }
                if best.is_none_or(|b| h.distance < b.distance) {
                    best = Some(h);
                }
            }
            let Some(h) = best else { continue };
            let nrm = Vec3::new(h.normal.x, 0.0, h.normal.z).normalize_or(-dir);
            let width = (h.distance * std::f32::consts::TAU / DIRS as f32 * 0.75).max(0.6);
            let t = Vec3::Y.cross(nrm).normalize_or(Vec3::X) * width;
            let inn = -nrm * 0.3;
            let p = h.point;
            let probe = Vec3::new(p.x, gy + 2.6, p.z) + -nrm * 0.15;
            let top = match self.raycast_static(probe, Vec3::NEG_Y, 3.2) {
                Some(d) if d.distance > 0.02 && d.point.y > gy + 0.1 => d.point.y.min(gy + 2.4),
                _ => gy + 2.4,
            };
            let (y0, y1) = (gy - 0.3, top);
            let base = verts.len() as u32;
            for (dx, dz) in [(-1.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (-1.0, 1.0)] {
                let q = p + t * dx + inn * dz;
                verts.push([q.x, y0, q.z]);
                verts.push([q.x, y1, q.z]);
            }
            // 4 side quads + top (closed enough for contacts; trimesh is two-sided).
            let v = |i: u32| base + i;
            for (i, j) in [(0u32, 1u32), (1, 2), (2, 3), (3, 0)] {
                let (a0, a1, b0, b1) = (v(i * 2), v(i * 2 + 1), v(j * 2), v(j * 2 + 1));
                tris.push([a0, b0, b1]);
                tris.push([a0, b1, a1]);
            }
            tris.push([v(1), v(3), v(5)]);
            tris.push([v(1), v(5), v(7)]);
        }
        if tris.is_empty() {
            return None;
        }
        Some((verts, tris))
    }
}

/// phys130 RAGCOL130 (#166 #155): ragdoll collision patch from the REAL static triangles (city trimesh + soft props) and the
/// prop obstacle boxes (ids >= `prop_id_min`: knockable crates / barrels / fence panels) inside the box `center` +- (`half`,
/// `y0..y1`), world space. The old patch (ground grid of down rays + 32 wall boxes cast from a centre shifted ahead of the body)
/// missed walls between the pelvis and that centre, thin rails / fences and every crate (soft + obstacle colliders were skipped).
/// Vertices are welded (1 mm) so the trimesh has shared edges. At most `max_tris` triangles (nearest colliders first). None = empty.
impl PhysicsWorld {
    /// phys131 PROPBOX131: the prop obstacle boxes (id >= `prop_id_min`) overlapping the patch box: (centre, rotation, half extents).
    pub fn ragdoll_prop_boxes131(&self, center: Vec3, half: f32, y0: f32, y1: f32, prop_id_min: u32) -> Vec<(Vec3, Quat, Vec3)> {
        let mut out = Vec::new();
        for (&h, &id) in self.obstacle_of.iter() {
            if id < prop_id_min { continue; }
            let Some(c) = self.colliders.get(h) else { continue };
            let Some(cu) = c.shape().as_cuboid() else { continue };
            let ab = c.compute_aabb();
            if ab.maxs.x < center.x - half || ab.mins.x > center.x + half || ab.maxs.z < center.z - half || ab.mins.z > center.z + half || ab.maxs.y < y0 || ab.mins.y > y1 { continue; }
            let p = c.position();
            let q = p.rotation;
            out.push((Vec3::new(p.translation.x, p.translation.y, p.translation.z), Quat::from_xyzw(q.i, q.j, q.k, q.w), Vec3::new(cu.half_extents.x, cu.half_extents.y, cu.half_extents.z)));
        }
        out
    }

    pub fn ragdoll_patch130(&self, center: Vec3, half: f32, y0: f32, y1: f32, prop_id_min: u32, max_tris: usize) -> Option<(Vec<[f32; 3]>, Vec<[u32; 3]>)> {
        use rapier3d::parry::bounding_volume::Aabb;
        let lo = Vec3::new(center.x - half, y0, center.z - half);
        let hi = Vec3::new(center.x + half, y1, center.z + half);
        let world_box = Aabb::new(point![lo.x, lo.y, lo.z], point![hi.x, hi.y, hi.z]);
        let overlaps = |a: &Aabb, b: &Aabb| (0..3).all(|i| a.mins[i] <= b.maxs[i] && a.maxs[i] >= b.mins[i]);
        let mut hs: Vec<(f32, ColliderHandle)> = Vec::new();
        for &h in self.statics.values() {
            let Some(c) = self.colliders.get(h) else { continue };
            let ab = c.compute_aabb();
            if overlaps(&ab, &world_box) { hs.push((0.0, h)); }
        }
        for (&h, &id) in self.obstacle_of.iter() {
            if id < prop_id_min { continue; }
            let Some(c) = self.colliders.get(h) else { continue };
            let ab = c.compute_aabb();
            if overlaps(&ab, &world_box) {
                let m = ab.center();
                hs.push(((m.x - center.x).powi(2) + (m.z - center.z).powi(2), h));
            }
        }
        hs.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut verts: Vec<[f32; 3]> = Vec::new();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        let mut weld: std::collections::HashMap<(i32, i32, i32), u32> = std::collections::HashMap::new();
        let mut put = |p: Point<Real>, verts: &mut Vec<[f32; 3]>| -> u32 {
            let k = ((p.x * 1000.0).round() as i32, (p.y * 1000.0).round() as i32, (p.z * 1000.0).round() as i32);
            *weld.entry(k).or_insert_with(|| { verts.push([p.x, p.y, p.z]); verts.len() as u32 - 1 })
        };
        for (_, h) in hs {
            if tris.len() >= max_tris { break; }
            let Some(c) = self.colliders.get(h) else { continue };
            let pos = *c.position();
            if let Some(tm) = c.shape().as_trimesh() {
                let local = world_box.transform_by(&pos.inverse());
                for i in tm.bvh().intersect_aabb(&local) {
                    if tris.len() >= max_tris { break; }
                    let t = tm.triangle(i);
                    let (a, b, cc) = (pos * t.a, pos * t.b, pos * t.c);
                    let tmin = (0..3).map(|k| a[k].min(b[k]).min(cc[k])).collect::<Vec<f32>>();
                    let tmax = (0..3).map(|k| a[k].max(b[k]).max(cc[k])).collect::<Vec<f32>>();
                    if !(0..3).all(|k| tmin[k] <= world_box.maxs[k] && tmax[k] >= world_box.mins[k]) { continue; }
                    let ia = put(a, &mut verts);
                    let ib = put(b, &mut verts);
                    let ic = put(cc, &mut verts);
                    if ia != ib && ib != ic && ia != ic { tris.push([ia, ib, ic]); }
                }
            } else if let Some(cu) = c.shape().as_cuboid() {
                if PATCH_SKIP_BOX131.load(std::sync::atomic::Ordering::Relaxed) { continue; } /* phys131 PROPBOX131: added as solid boxes instead (ragdoll_prop_boxes131) */
                let e = cu.half_extents;
                let mut idx = [0u32; 8];
                for (k, slot) in idx.iter_mut().enumerate() {
                    let l = point![if k & 1 != 0 { e.x } else { -e.x }, if k & 2 != 0 { e.y } else { -e.y }, if k & 4 != 0 { e.z } else { -e.z }];
                    *slot = put(pos * l, &mut verts);
                }
                for f in [[0u32, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]] {
                    tris.push([idx[f[0] as usize], idx[f[1] as usize], idx[f[2] as usize]]);
                    tris.push([idx[f[0] as usize], idx[f[2] as usize], idx[f[3] as usize]]);
                }
            }
        }
        if tris.is_empty() { return None; }
        Some((verts, tris))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ground() -> PhysicsWorld {
        let mut w = PhysicsWorld::new();
        let v = [[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]];
        w.add_static_mesh("g", &v, &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.sync();
        w
    }

    fn cap(len: f32, r: f32) -> Vec<(Vec3, Vec3, f32)> {
        vec![(Vec3::ZERO, Vec3::new(0.0, -len, 0.0), r)]
    }

    /// A two-link "leg" hanging from a body: falls, lands on the ground, the hinge stays in range.
    #[test]
    fn falls_lands_and_hinge_holds() {
        let mut w = ground();
        let bodies = vec![
            RagBody { position: Vec3::new(0.0, 1.0, 0.0), rotation: Quat::IDENTITY, mass: 9.0, capsules: cap(0.45, 0.07), linvel: Vec3::new(0.0, 0.0, -2.0), angvel: Vec3::ZERO },
            RagBody { position: Vec3::new(0.0, 0.55, 0.0), rotation: Quat::IDENTITY, mass: 5.0, capsules: cap(0.45, 0.06), linvel: Vec3::ZERO, angvel: Vec3::ZERO },
        ];
        let joints = vec![RagJoint {
            parent: 0,
            child: 1,
            anchor_parent: Vec3::new(0.0, -0.45, 0.0),
            anchor_child: Vec3::ZERO,
            frame_parent: Quat::IDENTITY,
            frame_child: Quat::IDENTITY,
            kind: RagJointKind::Hinge { limits: [0.0, 2.4] },
        }];
        let id = w.spawn_ragdoll(&bodies, &joints).unwrap();
        for _ in 0..240 {
            w.step_ragdolls(1.0 / 60.0);
        }
        let p = w.ragdoll_poses(id).unwrap();
        assert!(p.iter().all(|(t, _)| t.y > -0.05 && t.y < 0.5), "on the ground: {p:?}");
        // Queries ignore ragdolls: a ray down hits the ground, not the body.
        let hit = w.raycast(Vec3::new(p[0].0.x, 3.0, p[0].0.z), Vec3::NEG_Y, 10.0).unwrap();
        assert!(hit.point.y.abs() < 0.01, "ray hit the ragdoll: {hit:?}");
        // Hinge angle about X (child relative to parent) inside [0, 2.4] (+ solver slack).
        let rel = p[0].1.inverse() * p[1].1;
        let (axis, ang) = rel.to_axis_angle();
        let signed = if axis.x < 0.0 { -ang } else { ang };
        eprintln!("rag23 hinge rel angle {signed:.3} axis {axis:?}");
        assert!(signed > -0.15 && signed < 2.55, "hinge angle {signed}");
        w.remove_ragdoll(id);
        assert_eq!(w.ragdoll_count(), 0);
    }

    /// Sign check: a child started at -1.0 rad (outside [0, 2.4]) is pushed back into range.
    #[test]
    fn hinge_limit_sign() {
        let mut w = PhysicsWorld::new();
        w.gravity = Vec3::ZERO;
        let q = Quat::from_rotation_x(-1.0);
        let bodies = vec![
            RagBody { position: Vec3::ZERO, rotation: Quat::IDENTITY, mass: 1000.0, capsules: cap(0.4, 0.05), linvel: Vec3::ZERO, angvel: Vec3::ZERO },
            RagBody { position: Vec3::new(0.0, -0.4, 0.0), rotation: q, mass: 1.0, capsules: cap(0.4, 0.05), linvel: Vec3::ZERO, angvel: Vec3::ZERO },
        ];
        let joints = vec![RagJoint {
            parent: 0,
            child: 1,
            anchor_parent: Vec3::new(0.0, -0.4, 0.0),
            anchor_child: Vec3::ZERO,
            frame_parent: Quat::IDENTITY,
            frame_child: Quat::IDENTITY,
            kind: RagJointKind::Hinge { limits: [0.0, 2.4] },
        }];
        let id = w.spawn_ragdoll(&bodies, &joints).unwrap();
        for _ in 0..120 {
            w.step_ragdolls(1.0 / 60.0);
        }
        let p = w.ragdoll_poses(id).unwrap();
        let rel = p[0].1.inverse() * p[1].1;
        let (axis, ang) = rel.to_axis_angle();
        let signed = if axis.x < 0.0 { -ang } else { ang };
        eprintln!("rag23 hinge sign test: started -1.0 -> {signed:.3}");
        assert!(signed > -0.2, "limit did not push -1.0 into [0, 2.4]: {signed}");
    }
}
