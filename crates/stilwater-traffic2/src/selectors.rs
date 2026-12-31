// SPDX-License-Identifier: Apache-2.0
//! Deterministic weighted selectors and plan partitioning.

use std::collections::HashMap;
use crate::{DesiredArchetype, Faction, PopulationPlan, SpawnKind};

#[derive(Clone, Debug, Default)]
pub struct WeightedBag { entries: Vec<WeightedEntry>, total: f32 }

#[derive(Clone, Debug)]
struct WeightedEntry { key: String, weight: f32 }

impl WeightedBag {
    pub fn new() -> Self { Self::default() }
    pub fn push(&mut self, key: impl Into<String>, weight: f32) -> bool { let w = if weight.is_finite() { weight.max(0.0) } else { 0.0 }; if w == 0.0 || self.entries.len() >= 4096 { return false; } self.entries.push(WeightedEntry { key: key.into(), weight: w }); self.total += w; true }
    pub fn len(&self) -> usize { self.entries.len() }
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }
    pub fn total_weight(&self) -> f32 { self.total }
    pub fn choose(&self, unit: f32) -> Option<&str> { if self.entries.is_empty() || self.total <= 0.0 { return None; } let mut cursor = unit.clamp(0.0, 0.99999994) * self.total; for e in &self.entries { if cursor <= e.weight { return Some(e.key.as_str()); } cursor -= e.weight; } self.entries.last().map(|e| e.key.as_str()) }
    pub fn normalized(&self) -> Vec<(&str, f32)> { if self.total <= 0.0 { return Vec::new(); } self.entries.iter().map(|e| (e.key.as_str(), e.weight / self.total)).collect() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchetypeChannel { CivilianPeds, CivilianCars, Police, Gangs }

#[derive(Clone, Debug, Default)]
pub struct PlanPartition { pub civilian_peds: Vec<DesiredArchetype>, pub civilian_cars: Vec<DesiredArchetype>, pub police: Vec<DesiredArchetype>, pub gangs: Vec<DesiredArchetype>, pub unknown: Vec<DesiredArchetype> }

impl PlanPartition {
    pub fn from_plan(plan: &PopulationPlan) -> Self { let mut p = Self::default(); for a in plan.archetypes.iter().chain(plan.special.iter()).cloned() { match (a.faction, a.kind) { (Faction::Police, _) => p.police.push(a), (f, _) if f.gang() => p.gangs.push(a), (Faction::Civilian, SpawnKind::Vehicle) => p.civilian_cars.push(a), (Faction::Civilian, _) => p.civilian_peds.push(a), _ => p.unknown.push(a) } } p }
    pub fn channel(&self, channel: ArchetypeChannel) -> &[DesiredArchetype] { match channel { ArchetypeChannel::CivilianPeds => &self.civilian_peds, ArchetypeChannel::CivilianCars => &self.civilian_cars, ArchetypeChannel::Police => &self.police, ArchetypeChannel::Gangs => &self.gangs } }
    pub fn total(&self) -> u32 { self.civilian_peds.iter().chain(&self.civilian_cars).chain(&self.police).chain(&self.gangs).chain(&self.unknown).map(|a| a.count).sum() }
    pub fn faction_counts(&self) -> HashMap<Faction, u32> { let mut m = HashMap::new(); for a in self.civilian_peds.iter().chain(&self.civilian_cars).chain(&self.police).chain(&self.gangs).chain(&self.unknown) { *m.entry(a.faction).or_default() += a.count; } m }
}

#[derive(Clone, Debug, Default)]
pub struct SelectionCursor { state: u64, pub attempts: u64 }

impl SelectionCursor {
    pub fn new(seed: u64) -> Self { Self { state: seed.max(1), attempts: 0 } }
    pub fn next_u64(&mut self) -> u64 { self.state = self.state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); self.attempts = self.attempts.saturating_add(1); self.state }
    pub fn unit(&mut self) -> f32 { (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32 }
    pub fn index(&mut self, length: usize) -> Option<usize> { if length == 0 { None } else { Some((self.next_u64() as usize) % length) } }
    pub fn choose<'a>(&mut self, values: &'a [&str]) -> Option<&'a str> { self.index(values.len()).map(|i| values[i]) }
}

pub fn select_many<'a>(bag: &'a WeightedBag, cursor: &mut SelectionCursor, count: usize) -> Vec<&'a str> { let mut out = Vec::with_capacity(count.min(1024)); for _ in 0..count.min(1024) { if let Some(v) = bag.choose(cursor.unit()) { out.push(v); } } out }

