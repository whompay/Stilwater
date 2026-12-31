// SPDX-License-Identifier: Apache-2.0
//! Retail XTBL population data and deterministic ambient selection.

use crate::error::Error;
use crate::graph::LaneKind;
use sr_tables::{Element, TableSet};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeOfDay { pub hour: f32 }

impl TimeOfDay {
    pub fn new(hour: f32) -> Self { Self { hour: if hour.is_finite() { hour.rem_euclid(24.0) } else { 12.0 } } }
    pub fn is_night(self) -> bool { self.hour < 6.0 || self.hour >= 20.0 }
    pub fn day_fraction(self) -> f32 { if self.is_night() { 0.0 } else { 1.0 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnGroupKind { Pedestrian, Vehicle, Mixed, Police, Gang, Special }

impl Default for SpawnGroupKind { fn default() -> Self { Self::Pedestrian } }

impl SpawnGroupKind {
    pub fn is_ped(self) -> bool { matches!(self, Self::Pedestrian | Self::Mixed | Self::Police | Self::Gang | Self::Special) }
    pub fn is_car(self) -> bool { matches!(self, Self::Vehicle | Self::Mixed | Self::Police | Self::Gang | Self::Special) }
}

#[derive(Clone, Debug, Default)]
pub struct SpawnGroup {
    pub name: String,
    pub category: String,
    pub kind: SpawnGroupKind,
    pub day_chance: f32,
    pub night_chance: f32,
    pub day_cap: u32,
    pub night_cap: u32,
    pub character_names: Vec<String>,
    pub vehicle_names: Vec<String>,
}

impl SpawnGroup {
    pub fn chance(self: &Self, time: TimeOfDay) -> f32 { clamp01(if time.is_night() { self.night_chance } else { self.day_chance }) }
    pub fn cap(self: &Self, time: TimeOfDay) -> usize { (if time.is_night() { self.night_cap } else { self.day_cap }) as usize }
    pub fn permits(self: &Self, kind: LaneKind) -> bool { (kind.is_car() && self.kind.is_car()) || (kind.is_pedestrian() && self.kind.is_ped()) }
}

#[derive(Clone, Debug, Default)]
pub struct PopulationCategory {
    pub name: String,
    pub day_chance: f32,
    pub night_chance: f32,
    pub car_day: f32,
    pub car_night: f32,
    pub ped_day: f32,
    pub ped_night: f32,
    pub groups: Vec<SpawnGroup>,
}

impl PopulationCategory {
    pub fn multiplier(&self, time: TimeOfDay, car: bool) -> f32 {
        clamp01(if car { if time.is_night() { self.car_night } else { self.car_day } } else { if time.is_night() { self.ped_night } else { self.ped_day } })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Neighborhood {
    pub name: String,
    pub district: String,
    pub owner: String,
    pub default_category: String,
    pub bordering: Vec<String>,
    pub pushback_groups: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DistrictPopulation {
    pub name: String,
    pub display_name: String,
    pub chunk_names: Vec<String>,
    pub neighborhoods: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct CharacterChoice {
    pub name: String,
    pub model: String,
    pub team: String,
    pub personality: String,
    pub spawn_rank: String,
}

#[derive(Clone, Debug, Default)]
pub struct VehicleChoice {
    pub name: String,
    pub group: String,
    pub max_speed: f32,
}

#[derive(Clone, Debug)]
pub struct PopulationTables {
    pub lane_speeds: HashMap<LaneKind, f32>,
    pub categories: Vec<PopulationCategory>,
    pub groups: Vec<SpawnGroup>,
    pub neighborhoods: Vec<Neighborhood>,
    pub districts: Vec<DistrictPopulation>,
    pub characters: Vec<CharacterChoice>,
    pub vehicles: Vec<VehicleChoice>,
    pub default_category: String,
}

impl Default for PopulationTables {
    fn default() -> Self {
        let mut lane_speeds = HashMap::new();
        lane_speeds.insert(LaneKind::RegularTraffic, 10.0);
        lane_speeds.insert(LaneKind::Highway, 20.0);
        lane_speeds.insert(LaneKind::Sidewalk, 1.35);
        lane_speeds.insert(LaneKind::Intersection, 8.0);
        Self { lane_speeds, categories: Vec::new(), groups: Vec::new(), neighborhoods: Vec::new(), districts: Vec::new(), characters: Vec::new(), vehicles: Vec::new(), default_category: "Default".into() }
    }
}

fn clamp01(v: f32) -> f32 { if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 } }
fn parse_f32(value: Option<&str>, default: f32) -> f32 { value.and_then(|v| v.trim().parse().ok()).filter(|v: &f32| v.is_finite()).unwrap_or(default) }
fn text(r: &Element, paths: &[&str]) -> Option<String> { paths.iter().find_map(|p| r.text_at(p).map(str::to_owned)) }
fn number(r: &Element, paths: &[&str], default: f32) -> f32 { paths.iter().find_map(|p| r.text_at(p)).map_or(default, |v| parse_f32(Some(v), default)) }
fn integer(r: &Element, paths: &[&str], default: u32) -> u32 { paths.iter().find_map(|p| r.text_at(p)).and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(default) }
fn lower(s: &str) -> String { s.to_ascii_lowercase().replace(['_', '-'], "") }

fn infer_kind(name: &str, ty: &str, has_ped: bool, has_car: bool) -> SpawnGroupKind {
    let key = format!("{} {}", lower(name), lower(ty));
    if key.contains("police") || key.contains("swat") || key.contains("fbi") { SpawnGroupKind::Police }
    else if key.contains("gang") || key.contains("carnales") || key.contains("rollers") || key.contains("vicekings") { SpawnGroupKind::Gang }
    else if has_ped && has_car { SpawnGroupKind::Mixed }
    else if has_car { SpawnGroupKind::Vehicle }
    else { SpawnGroupKind::Pedestrian }
}

fn collect_values(element: &Element, wanted: &[&str], out: &mut Vec<String>) {
    if wanted.iter().any(|name| element.name.eq_ignore_ascii_case(name)) {
        if let Some(value) = (!element.text.trim().is_empty()).then_some(element.text.trim()).filter(|v| !v.eq_ignore_ascii_case("none")) { out.push(value.to_owned()); }
        for child in &element.children { if !child.text.trim().is_empty() && child.children.is_empty() { out.push(child.text.trim().to_owned()); } }
    }
    for child in &element.children { collect_values(child, wanted, out); }
}

fn parse_group(record: &Element, category: &str, fallback_name: &str) -> SpawnGroup {
    let name = text(record, &["Name", "Group/Name"]).unwrap_or_else(|| fallback_name.to_owned());
    let ty = text(record, &["Type", "Group/Type", "Spawn_Type"]).unwrap_or_default();
    let day_chance = number(record, &["DayChance", "Day_Chance", "Chance/Day"], 1.0);
    let night_chance = number(record, &["NightChance", "Night_Chance", "Chance/Night"], day_chance);
    let day_cap = integer(record, &["DayCap", "Day_Cap", "Cap/Day"], 8);
    let night_cap = integer(record, &["NightCap", "Night_Cap", "Cap/Night"], day_cap);
    let mut character_names = Vec::new(); collect_values(record, &["Character", "Character_Name", "CharacterName"], &mut character_names);
    let mut vehicle_names = Vec::new(); collect_values(record, &["Vehicle", "Vehicle_Name", "VehicleName"], &mut vehicle_names);
    character_names.sort_unstable(); character_names.dedup(); vehicle_names.sort_unstable(); vehicle_names.dedup();
    let kind = infer_kind(&name, &ty, !character_names.is_empty(), !vehicle_names.is_empty());
    SpawnGroup { name, category: category.to_owned(), kind, day_chance: clamp01(day_chance), night_chance: clamp01(night_chance), day_cap, night_cap, character_names, vehicle_names }
}

fn parse_categories(table: &sr_tables::Table, out: &mut PopulationTables) {
    for record in table.records() {
        let name = record.text_at("Name").unwrap_or("Default").to_owned();
        let mut category = PopulationCategory { name: name.clone(), day_chance: number(record, &["DayChance"], 1.0), night_chance: number(record, &["NightChance"], 1.0), car_day: number(record, &["CarDay", "CarDayChance"], 1.0), car_night: number(record, &["CarNight", "CarNightChance"], 0.5), ped_day: number(record, &["PedDay", "PedDayChance"], 1.0), ped_night: number(record, &["PedNight", "PedNightChance"], 0.5), groups: Vec::new() };
        if let Some(groups) = record.path("Groups") { for group in groups.children_named("Group") { category.groups.push(parse_group(group, &name, &name)); } }
        if category.groups.is_empty() { for group in record.children_named("Group") { category.groups.push(parse_group(group, &name, &name)); } }
        out.groups.extend(category.groups.clone()); out.categories.push(category);
    }
}

fn parse_standalone_groups(table: &sr_tables::Table, out: &mut PopulationTables) {
    for record in table.records() {
        let name = record.text_at("Name").unwrap_or("Ambient group").to_owned();
        let category = text(record, &["Category", "Spawn_Category", "SpawnCategory"]).unwrap_or_else(|| out.default_category.clone());
        let group = parse_group(record, &category, &name);
        if !out.groups.iter().any(|g| g.name.eq_ignore_ascii_case(&group.name) && g.category.eq_ignore_ascii_case(&group.category)) { out.groups.push(group.clone()); }
        if let Some(c) = out.categories.iter_mut().find(|c| c.name.eq_ignore_ascii_case(&category)) { if !c.groups.iter().any(|g| g.name.eq_ignore_ascii_case(&group.name)) { c.groups.push(group); } }
    }
}

impl PopulationTables {
    pub fn from_tables(tables: &TableSet) -> Result<Self, Error> {
        let mut out = Self::default();
        if let Ok(t) = tables.get("traffic_lanes") {
            for r in t.records() {
                let name = r.text_at("Name").unwrap_or(""); let key = lower(name);
                let kind = if key.contains("highway") { LaneKind::Highway } else if key.contains("sidewalk") { LaneKind::Sidewalk } else { LaneKind::RegularTraffic };
                let speed = number(r, &["Speed", "Speed_MPS", "MetersPerSecond", "Maximum_Speed"], if kind == LaneKind::Highway { 20.0 } else if kind == LaneKind::Sidewalk { 1.35 } else { 10.0 });
                if speed > 0.0 { out.lane_speeds.insert(kind, speed); }
            }
        }
        if let Ok(t) = tables.get("spawn_info_categories") { parse_categories(&t, &mut out); }
        if let Ok(t) = tables.get("spawn_info_groups") { parse_standalone_groups(&t, &mut out); }
        if let Ok(t) = tables.get("neighborhoods") {
            for r in t.records() {
                let mut bordering = Vec::new(); collect_values(r, &["bordering_hood"], &mut bordering);
                let mut pushback = Vec::new(); collect_values(r, &["SpawnGroupName"], &mut pushback);
                out.neighborhoods.push(Neighborhood { name: r.text_at("Name").unwrap_or("").to_owned(), district: text(r, &["District"]).unwrap_or_default(), owner: text(r, &["Owner"]).unwrap_or_default(), default_category: text(r, &["Default_Spawn_Category"]).unwrap_or_else(|| out.default_category.clone()), bordering, pushback_groups: pushback });
            }
        }
        if let Ok(t) = tables.get("districts") { for r in t.records() { out.districts.push(DistrictPopulation { name: r.text_at("Name").unwrap_or("").to_owned(), display_name: text(r, &["DisplayName", "Display_Name"]).unwrap_or_default(), ..DistrictPopulation::default() }); } }
        if let Ok(t) = tables.get("debug_chunk_browser") {
            for record in t.records() {
                let name = record.text_at("Name").unwrap_or("").to_owned(); let mut chunks = Vec::new(); collect_values(record, &["Filename", "Chunk"], &mut chunks); chunks.sort_unstable(); chunks.dedup();
                if let Some(d) = out.districts.iter_mut().find(|d| d.name.eq_ignore_ascii_case(&name)) { d.chunk_names = chunks; }
            }
        }
        if let Ok(t) = tables.get("character") { for r in t.records() { out.characters.push(CharacterChoice { name: r.text_at("Name").unwrap_or("").to_owned(), model: text(r, &["Model/Filename"]).unwrap_or_default(), team: text(r, &["Team"]).unwrap_or_default(), personality: text(r, &["AI_Personality"]).unwrap_or_default(), spawn_rank: text(r, &["Spawn_Info_Rank"]).unwrap_or_default() }); } }
        if let Ok(v) = sr_tables::views::Vehicle::from_tables(tables) { for vehicle in v { out.vehicles.push(VehicleChoice { name: vehicle.name, group: vehicle.group, max_speed: vehicle.max_speed.unwrap_or(10.0).max(0.1) }); } }
        if out.categories.iter().all(|c| !c.name.eq_ignore_ascii_case("Default")) && !out.categories.is_empty() { out.default_category = out.categories[0].name.clone(); }
        if out.categories.is_empty() { out.categories.push(PopulationCategory { name: out.default_category.clone(), ..PopulationCategory::default() }); }
        if out.groups.is_empty() { out.groups.push(SpawnGroup { name: "Default pedestrian".into(), category: out.default_category.clone(), kind: SpawnGroupKind::Pedestrian, ..SpawnGroup::default() }); out.groups.push(SpawnGroup { name: "Default traffic".into(), category: out.default_category.clone(), kind: SpawnGroupKind::Vehicle, ..SpawnGroup::default() }); }
        Ok(out)
    }

    pub fn lane_speed(&self, kind: LaneKind) -> f32 { self.lane_speeds.get(&kind).copied().unwrap_or_else(|| if kind == LaneKind::Highway { 20.0 } else if kind.is_pedestrian() { 1.35 } else { 10.0 }) }
    pub fn category(&self, name: &str) -> Option<&PopulationCategory> { self.categories.iter().find(|c| c.name.eq_ignore_ascii_case(name)) }
    pub fn neighborhood(&self, name: &str) -> Option<&Neighborhood> { self.neighborhoods.iter().find(|n| n.name.eq_ignore_ascii_case(name)) }
    pub fn category_for(&self, district: Option<&str>, neighborhood: Option<&str>) -> &str {
        if let Some(hood) = neighborhood.and_then(|n| self.neighborhood(n)) { return if hood.default_category.is_empty() { &self.default_category } else { &hood.default_category }; }
        if let Some(district) = district.and_then(|d| self.districts.iter().find(|x| x.name.eq_ignore_ascii_case(d))) { if let Some(n) = district.neighborhoods.first().and_then(|n| self.neighborhood(n)) { return &n.default_category; } }
        &self.default_category
    }
    pub fn groups_for(&self, category: &str, time: TimeOfDay, lane: LaneKind) -> impl Iterator<Item = &SpawnGroup> { self.groups.iter().filter(move |g| g.category.eq_ignore_ascii_case(category) && g.permits(lane) && g.chance(time) > 0.0 && g.cap(time) > 0) }
    pub fn choose_group<'a>(&'a self, category: &str, time: TimeOfDay, lane: LaneKind, rng: &mut u64) -> Option<&'a SpawnGroup> {
        let mut candidates = self.groups_for(category, time, lane).collect::<Vec<_>>(); if candidates.is_empty() { candidates = self.groups.iter().filter(|g| g.permits(lane) && g.cap(time) > 0).collect(); }
        let total: f32 = candidates.iter().map(|g| g.chance(time)).sum(); if total <= 0.0 { return candidates.first().copied(); }
        let pick = next_unit(rng) * total; let mut cursor = 0.0; for group in candidates { cursor += group.chance(time); if pick <= cursor { return Some(group); } } None
    }
    pub fn select_character<'a>(&'a self, group: &SpawnGroup, rng: &mut u64) -> Option<&'a CharacterChoice> {
        if group.character_names.is_empty() { return self.characters.first(); }
        let name = &group.character_names[(next_u64(rng) as usize) % group.character_names.len()]; self.characters.iter().find(|c| c.name.eq_ignore_ascii_case(name)).or_else(|| self.characters.first())
    }
    pub fn select_vehicle<'a>(&'a self, group: &SpawnGroup, rng: &mut u64) -> Option<&'a VehicleChoice> {
        if group.vehicle_names.is_empty() { return self.vehicles.first(); }
        let name = &group.vehicle_names[(next_u64(rng) as usize) % group.vehicle_names.len()]; self.vehicles.iter().find(|v| v.name.eq_ignore_ascii_case(name)).or_else(|| self.vehicles.first())
    }
    pub fn category_names(&self) -> impl Iterator<Item=&str> { self.categories.iter().map(|c|c.name.as_str()) }
    pub fn group_names(&self) -> impl Iterator<Item=&str> { self.groups.iter().map(|g|g.name.as_str()) }
    pub fn has_category(&self, name:&str)->bool{self.category(name).is_some()}
    pub fn district_for_chunk(&self, chunk:&str)->Option<&DistrictPopulation>{self.districts.iter().find(|d|d.chunk_names.iter().any(|n|n.eq_ignore_ascii_case(chunk)))}
    pub fn groups_for_district(&self, district:&str, time:TimeOfDay, lane:LaneKind)->Vec<&SpawnGroup>{let names=self.districts.iter().find(|d|d.name.eq_ignore_ascii_case(district)).map(|d|d.neighborhoods.clone()).unwrap_or_default();let cats=names.iter().filter_map(|n|self.neighborhood(n).map(|h|h.default_category.clone())).collect::<Vec<_>>();self.groups.iter().filter(|g|cats.iter().any(|c|c.eq_ignore_ascii_case(&g.category))&&g.permits(lane)&&g.chance(time)>0.0).collect()}
}

pub(crate) fn next_u64(seed: &mut u64) -> u64 { *seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); *seed }
pub(crate) fn next_unit(seed: &mut u64) -> f32 { ((next_u64(seed) >> 40) as f32) / ((1u64 << 24) as f32) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn time_wraps_and_night_is_stable() { assert!(TimeOfDay::new(-1.0).is_night()); assert_eq!(TimeOfDay::new(25.0).hour, 1.0); }
    #[test] fn default_groups_are_safe() { let t=PopulationTables::default(); assert_eq!(t.lane_speed(LaneKind::Highway),20.0); }
}
