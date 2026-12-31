// SPDX-License-Identifier: Apache-2.0
//! CTS spawn-region ingestion and population budgets.
//!
//! The XTBL files name categories and groups; the quantities and local AABBs
//! are authored in CTS spawn regions. The parser accepts the retail text form
//! without depending on a CTS crate, keeps unknown lines harmless, and mirrors
//! game-space X only when the caller requests it.

use crate::error::Error;
use crate::tables::{PopulationTables, TimeOfDay};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoordinateSpace { Game, Engine }

pub fn game_to_engine(point: Vec3) -> Vec3 { Vec3::new(-point.x, point.y, point.z) }
pub fn engine_to_game(point: Vec3) -> Vec3 { game_to_engine(point) }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SpawnCap { pub peds: u32, pub cars: u32 }

impl SpawnCap {
    pub fn for_kind(self, pedestrian: bool) -> u32 { if pedestrian { self.peds } else { self.cars } }
    pub fn min(self, other: Self) -> Self { Self { peds: self.peds.min(other.peds), cars: self.cars.min(other.cars) } }
}

#[derive(Clone, Debug, Default)]
pub struct SpawnRegion {
    pub name: String,
    pub navpoint: String,
    pub min: Vec3,
    pub max: Vec3,
    pub category: String,
    pub district: Option<String>,
    pub neighborhood: Option<String>,
    pub day: SpawnCap,
    pub night: SpawnCap,
}

