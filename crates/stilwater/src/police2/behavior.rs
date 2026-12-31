// SPDX-License-Identifier: Apache-2.0
//! Deterministic pursuit helpers kept separate from table selection.

use super::adapters::{CommandBuffer, OfficerAim, PursuitCommand};
use super::police::{CopUnit, PlayerState, PoliceDirector, UnitMode, Visibility};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverPoint {
    pub position: Vec3,
    pub exposure: f32,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchPlan {
    pub origin: Vec3,
    pub radius: f32,
    pub started: f32,
    pub timeout: f32,
    pub samples: u8,
}

impl SearchPlan {
    pub fn target(self, sample: u8) -> Vec3 {
        let n = self.samples.max(1) as f32;
        let phase = (sample.min(self.samples.saturating_sub(1)) as f32 / n) * std::f32::consts::TAU;
        self.origin + Vec3::new(phase.cos(), 0.0, phase.sin()) * self.radius
    }

    pub fn expired(self, now: f32) -> bool {
        !now.is_finite() || now >= self.started + self.timeout.max(0.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Steering {
    pub direction: Vec3,
    pub speed: f32,
    pub braking: f32,
}

impl Steering {
    pub fn toward(from: Vec3, to: Vec3, desired_speed: f32, max_turn: f32) -> Self {
        let delta = (to - from).with_y(0.0);
        let distance = delta.length();
        let direction = delta.normalize_or_zero();
        let speed = desired_speed.max(0.0) * (distance / max_turn.max(1.0)).clamp(0.2, 1.0);
        let braking = if distance < max_turn.max(1.0) {
            1.0 - distance / max_turn.max(1.0)
        } else {
            0.0
        };
        Self {
            direction,
            speed,
            braking,
        }
    }

    pub fn integrate(self, position: Vec3, dt: f32) -> Vec3 {
        if !dt.is_finite() || dt <= 0.0 || !self.direction.is_finite() {
            return position;
        }
        position + self.direction * self.speed * dt.min(0.25)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrestResult {
    None,
    Candidate,
    Busted,
}

pub fn arrest_state(
    unit: &CopUnit,
    player: PlayerState,
    visible: Visibility,
    elapsed: f32,
    distance: f32,
    hold: f32,
) -> ArrestResult {
    if !unit.foot()
        || player.in_vehicle
        || visible != Visibility::Visible
        || distance > 1.35
        || player.velocity.length() > 1.0
    {
        return ArrestResult::None;
    }
    if elapsed >= hold.max(0.0) {
        ArrestResult::Busted
    } else {
        ArrestResult::Candidate
    }
}

pub fn command_for_unit(
    unit: &CopUnit,
    player: PlayerState,
    visibility: Visibility,
    now: f32,
    search: SearchPlan,
) -> PursuitCommand {
    if matches!(unit.mode, UnitMode::Leaving | UnitMode::Dead) {
        return PursuitCommand::Leave;
    }
    if unit.mode == UnitMode::Arresting {
        return PursuitCommand::Arrest {
            target: player.position,
        };
    }
    if visibility == Visibility::Hidden && !search.expired(now) {
        return PursuitCommand::Search {
            target: search.target((unit.id % u8::MAX as u32) as u8),
        };
    }
    if visibility == Visibility::TooFar {
        return PursuitCommand::Leave;
    }
    if unit.can_shoot() && unit.position.distance(player.position) > 3.0 {
        return PursuitCommand::Shoot(OfficerAim {
            origin: unit.position + Vec3::Y * 1.3,
            target: player.position + Vec3::Y,
            spread: 0.04,
            maximum_range: 60.0,
        });
    }
    PursuitCommand::Follow {
        target: player.position,
        speed: if unit.vehicle.is_some() { 9.0 } else { 3.8 },
    }
}

pub fn build_commands(
    director: &PoliceDirector,
    player: PlayerState,
    now: f32,
    visibility: impl Fn(&CopUnit) -> Visibility,
) -> CommandBuffer {
    let mut buffer = CommandBuffer::default();
    for unit in &director.units {
        let plan = SearchPlan {
            origin: unit.last_known_player,
            radius: 12.0,
            started: unit.search_started,
            timeout: 18.0,
            samples: 8,
        };
        let command = command_for_unit(unit, player, visibility(unit), now, plan);
        buffer.push(unit.id, command);
    }
    buffer
}

pub fn choose_cover(points: &[CoverPoint], cop: Vec3, player: Vec3) -> Option<CoverPoint> {
    points
        .iter()
        .copied()
        .filter(|p| p.position.is_finite() && p.exposure.is_finite() && p.distance.is_finite())
        .min_by(|a, b| {
            let score_a = a.exposure * 3.0
                + a.position.distance(player) * 0.05
                + a.position.distance(cop) * 0.02;
            let score_b = b.exposure * 3.0
                + b.position.distance(player) * 0.05
                + b.position.distance(cop) * 0.02;
            score_a
                .partial_cmp(&score_b)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

pub fn approach_point(unit: &CopUnit, player: PlayerState, dt: f32) -> Vec3 {
    let desired = if unit.vehicle.is_some() { 9.0 } else { 3.8 };
    Steering::toward(unit.position, player.position, desired, 8.0).integrate(unit.position, dt)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HidingState {
    pub started: f32,
    pub last_seen: f32,
    pub clear_after: f32,
    pub level_at_start: u8,
}

impl HidingState {
    pub fn visible(self) -> bool {
        false
    }
    pub fn can_decay(self, now: f32, first_decay: f32) -> bool {
        now >= self.last_seen + first_decay && now >= self.started + self.clear_after
    }
    pub fn progress(self, now: f32) -> f32 {
        (now - self.started).max(0.0) / self.clear_after.max(0.001)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoliceTelemetry {
    pub level: u8,
    pub points: f32,
    pub units: usize,
    pub foot_units: usize,
    pub vehicle_units: usize,
    pub hidden: bool,
    pub busted: bool,
    pub last_event: Option<String>,
}

impl PoliceTelemetry {
    pub fn from_director(director: &PoliceDirector) -> Self {
        Self {
            level: director.level,
            points: director.points,
            units: director.units.len(),
            foot_units: director
                .units
                .iter()
                .filter(|u| u.vehicle.is_none())
                .count(),
            vehicle_units: director
                .units
                .iter()
                .filter(|u| u.vehicle.is_some())
                .count(),
            hidden: director.hiding,
            busted: director.busted,
            last_event: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn search_plan_is_deterministic() {
        let p = SearchPlan {
            origin: Vec3::ZERO,
            radius: 10.0,
            started: 0.0,
            timeout: 18.0,
            samples: 8,
        };
        assert_eq!(p.target(0), p.target(0));
        assert!(p.target(4).z < 0.0);
    }
    #[test]
    fn steering_does_not_move_with_bad_dt() {
        let s = Steering::toward(Vec3::ZERO, Vec3::X, 4.0, 8.0);
        assert_eq!(s.integrate(Vec3::ZERO, f32::NAN), Vec3::ZERO);
    }
    #[test]
    fn cover_prefers_low_exposure() {
        let p = choose_cover(
            &[
                CoverPoint {
                    position: Vec3::X,
                    exposure: 1.0,
                    distance: 1.0,
                },
                CoverPoint {
                    position: Vec3::Z,
                    exposure: 0.0,
                    distance: 1.0,
                },
            ],
            Vec3::ZERO,
            Vec3::Y,
        )
        .unwrap();
        assert_eq!(p.position, Vec3::Z);
    }
}
