// SPDX-License-Identifier: Apache-2.0
//! Multi-chunk navigation assembly.

use crate::error::Error;
use crate::graph::WorldGraph;
use crate::nav::{ChunkNav, PvsFile, PvsvFile};
use glam::Vec3;

#[derive(Clone, Debug)]
pub struct WorldNavChunk {
    pub name: String,
    pub nav: ChunkNav,
    pub pvs: Option<PvsFile>,
    pub pvsv: Option<PvsvFile>,
    pub graph_node_start: usize,
    pub graph_edge_start: usize,
    pub graph_node_count: usize,
    pub graph_edge_count: usize,
}

#[derive(Clone, Debug, Default)]
pub struct WorldNav {
    pub chunks: Vec<WorldNavChunk>,
    pub graph: WorldGraph,
}

impl WorldNav {
    pub fn new() -> Self { Self::default() }

    pub fn from_chunk_bytes(name: impl Into<String>, bytes: &[u8], graph: WorldGraph) -> Result<Self, Error> { let nav=ChunkNav::parse(bytes)?; let mut world=Self::new(); world.add_chunk(name,nav,graph)?; Ok(world) }

    pub fn add_chunk(&mut self, name: impl Into<String>, nav: ChunkNav, graph: WorldGraph) -> Result<usize, Error> {
        graph.validate()?;
        let node_start=self.graph.nodes.len(); let edge_start=self.graph.edges.len(); let node_count=graph.nodes.len(); let edge_count=graph.edges.len();
        self.graph.nodes.extend(graph.nodes.into_iter().map(|mut n|{n.outgoing.clear();n}));
        self.graph.edges.extend(graph.edges.into_iter().map(|mut e|{e.from+=node_start;e.to+=node_start;e.intersection=None;e}));
        self.graph.rebuild_for_adoption()?;
        let id=self.chunks.len(); self.chunks.push(WorldNavChunk{name:name.into(),nav,pvs:None,pvsv:None,graph_node_start:node_start,graph_edge_start:edge_start,graph_node_count:node_count,graph_edge_count:edge_count}); Ok(id)
    }

    pub fn add_chunk_with_visibility(&mut self, name: impl Into<String>, nav: ChunkNav, pvs: Option<PvsFile>, pvsv: Option<PvsvFile>, graph: WorldGraph) -> Result<usize, Error> {
        let id=self.add_chunk(name,nav,graph)?; if let Some(c)=self.chunks.get_mut(id){c.pvs=pvs;c.pvsv=pvsv;} Ok(id)
    }

    pub fn chunk(&self, index: usize) -> Option<&WorldNavChunk> { self.chunks.get(index) }
    pub fn chunk_by_name(&self, name: &str) -> Option<&WorldNavChunk> { self.chunks.iter().find(|c|c.name.eq_ignore_ascii_case(name)) }
    pub fn nearest_node(&self, point: Vec3) -> Option<usize> { self.graph.nearest_node(point,None) }
    pub fn nodes_in_radius(&self, point: Vec3, radius: f32) -> Vec<usize> { self.graph.nodes_near(point,radius).map(|(i,_)|i).collect() }
    pub fn chunk_count(&self) -> usize { self.chunks.len() }
    pub fn is_empty(&self) -> bool { self.chunks.is_empty() }
    pub fn validate(&self) -> Result<(), Error> { self.graph.validate()?; for c in &self.chunks { if c.graph_node_start.checked_add(c.graph_node_count).map_or(true,|n|n>self.graph.nodes.len()) || c.graph_edge_start.checked_add(c.graph_edge_count).map_or(true,|n|n>self.graph.edges.len()) { return Err(Error::InvalidGraph(format!("chunk {} has invalid graph range",c.name))); } } Ok(()) }
    pub fn chunk_for_node(&self, node: usize) -> Option<&WorldNavChunk> { self.chunks.iter().find(|c|node>=c.graph_node_start&&node<c.graph_node_start+c.graph_node_count) }
    pub fn graph(&self) -> &WorldGraph { &self.graph }
    pub fn graph_mut(&mut self) -> &mut WorldGraph { &mut self.graph }
    pub fn chunk_names(&self) -> impl Iterator<Item=&str> { self.chunks.iter().map(|c|c.name.as_str()) }
    pub fn visible_volume(&self, chunk: usize, volume: usize, point: Vec3) -> Option<bool> { self.chunks.get(chunk)?.pvsv.as_ref().map(|p|p.contains_volume(volume,point)) }
    pub fn visible_portal(&self, chunk: usize, portal: usize, point: Vec3) -> Option<bool> { self.chunks.get(chunk)?.pvsv.as_ref().map(|p|p.contains_portal(portal,point)) }
}

impl WorldGraph {
    pub(crate) fn rebuild_for_adoption(&mut self) -> Result<(), Error> {
        for n in &mut self.nodes { n.outgoing.clear(); }
        for (i,e) in self.edges.iter().enumerate() { let Some(node)=self.nodes.get_mut(e.from) else{return Err(Error::InvalidGraph("merged edge has invalid source".into()));}; node.outgoing.push(i); }
        self.intersections.clear(); let mut next=0u32;
        for (node,n) in self.nodes.iter().enumerate() { if n.kind!=crate::NavPointKind::Intersection{continue;} let incoming=self.edges.iter().enumerate().filter_map(|(i,e)|(e.to==node).then_some(i)).collect();let outgoing=n.outgoing.clone();self.intersections.push(crate::Intersection{id:next,node,incoming,outgoing,occupied_until:0.0,occupied_by:None});next=next.saturating_add(1); }
        for e in &mut self.edges {e.intersection=self.intersections.iter().find(|i|i.node==e.to).map(|i|i.id);}
        self.bounds_min=Vec3::splat(f32::INFINITY);self.bounds_max=Vec3::splat(f32::NEG_INFINITY);for n in &self.nodes{self.bounds_min=self.bounds_min.min(n.position);self.bounds_max=self.bounds_max.max(n.position);}if self.nodes.is_empty(){self.bounds_min=Vec3::ZERO;self.bounds_max=Vec3::ZERO;}self.validate()
    }
}

#[cfg(test)]
mod tests { use super::*; #[test] fn empty_world_is_safe(){let w=WorldNav::new();assert!(w.is_empty());assert_eq!(w.chunk_count(),0);} }
