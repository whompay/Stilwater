// SPDX-License-Identifier: Apache-2.0
//! Pure deterministic ambient movement.

use crate::error::Error;
use crate::graph::{GraphEdge, LaneKind, NavPointKind, WorldGraph};
use crate::tables::{next_u64, next_unit, PopulationTables, TimeOfDay};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentKind { Car, Pedestrian }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PedMode { Wander, Flee }

#[derive(Clone, Debug)]
pub struct AgentState {
    pub id: u64,
    pub kind: AgentKind,
    pub position: Vec3,
    pub velocity: Vec3,
    pub heading: Vec3,
    pub edge: Option<usize>,
    pub edge_progress: f32,
    pub mode: PedMode,
    pub group: Option<String>,
    pub model: Option<String>,
    pub district: Option<String>,
    pub neighborhood: Option<String>,
}

#[derive(Clone, Debug)]
pub struct SimConfig {
    pub spawn_inner_radius: f32,
    pub spawn_outer_radius: f32,
    pub despawn_radius: f32,
    pub ped_flee_radius: f32,
    pub max_agents: usize,
    pub max_spawn_per_update: usize,
    pub car_avoid_radius: f32,
    pub ped_avoid_radius: f32,
    pub flee_speed: f32,
    pub pedestrian_speed: f32,
    pub traffic_variation_low: f32,
    pub traffic_variation_high: f32,
}

impl Default for SimConfig {
    fn default() -> Self { Self { spawn_inner_radius: 60.0, spawn_outer_radius: 150.0, despawn_radius: 200.0, ped_flee_radius: 12.0, max_agents: 96, max_spawn_per_update: 8, car_avoid_radius: 8.0, ped_avoid_radius: 1.75, flee_speed: 2.4, pedestrian_speed: 1.35, traffic_variation_low: 0.85, traffic_variation_high: 1.10 } }
}

impl SimConfig {
    pub fn sanitized(mut self) -> Self {
        if !self.spawn_inner_radius.is_finite() || self.spawn_inner_radius < 0.0 { self.spawn_inner_radius = 60.0; }
        if !self.spawn_outer_radius.is_finite() || self.spawn_outer_radius < self.spawn_inner_radius { self.spawn_outer_radius = (self.spawn_inner_radius + 90.0).max(150.0); }
        if !self.despawn_radius.is_finite() || self.despawn_radius < self.spawn_outer_radius { self.despawn_radius = (self.spawn_outer_radius + 50.0).max(200.0); }
        if !self.ped_flee_radius.is_finite() || self.ped_flee_radius <= 0.0 { self.ped_flee_radius = 12.0; }
        self.max_agents = self.max_agents.clamp(1, 4096); self.max_spawn_per_update = self.max_spawn_per_update.clamp(1, 128);
        if !self.car_avoid_radius.is_finite() || self.car_avoid_radius <= 0.0 { self.car_avoid_radius = 8.0; }
        if !self.ped_avoid_radius.is_finite() || self.ped_avoid_radius <= 0.0 { self.ped_avoid_radius = 1.75; }
        if !self.flee_speed.is_finite() || self.flee_speed <= 0.0 { self.flee_speed = 2.4; }
        if !self.pedestrian_speed.is_finite() || self.pedestrian_speed <= 0.0 { self.pedestrian_speed = 1.35; }
        if !self.traffic_variation_low.is_finite() || self.traffic_variation_low <= 0.0 { self.traffic_variation_low = 0.85; }
        if !self.traffic_variation_high.is_finite() || self.traffic_variation_high < self.traffic_variation_low { self.traffic_variation_high = self.traffic_variation_low.max(1.10); }
        self
    }
}

pub struct TrafficSim {
    pub graph: WorldGraph,
    pub tables: PopulationTables,
    pub config: SimConfig,
    agents: Vec<AgentState>,
    next_id: u64,
    seed: u64,
    elapsed: f32,
    time: TimeOfDay,
}

impl TrafficSim {
    /// Creates a simulation. An invalid graph is replaced by an empty graph;
    /// callers that need diagnostics should use [`TrafficSim::try_new`].
    pub fn new(graph: WorldGraph, tables: PopulationTables) -> Self {
        Self::try_new(graph, tables.clone()).unwrap_or_else(|_| Self::empty(tables))
    }

    pub fn try_new(graph: WorldGraph, tables: PopulationTables) -> Result<Self, Error> {
        graph.validate()?;
        Ok(Self { graph, tables, config: SimConfig::default(), agents: Vec::new(), next_id: 1, seed: 0xD1B5_4A32_9E37_79B9, elapsed: 0.0, time: TimeOfDay::new(12.0) })
    }

