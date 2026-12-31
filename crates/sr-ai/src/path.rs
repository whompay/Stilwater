// SPDX-License-Identifier: Apache-2.0
//! Graph construction and routing helpers.

use crate::error::Error;
use crate::graph::{GraphBuilder, GraphEdge, LaneKind, NavPoint, NavPointKind, WorldGraph};
use glam::Vec3;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Clone, Debug)]
pub struct SpatialGraphConfig { pub connection_radius: f32, pub max_neighbors: usize, pub regular_speed: f32, pub highway_speed: f32, pub sidewalk_speed: f32, pub bidirectional: bool }

impl Default for SpatialGraphConfig { fn default() -> Self { Self { connection_radius: 55.0, max_neighbors: 4, regular_speed: 10.0, highway_speed: 20.0, sidewalk_speed: 1.35, bidirectional: true } } }

impl SpatialGraphConfig { fn sane(mut self) -> Self { if !self.connection_radius.is_finite() || self.connection_radius <= 0.0 {self.connection_radius=55.0;} self.max_neighbors=self.max_neighbors.clamp(1,16); if !self.regular_speed.is_finite()||self.regular_speed<=0.0{self.regular_speed=10.0;} if !self.highway_speed.is_finite()||self.highway_speed<=0.0{self.highway_speed=20.0;} if !self.sidewalk_speed.is_finite()||self.sidewalk_speed<=0.0{self.sidewalk_speed=1.35;} self } }

pub struct SpatialGraphBuilder;

impl SpatialGraphBuilder {
    /// Builds a provisional graph from spatial points when the caller has
    /// decoded positions but not an explicit link table. It never connects a
    /// road-only point to a sidewalk-only point and uses nearest same-kind
    /// neighbors, so the result is deterministic and bounded.
    pub fn from_points(points: &[NavPoint], config: SpatialGraphConfig) -> Result<WorldGraph, Error> {
        let config=config.sane(); let mut builder=GraphBuilder::new(); for p in points {builder.add_point(p.clone());}
        for (i,a) in points.iter().enumerate() {
            let mut neighbors=points.iter().enumerate().filter(|(j,b)|*j!=i&&compatible(a.kind,b.kind)).filter_map(|(j,b)|{let d=a.position.distance(b.position);(d<=config.connection_radius&&d.is_finite()).then_some((j,d))}).collect::<Vec<_>>(); neighbors.sort_by(|x,y|x.1.total_cmp(&y.1));
            for (j,_) in neighbors.into_iter().take(config.max_neighbors) { let Some(other)=points.get(j) else {continue;}; let kind=link_kind(a.kind,other.kind); let speed=match kind{LaneKind::Highway=>config.highway_speed,LaneKind::Sidewalk=>config.sidewalk_speed,_=>config.regular_speed}; builder.link_mode(i,j,kind,speed,!config.bidirectional)?; }
        }
        builder.finish()
    }
}

fn compatible(a:NavPointKind,b:NavPointKind)->bool { a==b || (a==NavPointKind::Intersection&&b!=NavPointKind::Intersection) || (b==NavPointKind::Intersection&&a!=NavPointKind::Intersection) }
fn link_kind(a:NavPointKind,b:NavPointKind)->LaneKind { if a==NavPointKind::Sidewalk||b==NavPointKind::Sidewalk {LaneKind::Sidewalk} else if a==NavPointKind::Intersection||b==NavPointKind::Intersection {LaneKind::Intersection} else {LaneKind::RegularTraffic} }

#[derive(Clone, Copy, Debug)]
struct QueueItem { node: usize, cost: f32 }
impl PartialEq for QueueItem { fn eq(&self,other:&Self)->bool{self.cost==other.cost&&self.node==other.node} }
impl Eq for QueueItem {}
impl Ord for QueueItem { fn cmp(&self,other:&Self)->Ordering { other.cost.total_cmp(&self.cost).then_with(||self.node.cmp(&other.node))} }
impl PartialOrd for QueueItem { fn partial_cmp(&self,other:&Self)->Option<Ordering>{Some(self.cmp(other))} }

