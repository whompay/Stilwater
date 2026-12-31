// SPDX-License-Identifier: Apache-2.0
//! Population resolution kept separate from movement.

use crate::spawns::{region_budget, PopulationBudget, SpawnRegionIndex};
use crate::tables::{CharacterChoice, PopulationTables, SpawnGroup, TimeOfDay, VehicleChoice};
use glam::Vec3;
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct PopulationProfile {
    pub category: String,
    pub district: Option<String>,
    pub neighborhood: Option<String>,
    pub ped_multiplier: f32,
    pub car_multiplier: f32,
    pub ped_cap: u32,
    pub car_cap: u32,
}

impl PopulationProfile {
    pub fn ped_target(&self, density: f32) -> u32 { ((self.ped_cap as f32) * self.ped_multiplier * density.clamp(0.0,2.0)).round().max(0.0) as u32 }
    pub fn car_target(&self, density: f32) -> u32 { ((self.car_cap as f32) * self.car_multiplier * density.clamp(0.0,2.0)).round().max(0.0) as u32 }
    pub fn is_empty(&self) -> bool { self.ped_cap == 0 && self.car_cap == 0 }
    pub fn total_cap(&self) -> u32 { self.ped_cap.saturating_add(self.car_cap) }
    pub fn total_target(&self, density: f32) -> u32 { self.ped_target(density).saturating_add(self.car_target(density)) }
    pub fn category_name(&self) -> &str { &self.category }
}

pub struct PopulationResolver<'a> { pub tables: &'a PopulationTables, pub regions: &'a SpawnRegionIndex }

impl<'a> PopulationResolver<'a> {
    pub fn profile(&self, position: Vec3, time: TimeOfDay) -> PopulationProfile {
        let fallback=self.tables.default_category.as_str(); let category=self.regions.category_at(position,fallback).to_owned(); let cat=self.tables.category(&category); let region=self.regions.containing(position).or_else(||self.regions.nearest(position)); let district=region.and_then(|r|r.district.clone()); let neighborhood=region.and_then(|r|r.neighborhood.clone()); let cap=region.map_or(crate::spawns::SpawnCap::default(),|r|r.cap(time)); PopulationProfile{category,district,neighborhood,ped_multiplier:cat.map_or(1.0,|c|c.multiplier(time,false)),car_multiplier:cat.map_or(1.0,|c|c.multiplier(time,true)),ped_cap:cap.peds,car_cap:cap.cars}
    }
    pub fn budget(&self, position:Vec3,time:TimeOfDay,density:f32)->PopulationBudget{region_budget(self.regions,self.tables,position,time,density)}
    pub fn candidates<'b>(&'b self, profile:&'b PopulationProfile, time:TimeOfDay)->CandidateGroups<'b>{CandidateGroups{tables:self.tables,category:&profile.category,time}}
}

pub struct CandidateGroups<'a>{tables:&'a PopulationTables,category:&'a str,time:TimeOfDay}
impl<'a> CandidateGroups<'a>{pub fn all(&self)->Vec<&'a SpawnGroup>{self.tables.groups.iter().filter(|g|g.category.eq_ignore_ascii_case(self.category)&&g.chance(self.time)>0.0&&g.cap(self.time)>0).collect()}pub fn pedestrians(&self)->Vec<&'a SpawnGroup>{self.all().into_iter().filter(|g|g.kind.is_ped()).collect()}pub fn vehicles(&self)->Vec<&'a SpawnGroup>{self.all().into_iter().filter(|g|g.kind.is_car()).collect()}}

#[derive(Clone, Debug, Default)]
pub struct ActivePopulation { pub peds: u32, pub cars: u32, pub groups: HashMap<String,u32> }
impl ActivePopulation { pub fn count(&self,pedestrian:bool)->u32{if pedestrian{self.peds}else{self.cars}} pub fn add(&mut self,group:&str,pedestrian:bool){if pedestrian{self.peds=self.peds.saturating_add(1)}else{self.cars=self.cars.saturating_add(1)};*self.groups.entry(group.to_ascii_lowercase()).or_default()=self.groups.get(&group.to_ascii_lowercase()).copied().unwrap_or(0).saturating_add(1)} pub fn remove(&mut self,group:&str,pedestrian:bool){if pedestrian{self.peds=self.peds.saturating_sub(1)}else{self.cars=self.cars.saturating_sub(1)};if let Some(n)=self.groups.get_mut(&group.to_ascii_lowercase()){*n=n.saturating_sub(1)}} pub fn group_count(&self,group:&str)->u32{self.groups.get(&group.to_ascii_lowercase()).copied().unwrap_or(0)} }
impl ActivePopulation { pub fn total(&self)->u32{self.peds.saturating_add(self.cars)} pub fn clear(&mut self){self.peds=0;self.cars=0;self.groups.clear()} pub fn group_is_at_least(&self,group:&str,limit:u32)->bool{self.group_count(group)>=limit} }

#[derive(Clone, Debug)]
pub struct SpawnSelection { pub group: String, pub character: Option<String>, pub vehicle: Option<String>, pub team: Option<String>, pub speed: f32 }

impl SpawnSelection {
    pub fn pedestrian(group:&SpawnGroup,character:Option<&CharacterChoice>)->Self{Self{group:group.name.clone(),character:character.map(|c|c.model.clone()),vehicle:None,team:character.map(|c|c.team.clone()).filter(|s|!s.is_empty()),speed:1.35}}
    pub fn vehicle(group:&SpawnGroup,vehicle:Option<&VehicleChoice>)->Self{Self{group:group.name.clone(),character:None,vehicle:vehicle.map(|v|v.name.clone()),team:None,speed:vehicle.map_or(10.0,|v|v.max_speed.max(0.1))}}
}

pub fn select_pedestrian(tables:&PopulationTables,category:&str,time:TimeOfDay,seed:&mut u64)->Option<SpawnSelection>{let group=tables.choose_group(category,time,crate::graph::LaneKind::Sidewalk,seed)?;Some(SpawnSelection::pedestrian(group,tables.select_character(group,seed)))}
pub fn select_vehicle(tables:&PopulationTables,category:&str,time:TimeOfDay,seed:&mut u64)->Option<SpawnSelection>{let group=tables.choose_group(category,time,crate::graph::LaneKind::RegularTraffic,seed)?;Some(SpawnSelection::vehicle(group,tables.select_vehicle(group,seed)))}

#[cfg(test)]
mod tests{use super::*;#[test]fn active_counts_are_saturating(){let mut a=ActivePopulation::default();a.remove("x",true);assert_eq!(a.peds,0);a.add("x",true);assert_eq!(a.group_count("X"),1);}}
