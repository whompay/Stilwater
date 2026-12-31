// SPDX-License-Identifier: Apache-2.0
//! Stateful policy helpers used around `PopulationDirector`.
//!
//! The director is intentionally pure with respect to active actors.  The exe
//! can use these small types to smooth wanted counts, account for despawns,
//! and keep police/gang response from consuming the civilian budget.  None of
//! these types owns a thread, renderer, physics world, or asset handle.

use glam::Vec3;
use std::collections::HashMap;

use crate::{Faction, PopulationPlan, PopulationQuery, SpawnKind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DensitySample { pub center: Vec3, pub radius: f32, pub weight: f32 }

impl DensitySample {
    pub fn valid(self) -> bool { self.center.is_finite() && self.radius.is_finite() && self.radius > 0.0 && self.weight.is_finite() && self.weight >= 0.0 }
    pub fn influence(self, position: Vec3) -> f32 { if !self.valid() || !position.is_finite() { return 0.0; } let distance = self.center.distance(position); (1.0 - distance / self.radius).clamp(0.0, 1.0) * self.weight }
}

#[derive(Clone, Debug)]
pub struct DensityField { pub base: f32, pub samples: Vec<DensitySample>, pub minimum: f32, pub maximum: f32 }

impl Default for DensityField { fn default() -> Self { Self { base: 1.0, samples: Vec::new(), minimum: 0.0, maximum: 2.0 } } }

impl DensityField {
    pub fn evaluate(&self, position: Vec3) -> f32 { let mut total = if self.base.is_finite() { self.base } else { 1.0 }; let mut weight = 0.0; for sample in &self.samples { if sample.valid() { let influence = sample.influence(position); total += influence; weight += influence; } } let value = if weight > 0.0 { total / (1.0 + weight * 0.5) } else { total }; if value.is_finite() { value.clamp(self.minimum.min(self.maximum), self.minimum.max(self.maximum)) } else { self.base.clamp(self.minimum.min(self.maximum), self.minimum.max(self.maximum)) } }
    pub fn add_sample(&mut self, sample: DensitySample) -> bool { if !sample.valid() || self.samples.len() >= 1024 { return false; } self.samples.push(sample); true }
    pub fn clear(&mut self) { self.samples.clear(); }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmoothedCount { pub value: f32, pub target: f32, pub rise_seconds: f32, pub fall_seconds: f32 }

impl Default for SmoothedCount { fn default() -> Self { Self { value: 0.0, target: 0.0, rise_seconds: 0.35, fall_seconds: 0.7 } } }

impl SmoothedCount {
    pub fn set_target(&mut self, target: u32) { self.target = target as f32; }
    pub fn tick(&mut self, dt: f32) -> u32 { let dt = if dt.is_finite() { dt.max(0.0).min(10.0) } else { 0.0 }; let delta = self.target - self.value; if delta.abs() < 0.001 { self.value = self.target; } else { let seconds = if delta > 0.0 { self.rise_seconds } else { self.fall_seconds }.max(0.001); let step = 1.0 - (-dt / seconds).exp(); /* motion13: rate-invariant */ self.value += delta * step; } self.value.max(0.0).round() as u32 }
    pub fn snap(&mut self, count: u32) { self.value = count as f32; self.target = count as f32; }
}

#[derive(Clone, Debug, Default)]
pub struct PopulationBudgetState { pub peds: SmoothedCount, pub cars: SmoothedCount, pub police: SmoothedCount, pub gangs: SmoothedCount, pub active: ActiveCounts, pub last_position: Option<Vec3>, pub tick: u64 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActiveCounts { pub peds: u32, pub cars: u32, pub police: u32, pub gangs: u32 }

impl ActiveCounts {
    pub fn total(&self) -> u32 { self.peds.saturating_add(self.cars) }
    pub fn add(&mut self, kind: SpawnKind, faction: Faction) { if kind.allows_ped() && !matches!(kind, SpawnKind::Vehicle) { self.peds = self.peds.saturating_add(1); } if kind.allows_vehicle() && !matches!(kind, SpawnKind::Pedestrian) { self.cars = self.cars.saturating_add(1); } if faction == Faction::Police { self.police = self.police.saturating_add(1); } else if faction.gang() { self.gangs = self.gangs.saturating_add(1); } }
    pub fn remove(&mut self, kind: SpawnKind, faction: Faction) { if kind.allows_ped() && !matches!(kind, SpawnKind::Vehicle) { self.peds = self.peds.saturating_sub(1); } if kind.allows_vehicle() && !matches!(kind, SpawnKind::Pedestrian) { self.cars = self.cars.saturating_sub(1); } if faction == Faction::Police { self.police = self.police.saturating_sub(1); } else if faction.gang() { self.gangs = self.gangs.saturating_sub(1); } }
}

impl PopulationBudgetState {
    pub fn update_targets(&mut self, plan: &PopulationPlan, query: &PopulationQuery) { let civilians_ped = plan.counts.peds.saturating_add(query.active_peds); let civilians_car = plan.counts.cars.saturating_add(query.active_cars); self.peds.set_target(civilians_ped); self.cars.set_target(civilians_car); let police = plan.special.iter().filter(|x| x.faction == Faction::Police).map(|x| x.count).sum(); let gangs = plan.special.iter().filter(|x| x.faction.gang()).map(|x| x.count).sum(); self.police.set_target(police); self.gangs.set_target(gangs); }
    pub fn tick(&mut self, dt: f32) -> DesiredBudget { self.tick = self.tick.wrapping_add(1); DesiredBudget { peds: self.peds.tick(dt), cars: self.cars.tick(dt), police: self.police.tick(dt), gangs: self.gangs.tick(dt) } }
    pub fn spawned(&mut self, kind: SpawnKind, faction: Faction) { self.active.add(kind, faction); }
    pub fn despawned(&mut self, kind: SpawnKind, faction: Faction) { self.active.remove(kind, faction); }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DesiredBudget { pub peds: u32, pub cars: u32, pub police: u32, pub gangs: u32 }

#[derive(Clone, Debug)]
pub struct SpawnLedger { entries: HashMap<u64, LedgerEntry>, next_id: u64, pub maximum_entries: usize }

#[derive(Clone, Copy, Debug)]
struct LedgerEntry { kind: SpawnKind, faction: Faction, position: Vec3, last_seen: f32, persistent: bool }

impl Default for SpawnLedger { fn default() -> Self { Self { entries: HashMap::new(), next_id: 1, maximum_entries: 512 } } }

impl SpawnLedger {
    pub fn insert(&mut self, kind: SpawnKind, faction: Faction, position: Vec3, now: f32, persistent: bool) -> Option<u64> { if self.entries.len() >= self.maximum_entries || !position.is_finite() { return None; } let id = self.next_id; self.next_id = self.next_id.wrapping_add(1).max(1); self.entries.insert(id, LedgerEntry { kind, faction, position, last_seen: now, persistent }); Some(id) }
    pub fn touch(&mut self, id: u64, position: Vec3, now: f32) -> bool { let Some(e) = self.entries.get_mut(&id) else { return false; }; if !position.is_finite() || !now.is_finite() { return false; } e.position = position; e.last_seen = now; true }
    pub fn remove(&mut self, id: u64) -> Option<(SpawnKind, Faction)> { self.entries.remove(&id).map(|e| (e.kind, e.faction)) }
    pub fn len(&self) -> usize { self.entries.len() }
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }
    pub fn count(&self, kind: SpawnKind, faction: Option<Faction>) -> u32 { self.entries.values().filter(|e| e.kind == kind && faction.map_or(true, |f| e.faction == f)).count().min(u32::MAX as usize) as u32 }
    pub fn expire(&mut self, focus: Vec3, now: f32, despawn_radius: f32, stale_seconds: f32) -> Vec<(u64, SpawnKind, Faction)> { let radius2 = despawn_radius.max(0.0).powi(2); let stale = stale_seconds.max(0.0); let mut dead = Vec::new(); for (&id, e) in &self.entries { let far = !focus.is_finite() || e.position.distance_squared(focus) > radius2; let old = now.is_finite() && e.last_seen.is_finite() && now - e.last_seen >= stale; if !e.persistent && far && old { dead.push((id, e.kind, e.faction)); } } for &(id, _, _) in &dead { self.entries.remove(&id); } dead }
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ { self.entries.keys().copied() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialRole { None, Police, Gang, Emergency, Mission }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpecialBudget { pub role: SpecialRole, pub maximum: u32, pub priority: u8, pub reserve: u32 }

impl SpecialBudget {
    pub fn available(self, active: u32) -> u32 { self.maximum.saturating_sub(active).saturating_sub(self.reserve) }
    pub fn clamp_count(self, requested: u32, active: u32) -> u32 { requested.min(self.available(active)) }
}

#[derive(Clone, Debug, Default)]
pub struct NotorietyOverlay { pub levels: HashMap<Faction, u8>, pub force_no_spawn: HashMap<Faction, bool>, pub desired_vehicles: HashMap<Faction, i32> }

impl NotorietyOverlay {
    pub fn level(&self, faction: Faction) -> u8 { self.levels.get(&faction).copied().unwrap_or(0).min(5) }
    pub fn set_level(&mut self, faction: Faction, level: u8) { self.levels.insert(faction, level.min(5)); }
    pub fn set_force_no_spawn(&mut self, faction: Faction, value: bool) { self.force_no_spawn.insert(faction, value); }
    pub fn allowed(&self, faction: Faction) -> bool { !self.force_no_spawn.get(&faction).copied().unwrap_or(false) }
    pub fn desired_vehicle_count(&self, faction: Faction) -> Option<u32> { self.desired_vehicles.get(&faction).copied().filter(|x| *x >= 0).map(|x| x as u32) }
    pub fn apply_to_query(&self, query: &mut PopulationQuery) { query.notoriety.extend(self.levels.iter().map(|(&f, &l)| (f, l))); query.notoriety.retain(|f, _| self.allowed(*f)); }
}

#[derive(Clone, Debug, Default)]
pub struct AreaBudget { pub peds_per_square_meter: f32, pub cars_per_road_meter: f32, pub max_area: f32, pub road_length: f32 }

impl AreaBudget {
    pub fn targets(&self, area: f32, density: f32) -> (u32, u32) { let area = if area.is_finite() { area.max(0.0).min(self.max_area.max(0.0)) } else { 0.0 }; let road = if self.road_length.is_finite() { self.road_length.max(0.0) } else { 0.0 }; let d = if density.is_finite() { density.clamp(0.0, 2.0) } else { 1.0 }; let p = (area * self.peds_per_square_meter.max(0.0) * d).round() as u32; let c = (road * self.cars_per_road_meter.max(0.0) * d).round() as u32; (p, c) }
}

#[derive(Clone, Debug, Default)]
pub struct DistrictStats { pub spawn_attempts: u64, pub accepted: u64, pub rejected_no_asset: u64, pub rejected_cap: u64, pub despawned: u64 }

impl DistrictStats {
    pub fn record_attempt(&mut self) { self.spawn_attempts = self.spawn_attempts.saturating_add(1); }
    pub fn record_accept(&mut self) { self.accepted = self.accepted.saturating_add(1); }
    pub fn record_no_asset(&mut self) { self.rejected_no_asset = self.rejected_no_asset.saturating_add(1); }
    pub fn record_cap(&mut self) { self.rejected_cap = self.rejected_cap.saturating_add(1); }
    pub fn record_despawn(&mut self) { self.despawned = self.despawned.saturating_add(1); }
    pub fn acceptance_rate(&self) -> f32 { if self.spawn_attempts == 0 { 0.0 } else { self.accepted as f32 / self.spawn_attempts as f32 } }
}

#[derive(Clone, Debug, Default)]
pub struct PopulationTelemetry { pub by_district: HashMap<String, DistrictStats>, pub last_plan: Option<PopulationPlan>, pub last_density: f32 }

impl PopulationTelemetry {
    pub fn district_mut(&mut self, district: Option<&str>) -> &mut DistrictStats { self.by_district.entry(district.unwrap_or("unknown").to_owned()).or_default() }
    pub fn capture(&mut self, plan: PopulationPlan) { self.last_density = plan.density; self.last_plan = Some(plan); }
    pub fn total_attempts(&self) -> u64 { self.by_district.values().map(|x| x.spawn_attempts).sum() }
    pub fn total_accepts(&self) -> u64 { self.by_district.values().map(|x| x.accepted).sum() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn density_samples_fall_off() { let s = DensitySample { center: Vec3::ZERO, radius: 10.0, weight: 1.0 }; assert!(s.influence(Vec3::ZERO) > s.influence(Vec3::new(20.0, 0.0, 0.0))); }
    #[test] fn density_rejects_bad_values() { let mut f = DensityField::default(); assert!(!f.add_sample(DensitySample { center: Vec3::NAN, radius: 1.0, weight: 1.0 })); }
    #[test] fn smooth_count_rises_and_falls() { let mut s = SmoothedCount::default(); s.set_target(10); assert!(s.tick(1.0) > 0); s.set_target(0); assert!(s.tick(1.0) < 10); }
    #[test] fn active_counts_saturate() { let mut a = ActiveCounts::default(); a.remove(SpawnKind::Pedestrian, Faction::Civilian); assert_eq!(a, ActiveCounts::default()); }
    #[test] fn ledger_expires_only_far_stale_entries() { let mut l = SpawnLedger::default(); let id = l.insert(SpawnKind::Pedestrian, Faction::Civilian, Vec3::ZERO, 0.0, false).unwrap(); assert!(l.touch(id, Vec3::ZERO, 1.0)); assert!(l.expire(Vec3::new(100.0, 0.0, 0.0), 2.0, 10.0, 0.5).len() == 1); }
    #[test] fn persistent_entries_survive() { let mut l = SpawnLedger::default(); l.insert(SpawnKind::Vehicle, Faction::Police, Vec3::ZERO, 0.0, true); assert!(l.expire(Vec3::new(100.0, 0.0, 0.0), 2.0, 10.0, 0.5).is_empty()); }
    #[test] fn special_budget_keeps_reserve() { let b = SpecialBudget { role: SpecialRole::Police, maximum: 8, priority: 1, reserve: 2 }; assert_eq!(b.clamp_count(20, 1), 5); }
    #[test] fn overlay_filters_disabled_factions() { let mut o = NotorietyOverlay::default(); o.set_level(Faction::Police, 3); o.set_force_no_spawn(Faction::Police, true); let mut q = PopulationQuery::new(Vec3::ZERO, 12.0); o.apply_to_query(&mut q); assert!(!q.notoriety.contains_key(&Faction::Police)); }
    #[test] fn area_budget_is_bounded() { let b = AreaBudget { peds_per_square_meter: 1.0, cars_per_road_meter: 1.0, max_area: 10.0, road_length: 5.0 }; assert_eq!(b.targets(100.0, 1.0), (10, 5)); }
}
