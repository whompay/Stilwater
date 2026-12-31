// SPDX-License-Identifier: Apache-2.0
//! Lane graph extraction for ambient traffic.
//!
//! Retail SR1 contains a vehicle FPBB navigation surface, not authored lane
//! records.  This module turns that surface into a conservative, deterministic
//! graph.  All geometry is engine space (right handed, Y up, X mirrored).

use glam::{Vec2, Vec3};
use crate::navmesh::{NavMesh, NavMeshKind, chunk_navmeshes};
use std::collections::HashSet;
use std::fmt;

const EPS: f32 = 1.0e-5;

#[derive(Clone, Copy, Debug)]
pub struct LaneConfig {
    pub lane_width: f32,
    pub narrow_width: f32,
    pub highway_width: f32,
    pub default_speed_mps: f32,
    pub highway_speed_mps: f32,
    pub sample_spacing: f32,
    pub spur_length: f32,
}

impl Default for LaneConfig {
    fn default() -> Self {
        Self {
            lane_width: 3.5,
            narrow_width: 7.5,
            highway_width: 14.0,
            default_speed_mps: 10.0,
            highway_speed_mps: 20.0,
            sample_spacing: 3.0,
            spur_length: 5.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaneNode {
    pub id: usize,
    pub position: Vec3,
    pub width: f32,
    pub lanes: u8,
    pub junction: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaneEdge {
    pub id: usize,
    pub from: usize,
    pub to: usize,
    pub polyline: Vec<Vec3>,
    pub width: f32,
    pub lanes: u8,
    pub speed_mps: f32,
    pub bidirectional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaneHit {
    pub edge: usize,
    pub distance: f32,
    pub along: f32,
    pub position: Vec3,
    pub heading: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnPoint {
    pub position: Vec3,
    pub heading: Vec3,
    pub edge: usize,
    pub along: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaneError {
    MissingVehicleMesh,
    InvalidConfig,
    InvalidMesh(String),
}
impl fmt::Display for LaneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingVehicleMesh => write!(f, "chunk has no vehicle FPBB mesh"),
            Self::InvalidConfig => write!(f, "invalid lane configuration"),
            Self::InvalidMesh(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for LaneError {}

fn xz(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}
fn dist(a: Vec3, b: Vec3) -> f32 {
    xz(a - b).length()
}
fn lane_count(width: f32, c: LaneConfig) -> u8 {
    if width < c.narrow_width { 1 } else { 2 }
}
/// Lateral offset from the centreline for the right/left direction of a lane.
pub fn lane_offset(width: f32, lane: u8, c: LaneConfig) -> f32 {
    if lane_count(width, c) == 1 {
        0.0
    } else if lane == 0 {
        // adopt7: engine X is mirrored -> negative = the driver's right (cars were on the left).
        // Capped: the vehicle navmesh can include the sidewalks (GUESSED 3.2 m).
        -(width * 0.22).min(3.2)
    } else {
        (width * 0.22).min(3.2)
    }
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let d = b - a;
    let t = if d.length_squared() > EPS {
        ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + d * t)
}
fn project(p: Vec2, a: Vec2, b: Vec2) -> (f32, Vec2) {
    let d = b - a;
    let t = if d.length_squared() > EPS {
        ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (t, a + d * t)
}
fn sample_polyline(points: &[Vec3], spacing: f32) -> Vec<Vec3> {
    if points.len() < 2 {
        return points.to_vec();
    }
    let mut out = vec![points[0]];
    let mut carry = 0.0;
    for pair in points.windows(2) {
        let d = pair[1] - pair[0];
        let len = xz(d).length();
        if len <= EPS {
            continue;
        }
        let mut t = (spacing - carry).max(EPS);
        while t < len {
            out.push(pair[0] + d * (t / len));
            t += spacing;
        }
        carry = (len - (t - spacing)).max(0.0);
        if carry >= spacing - EPS {
            carry = 0.0;
        }
    }
    if out.last().copied() != points.last().copied() {
        out.push(*points.last().unwrap());
    }
    out
}

#[derive(Default, Clone, Debug)]
pub struct LaneGraph {
    pub nodes: Vec<LaneNode>,
    pub edges: Vec<LaneEdge>,
}

impl LaneGraph {
    pub fn from_chunk(data: &[u8]) -> Result<Self, LaneError> {
        Self::from_chunk_with(data, LaneConfig::default())
    }
    pub fn from_chunk_with(data: &[u8], c: LaneConfig) -> Result<Self, LaneError> {
        let meshes = chunk_navmeshes(data).map_err(|e| LaneError::InvalidMesh(e.to_string()))?;
        let mesh = meshes
            .vehicle
            .as_ref()
            .ok_or(LaneError::MissingVehicleMesh)?;
        Self::from_navmesh(mesh, c)
    }
    /// adopt7: road centre lines = the skeleton of the vehicle navmesh. Nodes are
    /// the midpoints of shared (curb-to-curb) triangle edges and of chunk stitch
    /// edges; each triangle links its edge midpoints (three-way triangles through
    /// their centroid). Chains between junctions / ends become polylines, short
    /// dead-end spurs are pruned, each chain gives one lane per direction.
    pub fn from_navmesh(mesh: &NavMesh, c: LaneConfig) -> Result<Self, LaneError> {
        if mesh.kind != NavMeshKind::Vehicle
            || !c.lane_width.is_finite()
            || c.lane_width <= 0.0
            || !c.narrow_width.is_finite()
            || c.narrow_width <= c.lane_width
            || !c.sample_spacing.is_finite()
            || c.sample_spacing <= 0.0
            || !c.default_speed_mps.is_finite()
            || c.default_speed_mps <= 0.0
            || !c.highway_speed_mps.is_finite()
            || c.highway_speed_mps <= 0.0
        {
            return Err(LaneError::InvalidConfig);
        }
        let nt = mesh.triangles.len();
        let mut tris = Vec::with_capacity(nt);
        for i in 0..nt {
            tris.push(mesh.triangle(i).ok_or_else(|| {
                LaneError::InvalidMesh(format!("triangle {i} has invalid vertex references"))
            })?);
        }
        let mut boundary = Vec::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            for e in 0..3 {
                if t.neighbors[e].is_none() {
                    boundary.push((tris[i][e], tris[i][(e + 1) % 3]));
                }
            }
        }
        let stitch: HashSet<(usize, usize)> = mesh.stitch_edges.iter().map(|&(t, e)| (t as usize, e as usize % 3)).collect();
        // Skeleton nodes.
        let mut pos: Vec<Vec3> = Vec::new();
        let mut is_stitch: Vec<bool> = Vec::new();
        let mut edge_node: std::collections::HashMap<(usize, usize), usize> = std::collections::HashMap::new();
        let mut tri_nodes: Vec<Vec<usize>> = vec![Vec::new(); nt];
        for i in 0..nt {
            let t = &mesh.triangles[i];
            for e in 0..3 {
                let mid = (tris[i][e] + tris[i][(e + 1) % 3]) * 0.5;
                match t.neighbors[e] {
                    Some(j) if (j as usize) < nt && j as usize != i => {
                        let k = (i.min(j as usize), i.max(j as usize));
                        let id = *edge_node.entry(k).or_insert_with(|| {
                            pos.push(mid);
                            is_stitch.push(false);
                            pos.len() - 1
                        });
                        tri_nodes[i].push(id);
                    }
                    None if stitch.contains(&(i, e)) => {
                        pos.push(mid);
                        is_stitch.push(true);
                        tri_nodes[i].push(pos.len() - 1);
                    }
                    _ => {}
                }
            }
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); pos.len()];
        let mut link = |adj: &mut Vec<Vec<usize>>, a: usize, b: usize| {
            if a != b && !adj[a].contains(&b) {
                adj[a].push(b);
                adj[b].push(a);
            }
        };
        for i in 0..nt {
            let ns = tri_nodes[i].clone();
            match ns.len() {
                2 => link(&mut adj, ns[0], ns[1]),
                3 => {
                    let cen = (tris[i][0] + tris[i][1] + tris[i][2]) / 3.0;
                    pos.push(cen);
                    is_stitch.push(false);
                    adj.push(Vec::new());
                    let cid = pos.len() - 1;
                    for n in ns {
                        link(&mut adj, n, cid);
                    }
                }
                _ => {}
            }
        }
        // Chains between key nodes (degree != 2), then prune short dead-end spurs.
        let mut alive = vec![true; pos.len()];
        let mut chains: Vec<Vec<usize>> = Vec::new();
        for _round in 0..7 {
            let deg = |n: usize, alive: &Vec<bool>| adj[n].iter().filter(|m| alive[**m]).count();
            chains.clear();
            let mut used: HashSet<(usize, usize)> = HashSet::new();
            let n = pos.len();
            for start in 0..n {
                if !alive[start] || deg(start, &alive) == 2 || deg(start, &alive) == 0 {
                    continue;
                }
                for &first in &adj[start] {
                    if !alive[first] || used.contains(&(start.min(first), start.max(first))) {
                        continue;
                    }
                    let mut chain = vec![start];
                    let (mut prev, mut cur) = (start, first);
                    loop {
                        used.insert((prev.min(cur), prev.max(cur)));
                        chain.push(cur);
                        if deg(cur, &alive) != 2 || cur == start {
                            break;
                        }
                        let Some(&next) = adj[cur].iter().find(|m| alive[**m] && **m != prev) else { break };
                        prev = cur;
                        cur = next;
                        if chain.len() > 100_000 {
                            break;
                        }
                    }
                    chains.push(chain);
                }
            }
            if _round == 6 {
                break;
            }
            let mut pruned = false;
            for ch in &chains {
                let (a, b) = (ch[0], *ch.last().unwrap());
                let len: f32 = ch.windows(2).map(|w| dist(pos[w[0]], pos[w[1]])).sum();
                let dead_a = deg(a, &alive) == 1 && !is_stitch[a];
                let dead_b = deg(b, &alive) == 1 && !is_stitch[b];
                let isolated = dead_a && dead_b && len < c.spur_length * 6.0;
                if isolated {
                    for &m in ch {
                        alive[m] = false;
                    }
                    pruned = true;
                } else if (dead_a || dead_b) && !(dead_a && dead_b) && len < c.spur_length * 4.0 {
                    let keep_end = if dead_a { b } else { a };
                    for &m in ch {
                        if m != keep_end {
                            alive[m] = false;
                        }
                    }
                    pruned = true;
                }
            }
            if !pruned {
                break;
            }
        }
        // Key nodes -> lane nodes; chains -> lane edge pairs.
        let mut ids = std::collections::HashMap::new();
        let mut nodes: Vec<LaneNode> = Vec::new();
        let mut edges: Vec<LaneEdge> = Vec::new();
        let deg_alive = |n: usize| adj[n].iter().filter(|m| alive[**m]).count();
        let mut node_of = |n: usize, nodes: &mut Vec<LaneNode>| -> usize {
            *ids.entry(n).or_insert_with(|| {
                let width = curb_width(pos[n], &boundary).max(c.lane_width);
                nodes.push(LaneNode { id: nodes.len(), position: pos[n], width, lanes: lane_count(width, c), junction: deg_alive(n) >= 3 });
                nodes.len() - 1
            })
        };
        for ch in &chains {
            if ch.len() < 2 || ch.iter().any(|m| !alive[*m]) {
                continue;
            }
            let pts: Vec<Vec3> = ch.iter().map(|m| pos[*m]).collect();
            let length = Self::polyline_length(&pts);
            if length < 0.5 {
                continue;
            }
            let mut centre = sample_polyline(&pts, c.sample_spacing);
            // Light smoothing (ends fixed): the midpoint chain zigzags slightly.
            for _ in 0..2 {
                let prev = centre.clone();
                for k in 1..centre.len().saturating_sub(1) {
                    centre[k] = prev[k - 1] * 0.25 + prev[k] * 0.5 + prev[k + 1] * 0.25;
                }
            }
            let widths: Vec<f32> = centre.iter().map(|p| curb_width(*p, &boundary)).collect();
            let mut ws = widths.clone();
            ws.sort_by(|a, b| a.total_cmp(b));
            let width = ws[ws.len() / 2].max(c.lane_width).min(80.0);
            let lanes = lane_count(width, c);
            let speed = if width >= c.highway_width { c.highway_speed_mps } else { c.default_speed_mps };
            let off = lane_offset(width, 0, c);
            let a = offset_polyline(&centre, off);
            let mut b = offset_polyline(&centre, -off);
            b.reverse();
            let na = node_of(ch[0], &mut nodes);
            let nb = node_of(*ch.last().unwrap(), &mut nodes);
            let id = edges.len();
            edges.push(LaneEdge { id, from: na, to: nb, polyline: a, width, lanes, speed_mps: speed, bidirectional: true });
            let id = edges.len();
            edges.push(LaneEdge { id, from: nb, to: na, polyline: b, width, lanes, speed_mps: speed, bidirectional: true });
        }
        if nodes.is_empty() || edges.is_empty() {
            return Err(LaneError::InvalidMesh("vehicle mesh has no connected road surface".into()));
        }
        Ok(Self { nodes, edges })
    }
    /// Join chunk graphs by matching endpoint positions.  The tolerance is in meters.
    /// adopt7: grid hash instead of a linear scan (tens of thousands of nodes).
    pub fn join(graphs: impl IntoIterator<Item = Self>, tolerance: f32) -> Self {
        let mut out = Self::default();
        let tol = tolerance.max(0.01);
        let tol2 = tol * tol;
        let cell = |p: Vec3| ((p.x / tol).floor() as i64, (p.z / tol).floor() as i64);
        let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
        let mut origin: Vec<usize> = Vec::new(); // adopt7: graph index of each node
        for (gi, g) in graphs.into_iter().enumerate() {
            let mut remap = Vec::with_capacity(g.nodes.len());
            for n in g.nodes {
                let (cx, cz) = cell(n.position);
                let mut found = None;
                'search: for dx in -1..=1 {
                    for dz in -1..=1 {
                        if let Some(list) = grid.get(&(cx + dx, cz + dz)) {
                            for &id in list {
                                if out.nodes[id].position.distance_squared(n.position) <= tol2 {
                                    found = Some(id);
                                    break 'search;
                                }
                            }
                        }
                    }
                }
                let id = found.unwrap_or_else(|| {
                    let id = out.nodes.len();
                    out.nodes.push(LaneNode { id, ..n });
                    origin.push(gi);
                    grid.entry((cx, cz)).or_default().push(id);
                    id
                });
                remap.push(id);
            }
            for e in g.edges {
                let id = out.edges.len();
                out.edges.push(LaneEdge {
                    id,
                    from: remap[e.from],
                    to: remap[e.to],
                    ..e
                });
            }
        }
        // adopt7: dead ends of one chunk that stop short of the next chunk's
        // dead end (within 8 m) get a connecting lane pair.
        let mut deg = vec![0usize; out.nodes.len()];
        for e in &out.edges {
            deg[e.from] += 1;
        }
        let ends: Vec<usize> = (0..out.nodes.len()).filter(|&n| deg[n] == 1).collect();
        let reach = 8.0f32;
        let ecell = |p: Vec3| ((p.x / reach).floor() as i64, (p.z / reach).floor() as i64);
        let mut egrid: std::collections::HashMap<(i64, i64), Vec<usize>> = std::collections::HashMap::new();
        for &n in &ends {
            egrid.entry(ecell(out.nodes[n].position)).or_default().push(n);
        }
        let mut linked = HashSet::new();
        for &n in &ends {
            let p = out.nodes[n].position;
            let (cx, cz) = ecell(p);
            let mut best: Option<(f32, usize)> = None;
            for dx in -1..=1 {
                for dz in -1..=1 {
                    for &m in egrid.get(&(cx + dx, cz + dz)).map(|v| v.as_slice()).unwrap_or(&[]) {
                        if m == n || origin.get(m) == origin.get(n) {
                            continue;
                        }
                        let d = out.nodes[m].position.distance(p);
                        if d <= reach && best.is_none_or(|b| d < b.0) {
                            best = Some((d, m));
                        }
                    }
                }
            }
            if let Some((_, m)) = best {
                if !linked.insert((n.min(m), n.max(m))) {
                    continue;
                }
                let (a, b) = (out.nodes[n].position, out.nodes[m].position);
                let width = out.nodes[n].width.min(out.nodes[m].width);
                let off = lane_offset(width, 0, LaneConfig::default()); // adopt7
                let centre = vec![a, b];
                let la = offset_polyline(&centre, off);
                let mut lb = offset_polyline(&centre, -off);
                lb.reverse();
                let id = out.edges.len();
                out.edges.push(LaneEdge { id, from: n, to: m, polyline: la, width, lanes: 1, speed_mps: 10.0, bidirectional: true });
                let id = out.edges.len();
                out.edges.push(LaneEdge { id, from: m, to: n, polyline: lb, width, lanes: 1, speed_mps: 10.0, bidirectional: true });
            }
        }
        out
    }
    pub fn polyline_length(points: &[Vec3]) -> f32 {
        points.windows(2).map(|p| dist(p[0], p[1])).sum()
    }
    pub fn sample_edge(&self, edge: usize, distance: f32) -> Option<(Vec3, Vec3)> {
        let e = self.edges.get(edge)?;
        sample_at(
            &e.polyline,
            distance.clamp(0.0, Self::polyline_length(&e.polyline)),
        )
    }
    pub fn nearest_lane(&self, p: Vec3) -> Option<LaneHit> {
        let mut best = None;
        for e in &self.edges {
            let mut along = 0.0;
            for pair in e.polyline.windows(2) {
                let (t, q) = project(xz(p), xz(pair[0]), xz(pair[1]));
                let d = q.distance(xz(p));
                if best.map_or(true, |h: LaneHit| d < h.distance) {
                    let h = (pair[1] - pair[0]).normalize_or_zero();
                    best = Some(LaneHit {
                        edge: e.id,
                        distance: d,
                        along: along + dist(pair[0], pair[1]) * t,
                        position: Vec3::new(q.x, p.y, q.y),
                        heading: h,
                    });
                }
                along += dist(pair[0], pair[1]);
            }
        }
        best
    }
    /// Lanes leaving `at_junction` after `lane` (adopt7: outgoing only; the
    /// U-turn twin is returned only at a dead end).
    pub fn next_lanes(&self, lane: usize, at_junction: usize) -> Vec<usize> {
        let Some(n) = self.nodes.get(at_junction) else {
            return Vec::new();
        };
        let came_from = self.edges.get(lane).map(|e| e.from);
        let out: Vec<usize> = self
            .edges
            .iter()
            .filter(|e| e.id != lane && e.from == n.id)
            .map(|e| e.id)
            .collect();
        let forward: Vec<usize> = out.iter().copied().filter(|&e| Some(self.edges[e].to) != came_from).collect();
        if forward.is_empty() { out } else { forward }
    }
    pub fn connected_components(&self) -> usize {
        let mut seen = vec![false; self.nodes.len()];
        let mut count = 0;
        for root in 0..self.nodes.len() {
            if seen[root] {
                continue;
            }
            count += 1;
            let mut stack = vec![root];
            seen[root] = true;
            while let Some(n) = stack.pop() {
                for e in &self.edges {
                    let m = if e.from == n {
                        Some(e.to)
                    } else if e.to == n {
                        Some(e.from)
                    } else {
                        None
                    };
                    if let Some(m) = m {
                        if !seen[m] {
                            seen[m] = true;
                            stack.push(m);
                        }
                    }
                }
            }
        }
        count
    }
    /// Check sampled edge points against the source vehicle surface and its
    /// open-edge curb. This is intended for the real-data adoption test.
    pub fn validate_against_navmesh(&self, mesh: &NavMesh, clearance: f32) -> Result<(), String> {
        let mut boundary = Vec::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            for e in 0..3 {
                if t.neighbors[e].is_none() {
                    let tri = mesh
                        .triangle(i)
                        .ok_or_else(|| format!("bad triangle {i}"))?;
                    boundary.push((tri[e], tri[(e + 1) % 3]));
                }
            }
        }
        for e in &self.edges {
            let len = Self::polyline_length(&e.polyline);
            let mut d = 0.0;
            while d <= len + 0.01 {
                let Some((p, _)) = sample_at(&e.polyline, d.min(len)) else {
                    return Err(format!("edge {} has no samples", e.id));
                };
                let on = (0..mesh.triangles.len())
                    .any(|i| mesh.triangle(i).is_some_and(|t| inside_xz(p, &t)));
                if !on {
                    return Err(format!("edge {} leaves vehicle mesh at {:?}", e.id, p));
                }
                let curb = boundary
                    .iter()
                    .map(|(a, b)| segment_distance(xz(p), xz(*a), xz(*b)))
                    .fold(f32::INFINITY, f32::min);
                if curb < clearance {
                    return Err(format!("edge {} is {curb:.2} m from curb", e.id));
                }
                d += (clearance.max(0.25)).min(1.0);
            }
        }
        Ok(())
    }
    pub fn spawn_points(&self, around: Vec3, rmin: f32, rmax: f32) -> Vec<SpawnPoint> {
        self.edges
            .iter()
            .filter_map(|e| {
                let len = Self::polyline_length(&e.polyline);
                let mid = e.polyline.first()?.lerp(*e.polyline.last()?, 0.5);
                let d = dist(mid, around);
                (d >= rmin && d <= rmax).then(|| {
                    let (p, h) = sample_at(&e.polyline, len * 0.5).unwrap();
                    SpawnPoint {
                        position: p,
                        heading: h,
                        edge: e.id,
                        along: len * 0.5,
                    }
                })
            })
            .collect()
    }
    pub fn write_pgm(
        &self,
        path: impl AsRef<std::path::Path>,
        scale: f32,
    ) -> Result<(), std::io::Error> {
        let scale = scale.max(1.0);
        let (min, max) = self.edges.iter().flat_map(|e| e.polyline.iter()).fold(
            (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
            |(lo, hi), p| {
                let q = xz(*p);
                (lo.min(q), hi.max(q))
            },
        );
        let w = ((max.x - min.x) * scale).ceil() as usize + 5;
        let h = ((max.y - min.y) * scale).ceil() as usize + 5;
        let mut pix = vec![255u8; w * h];
        for e in &self.edges {
            for p in &e.polyline {
                let x = ((p.x - min.x) * scale) as usize;
                let y = ((p.z - min.y) * scale) as usize;
                if x < w && y < h {
                    pix[(h - 1 - y) * w + x] = 0;
                }
            }
        }
        let mut b = Vec::new();
        b.extend_from_slice(format!("P5\n{} {}\n255\n", w, h).as_bytes());
        b.extend_from_slice(&pix);
        std::fs::write(path, b)
    }
}

fn curb_width(p: Vec3, boundary: &[(Vec3, Vec3)]) -> f32 {
    let d = boundary
        .iter()
        .map(|(a, b)| segment_distance(xz(p), xz(*a), xz(*b)))
        .fold(f32::INFINITY, f32::min);
    (d * 2.0).clamp(0.1, 80.0)
}
fn offset_polyline(points: &[Vec3], offset: f32) -> Vec<Vec3> {
    points
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let a = points[i.saturating_sub(1)];
            let b = points[(i + 1).min(points.len() - 1)];
            let d = xz(b - a).normalize_or_zero();
            let n = Vec2::new(-d.y, d.x);
            *p + Vec3::new(n.x * offset, 0.0, n.y * offset)
        })
        .collect()
}
fn sample_at(points: &[Vec3], mut at: f32) -> Option<(Vec3, Vec3)> {
    for pair in points.windows(2) {
        let d = dist(pair[0], pair[1]);
        if d > EPS {
            if at <= d {
                let t = at / d;
                return Some((
                    pair[0].lerp(pair[1], t),
                    (pair[1] - pair[0]).normalize_or_zero(),
                ));
            }
            at -= d;
        }
    }
    points
        .windows(2)
        .last()
        .map(|p| (p[1], (p[1] - p[0]).normalize_or_zero()))
}
fn inside_xz(p: Vec3, t: &[Vec3; 3]) -> bool {
    let q = xz(p);
    let a = xz(t[0]);
    let b = xz(t[1]);
    let c = xz(t[2]);
    let s1 = (b - a).perp_dot(q - a);
    let s2 = (c - b).perp_dot(q - b);
    let s3 = (a - c).perp_dot(q - c);
    (s1 >= -1e-3 && s2 >= -1e-3 && s3 >= -1e-3) || (s1 <= 1e-3 && s2 <= 1e-3 && s3 <= 1e-3)
}

/// A pure-pursuit follower over a lane polyline.  It deliberately has no
/// renderer, physics, or executable dependency and is safe to step with bad dt.
#[derive(Clone, Debug)]
pub struct LaneFollower {
    pub edge: usize,
    pub position: Vec3,
    pub heading: Vec3,
    pub speed: f32,
    pub target_speed: f32,
    pub progress: f32,
}
impl LaneFollower {
    pub fn new(graph: &LaneGraph, spawn: SpawnPoint) -> Option<Self> {
        let (p, h) = graph.sample_edge(spawn.edge, spawn.along)?;
        Some(Self {
            edge: spawn.edge,
            position: p,
            heading: h,
            speed: 0.0,
            target_speed: graph.edges[spawn.edge].speed_mps,
            progress: spawn.along,
        })
    }
    pub fn step(&mut self, graph: &LaneGraph, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        let Some(e) = graph.edges.get(self.edge) else {
            return;
        };
        self.target_speed = e.speed_mps;
        self.speed += (self.target_speed - self.speed).clamp(-5.0 * dt, 3.0 * dt);
        self.progress += self.speed * dt;
        let len = LaneGraph::polyline_length(&e.polyline);
        if self.progress > len {
            self.progress = len;
            if let Some(next) = graph.next_lanes(self.edge, e.to).into_iter().next() {
                self.edge = next;
                self.progress = 0.0;
            }
        }
        if let Some((p, h)) = graph.sample_edge(self.edge, self.progress) {
            self.position = p;
            self.heading = h;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navmesh::{NavMeshKind, NavTriangle};
    fn mesh() -> NavMesh {
        let p = vec![
            Vec3::new(-5.0, 0.0, 0.0),
            Vec3::new(5.0, 0.0, 0.0),
            Vec3::new(-5.0, 0.0, 20.0),
            Vec3::new(5.0, 0.0, 20.0),
            Vec3::new(-5.0, 0.0, 40.0),
            Vec3::new(5.0, 0.0, 40.0),
        ];
        let t = vec![
            NavTriangle {
                vertices: [0, 1, 2],
                neighbors: [None, Some(1), None],
                link: None,
                flags: 0,
            },
            NavTriangle {
                vertices: [1, 3, 2],
                neighbors: [None, Some(2), Some(0)],
                link: None,
                flags: 0,
            },
            NavTriangle {
                vertices: [2, 3, 4],
                neighbors: [Some(1), Some(3), None],
                link: None,
                flags: 0,
            },
            NavTriangle {
                vertices: [3, 5, 4],
                neighbors: [None, None, Some(2)],
                link: None,
                flags: 0,
            },
        ];
        NavMesh {
            kind: NavMeshKind::Vehicle,
            points: p,
            triangles: t,
            bounds_min: Vec3::new(-5.0, 0.0, 0.0),
            bounds_max: Vec3::new(5.0, 0.0, 40.0),
            stitch_edges: vec![],
            extra_counts: [0; 4],
        }
    }
    #[test]
    fn builds_centerline_and_junction_flags() {
        let g = LaneGraph::from_navmesh(&mesh(), LaneConfig::default()).unwrap();
        assert!(!g.nodes.is_empty());
        assert!(!g.edges.is_empty());
        assert!(g.edges.iter().all(|e| e.polyline.len() >= 2));
    }
    #[test]
    fn malformed_is_error() {
        assert!(LaneGraph::from_chunk(&[0; 64]).is_err());
    }
    #[test]
    fn follower_samples() {
        let g = LaneGraph::from_navmesh(&mesh(), LaneConfig::default()).unwrap();
        let s = g
            .spawn_points(Vec3::new(0.0, 0.0, 20.0), 0.0, 100.0)
            .pop()
            .unwrap();
        let mut f = LaneFollower::new(&g, s).unwrap();
        for _ in 0..600 {
            f.step(&g, 0.1);
        }
        assert!(f.position.is_finite());
    }
    #[test]
    fn real_chunks_when_loose_or_packs_are_configured() {
        let Some(root) =
            std::env::var_os("SR1_LOOSE").or_else(|| std::env::var_os("SR1_PACKFILES"))
        else {
            return;
        };
        let root = root.to_string_lossy();
        let packs = sr_formats::vpp::PackSet::open_dir(root.as_ref()).ok();
        let mut gs = Vec::new();
        for n in 1..=6 {
            let name = format!("sr_chunk{n:02}.bbchunk_xbox2");
            let bytes = std::fs::read(std::path::Path::new(root.as_ref()).join(&name))
                .ok()
                .or_else(|| packs.as_ref().and_then(|p| p.read(&name).ok()));
            let Some(bytes) = bytes else { continue };
            let nav = crate::navmesh::chunk_navmeshes(&bytes).expect("vehicle navmesh sections");
            let Some(mesh) = nav.vehicle.as_ref() else {
                continue;
            };
            let g = LaneGraph::from_navmesh(mesh, LaneConfig::default()).expect("lane graph");
            g.validate_against_navmesh(mesh, 1.3)
                .expect("lane clearance");
            assert!(
                g.nodes.iter().any(|n| n.junction),
                "{name}: crossroads should produce a junction"
            );
            gs.push(g);
        }
        if gs.len() == 6 {
            let j = LaneGraph::join(gs, 2.0);
            assert_eq!(
                j.connected_components(),
                1,
                "01-06 road graph must join across chunks"
            );
        } else {
            assert!(!gs.is_empty(), "no readable sr_chunk01..06 files");
        }
    }
}
