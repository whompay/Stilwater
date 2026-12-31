// SPDX-License-Identifier: Apache-2.0
//! Notoriety response rows recovered from `notoriety_spawn.xtbl`.

use crate::Faction;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseKind { Ordinary, Roadblock, Helicopter }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResponseRow { pub faction: Faction, pub level: u8, pub kind: ResponseKind, pub interval_min: f32, pub interval_max: f32, pub occupants: u32, pub vehicles: u32, pub npc_cap: u32, pub chance: f32 }

impl ResponseRow {
    pub fn active(self, level: u8) -> bool { level >= self.level && self.chance > 0.0 }
    pub fn interval(self, unit: f32) -> f32 { let u = if unit.is_finite() { unit.clamp(0.0, 1.0) } else { 0.0 }; self.interval_min + (self.interval_max - self.interval_min).max(0.0) * u }
}

pub const POLICE_ROWS: [ResponseRow; 4] = [
    ResponseRow { faction: Faction::Police, level: 2, kind: ResponseKind::Ordinary, interval_min: 25.0, interval_max: 35.0, occupants: 2, vehicles: 1, npc_cap: 4, chance: 1.0 },
    ResponseRow { faction: Faction::Police, level: 3, kind: ResponseKind::Ordinary, interval_min: 20.0, interval_max: 25.0, occupants: 2, vehicles: 2, npc_cap: 6, chance: 1.0 },
    ResponseRow { faction: Faction::Police, level: 4, kind: ResponseKind::Ordinary, interval_min: 15.0, interval_max: 20.0, occupants: 2, vehicles: 3, npc_cap: 8, chance: 1.0 },
    ResponseRow { faction: Faction::Police, level: 5, kind: ResponseKind::Ordinary, interval_min: 10.0, interval_max: 15.0, occupants: 2, vehicles: 3, npc_cap: 8, chance: 1.0 },
];

pub const GANG_ROWS: [ResponseRow; 4] = [
    ResponseRow { faction: Faction::Unknown, level: 2, kind: ResponseKind::Ordinary, interval_min: 30.0, interval_max: 35.0, occupants: 1, vehicles: 1, npc_cap: 4, chance: 1.0 },
    ResponseRow { faction: Faction::Unknown, level: 3, kind: ResponseKind::Ordinary, interval_min: 20.0, interval_max: 25.0, occupants: 2, vehicles: 2, npc_cap: 6, chance: 1.0 },
    ResponseRow { faction: Faction::Unknown, level: 4, kind: ResponseKind::Ordinary, interval_min: 15.0, interval_max: 20.0, occupants: 3, vehicles: 3, npc_cap: 8, chance: 1.0 },
    ResponseRow { faction: Faction::Unknown, level: 5, kind: ResponseKind::Ordinary, interval_min: 10.0, interval_max: 15.0, occupants: 4, vehicles: 2, npc_cap: 8, chance: 1.0 },
];

pub const ROADBLOCK_ROWS: [ResponseRow; 3] = [
    ResponseRow { faction: Faction::Police, level: 3, kind: ResponseKind::Roadblock, interval_min: 12.0, interval_max: 25.0, occupants: 3, vehicles: 2, npc_cap: 5, chance: 1.0 },
    ResponseRow { faction: Faction::Police, level: 4, kind: ResponseKind::Roadblock, interval_min: 10.0, interval_max: 20.0, occupants: 3, vehicles: 2, npc_cap: 5, chance: 1.0 },
    ResponseRow { faction: Faction::Police, level: 5, kind: ResponseKind::Roadblock, interval_min: 10.0, interval_max: 20.0, occupants: 3, vehicles: 2, npc_cap: 5, chance: 1.0 },
];

pub const HELI_ROWS: [ResponseRow; 2] = [
    ResponseRow { faction: Faction::Police, level: 4, kind: ResponseKind::Helicopter, interval_min: 8.0, interval_max: 15.0, occupants: 4, vehicles: 1, npc_cap: 4, chance: 1.0 },
    ResponseRow { faction: Faction::Police, level: 5, kind: ResponseKind::Helicopter, interval_min: 8.0, interval_max: 15.0, occupants: 4, vehicles: 1, npc_cap: 4, chance: 1.0 },
];

pub fn active_row(rows: &[ResponseRow], faction: Faction, level: u8, kind: ResponseKind) -> Option<ResponseRow> { rows.iter().copied().filter(|r| r.faction == faction && r.kind == kind && r.active(level)).max_by_key(|r| r.level) }
pub fn police_response(level: u8, roadblock: bool, helicopter: bool) -> Vec<ResponseRow> { let mut out = Vec::new(); if let Some(r) = active_row(&POLICE_ROWS, Faction::Police, level, ResponseKind::Ordinary) { out.push(r); } if roadblock { if let Some(r) = active_row(&ROADBLOCK_ROWS, Faction::Police, level, ResponseKind::Roadblock) { out.push(r); } } if helicopter { if let Some(r) = active_row(&HELI_ROWS, Faction::Police, level, ResponseKind::Helicopter) { out.push(r); } } out }

#[cfg(test)]
mod tests { use super::*; #[test] fn police_unlocks_at_two() { assert!(police_response(1, false, false).is_empty()); assert_eq!(police_response(2, false, false)[0].npc_cap, 4); } #[test] fn helicopter_unlocks_at_four() { assert_eq!(police_response(3, false, true).len(), 1); assert_eq!(police_response(4, false, true).len(), 2); } #[test] fn interval_is_bounded() { let r = POLICE_ROWS[0]; assert_eq!(r.interval(-1.0), 25.0); assert_eq!(r.interval(2.0), 35.0); } }
