// SPDX-License-Identifier: Apache-2.0
//! Dispatch planning and safe response bookkeeping.

use super::police::{EventKind, PlayerState, PoliceDirector, SpawnRequest, UnitId, WantedEvent};
use super::rules::{self, ResourceTier, WeaponKind};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DispatchKind {
    Ordinary,
    Roadblock,
    Helicopter,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DispatchBudget {
    pub kind: DispatchKind,
    pub level: u8,
    pub foot_limit: u8,
    pub vehicle_limit: u8,
    pub active_foot: u8,
    pub active_vehicles: u8,
}

impl DispatchBudget {
    pub fn ordinary(level: u8, active_foot: u8, active_vehicles: u8) -> Self {
        let row = rules::row_for(ResourceTier::Officer, level);
        Self {
            kind: DispatchKind::Ordinary,
            level,
            foot_limit: row.map_or(0, |r| r.npc_cap),
            vehicle_limit: row.map_or(0, |r| r.vehicles),
            active_foot,
            active_vehicles,
        }
    }
    pub fn roadblock(level: u8, active_foot: u8, active_vehicles: u8) -> Self {
        let row = rules::row_for(ResourceTier::Swat, level);
        Self {
            kind: DispatchKind::Roadblock,
            level,
            foot_limit: row.map_or(0, |r| r.npc_cap),
            vehicle_limit: row.map_or(0, |r| r.vehicles),
            active_foot,
            active_vehicles,
        }
    }
    pub fn helicopter(level: u8, active_foot: u8, active_vehicles: u8) -> Self {
        let row = rules::row_for(ResourceTier::Helicopter, level);
        Self {
            kind: DispatchKind::Helicopter,
            level,
            foot_limit: row.map_or(0, |r| r.npc_cap),
            vehicle_limit: row.map_or(0, |r| r.vehicles),
            active_foot,
            active_vehicles,
        }
    }
    pub fn foot_remaining(self) -> u8 {
        self.foot_limit.saturating_sub(self.active_foot)
    }
    pub fn vehicle_remaining(self) -> u8 {
        self.vehicle_limit.saturating_sub(self.active_vehicles)
    }
    pub fn can_send(self) -> bool {
        self.foot_remaining() > 0 || self.vehicle_remaining() > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DispatchTimer {
    pub next_at: f32,
    pub minimum: f32,
    pub maximum: f32,
}

impl DispatchTimer {
    pub fn disabled() -> Self {
        Self {
            next_at: f32::INFINITY,
            minimum: 0.0,
            maximum: 0.0,
        }
    }
    pub fn new(now: f32, minimum: f32, maximum: f32, seed: u32) -> Self {
        let spread = (maximum - minimum).max(0.0);
        let sample = (seed as f32 / u32::MAX as f32).clamp(0.0, 1.0);
        Self {
            next_at: now + minimum + spread * sample,
            minimum,
            maximum,
        }
    }
    pub fn due(self, now: f32) -> bool {
        now.is_finite() && now >= self.next_at
    }
    pub fn reschedule(&mut self, now: f32, seed: u32) {
        let sample = seed as f32 / u32::MAX as f32;
        self.next_at =
            now + self.minimum + (self.maximum - self.minimum).max(0.0) * sample.clamp(0.0, 1.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DispatchSpawn {
    pub id: UnitId,
    pub tier: ResourceTier,
    pub character: &'static str,
    pub vehicle: Option<&'static str>,
    pub position: Vec3,
    pub yaw: f32,
    pub weapon: WeaponKind,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DispatchPlan {
    pub requests: Vec<DispatchSpawn>,
    pub rejected: u32,
}

impl DispatchPlan {
    pub fn reserve(&mut self, request: DispatchSpawn, budget: &mut DispatchBudget) -> bool {
        let vehicle = request.vehicle.is_some();
        if vehicle {
            if budget.vehicle_remaining() == 0 {
                self.rejected += 1;
                return false;
            }
            budget.active_vehicles = budget.active_vehicles.saturating_add(1);
        } else {
            if budget.foot_remaining() == 0 {
                self.rejected += 1;
                return false;
            }
            budget.active_foot = budget.active_foot.saturating_add(1);
        }
        self.requests.push(request);
        true
    }
    pub fn sort_by_distance(&mut self, player: Vec3) {
        self.requests.sort_by(|a, b| {
            a.position
                .distance_squared(player)
                .partial_cmp(&b.position.distance_squared(player))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    pub fn clear(&mut self) {
        self.requests.clear();
        self.rejected = 0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DispatchPolicy {
    pub ordinary_enabled: bool,
    pub roadblocks_enabled: bool,
    pub helicopters_enabled: bool,
    pub allow_fbi: bool,
    pub maximum_total_units: u8,
    pub minimum_player_distance: f32,
}

impl Default for DispatchPolicy {
    fn default() -> Self {
        Self {
            ordinary_enabled: true,
            roadblocks_enabled: true,
            helicopters_enabled: true,
            allow_fbi: true,
            maximum_total_units: 16,
            minimum_player_distance: 35.0,
        }
    }
}

impl DispatchPolicy {
    pub fn allows(self, kind: DispatchKind, level: u8) -> bool {
        match kind {
            DispatchKind::Ordinary => self.ordinary_enabled && level >= 2,
            DispatchKind::Roadblock => self.roadblocks_enabled && level >= 3,
            DispatchKind::Helicopter => self.helicopters_enabled && level >= 4,
        }
    }
    pub fn tier(self, kind: DispatchKind, level: u8, sample: f32) -> ResourceTier {
        match kind {
            DispatchKind::Roadblock => ResourceTier::Swat,
            DispatchKind::Helicopter => ResourceTier::Helicopter,
            DispatchKind::Ordinary => {
                if self.allow_fbi && level >= 5 && sample >= 0.2 {
                    ResourceTier::Fbi
                } else {
                    ResourceTier::Officer
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct DispatchLog {
    pub sent: u64,
    pub rejected: u64,
    pub last_level: u8,
    pub last_kind: Option<DispatchKind>,
    pub last_time: f32,
}

impl DispatchLog {
    pub fn record(&mut self, plan: &DispatchPlan, level: u8, kind: DispatchKind, now: f32) {
        self.sent += plan.requests.len() as u64;
        self.rejected += plan.rejected as u64;
        self.last_level = level;
        self.last_kind = Some(kind);
        self.last_time = now;
    }
}

pub fn event_for_player_action(kind: EventKind, detected: bool, now: f32) -> Option<WantedEvent> {
    let points = match kind {
        EventKind::ShotFired => 0.0,
        EventKind::CivilianShot => 50.0,
        EventKind::CivilianKilled => 55.0,
        EventKind::OfficerHit => 90.0,
        EventKind::OfficerKilled => 75.0,
        EventKind::VehicleStolen => 25.0,
        EventKind::PoliceVehicleDestroyed => 20.0,
        EventKind::PlayerDamaged => 0.0,
    };
    if !detected && points > 0.0 {
        return None;
    }
    Some(WantedEvent {
        kind,
        points,
        detected,
        at: now,
    })
}

pub fn choose_dispatch_position(
    candidates: &[Vec3],
    player: PlayerState,
    minimum_distance: f32,
) -> Option<Vec3> {
    candidates
        .iter()
        .copied()
        .filter(|p| p.is_finite() && p.distance(player.position) >= minimum_distance)
        .min_by(|a, b| {
            a.distance_squared(player.position)
                .partial_cmp(&b.distance_squared(player.position))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

pub fn select_spawn_requests(
    director: &PoliceDirector,
    player: PlayerState,
    kind: DispatchKind,
    candidates: &[Vec3],
    policy: DispatchPolicy,
    next_id: &mut UnitId,
) -> DispatchPlan {
    let mut plan = DispatchPlan::default();
    if !policy.allows(kind, director.level) {
        return plan;
    }
    let tier = policy.tier(kind, director.level, 0.5);
    let Some(row) = rules::row_for(tier, director.level) else {
        return plan;
    };
    let mut budget = match kind {
        DispatchKind::Ordinary => DispatchBudget::ordinary(
            director.level,
            director
                .units
                .iter()
                .filter(|u| u.vehicle.is_none())
                .count() as u8,
            director
                .units
                .iter()
                .filter(|u| u.vehicle.is_some())
                .count() as u8,
        ),
        DispatchKind::Roadblock => DispatchBudget::roadblock(director.level, 0, 0),
        DispatchKind::Helicopter => DispatchBudget::helicopter(director.level, 0, 0),
    };
    for (index, candidate) in candidates.iter().enumerate() {
        if !budget.can_send() {
            break;
        }
        if let Some(position) = choose_dispatch_position(
            std::slice::from_ref(candidate),
            player,
            policy.minimum_player_distance,
        ) {
            let vehicle = if index < usize::from(row.vehicles) {
                Some(row.vehicle)
            } else {
                None
            };
            let weapon = rules::weighted_weapon(row, index as f32 / candidates.len().max(1) as f32);
            let request = DispatchSpawn {
                id: *next_id,
                tier,
                character: row.character,
                vehicle,
                position,
                yaw: (player.position - position)
                    .z
                    .atan2((player.position - position).x),
                weapon,
            };
            *next_id = next_id.wrapping_add(1).max(1);
            plan.reserve(request, &mut budget);
        }
    }
    plan.sort_by_distance(player.position);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budget_never_overflows() {
        let mut b = DispatchBudget::ordinary(2, 4, 1);
        let mut p = DispatchPlan::default();
        let r = DispatchSpawn {
            id: 1,
            tier: ResourceTier::Officer,
            character: "x",
            vehicle: None,
            position: Vec3::ZERO,
            yaw: 0.0,
            weapon: WeaponKind::Glock,
        };
        assert!(!p.reserve(r, &mut b));
    }
    #[test]
    fn spawn_avoids_player() {
        let x =
            choose_dispatch_position(&[Vec3::ZERO, Vec3::X * 40.0], PlayerState::default(), 35.0);
        assert_eq!(x, Some(Vec3::X * 40.0));
    }
}
