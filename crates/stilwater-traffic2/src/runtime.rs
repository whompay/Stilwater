// SPDX-License-Identifier: Apache-2.0
//! Render/AI-neutral reconciliation helpers for adopting the population plan.

use glam::Vec3;
use std::collections::HashSet;
use crate::{DesiredArchetype, Faction, PopulationPlan, SpawnKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnRequestKind { Pedestrian, Vehicle }

#[derive(Clone, Debug)]
pub struct SpawnRequest { pub kind: SpawnRequestKind, pub archetype: DesiredArchetype, pub position: Vec3, pub seed: u64 }

#[derive(Clone, Debug, Default)]
pub struct ReconcileResult { pub requests: Vec<SpawnRequest>, pub removed_ids: Vec<u64>, pub skipped_missing_archetype: u32, pub skipped_cap: u32 }

#[derive(Clone, Debug)]
pub struct ReconcilerConfig { pub maximum_requests_per_frame: usize, pub minimum_spawn_distance: f32, pub maximum_spawn_distance: f32, pub player_clearance: f32, pub avoid_duplicates: bool }

impl Default for ReconcilerConfig { fn default() -> Self { Self { maximum_requests_per_frame: 6, minimum_spawn_distance: 8.0, maximum_spawn_distance: 60.0, player_clearance: 2.0, avoid_duplicates: true } } }

#[derive(Clone, Debug, Default)]
pub struct Reconciler { pub config: ReconcilerConfig, serial: u64 }

impl Reconciler {
    pub fn new(config: ReconcilerConfig) -> Self { Self { config, serial: 1 } }
    pub fn reconcile(&mut self, plan: &PopulationPlan, player: Vec3, existing: &HashSet<String>, candidates: &[Vec3]) -> ReconcileResult {
        let mut out = ReconcileResult::default(); if !player.is_finite() { return out; }
        let mut used = existing.clone(); let max = self.config.maximum_requests_per_frame;
        for archetype in plan.archetypes.iter().chain(plan.special.iter()) { if out.requests.len() >= max { break; } if archetype.count == 0 { continue; } let Some(position) = self.pick_position(player, candidates, &mut used) else { out.skipped_cap = out.skipped_cap.saturating_add(archetype.count); continue; }; let key = archetype_key(archetype); if self.config.avoid_duplicates && !used.insert(key) { out.skipped_missing_archetype = out.skipped_missing_archetype.saturating_add(archetype.count); continue; } let kind = if archetype.vehicle.is_some() && archetype.character.is_none() { SpawnRequestKind::Vehicle } else { SpawnRequestKind::Pedestrian }; out.requests.push(SpawnRequest { kind, archetype: archetype.clone(), position, seed: self.next_seed(position) }); }
        out
    }
    fn next_seed(&mut self, p: Vec3) -> u64 { let mut x = self.serial ^ p.x.to_bits() as u64 ^ (p.y.to_bits() as u64).rotate_left(11) ^ (p.z.to_bits() as u64).rotate_left(23); self.serial = self.serial.wrapping_add(1); x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); x }
    fn pick_position(&self, player: Vec3, candidates: &[Vec3], used: &mut HashSet<String>) -> Option<Vec3> { let min2 = self.config.minimum_spawn_distance.max(self.config.player_clearance).powi(2); let max2 = self.config.maximum_spawn_distance.max(self.config.minimum_spawn_distance).powi(2); for (i, p) in candidates.iter().enumerate() { if !p.is_finite() { continue; } let d2 = p.distance_squared(player); if d2 < min2 || d2 > max2 { continue; } let marker = format!("{:.2}:{:.2}:{:.2}", p.x, p.y, p.z); if used.insert(marker) { let _ = i; return Some(*p); } } None }
}

pub fn archetype_key(a: &DesiredArchetype) -> String { format!("{}:{}:{}:{}", a.kind_name(), a.faction.name(), a.group.to_ascii_lowercase(), a.character.as_deref().or(a.vehicle.as_deref()).unwrap_or("" ).to_ascii_lowercase()) }

