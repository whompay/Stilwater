// SPDX-License-Identifier: Apache-2.0
//! npc11: pedestrian navigation on the game's own per-chunk PEDESTRIAN navmesh
//! (`FPBB` blob `blobs76_84`, parsed by `sr_ai::navmesh`). The mesh covers
//! sidewalks, lots, plazas and interiors; the vehicle mesh (`blobs92_100`)
//! covers the road surface and is loaded too, only to tell "in the road".
//!
//! - Streaming: a worker thread opens its own `PackSet`, reads the city chunks
//!   near the crowd focus and parses both meshes; the main thread keeps them in
//!   [`Layer`]s with an 8 m grid for point location.
//! - Routing: triangles are nodes, shared edges (inside a chunk) and open edges
//!   with matching end points (between chunks) are links. A route = breadth
//!   first search to a random triangle 15..60 m away, portal mid points pulled
//!   in from the edges, then line-of-sight smoothing on the mesh.
//! - `--ped-check <secs>` ([`run_check`]): headless measurement (ped count, on
//!   the ped mesh / in the road / stuck) logged every game second.
//!
//! VERIFIED (sr_ai::navmesh docs + tests): the mesh layouts, ped vs vehicle
//! mesh roles. GUESSED: the meaning of triangle flags (not used here yet).

use crate::entities::Entities;
use crate::peds::{Peds, Rng};
use crate::player::Player;
use crate::world::World;
use glam::Vec3;
use sr_ai::navmesh::{NavMesh, chunk_navmeshes};
use sr_render::{FlyCamera, Renderer};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

const CELL: f32 = 8.0;
/// Chunks whose box comes within this distance of the focus get their meshes.
const LOAD_RADIUS: f32 = 280.0;
/// Vertical tolerance when locating feet on a mesh.
pub(crate) const ON_DY: f32 = 1.2;
/// Keep route points this far in from portal ends.
const EDGE_MARGIN: f32 = 0.45;
const BFS_LIMIT: usize = 6000;

// npc17: GROUND CLASS of each ped-mesh triangle = the collision texture under it (data: job 1701
// npc16_ground_dump around the church: the ped mesh covers Ter_Street01/Ter_asphalt04 roads 12150 m2,
// geDdGrass01/02 graveyard+yards 2080 m2, F15_WaBase/WaSand canal bed 620 m2, Ter_NewSideWk01/02 +
// Ter_Concrete05b + ConcreteB01 + cc_brickBroken2 + Ter_CurbPaint03 sidewalks/paths 3330 m2, floors).
// Retail walkers keep to paved ground and cross roads at junctions; so goals/spawns = Walk only,
// Road = crossing only (cheap near a junction, very expensive mid-block), Yard = never (escape only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ground {
    Walk,
    Road,
    Yard,
    Unknown,
}

/// npc17: collision texture name -> ground class (names from the retail chunks, see above).
pub(crate) fn classify_tex(name: &str) -> Ground {
    let n = name.to_ascii_lowercase();
    if n.contains("street") || n.contains("asphalt") || n.contains("road") || n.contains("hwy") || n.contains("highway") || n.contains("freeway") {
        Ground::Road
    } else if n.contains("grass") || n.contains("dirt") || n.contains("sand") || n.contains("mud") || n.contains("soil") || n.contains("lawn") || n.contains("gravel") || n.contains("_wabase") || n.contains("water") || n.contains("rock") || n.contains("ter_ground") {
        Ground::Yard
    } else {
        Ground::Walk
    }
}

/// npc17: class of every triangle of `mesh` (chunk bytes `d`): majority of 4 samples (centroid +
/// three points half way to the corners) of the closest floor collision triangle within 1.5 m.
/// Also returns (texture, class, m2) totals for the log. Runs on the ped_nav loader thread.
fn classify_layer(d: &[u8], mesh: &NavMesh) -> Option<(Vec<Ground>, Vec<(String, Ground, f32)>, Vec<GCellRec>)> {
    let chunk = sr_chunk::parse(d).ok()?;
    let (col, _) = sr_collision::extract(d).ok()?;
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for p in &mesh.points {
        lo = lo.min(*p);
        hi = hi.max(*p);
    }
    let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for t in 0..col.triangle_count() {
        let [a, b, c] = col.triangle(t);
        let (l0, l1) = (a[0].min(b[0]).min(c[0]), a[2].min(b[2]).min(c[2]));
        let (h0, h1) = (a[0].max(b[0]).max(c[0]), a[2].max(b[2]).max(c[2]));
        if h0 < lo.x - 2.0 || l0 > hi.x + 2.0 || h1 < lo.z - 2.0 || l1 > hi.z + 2.0 {
            continue;
        }
        // Only floor-like triangles, not walls.
        let (va, vb, vc) = (Vec3::from(a), Vec3::from(b), Vec3::from(c));
        if (vb - va).cross(vc - va).normalize_or_zero().y.abs() < 0.5 {
            continue;
        }
        let (x0, z0) = cell_of(l0, l1);
        let (x1, z1) = cell_of(h0, h1);
        if x1 - x0 > 40 || z1 - z0 > 40 {
            continue;
        }
        for x in x0..=x1 {
            for z in z0..=z1 {
                grid.entry((x, z)).or_default().push(t as u32);
            }
        }
    }
    let tex_of = |p: Vec3| -> Option<&str> {
        let mut best: Option<(f32, u32)> = None;
        for &t in grid.get(&cell_of(p.x, p.z))? {
            let [ca, cb, cc] = col.triangle(t as usize);
            let (ca, cb, cc) = (Vec3::from(ca), Vec3::from(cb), Vec3::from(cc));
            let Some((u, v, w)) = bary_xz(p, ca, cb, cc) else { continue };
            let dy = (ca.y * u + cb.y * v + cc.y * w - p.y).abs();
            if dy < 1.5 && best.is_none_or(|(bd, _)| dy < bd) {
                best = Some((dy, t));
            }
        }
        let (_, t) = best?;
        chunk.materials.get(*col.materials.get(t as usize)? as usize)?.diffuse.and_then(|i| chunk.texture_name(i))
    };
    let mut out = Vec::with_capacity(mesh.triangles.len());
    let mut tot: HashMap<String, (Ground, f32)> = HashMap::new();
    for i in 0..mesh.triangles.len() {
        let Some([a, b, c]) = mesh.triangle(i) else {
            out.push(Ground::Unknown);
            continue;
        };
        let m = (a + b + c) / 3.0;
        let mut votes = [0u8; 4];
        let mut name0: Option<&str> = None;
        for p in [m, (m + a) * 0.5, (m + b) * 0.5, (m + c) * 0.5] {
            let tn = tex_of(p);
            if name0.is_none() {
                name0 = tn;
            }
            let g = tn.map(classify_tex).unwrap_or(Ground::Unknown);
            votes[g as usize] += 1;
        }
        // Majority; ties go to the more restrictive class (Yard > Road > Walk > Unknown).
        let mut g = Ground::Unknown;
        let mut bv = 0u8;
        for k in [Ground::Yard, Ground::Road, Ground::Walk, Ground::Unknown] {
            if votes[k as usize] > bv {
                bv = votes[k as usize];
                g = k;
            }
        }
        out.push(g);
        let area = 0.5 * ((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)).abs();
        let e = tot.entry(name0.unwrap_or("?").to_string()).or_insert((g, 0.0));
        e.1 += area;
    }
    let mut v: Vec<(String, Ground, f32)> = tot.into_iter().map(|(k, (g, a))| (k, g, a)).collect();
    v.sort_by(|x, y| y.2.total_cmp(&x.2));
    // npc18: ground class per 1 m CELL (the per-triangle majority labelled big triangles that span
    // road AND sidewalk as all-road: player's church sidewalk was "road", map_1807).
    let mut cells: Vec<GCellRec> = Vec::new();
    for i in 0..mesh.triangles.len() {
        let Some([a, b, c]) = mesh.triangle(i) else { continue };
        let lo = a.min(b).min(c);
        let hi = a.max(b).max(c);
        if hi.x - lo.x > 200.0 || hi.z - lo.z > 200.0 {
            continue;
        }
        for x in (lo.x / GCELL).floor() as i32..=(hi.x / GCELL).floor() as i32 {
            for z in (lo.z / GCELL).floor() as i32..=(hi.z / GCELL).floor() as i32 {
                let p = Vec3::new((x as f32 + 0.5) * GCELL, 0.0, (z as f32 + 0.5) * GCELL);
                let Some((u, v, w)) = bary_xz(p, a, b, c) else { continue };
                let y = a.y * u + b.y * v + c.y * w;
                let g = tex_of(Vec3::new(p.x, y, p.z)).map(classify_tex).unwrap_or(Ground::Unknown);
                cells.push((x, z, g as u8, y));
            }
        }
    }
    Some((out, v, cells))
}

/// npc18: one ground cell (x, z, Ground as u8, mesh height).
type GCellRec = (i32, i32, u8, f32);
/// npc18: ground cell size (m) and vertical level size for multi-level keys.
const GCELL: f32 = 1.0;
const GLEVEL: f32 = 2.5;
fn glevel(y: f32) -> i16 {
    (y / GLEVEL).floor() as i16
}
fn ground_of(v: u8) -> Ground {
    match v {
        0 => Ground::Walk,
        1 => Ground::Road,
        2 => Ground::Yard,
        _ => Ground::Unknown,
    }
}
/// npc18: STILWATER_PED_GRID=0 turns the 1 m ground-cell routing off (A/B with the npc17 triangle routes).
pub(crate) fn grid_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_GRID").map_or(true, |v| v != "0")) // nav19: ON by default
}
/// nav19: STILWATER_PED_XWALK=0 turns the crosswalk strips off (A/B: old junction-disc rule).
pub(crate) fn xwalk_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_XWALK").map_or(true, |v| v != "0"))
}
/// nav19: route cost per metre on a crosswalk strip cell.
const COST_XWALK: f32 = 2.5;

/// npc17: route cost per metre on each ground class (Road depends on the junction test).
const COST_WALK: f32 = 1.0;
const COST_UNKNOWN: f32 = 2.0;
const COST_CROSS: f32 = 6.0; // npc17 1702: 2.5 let walkers cut long diagonals over junctions
const COST_JAYWALK: f32 = 30.0;
/// npc18: road triangles whose centre lies within JUNCTION_CORE x radius of a junction centre
/// (walking diagonally through the middle of the junction).
const COST_CORE: f32 = 14.0;
const COST_OFFBAND: f32 = 2.5;
/// npc18: A* expansion cap per grid route.
const GRID_LIMIT: usize = 12000;
const JUNCTION_CORE: f32 = 0.6;

/// npc18: crossing pinch on (STILWATER_PED_PINCH=0 turns it off for A/B).
fn cross_pinch() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_PINCH").map_or(true, |v| v != "0"))
}

/// npc18 (s18-ped_path_audit3): uniform area sample of a triangle.
fn sample_triangle([a, b, c]: [Vec3; 3], rng: &mut Rng) -> Vec3 {
    let u = rng.unit().sqrt();
    let v = rng.unit();
    a * (1.0 - u) + b * (u * (1.0 - v)) + c * (u * v)
}

/// npc18: closest pair of points (XZ) between two segments, by sampling + one refinement pass.
fn seg_closest_xz(a: (Vec3, Vec3), b: (Vec3, Vec3)) -> (Vec3, Vec3) {
    let d2 = |p: Vec3, q: Vec3| (p.x - q.x).powi(2) + (p.z - q.z).powi(2);
    let mut best = (f32::MAX, 0.0f32, 0.0f32);
    for i in 0..=16 {
        for j in 0..=16 {
            let (s, t) = (i as f32 / 16.0, j as f32 / 16.0);
            let v = d2(a.0.lerp(a.1, s), b.0.lerp(b.1, t));
            if v < best.0 {
                best = (v, s, t);
            }
        }
    }
    let (mut s, mut t) = (best.1, best.2);
    for _ in 0..2 {
        // alternate projections
        let q = b.0.lerp(b.1, t);
        let ab = Vec3::new(a.1.x - a.0.x, 0.0, a.1.z - a.0.z);
        if ab.length_squared() > 1e-6 {
            s = (Vec3::new(q.x - a.0.x, 0.0, q.z - a.0.z).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
        }
        let p = a.0.lerp(a.1, s);
        let cd = Vec3::new(b.1.x - b.0.x, 0.0, b.1.z - b.0.z);
        if cd.length_squared() > 1e-6 {
            t = (Vec3::new(p.x - b.0.x, 0.0, p.z - b.0.z).dot(cd) / cd.length_squared()).clamp(0.0, 1.0);
        }
    }
    (a.0.lerp(a.1, s), b.0.lerp(b.1, t))
}
const COST_YARD: f32 = 40.0;
/// npc17: walkers on cheaper ground do not step onto ground this expensive (yard / jaywalk road).
pub(crate) const SOFT_WALL: f32 = 25.0;
/// npc17: road triangles this far (m) beyond a junction disc count as its crosswalk area.
const CROSS_REACH: f32 = 4.0;
/// npc17: funnel portals are shrunk by this much at both ends (keeps walkers off walls/curbs).
const FUNNEL_MARGIN: f32 = 0.6;

fn cross_xz(a: Vec3, b: Vec3) -> f32 {
    a.x * b.z - a.z * b.x
}

/// npc17: simple stupid funnel (string pulling) over `portals` (left, right) in XZ; the first and
/// last portal are the start / goal points (left == right). Returns the corners after the start.
fn funnel(portals: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    let mut out = Vec::new();
    let n = portals.len();
    if n < 2 {
        return out;
    }
    let same = |a: Vec3, b: Vec3| (a.x - b.x).abs() < 1e-4 && (a.z - b.z).abs() < 1e-4;
    let (mut apex, mut left, mut right) = (portals[0].0, portals[0].0, portals[0].1);
    let (mut li, mut ri) = (0usize, 0usize);
    let mut i = 1;
    let mut guard = 0;
    while i < n {
        guard += 1;
        if guard > n * 8 + 16 {
            break;
        }
        let (pl, pr) = portals[i];
        // Right edge.
        if cross_xz(right - apex, pr - apex) >= 0.0 {
            if same(apex, right) || cross_xz(left - apex, pr - apex) < 0.0 {
                right = pr;
                ri = i;
            } else {
                apex = left;
                out.push(apex);
                let ai = li;
                right = apex;
                ri = ai;
                i = ai + 1;
                continue;
            }
        }
        // Left edge.
        if cross_xz(left - apex, pl - apex) <= 0.0 {
            if same(apex, left) || cross_xz(right - apex, pl - apex) > 0.0 {
                left = pl;
                li = i;
            } else {
                apex = right;
                out.push(apex);
                let ai = ri;
                left = apex;
                li = ai;
                i = ai + 1;
                continue;
            }
        }
        i += 1;
    }
    let goal = portals[n - 1].0;
    if out.last().is_none_or(|p| !same(*p, goal)) {
        out.push(goal);
    }
    out
}

/// npc16: STILWATER_PED_GOALLOG=1 logs every chosen route goal.
fn goal_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_GOALLOG").is_ok())
}

