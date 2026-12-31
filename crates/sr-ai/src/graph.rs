// SPDX-License-Identifier: Apache-2.0
//! World-space road and sidewalk graph.
//!
//! `sr-chunk` already converts geometry to the engine convention: right-handed
//! Y-up with `x_engine = -x_game`. This module accepts points in that same
//! convention and never mirrors them a second time. The raw bbchunk navigation
//! records do not contain a proven position/topology schema, so the graph is
//! intentionally built from decoded spatial points and explicit links. This is
//! what lets the simulator be useful with CTS/navmesh decoders while retaining
//! an honest representation of the retail binary payload in `nav`.

use crate::error::Error;
use glam::Vec3;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LaneKind {
    RegularTraffic,
    Highway,
    Sidewalk,
    Intersection,
}

impl LaneKind {
    pub fn is_car(self) -> bool { matches!(self, Self::RegularTraffic | Self::Highway | Self::Intersection) }
    pub fn is_pedestrian(self) -> bool { matches!(self, Self::Sidewalk | Self::Intersection) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavPointKind { Road, Sidewalk, Intersection }

#[derive(Clone, Debug)]
pub struct NavPoint {
    pub position: Vec3,
    pub kind: NavPointKind,
    pub chunk: Option<String>,
    pub district: Option<String>,
    pub neighborhood: Option<String>,
}

impl NavPoint {
    pub fn road(position: Vec3) -> Self { Self { position, kind: NavPointKind::Road, chunk: None, district: None, neighborhood: None } }
    pub fn sidewalk(position: Vec3) -> Self { Self { position, kind: NavPointKind::Sidewalk, chunk: None, district: None, neighborhood: None } }
    pub fn intersection(position: Vec3) -> Self { Self { position, kind: NavPointKind::Intersection, chunk: None, district: None, neighborhood: None } }
    pub fn with_chunk(mut self, chunk: impl Into<String>) -> Self { self.chunk = Some(chunk.into()); self }
    pub fn with_district(mut self, district: impl Into<String>) -> Self { self.district = Some(district.into()); self }
    pub fn with_neighborhood(mut self, neighborhood: impl Into<String>) -> Self { self.neighborhood = Some(neighborhood.into()); self }
}

#[derive(Clone, Debug)]
pub struct GraphNode {
    pub position: Vec3,
    pub kind: NavPointKind,
    pub chunk: Option<String>,
    pub district: Option<String>,
    pub neighborhood: Option<String>,
    pub outgoing: Vec<usize>,
}

impl GraphNode {
    pub fn is_car(&self) -> bool { matches!(self.kind, NavPointKind::Road | NavPointKind::Intersection) }
    pub fn is_pedestrian(&self) -> bool { matches!(self.kind, NavPointKind::Sidewalk | NavPointKind::Intersection) }
}

#[derive(Clone, Debug)]
pub struct GraphEdge {
    pub from: usize,
    pub to: usize,
    pub kind: LaneKind,
    pub speed_limit: f32,
    pub length: f32,
    pub intersection: Option<u32>,
    pub one_way: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Intersection {
    pub id: u32,
    pub node: usize,
    pub incoming: Vec<usize>,
    pub outgoing: Vec<usize>,
    pub occupied_until: f32,
    pub occupied_by: Option<u64>,
}

#[derive(Clone, Debug, Default)]
pub struct WorldGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub intersections: Vec<Intersection>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

impl WorldGraph {
    pub fn new(nodes: Vec<GraphNode>, edges: Vec<GraphEdge>) -> Result<Self, Error> {
        let mut out = Self { nodes, edges, ..Self::default() };
        out.rebuild_indices()?;
        Ok(out)
    }

    pub fn validate(&self) -> Result<(), Error> {
        for (i, n) in self.nodes.iter().enumerate() {
            if !n.position.is_finite() { return Err(Error::InvalidGraph(format!("node {i} has non-finite position"))); }
        }
        for (i, e) in self.edges.iter().enumerate() {
            if e.from >= self.nodes.len() || e.to >= self.nodes.len() { return Err(Error::InvalidGraph(format!("edge {i} references a missing node"))); }
            if e.from == e.to { return Err(Error::InvalidGraph(format!("edge {i} is a self-link"))); }
            if !e.speed_limit.is_finite() || e.speed_limit <= 0.0 { return Err(Error::InvalidGraph(format!("edge {i} has invalid speed"))); }
            if !e.length.is_finite() || e.length <= 0.001 { return Err(Error::InvalidGraph(format!("edge {i} has invalid length"))); }
            if e.kind.is_car() && (!self.nodes[e.from].is_car() || !self.nodes[e.to].is_car()) { return Err(Error::InvalidGraph(format!("car edge {i} touches a non-road node"))); }
            if e.kind == LaneKind::Sidewalk && (!self.nodes[e.from].is_pedestrian() || !self.nodes[e.to].is_pedestrian()) { return Err(Error::InvalidGraph(format!("sidewalk edge {i} touches a non-sidewalk node"))); }
        }
        Ok(())
    }

    pub fn edges_from(&self, node: usize) -> impl Iterator<Item = (usize, &GraphEdge)> {
        self.nodes.get(node).into_iter().flat_map(|n| n.outgoing.iter().filter_map(|&i| self.edges.get(i).map(|e| (i, e))))
    }

    pub fn is_empty(&self) -> bool { self.nodes.is_empty() }
    pub fn node_count(&self) -> usize { self.nodes.len() }
    pub fn edge_count(&self) -> usize { self.edges.len() }
    pub fn center(&self) -> Vec3 { if self.nodes.is_empty() { Vec3::ZERO } else { (self.bounds_min + self.bounds_max) * 0.5 } }
    pub fn node(&self, index: usize) -> Option<&GraphNode> { self.nodes.get(index) }
    pub fn edge(&self, index: usize) -> Option<&GraphEdge> { self.edges.get(index) }
    pub fn outgoing_indices(&self, node: usize) -> &[usize] { self.nodes.get(node).map_or(&[], |n|n.outgoing.as_slice()) }
    pub fn connected_components(&self) -> Vec<Vec<usize>> { let mut seen=vec![false;self.nodes.len()];let mut all=Vec::new();for start in 0..self.nodes.len(){if seen[start]{continue;}let mut stack=vec![start];let mut component=Vec::new();seen[start]=true;while let Some(n)=stack.pop(){component.push(n);for &e in self.outgoing_indices(n){if let Some(edge)=self.edges.get(e){if !seen[edge.to]{seen[edge.to]=true;stack.push(edge.to);}}}for edge in &self.edges{if edge.to==n&&!seen[edge.from]{seen[edge.from]=true;stack.push(edge.from);}}}all.push(component);}all }
    pub fn is_connected(&self) -> bool { self.connected_components().len() <= 1 }
    pub fn nodes_near(&self, point: Vec3, radius: f32) -> impl Iterator<Item = (usize, &GraphNode)> { let r2=radius.max(0.0).powi(2); self.nodes.iter().enumerate().filter(move |(_,n)|n.position.distance_squared(point)<=r2) }
    pub fn edges_near(&self, point: Vec3, radius: f32) -> impl Iterator<Item = (usize, &GraphEdge)> { let r2=radius.max(0.0).powi(2); self.edges.iter().enumerate().filter(move |(_,e)|self.nodes.get(e.from).is_some_and(|a|self.nodes.get(e.to).is_some_and(|b|a.position.distance_squared(point).min(b.position.distance_squared(point))<=r2))) }

    pub fn nearest_node(&self, position: Vec3, kind: Option<NavPointKind>) -> Option<usize> {
        self.nodes.iter().enumerate().filter(|(_, n)| kind.map_or(true, |k| n.kind == k)).min_by(|(_, a), (_, b)| {
            a.position.distance_squared(position).total_cmp(&b.position.distance_squared(position))
        }).map(|(i, _)| i)
    }

    fn rebuild_indices(&mut self) -> Result<(), Error> {
        for n in &mut self.nodes { n.outgoing.clear(); }
        for (i, e) in self.edges.iter().enumerate() { if let Some(n) = self.nodes.get_mut(e.from) { n.outgoing.push(i); } }
        self.intersections.clear();
        let mut next_id = 0u32;
        for (node, n) in self.nodes.iter().enumerate() {
            if n.kind != NavPointKind::Intersection { continue; }
            let incoming = self.edges.iter().enumerate().filter_map(|(i, e)| (e.to == node).then_some(i)).collect();
            let outgoing = n.outgoing.clone();
            self.intersections.push(Intersection { id: next_id, node, incoming, outgoing, ..Intersection::default() });
            next_id = next_id.saturating_add(1);
        }
        for e in &mut self.edges {
            if let Some(i) = self.intersections.iter().find(|x| x.node == e.to) { e.intersection = Some(i.id); }
        }
        self.bounds_min = Vec3::splat(f32::INFINITY);
        self.bounds_max = Vec3::splat(f32::NEG_INFINITY);
        for n in &self.nodes { self.bounds_min = self.bounds_min.min(n.position); self.bounds_max = self.bounds_max.max(n.position); }
        if self.nodes.is_empty() { self.bounds_min = Vec3::ZERO; self.bounds_max = Vec3::ZERO; }
        self.validate()
    }
}

#[derive(Clone, Debug, Default)]
pub struct GraphBuilder {
    points: Vec<NavPoint>,
    edges: Vec<(usize, usize, LaneKind, f32, bool)>,
    aliases: HashMap<String, usize>,
}

impl GraphBuilder {
    pub fn new() -> Self { Self::default() }
    pub fn add_point(&mut self, point: NavPoint) -> usize { let id = self.points.len(); self.points.push(point); id }
    pub fn add_named_point(&mut self, name: impl Into<String>, point: NavPoint) -> usize { let id = self.add_point(point); self.aliases.insert(name.into(), id); id }
    pub fn point(&self, name: &str) -> Option<usize> { self.aliases.get(name).copied() }
    pub fn link(&mut self, from: usize, to: usize, kind: LaneKind, speed_limit: f32) -> Result<usize, Error> {
        self.link_mode(from, to, kind, speed_limit, true)
    }
    pub fn link_mode(&mut self, from: usize, to: usize, kind: LaneKind, speed_limit: f32, one_way: bool) -> Result<usize, Error> {
        let a = self.points.get(from).ok_or_else(|| Error::InvalidGraph(format!("missing point {from}")))?.position;
        let b = self.points.get(to).ok_or_else(|| Error::InvalidGraph(format!("missing point {to}")))?.position;
        let length = a.distance(b);
        if !length.is_finite() || length <= 0.001 { return Err(Error::InvalidGraph("link length is zero or non-finite".into())); }
        if !speed_limit.is_finite() || speed_limit <= 0.0 { return Err(Error::InvalidGraph("link speed is invalid".into())); }
        let id = self.edges.len(); self.edges.push((from, to, kind, speed_limit, one_way)); Ok(id)
    }
    pub fn finish(self) -> Result<WorldGraph, Error> {
        let nodes = self.points.into_iter().map(|p| GraphNode { position: p.position, kind: p.kind, chunk: p.chunk, district: p.district, neighborhood: p.neighborhood, outgoing: Vec::new() }).collect::<Vec<_>>();
        // Two-way links become a pair of directed edges so routing can use either direction.
        let mut seen = std::collections::HashSet::new();
        let mut edges = Vec::with_capacity(self.edges.len() * 2);
        for (from, to, kind, speed_limit, one_way) in self.edges {
            let dirs: &[(usize, usize)] = if one_way { &[(from, to)] } else { &[(from, to), (to, from)] };
            for &(a, b) in dirs {
                if !seen.insert((a, b)) { continue; }
                edges.push(GraphEdge { from: a, to: b, kind, speed_limit, length: nodes[a].position.distance(nodes[b].position), intersection: None, one_way });
            }
        }
        WorldGraph::new(nodes, edges)
    }
}

