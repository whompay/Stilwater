// SPDX-License-Identifier: Apache-2.0
//! corpse188: the dead stay down and out of the walls. STILWATER_CORPSE188 (default ON, =0 old).
//!
//! 1. A mission / police actor killed while he was falling, lying or getting up (gun whip, car knock, throw, human shield)
//!    had no current pose on record: the ragdoll began from his last STANDING pose, or (pose cleared by the knock ragdoll)
//!    the death clip ran from its first, standing frame = 'he stood back up'. Now every living pose is recorded
//!    ([`note`]), and without a free ragdoll slot a lying body keeps the pose it lies in.
//! 2. A ragdoll limb whose bone crossed a thin wall stayed on the far side (contacts are two-sided: they hold it there), so
//!    the body hung by its head. Now every bone is tested against the static city after each step and brought back.
use crate::mission::gunai123::Rag123;
use glam::{Mat4, Quat, Vec3};
use std::sync::OnceLock;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CORPSE188").map_or(true, |v| v.trim() != "0"))
}

/// Actor / rider ragdolls at once (was 3: the 4th man killed within seconds got the death clip, which ignores walls).
pub(crate) fn slots() -> usize { if on() { 8 } else { 3 } }

/// Record the pose shown by a living actor (rig space) with its model matrix.
pub(crate) fn note(r: &mut Rag123, global: &[Mat4], yaw: f32, pos: Vec3) {
    if !on() { return; }
    r.last_global.clear();
    r.last_global.extend_from_slice(global);
    r.last_model = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), pos);
}

/// First frame after the kill (the ragdoll starts after the pose pass): still the pose he was hit in, not the death clip's
/// standing first frame.
pub(crate) fn hold(r: &mut Rag123, in_car: bool) {
    if on() && crate::mission::gunai123::deathrag123_on() && !r.tried && !in_car && !r.last_global.is_empty() {
        r.global.clone_from(&r.last_global);
        r.model = r.last_model;
    }
}

/// Forget the ragdoll state but keep the recorded pose.
pub(crate) fn reset(r: &mut Rag123) {
    let (g, m) = (std::mem::take(&mut r.last_global), r.last_model);
    *r = Rag123::default();
    if on() { r.last_global = g; r.last_model = m; }
}

/// Is this rig-space pose upright (head well above the lowest bone)?
pub(crate) fn upright(rig: &sr_anim::Rig, g: &[Mat4]) -> bool {
    let Some(h) = rig.find("Head").and_then(|i| g.get(i)) else { return false };
    let low = g.iter().map(|m| m.w_axis.y).fold(f32::INFINITY, f32::min);
    h.w_axis.y - low > 0.8
}

/// A surface at height `top` above `p` is a trailer bed, ledge or sill he lies / stands UNDER, not the ground he fell through:
/// it is well above the floor he stood on and there is ground below him. (The 'under the ground' rescue saw a standing pelvis,
/// 0.9 m up, as 'nothing below' with its 0.7 m ray and lifted the body into the trailer, legs held up every frame = a dead man
/// standing bent over with his head in the wall.)
pub(crate) fn overhang(phys: &sr_physics::PhysicsWorld, p: Vec3, top: f32, floor: f32) -> bool {
    on() && top > floor + 0.5 && phys.raycast_static(p + Vec3::Y * 0.02, Vec3::NEG_Y, 3.0).is_some()
}

/// Yaw for the death clip (falls on the back, 1.9 m behind him): the nearest heading to `yaw` with free room behind.
pub(crate) fn fall_yaw(phys: &sr_physics::PhysicsWorld, pos: Vec3, yaw: f32) -> f32 {
    let room = |y: f32| {
        let back = -Vec3::new(y.sin(), 0.0, y.cos());
        [0.4f32, 1.2].iter().map(|h| phys.raycast_static(pos + Vec3::Y * *h, back, 1.9).map_or(1.9, |x| x.distance)).fold(1.9, f32::min)
    };
    let mut best = (room(yaw), yaw);
    for k in 1..=8 {
        if best.0 >= 1.9 { break; }
        for s in [1.0f32, -1.0] {
            let y = yaw + s * k as f32 * std::f32::consts::PI / 8.0;
            let r = room(y);
            if r > best.0 + 0.01 { best = (r, y); }
        }
    }
    best.1
}

/// One simulated body for the wall test: its parent body and the two ends of its bone (body frame), with radius.
pub(crate) struct Bone { pub parent: Option<usize>, pub a: Vec3, pub b: Vec3, pub r: f32 }

/// Push of point `to` back to the side of `from` if a wall lies between them (None = free).
fn back(phys: &sr_physics::PhysicsWorld, from: Vec3, to: Vec3, r: f32) -> Option<(Vec3, Vec3)> {
    let d = to - from;
    let l = d.length();
    if l < 1e-3 || !l.is_finite() { return None; }
    let h = phys.raycast_static(from, d / l, l).filter(|h| h.normal.y.abs() < 0.5)?;
    let mut n = h.normal.with_y(0.0).normalize_or_zero();
    if n.dot(d) > 0.0 { n = -n; }
    let deep = (h.point - to).dot(n).max(0.0);
    (n != Vec3::ZERO).then_some((n * (deep + r), n))
}

/// Bring the pelvis, then every bone (parents first), back to the side of the wall the body came from. Returns bodies moved.
pub(crate) fn unwall(rw: &mut sr_physics::PhysicsWorld, phys: &sr_physics::PhysicsWorld, id: sr_physics::RagdollId, bones: &[Bone], home: &mut Vec3) -> usize {
    let Some(mut p) = rw.ragdoll_poses(id) else { return 0 };
    if p.len() != bones.len() || p.iter().any(|x| !x.0.is_finite()) { return 0; }
    let mut moved = 0;
    if let Some((d, _)) = back(phys, *home, p[0].0, bones[0].r) {
        rw.ragdoll_shift142(id, d, false);
        for x in &mut p { x.0 += d; }
        moved += 1;
    }
    *home = p[0].0;
    for i in 1..bones.len() {
        let b = &bones[i];
        let from = b.parent.map_or(p[0].0, |k| p[k].0);
        let mut off = Vec3::ZERO;
        let mut nrm = Vec3::ZERO;
        if let Some((d, n)) = back(phys, from, p[i].0, b.r) { off += d; nrm = n; }
        let c = p[i].0 + off;
        for e in [b.a, b.b] {
            if let Some((d, n)) = back(phys, c, p[i].0 + off + p[i].1 * e, b.r) { off += d; nrm = n; }
        }
        if off == Vec3::ZERO { continue; }
        let off = off.clamp_length_max(1.0);
        rw.ragdoll_body_shift188(id, i, off, nrm);
        p[i].0 += off;
        moved += 1;
    }
    moved
}

/// Bones on the wrong side of a static wall right now (test / log).
pub(crate) fn walled(rw: &sr_physics::PhysicsWorld, phys: &sr_physics::PhysicsWorld, id: sr_physics::RagdollId, bones: &[Bone]) -> usize {
    let Some(p) = rw.ragdoll_poses(id) else { return 0 };
    (1..bones.len().min(p.len())).filter(|&i| {
        let b = &bones[i];
        back(phys, b.parent.map_or(p[0].0, |k| p[k].0), p[i].0, 0.0).is_some()
            || [b.a, b.b].iter().any(|e| back(phys, p[i].0, p[i].0 + p[i].1 * *e, 0.0).is_some())
    }).count()
}