/// Route-following switch: `STILWATER_PED_NAV=0` turns it off (default on once verified).
pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_NAV").map_or(DEFAULT_ON, |v| v != "0"))
}
// people14: ON by default (npc11 ped-check on_nav 20/20 vs 14.1, shots people14_base_nav1). STILWATER_PED_NAV=0 = old wander.
const DEFAULT_ON: bool = true;

/// One chunk's mesh plus a point-location grid.
pub(crate) struct Layer {
    pub name: String,
    pub mesh: NavMesh,
    grid: HashMap<(i32, i32), Vec<u32>>,
    /// npc17: ground class per triangle (empty = unclassified, old heuristics).
    pub ground: Vec<Ground>,
    /// npc18: 1 m ground cells (moved into PedNav::cells by add_ped).
    pub cells: Vec<GCellRec>,
}

fn cell_of(x: f32, z: f32) -> (i32, i32) {
    ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
}

/// Barycentric weights of `p` in triangle `abc` (XZ plane), with a small tolerance.
fn bary_xz(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<(f32, f32, f32)> {
    let d = (b.z - c.z) * (a.x - c.x) + (c.x - b.x) * (a.z - c.z);
    if d.abs() < 1e-8 {
        return None;
    }
    let u = ((b.z - c.z) * (p.x - c.x) + (c.x - b.x) * (p.z - c.z)) / d;
    let v = ((c.z - a.z) * (p.x - c.x) + (a.x - c.x) * (p.z - c.z)) / d;
    let w = 1.0 - u - v;
    let e = -1e-3;
    (u >= e && v >= e && w >= e).then_some((u, v, w))
}

impl Layer {
    pub fn new(name: String, mesh: NavMesh) -> Self {
        let mut grid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
        for i in 0..mesh.triangles.len() {
            let Some([a, b, c]) = mesh.triangle(i) else { continue };
            let lo = a.min(b).min(c);
            let hi = a.max(b).max(c);
            let (x0, z0) = cell_of(lo.x, lo.z);
            let (x1, z1) = cell_of(hi.x, hi.z);
            if (x1 - x0) > 64 || (z1 - z0) > 64 {
                continue;
            }
            for x in x0..=x1 {
                for z in z0..=z1 {
                    grid.entry((x, z)).or_default().push(i as u32);
                }
            }
        }
        Self { name, mesh, grid, ground: Vec::new(), cells: Vec::new() }
    }

    /// Triangle under `p` (within `max_dy` vertically) and the mesh height there.
    pub fn locate(&self, p: Vec3, max_dy: f32) -> Option<(u32, f32)> {
        let list = self.grid.get(&cell_of(p.x, p.z))?;
        let mut best: Option<(u32, f32)> = None;
        for &t in list {
            let Some([a, b, c]) = self.mesh.triangle(t as usize) else { continue };
            let Some((u, v, w)) = bary_xz(p, a, b, c) else { continue };
            let y = a.y * u + b.y * v + c.y * w;
            let dy = (y - p.y).abs();
            if dy <= max_dy && best.is_none_or(|(_, by)| dy < (by - p.y).abs()) {
                best = Some((t, y));
            }
        }
        best
    }
}

enum Loaded {
    // people15 (perf): the cell grids are built on the loader thread (was on the main thread).
    Chunk { name: String, ped: Option<Layer>, veh: Option<Layer>, lanes: Vec<(Vec3, Vec3, f32)>, junctions: Vec<(Vec3, f32)>, xwalk: Vec<(i32, i32, f32)> }, // npc17: junctions, nav19: crosswalk cells
}

/// Half width of a traffic lane band counted as "road" around a lane line
/// (lanes are 3.5 m, drawn <= 3.2 m off the centre line; GUESSED margin).
const ROAD_HALF: f32 = 3.0;
/// Route cost factor for walking along road ground (so routes cross streets
/// the short way and otherwise stay on the sidewalks).
const ROAD_COST: f32 = 8.0;
/// npc16: sidewalk = ped ground at most this far (m) outside a road band, at road height.
const SIDEWALK_REACH: f32 = 6.5;
const SIDEWALK_DY: f32 = 1.0;
/// npc16: goal/spawn weight of ped-mesh ground that is not sidewalk (graveyard, yards, canal).
const OFF_SIDEWALK: f32 = 0.03;
/// npc16: route cost factor for walking on non-sidewalk ped ground.
const OFF_SIDEWALK_COST: f32 = 3.0;
/// npc16: weight of ground well below a nearby road (canal bed, pits).
const PIT: f32 = 0.002;

fn seg_dist_xz(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let (p, a, b) = (glam::Vec2::new(p.x, p.z), glam::Vec2::new(a.x, a.z), glam::Vec2::new(b.x, b.z));
    let d = b - a;
    let t = if d.length_squared() > 1e-6 { ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + d * t)
}

/// Road bands of a chunk (from its vehicle mesh): two-lane traffic lane
/// segments (radius [`ROAD_HALF`]) and junction discs (GUESSED radius
/// 0.35 x curb width, max 7 m) where two-lane streets meet.
/// npc17: lane bands + junction discs (centre, radius) of a vehicle mesh.
fn lane_data(veh: &NavMesh) -> (Vec<(Vec3, Vec3, f32)>, Vec<(Vec3, f32)>, Vec<(Vec3, Vec3)>) {
    let Ok(g) = sr_ai::roads::LaneGraph::from_navmesh(veh, sr_ai::roads::LaneConfig::default()) else { return (Vec::new(), Vec::new(), Vec::new()) };
    // npc17 (job 1702 map): every deg>=3 lane node made the whole street grid a "junction"; keep
    // two-lane street junctions only, merged within 14 m, radius like the road band discs.
    let mut junctions: Vec<(Vec3, f32)> = Vec::new();
    for n in g.nodes.iter().filter(|n| n.junction && n.lanes >= 2) {
        if junctions.iter().any(|(j, _)| Vec3::new(j.x - n.position.x, 0.0, j.z - n.position.z).length() < 14.0) {
            continue;
        }
        junctions.push((n.position, (n.width * 0.35).clamp(ROAD_HALF, 7.0)));
    }
    let mut out = Vec::new();
    for e in g.edges.iter().filter(|e| e.lanes >= 2) {
        for w in e.polyline.windows(2) {
            out.push((w[0], w[1], ROAD_HALF));
        }
    }
    for n in g.nodes.iter().filter(|n| n.junction && n.lanes >= 2) {
        out.push((n.position, n.position, (n.width * 0.35).clamp(ROAD_HALF, 7.0)));
    }
    // nav19: junction ARMS (junction node position, unit XZ direction of the street leaving it):
    // crosswalk strips are built across each arm at the junction mouth (crosswalk_cells).
    let mut arms: Vec<(Vec3, Vec3)> = Vec::new();
    for e in g.edges.iter().filter(|e| e.lanes >= 2 && e.polyline.len() >= 2) {
        let len = sr_ai::roads::LaneGraph::polyline_length(&e.polyline);
        for (node, rev) in [(e.from, false), (e.to, true)] {
            let Some(n) = g.nodes.get(node) else { continue };
            if !n.junction || n.lanes < 2 {
                continue;
            }
            let other = if rev { e.from } else { e.to };
            // short link between two junction nodes of one merged junction: no arm.
            if len < 14.0 && g.nodes.get(other).is_some_and(|o| o.junction) {
                continue;
            }
            let pts: Vec<Vec3> = if rev { e.polyline.iter().rev().copied().collect() } else { e.polyline.clone() };
            // point ~8 m along the street
            let mut acc = 0.0;
            let mut tip = *pts.last().unwrap_or(&n.position);
            for w in pts.windows(2) {
                let l = Vec3::new(w[1].x - w[0].x, 0.0, w[1].z - w[0].z).length();
                if acc + l >= 8.0 {
                    tip = w[0] + (w[1] - w[0]) * ((8.0 - acc) / l.max(1e-3));
                    break;
                }
                acc += l;
            }
            let d = Vec3::new(tip.x - n.position.x, 0.0, tip.z - n.position.z).normalize_or_zero();
            if d == Vec3::ZERO {
                continue;
            }
            // one arm per street direction per (merged, 14 m) junction
            if arms.iter().any(|(o, od)| Vec3::new(o.x - n.position.x, 0.0, o.z - n.position.z).length() < 14.0 && od.dot(d) > 0.85) {
                continue;
            }
            arms.push((n.position, d));
        }
    }
    (out, junctions, arms)
}

/// nav19: CROSSWALK cells from the sidewalk geometry alone (the lane-graph arms of
/// [`crosswalk_cells`] point diagonally on wide streets, map_1902): from every curb cell (paved,
/// next to road) a line along the curb normal straight over road cells to the opposite curb
/// (5..22 m, opposite normal within ~45 deg), kept only when BOTH curbs are 2..5 m before a block
/// corner on the same side (the sidewalk ends there = junction mouth). Never mid-block.
fn corner_crossings(cells: &[GCellRec]) -> Vec<(i32, i32, f32)> {
    let mut map: HashMap<(i32, i32), Vec<(u8, f32)>> = HashMap::new();
    for &(x, z, g, y) in cells {
        map.entry((x, z)).or_default().push((g, y));
    }
    const ROAD: u8 = Ground::Road as u8;
    const WALK: u8 = Ground::Walk as u8;
    let get = |x: i32, z: i32, y: f32| -> Option<(u8, f32)> { map.get(&(x, z))?.iter().filter(|c| (c.1 - y).abs() < 1.5).min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs())).copied() };
    let at = |p: Vec3, y: f32| get((p.x / GCELL).floor() as i32, (p.z / GCELL).floor() as i32, y);
    // unit XZ normal from a paved cell into the road (mean direction of road cells within 3 m)
    let normal = |x: i32, z: i32, y: f32| -> Option<Vec3> {
        let mut n = Vec3::ZERO;
        let mut k = 0;
        for dx in -3..=3 {
            for dz in -3..=3 {
                if (dx, dz) == (0, 0) || dx * dx + dz * dz > 10 {
                    continue;
                }
                if get(x + dx, z + dz, y).is_some_and(|c| c.0 == ROAD) {
                    n += Vec3::new(dx as f32, 0.0, dz as f32).normalize();
                    k += 1;
                }
            }
        }
        (k >= 3 && n.length() > 0.35 * k as f32).then(|| n.normalize())
    };
    // distance along `dir` (from a point 1 m inside the sidewalk) to the first road cell, <= 8 m
    let corner = |s: Vec3, n: Vec3, dir: Vec3, y: f32| -> Option<f32> {
        let b = s - n * 1.0;
        let mut k = 1.0;
        while k <= 8.0 {
            if at(b + dir * k, y).is_some_and(|c| c.0 == ROAD) {
                return Some(k);
            }
            k += 1.0;
        }
        None
    };
    let mut seen: HashSet<(i32, i32)> = HashSet::new();
    let mut out = Vec::new();
    for &(x, z, g, y) in cells {
        if g != WALK {
            continue;
        }
        if ![(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| get(x + dx, z + dz, y).is_some_and(|c| c.0 == ROAD)) {
            continue;
        }
        let Some(n) = normal(x, z, y) else { continue };
        let s = Vec3::new((x as f32 + 0.5) * GCELL, y, (z as f32 + 0.5) * GCELL);
        let t = Vec3::new(-n.z, 0.0, n.x);
        let (ca, cb) = (corner(s, n, t, y), corner(s, n, -t, y));
        let side = match (ca, cb) {
            (Some(k), None) if (2.0..=5.0).contains(&k) => t,
            (None, Some(k)) if (2.0..=5.0).contains(&k) => -t,
            _ => continue,
        };
        // cast over the road
        let mut line = Vec::new();
        let mut d = 0.5;
        let mut yy = y;
        let mut end = None;
        while d <= 22.5 {
            let p = s + n * d;
            let (cx, cz) = ((p.x / GCELL).floor() as i32, (p.z / GCELL).floor() as i32);
            match get(cx, cz, yy) {
                Some((gg, h)) if gg == ROAD => {
                    yy = h;
                    line.push((cx, cz, h));
                }
                Some((gg, h)) if gg == WALK && (cx, cz) != (x, z) => {
                    end = Some((cx, cz, h, d));
                    break;
                }
                Some(_) if (cx, cz) == (x, z) => {}
                _ => break,
            }
            d += 0.5;
        }
        let Some((ex, ez, eh, len)) = end else { continue };
        if !(5.0..=22.5).contains(&len) {
            continue;
        }
        // open road on both sides of the middle of the line (not a strip hugging a jagged curb).
        let open = (1..=3).all(|q| {
            let m = s + n * (len * q as f32 / 4.0);
            [1.5f32, -1.5].iter().all(|o| at(m + t * *o, y).is_some_and(|c| c.0 == ROAD))
        });
        if !open {
            continue;
        }
        let Some(ne) = normal(ex, ez, eh) else { continue };
        if ne.dot(n) > -0.7 {
            continue;
        }
        let e = Vec3::new((ex as f32 + 0.5) * GCELL, eh, (ez as f32 + 0.5) * GCELL);
        if !corner(e, ne, side, eh).is_some_and(|k| (1.0..=6.0).contains(&k)) {
            continue;
        }
        for c in line {
            if seen.insert((c.0, c.1)) {
                out.push(c);
            }
        }
    }
    out
}

