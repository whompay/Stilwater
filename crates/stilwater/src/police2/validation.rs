// SPDX-License-Identifier: Apache-2.0
//! Input validation and deterministic geometry utilities.

use super::police::{CopUnit, PlayerState, UnitMode};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationError {
    NonFinite,
    Negative,
    ZeroId,
    InvalidRange,
}

pub fn finite_vec3(value: Vec3) -> Result<Vec3, ValidationError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(ValidationError::NonFinite)
    }
}

pub fn finite_nonnegative(value: f32) -> Result<f32, ValidationError> {
    if !value.is_finite() {
        Err(ValidationError::NonFinite)
    } else if value < 0.0 {
        Err(ValidationError::Negative)
    } else {
        Ok(value)
    }
}

pub fn validate_player(player: PlayerState) -> Result<PlayerState, ValidationError> {
    finite_vec3(player.position)?;
    finite_vec3(player.velocity)?;
    finite_nonnegative(player.health)?;
    finite_nonnegative(player.vehicle_speed.abs())?;
    if player.cash < 0 {
        return Err(ValidationError::Negative);
    }
    Ok(player)
}

pub fn validate_unit(unit: &CopUnit) -> Result<(), ValidationError> {
    if unit.id == 0 {
        return Err(ValidationError::ZeroId);
    }
    finite_vec3(unit.position)?;
    finite_vec3(unit.velocity)?;
    finite_vec3(unit.last_known_player)?;
    finite_nonnegative(unit.health)?;
    finite_nonnegative(unit.fire_cooldown)?;
    finite_nonnegative(unit.arrest_elapsed)?;
    if !unit.last_seen.is_finite() || !unit.search_started.is_finite() {
        return Err(ValidationError::NonFinite);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub minimum: Vec3,
    pub maximum: Vec3,
}

impl Aabb {
    pub fn new(a: Vec3, b: Vec3) -> Option<Self> {
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        Some(Self {
            minimum: a.min(b),
            maximum: a.max(b),
        })
    }
    pub fn contains(self, point: Vec3) -> bool {
        point.is_finite() && point.cmpge(self.minimum).all() && point.cmple(self.maximum).all()
    }
    pub fn center(self) -> Vec3 {
        (self.minimum + self.maximum) * 0.5
    }
    pub fn expanded(self, distance: f32) -> Option<Self> {
        if !distance.is_finite() || distance < 0.0 {
            return None;
        }
        Self::new(
            self.minimum - Vec3::splat(distance),
            self.maximum + Vec3::splat(distance),
        )
    }
    pub fn distance_squared(self, point: Vec3) -> f32 {
        let x = point.clamp(self.minimum, self.maximum);
        x.distance_squared(point)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub center: Vec3,
    pub radius: f32,
}

impl Circle {
    pub fn new(center: Vec3, radius: f32) -> Option<Self> {
        if center.is_finite() && radius.is_finite() && radius >= 0.0 {
            Some(Self { center, radius })
        } else {
            None
        }
    }
    pub fn contains(self, point: Vec3) -> bool {
        point.is_finite() && self.center.distance_squared(point) <= self.radius * self.radius
    }
    pub fn clamp(self, point: Vec3) -> Vec3 {
        let delta = point - self.center;
        if delta.length_squared() <= self.radius * self.radius {
            point
        } else {
            self.center + delta.normalize_or_zero() * self.radius
        }
    }
}

pub fn flat_distance(a: Vec3, b: Vec3) -> f32 {
    (a - b).with_y(0.0).length()
}
pub fn flat_direction(a: Vec3, b: Vec3) -> Vec3 {
    (b - a).with_y(0.0).normalize_or_zero()
}
pub fn safe_yaw(direction: Vec3) -> f32 {
    let d = direction.with_y(0.0);
    if d.length_squared() < 0.000001 {
        0.0
    } else {
        d.z.atan2(d.x)
    }
}
pub fn rotate_flat(direction: Vec3, radians: f32) -> Vec3 {
    let d = direction.with_y(0.0).normalize_or_zero();
    let (s, c) = radians.sin_cos();
    Vec3::new(d.x * c - d.z * s, 0.0, d.x * s + d.z * c).normalize_or_zero()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeterministicRng {
    pub state: u32,
}

impl DeterministicRng {
    pub fn new(seed: u32) -> Self {
        Self { state: seed.max(1) }
    }
    pub fn next_u32(&mut self) -> u32 {
        self.state = self.state.wrapping_mul(1664525).wrapping_add(1013904223);
        self.state
    }
    pub fn unit(&mut self) -> f32 {
        self.next_u32() as f32 / u32::MAX as f32
    }
    pub fn range(&mut self, minimum: f32, maximum: f32) -> f32 {
        if !minimum.is_finite() || !maximum.is_finite() {
            return 0.0;
        }
        minimum + (maximum - minimum).max(0.0) * self.unit()
    }
    pub fn choose_index(&mut self, length: usize) -> Option<usize> {
        if length == 0 {
            None
        } else {
            Some((self.next_u32() as usize) % length)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionClass {
    Stationary,
    Foot,
    Vehicle,
    Air,
}

pub fn motion_class(unit: &CopUnit) -> MotionClass {
    match (unit.vehicle, unit.mode) {
        (Some(name), _) if name.contains("heli") => MotionClass::Air,
        (Some(_), _) => MotionClass::Vehicle,
        (None, UnitMode::Arresting) => MotionClass::Stationary,
        (None, _) => MotionClass::Foot,
    }
}

pub fn desired_speed(class: MotionClass, level: u8) -> f32 {
    match class {
        MotionClass::Stationary => 0.0,
        MotionClass::Foot => 3.4 + level.min(5) as f32 * 0.08,
        MotionClass::Vehicle => 8.0 + level.min(5) as f32 * 0.5,
        MotionClass::Air => 18.0 + level.min(5) as f32,
    }
}

pub fn lead_target(position: Vec3, velocity: Vec3, distance: f32, speed: f32) -> Vec3 {
    let t = if speed.is_finite() && speed > 0.1 {
        (distance.max(0.0) / speed).min(3.0)
    } else {
        0.0
    };
    position + velocity.clamp_length_max(30.0) * t
}

pub fn sample_ring(center: Vec3, forward: Vec3, inner: f32, outer: f32, count: usize) -> Vec<Vec3> {
    if !center.is_finite()
        || !forward.is_finite()
        || !inner.is_finite()
        || !outer.is_finite()
        || count == 0
        || inner < 0.0
        || outer < inner
    {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count);
    let base = forward.with_y(0.0).normalize_or_zero();
    for i in 0..count {
        let phase = (i as f32 / count as f32) * std::f32::consts::TAU;
        let radius = inner + (outer - inner) * (i as f32 + 0.5) / count as f32;
        out.push(center + rotate_flat(base, phase) * radius);
    }
    out
}

pub fn choose_farthest_from_player(points: &[Vec3], player: Vec3) -> Option<Vec3> {
    points
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .max_by(|a, b| {
            a.distance_squared(player)
                .partial_cmp(&b.distance_squared(player))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

pub fn choose_nearest_valid(
    points: &[Vec3],
    player: Vec3,
    minimum: f32,
    maximum: f32,
) -> Option<Vec3> {
    if !minimum.is_finite() || !maximum.is_finite() || minimum < 0.0 || maximum < minimum {
        return None;
    }
    points
        .iter()
        .copied()
        .filter(|p| p.is_finite())
        .filter(|p| {
            let d = p.distance(player);
            d >= minimum && d <= maximum
        })
        .min_by(|a, b| {
            a.distance_squared(player)
                .partial_cmp(&b.distance_squared(player))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

pub fn pursuit_reached(unit: &CopUnit, player: PlayerState, distance: f32) -> bool {
    unit.position.is_finite()
        && player.position.is_finite()
        && flat_distance(unit.position, player.position) <= distance.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rng_is_repeatable() {
        let mut a = DeterministicRng::new(7);
        let mut b = DeterministicRng::new(7);
        assert_eq!(a.next_u32(), b.next_u32());
        assert_eq!(a.next_u32(), b.next_u32());
    }
    #[test]
    fn ring_is_bounded() {
        let r = sample_ring(Vec3::ZERO, Vec3::Z, 10.0, 20.0, 8);
        assert_eq!(r.len(), 8);
        assert!(r.iter().all(|p| p.length() >= 10.0 && p.length() <= 20.0));
    }
    #[test]
    fn invalid_aabb_is_rejected() {
        assert!(Aabb::new(Vec3::splat(f32::NAN), Vec3::ZERO).is_none());
    }
}
