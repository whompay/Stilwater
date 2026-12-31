// SPDX-License-Identifier: Apache-2.0
//! GPS breadcrumbs sampled along the directed city road graph.

use glam::{Vec3, Vec3Swizzles};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use stilwater_traffic2::LaneGraph;

const SPACING: f32 = 8.0;
const RECALC_DISTANCE: f32 = 6.0;

#[derive(Clone, Copy)]
struct Snap {
    edge: usize,
    along: f32,
    distance: f32,
}

// Consider nearby parallel lanes and ramps so selecting a road does not force
// a detour just because its other direction was a metre closer to the pin.
fn snaps(graph: &LaneGraph, point: Vec3, use_height: bool) -> Vec<Snap> {
    let s = snaps_r(graph, point, use_height, 90.0);
    // map64: retail GPS always routes to the nearest road; a pin > 90 m from any lane (park, water, roof) gave no route at all.
    if s.is_empty() && crate::gps64::flag("STILWATER_GPS64") { return snaps_r(graph, point, use_height, f32::INFINITY); }
    s
}

fn snaps_r(graph: &LaneGraph, point: Vec3, use_height: bool, radius: f32) -> Vec<Snap> {
    let mut snaps = Vec::new();
    for (edge, lane) in graph.edges.iter().enumerate() {
        let mut walked = 0.0;
        let mut nearest = None;
        for pair in lane.polyline.windows(2) {
            let delta = pair[1] - pair[0];
            let flat = delta.xz();
            let length = flat.length();
            if length <= f32::EPSILON {
                continue;
            }
            let t = ((point - pair[0]).xz().dot(flat) / (length * length)).clamp(0.0, 1.0);
            let offset = point - (pair[0] + delta * t);
            let distance = if use_height { offset.length() } else { offset.xz().length() };
            if distance <= radius && nearest.is_none_or(|s: Snap| distance < s.distance) {
                nearest = Some(Snap { edge, along: walked + length * t, distance });
            }
            walked += length;
        }
        snaps.extend(nearest);
    }
    snaps.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    if let Some(best) = snaps.first() {
        let limit = best.distance + 10.0;
        snaps.retain(|s| s.distance <= limit);
    }
    snaps.truncate(8);
    snaps
}

#[derive(Clone, Copy, PartialEq)]
struct Cost(f32);

impl Eq for Cost {}