/// nav19: CROSSWALK cells of one chunk: for every junction arm, the first stretch (3 m long) out
/// from the junction where a line PERPENDICULAR to the street runs road-only from curb (paved
/// cell) to curb within ~2 m of the narrowest such line = the crossing at the junction mouth.
/// Retail walkers cross there, straight over; everywhere else the road is a soft wall.
/// Returns road cells (x, z, height). Runs on the loader thread.
fn crosswalk_cells(cells: &[GCellRec], arms: &[(Vec3, Vec3)]) -> Vec<(i32, i32, f32)> {
    let mut map: HashMap<(i32, i32), Vec<(u8, f32)>> = HashMap::new();
    for &(x, z, g, y) in cells {
        map.entry((x, z)).or_default().push((g, y));
    }
    let at = |p: Vec3, y: f32| -> Option<(i32, i32, u8, f32)> {
        let (x, z) = ((p.x / GCELL).floor() as i32, (p.z / GCELL).floor() as i32);
        map.get(&(x, z))?.iter().filter(|c| (c.1 - y).abs() < 1.5).min_by(|a, b| (a.1 - y).abs().total_cmp(&(b.1 - y).abs())).map(|c| (x, z, c.0, c.1))
    };
    const ROAD: u8 = Ground::Road as u8;
    const WALK: u8 = Ground::Walk as u8;
    // run from c along dir over road cells: (road length, ended on paved ground)
    let run = |c: Vec3, dir: Vec3, y: f32, out: Option<&mut Vec<(i32, i32, f32)>>| -> (f32, bool) {
        let mut out = out;
        let mut s = 0.0;
        let mut y = y;
        while s < 20.0 {
            let p = c + dir * s;
            match at(p, y) {
                Some((x, z, g, h)) if g == ROAD => {
                    y = h;
                    if let Some(o) = out.as_deref_mut() {
                        o.push((x, z, h));
                    }
                }
                Some((_, _, g, _)) => return (s, g == WALK),
                None => return (s, false),
            }
            s += 0.5;
        }
        (s, false)
    };
    let mut out = Vec::new();
    for (o, d) in arms {
        let perp = Vec3::new(-d.z, 0.0, d.x);
        let mut prof: Vec<(f32, f32)> = Vec::new(); // (t, road width) where both ends are curbs
        let mut t = 1.0;
        while t <= 30.0 {
            let c = *o + *d * t;
            if let Some((_, _, g, h)) = at(c, o.y)
                && g == ROAD
            {
                let (a, ea) = run(c, perp, h, None);
                let (b, eb) = run(c, -perp, h, None);
                if ea && eb && a + b <= 24.0 {
                    prof.push((t, a + b));
                }
            }
            t += 0.5;
        }
        let Some(lmin) = prof.iter().map(|p| p.1).min_by(|a, b| a.total_cmp(b)) else { continue };
        // first STABLE street section: 8 consecutive samples (4 m) all curb-to-curb within lmin + 2 m.
        let ok: Vec<bool> = prof.iter().map(|p| p.1 <= lmin + 2.0).collect();
        let mut t0 = None;
        for i in 0..prof.len() {
            if prof[i].0 < 2.0 {
                continue;
            }
            let run_ok = (i..i + 8).all(|j| j < prof.len() && ok[j] && (prof[j].0 - prof[i].0 - 0.5 * (j - i) as f32).abs() < 0.01);
            if run_ok {
                t0 = Some(prof[i].0);
                break;
            }
        }
        let Some(t0) = t0 else { continue };
        let mut t = t0;
        while t <= t0 + 2.5 {
            let c = *o + *d * t;
            if let Some((_, _, g, h)) = at(c, o.y)
                && g == ROAD
            {
                run(c, perp, h, Some(&mut out));
                run(c, -perp, h, Some(&mut out));
            }
            t += 0.5;
        }
    }
    out.sort_by_key(|c| (c.0, c.1));
    out.dedup_by_key(|c| (c.0, c.1));
    out
}

/// Global triangle id -> (layer, triangle).
#[derive(Default)]
struct Graph {
    /// First global id of each ped layer.
    offsets: Vec<u32>,
    /// Links per global triangle (3 edges).
    links: Vec<[Option<u32>; 3]>,
    /// Open edges by quantised end points (for stitching chunks).
    open: HashMap<((i32, i32, i32), (i32, i32, i32)), (u32, u8)>,
}

fn q(p: Vec3) -> (i32, i32, i32) {
    ((p.x * 10.0).round() as i32, (p.y * 4.0).round() as i32, (p.z * 10.0).round() as i32)
}
fn edge_key(a: Vec3, b: Vec3) -> ((i32, i32, i32), (i32, i32, i32)) {
    let (qa, qb) = (q(a), q(b));
    if qa <= qb { (qa, qb) } else { (qb, qa) }
}

/// perf24: ground cells in 16 shards. The cells only grow (every chunk ever visited);
/// one map rehashed all of them at once (1.8M cells = a 36 ms frame while driving).
/// A shard holds 1/16, so a growth rehash costs ~2 ms.
pub(crate) struct Cells {
    s: Vec<HashMap<(i32, i32, i16), (u8, f32), FxBuild>>,
}

impl Cells {
    const SHARDS: usize = 16;
    fn with_capacity(n: usize) -> Self {
        Self { s: (0..Self::SHARDS).map(|_| HashMap::with_capacity_and_hasher(n / Self::SHARDS, FxBuild::default())).collect() }
    }
    fn shard(k: &(i32, i32, i16)) -> usize {
        let h = ((k.0 >> 3) as u32).wrapping_mul(0x9E37_79B1) ^ ((k.1 >> 3) as u32).wrapping_mul(0x85EB_CA6B);
        (h >> 28) as usize % Self::SHARDS
    }
    pub(crate) fn get(&self, k: &(i32, i32, i16)) -> Option<&(u8, f32)> {
        self.s[Self::shard(k)].get(k)
    }
    fn entry(&mut self, k: (i32, i32, i16)) -> std::collections::hash_map::Entry<'_, (i32, i32, i16), (u8, f32)> {
        let i = Self::shard(&k);
        self.s[i].entry(k)
    }
    pub(crate) fn len(&self) -> usize {
        self.s.iter().map(|m| m.len()).sum()
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.s.iter().all(|m| m.is_empty())
    }
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&(i32, i32, i16), &(u8, f32))> {
        self.s.iter().flat_map(|m| m.iter())
    }
    /// perf24: the shards fill evenly, so they would all rehash in the same frame; grow at
    /// most one shard per frame, early (75% full), so each frame pays for 1/16 at most.
    fn grow_one(&mut self) {
        if let Some(m) = self.s.iter_mut().find(|m| m.len() * 4 >= m.capacity() * 3) {
            let c = m.capacity().max(1024);
            m.reserve(c);
        }
    }
}

/// The pedestrian navigation around the crowd.
pub struct PedNav {
    dir: Option<PathBuf>,
    tx: Option<Sender<String>>,
    rx: Option<Receiver<Loaded>>,
    requested: HashSet<String>,
    pending: usize,
    pub(crate) ped: Vec<Layer>,
    pub(crate) veh: Vec<Layer>,
    graph: Graph,
    poll: f32,
    /// Road bands: lane segments + grid.
    pub(crate) road_segs: Vec<(Vec3, Vec3, f32)>,
    road_grid: HashMap<(i32, i32), Vec<u32>>,
    /// npc16: tri_score cache.
    score_cache: std::cell::RefCell<HashMap<u32, f32>>,
    /// npc17: junction discs (centre, radius) and the per-triangle route cost cache.
    pub(crate) junctions: Vec<(Vec3, f32)>,
    cost_cache: std::cell::RefCell<HashMap<u32, f32>>,
    /// npc18: 1 m ground cells of all loaded ped meshes (x, z, level) -> (Ground as u8, height), + cost cache.
    cells: Cells, // nav20: Fx // perf24: sharded
    ccost: std::cell::RefCell<HashMap<(i32, i32, i16), f32, FxBuild>>,
    /// nav19: crosswalk road cells (junction-mouth strips, crosswalk_cells) + their 8 m cells.
    pub(crate) xcells: HashSet<GKey, FxBuild>,
    xcoarse: HashSet<(i32, i32)>,
    /// nav20: per-frame route deadline (set by the caller, Crowd::tick): searches abort past it
    /// so a route can never freeze the main thread (qa19: peds.tick 500-700 ms spikes).
    deadline: std::cell::Cell<Option<std::time::Instant>>,
    /// nav20: water surface height per 4 m cell around the crowd centre (NaN = no water),
    /// refreshed a slice per frame from World::water_height_at (sea, ponds, canal).
    water: HashMap<(i32, i32), f32, FxBuild>,
    water_cursor: usize,
    /// nav20: chunks received but not merged yet (merged one per frame: no 30-60 ms nav hitch).
    inbox: VecDeque<Loaded>,
    /// nav20: ground cells not merged into `cells` yet (merged CELL_BATCH per frame: one big chunk
    /// was 30-85 ms on the main thread).
    cell_queue: VecDeque<GCellRec>,
}

/// nav20: ground cells merged per frame.
const CELL_BATCH: usize = 20_000; // npc21: was 40k

/// nav20: water sampling cell (m) and radius around the crowd centre.
const WCELL: f32 = 4.0;
const WATER_R: i32 = 36; // cells: 144 m
/// nav20: feet this far under the water surface = water (a wall for routes, goals and spawns).
#[allow(dead_code)]
const WET_DEPTH: f32 = 0.25;
/// nav20: ground less than this ABOVE a water surface is water too: at the beach the retail ped
/// navmesh lies ON the sea surface (spawn20 22:06Z: mesh y -6.0, water -6.02, sea floor -7.5..-10.4).
const WET_ABOVE: f32 = 0.15;
/// nav20: route cost of a water cell (only used to walk OUT of water).
const COST_WATER: f32 = 1000.0;

/// nav20: route timing stats (logged every 10 s as 'nav20 ROUTES').
static RT_N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RT_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RT_MAX_US: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RT_FAIL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static RT_ABORT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

type GKey = (i32, i32, i16);

/// npc22: a resumable 1 m grid route search (PedNav::grid_begin / grid_resume): the open heap and
/// best costs survive between frames, so a search cut by the per-frame budget continues next
/// frame instead of restarting from scratch (nav20 'aborted at deadline').
pub(crate) struct GridJob {
    from: Vec3,
    start_wet: bool,
    start_soft: bool,
    gk: GKey,
    gc: (u8, f32),
    best: HashMap<GKey, (f32, GKey, f32), FxBuild>,
    heap: std::collections::BinaryHeap<std::cmp::Reverse<(u32, GKey)>>,
    popped: usize,
    /// Goals tried so far for this ped's request.
    pub tries: u8,
}

impl GridJob {
    /// Heap pops so far.
    pub(crate) fn popped(&self) -> usize {
        self.popped
    }
}

/// gang178 PLAN178: longest search of a gunman's way (cells); chase_route176 stopped at 1500 to stay near 1 ms, the sliced one may look further.
const CHASE_CELLS178: usize = 4000;
/// gang178 PLAN178: a gunman's way to the player, searched a slice per frame.
pub(crate) struct ChaseJob178 {
    pub to: Vec3,
    start: GKey,
    best: HashMap<GKey, (f32, GKey, f32), FxBuild>,
    heap: std::collections::BinaryHeap<std::cmp::Reverse<(u32, GKey)>>,
    end: (f32, GKey),
    pub pops: usize,
}

/// npc22: result of one GridJob slice.
pub(crate) enum GridStep {
    Pending,
    Fail,
    Done(Vec<Vec3>),
}

/// nav20: fast integer hasher (FxHash) for the 1 m cell maps: the default SipHash made every A*
/// pop (~40 cell lookups) cost ~1 us; routes hit the 3 ms frame deadline.
#[derive(Default, Clone, Copy)]
pub(crate) struct Fx(u64);
impl Fx {
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}
impl std::hash::Hasher for Fx {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }
    #[inline]
    fn write(&mut self, b: &[u8]) {
        for &x in b {
            self.add(x as u64);
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u64);
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.add(i as u64);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i as u64);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u64);
    }
    #[inline]
    fn write_i16(&mut self, i: i16) {
        self.add(i as u16 as u64);
    }
    #[inline]
    fn write_i32(&mut self, i: i32) {
        self.add(i as u32 as u64);
    }
}
pub(crate) type FxBuild = std::hash::BuildHasherDefault<Fx>;

