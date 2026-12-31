// SPDX-License-Identifier: Apache-2.0
//! Population selection for the Saints Row ambient world.
//!
//! This module is deliberately independent of the executable.  It consumes the
//! retail XML tables as bytes, keeps the spatial decision separate from asset
//! loading, and returns a bounded plan that peds.rs and traffic can consume.
//! The parser is defensive: malformed XML, missing fields, NaNs, oversized
//! counts, and invalid UTF encodings become errors or empty records, never a
//! panic.

use glam::Vec3;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PopulationError(pub String);

impl std::fmt::Display for PopulationError { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) } }
impl std::error::Error for PopulationError {}
pub type Result<T> = std::result::Result<T, PopulationError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeBand { Day, Night }

impl Default for TimeBand { fn default() -> Self { Self::Day } }

impl TimeBand {
    pub fn at(hour: f32) -> Self { if hour.is_finite() && (6.0..20.0).contains(&hour.rem_euclid(24.0)) { Self::Day } else { Self::Night } }
    pub fn is_day(self) -> bool { matches!(self, Self::Day) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnKind { Pedestrian, Vehicle, Mixed, Police, Gang, Special }

impl Default for SpawnKind { fn default() -> Self { Self::Pedestrian } }

impl SpawnKind {
    pub fn allows_ped(self) -> bool { !matches!(self, Self::Vehicle) }
    pub fn allows_vehicle(self) -> bool { !matches!(self, Self::Pedestrian) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Faction { Civilian, Police, LosCarnales, ViceKings, Rollers, Unknown }

impl Default for Faction { fn default() -> Self { Self::Unknown } }

impl Faction {
    pub fn parse(value: &str) -> Self {
        let x = compact(value);
        if x.contains("police") || x.contains("swat") || x.contains("fbi") { Self::Police }
        else if x.contains("carnale") || x == "lc" { Self::LosCarnales }
        else if x.contains("vice") || x.contains("vk") { Self::ViceKings }
        else if x.contains("roller") || x == "wr" { Self::Rollers }
        else if x.is_empty() || x.contains("civil") || x.contains("default") { Self::Civilian }
        else { Self::Unknown }
    }
    pub fn gang(self) -> bool { matches!(self, Self::LosCarnales | Self::ViceKings | Self::Rollers) }
    pub fn name(self) -> &'static str { match self { Self::Civilian => "civilian", Self::Police => "police", Self::LosCarnales => "los_carnales", Self::ViceKings => "vice_kings", Self::Rollers => "rollers", Self::Unknown => "unknown" } }
}

#[derive(Clone, Debug, Default)]
pub struct CharacterArchetype {
    pub name: String,
    pub model: String,
    pub team: String,
    pub personality: String,
    pub spawn_rank: String,
    pub faction: Faction,
    pub weight: f32,
    pub law_enforcement: bool,
}

#[derive(Clone, Debug, Default)]
pub struct VehicleArchetype {
    pub name: String,
    pub group: String,
    pub weight: f32,
    pub maximum_speed: f32,
    pub faction: Faction,
}

#[derive(Clone, Debug, Default)]
pub struct SpawnGroup {
    pub name: String,
    pub category: String,
    pub kind: SpawnKind,
    pub day_chance: f32,
    pub night_chance: f32,
    pub day_cap: u32,
    pub night_cap: u32,
    pub characters: Vec<String>,
    pub vehicles: Vec<String>,
    pub faction: Faction,
}

impl SpawnGroup {
    pub fn chance(&self, band: TimeBand) -> f32 { clean_probability(if band.is_day() { self.day_chance } else { self.night_chance }) }
    pub fn cap(&self, band: TimeBand) -> u32 { if band.is_day() { self.day_cap } else { self.night_cap } }
    pub fn permits(&self, ped: bool) -> bool { if ped { self.kind.allows_ped() } else { self.kind.allows_vehicle() } }
}

#[derive(Clone, Debug, Default)]
pub struct PopulationCategory {
    pub name: String,
    pub day_ped_multiplier: f32,
    pub night_ped_multiplier: f32,
    pub day_car_multiplier: f32,
    pub night_car_multiplier: f32,
    pub group_names: Vec<String>,
}

impl PopulationCategory {
    pub fn multiplier(&self, band: TimeBand, ped: bool) -> f32 {
        clean_probability(if ped { if band.is_day() { self.day_ped_multiplier } else { self.night_ped_multiplier } } else if band.is_day() { self.day_car_multiplier } else { self.night_car_multiplier })
    }
}

#[derive(Clone, Debug, Default)]
pub struct NeighborhoodRule {
    pub name: String,
    pub district: String,
    pub owner: Faction,
    pub default_category: String,
    pub bordering: Vec<String>,
    pub pushback_groups: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DistrictRule {
    pub name: String,
    pub display_name: String,
    pub chunks: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct SpawnRegion {
    pub name: String,
    pub min: Vec3,
    pub max: Vec3,
    pub category: String,
    pub district: String,
    pub neighborhood: String,
    pub day_peds: u32,
    pub day_cars: u32,
    pub night_peds: u32,
    pub night_cars: u32,
}

impl SpawnRegion {
    pub fn contains(&self, p: Vec3) -> bool { p.is_finite() && p.cmpge(self.min).all() && p.cmple(self.max).all() }
    pub fn cap(&self, band: TimeBand, ped: bool) -> u32 { match (band, ped) { (TimeBand::Day, true) => self.day_peds, (TimeBand::Day, false) => self.day_cars, (TimeBand::Night, true) => self.night_peds, (TimeBand::Night, false) => self.night_cars } }
}

#[derive(Clone, Debug, Default)]
pub struct SpecialSpawnRule {
    pub name: String,
    pub faction: Faction,
    pub min_notoriety: u8,
    pub max_notoriety: u8,
    pub chance: f32,
    pub ped: String,
    pub vehicle: String,
    pub occupants: u32,
    pub vehicles: u32,
    pub cap: u32,
}

#[derive(Clone, Debug, Default)]
pub struct PopulationData {
    pub characters: Vec<CharacterArchetype>,
    pub vehicles: Vec<VehicleArchetype>,
    pub categories: Vec<PopulationCategory>,
    pub groups: Vec<SpawnGroup>,
    pub neighborhoods: Vec<NeighborhoodRule>,
    pub districts: Vec<DistrictRule>,
    pub regions: Vec<SpawnRegion>,
    pub specials: Vec<SpecialSpawnRule>,
    pub default_category: String,
}

impl PopulationData {
    pub fn empty() -> Self { Self { default_category: "Default".into(), ..Self::default() } }
    pub fn category(&self, name: &str) -> Option<&PopulationCategory> { self.categories.iter().find(|x| eq(x.name.as_str(), name)) }
    pub fn group(&self, name: &str) -> Option<&SpawnGroup> { self.groups.iter().find(|x| eq(x.name.as_str(), name)) }
    pub fn neighborhood(&self, name: &str) -> Option<&NeighborhoodRule> { self.neighborhoods.iter().find(|x| eq(x.name.as_str(), name)) }
    pub fn district_for_chunk(&self, chunk: &str) -> Option<&DistrictRule> { self.districts.iter().find(|d| d.chunks.iter().any(|c| eq(c, chunk))) }
    pub fn character(&self, name: &str) -> Option<&CharacterArchetype> { self.characters.iter().find(|x| eq(x.name.as_str(), name)) }
    pub fn vehicle(&self, name: &str) -> Option<&VehicleArchetype> { self.vehicles.iter().find(|x| eq(x.name.as_str(), name)) }
}

#[derive(Clone, Debug, Default)]
pub struct PopulationTablesBytes {
    pub character: Vec<u8>,
    pub spawn_info_groups: Vec<u8>,
    pub spawn_info_categories: Vec<u8>,
    pub neighborhoods: Vec<u8>,
    pub districts: Vec<u8>,
    pub debug_chunk_browser: Vec<u8>,
    pub special_spawns: Vec<u8>,
    pub vehicles: Vec<u8>,
}

impl PopulationData {
    /// Parse the supplied retail `.xtbl` bytes.  The bytes are passed directly
    /// to sr-tables' encoding-aware parser; no filesystem access is performed.
    pub fn from_xtbl_bytes(input: &PopulationTablesBytes) -> Result<Self> {
        let mut out = Self::empty();
        if !input.character.is_empty() { parse_characters(&mut out, parse_table(&input.character, "character")?)?; }
        if !input.vehicles.is_empty() { parse_vehicles(&mut out, parse_table(&input.vehicles, "vehicles")?)?; }
        if !input.spawn_info_categories.is_empty() { parse_categories(&mut out, parse_table(&input.spawn_info_categories, "spawn_info_categories")?)?; }
        if !input.spawn_info_groups.is_empty() { parse_groups(&mut out, parse_table(&input.spawn_info_groups, "spawn_info_groups")?)?; }
        if !input.neighborhoods.is_empty() { parse_neighborhoods(&mut out, parse_table(&input.neighborhoods, "neighborhoods")?)?; }
        if !input.districts.is_empty() { parse_districts(&mut out, parse_table(&input.districts, "districts")?)?; }
        if !input.debug_chunk_browser.is_empty() { parse_chunk_sets(&mut out, parse_table(&input.debug_chunk_browser, "debug_chunk_browser")?)?; }
        if !input.special_spawns.is_empty() { parse_specials(&mut out, parse_table(&input.special_spawns, "special_spawns")?)?; }
        link_categories(&mut out);
        Ok(out)
    }
}

#[derive(Clone, Debug, Default)]
pub struct PopulationQuery {
    pub position: Vec3,
    pub hour: f32,
    pub chunk: Option<String>,
    pub neighborhood: Option<String>,
    pub district: Option<String>,
    pub owner_override: Option<Faction>,
    pub density: f32,
    pub notoriety: HashMap<Faction, u8>,
    pub peds_enabled: bool,
    pub traffic_enabled: bool,
    pub active_peds: u32,
    pub active_cars: u32,
}

impl PopulationQuery {
    pub fn new(position: Vec3, hour: f32) -> Self { Self { position, hour, density: 1.0, peds_enabled: true, traffic_enabled: true, ..Self::default() } }
    pub fn band(&self) -> TimeBand { TimeBand::at(self.hour) }
    pub fn density(&self) -> f32 { if self.density.is_finite() { self.density.clamp(0.0, 2.0) } else { 1.0 } }
    pub fn notoriety_level(&self, faction: Faction) -> u8 { self.notoriety.get(&faction).copied().unwrap_or(0).min(5) }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesiredCounts { pub peds: u32, pub cars: u32 }

#[derive(Clone, Debug, Default)]
pub struct DesiredArchetype {
    pub kind: SpawnKind,
    pub faction: Faction,
    pub group: String,
    pub character: Option<String>,
    pub vehicle: Option<String>,
    pub count: u32,
    pub chance: f32,
    pub priority: u8,
}

#[derive(Clone, Debug, Default)]
pub struct PopulationPlan {
    pub band: TimeBand,
    pub category: String,
    pub district: Option<String>,
    pub neighborhood: Option<String>,
    pub owner: Faction,
    pub counts: DesiredCounts,
    pub archetypes: Vec<DesiredArchetype>,
    pub special: Vec<DesiredArchetype>,
    pub density: f32,
    pub warnings: Vec<String>,
}

impl PopulationPlan {
    pub fn ped_archetypes(&self) -> impl Iterator<Item = &DesiredArchetype> { self.archetypes.iter().chain(self.special.iter()).filter(|x| x.kind.allows_ped() && x.character.is_some()) }
    pub fn vehicle_archetypes(&self) -> impl Iterator<Item = &DesiredArchetype> { self.archetypes.iter().chain(self.special.iter()).filter(|x| x.kind.allows_vehicle() && x.vehicle.is_some()) }
    pub fn ped_count(&self) -> u32 { self.ped_archetypes().map(|x| x.count).sum() }
    pub fn vehicle_count(&self) -> u32 { self.vehicle_archetypes().map(|x| x.count).sum() }
}

#[derive(Clone, Debug)]
pub struct DirectorConfig {
    pub minimum_peds: u32,
    pub maximum_peds: u32,
    pub minimum_cars: u32,
    pub maximum_cars: u32,
    pub special_fraction_of_cap: f32,
    pub max_archetypes: usize,
    pub max_special_archetypes: usize,
}

impl Default for DirectorConfig {
    fn default() -> Self { Self { minimum_peds: 0, maximum_peds: 25, minimum_cars: 0, maximum_cars: 30, special_fraction_of_cap: 1.0, max_archetypes: 16, max_special_archetypes: 8 } }
}

#[derive(Clone, Debug)]
pub struct PopulationDirector { pub data: PopulationData, pub config: DirectorConfig, serial: u64 }

impl PopulationDirector {
    pub fn new(data: PopulationData) -> Self { Self { data, config: DirectorConfig::default(), serial: 1 } }
    pub fn with_config(data: PopulationData, config: DirectorConfig) -> Self { Self { data, config, serial: 1 } }
    pub fn set_serial(&mut self, serial: u64) { self.serial = serial; }
    pub fn next_serial(&mut self) -> u64 { let old = self.serial; self.serial = self.serial.wrapping_add(1); old }

    pub fn plan(&mut self, query: &PopulationQuery) -> PopulationPlan {
        let band = query.band();
        let location = self.resolve_location(query);
        let category = location.category.clone();
        let owner = query.owner_override.unwrap_or(location.owner);
        let density = query.density();
        let mut plan = PopulationPlan { band, category: category.clone(), district: location.district.clone(), neighborhood: location.neighborhood.clone(), owner, density, ..PopulationPlan::default() };
        let region_caps = self.region_caps(query.position, band);
        let cat = self.data.category(&category);
        let ped_mult = cat.map_or(1.0, |c| c.multiplier(band, true));
        let car_mult = cat.map_or(1.0, |c| c.multiplier(band, false));
        let base_peds = region_caps.0.unwrap_or_else(|| self.group_cap(&category, band, true));
        let base_cars = region_caps.1.unwrap_or_else(|| self.group_cap(&category, band, false));
        let target_peds = bounded_target(base_peds, ped_mult, density, self.config.minimum_peds, self.config.maximum_peds, query.peds_enabled);
        let target_cars = bounded_target(base_cars, car_mult, density, self.config.minimum_cars, self.config.maximum_cars, query.traffic_enabled);
        plan.counts.peds = target_peds.saturating_sub(query.active_peds);
        plan.counts.cars = target_cars.saturating_sub(query.active_cars);
        self.fill_ambient(&mut plan, query, target_peds, target_cars);
        self.fill_special(&mut plan, query, target_peds, target_cars);
        plan
    }

    fn resolve_location(&self, query: &PopulationQuery) -> Location { 
        if let Some(region) = self.data.regions.iter().filter(|r| r.contains(query.position)).min_by_key(|r| region_volume(r)) { return Location { category: nonempty(&region.category, &self.data.default_category), district: some_nonempty(&region.district), neighborhood: some_nonempty(&region.neighborhood), owner: self.owner_for(region.neighborhood.as_str()) }; }
        let district = query.district.clone().or_else(|| query.chunk.as_deref().and_then(|c| self.data.district_for_chunk(c).map(|d| d.name.clone())));
        let neighborhood = query.neighborhood.clone();
        let rule = neighborhood.as_deref().and_then(|n| self.data.neighborhood(n));
        let category = rule.map(|r| r.default_category.clone()).filter(|x| !x.is_empty()).or_else(|| neighborhood.as_deref().and_then(|n| self.data.neighborhoods.iter().find(|r| eq(&r.district, n)).map(|r| r.default_category.clone())).filter(|x| !x.is_empty())).unwrap_or_else(|| self.data.default_category.clone());
        Location { category, district, neighborhood: neighborhood.clone(), owner: query.owner_override.unwrap_or_else(|| rule.map_or(Faction::Civilian, |r| r.owner)) }
    }

    fn owner_for(&self, neighborhood: &str) -> Faction { self.data.neighborhood(neighborhood).map_or(Faction::Civilian, |n| n.owner) }
    fn region_caps(&self, p: Vec3, band: TimeBand) -> (Option<u32>, Option<u32>) { self.data.regions.iter().filter(|r| r.contains(p)).min_by_key(|r| region_volume(r)).map(|r| (Some(r.cap(band, true)), Some(r.cap(band, false)))).unwrap_or((None, None)) }
    fn group_cap(&self, category: &str, band: TimeBand, ped: bool) -> u32 { self.data.groups.iter().filter(|g| eq(&g.category, category) && g.permits(ped)).map(|g| g.cap(band)).sum::<u32>().min(255) }

    fn fill_ambient(&mut self, plan: &mut PopulationPlan, query: &PopulationQuery, target_peds: u32, target_cars: u32) {
        let groups = self.eligible_groups(&plan.category, plan.band);
        if groups.is_empty() { plan.warnings.push(format!("category '{}' has no eligible spawn groups", plan.category)); return; }
        let mut seed = mix_seed(self.serial, query.position, plan.band);
        let mut remaining_peds = target_peds;
        let mut remaining_cars = target_cars;
        let mut used = HashSet::new();
        for _ in 0..self.config.max_archetypes.max(1) {
            if remaining_peds == 0 && remaining_cars == 0 { break; }
            let Some(group) = weighted_group(&groups, plan.band, &mut seed, remaining_peds > 0, remaining_cars > 0) else { break; };
            if !used.insert(group.name.to_ascii_lowercase()) { continue; }
            let want_ped = remaining_peds > 0 && group.permits(true);
            let want_car = remaining_cars > 0 && group.permits(false);
            let cap = group.cap(plan.band).max(1);
            let count = cap.min(if want_ped { remaining_peds } else { remaining_cars });
            let choice = if want_ped { choose_character(&self.data, group, &mut seed) } else { None };
            let vehicle = if want_car { choose_vehicle(&self.data, group, &mut seed) } else { None };
            if want_ped && choice.is_some() { let n = count.min(remaining_peds); plan.archetypes.push(DesiredArchetype { kind: group.kind, faction: faction_of_group(group), group: group.name.clone(), character: choice, vehicle: None, count: n, chance: group.chance(plan.band), priority: 0 }); remaining_peds -= n; }
            if want_car && vehicle.is_some() && plan.archetypes.len() < self.config.max_archetypes { let n = count.min(remaining_cars); plan.archetypes.push(DesiredArchetype { kind: group.kind, faction: faction_of_group(group), group: group.name.clone(), character: None, vehicle, count: n, chance: group.chance(plan.band), priority: 0 }); remaining_cars -= n; }
        }
        plan.counts.peds = target_peds.saturating_sub(query.active_peds).min(remaining_peds.saturating_add(target_peds.saturating_sub(query.active_peds).saturating_sub(remaining_peds)));
        plan.counts.cars = target_cars.saturating_sub(query.active_cars);
    }

    fn eligible_groups<'a>(&'a self, category: &str, band: TimeBand) -> Vec<&'a SpawnGroup> { let mut a: Vec<_> = self.data.groups.iter().filter(|g| eq(&g.category, category) && g.chance(band) > 0.0 && g.cap(band) > 0).collect(); if a.is_empty() { a = self.data.groups.iter().filter(|g| g.chance(band) > 0.0 && g.cap(band) > 0).collect(); } a }

    fn fill_special(&self, plan: &mut PopulationPlan, query: &PopulationQuery, target_peds: u32, target_cars: u32) {
        let mut seed = mix_seed(self.serial ^ 0x9e3779b97f4a7c15, query.position, plan.band);
        for rule in self.data.specials.iter().filter(|s| s.chance > 0.0 && s.faction != Faction::Civilian) {
            let level = query.notoriety_level(rule.faction);
            if level < rule.min_notoriety || level > rule.max_notoriety || !roll(&mut seed, rule.chance) { continue; }
            if rule.faction == Faction::Police && level == 0 { continue; }
            let peds = rule.occupants.min(rule.cap.max(1)).min(target_peds);
            let cars = rule.vehicles.min(target_cars);
            if peds == 0 && cars == 0 { continue; }
            plan.special.push(DesiredArchetype { kind: if rule.faction == Faction::Police { SpawnKind::Police } else { SpawnKind::Gang }, faction: rule.faction, group: rule.name.clone(), character: (!rule.ped.is_empty()).then(|| rule.ped.clone()), vehicle: (!rule.vehicle.is_empty()).then(|| rule.vehicle.clone()), count: peds.max(cars), chance: rule.chance, priority: 10 });
            if plan.special.len() >= self.config.max_special_archetypes { break; }
        }
    }
}

#[derive(Clone, Debug)]
struct Location { category: String, district: Option<String>, neighborhood: Option<String>, owner: Faction }

fn bounded_target(cap: u32, multiplier: f32, density: f32, minimum: u32, maximum: u32, enabled: bool) -> u32 { if !enabled { return 0; } let value = (cap as f32 * clean_probability(multiplier) * density.clamp(0.0, 2.0)).round(); (if value.is_finite() { value.max(minimum as f32) } else { minimum as f32 }).min(maximum) as u32 }
fn region_volume(r: &SpawnRegion) -> u64 { let d = (r.max - r.min).abs(); ((d.x.max(1.0) * d.y.max(1.0) * d.z.max(1.0)).min(u32::MAX as f32)) as u64 }
fn faction_of_group(g: &SpawnGroup) -> Faction { if g.faction != Faction::Unknown { g.faction } else { Faction::parse(&g.name) } }
fn clean_probability(v: f32) -> f32 { if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 } }
fn compact(s: &str) -> String { s.chars().filter(|c| c.is_ascii_alphanumeric()).flat_map(|c| c.to_lowercase()).collect() }
fn eq(a: &str, b: &str) -> bool { a.eq_ignore_ascii_case(b) || compact(a) == compact(b) }
fn nonempty(a: &str, fallback: &str) -> String { if a.trim().is_empty() { fallback.to_owned() } else { a.trim().to_owned() } }
fn some_nonempty(a: &str) -> Option<String> { (!a.trim().is_empty()).then(|| a.trim().to_owned()) }
fn next_u64(x: &mut u64) -> u64 { *x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); *x }
fn unit(x: &mut u64) -> f32 { (next_u64(x) >> 40) as f32 / (1u64 << 24) as f32 }
fn roll(x: &mut u64, chance: f32) -> bool { unit(x) < clean_probability(chance) }
fn mix_seed(serial: u64, p: Vec3, band: TimeBand) -> u64 { let mut x = serial ^ if band.is_day() { 0x444159 } else { 0x4e49474854 }; for v in [p.x.to_bits() as u64, p.y.to_bits() as u64, p.z.to_bits() as u64] { x ^= v.wrapping_add(0x9e3779b97f4a7c15).rotate_left(17); x = x.wrapping_mul(0xbf58476d1ce4e5b9); } x }
fn weighted_group<'a>(groups: &[&'a SpawnGroup], band: TimeBand, seed: &mut u64, ped: bool, car: bool) -> Option<&'a SpawnGroup> { let a: Vec<_> = groups.iter().copied().filter(|g| (ped && g.permits(true)) || (car && g.permits(false))).collect(); let total: f32 = a.iter().map(|g| g.chance(band)).sum(); if total <= 0.0 { return a.first().copied(); } let pick = unit(seed) * total; let mut cursor = 0.0; for g in a { cursor += g.chance(band); if pick <= cursor { return Some(g); } } None }
fn choose_character(data: &PopulationData, group: &SpawnGroup, seed: &mut u64) -> Option<String> { if group.characters.is_empty() { return data.characters.iter().find(|c| c.faction == faction_of_group(group) || c.faction == Faction::Civilian).map(|c| c.name.clone()); } let n = (unit(seed) * group.characters.len() as f32) as usize; let name = group.characters.get(n.min(group.characters.len() - 1))?; data.character(name).map(|c| c.name.clone()).or_else(|| Some(name.clone())) }
fn choose_vehicle(data: &PopulationData, group: &SpawnGroup, seed: &mut u64) -> Option<String> { if group.vehicles.is_empty() { return data.vehicles.iter().find(|v| v.faction == faction_of_group(group) || v.faction == Faction::Civilian).map(|v| v.name.clone()); } let n = (unit(seed) * group.vehicles.len() as f32) as usize; let name = group.vehicles.get(n.min(group.vehicles.len() - 1))?; data.vehicle(name).map(|v| v.name.clone()).or_else(|| Some(name.clone())) }

// ---- XML extraction -----------------------------------------------------

fn parse_table(bytes: &[u8], label: &str) -> Result<sr_tables::xml::Element> { sr_tables::xml::parse_bytes(bytes).map(|(e, _)| e).map_err(|e| PopulationError(format!("{label}: malformed xtbl: {e:?}"))) }
fn text(e: &sr_tables::xml::Element, paths: &[&str]) -> Option<String> { paths.iter().find_map(|p| e.text_at(p).map(str::trim).filter(|x| !x.is_empty()).map(str::to_owned)) }
fn f32v(e: &sr_tables::xml::Element, paths: &[&str], fallback: f32) -> f32 { paths.iter().find_map(|p| e.text_at(p)).and_then(|x| x.trim().parse::<f32>().ok()).filter(|x| x.is_finite()).unwrap_or(fallback) }
fn u32v(e: &sr_tables::xml::Element, paths: &[&str], fallback: u32) -> u32 { paths.iter().find_map(|p| e.text_at(p)).and_then(|x| x.trim().parse::<u64>().ok()).map(|x| x.min(u32::MAX as u64) as u32).unwrap_or(fallback) }
fn list(e: &sr_tables::xml::Element, names: &[&str]) -> Vec<String> { let mut out = Vec::new(); collect(e, names, &mut out); out.sort_unstable(); out.dedup(); out }
fn collect(e: &sr_tables::xml::Element, names: &[&str], out: &mut Vec<String>) { if names.iter().any(|n| e.name.eq_ignore_ascii_case(n)) && !e.text.trim().is_empty() { out.push(e.text.trim().to_owned()); } for child in &e.children { collect(child, names, out); } }
fn parse_characters(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("Character").into_iter().chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_default(); if name.is_empty() { continue; } let team = text(r, &["Team"]).unwrap_or_default(); let law = compact(&team).contains("police") || compact(&team).contains("law"); out.characters.push(CharacterArchetype { name: name.clone(), model: text(r, &["Model/Filename", "Model"]).unwrap_or_default(), team: team.clone(), personality: text(r, &["AI_Personality"]).unwrap_or_default(), spawn_rank: text(r, &["Spawn_Info_Rank"]).unwrap_or_default(), faction: if law { Faction::Police } else { Faction::parse(&team) }, weight: 1.0, law_enforcement: law }); } Ok(()) }
fn parse_vehicles(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("Vehicle").into_iter().chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_default(); if name.is_empty() { continue; } let group = text(r, &["Group"]).unwrap_or_default(); out.vehicles.push(VehicleArchetype { name, group: group.clone(), weight: 1.0, maximum_speed: f32v(r, &["Maximum_Speed", "MaximumSpeed"], 10.0).max(0.1), faction: Faction::parse(&group) }); } Ok(()) }
fn parse_categories(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("Category").into_iter().chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_else(|| "Default".into()); let mut c = PopulationCategory { name, day_ped_multiplier: f32v(r, &["PedDay", "Ped_Day", "PedDayChance"], 1.0), night_ped_multiplier: f32v(r, &["PedNight", "Ped_Night", "PedNightChance"], 0.5), day_car_multiplier: f32v(r, &["CarDay", "Car_Day", "CarDayChance"], 1.0), night_car_multiplier: f32v(r, &["CarNight", "Car_Night", "CarNightChance"], 0.5), ..PopulationCategory::default() }; c.group_names = list(r, &["Group", "Group_Name", "SpawnGroup"]); out.categories.push(c); } Ok(()) }
fn parse_groups(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("Group").into_iter().chain(root.children_named("SpawnInfoGroup")).chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_default(); if name.is_empty() { continue; } let category = text(r, &["Category", "Spawn_Category", "SpawnCategory"]).unwrap_or_else(|| out.default_category.clone()); let ty = text(r, &["Type", "Spawn_Type"]).unwrap_or_default(); let chars = list(r, &["Character", "Character_Name", "CharacterName"]); let vehicles = list(r, &["Vehicle", "Vehicle_Name", "VehicleName"]); let faction = Faction::parse(&format!("{name} {ty}")); let kind = if !chars.is_empty() && !vehicles.is_empty() { SpawnKind::Mixed } else if !vehicles.is_empty() { SpawnKind::Vehicle } else if faction == Faction::Police { SpawnKind::Police } else if faction.gang() { SpawnKind::Gang } else { SpawnKind::Pedestrian }; out.groups.push(SpawnGroup { name, category, kind, day_chance: clean_probability(f32v(r, &["DayChance", "Day_Chance", "Chance/Day"], 1.0)), night_chance: clean_probability(f32v(r, &["NightChance", "Night_Chance", "Chance/Night"], 1.0)), day_cap: u32v(r, &["DayCap", "Day_Cap", "Cap/Day"], 8), night_cap: u32v(r, &["NightCap", "Night_Cap", "Cap/Night"], 8), characters: chars, vehicles, faction }); } Ok(()) }
fn parse_neighborhoods(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("Neighborhood").into_iter().chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_default(); if name.is_empty() { continue; } out.neighborhoods.push(NeighborhoodRule { name: name.clone(), district: text(r, &["District"]).unwrap_or_default(), owner: Faction::parse(&text(r, &["Owner"]).unwrap_or_default()), default_category: text(r, &["Default_Spawn_Category", "DefaultSpawnCategory"]).unwrap_or_default(), bordering: list(r, &["bordering_hood", "Bordering_Hood", "BorderingHood"]), pushback_groups: list(r, &["SpawnGroupName", "PushbackSpawnGroup"]), }); } Ok(()) }
fn parse_districts(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("District").into_iter().chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_default(); if !name.is_empty() { out.districts.push(DistrictRule { name, display_name: text(r, &["DisplayName", "Display_Name"]).unwrap_or_default(), ..DistrictRule::default() }); } } Ok(()) }
fn parse_chunk_sets(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("ChunkSet").into_iter().chain(root.children_named("Record")) { let name = text(r, &["Name", "District"]).unwrap_or_default(); if name.is_empty() { continue; } let chunks = list(r, &["Filename", "Chunk", "ChunkName"]); if let Some(d) = out.districts.iter_mut().find(|d| eq(&d.name, &name)) { d.chunks = chunks; } else { out.districts.push(DistrictRule { name, chunks, ..DistrictRule::default() }); } } Ok(()) }
fn parse_specials(out: &mut PopulationData, root: sr_tables::xml::Element) -> Result<()> { for r in root.children_named("Spawn").into_iter().chain(root.children_named("SpecialSpawn")).chain(root.children_named("Record")) { let name = text(r, &["Name"]).unwrap_or_default(); if name.is_empty() { continue; } let faction = Faction::parse(&format!("{} {}", name, text(r, &["Faction", "Team"]).unwrap_or_default())); out.specials.push(SpecialSpawnRule { name, faction, min_notoriety: u32v(r, &["Min_Level", "MinNotoriety", "Level"], 1).min(5) as u8, max_notoriety: u32v(r, &["Max_Level", "MaxNotoriety", "Level"], 5).min(5) as u8, chance: clean_probability(f32v(r, &["Chance", "Probability"], 1.0)), ped: text(r, &["Character", "NPC", "Ped"]).unwrap_or_default(), vehicle: text(r, &["Vehicle", "Car"]).unwrap_or_default(), occupants: u32v(r, &["Occupants", "NPC_Cap", "PedCap"], 1), vehicles: u32v(r, &["Vehicles", "VehicleCount", "CarCap"], 1), cap: u32v(r, &["Cap", "MaxActive"], 1) }); } Ok(()) }
fn link_categories(out: &mut PopulationData) { for c in &mut out.categories { if c.group_names.is_empty() { c.group_names = out.groups.iter().filter(|g| eq(&g.category, &c.name)).map(|g| g.name.clone()).collect(); } } if out.categories.is_empty() { out.categories.push(PopulationCategory { name: out.default_category.clone(), ..PopulationCategory::default() }); } }

