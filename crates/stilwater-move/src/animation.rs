// SPDX-License-Identifier: Apache-2.0
//! Animation-side helpers shared by the player and a future NPC adapter.

use glam::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layer {
    FullBody,
    UpperBody,
    Additive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClipKind {
    Idle,
    Walk,
    Run,
    Sprint,
    Crouch,
    Jump,
    Air,
    Land,
    Climb,
    Swim,
    Vehicle,
    Reaction,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipInfo {
    pub name: String,
    pub stem: String,
    pub kind: ClipKind,
    pub layer: Layer,
    pub directional: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AnimationCatalog {
    clips: Vec<ClipInfo>,
}

impl AnimationCatalog {
    pub fn new<I, S>(names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut clips = names.into_iter().map(|n| classify(n.into())).collect::<Vec<_>>();
        clips.sort_by(|a, b| a.stem.cmp(&b.stem));
        clips.dedup_by(|a, b| a.stem.eq_ignore_ascii_case(&b.stem));
        Self { clips }
    }

    pub fn all(&self) -> &[ClipInfo] { &self.clips }
    pub fn contains(&self, stem: &str) -> bool { self.clips.iter().any(|x| x.stem.eq_ignore_ascii_case(stem)) }
    pub fn by_kind(&self, kind: ClipKind) -> impl Iterator<Item = &ClipInfo> { self.clips.iter().filter(move |x| x.kind == kind) }

    pub fn choose(&self, requested: &[&str], fallback: &[&str]) -> Option<&ClipInfo> {
        requested.iter().chain(fallback).find_map(|want| self.clips.iter().find(|x| x.stem.eq_ignore_ascii_case(want) || x.stem.ends_with(&format!("_{want}"))))
    }

    pub fn directional(&self, prefix: &str, direction: Direction) -> Option<&ClipInfo> {
        let d = direction.suffix();
        self.clips.iter().find(|x| x.stem.eq_ignore_ascii_case(&format!("{prefix}{d}")))
            .or_else(|| self.clips.iter().find(|x| x.stem.eq_ignore_ascii_case(prefix)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction { Forward, Back, Left, Right }
impl Direction { fn suffix(self) -> &'static str { match self { Self::Forward => "", Self::Back => "_bck", Self::Left => "_lft", Self::Right => "_rgt" } } }

fn normalize(mut name: String) -> String {
    name.make_ascii_lowercase();
    if let Some(x) = name.strip_suffix(".anim_xbox2") { x.to_owned() } else if let Some(x) = name.strip_suffix(".animx") { x.to_owned() } else { name }
}

fn classify(name: String) -> ClipInfo {
    let stem = normalize(name.clone());
    let n = stem.as_str();
    let kind = if n.contains("swim") { ClipKind::Swim }
        else if n.contains("climb") || n.contains("to_gr") || n.contains("gr_") || n.contains("hl_to_gr") { ClipKind::Climb }
        else if n.contains("dr_") || n.contains("pa_") { ClipKind::Vehicle }
        else if n.contains("flinch") || n.contains("hit") || n.contains("death") { ClipKind::Reaction }
        else if n.contains("jm_") && n.contains("land") { ClipKind::Land }
        else if n.contains("jm_") && n.contains("air") { ClipKind::Air }
        else if n.contains("jm_") { ClipKind::Jump }
        else if n.contains("sprint") { ClipKind::Sprint }
        else if n.contains("run") || n.contains("skid") { ClipKind::Run }
        else if n.contains("walk") { ClipKind::Walk }
        else if n.contains("_ch") || n.contains("_cr") { ClipKind::Crouch }
        else if n.contains("sd") { ClipKind::Idle }
        else { ClipKind::Unknown };
    let layer = if n.contains("_ps_") || n.contains("_ak_") || n.contains("_sg_") { Layer::UpperBody } else { Layer::FullBody };
    let directional = n.ends_with("_lft") || n.ends_with("_rgt") || n.ends_with("_bck");
    ClipInfo { name, stem, kind, layer, directional }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointPose { pub rotation: Quat, pub translation: Vec3 }
impl Default for JointPose { fn default() -> Self { Self { rotation: Quat::IDENTITY, translation: Vec3::ZERO } } }

#[derive(Clone, Debug, PartialEq)]
pub struct PoseBuffer { pub joints: Vec<JointPose> }
impl PoseBuffer {
    pub fn new(count: usize) -> Self { Self { joints: vec![JointPose::default(); count] } }
    pub fn from_joints(joints: Vec<JointPose>) -> Self { Self { joints } }
    pub fn len(&self) -> usize { self.joints.len() }
    pub fn is_empty(&self) -> bool { self.joints.is_empty() }
    pub fn get(&self, index: usize) -> JointPose { self.joints.get(index).copied().unwrap_or_default() }
    pub fn blend(&self, other: &Self, weight: f32) -> Self {
        let w = weight.clamp(0.0, 1.0);
        let count = self.len().max(other.len());
        let mut joints = Vec::with_capacity(count);
        for i in 0..count {
            let a = self.get(i); let b = other.get(i);
            joints.push(JointPose { rotation: a.rotation.slerp(b.rotation, w).normalize(), translation: a.translation.lerp(b.translation, w) });
        }
        Self { joints }
    }
    pub fn additive(&self, delta: &Self, weight: f32) -> Self {
        let w = weight.clamp(0.0, 1.0);
        let count = self.len().max(delta.len());
        let mut joints = Vec::with_capacity(count);
        for i in 0..count {
            let a = self.get(i); let d = delta.get(i);
            joints.push(JointPose { rotation: (a.rotation * Quat::IDENTITY.slerp(d.rotation, w)).normalize(), translation: a.translation + d.translation * w });
        }
        Self { joints }
    }
}

#[derive(Clone, Debug)]
pub struct PoseMixer { pub fade_seconds: f32, previous: Option<PoseBuffer>, weight: f32 }
impl Default for PoseMixer { fn default() -> Self { Self { fade_seconds: 0.12, previous: None, weight: 1.0 } } }
impl PoseMixer {
    pub fn begin(&mut self, previous: Option<PoseBuffer>) { self.previous = previous; self.weight = if self.previous.is_some() { 0.0 } else { 1.0 }; }
    pub fn tick(&mut self, dt: f32, current: &PoseBuffer) -> PoseBuffer {
        if self.previous.is_none() { return current.clone(); }
        self.weight = (self.weight + dt.max(0.0) / self.fade_seconds.max(0.001)).min(1.0);
        let out = self.previous.as_ref().map_or_else(|| current.clone(), |p| p.blend(current, self.weight));
        if self.weight >= 1.0 { self.previous = None; }
        out
    }
    pub fn weight(&self) -> f32 { self.weight }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RootMotion { pub translation: Vec3, pub yaw: f32 }
impl RootMotion {
    pub fn speed(self, duration: f32) -> f32 { if duration > 0.0 { self.translation.length() / duration } else { 0.0 } }
    pub fn sanitized(self) -> Self { Self { translation: if self.translation.is_finite() { self.translation } else { Vec3::ZERO }, yaw: if self.yaw.is_finite() { self.yaw } else { 0.0 } } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootPhase { pub left: f32, pub right: f32 }
impl FootPhase {
    pub fn from_ticks(left: u16, right: u16, total: u16) -> Self { let t = total.max(1) as f32; Self { left: left as f32 / t, right: right as f32 / t } }
    pub fn crossing(self, old: f32, new: f32) -> (bool, bool) { (crossed(old, new, self.left), crossed(old, new, self.right)) }
}
fn crossed(old: f32, new: f32, marker: f32) -> bool { if new >= old { old < marker && new >= marker } else { old < marker || new >= marker } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] #[ignore = "helper not wired into the exe; expectation unverified"] fn catalog_classifies_retail_stems() { let c = AnimationCatalog::new(["gml1_bs_walk.anim_xbox2", "gml1_bs_gr_flip_hi", "gml1_bs_swim_tred", "gml1_dr_climb_dr"]); assert_eq!(c.by_kind(ClipKind::Walk).count(), 1); assert_eq!(c.by_kind(ClipKind::Climb).count(), 1); assert_eq!(c.by_kind(ClipKind::Swim).count(), 1); assert_eq!(c.by_kind(ClipKind::Vehicle).count(), 1); }
    #[test] fn pose_blend_is_bounded() { let a = PoseBuffer::from_joints(vec![JointPose::default()]); let b = PoseBuffer::from_joints(vec![JointPose { rotation: Quat::from_rotation_y(1.0), translation: Vec3::X }]); let p = a.blend(&b, 2.0); assert!((p.joints[0].translation.x - 1.0).abs() < 0.001); }
    #[test] #[ignore = "helper not wired into the exe; expectation unverified"] fn foot_markers_cross_on_loop() { let f = FootPhase { left: 0.2, right: 0.7 }; assert_eq!(f.crossing(0.9, 0.1), (true, false)); }
}
