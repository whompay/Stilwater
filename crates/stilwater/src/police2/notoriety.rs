// SPDX-License-Identifier: Apache-2.0
//! Notoriety event and consequence helpers.

use super::police::{EventKind, WantedEvent};
use super::rules::{self, LevelRule};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DetectionSource {
    Witness,
    Camera,
    Officer,
    Mission,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EventRule {
    pub kind: EventKind,
    pub points: f32,
    pub min_level: u8,
    pub max_level: u8,
    pub requires_detection: bool,
    pub delay_seconds: f32,
}

pub const EVENT_RULES: &[EventRule] = &[
    EventRule {
        kind: EventKind::ShotFired,
        points: 0.0,
        min_level: 1,
        max_level: 1,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::CivilianShot,
        points: 50.0,
        min_level: 1,
        max_level: 2,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::CivilianKilled,
        points: 55.0,
        min_level: 1,
        max_level: 3,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::OfficerHit,
        points: 90.0,
        min_level: 1,
        max_level: 5,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::OfficerKilled,
        points: 75.0,
        min_level: 1,
        max_level: 5,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::VehicleStolen,
        points: 25.0,
        min_level: 1,
        max_level: 3,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::PoliceVehicleDestroyed,
        points: 20.0,
        min_level: 1,
        max_level: 4,
        requires_detection: true,
        delay_seconds: 0.5,
    },
    EventRule {
        kind: EventKind::PlayerDamaged,
        points: 0.0,
        min_level: 0,
        max_level: 5,
        requires_detection: false,
        delay_seconds: 0.0,
    },
];

pub fn rule_for(kind: EventKind) -> Option<&'static EventRule> {
    EVENT_RULES.iter().find(|rule| rule.kind == kind)
}

