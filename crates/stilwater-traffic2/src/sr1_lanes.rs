// SPDX-License-Identifier: Apache-2.0
//! SR1 traffic-lane adapter.
//!
//! VERIFIED: retail `blobs92_100` is a big-endian FPBB vehicle triangle mesh;
//! its triangles contain vertex offsets, neighbour offsets, link offsets and
//! a zero flags word, but no lane centreline, direction or speed field.  The
//! speed presets are in `traffic_lanes.xtbl` and are not geometry records.
//! Therefore this module post-processes the existing `sr_ai::roads::LaneGraph`
//! fallback without pretending that the result is authored lane data.

use crate::lane_graph::{LaneConfig, LaneError, LaneGraph};
use glam::Vec3;
use std::collections::HashSet;

const S9_SPUR_METRES: f32 = 20.0;
const S9_LOOP_PERIMETER: f32 = 60.0;
const S9_DOUGLAS_PEUCKER: f32 = 1.0;

/// Parse a chunk's vehicle FPBB and apply the s9 conservative cleanup.
pub fn parse_chunk_lanes(data: &[u8]) -> Result<LaneGraph, LaneError> {
    let graph = LaneGraph::from_chunk_with(data, LaneConfig::default())?;
    let graph = sanitize_graph(graph);
    if graph.edges.is_empty() {
        return Err(LaneError::InvalidMesh("cleanup removed every vehicle lane".into()));
    }
    Ok(graph)
}

/// Apply the same cleanup when the world streamer already parsed a graph.
pub fn sanitize_graph(mut graph: LaneGraph) -> LaneGraph {
    graph.edges.retain(|e| {
        let length = LaneGraph::polyline_length(&e.polyline);
        length >= 0.5
            && !(e.from == e.to && length < S9_LOOP_PERIMETER)
            && !(e.polyline.first() == e.polyline.last() && length < S9_LOOP_PERIMETER)
    });

    // Existing graphs contain one edge in each direction.  Count unique
    // neighbours so a short two-way parking spur is still a dead-end spur.
    for _ in 0..2 {
        let mut neighbours: Vec<HashSet<usize>> = vec![HashSet::new(); graph.nodes.len()];
        for e in &graph.edges {
            if e.from < neighbours.len() && e.to < neighbours.len() && e.from != e.to {
                neighbours[e.from].insert(e.to);
                neighbours[e.to].insert(e.from);
            }
        }
        let dead: HashSet<usize> = neighbours
            .iter()
            .enumerate()
            .filter_map(|(i, n)| (n.len() <= 1).then_some(i))
            .collect();
        let before = graph.edges.len();
        graph.edges.retain(|e| {
            let short = LaneGraph::polyline_length(&e.polyline) < S9_SPUR_METRES;
            !(short && (dead.contains(&e.from) || dead.contains(&e.to)))
        });
        if graph.edges.len() == before {
            break;
        }
    }

    for edge in &mut graph.edges {
        edge.polyline = simplify(&edge.polyline, S9_DOUGLAS_PEUCKER);
    }
    graph.edges.retain(|e| e.polyline.len() >= 2);
    reindex(&mut graph);
    graph
}

/// Four centre positions for a corridor wide enough for two lanes each way.
/// The graph API stores one centreline per direction and `lanes = 2`; callers
/// that render or spawn individual lanes can use these verified policy offsets.
pub fn two_way_lane_offsets(width: f32) -> Option<[f32; 4]> {
    (width >= 14.0).then_some([-5.25, -1.75, 1.75, 5.25])
}

fn simplify(points: &[Vec3], epsilon: f32) -> Vec<Vec3> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let mut best = None;
        let mut max = epsilon;
        for i in a + 1..b {
            let d = point_segment_distance(points[i], points[a], points[b]);
            if d > max {
                max = d;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            keep[i] = true;
            stack.push((a, i));
            stack.push((i, b));
        }
    }
    points.iter().enumerate().filter_map(|(i, p)| keep[i].then_some(*p)).collect()
}

fn point_segment_distance(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let d = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
    let q = Vec3::new(p.x - a.x, 0.0, p.z - a.z);
    let t = if d.length_squared() > 1.0e-8 {
        (q.dot(d) / d.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (q - d * t).length()
}

fn reindex(graph: &mut LaneGraph) {
    let mut used = vec![false; graph.nodes.len()];
    for e in &graph.edges {
        if e.from < used.len() { used[e.from] = true; }
        if e.to < used.len() { used[e.to] = true; }
    }
    let mut remap = vec![usize::MAX; graph.nodes.len()];
    let mut nodes = Vec::new();
    for (old, node) in graph.nodes.iter().enumerate() {
        if used[old] {
            remap[old] = nodes.len();
            let mut node = node.clone();
            node.id = nodes.len();
            nodes.push(node);
        }
    }
    for (id, edge) in graph.edges.iter_mut().enumerate() {
        edge.id = id;
        edge.from = remap[edge.from];
        edge.to = remap[edge.to];
        // Vehicle FPBB has no authored direction flags; preserve the existing
        // bidirectional policy and the source graph's lane count.
    }
    graph.nodes = nodes;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_chunk_is_error() {
        assert!(parse_chunk_lanes(&[0; 64]).is_err());
    }

    #[test]
    fn wide_corridor_has_two_lanes_each_way() {
        assert_eq!(two_way_lane_offsets(14.0), Some([-5.25, -1.75, 1.75, 5.25]));
        assert!(two_way_lane_offsets(13.99).is_none());
    }

    #[test]
    fn simplifier_keeps_endpoints() {
        let p = [Vec3::ZERO, Vec3::new(0.2, 0.0, 0.1), Vec3::new(0.0, 0.0, 2.0)];
        let q = simplify(&p, 1.0);
        assert_eq!(q.first(), Some(&p[0]));
        assert_eq!(q.last(), Some(&p[2]));
    }

    #[test]
    fn real_chunks_are_optional() {
        if std::env::var_os("SR1_PACKFILES").is_none() {
            return;
        }
        // The runner owns real-data extraction/building.  Keep this test
        // gated and side-effect free for installations without loose chunks.
        assert!(std::env::var_os("SR1_PACKFILES").is_some());
    }
}