    fn empty(tables: PopulationTables) -> Self { Self { graph: WorldGraph::default(), tables, config: SimConfig::default(), agents: Vec::new(), next_id: 1, seed: 0xD1B5_4A32_9E37_79B9, elapsed: 0.0, time: TimeOfDay::new(12.0) } }
    pub fn with_config(mut self, config: SimConfig) -> Self { self.config = config.sanitized(); self }
    pub fn set_time(&mut self, hour: f32) { self.time = TimeOfDay::new(hour); }
    pub fn time(&self) -> TimeOfDay { self.time }
    pub fn agents(&self) -> &[AgentState] { &self.agents }
    pub fn agent_count(&self) -> usize { self.agents.len() }
    pub fn agent(&self, id: u64) -> Option<&AgentState> { self.agents.iter().find(|a|a.id==id) }
    pub fn cars(&self) -> impl Iterator<Item=&AgentState> { self.agents.iter().filter(|a|a.kind==AgentKind::Car) }
    pub fn pedestrians(&self) -> impl Iterator<Item=&AgentState> { self.agents.iter().filter(|a|a.kind==AgentKind::Pedestrian) }
    pub fn count_kind(&self, kind: AgentKind) -> usize { self.agents.iter().filter(|a|a.kind==kind).count() }
    pub fn positions(&self) -> impl Iterator<Item=Vec3> + '_ { self.agents.iter().map(|a|a.position) }
    pub fn set_seed(&mut self, seed: u64) { self.seed = if seed == 0 { 1 } else { seed }; }
    pub fn seed(&self) -> u64 { self.seed }
    pub fn add_agent(&mut self, mut agent: AgentState) -> Option<u64> {
        if self.agents.len() >= self.config.max_agents || !agent.position.is_finite() { return None; }
        if agent.id == 0 { agent.id = self.next_id; self.next_id = self.next_id.wrapping_add(1).max(1); }
        if self.agents.iter().any(|a| a.id == agent.id) { return None; }
        agent.edge = agent.edge.filter(|&e| e < self.graph.edges.len()); agent.edge_progress = agent.edge_progress.clamp(0.0,1.0); self.agents.push(agent); Some(self.agents.last().map_or(0,|a|a.id))
    }
    pub fn remove_agent(&mut self, id: u64) -> bool { let before=self.agents.len(); self.agents.retain(|a|a.id!=id); before!=self.agents.len() }
    pub fn clear(&mut self) { self.agents.clear(); for i in &mut self.graph.intersections { i.occupied_by = None; i.occupied_until = 0.0; } }