pub fn cap_by_group(archetypes: &mut [DesiredArchetype], maximum: u32) -> u32 { let mut used = 0; for a in archetypes { let room = maximum.saturating_sub(used); a.count = a.count.min(room); used = used.saturating_add(a.count); if used >= maximum { break; } } used }

pub fn cap_by_faction(archetypes: &mut [DesiredArchetype], limits: &HashMap<Faction, u32>) -> u32 { let mut used = 0; let mut per = HashMap::<Faction, u32>::new(); for a in archetypes { let current = per.get(&a.faction).copied().unwrap_or(0); let room = limits.get(&a.faction).copied().unwrap_or(u32::MAX).saturating_sub(current); a.count = a.count.min(room); *per.entry(a.faction).or_default() += a.count; used = used.saturating_add(a.count); } used }

pub fn strip_unloaded(archetypes: &mut Vec<DesiredArchetype>, loaded_characters: &HashMap<String, bool>, loaded_vehicles: &HashMap<String, bool>) -> u32 { let mut dropped = 0; archetypes.retain(|a| { let loaded = a.character.as_ref().map_or(true, |n| loaded_characters.get(n).copied().unwrap_or(false)) && a.vehicle.as_ref().map_or(true, |n| loaded_vehicles.get(n).copied().unwrap_or(false)); if !loaded { dropped = dropped.saturating_add(a.count); } loaded }); dropped }

pub fn merge_same(archetypes: Vec<DesiredArchetype>) -> Vec<DesiredArchetype> { let mut out = Vec::new(); for a in archetypes { if let Some(existing) = out.iter_mut().find(|x: &&mut DesiredArchetype| x.kind == a.kind && x.faction == a.faction && x.group.eq_ignore_ascii_case(&a.group) && x.character == a.character && x.vehicle == a.vehicle) { existing.count = existing.count.saturating_add(a.count); existing.chance = existing.chance.max(a.chance); existing.priority = existing.priority.max(a.priority); } else { out.push(a); } } out }

pub fn prioritize(mut archetypes: Vec<DesiredArchetype>) -> Vec<DesiredArchetype> { archetypes.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| b.count.cmp(&a.count)).then_with(|| a.group.cmp(&b.group))); archetypes }

pub fn split_count(count: u32, slots: usize) -> Vec<u32> { if slots == 0 { return Vec::new(); } let base = count / slots as u32; let remainder = count % slots as u32; (0..slots).map(|i| base + u32::from(i < remainder as usize)).collect() }

#[derive(Clone, Debug, Default)]
pub struct SelectionReport { pub selected: u32, pub dropped_unloaded: u32, pub dropped_cap: u32, pub groups: usize, pub factions: HashMap<Faction, u32> }

impl SelectionReport { pub fn from(archetypes: &[DesiredArchetype], dropped_unloaded: u32, dropped_cap: u32) -> Self { let mut factions = HashMap::new(); let mut groups = std::collections::HashSet::new(); for a in archetypes { *factions.entry(a.faction).or_default() += a.count; groups.insert(a.group.to_ascii_lowercase()); } Self { selected: archetypes.iter().map(|a| a.count).sum(), dropped_unloaded, dropped_cap, groups: groups.len(), factions } } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn weighted_edges_are_stable() { let mut b = WeightedBag::new(); b.push("a", 1.0); b.push("b", 3.0); assert_eq!(b.choose(0.0), Some("a")); assert_eq!(b.choose(0.99), Some("b")); }
    #[test] fn cursor_is_reproducible() { let mut a = SelectionCursor::new(7); let mut b = SelectionCursor::new(7); assert_eq!(a.next_u64(), b.next_u64()); assert_eq!(a.next_u64(), b.next_u64()); }
    #[test] fn split_preserves_count() { assert_eq!(split_count(11, 3).iter().sum::<u32>(), 11); }
    #[test] fn merge_combines_resources() { let a = DesiredArchetype { group: "x".into(), count: 2, ..Default::default() }; let b = DesiredArchetype { group: "x".into(), count: 3, ..Default::default() }; assert_eq!(merge_same(vec![a, b])[0].count, 5); }
    #[test] fn faction_cap_is_applied() { let mut a = vec![DesiredArchetype { faction: Faction::Police, count: 9, ..Default::default() }]; let mut l = HashMap::new(); l.insert(Faction::Police, 4); assert_eq!(cap_by_faction(&mut a, &l), 4); }
    #[test] fn unloaded_is_removed() { let mut a = vec![DesiredArchetype { character: Some("missing".into()), count: 3, ..Default::default() }]; let dropped = strip_unloaded(&mut a, &HashMap::new(), &HashMap::new()); assert_eq!(dropped, 3); assert!(a.is_empty()); }
}