#[derive(Clone, Debug, Default)]
pub struct Route { pub nodes: Vec<usize>, pub edges: Vec<usize>, pub distance: f32 }

pub fn shortest_route(graph:&WorldGraph, start:usize, goal:usize, pedestrian:bool)->Result<Option<Route>,Error>{ graph.validate()?; if start>=graph.nodes.len()||goal>=graph.nodes.len(){return Ok(None);} let mut dist=vec![f32::INFINITY;graph.nodes.len()]; let mut previous=vec![None;graph.nodes.len()]; let mut heap=BinaryHeap::new(); dist[start]=0.0; heap.push(QueueItem{node:start,cost:0.0}); while let Some(QueueItem{node,cost})=heap.pop(){if cost>dist[node]{continue;} if node==goal{break;} for (ei,e) in graph.edges_from(node){if pedestrian&&!e.kind.is_pedestrian(){continue;} if !pedestrian&&!e.kind.is_car(){continue;} let next=e.to; let next_cost=cost+e.length; if next_cost<dist[next]{dist[next]=next_cost;previous[next]=Some((node,ei));heap.push(QueueItem{node:next,cost:next_cost});}}} if !dist[goal].is_finite(){return Ok(None);} let mut nodes=Vec::new();let mut edges=Vec::new();let mut n=goal;nodes.push(n);while n!=start{let Some((p,e))=previous[n]else{return Ok(None)};edges.push(e);n=p;nodes.push(n);}nodes.reverse();edges.reverse();Ok(Some(Route{nodes,edges,distance:dist[goal]}))}

#[derive(Clone, Copy, Debug)]
pub struct EdgeProjection { pub edge: usize, pub position: Vec3, pub progress: f32, pub distance_squared: f32 }

pub fn project_to_edge(graph:&WorldGraph, edge:usize, point:Vec3)->Option<EdgeProjection>{let e=graph.edges.get(edge)?;let a=graph.nodes.get(e.from)?.position;let b=graph.nodes.get(e.to)?.position;let d=b-a;let denom=d.length_squared();if !denom.is_finite()||denom<=0.000001{return None;}let t=((point-a).dot(d)/denom).clamp(0.0,1.0);let p=a+d*t;Some(EdgeProjection{edge,position:p,progress:t,distance_squared:p.distance_squared(point)})}

pub fn nearest_edge(graph:&WorldGraph, point:Vec3, kind:Option<LaneKind>)->Option<EdgeProjection>{graph.edges.iter().enumerate().filter(|(_,e)|kind.map_or(true,|k|e.kind==k)).filter_map(|(i,_)|project_to_edge(graph,i,point)).min_by(|a,b|a.distance_squared.total_cmp(&b.distance_squared))}

#[derive(Clone, Copy, Debug)]
pub struct GraphBounds { pub min:Vec3,pub max:Vec3 }
impl GraphBounds { pub fn contains(&self,p:Vec3)->bool{p.x>=self.min.x&&p.y>=self.min.y&&p.z>=self.min.z&&p.x<=self.max.x&&p.y<=self.max.y&&p.z<=self.max.z} pub fn expand(&mut self,p:Vec3){self.min=self.min.min(p);self.max=self.max.max(p)} }

pub fn graph_bounds(graph:&WorldGraph)->GraphBounds{GraphBounds{min:graph.bounds_min,max:graph.bounds_max}}

#[cfg(test)]
mod tests { use super::*; #[test] fn spatial_builder_and_route(){let p=vec![NavPoint::road(Vec3::ZERO),NavPoint::road(Vec3::new(20.0,0.0,0.0)),NavPoint::road(Vec3::new(40.0,0.0,0.0))];let g=SpatialGraphBuilder::from_points(&p,SpatialGraphConfig{connection_radius:25.0,max_neighbors:1,bidirectional:true,..Default::default()}).expect("graph");assert!(shortest_route(&g,0,2,false).expect("route").is_some());assert!(nearest_edge(&g,Vec3::new(10.0,0.0,1.0),None).is_some());}}
