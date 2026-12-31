// SPDX-License-Identifier: Apache-2.0
//! Small, allocation-free helpers for the Rapier adapter in `player.rs`.

use glam::Vec3;
use crate::player_move::{CapsuleHit, ClimbBand, GroundHit, Ledge, Tuning, WaterInfo};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapsuleCastRequest { pub start: Vec3, pub end: Vec3, pub radius: f32, pub height: f32 }
impl CapsuleCastRequest {
    pub fn new(start: Vec3, end: Vec3, radius: f32, height: f32) -> Self { Self { start, end, radius: radius.max(0.01), height: height.max(radius * 2.0) } }
    pub fn direction(self) -> Vec3 { self.end - self.start }
    pub fn distance(self) -> f32 { self.direction().length() }
    pub fn finite(self) -> Option<Self> { if self.start.is_finite() && self.end.is_finite() && self.radius.is_finite() && self.height.is_finite() { Some(self) } else { None } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LedgeSample { pub wall: CapsuleHit, pub top: GroundHit, pub landing: GroundHit, pub clear: bool }

pub fn classify_band(height: f32, tuning: &Tuning) -> Option<ClimbBand> {
    if !height.is_finite() || height < tuning.climb_min { return None; }
    if height <= tuning.climb_low_max { Some(ClimbBand::Low) }
    else if height <= tuning.climb_med_max { Some(ClimbBand::Medium) }
    else if height <= tuning.climb_high_max { Some(ClimbBand::High) }
    else { None }
}

pub fn make_ledge(feet: Vec3, forward: Vec3, sample: LedgeSample, tuning: &Tuning) -> Option<Ledge> {
    if !sample.clear { return None; }
    let f = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
    let n = Vec3::new(sample.wall.normal.x, 0.0, sample.wall.normal.z).normalize_or_zero();
    if f.length_squared() < 0.9 || n.length_squared() < 0.9 || f.dot(-n) < 0.35 { return None; }
    let height = sample.top.point.y - feet.y;
    let band = classify_band(height, tuning)?;
    let landing = sample.landing.point + Vec3::Y * 0.03 + f * 0.05;
    if !landing.is_finite() || (landing - feet).length() > tuning.climb_forward + tuning.climb_high_max + 1.0 { return None; }
    Some(Ledge { lower: feet, upper: sample.top.point, normal: n, band, landing, fence: None })
}

pub fn wall_cast_request(feet: Vec3, forward: Vec3, tuning: &Tuning) -> CapsuleCastRequest {
    let f = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
    let start = feet + Vec3::Y * (tuning.crouching_height * 0.45);
    CapsuleCastRequest::new(start, start + f * tuning.climb_forward, tuning.climb_probe_radius, tuning.standing_height * 0.65)
}

pub fn top_cast_request(wall: CapsuleHit, feet: Vec3, tuning: &Tuning) -> CapsuleCastRequest {
    let top = wall.point + Vec3::Y * tuning.climb_high_max;
    CapsuleCastRequest::new(top, top - Vec3::Y * (tuning.climb_high_max + 0.25), tuning.climb_probe_radius, tuning.crouching_height)
        .with_origin_guard(feet, tuning.climb_high_max)
}

pub fn landing_cast_request(top: GroundHit, forward: Vec3, tuning: &Tuning) -> CapsuleCastRequest {
    let f = Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
    let start = top.point + Vec3::Y * 0.06;
    CapsuleCastRequest::new(start, start + f * (tuning.capsule_radius * 0.75), tuning.capsule_radius, tuning.standing_height)
}

impl CapsuleCastRequest {
    fn with_origin_guard(self, feet: Vec3, max_height: f32) -> Self {
        if (self.start - feet).length() > max_height + 2.0 { Self { start: feet + Vec3::Y * max_height, ..self } } else { self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WaterMode { Dry, Entering, Treading, Swimming, Exiting }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterTransition { pub from: WaterMode, pub to: WaterMode, pub snap_y: Option<f32> }

pub fn water_transition(previous: WaterMode, info: Option<WaterInfo>, position: Vec3, movement: Vec3, tuning: &Tuning) -> WaterTransition {
    let depth = info.map_or(0.0, |w| w.surface_y - position.y);
    let inside = info.is_some_and(|w| depth > -0.1 && depth < tuning.water_enter_depth + 1.35);
    let moving = movement.length_squared() > 0.02;
    let to = match (previous, inside, moving) {
        (WaterMode::Dry, true, _) => WaterMode::Entering,
        (WaterMode::Entering, true, true) | (WaterMode::Swimming, true, true) => WaterMode::Swimming,
        (WaterMode::Entering, true, false) | (WaterMode::Treading, true, false) | (WaterMode::Swimming, true, false) => WaterMode::Treading,
        (WaterMode::Exiting, true, true) => WaterMode::Swimming,
        (_, false, _) if previous != WaterMode::Dry => WaterMode::Exiting,
        _ => WaterMode::Dry,
    };
    let snap_y = if matches!(to, WaterMode::Entering | WaterMode::Treading) { info.map(|w| w.surface_y - tuning.water_surface_snap) } else { None };
    WaterTransition { from: previous, to, snap_y }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlopeResult { pub normal: Vec3, pub walkable: bool, pub angle: f32 }
pub fn slope(normal: Vec3, max_angle: f32) -> SlopeResult {
    let n = normal.normalize_or_zero();
    let angle = n.y.clamp(-1.0, 1.0).acos();
    SlopeResult { normal: n, walkable: n.length_squared() > 0.9 && angle <= max_angle, angle }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlideResult { pub position: Vec3, pub velocity: Vec3, pub hit: bool }
pub fn slide(position: Vec3, velocity: Vec3, dt: f32, hit: Option<CapsuleHit>) -> SlideResult {
    let proposed = position + velocity * dt.max(0.0);
    let Some(h) = hit else { return SlideResult { position: proposed, velocity, hit: false } };
    let n = h.normal.normalize_or_zero();
    let mut out_v = velocity - n * velocity.dot(n).min(0.0);
    if !out_v.is_finite() { out_v = Vec3::ZERO; }
    SlideResult { position: proposed - n * h.distance.max(0.0), velocity: out_v, hit: true }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TraversalPath { pub start: Vec3, pub control: Vec3, pub finish: Vec3, pub duration: f32 }
impl TraversalPath {
    pub fn for_ledge(ledge: Ledge) -> Self {
        let d = (ledge.landing - ledge.lower).length();
        Self { start: ledge.lower, control: ledge.upper + Vec3::Y * (0.08 + d * 0.06), finish: ledge.landing, duration: match ledge.band { ClimbBand::Low => 0.52, ClimbBand::Medium => 0.72, ClimbBand::High => 0.92 } }
    }
    pub fn sample(self, time: f32) -> Vec3 {
        let t = (time / self.duration.max(0.001)).clamp(0.0, 1.0);
        let a = self.start.lerp(self.control, t);
        let b = self.control.lerp(self.finish, t);
        a.lerp(b, t)
    }
    pub fn finished(self, time: f32) -> bool { time >= self.duration }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearance { pub capsule: CapsuleCastRequest, pub allowed: bool }
pub fn clearance(feet: Vec3, forward: Vec3, tuning: &Tuning) -> Clearance {
    let req = CapsuleCastRequest::new(feet + Vec3::Y * 0.03, feet + Vec3::Y * 0.03 + forward.normalize_or_zero() * 0.20, tuning.capsule_radius, tuning.standing_height);
    Clearance { capsule: req, allowed: req.distance() >= 0.19 }
}

pub fn valid_ground(hit: Option<GroundHit>) -> Option<GroundHit> {
    hit.filter(|x| x.point.is_finite() && x.normal.is_finite() && x.normal.y > 0.05)
}

pub fn valid_capsule(hit: Option<CapsuleHit>) -> Option<CapsuleHit> {
    hit.filter(|x| x.point.is_finite() && x.normal.is_finite() && x.distance.is_finite() && x.distance >= 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn bands_are_ordered() { let t=Tuning::default(); assert_eq!(classify_band(0.3,&t),Some(ClimbBand::Low)); assert_eq!(classify_band(0.9,&t),Some(ClimbBand::Medium)); assert_eq!(classify_band(1.4,&t),Some(ClimbBand::High)); assert_eq!(classify_band(2.0,&t),None); }
    #[test] fn invalid_hits_are_dropped() { assert!(valid_ground(Some(GroundHit{point:Vec3::splat(f32::NAN),normal:Vec3::Y})).is_none()); assert!(valid_capsule(Some(CapsuleHit{point:Vec3::ZERO,normal:Vec3::Y,distance:-1.0})).is_none()); }
    #[test] fn path_reaches_finish() { let l=Ledge{lower:Vec3::ZERO,upper:Vec3::Y,normal:Vec3::Z,band:ClimbBand::Medium,landing:Vec3::new(0.,1.,1.),fence:None}; let p=TraversalPath::for_ledge(l); assert!((p.sample(p.duration)-p.finish).length()<0.001); }
    #[test] fn water_enters_and_exits() { let t=Tuning::default(); let w=WaterInfo{surface_y:2.,bottom_y:None}; assert_eq!(water_transition(WaterMode::Dry,Some(w),Vec3::Y,Vec3::ZERO,&t).to,WaterMode::Entering); assert_eq!(water_transition(WaterMode::Treading,None,Vec3::ZERO,Vec3::ZERO,&t).to,WaterMode::Exiting); }
}