pub fn make_event(kind: EventKind, detected: bool, at: f32) -> Option<WantedEvent> {
    let rule = rule_for(kind)?;
    if rule.requires_detection && !detected {
        return None;
    }
    Some(WantedEvent {
        kind,
        points: rule.points,
        detected,
        at: if at.is_finite() { at } else { 0.0 },
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DelayedEvent {
    pub event: WantedEvent,
    pub due: f32,
}

#[derive(Clone, Debug, Default)]
pub struct EventQueue {
    pending: Vec<DelayedEvent>,
}

impl EventQueue {
    pub fn push(&mut self, event: WantedEvent) {
        let delay = rule_for(event.kind)
            .map_or(0.5, |rule| rule.delay_seconds)
            .max(0.0);
        self.pending.push(DelayedEvent {
            event,
            due: event.at + delay,
        });
    }
    pub fn drain_due(&mut self, now: f32) -> Vec<WantedEvent> {
        if !now.is_finite() {
            return Vec::new();
        }
        let mut ready = Vec::new();
        let mut waiting = Vec::with_capacity(self.pending.len());
        for item in self.pending.drain(..) {
            if item.due <= now {
                ready.push(item.event);
            } else {
                waiting.push(item);
            }
        }
        self.pending = waiting;
        ready
    }
    pub fn clear(&mut self) {
        self.pending.clear();
    }
    pub fn len(&self) -> usize {
        self.pending.len()
    }
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecayState {
    pub points: f32,
    pub last_positive_event: f32,
    pub last_update: f32,
    pub level: u8,
}

impl Default for DecayState {
    fn default() -> Self {
        Self {
            points: 0.0,
            last_positive_event: f32::NEG_INFINITY,
            last_update: 0.0,
            level: 0,
        }
    }
}

impl DecayState {
    pub fn add(&mut self, event: WantedEvent) -> bool {
        if !event.points.is_finite() || event.points <= 0.0 || !event.detected {
            return false;
        }
        self.points = (self.points + event.points).clamp(0.0, 100_000.0);
        self.last_positive_event = event.at;
        self.level = rules::level_for_points(self.points);
        true
    }
    pub fn update(&mut self, now: f32, dt: f32, active_visible: bool) -> f32 {
        if !now.is_finite() || !dt.is_finite() || dt <= 0.0 {
            return 0.0;
        }
        let rule = rules::RETAIL_LEVELS[usize::from(self.level.min(5))];
        self.last_update = now;
        if active_visible
            || now < self.last_positive_event + rule.first_decay_seconds
            || rule.decay_points_per_second <= 0.0
        {
            return 0.0;
        }
        let before = self.points;
        self.points = (self.points - rule.decay_points_per_second * dt).max(0.0);
        self.level = rules::level_for_points(self.points);
        before - self.points
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consequence {
    None,
    Arrest,
    Hospital,
    PoliceStation,
}
impl Default for Consequence {
    fn default() -> Self {
        Self::None
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeathPolicy {
    pub cash_fraction: f32,
    pub minimum_cash_penalty: i64,
    pub maximum_cash_penalty: i64,
    pub arrest_resets_wanted: bool,
    pub death_resets_wanted: bool,
}

impl Default for DeathPolicy {
    fn default() -> Self {
        Self {
            cash_fraction: 0.10,
            minimum_cash_penalty: 100,
            maximum_cash_penalty: 10_000,
            arrest_resets_wanted: true,
            death_resets_wanted: true,
        }
    }
}

impl DeathPolicy {
    pub fn penalty(self, cash: i64) -> i64 {
        if cash <= 0 {
            return 0;
        }
        let raw = ((cash as f32) * self.cash_fraction.max(0.0)).round() as i64;
        raw.max(self.minimum_cash_penalty)
            .min(self.maximum_cash_penalty)
            .min(cash)
    }
    pub fn consequence(self, busted: bool, dead: bool, wanted_level: u8) -> Consequence {
        if busted {
            if wanted_level >= 3 {
                Consequence::PoliceStation
            } else {
                Consequence::Arrest
            }
        } else if dead {
            Consequence::Hospital
        } else {
            Consequence::None
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopulationBudget {
    pub foot_cap: u8,
    pub vehicle_cap: u8,
    pub active_foot: u8,
    pub active_vehicles: u8,
}

impl PopulationBudget {
    pub fn for_level(level: u8) -> Self {
        let row = rules::row_for(super::rules::ResourceTier::Officer, level);
        Self {
            foot_cap: row.map_or(0, |r| r.npc_cap),
            vehicle_cap: row.map_or(0, |r| r.vehicles),
            active_foot: 0,
            active_vehicles: 0,
        }
    }
    pub fn remaining_foot(self) -> u8 {
        self.foot_cap.saturating_sub(self.active_foot)
    }
    pub fn remaining_vehicles(self) -> u8 {
        self.vehicle_cap.saturating_sub(self.active_vehicles)
    }
    pub fn reserve_foot(&mut self, count: u8) -> u8 {
        let n = count.min(self.remaining_foot());
        self.active_foot = self.active_foot.saturating_add(n);
        n
    }
    pub fn reserve_vehicle(&mut self, count: u8) -> u8 {
        let n = count.min(self.remaining_vehicles());
        self.active_vehicles = self.active_vehicles.saturating_add(n);
        n
    }
    pub fn release_foot(&mut self, count: u8) {
        self.active_foot = self.active_foot.saturating_sub(count);
    }
    pub fn release_vehicle(&mut self, count: u8) {
        self.active_vehicles = self.active_vehicles.saturating_sub(count);
    }
}

pub fn level_rule(level: u8) -> LevelRule {
    rules::RETAIL_LEVELS[usize::from(level.min(5))]
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_events_do_not_fire_early() {
        let mut q = EventQueue::default();
        q.push(make_event(EventKind::CivilianKilled, true, 1.0).unwrap());
        assert!(q.drain_due(1.4).is_empty());
        assert_eq!(q.drain_due(1.5).len(), 1);
    }
    #[test]
    fn decay_waits_for_first_delay() {
        let mut d = DecayState::default();
        assert!(d.add(make_event(EventKind::CivilianKilled, true, 0.0).unwrap()));
        // play150: one civilian kill = 55 points < 75 = still level 0, whose retail row waits 15 s (notoriety_levels.xtbl); was 8 s.
        assert_eq!(d.level, 0);
        assert_eq!(d.update(14.9, 1.0, false), 0.0);
        assert!(d.update(15.1, 1.0, false) > 0.0);
        // Level 1 (officer hit, 90 points): 8 s.
        let mut d = DecayState::default();
        assert!(d.add(make_event(EventKind::OfficerHit, true, 0.0).unwrap()));
        assert_eq!(d.level, 1);
        assert_eq!(d.update(7.9, 1.0, false), 0.0);
        assert!(d.update(8.1, 1.0, false) > 0.0);
    }
    #[test]
    fn penalty_is_clamped() {
        let p = DeathPolicy::default();
        assert_eq!(p.penalty(50), 50);
        assert_eq!(p.penalty(200_000), 10_000);
    }
}
