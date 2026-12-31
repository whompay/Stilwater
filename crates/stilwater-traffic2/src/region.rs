// SPDX-License-Identifier: Apache-2.0
//! Spatial population-region helpers.

use glam::Vec3;
use crate::{PopulationData, SpawnRegion, TimeBand};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinateSpace { Engine, Game }

pub fn game_to_engine(p: Vec3) -> Vec3 { Vec3::new(-p.x, p.y, p.z) }
pub fn engine_to_game(p: Vec3) -> Vec3 { game_to_engine(p) }

#[derive(Clone, Debug, Default)]
pub struct RegionIndex { pub regions: Vec<SpawnRegion> }

impl RegionIndex {
    pub fn new(regions: Vec<SpawnRegion>) -> Self { let mut out = Self { regions }; out.retain_valid(); out }
    pub fn retain_valid(&mut self) { self.regions.retain(|r| r.name.len() <= 512 && r.min.is_finite() && r.max.is_finite() && r.max.cmpge(r.min).all()); }
    pub fn add(&mut self, region: SpawnRegion) -> bool { if region.name.is_empty() || !region.min.is_finite() || !region.max.is_finite() || !region.max.cmpge(region.min).all() || self.regions.len() >= 8192 { return false; } self.regions.push(region); true }
    pub fn containing(&self, p: Vec3) -> Option<&SpawnRegion> { self.regions.iter().filter(|r| r.contains(p)).min_by(|a, b| volume(a).total_cmp(&volume(b))) }
    pub fn nearest(&self, p: Vec3) -> Option<&SpawnRegion> { self.regions.iter().filter(|r| r.min.is_finite() && r.max.is_finite()).min_by(|a, b| center(a).distance_squared(p).total_cmp(&center(b).distance_squared(p))) }
    pub fn in_radius(&self, p: Vec3, radius: f32) -> Vec<&SpawnRegion> { let r2 = radius.max(0.0).powi(2); self.regions.iter().filter(|r| center(r).distance_squared(p) <= r2).collect() }
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> { let first = self.regions.first()?; let mut min = first.min; let mut max = first.max; for r in &self.regions[1..] { min = min.min(r.min); max = max.max(r.max); } Some((min, max)) }
    pub fn caps(&self, p: Vec3, band: TimeBand) -> (u32, u32) { self.containing(p).map(|r| (r.cap(band, true), r.cap(band, false))).unwrap_or((0, 0)) }
    pub fn names(&self) -> impl Iterator<Item = &str> { self.regions.iter().map(|r| r.name.as_str()) }
    pub fn merge(&mut self, other: Self) { for r in other.regions { if !self.regions.iter().any(|x| x.name.eq_ignore_ascii_case(&r.name)) { let _ = self.add(r); } } }
}

pub fn regions_from_cts(text: &str, space: CoordinateSpace) -> Vec<SpawnRegion> { let mut out = Vec::new(); let mut current = SpawnRegion::default(); let mut active = false; let mut night = false; for raw in text.lines().take(100_000) { let line = raw.trim(); if line.is_empty() || line.starts_with('#') { continue; } if line.starts_with("$Spawn Name") { if active && !current.name.is_empty() { finish_region(&mut out, current, space); } current = SpawnRegion { name: value(line), ..Default::default() }; active = true; night = false; continue; } if !active { continue; } let Some((key, val)) = line.split_once(':') else { continue; }; let key = key.trim(); let val = val.trim(); match key.to_ascii_lowercase().as_str() { "$navpoint" => {}, "$minimum" => current.min = parse_vec3(val).unwrap_or(current.min), "$maximum" => current.max = parse_vec3(val).unwrap_or(current.max), "$category" => current.category = trim_quote(val), "$district" => current.district = trim_quote(val), "$neighborhood" | "$hood" => current.neighborhood = trim_quote(val), "$time" => night = trim_quote(val).eq_ignore_ascii_case("night"), "+ped" => set_cap(&mut current, night, true, val), "+car" => set_cap(&mut current, night, false, val), _ => {} } } if active && !current.name.is_empty() { finish_region(&mut out, current, space); } out }