impl PedNav {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir, tx: None, rx: None, requested: HashSet::new(), pending: 0, ped: Vec::new(), veh: Vec::new(), graph: Graph::default(), poll: 0.0, road_segs: Vec::new(), road_grid: HashMap::new(), score_cache: Default::default(), junctions: Vec::new(), cost_cache: Default::default(), cells: Cells::with_capacity(1_500_000) /* npc21: once at init, not a 1.5M rehash mid-game */, ccost: Default::default(), xcells: HashSet::default(), xcoarse: HashSet::new(), deadline: std::cell::Cell::new(None), water: HashMap::default(), water_cursor: 0, inbox: VecDeque::new(), cell_queue: VecDeque::new() }
    }

    /// nav20: searches started after `d` return None at once; running ones abort at `d`.
    pub fn set_deadline(&self, d: Option<std::time::Instant>) {
        self.deadline.set(d);
    }

    /// nav20: the per-frame route deadline has passed.
    pub fn past_deadline(&self) -> bool {
        self.deadline.get().is_some_and(|d| std::time::Instant::now() >= d)
    }

    /// nav20: log the route timing stats (call about every 10 s).
    pub fn log_route_stats(&self) {
        use std::sync::atomic::Ordering::Relaxed;
        static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let now = T0.get_or_init(std::time::Instant::now).elapsed().as_secs();
        if now < LAST.load(Relaxed) + 10 {
            return;
        }
        LAST.store(now, Relaxed);
        let n = RT_N.swap(0, Relaxed);
        let us = RT_US.swap(0, Relaxed);
        let mx = RT_MAX_US.swap(0, Relaxed);
        let f = RT_FAIL.swap(0, Relaxed);
        let a = RT_ABORT.swap(0, Relaxed);
        if n > 0 {
            log::info!("nav20 ROUTES: {n} searches, avg {:.2} ms, max {:.2} ms, failed {f}, aborted at deadline {a}", us as f64 / n as f64 / 1000.0, mx as f64 / 1000.0);
        }
    }

    /// Chunk meshes requested but not arrived yet.
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Any ped mesh loaded.
    pub fn ready(&self) -> bool {
        !self.ped.is_empty()
    }

    fn start(&mut self) {
        let Some(dir) = self.dir.clone() else { return };
        let (tx, wrx) = channel::<String>();
        let (wtx, rx) = channel::<Loaded>();
        let ok = std::thread::Builder::new()
            .name("ped_nav".into())
            .spawn(move || {
                let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
                    Ok(p) => p,
                    Err(e) => {
                        log::error!("ped_nav: cannot open {}: {e}", dir.display());
                        return;
                    }
                };
                while let Ok(name) = wrx.recv() {
                    let file = if name.contains('.') { name.clone() } else { format!("{name}.bbchunk_xbox2") };
                    let (ped, veh): (Option<NavMesh>, Option<NavMesh>) = match packs.read(&file).map_err(|e| e.to_string()).and_then(|d| chunk_navmeshes(&d).map_err(|e| e.to_string())) {
                        Ok(m) => (m.pedestrian, m.vehicle),
                        Err(e) => {
                            log::debug!("ped_nav: {file}: {e}");
                            (None, None)
                        }
                    };
                    let (lanes, junctions, arms) = veh.as_ref().map(lane_data).unwrap_or_default(); // npc17, nav19 arms
                    let veh = veh.map(|m| Layer::new(name.clone(), m)); // people15 (nav19: built first, used below)
                    // npc17: ground class per ped triangle from the collision textures.
                    let mut ground = match (&ped, packs.read(&file)) {
                        (Some(m), Ok(d)) => classify_layer(&d, m),
                        _ => None,
                    };
                    // nav19: cells with no floor collision found (Unknown; most of chunk01/03/04b) that lie
                    // on the VEHICLE mesh are road (probe job 1905: unknown cells are 98 % off the
                    // vehicle mesh, the rest is street the collision lookup missed).
                    if let (Some(g), Some(v)) = (ground.as_mut(), &veh) {
                        let mut n = 0usize;
                        for c in g.2.iter_mut() {
                            if c.2 == Ground::Unknown as u8 && v.locate(Vec3::new((c.0 as f32 + 0.5) * GCELL, c.3, (c.1 as f32 + 0.5) * GCELL), 1.0).is_some() {
                                c.2 = Ground::Road as u8;
                                n += 1;
                            }
                        }
                        if n > 0 {
                            log::info!("nav19 {name}: {n} unknown cells on the vehicle mesh -> road");
                        }
                    }
                    // nav19: crosswalk strips at the junction mouths (on this chunk's ground cells).
                    let xwalk = ground.as_ref().map(|g| if std::env::var("STILWATER_PED_XARMS").is_ok() { crosswalk_cells(&g.2, &arms) } else { corner_crossings(&g.2) }).unwrap_or_default();
                    log::info!("nav19 crosswalks {name}: {} crosswalk cells", xwalk.len());
                    let ped = ped.map(|m| Layer::new(name.clone(), m)); // people15
                    let ped = ped.map(|mut l| {
                        if let Some((g, tot, cells)) = ground {
                            l.cells = cells; // npc18
                            let sum = |k: Ground| tot.iter().filter(|t| t.1 == k).map(|t| t.2).sum::<f32>();
                            let top: Vec<String> = tot.iter().take(10).map(|(n, g, a)| format!("{n}={g:?}:{a:.0}")).collect();
                            log::info!("npc17 ground {name}: walk {:.0} m2, road {:.0}, yard {:.0}, unknown {:.0}; top {}", sum(Ground::Walk), sum(Ground::Road), sum(Ground::Yard), sum(Ground::Unknown), top.join(" "));
                            l.ground = g;
                        }
                        l
                    });
                    if wtx.send(Loaded::Chunk { name, ped, veh, lanes, junctions, xwalk }).is_err() {
                        return;
                    }
                }
            })
            .is_ok();
        if ok {
            self.tx = Some(tx);
            self.rx = Some(rx);
        } else {
            self.dir = None;
        }
    }

    /// Request the chunks around `center`, take in finished ones.
    pub fn update(&mut self, world: &World, center: Vec3, dt: f32) {
        if self.dir.is_none() {
            return;
        }
        if self.tx.is_none() {
            self.start();
        }
        self.poll -= dt;
        if self.poll <= 0.0 {
            self.poll = 1.0;
            for s in &world.slots {
                let lname = s.name.to_ascii_lowercase();
                if !lname.starts_with("sr_chunk") || lname.contains("_al") || self.requested.contains(&lname) {
                    continue;
                }
                let Some((mn, mx)) = s.rect.or(s.bounds) else { continue };
                let dx = (mn.x - center.x).max(center.x - mx.x).max(0.0);
                let dz = (mn.z - center.z).max(center.z - mx.z).max(0.0);
                if dx * dx + dz * dz > LOAD_RADIUS * LOAD_RADIUS {
                    continue;
                }
                if let Some(tx) = &self.tx
                    && tx.send(s.name.clone()).is_ok()
                {
                    self.requested.insert(lname);
                    self.pending += 1;
                }
            }
        }
        // nav20: water heights, a slice of the (2R+1)^2 square per frame (whole square every 16 frames, ~0.25 ms).
        {
            let side = (2 * WATER_R + 1) as usize;
            let (cx, cz) = ((center.x / WCELL).floor() as i32, (center.z / WCELL).floor() as i32);
            for _ in 0..side * side / 16 + 1 {
                let i = self.water_cursor % (side * side);
                self.water_cursor = self.water_cursor.wrapping_add(1);
                let (x, z) = (cx - WATER_R + (i % side) as i32, cz - WATER_R + (i / side) as i32);
                let h = world.water_height_at((x as f32 + 0.5) * WCELL, (z as f32 + 0.5) * WCELL).unwrap_or(f32::NAN);
                self.water.insert((x, z), h);
            }
            if self.water.len() > side * side * 4 {
                self.water.retain(|&(x, z), _| (x - cx).abs() <= WATER_R && (z - cz).abs() <= WATER_R);
            }
        }
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                self.inbox.push_back(m);
            }
        }
        let tg = std::time::Instant::now(); // peds36: nav hitch probes
        self.cells.grow_one(); // perf24
        crate::perf15::sub("nav.grow", tg.elapsed().as_secs_f32() * 1000.0); // peds36
        let tq = std::time::Instant::now(); // peds36
        // nav20: incremental ground-cell merge.
        if !self.cell_queue.is_empty() {
            // npc21: capacity is reserved in PedNav::new (the reserve here was a 1.5M-entry rehash on
            // the main thread during the first crowd fill = 'nav' 25-140 ms PEDS SLOW).
            let n = self.cell_queue.len().min(CELL_BATCH);
            for (x, z, g, y) in self.cell_queue.drain(..n) {
                self.cells.entry((x, z, glevel(y))).or_insert((g, y));
            }
            self.ccost.borrow_mut().clear();
        }
        crate::perf15::sub("nav.cells", tq.elapsed().as_secs_f32() * 1000.0); // peds36
        let got: Vec<Loaded> = if self.cell_queue.len() > CELL_BATCH { Vec::new() } else { self.inbox.pop_front().into_iter().collect() }; // nav20: one chunk per frame
        for Loaded::Chunk { name, ped, veh, lanes, junctions, xwalk } in got {
            let tm = std::time::Instant::now(); // nav20: merge timing
            self.junctions.extend(junctions); // npc17
            // nav19: crosswalk cells (+ 8 m coarse cells that hold one, for the junction fallback).
            for (x, z, y) in xwalk {
                self.xcells.insert((x, z, glevel(y)));
                self.xcoarse.insert(cell_of(x as f32 * GCELL, z as f32 * GCELL));
            }
            self.ccost.borrow_mut().clear(); // npc18
            self.cost_cache.borrow_mut().clear(); // npc17
            self.pending = self.pending.saturating_sub(1);
            self.score_cache.borrow_mut().clear(); // npc16
            for (a, b, r) in lanes {
                let i = self.road_segs.len() as u32;
                let lo = a.min(b) - Vec3::splat(r);
                let hi = a.max(b) + Vec3::splat(r);
                let (x0, z0) = cell_of(lo.x, lo.z);
                let (x1, z1) = cell_of(hi.x, hi.z);
                if (x1 - x0) > 32 || (z1 - z0) > 32 {
                    continue;
                }
                self.road_segs.push((a, b, r));
                for x in x0..=x1 {
                    for z in z0..=z1 {
                        self.road_grid.entry((x, z)).or_default().push(i);
                    }
                }
            }
            let t_roads = tm.elapsed().as_secs_f32() * 1000.0;
            let nc = ped.as_ref().map_or(0, |l| l.cells.len());
            if let Some(l) = ped {
                log::info!("ped_nav: {name}: ped mesh {} tris", l.mesh.triangles.len());
                self.add_ped(l);
            }
            if let Some(l) = veh {
                self.veh.push(l);
            }
            log::info!("nav20 MERGE {name}: roads {t_roads:.1} ms, total {:.1} ms ({nc} cells, {} total)", tm.elapsed().as_secs_f32() * 1000.0, self.cells.len());
        }
    }

    fn add_ped(&mut self, mut layer: Layer) {
        // npc18: merge the layer's ground cells. nav20: queued, merged CELL_BATCH per frame in update().
        self.cell_queue.extend(std::mem::take(&mut layer.cells));
        let li = self.ped.len();
        let base = self.graph.links.len() as u32;
        self.graph.offsets.push(base);
        let n = layer.mesh.triangles.len();
        for (i, t) in layer.mesh.triangles.iter().enumerate() {
            let mut l = [None; 3];
            for j in 0..3 {
                l[j] = t.neighbors[j].map(|k| base + k);
            }
            self.graph.links.push(l);
            // Stitch open edges to earlier chunks.
            for j in 0..3 {
                if t.neighbors[j].is_some() {
                    continue;
                }
                let (Some(a), Some(b)) = (
                    layer.mesh.points.get(t.vertices[j] as usize).copied(),
                    layer.mesh.points.get(t.vertices[(j + 1) % 3] as usize).copied(),
                ) else {
                    continue;
                };
                let key = edge_key(a, b);
                let me = base + i as u32;
                if let Some(&(other, oj)) = self.graph.open.get(&key) {
                    if other < base {
                        self.graph.links[me as usize][j] = Some(other);
                        if let Some(o) = self.graph.links.get_mut(other as usize) {
                            o[oj as usize] = Some(me);
                        }
                        self.graph.open.remove(&key);
                        continue;
                    }
                }
                self.graph.open.insert(key, (me, j as u8));
            }
        }
        let _ = (li, n);
        self.ped.push(layer);
    }

    fn split(&self, g: u32) -> Option<(usize, usize)> {
        let li = self.graph.offsets.partition_point(|&o| o <= g).checked_sub(1)?;
        Some((li, (g - self.graph.offsets[li]) as usize))
    }

    fn tri(&self, g: u32) -> Option<[Vec3; 3]> {
        let (li, t) = self.split(g)?;
        self.ped.get(li)?.mesh.triangle(t)
    }

    /// npc17: ground class of a global ped triangle (None = chunk not classified).
    pub(crate) fn tri_ground(&self, g: u32) -> Option<Ground> {
        let (li, t) = self.split(g)?;
        self.ped.get(li)?.ground.get(t).copied()
    }

    /// npc17: ground class under `p` (None = off the ped mesh / unclassified).
    pub(crate) fn ground_at(&self, p: Vec3) -> Option<Ground> {
        // npc18: the 1 m cell under p when present (per-triangle classes are too coarse).
        if grid_on() && let Some((_, (g, _))) = self.cell_at(p) {
            return Some(ground_of(g));
        }
        self.locate_ped(p, ON_DY).and_then(|(g, _)| self.tri_ground(g))
    }

    /// npc18: ground cell under `p` (same floor level: within 1.5 m of p.y).
    fn cell_at(&self, p: Vec3) -> Option<(GKey, (u8, f32))> {
        let (x, z) = ((p.x / GCELL).floor() as i32, (p.z / GCELL).floor() as i32);
        let lv = glevel(p.y);
        let mut best: Option<(GKey, (u8, f32))> = None;
        for l in [lv, lv - 1, lv + 1] {
            if let Some(&c) = self.cells.get(&(x, z, l))
                && (c.1 - p.y).abs() < 1.5
                && best.is_none_or(|(_, b)| (c.1 - p.y).abs() < (b.1 - p.y).abs())
            {
                best = Some(((x, z, l), c));
            }
        }
        best
    }

    /// npc18: neighbour cell of `k` at (dx, dz) on the same walkable level (height step < 0.7 m).
    fn cell_step(&self, k: GKey, y: f32, dx: i32, dz: i32) -> Option<(GKey, (u8, f32))> {
        for l in [k.2, k.2 - 1, k.2 + 1] {
            let nk = (k.0 + dx, k.1 + dz, l);
            if let Some(&c) = self.cells.get(&nk)
                && (c.1 - y).abs() < 0.7
            {
                return Some((nk, c));
            }
        }
        None
    }

    /// nav20: cached water surface height at (x, z) (4 m cells within 144 m of the crowd centre;
    /// None = no water or not sampled yet). Cheap: one hash lookup (World::water_height_at loops all chunks).
    pub(crate) fn water_h(&self, x: f32, z: f32) -> Option<f32> {
        self.water.get(&((x / WCELL).floor() as i32, (z / WCELL).floor() as i32)).copied().filter(|h| !h.is_nan())
    }

    /// nav20: `p` (feet) stands in water deeper than WET_DEPTH (sea, pond, canal).
    pub(crate) fn wet(&self, p: Vec3) -> bool {
        self.water
            .get(&((p.x / WCELL).floor() as i32, (p.z / WCELL).floor() as i32))
            .is_some_and(|h| !h.is_nan() && p.y < *h + WET_ABOVE)
            || crate::bldmod::nav_blocked160(p) // int160 BOWL160: custom building footprints are walls for ped routes / goals / spawns
    }

    /// nav20: water cost first (not cached: water heights arrive after the cell costs).
    fn cell_cost(&self, k: GKey, c: (u8, f32)) -> f32 {
        if self.wet(Vec3::new((k.0 as f32 + 0.5) * GCELL, c.1, (k.1 as f32 + 0.5) * GCELL)) {
            return COST_WATER;
        }
        self.cell_cost_dry(k, c)
    }

    /// npc18: route cost per metre on a ground cell (cached): sidewalk 1, paved off the street band
    /// 2.5, unknown 2/3, road: junction core 14, crosswalk ring 6, mid-block 30; grass/yard 40;
    /// +1.5 next to the mesh edge (keeps walkers off walls and curbs of the mesh).
    fn cell_cost_dry(&self, k: GKey, c: (u8, f32)) -> f32 {
        if let Some(v) = self.ccost.borrow().get(&k) {
            return *v;
        }
        let p = Vec3::new((k.0 as f32 + 0.5) * GCELL, c.1, (k.1 as f32 + 0.5) * GCELL);
        let mut v = match ground_of(c.0) {
            Ground::Walk => {
                if self.band_score(p) >= 1.0 { COST_WALK } else { COST_OFFBAND }
            }
            Ground::Unknown => {
                if self.band_score(p) >= 1.0 { COST_UNKNOWN } else { COST_UNKNOWN + 1.0 }
            }
            Ground::Yard => COST_YARD,
            // nav19: crosswalk strip = cheap straight crossing; other road = jaywalk (soft wall).
            Ground::Road if xwalk_on() && self.xcells.contains(&k) => COST_XWALK,
            Ground::Road => {
                let mut best = COST_JAYWALK;
                for (j, r) in &self.junctions {
                    if (j.y - p.y).abs() > 4.0 {
                        continue;
                    }
                    // nav19: no ring/core discount when crosswalk strips are on (diagonals through
                    // junctions, map_1905); crossings happen on the strips only.
                    if xwalk_on() {
                        continue;
                    }
                    let d = Vec3::new(p.x - j.x, 0.0, p.z - j.z).length();
                    if d < r * JUNCTION_CORE {
                        best = best.min(COST_CORE);
                    } else if d < r + CROSS_REACH {
                        best = best.min(COST_CROSS);
                    }
                }
                best
            }
        };
        let edge = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| self.cell_step(k, c.1, dx, dz).is_none());
        if edge {
            v += 1.5;
        }
        self.ccost.borrow_mut().insert(k, v);
        v
    }

    /// nav19: a crosswalk strip lies within `r` + 12 m of junction centre `j` (8 m coarse test).
    fn junction_has_xwalk(&self, j: Vec3, r: f32) -> bool {
        let (cx, cz) = cell_of(j.x, j.z);
        let n = ((r + 12.0) / CELL).ceil() as i32;
        (cx - n..=cx + n).any(|x| (cz - n..=cz + n).any(|z| self.xcoarse.contains(&(x, z))))
    }

    /// nav19: ground truth under `p` for the ped-check metrics, independent of the routing
    /// switches: 0 paved, 1 road on a crosswalk strip, 2 road off the strips, 3 grass/yard/canal,
    /// 4 unknown, 5 no cell.
    pub(crate) fn truth_at(&self, p: Vec3) -> u8 {
        match self.cell_at(p) {
            Some((k, (g, _))) => match ground_of(g) {
                Ground::Walk => 0,
                Ground::Road if self.xcells.contains(&k) => 1,
                Ground::Road => 2,
                Ground::Yard => 3,
                Ground::Unknown => 4,
            },
            None => 5,
        }
    }

    /// npc18: is the straight line a->b (XZ) walkable through cells costing at most `max_cost`?
    fn cell_line(&self, a: Vec3, b: Vec3, max_cost: f32) -> bool {
        let d = b - a;
        let len = Vec3::new(d.x, 0.0, d.z).length();
        let n = (len / (GCELL * 0.5)).ceil().max(1.0) as usize;
        let Some((mut k, mut c)) = self.cell_at(a) else { return false };
        for i in 1..=n {
            let p = a + d * (i as f32 / n as f32);
            let (x, z) = ((p.x / GCELL).floor() as i32, (p.z / GCELL).floor() as i32);
            if (x, z) != (k.0, k.1) {
                // step through (handles diagonal moves too)
                let Some((nk, nc)) = self.cell_step(k, c.1, x - k.0, z - k.1) else { return false };
                k = nk;
                c = nc;
                if self.cell_cost(k, c) > max_cost + 0.01 {
                    return false;
                }
            }
        }
        true
    }

    /// npc18: walking route on the 1 m ground cells (A*, 8 neighbours), goal = a random SIDEWALK cell
    /// `d_min..d_max` away, smoothed by line-of-sight that never gets dearer than the cells it replaces
    /// (so walkers keep to the sidewalk and cross a road straight, at a junction).
    pub fn grid_route(&self, from: Vec3, rng: &mut Rng, range: (f32, f32)) -> Option<Vec<Vec3>> {
        // npc22: begin + run to completion (deadline-bounded) = the old synchronous search.
        let mut job = self.grid_begin(from, rng, range)?;
        match self.grid_resume(&mut job, usize::MAX, true) {
            GridStep::Done(r) => Some(r),
            _ => None,
        }
    }

    /// gang176: way of a street gunman to the player he cannot see: A* over the 1 m ped cells, streets allowed (1.0 per metre everywhere,
    /// water = wall). Ends at the reached cell nearest to `to` when there is no way (player in a building). At most 1500 cells (about 1 ms).
    /// The bool = he can reach the player.
    pub(crate) fn chase_route176(&self, from: Vec3, to: Vec3) -> Option<(Vec<Vec3>, bool)> {
        use std::cmp::Reverse;
        let near = |p: Vec3| self.cell_at(p).or_else(|| (1..=3).flat_map(|r| (0..8).map(move |i| (r, i))).find_map(|(r, i)| { let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos(); self.cell_at(p + Vec3::new(s, 0.0, c) * r as f32) }));
        let (start, sc) = near(from)?;
        let (gx, gz) = ((to.x / GCELL).floor() as i32, (to.z / GCELL).floor() as i32);
        let h = |k: GKey| ((k.0 - gx) as f32).hypot((k.1 - gz) as f32) * GCELL;
        let mut best: HashMap<GKey, (f32, GKey, f32), FxBuild> = HashMap::default();
        best.insert(start, (0.0, start, sc.1));
        let mut heap = std::collections::BinaryHeap::new();
        heap.push(Reverse((h(start).to_bits(), start)));
        let mut end = (h(start), start);
        let mut pops = 0;
        while let Some(Reverse((_, k))) = heap.pop() {
            pops += 1;
            let hk = h(k);
            let (ck, _, cy) = best[&k];
            if hk < end.0 && (hk > 2.0 || (cy - to.y).abs() < 2.5) { end = (hk, k); }
            if (hk < 1.5 && (cy - to.y).abs() < 2.5) || pops > 1500 { break; }
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let Some((nk, nc)) = self.cell_step(k, cy, dx, dz) else { continue };
                if dx != 0 && dz != 0 && (self.cell_step(k, cy, dx, 0).is_none() || self.cell_step(k, cy, 0, dz).is_none()) { continue; } // no corner cutting
                if self.cell_cost(nk, nc) >= COST_WATER { continue; }
                let c = ck + if dx != 0 && dz != 0 { std::f32::consts::SQRT_2 } else { 1.0 } * GCELL;
                if best.get(&nk).is_none_or(|(o, _, _)| c < *o) { best.insert(nk, (c, k, nc.1)); heap.push(Reverse(((c + h(nk)).to_bits(), nk))); }
            }
        }
        let mut out = Vec::new();
        let mut k = end.1;
        while k != start && out.len() < 400 { let b = best[&k]; out.push(Vec3::new((k.0 as f32 + 0.5) * GCELL, b.2, (k.1 as f32 + 0.5) * GCELL)); k = b.1; }
        out.reverse();
        Some((out, end.0 < 2.5))
    }

    /// gang178 PLAN178: chase_route176 as a job that goes on over several frames (same search, same result): `chase_begin178`, then
    /// `chase_step178` once per frame until it returns the route.
    pub(crate) fn chase_begin178(&self, from: Vec3, to: Vec3) -> Option<ChaseJob178> {
        let near = |p: Vec3| self.cell_at(p).or_else(|| (1..=3).flat_map(|r| (0..8).map(move |i| (r, i))).find_map(|(r, i)| { let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos(); self.cell_at(p + Vec3::new(s, 0.0, c) * r as f32) }));
        let (start, sc) = near(from)?;
        let (gx, gz) = ((to.x / GCELL).floor() as i32, (to.z / GCELL).floor() as i32);
        let h0 = ((start.0 - gx) as f32).hypot((start.1 - gz) as f32) * GCELL;
        let mut best: HashMap<GKey, (f32, GKey, f32), FxBuild> = HashMap::default();
        best.insert(start, (0.0, start, sc.1));
        let mut heap = std::collections::BinaryHeap::new();
        heap.push(std::cmp::Reverse((h0.to_bits(), start)));
        Some(ChaseJob178 { to, start, best, heap, end: (h0, start), pops: 0 })
    }

    /// One slice, at most `budget` long (checked every 16 cells). None = not finished; Some((route, he can reach the player)).
    pub(crate) fn chase_step178(&self, job: &mut ChaseJob178, budget: std::time::Duration) -> Option<(Vec<Vec3>, bool)> {
        use std::cmp::Reverse;
        let t0 = std::time::Instant::now();
        let to = job.to;
        let (gx, gz) = ((to.x / GCELL).floor() as i32, (to.z / GCELL).floor() as i32);
        let h = |k: GKey| ((k.0 - gx) as f32).hypot((k.1 - gz) as f32) * GCELL;
        while let Some(Reverse((_, k))) = job.heap.pop() {
            job.pops += 1;
            let hk = h(k);
            let (ck, _, cy) = job.best[&k];
            if hk < job.end.0 && (hk > 2.0 || (cy - to.y).abs() < 2.5) { job.end = (hk, k); }
            if (hk < 1.5 && (cy - to.y).abs() < 2.5) || job.pops > CHASE_CELLS178 { break; }
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let Some((nk, nc)) = self.cell_step(k, cy, dx, dz) else { continue };
                if dx != 0 && dz != 0 && (self.cell_step(k, cy, dx, 0).is_none() || self.cell_step(k, cy, 0, dz).is_none()) { continue; } // no corner cutting
                if self.cell_cost(nk, nc) >= COST_WATER { continue; }
                let c = ck + if dx != 0 && dz != 0 { std::f32::consts::SQRT_2 } else { 1.0 } * GCELL;
                if job.best.get(&nk).is_none_or(|(o, _, _)| c < *o) { job.best.insert(nk, (c, k, nc.1)); job.heap.push(Reverse(((c + h(nk)).to_bits(), nk))); }
            }
            if job.pops & 15 == 0 && t0.elapsed() >= budget { return None; }
        }
        let mut out = Vec::new();
        let mut k = job.end.1;
        while k != job.start && out.len() < 400 { let b = job.best[&k]; out.push(Vec3::new((k.0 as f32 + 0.5) * GCELL, b.2, (k.1 as f32 + 0.5) * GCELL)); k = b.1; }
        out.reverse();
        Some((out, job.end.0 < 2.5))
    }

    pub(crate) fn grid_begin(&self, from: Vec3, rng: &mut Rng, (d_min, d_max): (f32, f32)) -> Option<GridJob> {
        let (start, sc) = self.cell_at(from)?;
        let start_wet = self.wet(from); // nav20: a ped in the water may walk out of it
        // nav20: the walker (peds.rs Walker::step) refuses to step from good ground onto cells
        // costing >= SOFT_WALL (jaywalk road, grass, yard); routes through them were dropped as
        // 'block 2' and re-planned forever (ped-check stuck events 44-53 per 60 s). So they are
        // walls here too unless the ped already stands on such ground.
        let start_soft = self.cell_cost(start, sc) >= SOFT_WALL;
        // goal cell
        let mut goal = None;
        for tries in 0..40 {
            let a = rng.range(0.0, std::f32::consts::TAU);
            let r = rng.range(d_min * d_min, d_max * d_max).sqrt();
            let p = Vec3::new(from.x + a.sin() * r, from.y, from.z + a.cos() * r);
            let (x, z) = ((p.x / GCELL).floor() as i32, (p.z / GCELL).floor() as i32);
            // any level within 6 m
            let lv = glevel(from.y);
            let Some((k, c)) = (lv - 2..=lv + 2).filter_map(|l| self.cells.get(&(x, z, l)).map(|c| ((x, z, l), *c))).find(|(_, c)| (c.1 - from.y).abs() < 6.0) else { continue };
            // nav20: sidewalk goals; the last 10 tries also take dry paved ground off the street
            // band (beach promenade, plazas) so peds there do not stand still forever.
            let lim = if tries < 30 { COST_WALK } else { COST_OFFBAND + 1.5 };
            if self.cell_cost(k, c) <= lim + 0.01 {
                goal = Some((k, c));
                break;
            }
        }
        let (gk, gc) = goal?;
        let h = |k: GKey| ((k.0 - gk.0) as f32).hypot((k.1 - gk.1) as f32) * GCELL * 1.2;
        let mut best: HashMap<GKey, (f32, GKey, f32), FxBuild> = HashMap::default(); // cost, parent, y (nav20: Fx)
        best.insert(start, (0.0, start, sc.1));
        let mut heap = std::collections::BinaryHeap::new();
        heap.push(std::cmp::Reverse(((h(start)).to_bits(), start)));
        Some(GridJob { from, start_wet, start_soft, gk, gc, best, heap, popped: 0, tries: 0 })
    }

    /// npc22: run up to `max_pops` more pops of a grid search (state kept in `job` between frames).
    pub(crate) fn grid_resume(&self, job: &mut GridJob, max_pops: usize, deadline: bool) -> GridStep {
        use std::cmp::Reverse;
        let (start_wet, start_soft, gk) = (job.start_wet, job.start_soft, job.gk);
        let from = job.from; // world26
        let h = |k: GKey| ((k.0 - gk.0) as f32).hypot((k.1 - gk.1) as f32) * GCELL * 1.2;
        let mut found = false;
        let mut n = 0usize;
        while let Some(Reverse((_, k))) = job.heap.pop() {
            job.popped += 1;
            if job.popped > GRID_LIMIT {
                return GridStep::Fail;
            }
            if deadline && job.popped & 63 == 0 && self.past_deadline() {
                RT_ABORT.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // nav20
                return GridStep::Fail;
            }
            if k == gk {
                found = true;
                break;
            }
            let (ck, _, cy) = job.best[&k];
            for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
                let Some((nk, nc)) = self.cell_step(k, cy, dx, dz) else { continue };
                if dx != 0 && dz != 0 && (self.cell_step(k, cy, dx, 0).is_none() || self.cell_step(k, cy, 0, dz).is_none()) {
                    continue; // no corner cutting
                }
                let step = if dx != 0 && dz != 0 { std::f32::consts::SQRT_2 } else { 1.0 } * GCELL;
                let mut cc = self.cell_cost(nk, nc);
                if cc >= COST_WATER {
                    if !start_wet {
                        continue; // nav20: water is a wall
                    }
                    cc = 3.0;
                } else if cc >= SOFT_WALL && !start_soft {
                    continue; // nav20: soft wall = wall (see start_soft)
                } else if cc >= SOFT_WALL
                    && matches!(ground_of(nc.0), Ground::Road)
                    && !self.xcells.contains(&nk)
                    && ((nk.0 as f32 + 0.5) * GCELL - from.x).hypot((nk.1 as f32 + 0.5) * GCELL - from.z) > 6.0
                {
                    // world26: a ped that starts on soft ground (church lawn / yard / road) may cross soft cells
                    // to get out, but mid-block road (off the crosswalk strips) stays a wall beyond 6 m of the
                    // start: yard road costs 30 < yard 40, so lawn peds walked diagonally over the street /
                    // through junction cores to their goal (npc25 repro 2501, user u09).
                    continue;
                }
                let nc_cost = ck + step * cc;
                if job.best.get(&nk).is_none_or(|(o, _, _)| nc_cost < *o) {
                    job.best.insert(nk, (nc_cost, k, nc.1));
                    job.heap.push(Reverse(((nc_cost + h(nk)).to_bits(), nk)));
                }
            }
            n += 1;
            if n >= max_pops {
                return GridStep::Pending;
            }
        }
        if !found {
            return GridStep::Fail;
        }
        let popped = job.popped;
        match self.grid_finish(job.from, gk, job.gc, &job.best, popped) {
            Some(r) => GridStep::Done(r),
            None => GridStep::Fail,
        }
    }

    fn grid_finish(&self, from: Vec3, gk: GKey, gc: (u8, f32), best: &HashMap<GKey, (f32, GKey, f32), FxBuild>, popped: usize) -> Option<Vec<Vec3>> {
        let gp = Vec3::new((gk.0 as f32 + 0.5) * GCELL, gc.1, (gk.1 as f32 + 0.5) * GCELL);
        let mut cells = vec![gk];
        while let Some(&(_, p, _)) = best.get(cells.last()?) {
            if p == *cells.last()? {
                break;
            }
            cells.push(p);
            if cells.len() > 5000 {
                return None;
            }
        }
        cells.reverse();
        let pt = |k: &GKey| {
            let y = best.get(k).map_or(gc.1, |b| b.2);
            Vec3::new((k.0 as f32 + 0.5) * GCELL, y, (k.1 as f32 + 0.5) * GCELL)
        };
        let costs: Vec<f32> = cells.iter().map(|k| self.cells.get(k).map_or(COST_JAYWALK, |c| self.cell_cost(*k, *c))).collect();
        // string pulling: from anchor i, the farthest j whose straight line is no dearer than the path.
        let mut out = Vec::new();
        let mut i = 0usize;
        let mut anchor = from;
        while i + 1 < cells.len() {
            let mut j = i + 1;
            let mut maxc = costs[i].max(costs[i + 1]);
            let mut k = i + 2;
            while k < cells.len() && k < i + 60 {
                maxc = maxc.max(costs[k]);
                if self.cell_line(anchor, pt(&cells[k]), maxc) {
                    j = k;
                    k += 1;
                } else {
                    break;
                }
            }
            anchor = pt(&cells[j]);
            out.push(anchor);
            i = j;
        }
        if let Some(l) = out.last_mut() {
            *l = gp;
        }
        if goal_log() {
            log::info!("npc18 GRID ROUTE from ({:.1},{:.1}) -> ({:.1},{:.1}) cells {} popped {popped} pts {} maxcost {:.1}", from.x, from.z, gp.x, gp.z, cells.len(), out.len(), costs.iter().copied().fold(0.0f32, f32::max));
        }
        Some(out)
    }

    /// npc17: road triangle `g` lies in a junction's crosswalk area (a corner within
    /// junction radius + [`CROSS_REACH`] of a junction centre).
    fn near_junction(&self, g: u32) -> bool {
        let Some(t) = self.tri(g) else { return false };
        let c = (t[0] + t[1] + t[2]) / 3.0;
        self.junctions.iter().any(|(j, r)| {
            let lim = r + CROSS_REACH;
            // 1704: corners made whole big road triangles cheap; centre + edge midpoints only.
            (j.y - c.y).abs() < 4.0 && [c, (t[0] + t[1]) * 0.5, (t[1] + t[2]) * 0.5, (t[2] + t[0]) * 0.5].iter().any(|p| Vec3::new(p.x - j.x, 0.0, p.z - j.z).length() < lim)
        })
    }

    /// npc18: road ground (classified Road, or the npc16 road band for unclassified chunks).
    fn tri_is_road(&self, g: u32) -> bool {
        match self.tri_ground(g) {
            Some(Ground::Road) => true,
            Some(_) => false,
            None => self.tri(g).is_some_and(|t| self.is_road((t[0] + t[1] + t[2]) / 3.0)),
        }
    }

    /// npc18: centre of a junction box (crossing here = diagonal through the junction, not a crosswalk).
    fn in_junction_core(&self, g: u32) -> bool {
        let Some(t) = self.tri(g) else { return false };
        let c = (t[0] + t[1] + t[2]) / 3.0;
        self.junctions.iter().any(|(j, r)| (j.y - c.y).abs() < 4.0 && Vec3::new(c.x - j.x, 0.0, c.z - j.z).length() < r * JUNCTION_CORE)
    }

    /// npc17: route cost per metre on triangle `g` (cached): paved 1, unknown 2, road at a junction
    /// 2.5 (crosswalk), road mid-block 30 (jaywalk), grass/yard/canal bed 40, steep x3.
    fn tri_cost(&self, g: u32) -> f32 {
        if let Some(v) = self.cost_cache.borrow().get(&g) {
            return *v;
        }
        let v = match self.tri_ground(g) {
            Some(k) => {
                let steep = match self.tri(g) {
                    Some([a, b, c]) if (b - a).cross(c - a).normalize_or_zero().y.abs() < 0.94 => 3.0,
                    _ => 1.0,
                };
                steep
                    * match k {
                        // npc18 (s18-ped_path_audit3, softened): paved ground away from the street
                        // band (plazas, lots, graveyard paths) is a dearer connector.
                        Ground::Walk if self.tri_score(g) < 0.5 => COST_OFFBAND,
                        Ground::Walk => COST_WALK,
                        Ground::Unknown => COST_UNKNOWN,
                        Ground::Road if self.in_junction_core(g) => COST_CORE, // npc18
                        Ground::Road if self.near_junction(g) => COST_CROSS,
                        Ground::Road => COST_JAYWALK,
                        Ground::Yard => COST_YARD,
                    }
            }
            // Unclassified chunk: npc16 heuristics.
            None => match self.tri(g) {
                Some(t) if self.is_road((t[0] + t[1] + t[2]) / 3.0) => ROAD_COST,
                Some(_) if self.tri_score(g) < 1.0 => OFF_SIDEWALK_COST,
                _ => 1.0,
            },
        };
        self.cost_cache.borrow_mut().insert(g, v);
        v
    }

    /// npc17: route cost per metre at `p` (1 = sidewalk; >= [`SOFT_WALL`] = grass / jaywalk road;
    /// 0 when off the mesh, the mesh-edge rule handles that).
    pub(crate) fn cost_at(&self, p: Vec3) -> f32 {
        if grid_on() && let Some((k, c)) = self.cell_at(p) {
            return self.cell_cost(k, c); // npc18
        }
        self.locate_ped(p, ON_DY).map_or(0.0, |(g, _)| self.tri_cost(g))
    }

    /// npc21: a dry 1 m ground cell (the cells grid_route walks) lies under `p`. The router's
    /// string-pulled legs run through these cells; near ped-triangle edges a cell can stick out
    /// of the triangle mesh, and the walker refusing it (block 2) cleared + re-planned the same
    /// route forever (people12_2005 #21 stuck 25 s at 669.5,89.6).
    pub(crate) fn cell_ok(&self, p: Vec3) -> bool {
        grid_on() && self.cell_at(p).is_some_and(|(k, c)| self.cell_cost(k, c) < COST_WATER)
    }

    /// Global ped triangle under `p` and the mesh height.
    pub fn locate_ped(&self, p: Vec3, max_dy: f32) -> Option<(u32, f32)> {
        let mut best: Option<(u32, f32)> = None;
        for (li, l) in self.ped.iter().enumerate() {
            if let Some((t, y)) = l.locate(p, max_dy)
                && best.is_none_or(|(_, by)| (y - p.y).abs() < (by - p.y).abs())
            {
                best = Some((self.graph.offsets[li] + t, y));
            }
        }
        best
    }

    pub fn on_ped(&self, p: Vec3) -> bool {
        self.locate_ped(p, ON_DY).is_some()
    }

    /// On the vehicle mesh (NOTE: it covers the sidewalks too).
    #[allow(dead_code)]
    pub fn on_road(&self, p: Vec3) -> bool {
        self.veh.iter().any(|l| l.locate(p, ON_DY).is_some())
    }

    /// In the driving band of a two-lane street (where traffic lanes run).
    pub fn is_road(&self, p: Vec3) -> bool {
        self.road_grid.get(&cell_of(p.x, p.z)).is_some_and(|l| {
            l.iter().any(|&i| self.road_segs.get(i as usize).is_some_and(|(a, b, r)| seg_dist_xz(p, *a, *b) < *r))
        })
    }

    /// npc16: how much ambient peds like the ground at `p`: 1.0 = SIDEWALK (beside a traffic lane,
    /// within [`SIDEWALK_REACH`] m of the road band and at road height +-[`SIDEWALK_DY`]),
    /// [`OFF_SIDEWALK`] = other ped-mesh ground (graveyard / yards / lots / canal beds / slopes),
    /// 0.3 = in the road band. Retail ambient walkers stick to the sidewalks; the ped mesh itself
    /// also covers grass, yards and the drainage canal (user shots npc_graveyard / npc_canal).
    pub fn walk_score(&self, p: Vec3) -> f32 {
        // npc17: classified ground wins (collision texture under the ped triangle).
        match self.ground_at(p) {
            Some(Ground::Walk) => return if self.band_score(p) >= 1.0 { 1.0 } else { 0.12 },
            Some(Ground::Road) => return 0.3,
            Some(Ground::Yard) => return PIT,
            _ => {}
        }
        self.band_score(p)
    }

    /// npc16 sidewalk-band heuristic (distance to a traffic lane band at road height).
    fn band_score(&self, p: Vec3) -> f32 {
        let (cx, cz) = cell_of(p.x, p.z);
        let mut best = f32::MAX;
        let mut pit = false;
        for x in cx - 2..=cx + 2 {
            for z in cz - 2..=cz + 2 {
                for &i in self.road_grid.get(&(x, z)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    let Some((a, b, r)) = self.road_segs.get(i as usize) else { continue };
                    let ab = glam::Vec2::new(b.x - a.x, b.z - a.z);
                    let ap = glam::Vec2::new(p.x - a.x, p.z - a.z);
                    let t = if ab.length_squared() > 1e-6 { (ap.dot(ab) / ab.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
                    let y = a.y + (b.y - a.y) * t;
                    let d = (ap - ab * t).length() - r;
                    // A road within 20 m that is 2+ m ABOVE this ground: canal bed / pit / underpass floor.
                    if d < 20.0 && y - p.y > 2.0 {
                        pit = true;
                    }
                    if (p.y - y).abs() > SIDEWALK_DY {
                        continue;
                    }
                    best = best.min(d);
                }
            }
        }
        if pit && best > SIDEWALK_REACH {
            PIT
        } else if best < 0.0 {
            0.3
        } else if best <= SIDEWALK_REACH {
            1.0
        } else {
            OFF_SIDEWALK
        }
    }

    /// npc16: [`PedNav::walk_score`] of a ped triangle's centre, x0.1 on steep triangles (canal walls,
    /// embankments), cached per triangle (cleared when new road data arrives).
    pub fn tri_score(&self, g: u32) -> f32 {
        if let Some(v) = self.score_cache.borrow().get(&g) {
            return *v;
        }
        let v = match self.tri(g) {
            Some([a, b, c]) => {
                let n = (b - a).cross(c - a).normalize_or_zero();
                let steep = if n.y.abs() < 0.94 { 0.1 } else { 1.0 };
                // npc17: classified ground: paved = 1, unknown 0.02, road / yard never a goal.
                let base = match self.tri_ground(g) {
                    // Paved AND beside a street (npc16 band) = sidewalk 1.0; paved elsewhere
                    // (graveyard paths, back lots, plazas) 0.12.
                    Some(Ground::Walk) => {
                        if self.band_score((a + b + c) / 3.0) >= 1.0 { 1.0 } else { 0.12 }
                    }
                    // Unknown (no floor collision found under it, e.g. chunk01/03/04 '?'): fall
                    // back to the npc16 band heuristic, a bit less liked than known sidewalk.
                    Some(Ground::Unknown) => 0.8 * self.band_score((a + b + c) / 3.0),
                    Some(Ground::Road) | Some(Ground::Yard) => 0.0,
                    None => self.walk_score((a + b + c) / 3.0),
                };
                base * steep
            }
            None => 0.0,
        };
        self.score_cache.borrow_mut().insert(g, v);
        v
    }

    /// Like [`PedNav::clear_line`], and the line never enters a road band.
    #[allow(dead_code)] // npc17: routes use the funnel now
    pub fn clear_walk(&self, a: Vec3, b: Vec3) -> bool {
        let d = b - a;
        let n = (Vec3::new(d.x, 0.0, d.z).length() / 0.75).ceil().max(1.0) as usize;
        (0..=n).all(|i| !self.is_road(a + d * (i as f32 / n as f32))) && self.clear_line(a, b)
    }

    /// Whether the straight XZ segment a->b stays on the ped mesh.
    pub fn clear_line(&self, a: Vec3, b: Vec3) -> bool {
        let d = b - a;
        let len = Vec3::new(d.x, 0.0, d.z).length();
        let n = (len / 0.5).ceil().max(1.0) as usize;
        let mut y = a.y;
        for i in 1..=n {
            let p = a + d * (i as f32 / n as f32);
            match self.locate_ped(Vec3::new(p.x, y, p.z), 0.7) {
                Some((_, h)) => y = h,
                None => return false,
            }
        }
        true
    }

    /// A walkable spot `r_min..r_max` from `center` (outside the `view` cone if given).
    pub fn spawn_point(&self, center: Vec3, rng: &mut Rng, (r_min, r_max): (f32, f32), view: Option<(Vec3, Vec3)>, avoid: &[Vec3]) -> Option<Vec3> {
        if self.ped.is_empty() {
            return None;
        }
        for tries in 0..40 {
            let a = rng.range(0.0, std::f32::consts::TAU);
            let r = rng.range(r_min * r_min, r_max * r_max).sqrt(); // npc18: area-uniform (was uniform r = piled up near the centre)
            let p = center + Vec3::new(a.sin() * r, 0.0, a.cos() * r);
            if let Some((cam, fwd)) = view {
                let to = Vec3::new(p.x - cam.x, 0.0, p.z - cam.z);
                let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
                if f != Vec3::ZERO && to.length() < crate::peds::VIEW_SPAWN_CLEAR && to.normalize_or_zero().dot(f) > 0.5 { // people14: was 80 m
                    continue;
                }
            }
            let Some((_, y)) = self.locate_ped(p, 6.0) else { continue };
            let feet = Vec3::new(p.x, y, p.z);
            if self.is_road(feet) || self.wet(feet) { // nav20: never spawn in the water
                continue;
            }
            // npc17: classified ground: only paved, never road/grass/canal.
            if let Some(k) = self.ground_at(feet) {
                if k == Ground::Road || k == Ground::Yard {
                    continue;
                }
                // npc18 (s18-ped_path_audit3): never spawn on paved ground off the street band.
                if k == Ground::Walk && self.walk_score(feet) < 0.5 {
                    continue;
                }
            }
            // npc16: spawn on sidewalks (all but the last few tries).
            if tries < 34 && self.walk_score(feet) < 1.0 {
                continue;
            }
            // npc17: 4 m apart (was 2: spawn clusters).
            if avoid.iter().any(|o| Vec3::new(o.x - feet.x, 0.0, o.z - feet.z).length() < if tries < 30 { 4.0 } else { 2.5 }) {
                continue;
            }
            return Some(feet);
        }
        None
    }

    /// A walking route from `from` to a random sidewalk spot `d_min..d_max` away
    /// (Dijkstra over triangles, road ground costs [`ROAD_COST`] x).
    pub fn route(&self, from: Vec3, rng: &mut Rng, range: (f32, f32)) -> Option<Vec<Vec3>> {
        // nav20: timed + deadline-bounded wrapper (see set_deadline).
        if self.past_deadline() {
            return None;
        }
        use std::sync::atomic::Ordering::Relaxed;
        let t0 = std::time::Instant::now();
        let r = self.route_inner(from, rng, range);
        let us = t0.elapsed().as_micros() as u64;
        RT_N.fetch_add(1, Relaxed);
        RT_US.fetch_add(us, Relaxed);
        RT_MAX_US.fetch_max(us, Relaxed);
        if r.is_none() {
            RT_FAIL.fetch_add(1, Relaxed);
        }
        r
    }

    fn route_inner(&self, from: Vec3, rng: &mut Rng, (d_min, d_max): (f32, f32)) -> Option<Vec<Vec3>> {
        // npc18: 1 m ground-cell routes first (sidewalk-exact); triangle routes as the fallback.
        if grid_on() && !self.cells.is_empty() && self.cell_at(from).is_some() {
            for _ in 0..2 {
                if let Some(r) = self.grid_route(from, rng, (d_min, d_max)) {
                    return Some(r);
                }
                if self.past_deadline() {
                    return None; // nav20
                }
            }
            // nav20: no triangle fallback from good ground: its routes cross grass / mid-block
            // road, which the walker refuses (stuck loop). Wait and try another goal instead.
            if self.cost_at(from) < SOFT_WALL && !self.wet(from) {
                return None;
            }
        }
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        let (start, _) = self.locate_ped(from, ON_DY)?;
        let centroid = |g: u32| self.tri(g).map(|t| (t[0] + t[1] + t[2]) / 3.0);
        let mut best: HashMap<u32, (f32, u32)> = HashMap::new();
        best.insert(start, (0.0, start));
        let mut heap = BinaryHeap::new();
        heap.push(Reverse((0u32, start)));
        let mut cands = Vec::new();
        let mut far = (start, 0.0f32);
        let mut popped = 0;
        while let Some(Reverse((ck, g))) = heap.pop() {
            let cost = f32::from_bits(ck);
            if best.get(&g).is_some_and(|(c, _)| *c < cost) {
                continue;
            }
            popped += 1;
            if popped & 63 == 0 && self.past_deadline() {
                RT_ABORT.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // nav20
                return None;
            }
            if popped > BFS_LIMIT || cost > d_max * 3.0 + 150.0 { // npc17: +150 so a start on grass/road can still escape
                break;
            }
            let Some(c) = centroid(g) else { continue };
            let d = Vec3::new(c.x - from.x, 0.0, c.z - from.z).length();
            // npc17: classified chunks: goals only on paved ground (tri_score > 0.5).
            // npc18 (s18-ped_path_audit3): goals only on sidewalk-scored ground; Ground::Walk alone
            // also covers plazas / lots (church plaza crowd).
            let road = match self.tri_ground(g) {
                Some(Ground::Walk) | Some(Ground::Unknown) => self.tri_score(g) < 0.5,
                Some(_) => true,
                None => self.is_road(c),
            } || self.wet(c); // nav20: never a goal in the water
            if !road && d >= d_min && d <= d_max {
                cands.push(g);
            }
            if !road && d > far.1 {
                far = (g, d);
            }
            for n in self.graph.links.get(g as usize).into_iter().flatten().flatten() {
                let Some(cn) = centroid(*n) else { continue };
                if self.wet(cn) && !self.wet(from) {
                    continue; // nav20: water is a wall
                }
                let step = (cn - c).length() * self.tri_cost(*n); // npc17 (was npc16 road band / sidewalk score)
                let nc = cost + step;
                if best.get(n).is_none_or(|(oc, _)| nc < *oc) {
                    best.insert(*n, (nc, g));
                    heap.push(Reverse((nc.to_bits(), *n)));
                }
            }
        }
        // people14: retail walkers mostly stay on their block; only ~1 route in 6 may cross a
        // road (40 peds made 24 % of them stand in road bands, ped-check job 1404).
        let same_side: Vec<u32> = cands
            .iter()
            .copied()
            .filter(|g| {
                let (c, _) = best.get(g).copied().unwrap_or((f32::MAX, 0));
                let d = centroid(*g).map(|p| Vec3::new(p.x - from.x, 0.0, p.z - from.z).length()).unwrap_or(0.0);
                c <= d * 1.6 + 6.0
            })
            .collect();
        let pool = if !same_side.is_empty() && rng.unit() < 0.85 { &same_side } else { &cands };
        // npc16: goal weighted by triangle AREA x sidewalk score. The old uniform pick per TRIANGLE
        // sent everyone to finely triangulated places (graveyard between tombstones, canal) because
        // they hold most of the triangles; sidewalks are a few long triangles.
        let weight = |g: u32| -> f32 {
            let Some([a, b, c]) = self.tri(g) else { return 0.0 };
            let area = 0.5 * ((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)).abs();
            area.max(0.05) * self.tri_score(g)
        };
        let ws: Vec<f32> = pool.iter().map(|g| weight(*g)).collect();
        let total: f32 = ws.iter().sum();
        let goal = if pool.is_empty() || total <= 0.0 {
            far.0
        } else {
            let mut x = rng.unit() * total;
            let mut k = pool.len() - 1;
            for (i, w) in ws.iter().enumerate() {
                if x < *w {
                    k = i;
                    break;
                }
                x -= w;
            }
            pool[k]
        };
        if goal_log() {
            let gc = centroid(goal).unwrap_or(from);
            let side = pool.iter().filter(|g| self.tri_score(**g) >= 1.0).count();
            log::info!("npc16 GOAL from ({:.1},{:.1},{:.1}) -> ({:.1},{:.1},{:.1}) score {:.3} pool {} (sidewalk tris {side}) cands {}", from.x, from.y, from.z, gc.x, gc.y, gc.z, self.tri_score(goal), pool.len(), cands.len());
        }
        if goal == start {
            // npc17: why routes fail (first 30).
            static FAILS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if FAILS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 30 {
                log::info!("npc17 ROUTE FAIL from ({:.1},{:.1},{:.1}) ground {:?} cost {:.1} popped {popped} cands {} reached {}", from.x, from.y, from.z, self.tri_ground(start), self.tri_cost(start), cands.len(), best.len());
            }
            return None;
        }
        let mut chain = vec![goal];
        while let Some(&(_, p)) = best.get(chain.last()?) {
            if p == *chain.last()? {
                break;
            }
            chain.push(p);
            if chain.len() > 4000 {
                return None;
            }
        }
        chain.reverse();
        // npc17: funnel (string pulling) through the triangle corridor; the portals are shrunk by
        // FUNNEL_MARGIN so walkers keep off walls and curbs. Replaces the npc11 random portal
        // points + line-of-sight smoothing (zig-zag between portal points, cut over grass).
        let mut portals: Vec<(Vec3, Vec3)> = vec![(from, from)];
        for w in chain.windows(2) {
            let (a, b) = (w[0], w[1]);
            let ta = self.tri(a)?;
            let j = self.graph.links.get(a as usize).and_then(|l| l.iter().position(|x| *x == Some(b)))?;
            let (p, q) = (ta[j], ta[(j + 1) % 3]);
            let e = q - p;
            let len = Vec3::new(e.x, 0.0, e.z).length();
            let m = if len > 1e-3 { (FUNNEL_MARGIN.min(len * 0.5 - 0.05).max(0.0)) / len } else { 0.0 };
            let (p, q) = (p + e * m, q - e * m);
            let ca = (ta[0] + ta[1] + ta[2]) / 3.0;
            // left = counter-clockwise end seen from the triangle we leave.
            if cross_xz(p - ca, q - ca) > 0.0 { portals.push((q, p)) } else { portals.push((p, q)) }
        }
        let last = self.tri(goal)?;
        // npc18 (s18-ped_path_audit3): random point inside the goal triangle (pulled 25 % toward the
        // centre, off the edges) instead of its centroid: big sidewalk triangles were convergence points.
        let gp = sample_triangle(last, rng).lerp((last[0] + last[1] + last[2]) / 3.0, 0.25);
        portals.push((gp, gp));
        // npc18: road crossings = the SHORTEST line between the two curb portals (walk->road and
        // road->walk), pinched into the funnel. The plain funnel string-pulled the whole route, so
        // a crossing became a long diagonal through the junction or a walk along the road (user
        // s18 church_peds_car.png, map_1801). Portal k+1 sits between chain[k] and chain[k+1].
        if cross_pinch() {
            let rd: Vec<bool> = chain.iter().map(|g| self.tri_is_road(*g)).collect();
            let mut k = 0;
            while k + 1 < chain.len() {
                if !rd[k] && rd[k + 1] {
                    // entering the road at portal k+1; find where we leave it.
                    if let Some(e) = (k + 1..chain.len() - 1).find(|&e| rd[e] && !rd[e + 1]) {
                        let (a, b) = seg_closest_xz(portals[k + 1], portals[e + 1]);
                        portals[k + 1] = (a, a);
                        portals[e + 1] = (b, b);
                        k = e + 1;
                        continue;
                    }
                }
                k += 1;
            }
        }
        let mut out = funnel(&portals);
        // Heights from the mesh (walkers only steer in XZ, the y is cosmetic for debug).
        for p in &mut out {
            if let Some((_, y)) = self.locate_ped(*p, 3.0) {
                p.y = y;
            }
        }
        Some(out)
    }
}

// ---------------------------------------------------------------- --ped-check

/// `--ped-check <secs>`: run the crowd for `secs` game seconds (player standing
/// still) and log how many peds are on the ped mesh, in the road, stuck.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_check(secs: f32, player: &mut Player, ents: &mut Entities, peds: &mut Peds, cam: &mut FlyCamera, world: &World, renderer: &mut Renderer) {
    let keys = std::collections::HashSet::new();
    let dt = 1.0 / 30.0;
    let center = player.position();
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs_f32() < 60.0 {
        peds.nav_mut().update(world, center, 1.0);
        if peds.nav().pending() == 0 && t0.elapsed().as_secs_f32() > 1.5 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    log::info!("ped-check: nav {} ped meshes, {} vehicle meshes after {:.1}s", peds.nav().ped.len(), peds.nav().veh.len(), t0.elapsed().as_secs_f32());
    let frames = (secs / dt).round() as usize;
    let mut history: HashMap<u64, VecDeque<Vec3>> = HashMap::new();
    let mut tracks: HashMap<u64, Vec<Vec3>> = HashMap::new();
    let (mut s_n, mut s_on, mut s_road, mut s_stuck, mut s_walk, mut samples) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let (mut s_grass, mut s_roadg, mut s_jay, mut s_side) = (0usize, 0usize, 0usize, 0usize); // npc17
    // npc18: spread stats: distance-from-player histogram, 8 compass sectors, crowding.
    const BINS: [f32; 6] = [15.0, 30.0, 45.0, 60.0, 80.0, f32::MAX];
    let mut h_bins = [0usize; 6];
    let mut h_sec = [0usize; 8];
    let (mut s_nn, mut s_nn_n, mut s_crowd_max, mut s_crowd) = (0.0f32, 0usize, 0usize, 0usize);
    // nav19: stuck EVENTS (a ped that becomes stuck) and path length per ground truth class.
    let mut stuck_prev: HashMap<u64, bool> = HashMap::new();
    let mut stuck_events = 0usize;
    let mut len_by = [0.0f32; 6];
    let mut last_p: HashMap<u64, Vec3> = HashMap::new();
    let (mut w_all, mut w_wet, mut w_max) = (0usize, 0usize, 0.0f32); // nav20: peds in water
    for f in 1..=frames {
        player.frame(&keys, dt, cam, world, renderer);
        ents.update(dt, player, renderer);
        peds.update(dt, player, cam, world, renderer);
        if f % 30 != 0 {
            continue;
        }
        let nav = peds.nav();
        let list = peds.check_view();
        let (mut on, mut road, mut stuck, mut walking, mut veh) = (0, 0, 0, 0, 0);
        let mut side = 0; // npc16: on sidewalk ground (walk_score 1)
        let (mut grass, mut roadg, mut jay) = (0, 0, 0); // npc17: on Yard / Road ground class, road away from junctions
        let mut bad = Vec::new();
        for (id, p, walk, idle) in &list {
            tracks.entry(*id).or_default().push(*p);
            let h = history.entry(*id).or_default();
            h.push_back(*p);
            if h.len() > 5 {
                h.pop_front();
            }
            let is_on = nav.on_ped(*p);
            if nav.walk_score(*p) >= 1.0 {
                side += 1;
            }
            match nav.ground_at(*p) {
                Some(Ground::Yard) => grass += 1,
                Some(Ground::Road) => {
                    roadg += 1;
                    if nav.locate_ped(*p, ON_DY).is_some_and(|(g, _)| !nav.near_junction(g)) {
                        jay += 1;
                    }
                }
                _ => {}
            }
            let is_road = nav.is_road(*p);
            if is_on {
                on += 1;
            }
            if is_road {
                road += 1;
            }
            if *walk {
                walking += 1;
            }
            let is_stuck = h.len() == 5 && !idle && (h[4] - h[0]).length() < 0.5;
            if is_stuck {
                stuck += 1;
            }
            // nav19 metrics (after the 5 s warm-up)
            if f as f32 * dt >= 5.0 {
                if is_stuck && !stuck_prev.get(id).copied().unwrap_or(false) {
                    stuck_events += 1;
                }
                // nav20: water truth from the world (not the nav cache).
                w_all += 1;
                if let Some(wh) = world.water_height_at(p.x, p.z) {
                    let d = wh - p.y;
                    if d > -WET_ABOVE {
                        w_wet += 1;
                        w_max = w_max.max(d);
                    }
                }
                if let Some(q) = last_p.get(id) {
                    let l = Vec3::new(p.x - q.x, 0.0, p.z - q.z).length();
                    if l < 4.0 {
                        len_by[nav.truth_at((*p + *q) * 0.5) as usize] += l;
                    }
                }
            }
            stuck_prev.insert(*id, is_stuck);
            last_p.insert(*id, *p);
            if nav.on_road(*p) {
                veh += 1;
            }
            let gnd = nav.ground_at(*p); // npc17: list grass / jaywalk peds too
            let odd = matches!(gnd, Some(Ground::Yard)) || (matches!(gnd, Some(Ground::Road)) && nav.cost_at(*p) >= SOFT_WALL);
            if (!is_on || is_stuck || odd) && bad.len() < 4 {
                bad.push(format!("#{id} ({:.1},{:.1},{:.1}){}{} [{}]", p.x, p.y, p.z, if is_road { " ROAD" } else if !is_on { " OFF" } else { "" }, if is_stuck { " STUCK" } else if odd { " GRASS/JAY" } else { "" }, peds.debug_ped(*id)));
            }
        }
        let n = list.len();
        if f as f32 * dt >= 5.0 {
            // npc18 spread stats
            let mut crowd = 0usize;
            for (i, (_, p, _, _)) in list.iter().enumerate() {
                let d = Vec3::new(p.x - center.x, 0.0, p.z - center.z);
                let dl = d.length();
                if let Some(b) = BINS.iter().position(|b| dl < *b) {
                    h_bins[b] += 1;
                }
                let a = d.x.atan2(d.z).rem_euclid(std::f32::consts::TAU);
                h_sec[((a / std::f32::consts::FRAC_PI_4) as usize).min(7)] += 1;
                let mut nn = f32::MAX;
                let mut within = 0usize;
                for (j, (_, q, _, _)) in list.iter().enumerate() {
                    if i != j {
                        let e = Vec3::new(q.x - p.x, 0.0, q.z - p.z).length();
                        nn = nn.min(e);
                        if e < 10.0 {
                            within += 1;
                        }
                    }
                }
                if nn < f32::MAX {
                    s_nn += nn;
                    s_nn_n += 1;
                }
                crowd = crowd.max(within);
            }
            s_crowd_max = s_crowd_max.max(crowd);
            s_crowd += crowd;
        }
        log::info!("ped-check t={:>4.1} n={n} sidewalk={side} grass={grass} road_ground={roadg} jaywalk={jay} on_nav={on} off_nav={} in_road={road} on_veh_mesh={veh} stuck={stuck} walking={walking} {}", f as f32 * dt, n - on, bad.join(" "));
        if f as f32 * dt >= 5.0 {
            samples += 1;
            s_n += n;
            s_on += on;
            s_road += road;
            s_stuck += stuck;
            s_walk += walking;
            s_grass += grass;
            s_roadg += roadg;
            s_jay += jay;
            s_side += side;
        }
    }
    // Map dump for out\npc11_navmap.csv (rendered by a script): mesh triangles near the centre + ped tracks.
    let mut csv = String::new();
    for (tag, layers) in [("P", &peds.nav().ped), ("V", &peds.nav().veh)] {
        for l in layers.iter() {
            for (i, tri) in l.mesh.triangles.iter().enumerate() {
                let Some([a, b, c]) = l.mesh.triangle(i) else { continue };
                if (a - center).length() > 200.0 {
                    continue;
                }
                let gc = l.ground.get(i).map(|g| *g as u8).unwrap_or(9); // npc17: 0 walk 1 road 2 yard 3 unknown 9 unclassified
                csv += &format!("{tag},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2},{:.3},{:.3},{:.3},{gc}\n", tri.flags, a.x, a.z, b.x, b.z, c.x, c.z, (a.y + b.y + c.y) / 3.0, a.y, b.y, c.y);
            }
        }
    }
    for (id, h) in &tracks {
        for p in h {
            csv += &format!("T,{id},{:.2},{:.2}\n", p.x, p.z);
        }
    }
    for (a, b, r) in &peds.nav().road_segs {
        if (*a - center).length() < 160.0 {
            csv += &format!("L,{r:.1},{:.2},{:.2},{:.2},{:.2}\n", a.x, a.z, b.x, b.z);
        }
    }
    // npc18: ground cells near the centre with their route cost (G,x,z,cost).
    {
        let nav = peds.nav();
        for (k, c) in nav.cells.iter() {
            let (x, z) = ((k.0 as f32 + 0.5) * GCELL, (k.1 as f32 + 0.5) * GCELL);
            if (x - center.x).abs() < 75.0 && (z - center.z).abs() < 75.0 && (c.1 - center.y).abs() < 6.0 {
                csv += &format!("G,{:.1},{:.1},{:.1}\n", x, z, nav.cell_cost(*k, *c));
            }
        }
    }
    csv += &format!("C,0,{:.2},{:.2}\n", center.x, center.z);
    for k in &peds.nav().xcells {
        let (x, z) = ((k.0 as f32 + 0.5) * GCELL, (k.1 as f32 + 0.5) * GCELL);
        if (x - center.x).abs() < 90.0 && (z - center.z).abs() < 90.0 {
            csv += &format!("X,{x:.1},{z:.1}\n"); // nav19 crosswalk cells
        }
    }
    for (j, r) in &peds.nav().junctions {
        if (*j - center).length() < 160.0 {
            csv += &format!("J,{r:.1},{:.2},{:.2}\n", j.x, j.z); // npc17
        }
    }
    let _ = std::fs::write("out/npc11_navmap.csv", csv);
    // people12: STILWATER_PED_LINEUP=<n> (or file out\\ped_lineup.txt): line the peds up in front of the camera for appearance shots
    if let Some(n) = std::env::var("STILWATER_PED_LINEUP").ok().or_else(|| std::fs::read_to_string("out/ped_lineup.txt").ok()).and_then(|v| v.trim().parse::<usize>().ok()) {
        peds.lineup(cam, player.physics(), 5.0, n);
        for _ in 0..10 {
            peds.update(dt, player, cam, world, renderer);
        }
    }
    let s = samples.max(1) as f32;
    let hb: Vec<String> = h_bins.iter().map(|v| format!("{:.1}", *v as f32 / s)).collect();
    let hs: Vec<String> = h_sec.iter().map(|v| format!("{:.1}", *v as f32 / s)).collect();
    log::info!(
        "npc18 ped-check SPREAD: dist bins <15/<30/<45/<60/<80/80+ = {} | sectors N,NE,E,SE,S,SW,W,NW = {} | mean nearest-neighbour {:.1} m | most peds within 10 m of one ped: avg {:.1} max {}",
        hb.join("/"),
        hs.join("/"),
        s_nn / s_nn_n.max(1) as f32,
        s_crowd as f32 / s,
        s_crowd_max
    );
    let tot: f32 = len_by.iter().sum::<f32>().max(1e-3);
    let pc = |i: usize| 100.0 * len_by[i] / tot;
    log::info!(
        "nav19 ped-check PATH: walked {:.0} m: paved {:.1}%, road on crosswalk {:.1}%, ROAD OFF CROSSWALK {:.1}%, GRASS/YARD {:.1}%, unknown {:.1}%, off cells {:.1}% | stuck events {} per 60 s {:.1} | grid {} xwalk {} xcells {}",
        tot,
        pc(0),
        pc(1),
        pc(2),
        pc(3),
        pc(4),
        pc(5),
        stuck_events,
        stuck_events as f32 * 60.0 / (secs - 5.0).max(1.0),
        grid_on(),
        xwalk_on(),
        peds.nav().xcells.len()
    );
    {
        let pp = player.position();
        log::info!(
            "nav20 ped-check WATER: {:.1}% of ped samples in water or on the mesh over water (feet < surface + {WET_ABOVE} m; max depth {w_max:.1} m) | player ({:.0},{:.1},{:.0}) water {:?} wet(nav cache) {}",
            100.0 * w_wet as f32 / w_all.max(1) as f32,
            pp.x,
            pp.y,
            pp.z,
            world.water_height_at(pp.x, pp.z),
            peds.nav().wet(pp)
        );
    }
    log::info!("npc17 ped-check SUMMARY2: sidewalk {:.1}, grass {:.1}, road_ground {:.1}, jaywalk {:.1}", s_side as f32 / s, s_grass as f32 / s, s_roadg as f32 / s, s_jay as f32 / s);
    log::info!(
        "ped-check SUMMARY ({samples} samples after 5 s, nav={}): peds {:.1}, on_nav {:.1}, off_nav {:.1}, in_road {:.1}, stuck {:.1}, walking {:.1}",
        enabled(),
        s_n as f32 / s,
        s_on as f32 / s,
        (s_n - s_on) as f32 / s,
        s_road as f32 / s,
        s_stuck as f32 / s,
        s_walk as f32 / s
    );
}

#[cfg(test)]
mod npc16_tests {
    use super::*;

    #[test]
    fn npc17_classify_retail_textures() {
        assert_eq!(classify_tex("Ter_Street01_co.tga"), Ground::Road);
        assert_eq!(classify_tex("Ter_asphalt04_co.tga"), Ground::Road);
        assert_eq!(classify_tex("geDdGrass02_gs.tga"), Ground::Yard);
        assert_eq!(classify_tex("F15_WaBase_co.tga"), Ground::Yard);
        assert_eq!(classify_tex("F15_WaSand_co.tga"), Ground::Yard);
        assert_eq!(classify_tex("Ter_NewSideWk01_co.tga"), Ground::Walk);
        assert_eq!(classify_tex("Ter_CurbPaint03_co.tga"), Ground::Walk);
        assert_eq!(classify_tex("cc_brickBroken2_co.tga"), Ground::Walk);
    }

    #[test]
    fn npc17_funnel_straight_and_corner() {
        // Straight corridor: no corners, just the goal.
        let v = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let p = vec![(v(0.0, 0.0), v(0.0, 0.0)), (v(-1.0, 2.0), v(1.0, 2.0)), (v(-1.0, 4.0), v(1.0, 4.0)), (v(0.0, 6.0), v(0.0, 6.0))];
        // orient left/right the way route() does (left = ccw end seen from behind)
        let fix = |(a, b): (Vec3, Vec3), from: Vec3| if cross_xz(a - from, b - from) > 0.0 { (b, a) } else { (a, b) };
        let q: Vec<_> = p.iter().enumerate().map(|(i, pp)| if i == 0 || i == p.len() - 1 { *pp } else { fix(*pp, v(0.0, 2.0 * i as f32 - 1.0)) }).collect();
        let out = funnel(&q);
        assert_eq!(out.len(), 1, "{out:?}");
        // L-shaped corridor: goes up then right; must bend at the inner corner (1,4).
        let p2 = vec![(v(0.0, 0.0), v(0.0, 0.0)), (v(-1.0, 4.0), v(1.0, 4.0)), (v(1.0, 4.0), v(1.0, 6.0)), (v(5.0, 5.0), v(5.0, 5.0))];
        let q2: Vec<_> = vec![p2[0], fix(p2[1], v(0.0, 2.0)), fix(p2[2], v(0.3, 5.0)), p2[3]];
        let out2 = funnel(&q2);
        assert!(out2.len() == 2 && (out2[0] - v(1.0, 4.0)).length() < 1e-3, "{out2:?}");
    }

    /// npc16: which collision textures lie under the ped-mesh triangles around the church
    /// (graveyard grass vs sidewalks). `cargo test --release -p stilwater --bin stilwater npc16_ground_dump -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn npc16_ground_dump() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).unwrap();
        let (x0, x1, z0, z1) = (640.0f32, 800.0f32, -20.0f32, 170.0f32);
        let mut hist: std::collections::BTreeMap<(String, u32), (f32, usize)> = Default::default();
        let mut csv = String::from("x,z,flags,tex\n");
        for name in ["sr_chunk02", "sr_chunk02_church", "sr_chunk01", "sr_chunk03", "sr_chunk04b", "sr_chunk05"] {
            let Ok(d) = packs.read(&format!("{name}.bbchunk_xbox2")) else { println!("{name}: missing"); continue };
            let Ok(nm) = chunk_navmeshes(&d) else { continue };
            let Some(ped) = nm.pedestrian else { continue };
            let chunk = match sr_chunk::parse(&d) { Ok(c) => c, Err(e) => { println!("{name}: chunk {e}"); continue } };
            let (col, _) = match sr_collision::extract(&d) { Ok(c) => c, Err(e) => { println!("{name}: col {e}"); continue } };
            // grid of collision tris
            let mut grid: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
            for t in 0..col.triangle_count() {
                let [a, b, c] = col.triangle(t);
                let lo = (a[0].min(b[0]).min(c[0]), a[2].min(b[2]).min(c[2]));
                let hi = (a[0].max(b[0]).max(c[0]), a[2].max(b[2]).max(c[2]));
                if hi.0 < x0 - 10.0 || lo.0 > x1 + 10.0 || hi.1 < z0 - 10.0 || lo.1 > z1 + 10.0 { continue; }
                let (cx0, cz0) = cell_of(lo.0, lo.1);
                let (cx1, cz1) = cell_of(hi.0, hi.1);
                if cx1 - cx0 > 40 || cz1 - cz0 > 40 { continue; }
                for x in cx0..=cx1 { for z in cz0..=cz1 { grid.entry((x, z)).or_default().push(t); } }
            }
            let mut n = 0;
            for i in 0..ped.triangles.len() {
                let Some([a, b, c]) = ped.triangle(i) else { continue };
                let p = (a + b + c) / 3.0;
                if p.x < x0 || p.x > x1 || p.z < z0 || p.z > z1 { continue; }
                let area = 0.5 * ((b.x - a.x) * (c.z - a.z) - (c.x - a.x) * (b.z - a.z)).abs();
                let mut best: Option<(f32, usize)> = None;
                for &t in grid.get(&cell_of(p.x, p.z)).map(|v| v.as_slice()).unwrap_or(&[]) {
                    let [ca, cb, cc] = col.triangle(t);
                    let (ca, cb, cc) = (Vec3::from(ca), Vec3::from(cb), Vec3::from(cc));
                    let Some((u, v, w)) = bary_xz(p, ca, cb, cc) else { continue };
                    let y = ca.y * u + cb.y * v + cc.y * w;
                    let dy = (y - p.y).abs();
                    if dy < 1.5 && best.is_none_or(|(bd, _)| dy < bd) { best = Some((dy, t)); }
                }
                let tex = best
                    .and_then(|(_, t)| chunk.materials.get(col.materials[t] as usize))
                    .and_then(|m| m.diffuse)
                    .and_then(|ti| chunk.texture_name(ti))
                    .unwrap_or("?")
                    .to_string();
                let f = ped.triangles[i].flags;
                let e = hist.entry((tex.clone(), f)).or_default();
                e.0 += area;
                e.1 += 1;
                csv.push_str(&format!("{:.1},{:.1},{f:#x},{tex}\n", p.x, p.z));
                n += 1;
            }
            println!("{name}: {n} ped tris in box, {} collision tris gridded", grid.values().map(|v| v.len()).sum::<usize>());
        }
        let mut v: Vec<_> = hist.into_iter().collect();
        v.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        for ((tex, f), (area, n)) in v.iter().take(80) {
            println!("GROUND {area:>8.0} m2 {n:>5} tris flags {f:#010x} {tex}");
        }
        let _ = std::fs::create_dir_all("out/n16");
        let _ = std::fs::write("out/n16/ground.csv", csv);
    }
}
