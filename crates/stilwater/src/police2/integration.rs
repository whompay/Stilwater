// SPDX-License-Identifier: Apache-2.0
//! Thin per-frame orchestration intended for `app.rs`.

use super::notoriety::{self, Consequence, DeathPolicy, EventQueue};
use super::police::{
    EventKind, PlayerState, PoliceDirector, PoliceEvent, PoliceFrame, PoliceHost, WantedEvent,
};
use super::rules;
use glam::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoliceInput {
    pub now: f32,
    pub dt: f32,
    pub player_position: Vec3,
    pub player_velocity: Vec3,
    pub player_health: f32,
    pub player_cash: i64,
    pub player_alive: bool,
    pub player_in_vehicle: bool,
    pub player_vehicle_speed: f32,
}

impl PoliceInput {
    pub fn player(self) -> PlayerState {
        PlayerState {
            position: self.player_position,
            velocity: self.player_velocity,
            alive: self.player_alive,
            in_vehicle: self.player_in_vehicle,
            vehicle_speed: self.player_vehicle_speed,
            health: self.player_health,
            cash: self.player_cash,
        }
    }
}

#[derive(Clone, Debug, Default)] // coord7: PoliceFrame has no PartialEq
pub struct PoliceOutput {
    pub frame: PoliceFrame,
    pub wanted_level: u8,
    pub hiding: bool,
    pub respawn: Option<Vec3>,
    pub cash_penalty: i64,
    pub consequence: Consequence,
}

pub struct PoliceRuntime {
    pub director: PoliceDirector,
    pub events: EventQueue,
    pub death_policy: DeathPolicy,
    pub last_output: PoliceOutput,
}

impl Default for PoliceRuntime {
    fn default() -> Self {
        Self {
            director: PoliceDirector::default(),
            events: EventQueue::default(),
            death_policy: DeathPolicy::default(),
            last_output: PoliceOutput::default(),
        }
    }
}

impl PoliceRuntime {
    /// Seed a deterministic screenshot/demo state at the requested star level.
    // s8-police: keeps --police-demo wiring out of the director's private policy logic.
    pub fn set_demo_level(&mut self, stars: u8) {
        let level = stars.min(5);
        self.director.points = rules::RETAIL_LEVELS[usize::from(level)].point_limit;
        self.director.level = level;
        self.director.last_positive_event = f32::NEG_INFINITY;
        self.director.hiding = false;
        self.director.busted = false;
        self.events.clear();
    }
    pub fn queue_event(&mut self, event: WantedEvent) {
        self.events.push(event);
    }
    pub fn queue_kind(&mut self, kind: EventKind, detected: bool, now: f32) {
        if let Some(event) = notoriety::make_event(kind, detected, now) {
            self.queue_event(event);
        }
    }
    pub fn reset(&mut self) {
        self.events.clear();
        self.director.points = 0.0;
        self.director.level = 0;
        self.director.hiding = false;
        self.director.busted = false;
    }
    pub fn update(&mut self, input: PoliceInput, host: &mut impl PoliceHost) -> PoliceOutput {
        let due = self.events.drain_due(input.now);
        self.director.ingest_many(&due);
        let before_level = self.director.level;
        let frame = self
            .director
            .update(input.now, input.dt, input.player(), host);
        let mut output = PoliceOutput {
            wanted_level: frame.level,
            hiding: self.director.hiding,
            frame,
            ..PoliceOutput::default()
        };
        output.consequence = self.decision(&output.frame, input);
        if before_level != output.wanted_level {
            output.hiding = false;
        }
        self.last_output = output.clone();
        output
    }
    fn decision(&self, frame: &PoliceFrame, input: PoliceInput) -> Consequence {
        let busted = frame.busted
            || frame
                .events
                .iter()
                .any(|e| matches!(e, PoliceEvent::Busted { .. }));
        let dead = !input.player_alive || input.player_health <= 0.0;
        self.death_policy.consequence(busted, dead, frame.level)
    }
    pub fn apply_consequence(
        &mut self,
        output: &PoliceOutput,
        input: PoliceInput,
        host: &mut impl PoliceHost,
    ) {
        match output.consequence {
            Consequence::None => {}
            Consequence::Arrest | Consequence::PoliceStation => {
                let penalty = self.death_policy.penalty(input.player_cash);
                host.apply_cash_penalty(penalty);
                self.director.set_respawn_position(
                    if output.consequence == Consequence::PoliceStation {
                        Vec3::new(0.0, 0.0, 0.0)
                    } else {
                        Vec3::new(0.0, 0.0, 0.0)
                    },
                );
                host.respawn_player(Vec3::ZERO);
                if self.death_policy.arrest_resets_wanted {
                    self.director.points = 0.0;
                    self.director.level = 0;
                }
            }
            Consequence::Hospital => {
                if self.death_policy.death_resets_wanted {
                    self.director.points = 0.0;
                    self.director.level = 0;
                }
                host.respawn_player(Vec3::ZERO);
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventDeduplicator {
    pub last_kind: Option<EventKind>,
    pub last_time: f32,
    pub suppression_seconds: f32,
}

impl Default for EventDeduplicator {
    fn default() -> Self {
        Self {
            last_kind: None,
            last_time: f32::NEG_INFINITY,
            suppression_seconds: 0.1,
        }
    }
}
impl EventDeduplicator {
    pub fn accept(&mut self, kind: EventKind, now: f32) -> bool {
        let accept =
            self.last_kind != Some(kind) || now - self.last_time >= self.suppression_seconds;
        if accept {
            self.last_kind = Some(kind);
            self.last_time = now;
        }
        accept
    }
}

#[derive(Clone, Debug, Default)]
pub struct PoliceHudState {
    pub stars: u8,
    pub decimal_progress: f32,
    pub flash_timer: f32,
    pub hiding: bool,
    pub arresting: bool,
}

impl PoliceHudState {
    pub fn update(&mut self, output: &PoliceOutput, dt: f32) {
        self.stars = output.wanted_level.min(5);
        self.hiding = output.hiding;
        self.arresting = output.consequence == Consequence::Arrest
            || output.consequence == Consequence::PoliceStation;
        self.flash_timer = (self.flash_timer - dt.max(0.0)).max(0.0);
        if output.frame.events.iter().any(|e| {
            matches!(
                e,
                PoliceEvent::LevelChanged { .. } | PoliceEvent::Busted { .. }
            )
        }) {
            self.flash_timer = 1.0;
        }
    }
    pub fn star_fraction(&self) -> f32 {
        self.stars as f32 + self.decimal_progress.clamp(0.0, 0.999)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deduplicator_suppresses_same_frame() {
        let mut d = EventDeduplicator::default();
        assert!(d.accept(EventKind::CivilianKilled, 1.0));
        assert!(!d.accept(EventKind::CivilianKilled, 1.01));
        assert!(d.accept(EventKind::CivilianKilled, 1.2));
    }
    #[test]
    fn hud_maps_level() {
        let mut h = PoliceHudState::default();
        let mut o = PoliceOutput::default();
        o.wanted_level = 4;
        h.update(&o, 0.016);
        assert_eq!(h.stars, 4);
    }

    #[test]
    fn demo_level_is_clamped_and_seeded() {
        let mut runtime = PoliceRuntime::default();
        runtime.set_demo_level(99);
        assert_eq!(runtime.director.level, 5);
        assert_eq!(runtime.director.points, rules::RETAIL_LEVELS[5].point_limit);
    }
}