fn finish_region(out: &mut Vec<SpawnRegion>, mut r: SpawnRegion, space: CoordinateSpace) { if space == CoordinateSpace::Game { let a = game_to_engine(r.min); let b = game_to_engine(r.max); r.min = a.min(b); r.max = a.max(b); } if r.min.is_finite() && r.max.is_finite() && r.max.cmpge(r.min).all() && r.name.len() <= 512 { out.push(r); } }
fn set_cap(r: &mut SpawnRegion, night: bool, ped: bool, value: &str) { let Ok(v) = value.parse::<u64>() else { return; }; let v = v.min(u32::MAX as u64) as u32; match (night, ped) { (false, true) => r.day_peds = v, (false, false) => r.day_cars = v, (true, true) => r.night_peds = v, (true, false) => r.night_cars = v } }
fn trim_quote(s: &str) -> String { s.trim().trim_matches(['"', '\'']).trim().to_owned() }
fn value(line: &str) -> String { line.split_once(':').map(|(_, v)| trim_quote(v)).unwrap_or_default() }
fn parse_vec3(s: &str) -> Option<Vec3> { let mut x = s.trim().trim_matches(['(', ')', '"', '\'']).split_whitespace().filter_map(|v| v.parse::<f32>().ok()); let p = Vec3::new(x.next()?, x.next()?, x.next()?); p.is_finite().then_some(p) }
fn center(r: &SpawnRegion) -> Vec3 { (r.min + r.max) * 0.5 }
fn volume(r: &SpawnRegion) -> f32 { let d = (r.max - r.min).abs(); d.x.max(0.001) * d.y.max(0.001) * d.z.max(0.001) }

pub fn attach_regions(data: &mut PopulationData, index: RegionIndex) { data.regions = index.regions; }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn game_x_is_mirrored() { assert_eq!(game_to_engine(Vec3::new(4.0, 2.0, 3.0)), Vec3::new(-4.0, 2.0, 3.0)); }
    #[test] fn parses_day_night_caps() { let s = "$Spawn Name: church\n$Minimum: 1 0 2\n$Maximum: 3 4 6\n$Category: Default\n$TIME: Day\n+Ped: 20\n+Car: 5\n$TIME: Night\n+Ped: 4\n+Car: 2\n"; let r = regions_from_cts(s, CoordinateSpace::Game); assert_eq!(r.len(), 1); assert_eq!(r[0].day_peds, 20); assert_eq!(r[0].night_cars, 2); assert_eq!(r[0].min.x, -3.0); }
    #[test] fn rejects_inverted_bounds() { let mut i = RegionIndex::default(); assert!(!i.add(SpawnRegion { name: "bad".into(), min: Vec3::X, max: -Vec3::X, ..Default::default() })); }
    #[test] fn smallest_containing_region_wins() { let a = SpawnRegion { name: "large".into(), min: Vec3::splat(-10.0), max: Vec3::splat(10.0), ..Default::default() }; let b = SpawnRegion { name: "small".into(), min: Vec3::splat(-1.0), max: Vec3::splat(1.0), ..Default::default() }; let i = RegionIndex::new(vec![a, b]); assert_eq!(i.containing(Vec3::ZERO).unwrap().name, "small"); }
    #[test] fn nearest_is_finite_only() { let i = RegionIndex::new(vec![SpawnRegion { name: "a".into(), min: Vec3::ZERO, max: Vec3::ONE, ..Default::default() }]); assert_eq!(i.nearest(Vec3::new(3.0, 0.0, 0.0)).unwrap().name, "a"); }
    #[test] fn radius_and_bounds_are_safe() { let i = RegionIndex::new(vec![SpawnRegion { name: "a".into(), min: Vec3::ZERO, max: Vec3::ONE, ..Default::default() }]); assert_eq!(i.in_radius(Vec3::ZERO, 0.0).len(), 0); assert!(i.bounds().is_some()); }
}
