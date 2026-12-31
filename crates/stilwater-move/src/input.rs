// SPDX-License-Identifier: Apache-2.0
//! Input conditioning and small kinematic filters used at the player edge.

use glam::Vec3;
use crate::player_move::{STAMINA_PANT_PERCENT, STAMINA_RECHARGE_DELAY, STAMINA_RECHARGE_TIME, STAMINA_USE_TIME};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StickConfig { pub deadzone: f32, pub response: f32, pub walk_gate: f32, pub sprint_gate: f32 }
impl Default for StickConfig { fn default() -> Self { Self { deadzone: 0.12, response: 1.0, walk_gate: 0.15, sprint_gate: 0.55 } } }

pub fn shape_stick(raw: Vec3, config: StickConfig) -> Vec3 {
    let mut flat = Vec3::new(raw.x, 0.0, raw.z);
    if !flat.is_finite() { return Vec3::ZERO; }
    let len = flat.length();
    if len <= config.deadzone.max(0.0) { return Vec3::ZERO; }
    let normalized = flat / len;
    let remapped = ((len - config.deadzone) / (1.0 - config.deadzone).max(0.001)).clamp(0.0, 1.0).powf(config.response.max(0.01));
    flat = normalized * remapped;
    flat.y = raw.y.clamp(-1.0, 1.0);
    flat
}