trait KindName { fn kind_name(&self) -> &'static str; }
impl KindName for DesiredArchetype { fn kind_name(&self) -> &'static str { match self.kind { SpawnKind::Pedestrian => "ped", SpawnKind::Vehicle => "car", SpawnKind::Mixed => "mixed", SpawnKind::Police => "police", SpawnKind::Gang => "gang", SpawnKind::Special => "special" } } }

#[derive(Clone, Debug, Default)]
pub struct PlanValidation { pub valid: bool, pub errors: Vec<String>, pub warnings: Vec<String>, pub ped_total: u32, pub car_total: u32 }

pub fn validate_plan(plan: &PopulationPlan) -> PlanValidation { let mut v = PlanValidation { valid: true, ..Default::default() }; if !plan.density.is_finite() || plan.density < 0.0 || plan.density > 2.0 { v.valid = false; v.errors.push("density outside [0,2]".into()); } for a in plan.archetypes.iter().chain(plan.special.iter()) { if a.count == 0 { v.warnings.push(format!("zero-count archetype {}", a.group)); } if !a.chance.is_finite() || a.chance < 0.0 || a.chance > 1.0 { v.valid = false; v.errors.push(format!("invalid chance in {}", a.group)); } if a.kind.allows_ped() && a.character.is_some() { v.ped_total = v.ped_total.saturating_add(a.count); } if a.kind.allows_vehicle() && a.vehicle.is_some() { v.car_total = v.car_total.saturating_add(a.count); } } if v.ped_total > plan.counts.peds.saturating_add(1000) { v.warnings.push("ped archetypes exceed requested deficit".into()); } if v.car_total > plan.counts.cars.saturating_add(1000) { v.warnings.push("vehicle archetypes exceed requested deficit".into()); } v
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnRing { pub center: Vec3, pub inner_radius: f32, pub outer_radius: f32 }

impl SpawnRing {
    pub fn contains(self, p: Vec3) -> bool { if !self.center.is_finite() || !p.is_finite() { return false; } let d2 = p.distance_squared(self.center); d2 >= self.inner_radius.max(0.0).powi(2) && d2 <= self.outer_radius.max(self.inner_radius).powi(2) }
    pub fn nearest(self, points: &[Vec3]) -> Option<Vec3> { points.iter().copied().filter(|p| self.contains(*p)).min_by(|a, b| a.distance_squared(self.center).total_cmp(&b.distance_squared(self.center))) }
    pub fn farthest(self, points: &[Vec3]) -> Option<Vec3> { points.iter().copied().filter(|p| self.contains(*p)).max_by(|a, b| a.distance_squared(self.center).total_cmp(&b.distance_squared(self.center))) }
}

#[derive(Clone, Debug, Default)]
pub struct EventCounter { pub attempted: u64, pub accepted: u64, pub rejected_distance: u64, pub rejected_duplicate: u64, pub rejected_limit: u64 }

impl EventCounter { pub fn attempt(&mut self) { self.attempted = self.attempted.saturating_add(1); } pub fn accepted(&mut self) { self.accepted = self.accepted.saturating_add(1); } pub fn reject_distance(&mut self) { self.rejected_distance = self.rejected_distance.saturating_add(1); } pub fn reject_duplicate(&mut self) { self.rejected_duplicate = self.rejected_duplicate.saturating_add(1); } pub fn reject_limit(&mut self) { self.rejected_limit = self.rejected_limit.saturating_add(1); } pub fn rate(&self) -> f32 { if self.attempted == 0 { 0.0 } else { self.accepted as f32 / self.attempted as f32 } } }

#[derive(Clone, Debug, Default)]
pub struct FactionCounts { pub civilians: u32, pub police: u32, pub carnales: u32, pub vice_kings: u32, pub rollers: u32, pub unknown: u32 }

impl FactionCounts { pub fn add(&mut self, faction: Faction, n: u32) { match faction { Faction::Civilian => self.civilians = self.civilians.saturating_add(n), Faction::Police => self.police = self.police.saturating_add(n), Faction::LosCarnales => self.carnales = self.carnales.saturating_add(n), Faction::ViceKings => self.vice_kings = self.vice_kings.saturating_add(n), Faction::Rollers => self.rollers = self.rollers.saturating_add(n), Faction::Unknown => self.unknown = self.unknown.saturating_add(n) } } pub fn total(&self) -> u32 { self.civilians.saturating_add(self.police).saturating_add(self.carnales).saturating_add(self.vice_kings).saturating_add(self.rollers).saturating_add(self.unknown) } }

pub fn faction_counts(plan: &PopulationPlan) -> FactionCounts { let mut c = FactionCounts::default(); for a in plan.archetypes.iter().chain(plan.special.iter()) { c.add(a.faction, a.count); } c }

#[cfg(test)]
mod tests {
    use super::*;
    fn plan() -> PopulationPlan { PopulationPlan { counts: crate::DesiredCounts { peds: 2, cars: 1 }, density: 1.0, archetypes: vec![DesiredArchetype { kind: SpawnKind::Pedestrian, faction: Faction::Civilian, group: "civ".into(), character: Some("ped".into()), count: 2, chance: 1.0, ..Default::default() }], ..Default::default() } }
    #[test] fn validation_accepts_normal_plan() { assert!(validate_plan(&plan()).valid); }
    #[test] fn validation_rejects_nan() { let mut p = plan(); p.density = f32::NAN; assert!(!validate_plan(&p).valid); }
    #[test] fn ring_excludes_player_clearance() { let r = SpawnRing { center: Vec3::ZERO, inner_radius: 5.0, outer_radius: 10.0 }; assert!(!r.contains(Vec3::new(1.0, 0.0, 0.0))); assert!(r.contains(Vec3::new(7.0, 0.0, 0.0))); }
    #[test] fn faction_totals_are_deterministic() { let p = plan(); assert_eq!(faction_counts(&p).civilians, 2); }
    #[test] fn reconciler_limits_requests() { let mut r = Reconciler::new(ReconcilerConfig { maximum_requests_per_frame: 1, ..Default::default() }); let points = [Vec3::new(10.0, 0.0, 0.0), Vec3::new(11.0, 0.0, 0.0)]; let out = r.reconcile(&plan(), Vec3::ZERO, &HashSet::new(), &points); assert!(out.requests.len() <= 1); }
    #[test] fn event_counter_rate_is_safe() { let mut c = EventCounter::default(); assert_eq!(c.rate(), 0.0); c.attempt(); c.accepted(); assert_eq!(c.rate(), 1.0); }
}