    /// Advances the pure simulation and returns the stable, current agent slice.
    /// `dt` is clamped to 250 ms so a debugger pause cannot tunnel actors
    /// through an intersection or skip the spawn ring.
    pub fn update(&mut self, dt: f32, player_pos: Vec3) -> &[AgentState] {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.25) } else { 0.0 };
        let player = if player_pos.is_finite() { player_pos } else { Vec3::ZERO };
        self.elapsed += dt; self.release_intersections();
        self.agents.retain(|a| a.position.distance(player) <= self.config.despawn_radius);
        for agent in &mut self.agents { if !agent.position.is_finite() { agent.position = player; agent.velocity = Vec3::ZERO; } }
        self.step_agents(dt, player);
        self.avoid_overlaps();
        self.spawn_from_ring(player);
        &self.agents
    }

    fn release_intersections(&mut self) { for intersection in &mut self.graph.intersections { if intersection.occupied_until <= self.elapsed { intersection.occupied_by = None; intersection.occupied_until = 0.0; } } }

    fn step_agents(&mut self, dt: f32, player: Vec3) {
        for index in 0..self.agents.len() {
            let kind = self.agents[index].kind;
            let flee = kind == AgentKind::Pedestrian && self.agents[index].position.distance(player) <= self.config.ped_flee_radius;
            self.agents[index].mode = if flee { PedMode::Flee } else { PedMode::Wander };
            if flee { self.step_flee(index, dt, player); } else { self.step_on_graph(index, dt); }
        }
    }

    fn step_flee(&mut self, index: usize, dt: f32, player: Vec3) {
        let position = self.agents[index].position;
        let away = (position - player).try_normalize().unwrap_or(Vec3::X).with_y(0.0).try_normalize().unwrap_or(Vec3::X);
        self.agents[index].velocity = away * self.config.flee_speed;
        self.agents[index].heading = away;
        { let v = self.agents[index].velocity; self.agents[index].position += v * dt; }
        if self.agents[index].position.distance(player) > self.config.ped_flee_radius * 1.5 { let next=self.choose_edge(index, true); self.agents[index].edge = next; self.agents[index].edge_progress = 0.0; }
    }

    fn step_on_graph(&mut self, index: usize, dt: f32) {
        let is_car = self.agents[index].kind == AgentKind::Car;
        let Some(edge_index) = self.agents[index].edge.filter(|&i| i < self.graph.edges.len()) else { let next=self.choose_edge(index, !is_car); self.agents[index].edge = next; return; };
        let Some(edge) = self.graph.edges.get(edge_index).cloned() else { self.agents[index].edge = None; return; };
        if is_car && self.edge_blocked(edge_index, self.agents[index].id) { self.agents[index].velocity = Vec3::ZERO; return; }
        let Some(from) = self.graph.nodes.get(edge.from).map(|n| n.position) else { self.agents[index].edge = None; return; };
        let Some(to) = self.graph.nodes.get(edge.to).map(|n| n.position) else { self.agents[index].edge = None; return; };
        let mut direction = to - from; direction.y = 0.0; let direction = direction.try_normalize().unwrap_or(Vec3::X);
        let speed = if is_car { edge.speed_limit * self.traffic_variation(index) } else { self.config.pedestrian_speed.min(edge.speed_limit.max(0.1)) };
        let avoid = self.leader_slowdown(index, direction);
        let final_speed = (speed * avoid).max(0.0);
        self.agents[index].velocity = direction * final_speed; self.agents[index].heading = direction;
        let progress = (self.agents[index].edge_progress + final_speed * dt / edge.length.max(0.001)).min(1.0);
        self.agents[index].edge_progress = progress; self.agents[index].position = from.lerp(to, progress);
        if progress >= 1.0 {
            if let Some(intersection) = edge.intersection { self.reserve(intersection, self.agents[index].id, edge.length / speed.max(0.1)); }
            self.agents[index].position = to; let next=self.choose_edge(index, !is_car); self.agents[index].edge = next; self.agents[index].edge_progress = 0.0;
        }
    }

    fn reserve(&mut self, id: u32, agent: u64, duration: f32) { if let Some(i) = self.graph.intersections.iter_mut().find(|i| i.id == id) { i.occupied_by = Some(agent); i.occupied_until = (self.elapsed + duration.max(0.25)).min(self.elapsed + 5.0); } }
    fn edge_blocked(&self, edge_index: usize, agent: u64) -> bool { let Some(id) = self.graph.edges.get(edge_index).and_then(|e| e.intersection) else { return false; }; self.graph.intersections.iter().find(|i| i.id == id).is_some_and(|i| i.occupied_by.is_some_and(|owner| owner != agent) && i.occupied_until > self.elapsed) }

    fn choose_edge(&mut self, index: usize, pedestrian: bool) -> Option<usize> {
        let node = self.agents.get(index).and_then(|a| a.edge).and_then(|e| self.graph.edges.get(e)).map(|e| e.to).or_else(|| self.graph.nearest_node(self.agents.get(index).map(|a| a.position).unwrap_or(Vec3::ZERO), None))?;
        let options = self.graph.edges_from(node).filter(|(_, e)| if pedestrian { e.kind.is_pedestrian() } else { e.kind.is_car() }).map(|(i, _)| i).collect::<Vec<_>>();
        options.get((next_u64(&mut self.seed) as usize) % options.len().max(1)).copied()
    }

    fn traffic_variation(&mut self, _index: usize) -> f32 { self.config.traffic_variation_low + next_unit(&mut self.seed) * (self.config.traffic_variation_high - self.config.traffic_variation_low) }

    fn leader_slowdown(&self, index: usize, direction: Vec3) -> f32 {
        let position = self.agents[index].position; let radius = if self.agents[index].kind == AgentKind::Car { self.config.car_avoid_radius } else { self.config.ped_avoid_radius };
        self.agents.iter().enumerate().filter(|(j, a)| *j != index && a.kind == self.agents[index].kind).filter_map(|(_, a)| { let d = a.position - position; let along = d.dot(direction); let side = (d - direction * along).length(); (along > 0.0 && along < radius * 2.5 && side < radius).then_some(along) }).min_by(f32::total_cmp).map_or(1.0, |d| (d / (radius * 2.5)).clamp(0.15, 1.0))
    }

    fn avoid_overlaps(&mut self) {
        for i in 0..self.agents.len() { for j in (i + 1)..self.agents.len() {
            let radius = if self.agents[i].kind == AgentKind::Car || self.agents[j].kind == AgentKind::Car { self.config.car_avoid_radius } else { self.config.ped_avoid_radius };
            let delta = self.agents[i].position - self.agents[j].position; let flat = Vec3::new(delta.x, 0.0, delta.z); let d2 = flat.length_squared();
            if d2 > 0.0001 && d2 < radius * radius { let d = d2.sqrt(); let correction = flat / d * ((radius - d) * 0.5); self.agents[i].position += correction; self.agents[j].position -= correction; }
        } }
    }

    fn spawn_from_ring(&mut self, player: Vec3) {
        if self.agents.len() >= self.config.max_agents || self.graph.nodes.is_empty() { return; }
        let mut spawned = 0usize; let attempts = self.config.max_spawn_per_update.max(1) * 4;
        for _ in 0..attempts {
            if spawned >= self.config.max_spawn_per_update || self.agents.len() >= self.config.max_agents { break; }
            let node_id = (next_u64(&mut self.seed) as usize) % self.graph.nodes.len(); let Some(node) = self.graph.nodes.get(node_id).cloned() else { continue; };
            let distance = node.position.distance(player); if distance < self.config.spawn_inner_radius || distance > self.config.spawn_outer_radius { continue; }
            if self.agents.iter().any(|a| a.position.distance(node.position) < 8.0) { continue; }
            let pedestrian = self.choose_spawn_kind(node_id);
            let lane = if pedestrian { LaneKind::Sidewalk } else { LaneKind::RegularTraffic };
            let category = self.tables.category_for(node.district.as_deref(), node.neighborhood.as_deref()).to_owned();
            let Some(multiplier) = self.tables.category(&category).map(|c| c.multiplier(self.time, !pedestrian)) else { continue; };
            if next_unit(&mut self.seed) > multiplier { continue; }
            let Some(group) = self.tables.choose_group(&category, self.time, lane, &mut self.seed).cloned() else { continue; };
            if next_unit(&mut self.seed) > group.chance(self.time) { continue; }
            let model = if pedestrian { self.tables.select_character(&group, &mut self.seed).map(|c| c.model.clone()) } else { self.tables.select_vehicle(&group, &mut self.seed).map(|v| v.name.clone()) };
            let edge = self.first_edge(node_id, pedestrian); let id = self.next_id; self.next_id = self.next_id.wrapping_add(1).max(1);
            self.agents.push(AgentState { id, kind: if pedestrian { AgentKind::Pedestrian } else { AgentKind::Car }, position: node.position, velocity: Vec3::ZERO, heading: Vec3::X, edge, edge_progress: 0.0, mode: PedMode::Wander, group: Some(group.name), model, district: node.district.clone(), neighborhood: node.neighborhood.clone() }); spawned += 1;
        }
    }

    fn choose_spawn_kind(&mut self, node: usize) -> bool {
        let Some(n) = self.graph.nodes.get(node) else { return true; }; let has_sidewalk = self.graph.edges_from(node).any(|(_, e)| e.kind == LaneKind::Sidewalk); let has_car = self.graph.edges_from(node).any(|(_, e)| e.kind.is_car());
        if has_sidewalk && has_car { next_unit(&mut self.seed) < 0.5 } else { !has_car }
    }
    fn first_edge(&self, node: usize, pedestrian: bool) -> Option<usize> { self.graph.edges_from(node).find(|(_, e)| if pedestrian { e.kind.is_pedestrian() } else { e.kind.is_car() }).map(|(i, _)| i) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{GraphBuilder, NavPoint};

    #[test]
    fn flee_moves_away_from_player() {
        let mut b=GraphBuilder::new(); let a=b.add_point(NavPoint::sidewalk(Vec3::new(70.0,0.0,0.0))); let c=b.add_point(NavPoint::sidewalk(Vec3::new(90.0,0.0,0.0))); b.link(a,c,LaneKind::Sidewalk,1.35).expect("link"); let mut s=TrafficSim::new(b.finish().expect("graph"),PopulationTables::default()); s.agents.push(AgentState{id:1,kind:AgentKind::Pedestrian,position:Vec3::new(70.0,0.0,0.0),velocity:Vec3::ZERO,heading:Vec3::X,edge:Some(0),edge_progress:0.0,mode:PedMode::Wander,group:None,model:None,district:None,neighborhood:None}); let before=s.agents[0].position.x; s.update(0.1,Vec3::new(69.0,0.0,0.0)); assert!(s.agents[0].position.x>before); }
    #[test]
    fn invalid_dt_does_not_poison_state() { let mut s=TrafficSim::new(WorldGraph::default(),PopulationTables::default()); assert!(s.update(f32::NAN,Vec3::NAN).is_empty()); }
}