impl SpawnRegion {
    pub fn contains(&self, point: Vec3) -> bool { point.x >= self.min.x && point.x <= self.max.x && point.y >= self.min.y && point.y <= self.max.y && point.z >= self.min.z && point.z <= self.max.z }
    pub fn cap(&self, time: TimeOfDay) -> SpawnCap { if time.is_night() { self.night } else { self.day } }
    pub fn center(&self) -> Vec3 { (self.min + self.max) * 0.5 }
    pub fn radius(&self) -> f32 { (self.max - self.min).length() * 0.5 }
    fn convert(mut self, space: CoordinateSpace) -> Self {
        if space == CoordinateSpace::Game { let a=game_to_engine(self.min); let b=game_to_engine(self.max); self.min=a.min(b); self.max=a.max(b); }
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct SpawnRegionIndex { pub regions: Vec<SpawnRegion> }

impl SpawnRegionIndex {
    pub fn new(mut regions: Vec<SpawnRegion>) -> Self { regions.retain(|r| r.min.is_finite() && r.max.is_finite() && r.max.cmpge(r.min).all()); Self { regions } }
    pub fn parse_cts(text: &str, source_space: CoordinateSpace) -> Result<Self, Error> { Ok(Self::new(parse_cts_regions(text, source_space)?)) }
    pub fn containing(&self, point: Vec3) -> Option<&SpawnRegion> { self.regions.iter().filter(|r| r.contains(point)).min_by(|a,b| a.radius().total_cmp(&b.radius())) }
    pub fn nearest(&self, point: Vec3) -> Option<&SpawnRegion> { self.regions.iter().min_by(|a,b| a.center().distance_squared(point).total_cmp(&b.center().distance_squared(point))) }
    pub fn category_at<'a>(&'a self, point: Vec3, fallback: &'a str) -> &'a str { self.containing(point).map_or(fallback, |r| if r.category.is_empty() { fallback } else { r.category.as_str() }) }
    pub fn cap_at(&self, point: Vec3, time: TimeOfDay, pedestrian: bool) -> u32 { self.containing(point).or_else(|| self.nearest(point)).map_or(0, |r| r.cap(time).for_kind(pedestrian)) }
    pub fn total_cap(&self, time: TimeOfDay, pedestrian: bool) -> u32 { self.regions.iter().map(|r| r.cap(time).for_kind(pedestrian)).sum() }
    pub fn len(&self) -> usize { self.regions.len() }
    pub fn is_empty(&self) -> bool { self.regions.is_empty() }
    pub fn bounds(&self) -> Option<(Vec3,Vec3)> { let first=self.regions.first()?; let mut min=first.min; let mut max=first.max; for r in &self.regions[1..] { min=min.min(r.min); max=max.max(r.max); } Some((min,max)) }
    pub fn names(&self) -> impl Iterator<Item=&str> { self.regions.iter().map(|r|r.name.as_str()) }
    pub fn regions_in_radius(&self, point:Vec3, radius:f32)->impl Iterator<Item=&SpawnRegion>{let r2=radius.max(0.0).powi(2);self.regions.iter().filter(move|r|r.center().distance_squared(point)<=r2)}
}

fn parse_vec3(value: &str) -> Option<Vec3> { let values = value.trim_matches(['"', '\'', '(', ')']).split_whitespace().filter_map(|x| x.parse::<f32>().ok()).collect::<Vec<_>>(); (values.len() >= 3 && values[0].is_finite() && values[1].is_finite() && values[2].is_finite()).then(|| Vec3::new(values[0], values[1], values[2])) }
fn quoted(value: &str) -> String { value.trim().trim_matches(['"', '\'']).trim().to_owned() }
fn key_value(line: &str) -> Option<(&str, &str)> { let (key,value)=line.split_once(':').or_else(|| line.split_once('='))?; Some((key.trim(),value.trim())) }

pub fn parse_cts_regions(text: &str, source_space: CoordinateSpace) -> Result<Vec<SpawnRegion>, Error> {
    let mut regions = Vec::new(); let mut current: Option<SpawnRegion> = None; let mut night = false;
    for raw in text.lines() {
        let line = raw.trim(); if line.is_empty() || line.starts_with('#') { continue; }
        if line.starts_with("$Spawn Name") {
            if let Some(region) = current.take() { regions.push(region.convert(source_space)); }
            current=Some(SpawnRegion{name:key_value(line).map(|(_,v)|quoted(v)).unwrap_or_default(), ..SpawnRegion::default()}); night=false; continue;
        }
        let Some((key,value))=key_value(line) else {
            if let Some((kind,value))=line.split_once(':') { let cap=value.trim().parse::<u32>().unwrap_or(0); if let Some(r)=current.as_mut() { if kind.trim().eq_ignore_ascii_case("+Ped") { if night {r.night.peds=cap;} else {r.day.peds=cap;} } else if kind.trim().eq_ignore_ascii_case("+Car") { if night {r.night.cars=cap;} else {r.day.cars=cap;} } } }
            continue;
        };
        let Some(region)=current.as_mut() else { continue; };
        if key.eq_ignore_ascii_case("$Navpoint") { region.navpoint=quoted(value); }
        else if key.eq_ignore_ascii_case("$Minimum") { if let Some(v)=parse_vec3(value){ region.min=v; } }
        else if key.eq_ignore_ascii_case("$Maximum") { if let Some(v)=parse_vec3(value){ region.max=v; } }
        else if key.eq_ignore_ascii_case("$Category") { region.category=quoted(value); }
        else if key.eq_ignore_ascii_case("$District") { region.district=Some(quoted(value)); }
        else if key.eq_ignore_ascii_case("$Neighborhood") || key.eq_ignore_ascii_case("$Hood") { region.neighborhood=Some(quoted(value)); }
        else if key.eq_ignore_ascii_case("$TIME") { night=quoted(value).eq_ignore_ascii_case("night"); }
        else if key.eq_ignore_ascii_case("+Ped") { let cap=value.parse().unwrap_or(0); if night {region.night.peds=cap;} else {region.day.peds=cap;} }
        else if key.eq_ignore_ascii_case("+Car") { let cap=value.parse().unwrap_or(0); if night {region.night.cars=cap;} else {region.day.cars=cap;} }
    }
    if let Some(region)=current { regions.push(region.convert(source_space)); }
    Ok(regions.into_iter().filter(|r| !r.name.is_empty() && r.max.cmpge(r.min).all()).collect())
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PopulationBudget { pub wanted_peds: f32, pub wanted_traffic: f32, pub active_peds: u32, pub active_traffic: u32, pub density: f32, pub peds_enabled: bool, pub traffic_enabled: bool }

impl PopulationBudget {
    pub fn new() -> Self { Self { density: 1.0, peds_enabled: true, traffic_enabled: true, ..Self::default() } }
    pub fn wanted_peds(&self) -> u32 { self.wanted_peds.max(0.0).round() as u32 }
    pub fn wanted_traffic(&self) -> u32 { self.wanted_traffic.max(0.0).round() as u32 }
    pub fn update(&mut self, dt: f32, ped_cap: u32, car_cap: u32, ped_multiplier: f32, car_multiplier: f32) {
        let dt=if dt.is_finite(){dt.max(0.0)}else{0.0}; let scale=self.density.clamp(0.0,2.0); let ped_target=if self.peds_enabled {ped_cap as f32*ped_multiplier.clamp(0.0,1.0)*scale}else{0.0}; let car_target=if self.traffic_enabled {car_cap as f32*car_multiplier.clamp(0.0,1.0)*scale}else{0.0};
        let smoothing = 1.0 - (-4.0 * dt).exp(); // motion13 (s13-fps_audit): rate-invariant
        self.wanted_peds += (ped_target-self.wanted_peds)*smoothing; self.wanted_traffic += (car_target-self.wanted_traffic)*smoothing; self.active_peds=self.active_peds.min(ped_cap); self.active_traffic=self.active_traffic.min(car_cap);
    }
    pub fn can_spawn_ped(&self) -> bool { self.peds_enabled && self.active_peds < self.wanted_peds() }
    pub fn can_spawn_car(&self) -> bool { self.traffic_enabled && self.active_traffic < self.wanted_traffic() }
    pub fn spawned(&mut self, pedestrian: bool) { if pedestrian {self.active_peds=self.active_peds.saturating_add(1);} else {self.active_traffic=self.active_traffic.saturating_add(1);} }
    pub fn despawned(&mut self, pedestrian: bool) { if pedestrian {self.active_peds=self.active_peds.saturating_sub(1);} else {self.active_traffic=self.active_traffic.saturating_sub(1);} }
}

pub fn region_budget(index: &SpawnRegionIndex, tables: &PopulationTables, point: Vec3, time: TimeOfDay, density: f32) -> PopulationBudget {
    let fallback=tables.default_category.as_str(); let category=index.category_at(point,fallback); let cat=tables.category(category); let ped_multiplier=cat.map_or(1.0,|c|c.multiplier(time,false)); let car_multiplier=cat.map_or(1.0,|c|c.multiplier(time,true)); let mut budget=PopulationBudget::new(); budget.density=density; budget.update(1.0,index.total_cap(time,true),index.total_cap(time,false),ped_multiplier,car_multiplier); budget
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_day_and_night_regions_and_mirrors_x() { let c="$Spawn Name: \"r\"\n$Navpoint: \"n\"\n$Minimum: 1 0 2\n$Maximum: 3 4 6\n$Category: \"Default\"\n$TIME: \"Day\"\n+Ped: 30\n+Car: 12\n$TIME: \"Night\"\n+Ped: 15\n+Car: 9\n"; let i=SpawnRegionIndex::parse_cts(c,CoordinateSpace::Game).expect("cts"); assert_eq!(i.regions[0].min.x,-3.0); assert_eq!(i.regions[0].day.peds,30); assert_eq!(i.regions[0].night.cars,9); }
    #[test]
    fn budget_converges_without_overflow() { let mut b=PopulationBudget::new(); b.update(1.0,30,12,1.0,0.5); assert!(b.wanted_peds()>0 && b.wanted_traffic()>0); }
}