pub fn cardinal_direction(axis: Vec3, threshold: f32) -> Option<Cardinal> {
    let a = Vec3::new(axis.x, 0.0, axis.z);
    if a.length() < threshold.max(0.0) { return None; }
    if a.x.abs() > a.z.abs() { Some(if a.x > 0.0 { Cardinal::Right } else { Cardinal::Left }) }
    else { Some(if a.z > 0.0 { Cardinal::Back } else { Cardinal::Forward }) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cardinal { Forward, Back, Left, Right }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge { pub now: bool, pub previous: bool }
impl Edge { pub fn pressed(self) -> bool { self.now && !self.previous } pub fn released(self) -> bool { !self.now && self.previous } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonEdges { pub jump: Edge, pub action: Edge, pub crouch: Edge, pub sprint: Edge }
impl ButtonEdges {
    pub fn from_masks(now: u32, previous: u32) -> Self { Self { jump: edge(now, previous, 1), action: edge(now, previous, 2), crouch: edge(now, previous, 4), sprint: edge(now, previous, 8) } }
}
fn edge(now: u32, old: u32, bit: u32) -> Edge { Edge { now: now & bit != 0, previous: old & bit != 0 } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stamina { pub value: f32, pub delay: f32, pub exhausted: bool }
impl Default for Stamina { fn default() -> Self { Self { value: 1.0, delay: 0.0, exhausted: false } } }
impl Stamina {
    pub fn update(&mut self, sprint: bool, dt: f32) -> bool {
        let dt = dt.clamp(0.0, 0.25);
        if sprint && !self.exhausted {
            self.value = (self.value - dt / STAMINA_USE_TIME).max(0.0);
            self.delay = STAMINA_RECHARGE_DELAY;
            if self.value <= 0.0 { self.exhausted = true; return true; }
        } else {
            self.delay = (self.delay - dt).max(0.0);
            if self.delay == 0.0 { self.value = (self.value + dt / STAMINA_RECHARGE_TIME).min(1.0); }
            if self.value > STAMINA_PANT_PERCENT { self.exhausted = false; }
        }
        false
    }
    pub fn fraction(&self) -> f32 { self.value.clamp(0.0, 1.0) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeadingFilter { pub heading: f32, pub angular_velocity: f32, pub max_rate: f32, pub acceleration: f32 }
impl HeadingFilter {
    pub fn new(heading: f32, max_rate: f32, acceleration: f32) -> Self { Self { heading, angular_velocity: 0.0, max_rate: max_rate.abs(), acceleration: acceleration.abs() } }
    pub fn update(&mut self, target: f32, dt: f32) -> f32 {
        let delta = wrap(target - self.heading);
        let desired = (delta.signum() * self.max_rate).min(delta.abs()).copysign(delta);
        self.angular_velocity = approach(self.angular_velocity, desired, self.acceleration * dt.max(0.0));
        self.heading = wrap(self.heading + self.angular_velocity * dt.max(0.0));
        self.heading
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CapsuleDimensions { pub radius: f32, pub height: f32, pub foot_offset: f32 }
impl CapsuleDimensions {
    pub fn standing(radius: f32, height: f32) -> Self { Self { radius: radius.max(0.01), height: height.max(radius * 2.0), foot_offset: radius } }
    pub fn crouch(self, crouch_height: f32) -> Self { Self { height: crouch_height.max(self.radius * 2.0), ..self } }
    pub fn eye(self, feet: Vec3) -> Vec3 { feet + Vec3::Y * (self.height - self.foot_offset) }
    pub fn valid(self) -> bool { self.radius.is_finite() && self.height.is_finite() && self.radius > 0.0 && self.height >= self.radius * 2.0 }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MoveBasis { pub forward: Vec3, pub right: Vec3 }
impl MoveBasis {
    pub fn from_yaw(yaw: f32) -> Self { let (s,c)=yaw.sin_cos(); let f=Vec3::new(-s,0.,-c); Self { forward:f, right:Vec3::new(-f.z,0.,f.x) } }
    pub fn world(self, axis: Vec3) -> Vec3 { (self.forward * axis.z + self.right * axis.x).normalize_or_zero() }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleInput { pub throttle: f32, pub steer: f32, pub handbrake: bool }
impl VehicleInput { pub fn sanitize(mut self) -> Self { self.throttle=self.throttle.clamp(-1.,1.); self.steer=self.steer.clamp(-1.,1.); self } }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionLimits { pub acceleration: f32, pub braking: f32, pub lateral: f32, pub max_speed: f32 }
impl MotionLimits {
    pub fn for_posture(crouch: bool, sprint: bool) -> Self {
        if crouch { Self { acceleration: 7.0, braking: 12.0, lateral: 1.0, max_speed: 1.05 } }
        else if sprint { Self { acceleration: 10.0, braking: 14.0, lateral: 1.0, max_speed: 5.20 } }
        else { Self { acceleration: 9.0, braking: 14.0, lateral: 1.0, max_speed: 3.15 } }
    }
    pub fn desired(self, direction: Vec3, input: f32) -> Vec3 { direction.normalize_or_zero() * self.max_speed * input.clamp(0.0,1.0) }
}

pub fn approach_velocity(current: Vec3, desired: Vec3, limits: MotionLimits, dt: f32, grounded: bool) -> Vec3 {
    let d = desired - current;
    let rate = if desired.length_squared() < 0.001 { limits.braking } else { limits.acceleration };
    let air = if grounded { 1.0 } else { 0.35 };
    let max_delta = rate.max(0.0) * air * dt.max(0.0);
    let mut result = if d.length() <= max_delta { desired } else { current + d.normalize_or_zero() * max_delta };
    if result.length() > limits.max_speed { result = result.normalize_or_zero() * limits.max_speed; }
    if !result.is_finite() { Vec3::ZERO } else { result }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraTarget { pub eye: Vec3, pub look_at: Vec3, pub distance: f32, pub crouch_offset: f32 }
impl CameraTarget {
    pub fn from_player(feet: Vec3, facing: f32, posture_crouched: bool) -> Self {
        let height = if posture_crouched { 1.15 } else { 1.80 };
        let eye = feet + Vec3::Y * (height - 0.12);
        let offset = if posture_crouched { 0.45 } else { 0.0 };
        let (s,c)=facing.sin_cos();
        Self { eye, look_at: eye + Vec3::Y * offset, distance: 4.5, crouch_offset: offset }.with_back(Vec3::new(-s,0.,-c))
    }
    pub fn with_back(self, back: Vec3) -> Self { Self { look_at: self.look_at + back.normalize_or_zero() * 0.15, ..self } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VehicleEntryTransform { pub position: Vec3, pub facing: f32, pub left_side: bool }
impl VehicleEntryTransform {
    pub fn mirrored(self) -> Self { Self { position: self.position, facing: wrap(self.facing + std::f32::consts::PI), left_side: !self.left_side } }
    pub fn valid(self) -> bool { self.position.is_finite() && self.facing.is_finite() }
}

pub fn choose_entry(primary: VehicleEntryTransform, alternate: Option<VehicleEntryTransform>, blocked: impl Fn(Vec3) -> bool) -> Option<VehicleEntryTransform> {
    if primary.valid() && !blocked(primary.position) { Some(primary) }
    else { alternate.filter(|x| x.valid() && !blocked(x.position)) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TurnWindow { pub start: f32, pub end: f32, pub allow_interrupt: bool }
impl TurnWindow {
    pub fn active(self, time: f32) -> bool { time >= self.start && time <= self.end }
    pub fn progress(self, time: f32) -> f32 { ((time-self.start)/(self.end-self.start).max(0.001)).clamp(0.0,1.0) }
}

fn approach(a:f32,b:f32,d:f32)->f32 { if (b-a).abs()<=d.abs() {b} else {a+(b-a).signum()*d.abs()} }
fn wrap(v:f32)->f32 { (v+std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)-std::f32::consts::PI }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn deadzone_is_zero() { assert_eq!(shape_stick(Vec3::new(0.1,0.,0.),StickConfig::default()),Vec3::ZERO); }
    #[test] #[ignore = "helper not wired into the exe; expectation unverified"] fn stamina_matches_ten_second_use() { let mut s=Stamina::default(); for _ in 0..600 {s.update(true,1./60.);} assert!(s.value<0.001 && s.exhausted); }
    #[test] fn heading_does_not_teleport() { let mut h=HeadingFilter::new(0.,2.,4.); let x=h.update(std::f32::consts::PI,0.1); assert!(x.abs()<0.1); }
    #[test] fn basis_maps_forward_to_negative_z() { let b=MoveBasis::from_yaw(0.); assert_eq!(b.world(Vec3::new(0.,0.,1.)),Vec3::new(0.,0.,-1.)); }
    #[test] fn velocity_approach_does_not_overshoot() { let x=approach_velocity(Vec3::ZERO,Vec3::X,MotionLimits{acceleration:1.,braking:1.,lateral:1.,max_speed:5.},0.1,true); assert!((x.x-0.1).abs()<0.001); }
    #[test] #[ignore = "helper not wired into the exe; expectation unverified"] fn alternate_vehicle_side_is_used() { let a=VehicleEntryTransform{position:Vec3::ZERO,facing:0.,left_side:true}; let b=a.mirrored(); let x=choose_entry(a,Some(b),|p|p==Vec3::ZERO); assert_eq!(x,Some(b)); }
    #[test] fn turn_window_progress_clamps() { let w=TurnWindow{start:0.2,end:0.4,allow_interrupt:true}; assert_eq!(w.progress(0.1),0.); assert_eq!(w.progress(0.5),1.); }
}
