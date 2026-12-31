// SPDX-License-Identifier: Apache-2.0
//! Read-only integrity reports useful when adopting real data.

use crate::{ChunkNav, Error, PopulationTables, PvsvFile, WorldGraph};
use std::collections::HashMap;

#[derive(Clone, Debug, Default)]
pub struct NavDiagnostics { pub records: usize, pub pool_bytes: usize, pub bad_pool: usize, pub bad_optional: usize, pub bad_lists: usize, pub bad_auxiliary: usize, pub section_bytes: usize }

impl NavDiagnostics {
    pub fn from_chunk(chunk: &ChunkNav) -> Self { let r=chunk.validate_references(); Self { records:chunk.counts.records_28,pool_bytes:chunk.counts.byte_pool,bad_pool:r.bad_pool,bad_optional:r.bad_optional,bad_lists:r.bad_lists,bad_auxiliary:r.bad_auxiliary,section_bytes:chunk.raw.len() } }
    pub fn is_clean(&self)->bool{self.bad_pool==0&&self.bad_optional==0&&self.bad_lists==0&&self.bad_auxiliary==0}
    pub fn invalid_references(&self)->usize{self.bad_pool+self.bad_optional+self.bad_lists+self.bad_auxiliary}
    pub fn utilization(&self)->f32{if self.section_bytes==0{0.0}else{self.pool_bytes as f32/self.section_bytes as f32}}
    pub fn summary(&self)->String{format!("{} records, {} B pool, {} invalid references",self.records,self.pool_bytes,self.invalid_references())}
}

#[derive(Clone, Debug, Default)]
pub struct PvsDiagnostics { pub points: usize, pub indices: usize, pub portals: usize, pub volumes: usize, pub portal_hulls: usize, pub volume_hulls: usize, pub groups: usize }
impl PvsDiagnostics { pub fn from_pvsv(file:&PvsvFile)->Self{Self{points:file.points.len(),indices:file.indices.len(),portals:file.portals.len(),volumes:file.volumes.len(),portal_hulls:file.portal_hulls.len(),volume_hulls:file.volume_hulls.len(),groups:file.groups.len()}} }
impl PvsDiagnostics { pub fn has_geometry(&self)->bool{self.points>0&&self.indices>=3} pub fn hulls_match(&self)->bool{self.portals==self.portal_hulls&&self.volumes==self.volume_hulls} }

#[derive(Clone, Debug, Default)]
pub struct GraphDiagnostics { pub nodes: usize, pub edges: usize, pub road_nodes: usize, pub sidewalk_nodes: usize, pub intersections: usize, pub regular_edges: usize, pub highway_edges: usize, pub sidewalk_edges: usize, pub disconnected_nodes: usize, pub total_length: f32 }
impl GraphDiagnostics { pub fn from_graph(graph:&WorldGraph)->Result<Self,Error>{graph.validate()?;let mut d=Self{nodes:graph.nodes.len(),edges:graph.edges.len(),intersections:graph.intersections.len(),..Self::default()};for n in &graph.nodes{if n.is_car(){d.road_nodes+=1;}if n.is_pedestrian()&&!n.is_car(){d.sidewalk_nodes+=1;}if n.outgoing.is_empty(){d.disconnected_nodes+=1;}}for e in &graph.edges{d.total_length+=e.length;match e.kind{crate::LaneKind::RegularTraffic=>d.regular_edges+=1,crate::LaneKind::Highway=>d.highway_edges+=1,crate::LaneKind::Sidewalk=>d.sidewalk_edges+=1,crate::LaneKind::Intersection=>{d.regular_edges+=1;}}}Ok(d)} }
impl GraphDiagnostics { pub fn connected_fraction(&self)->f32{if self.nodes==0{1.0}else{(self.nodes-self.disconnected_nodes) as f32/self.nodes as f32}} pub fn car_edges(&self)->usize{self.regular_edges+self.highway_edges} pub fn average_edge_length(&self)->f32{if self.edges==0{0.0}else{self.total_length/self.edges as f32}} }

#[derive(Clone, Debug, Default)]
pub struct PopulationDiagnostics { pub categories: usize, pub groups: usize, pub neighborhoods: usize, pub districts: usize, pub characters: usize, pub vehicles: usize, pub group_kinds: HashMap<String,usize> }
impl PopulationDiagnostics { pub fn from_tables(t:&PopulationTables)->Self{let mut kinds=HashMap::new();for g in &t.groups{let k=format!("{:?}",g.kind);*kinds.entry(k).or_default()+=1;}Self{categories:t.categories.len(),groups:t.groups.len(),neighborhoods:t.neighborhoods.len(),districts:t.districts.len(),characters:t.characters.len(),vehicles:t.vehicles.len(),group_kinds:kinds}} pub fn has_city_data(&self)->bool{self.categories>0&&self.neighborhoods>0&&self.districts>0} }
impl PopulationDiagnostics { pub fn resource_count(&self)->usize{self.characters+self.vehicles} pub fn has_vehicles(&self)->bool{self.vehicles>0} pub fn has_characters(&self)->bool{self.characters>0} }

pub fn validate_all(graph:&WorldGraph,tables:&PopulationTables)->Result<(GraphDiagnostics,PopulationDiagnostics),Error>{Ok((GraphDiagnostics::from_graph(graph)?,PopulationDiagnostics::from_tables(tables)))}

#[cfg(test)]
mod tests{use super::*;#[test]fn empty_reports_are_safe(){let g=WorldGraph::default();let t=PopulationTables::default();let d=GraphDiagnostics::from_graph(&g).expect("empty graph is valid");assert_eq!(d.nodes,0);assert_eq!(PopulationDiagnostics::from_tables(&t).groups,0);}}