impl Ord for Cost {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl PartialOrd for Cost {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

enum Previous {
    Start(Snap),
    Edge(usize),
}

#[derive(Default)]
pub struct Gps {
    last: Option<(Vec3, Vec3, bool)>,
    pub dots: std::sync::Arc<[Vec3]>,
}

impl Gps {
    pub fn update(&mut self, graph: Option<&LaneGraph>, origin: Vec3, target: Option<(Vec3, bool)>) {
        let (Some(graph), Some((target, mission))) = (graph, target) else {
            if self.last.take().is_some() {
                self.dots = Default::default();
            }
            return;
        };
        if self.last.is_some_and(|(from, to, was_mission)| {
            from.distance_squared(origin) < RECALC_DISTANCE.powi(2) && to == target && was_mission == mission
        }) {
            return;
        }
        self.last = Some((origin, target, mission));
        let t0 = std::time::Instant::now(); // gps64: recalculation cost log
        self.dots = route_dots(graph, origin, target, mission).into();
        if std::env::var("STILWATER_GPS64_QA").is_ok() { log::info!("gps64 recalc: {} dots in {:.2} ms from ({:.1},{:.1})", self.dots.len(), t0.elapsed().as_secs_f64() * 1000.0, origin.x, origin.z); }
        if let Ok(mut r) = crate::gps64::ROUTE.lock() { r.clear(); r.extend(self.dots.iter().copied()); } // gps64 QA
        crate::gps64::RECALCS.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // gps64 QA
    }
}

fn route_dots(graph: &LaneGraph, origin: Vec3, target: Vec3, target_height: bool) -> Vec<Vec3> {
    let starts = snaps(graph, origin, true);
    let ends = snaps(graph, target, target_height);
    if starts.is_empty() || ends.is_empty() {
        return Vec::new();
    }
    let mut outgoing = vec![Vec::new(); graph.nodes.len()];
    let mut lengths = Vec::with_capacity(graph.edges.len());
    for (i, edge) in graph.edges.iter().enumerate() {
        outgoing[edge.from].push(i);
        lengths.push(LaneGraph::polyline_length(&edge.polyline));
    }
    let mut cost = vec![f32::INFINITY; graph.nodes.len()];
    let mut previous: Vec<Option<Previous>> = (0..graph.nodes.len()).map(|_| None).collect();
    let mut queue = BinaryHeap::new();
    let mut best_cost = f32::INFINITY;
    let mut best = None;
    for start in starts {
        let edge = &graph.edges[start.edge];
        let access = start.distance * 3.0;
        for end in &ends {
            if end.edge == start.edge && end.along >= start.along {
                let direct = access + end.along - start.along + end.distance * 3.0;
                if direct < best_cost {
                    best_cost = direct;
                    best = Some((*end, Some(start)));
                }
            }
        }
        let d = access + lengths[start.edge] - start.along;
        if d < cost[edge.to] {
            cost[edge.to] = d;
            previous[edge.to] = Some(Previous::Start(start));
            queue.push(Reverse((Cost(d), edge.to)));
        }
    }
    while let Some(Reverse((Cost(d), node))) = queue.pop() {
        if d >= best_cost {
            break;
        }
        if d > cost[node] {
            continue;
        }
        for end in &ends {
            if graph.edges[end.edge].from == node {
                let total = d + end.along + end.distance * 3.0;
                if total < best_cost {
                    best_cost = total;
                    best = Some((*end, None));
                }
            }
        }
        for &i in &outgoing[node] {
            let next = graph.edges[i].to;
            let total = d + lengths[i];
            if total < cost[next] {
                cost[next] = total;
                previous[next] = Some(Previous::Edge(i));
                queue.push(Reverse((Cost(total), next)));
            }
        }
    }
    let mut legs = Vec::new();
    let (end, direct) = match best {
        Some(b) => b,
        None if crate::gps64::flag("STILWATER_GPS64") => {
            // map64: target only reachable against a one-way lane (or a separate lane island): retail still shows a route,
            // so lead to the reachable lane end nearest the pin (then a straight leg to it).
            let goal = ends[0];
            let gpos = graph.sample_edge(goal.edge, goal.along).map(|p| p.0).unwrap_or(target);
            let Some(node) = (0..graph.nodes.len()).filter(|&n| cost[n].is_finite())
                .min_by(|&a, &b| graph.nodes[a].position.xz().distance(gpos.xz()).total_cmp(&graph.nodes[b].position.xz().distance(gpos.xz()))) else { return Vec::new() };
            let mut chain = Vec::new();
            let mut n = node;
            loop {
                match &previous[n] {
                    Some(Previous::Start(start)) => { chain.push((start.edge, start.along, lengths[start.edge])); break; }
                    Some(Previous::Edge(i)) => { chain.push((*i, 0.0, lengths[*i])); n = graph.edges[*i].from; }
                    None => return Vec::new(),
                }
            }
            chain.reverse();
            let mut dots = sample_legs(graph, chain);
            let from = graph.nodes[node].position;
            let gap = from.xz().distance(gpos.xz());
            let steps = (gap / SPACING) as usize;
            for k in 1..=steps { dots.push(from.lerp(gpos, k as f32 / (steps + 1) as f32)); }
            return dots;
        }
        None => return Vec::new(),
    };
    if let Some(start) = direct {
        legs.push((end.edge, start.along, end.along));
    } else {
        legs.push((end.edge, 0.0, end.along));
        let mut node = graph.edges[end.edge].from;
        loop {
            let Some(step) = &previous[node] else { return Vec::new() };
            match step {
                Previous::Start(start) => {
                    legs.push((start.edge, start.along, lengths[start.edge]));
                    break;
                }
                Previous::Edge(i) => {
                    legs.push((*i, 0.0, lengths[*i]));
                    node = graph.edges[*i].from;
                }
            }
        }
        legs.reverse();
    }
    sample_legs(graph, legs)
}

fn sample_legs(graph: &LaneGraph, legs: Vec<(usize, f32, f32)>) -> Vec<Vec3> {
    let mut dots = Vec::new();
    let mut offset = SPACING * 0.5;
    for (edge, from, to) in legs {
        let mut at = from + offset;
        while at < to {
            if let Some((point, _)) = graph.sample_edge(edge, at) {
                dots.push(point);
            }
            at += SPACING;
        }
        offset = at - to;
    }
    dots
}

#[cfg(test)]
mod tests {
    use super::*;
    use stilwater_traffic2::{LaneEdge, LaneNode};

    #[test]
    fn gps_dots_follow_the_turn_with_continuous_spacing() {
        let points = [Vec3::ZERO, Vec3::X * 40.0, Vec3::new(40.0, 0.0, 40.0)];
        let graph = LaneGraph {
            nodes: points.iter().enumerate().map(|(id, &position)| LaneNode {
                id, position, width: 4.0, lanes: 1, junction: false,
            }).collect(),
            edges: points.windows(2).enumerate().map(|(id, points)| LaneEdge {
                id, from: id, to: id + 1, polyline: points.to_vec(),
                width: 4.0, lanes: 1, speed_mps: 10.0, bidirectional: false,
            }).collect(),
        };
        let dots = route_dots(&graph, points[0], points[2], true);
        assert_eq!(dots.len(), 10);
        assert_eq!(dots[4], Vec3::X * 36.0);
        assert_eq!(dots[5], Vec3::new(40.0, 0.0, 4.0));
        // play150: pin only reachable against the one-way lane: none before GPS64, since map64 (intended, gps64.rs) the route leads
        // to the nearest reachable lane end (here the start itself) and then straight to the pin.
        let against = route_dots(&graph, points[2], points[0], false);
        assert!(!against.is_empty() && against.windows(2).all(|w| w[0].distance(w[1]) <= SPACING + 1e-3));
        assert!(against[0].distance(points[2]) <= SPACING + 1e-3 && against[against.len() - 1].distance(points[0]) <= SPACING + 1e-3);

        let mut gps = Gps::default();
        gps.update(Some(&graph), points[0], Some((points[2], true)));
        assert_eq!(&*gps.dots, dots.as_slice());
        gps.update(Some(&graph), points[0], None);
        assert!(gps.dots.is_empty());
    }
}