// ---- compact big-endian snapshot format --------------------------------

/// Decode a small endian-explicit cache generated by the exe after XTBL load.
/// It is useful when the worker cannot retain XML.  Header: `PDIR`, version
/// u16=1, record count u16. Each record is: kind u8, flags u8, name length
/// u16, name bytes, four BE u32 values. Unknown kinds are skipped safely.
pub fn parse_be_snapshot(bytes: &[u8]) -> Result<PopulationData> { let mut c = Cursor::new(bytes); if c.take(4)? != b"PDIR" { return Err(PopulationError("population snapshot magic is not PDIR".into())); } if c.u16()? != 1 { return Err(PopulationError("unsupported population snapshot version".into())); } let count = c.u16()? as usize; if count > 4096 { return Err(PopulationError("population snapshot record count exceeds limit".into())); } let mut d = PopulationData::empty(); for _ in 0..count { let kind = c.u8()?; let flags = c.u8()?; let name = c.string()?; let a = c.u32()?; let b = c.u32()?; let x = c.u32()?; let y = c.u32()?; match kind { 1 => d.characters.push(CharacterArchetype { name, faction: faction_from_flag(flags), weight: f32::from_bits(a).max(0.0), law_enforcement: flags & 1 != 0, ..CharacterArchetype::default() }), 2 => d.vehicles.push(VehicleArchetype { name, faction: faction_from_flag(flags), weight: f32::from_bits(a).max(0.0), maximum_speed: f32::from_bits(b), ..VehicleArchetype::default() }), 3 => d.groups.push(SpawnGroup { name, category: "Default".into(), kind: if flags & 2 != 0 { SpawnKind::Vehicle } else { SpawnKind::Pedestrian }, day_cap: a.min(10000), night_cap: b.min(10000), day_chance: f32::from_bits(x), night_chance: f32::from_bits(y), ..SpawnGroup::default() }), 4 => d.districts.push(DistrictRule { name, chunks: Vec::new(), ..DistrictRule::default() }), _ => {} } } Ok(d) }
fn faction_from_flag(f: u8) -> Faction { match (f >> 2) & 7 { 1 => Faction::Police, 2 => Faction::LosCarnales, 3 => Faction::ViceKings, 4 => Faction::Rollers, _ => Faction::Civilian } }
struct Cursor<'a> { b: &'a [u8], p: usize }
impl<'a> Cursor<'a> { fn new(b: &'a [u8]) -> Self { Self { b, p: 0 } } fn raw(&mut self, n: usize) -> Result<&'a [u8]> { let e = self.p.checked_add(n).ok_or_else(|| PopulationError("snapshot offset overflow".into()))?; if e > self.b.len() { return Err(PopulationError("truncated population snapshot".into())); } let r = &self.b[self.p..e]; self.p = e; Ok(r) } fn u8(&mut self) -> Result<u8> { Ok(*self.raw(1)?.first().unwrap_or(&0)) } fn u16(&mut self) -> Result<u16> { let x = self.raw(2)?; Ok(u16::from_be_bytes([x[0], x[1]])) } fn u32(&mut self) -> Result<u32> { let x = self.raw(4)?; Ok(u32::from_be_bytes([x[0], x[1], x[2], x[3]])) } fn string(&mut self) -> Result<String> { let n = self.u16()? as usize; if n > 4096 { return Err(PopulationError("snapshot string exceeds limit".into())); } let s = self.raw(n)?; Ok(String::from_utf8_lossy(s).into_owned()) } }

#[cfg(test)]
mod tests {
    use super::*;
    fn group(name: &str, kind: SpawnKind, chars: &[&str], cars: &[&str]) -> SpawnGroup { SpawnGroup { name: name.into(), category: "Default".into(), kind, day_chance: 1.0, night_chance: 0.5, day_cap: 8, night_cap: 2, characters: chars.iter().map(|x| (*x).into()).collect(), vehicles: cars.iter().map(|x| (*x).into()).collect(), faction: Faction::Civilian } }
    fn fixture() -> PopulationData { let mut d = PopulationData::empty(); d.characters.push(CharacterArchetype { name: "PD_X_M_GenericYoung-01".into(), faction: Faction::Civilian, ..Default::default() }); d.vehicles.push(VehicleArchetype { name: "car_2dr_sports05".into(), faction: Faction::Civilian, ..Default::default() }); d.groups.push(group("City Civilian", SpawnKind::Mixed, &["PD_X_M_GenericYoung-01"], &["car_2dr_sports05"])); d.categories.push(PopulationCategory { name: "Default".into(), day_ped_multiplier: 1.0, night_ped_multiplier: 0.5, day_car_multiplier: 1.0, night_car_multiplier: 0.5, ..Default::default() }); d }
    #[test] fn time_wraps() { assert_eq!(TimeBand::at(14.0), TimeBand::Day); assert_eq!(TimeBand::at(23.0), TimeBand::Night); assert_eq!(TimeBand::at(-1.0), TimeBand::Night); }
    #[test] fn malformed_snapshot_is_error() { assert!(parse_be_snapshot(b"PDIR\0\1").is_err()); assert!(parse_be_snapshot(b"nope").is_err()); }
    #[test] fn snapshot_is_big_endian() { let mut b = b"PDIR\0\1\0\1".to_vec(); b.extend_from_slice(&[3, 0, 0, 7]); b.extend_from_slice(b"group01"); b.extend_from_slice(&8u32.to_be_bytes()); b.extend_from_slice(&2u32.to_be_bytes()); b.extend_from_slice(&1.0f32.to_bits().to_be_bytes()); b.extend_from_slice(&0.5f32.to_bits().to_be_bytes()); let d = parse_be_snapshot(&b).unwrap(); assert_eq!(d.groups[0].day_cap, 8); assert_eq!(d.groups[0].night_cap, 2); }
    #[test] fn director_respects_active_counts() { let mut d = PopulationDirector::new(fixture()); let mut q = PopulationQuery::new(Vec3::ZERO, 14.0); q.active_peds = 4; q.active_cars = 4; let p = d.plan(&q); assert!(p.counts.peds <= 4); assert!(p.counts.cars <= 4); }
    #[test] fn disabled_channels_are_zero() { let mut d = PopulationDirector::new(fixture()); let mut q = PopulationQuery::new(Vec3::ZERO, 14.0); q.peds_enabled = false; q.traffic_enabled = false; let p = d.plan(&q); assert_eq!(p.counts, DesiredCounts::default()); }
    #[test] fn region_is_more_specific_than_category() { let mut d = fixture(); d.regions.push(SpawnRegion { name: "church".into(), min: Vec3::splat(-10.0), max: Vec3::splat(10.0), category: "Default".into(), day_peds: 3, day_cars: 2, night_peds: 1, night_cars: 1, ..Default::default() }); let p = PopulationDirector::new(d).plan(&PopulationQuery::new(Vec3::ZERO, 14.0)); assert_eq!(p.counts.peds, 3); }
    #[test] fn police_special_is_notoriety_gated() { let mut d = fixture(); d.specials.push(SpecialSpawnRule { name: "police".into(), faction: Faction::Police, min_notoriety: 2, max_notoriety: 5, chance: 1.0, ped: "LW_X_M_Officer_01".into(), vehicle: "car_4dr_police01".into(), occupants: 2, vehicles: 1, cap: 4 }); let mut q = PopulationQuery::new(Vec3::ZERO, 14.0); let p0 = PopulationDirector::new(d.clone()).plan(&q); assert!(p0.special.is_empty()); q.notoriety.insert(Faction::Police, 2); let p1 = PopulationDirector::new(d).plan(&q); assert_eq!(p1.special.len(), 1); }
    #[test] fn bad_float_density_does_not_panic() { let d = PopulationDirector::new(fixture()); let mut q = PopulationQuery::new(Vec3::ZERO, f32::NAN); q.density = f32::NAN; let p = d.clone().plan(&q); assert!(p.density.is_finite()); }
    #[test] fn real_tables_are_opt_in() { if std::env::var_os("SR1_PACKFILES").is_none() { return; } let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES"); let mut input = PopulationTablesBytes::default(); for (archive, entry) in packs.by_extension("xtbl") { let n = entry.name.to_ascii_lowercase(); if n.ends_with("character.xtbl") { input.character = archive.read(entry).expect("character.xtbl"); } else if n.ends_with("spawn_info_groups.xtbl") { input.spawn_info_groups = archive.read(entry).expect("spawn_info_groups.xtbl"); } else if n.ends_with("spawn_info_categories.xtbl") { input.spawn_info_categories = archive.read(entry).expect("spawn_info_categories.xtbl"); } else if n.ends_with("neighborhoods.xtbl") { input.neighborhoods = archive.read(entry).expect("neighborhoods.xtbl"); } else if n.ends_with("debug_chunk_browser.xtbl") { input.debug_chunk_browser = archive.read(entry).expect("debug_chunk_browser.xtbl"); } } let d = PopulationData::from_xtbl_bytes(&input).expect("population xtbl parse"); assert!(!d.characters.is_empty()); assert!(!d.groups.is_empty()); }
}
