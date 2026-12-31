// SPDX-License-Identifier: Apache-2.0
//! peds34: the RETAIL SR1 SIDEWALK GRAPH - where ambient peds spawn and walk.
//!
//! Evidence (recomp + data, peds34 2026-11-22):
//! * The city loader `sub_82121840` reads `sr_city.bbcity_xbox2` section by section (u32 size, data,
//!   64-byte align). Section 1 (0x2100) = traffic lanes (-> 0x8304ED20, fixup 825153A8, see
//!   stilwater-traffic2 retail_net.rs). Section 2 (0x16A700 in sr_city) = SIDEWALK DATA ->
//!   global 0x8370FEBC, fixup `sub_8250AA58`. `sub_8240D490` prints "No valid sidewalk data in level"
//!   when it is missing.
//! * Layout (BE, offsets relative to the section data): +0 node count, +4 nodes (60 B), +8 edge
//!   count, +12 edges (48 B), +16/+20, +24/+28, +32/+36 index lists, +40 misc.
//!   Node: +0..+31 four (x,z) corners of the node's walk quad, +32 x, +36 z, +44 y (height), +48
//!   degree, +52/+56 list refs. Edge: +0 node A (byte offset), +4 node B, +8..+39 four (x,z)
//!   corners of the walk STRIP (c0->c1 one side A->B, c3->c2 the other side), +44 traffic lane ref
//!   (-1 = none; 330 of 5072 edges are linked to a traffic lane).
//! * Ambient spawner `sub_8240E538`: walks the active edge list, clips each edge against the spawn
//!   circle around the player (`sub_8262B000`), keeps up to 100 candidate edges, picks one at
//!   random, picks node A or B (rand < 0.5) and creates the ped ON that edge strip (`sub_8240DD40`).
//!   The active list (0x8309A1C8, max 100, built by `sub_8240F570`) skips edges with a traffic-lane
//!   link (+44 != 0): nobody spawns on a lane-linked (road crossing) edge. Humans keep a nav node
//!   pointer (+392, set by the teleport 8243E6F8): ambient walkers follow the graph ("npc_begin_sidewalking").
//! * GUESSED: next-edge choice at a node (uniform, no U-turn unless dead end), lateral position
//!   inside the strip (fixed per route, 0.2..0.8 of the width), waypoint spacing.
//!
//! Before peds34 our crowd used the FPBB ped NAVMESH for both - it also covers lots, construction
//! sites, graveyards, lawns, plazas behind walls (Codex cxt_c16) - so peds stood in fenced lots.
//! `STILWATER_PEDS34=0` = old behaviour (navmesh spawns + grid routes). The graph is still loaded
//! then, for the 'peds34 LIVE' metric (how many live peds stand on a retail sidewalk strip).

use glam::{Vec2, Vec3};
use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::peds::Rng;

/// peds34 switch (default ON). `STILWATER_PEDS34=0` = old navmesh spawns / routes.
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDS34").map_or(true, |v| v.trim() != "0"))
}

pub(crate) struct Node {
    pub pos: Vec3,
    pub quad: [Vec2; 4],
    pub edges: Vec<u32>,
}

pub(crate) struct Edge {
    pub a: u32,
    pub b: u32,
    pub quad: [Vec2; 4],
    /// Linked to a traffic lane (retail never spawns on these).
    pub lane: bool,
    /// car140 XWALK140: the strip's centre line lies on a traffic lane (a road crossing).
    pub road140: bool,
    /// bugs143 ALONG143: the strip runs ALONG the nearest traffic lane (with `road140` = walking on the carriageway, not crossing it).
    pub par143: bool,
    /// bugs143 ALONG143: its centre line lies on a lane: nobody spawns there.
    pub nospawn143: bool,
    pub len: f32,
}

pub(crate) struct Sidewalk {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    egrid: HashMap<(i32, i32), Vec<u32>>,
    ngrid: HashMap<(i32, i32), Vec<u32>>,
}

const CELL: f32 = 16.0;
fn cell(x: f32, z: f32) -> (i32, i32) {
    ((x / CELL).floor() as i32, (z / CELL).floor() as i32)
}

static SW: OnceLock<Sidewalk> = OnceLock::new();
static STARTED: AtomicBool = AtomicBool::new(false);

/// Start loading the graph (once) on a worker thread.
pub(crate) fn start(dir: Option<std::path::PathBuf>) {
    let Some(dir) = dir else { return };
    if STARTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let _ = std::thread::Builder::new().name("sidewalk34".into()).spawn(move || {
        let t0 = std::time::Instant::now();
        let r = sr_formats::vpp::PackSet::open_dir(&dir)
            .map_err(|e| e.to_string())
            .and_then(|p| p.read("sr_city.bbcity_xbox2").map_err(|e| e.to_string()))
            .and_then(|d| parse(&d).map(|mut sw| { /* car140 XWALK140: mark edges whose strip lies on a traffic lane */
                match stilwater_traffic2::retail_net::parse_lanes(&d) { Ok(l) => mark_road140(&mut sw, &l), Err(e) => log::warn!("xwalk140: lanes not parsed: {e}") }
                sw
            }));
        match r {
            Ok(sw) => {
                let lanes = sw.edges.iter().filter(|e| e.lane).count();
                let km: f32 = sw.edges.iter().map(|e| e.len).sum::<f32>() / 1000.0;
                log::info!("peds34 SIDEWALK graph: {} nodes, {} edges ({lanes} lane-linked), {km:.1} km, {} ms, active={}", sw.nodes.len(), sw.edges.len(), t0.elapsed().as_millis(), on());
                let _ = SW.set(sw);
            }
            Err(e) => log::warn!("peds34 SIDEWALK graph not loaded: {e} (old navmesh spawns)"),
        }
    });
}

/// The graph when peds34 is ON and it has loaded.
pub(crate) fn get() -> Option<&'static Sidewalk> {
    if on() { SW.get() } else { None }
}

/// The graph whatever the switch (metrics).
pub(crate) fn graph() -> Option<&'static Sidewalk> {
    SW.get()
}

fn be32(d: &[u8], o: usize) -> Result<u32, String> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| format!("read past end at {o:#x}"))
}
fn bef(d: &[u8], o: usize) -> Result<f32, String> {
    be32(d, o).map(f32::from_bits)
}
/// Game (x, z) -> engine (x mirrored).
fn v2(d: &[u8], o: usize) -> Result<Vec2, String> {
    Ok(Vec2::new(-bef(d, o)?, bef(d, o + 4)?))
}

/// Parse section 2 of a bbcity file.
pub(crate) fn parse(d: &[u8]) -> Result<Sidewalk, String> {
    if be32(d, 0)? != 0xBBC1_7EEE {
        return Err("not a bbcity file".into());
    }
    // Section 1 at 0x2100: u32 size + data; next section 64-byte aligned (sub_82121840).
    let s1 = be32(d, 0x2100)? as usize;
    let mut cur = 0x2104 + s1;
    cur = cur.div_ceil(64) * 64;
    let size = be32(d, cur)? as usize;
    let s = cur + 4;
    if size == 0 || s + size > d.len() {
        return Err(format!("bad sidewalk section at {cur:#x} size {size:#x}"));
    }
    let (n, no, e, eo) = (be32(d, s)? as usize, be32(d, s + 4)? as usize, be32(d, s + 8)? as usize, be32(d, s + 12)? as usize);
    if n == 0 || e == 0 || n > 200_000 || e > 200_000 || no + n * 60 > size || eo + e * 48 > size {
        return Err(format!("bad counts nodes {n} @{no:#x} edges {e} @{eo:#x} size {size:#x}"));
    }
    let mut nodes = Vec::with_capacity(n);
    for i in 0..n {
        let b = s + no + 60 * i;
        let quad = [v2(d, b)?, v2(d, b + 8)?, v2(d, b + 16)?, v2(d, b + 24)?];
        let pos = Vec3::new(-bef(d, b + 32)?, bef(d, b + 44)?, bef(d, b + 36)?);
        if !pos.is_finite() {
            return Err(format!("node {i} not finite"));
        }
        nodes.push(Node { pos, quad, edges: Vec::new() });
    }
    let mut edges = Vec::with_capacity(e);
    for i in 0..e {
        let b = s + eo + 48 * i;
        let (ra, rb) = (be32(d, b)? as usize, be32(d, b + 4)? as usize);
        if ra % 60 != 0 || rb % 60 != 0 || ra / 60 >= n || rb / 60 >= n {
            return Err(format!("edge {i} bad node refs {ra:#x} {rb:#x}"));
        }
        let quad = [v2(d, b + 8)?, v2(d, b + 16)?, v2(d, b + 24)?, v2(d, b + 32)?];
        let lane = be32(d, b + 44)? != u32::MAX;
        let (a, bb) = ((ra / 60) as u32, (rb / 60) as u32);
        let len = Vec2::new(nodes[a as usize].pos.x, nodes[a as usize].pos.z).distance(Vec2::new(nodes[bb as usize].pos.x, nodes[bb as usize].pos.z));
        nodes[a as usize].edges.push(i as u32);
        nodes[bb as usize].edges.push(i as u32);
        edges.push(Edge { a, b: bb, quad, lane, road140: false, par143: false, nospawn143: false, len });
    }
    let mut egrid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, ed) in edges.iter().enumerate() {
        let lo = ed.quad.iter().fold(Vec2::splat(f32::MAX), |m, p| m.min(*p));
        let hi = ed.quad.iter().fold(Vec2::splat(f32::MIN), |m, p| m.max(*p));
        if hi.x - lo.x > 2000.0 || hi.y - lo.y > 2000.0 {
            continue;
        }
        let (x0, z0) = cell(lo.x, lo.y);
        let (x1, z1) = cell(hi.x, hi.y);
        for x in x0..=x1 {
            for z in z0..=z1 {
                egrid.entry((x, z)).or_default().push(i as u32);
            }
        }
    }
    let mut ngrid: HashMap<(i32, i32), Vec<u32>> = HashMap::new();
    for (i, nd) in nodes.iter().enumerate() {
        let lo = nd.quad.iter().fold(Vec2::splat(f32::MAX), |m, p| m.min(*p));
        let hi = nd.quad.iter().fold(Vec2::splat(f32::MIN), |m, p| m.max(*p));
        let (x0, z0) = cell(lo.x, lo.y);
        let (x1, z1) = cell(hi.x, hi.y);
        for x in x0..=x1.min(x0 + 4) {
            for z in z0..=z1.min(z0 + 4) {
                ngrid.entry((x, z)).or_default().push(i as u32);
            }
        }
    }
    Ok(Sidewalk { nodes, edges, egrid, ngrid })
}

/// Point inside a convex quad (either winding), xz.
fn in_quad(q: &[Vec2; 4], p: Vec2) -> bool {
    let mut pos = false;
    let mut neg = false;
    for i in 0..4 {
        let a = q[i];
        let b = q[(i + 1) % 4];
        let c = (b - a).perp_dot(p - a);
        if c > 1e-4 {
            pos = true;
        } else if c < -1e-4 {
            neg = true;
        }
    }
    !(pos && neg)
}

fn seg_t(a: Vec2, b: Vec2, p: Vec2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_squared();
    if l2 < 1e-6 { 0.0 } else { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) }
}

impl Sidewalk {
    fn n2(&self, i: u32) -> Vec2 {
        let p = self.nodes[i as usize].pos;
        Vec2::new(p.x, p.z)
    }

    /// Point of edge `e` at `t` along (A->B) and `s` across (0 = side c0-c1, 1 = side c3-c2), with the
    /// graph height (lerp of the node heights).
    pub(crate) fn strip_point(&self, e: usize, t: f32, s: f32) -> Vec3 {
        let ed = &self.edges[e];
        let q = &ed.quad;
        let l = q[0].lerp(q[1], t);
        let r = q[3].lerp(q[2], t);
        let p = l.lerp(r, s);
        let y = self.nodes[ed.a as usize].pos.y + (self.nodes[ed.b as usize].pos.y - self.nodes[ed.a as usize].pos.y) * t;
        Vec3::new(p.x, y, p.y)
    }

    fn edge_y(&self, e: usize, t: f32) -> f32 {
        let ed = &self.edges[e];
        self.nodes[ed.a as usize].pos.y + (self.nodes[ed.b as usize].pos.y - self.nodes[ed.a as usize].pos.y) * t
    }

    /// `p` stands on a retail sidewalk strip or node quad (xz inside, height within `dy`).
    pub(crate) fn on_strip(&self, p: Vec3, dy: f32) -> bool {
        let q = Vec2::new(p.x, p.z);
        let k = cell(p.x, p.z);
        if let Some(v) = self.egrid.get(&k) {
            for &e in v {
                let ed = &self.edges[e as usize];
                if in_quad(&ed.quad, q) {
                    let t = seg_t(self.n2(ed.a), self.n2(ed.b), q);
                    if (self.edge_y(e as usize, t) - p.y).abs() < dy {
                        return true;
                    }
                }
            }
        }
        if let Some(v) = self.ngrid.get(&k) {
            for &n in v {
                let nd = &self.nodes[n as usize];
                if in_quad(&nd.quad, q) && (nd.pos.y - p.y).abs() < dy {
                    return true;
                }
            }
        }
        false
    }

    /// Distance (xz) from `p` to the closest strip centre line within `r` (height within 4 m).
    pub(crate) fn nearest_edge(&self, p: Vec3, r: f32) -> Option<(usize, f32, f32)> {
        let q = Vec2::new(p.x, p.z);
        let (x0, z0) = cell(p.x - r, p.z - r);
        let (x1, z1) = cell(p.x + r, p.z + r);
        let mut best: Option<(usize, f32, f32)> = None;
        for x in x0..=x1 {
            for z in z0..=z1 {
                let Some(v) = self.egrid.get(&(x, z)) else { continue };
                for &e in v {
                    let ed = &self.edges[e as usize];
                    let (a, b) = (self.n2(ed.a), self.n2(ed.b));
                    let t = seg_t(a, b, q);
                    let d = a.lerp(b, t).distance(q);
                    let dy = (self.edge_y(e as usize, t) - p.y).abs();
                    if dy > 4.0 {
                        continue;
                    }
                    let score = d + dy * 2.0;
                    if score <= r && best.is_none_or(|(_, _, bs)| score < bs) {
                        best = Some((e as usize, t, score));
                    }
                }
            }
        }
        best
    }

    /// Retail-style spawn spot: a random point on a random non-lane edge strip inside the ring
    /// (area weighted by edge length), at least 3 m from every point in `avoid`.
    pub(crate) fn spawn_point(&self, center: Vec3, rng: &mut Rng, (r_min, r_max): (f32, f32), avoid: &[Vec3]) -> Option<Vec3> {
        thread_local! {
            static CACHE: std::cell::RefCell<((i32, i32, i32, i32), Vec<(u32, f32)>)> = std::cell::RefCell::new(((i32::MIN, 0, 0, 0), Vec::new()));
        }
        let key = ((center.x / 8.0).floor() as i32, (center.z / 8.0).floor() as i32, r_min as i32, r_max as i32);
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            if c.0 != key {
                let mut list = Vec::new();
                let mut seen = std::collections::HashSet::new();
                let q = Vec2::new(center.x, center.z);
                let (x0, z0) = cell(center.x - r_max, center.z - r_max);
                let (x1, z1) = cell(center.x + r_max, center.z + r_max);
                let mut acc = 0.0f32;
                for x in x0..=x1 {
                    for z in z0..=z1 {
                        let Some(v) = self.egrid.get(&(x, z)) else { continue };
                        for &e in v {
                            let ed = &self.edges[e as usize];
                            if ed.lane || ed.nospawn143 || !seen.insert(e) {
                                continue;
                            }
                            // edge segment within the ring band (closest point < r_max, farthest end > r_min)
                            let (a, b) = (self.n2(ed.a), self.n2(ed.b));
                            let dn = a.lerp(b, seg_t(a, b, q)).distance(q);
                            let df = a.distance(q).max(b.distance(q));
                            if dn > r_max || df < r_min || (self.nodes[ed.a as usize].pos.y - center.y).abs() > 25.0 {
                                continue;
                            }
                            acc += ed.len.max(1.0);
                            list.push((e, acc));
                        }
                    }
                }
                *c = (key, list);
            }
            let list = &c.1;
            let total = list.last()?.1;
            for _ in 0..12 {
                let x = rng.unit() * total;
                let i = list.partition_point(|(_, a)| *a < x).min(list.len() - 1);
                let e = list[i].0 as usize;
                let p = self.strip_point(e, rng.unit(), rng.range(0.15, 0.85));
                let d = Vec2::new(p.x - center.x, p.z - center.z).length();
                if d < r_min || d > r_max {
                    continue;
                }
                if avoid.iter().any(|o| Vec2::new(o.x - p.x, o.z - p.z).length() < 3.0) {
                    continue;
                }
                return Some(p);
            }
            None
        })
    }

    /// peds37: edges (non-lane, height within 25 m) whose centre line comes within `r` (xz) of `c`.
    fn edges_near37(&self, c: Vec3, r: f32) -> Vec<u32> {
        let q = Vec2::new(c.x, c.z);
        let (x0, z0) = cell(c.x - r, c.z - r);
        let (x1, z1) = cell(c.x + r, c.z + r);
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for x in x0..=x1 {
            for z in z0..=z1 {
                let Some(v) = self.egrid.get(&(x, z)) else { continue };
                for &e in v {
                    let ed = &self.edges[e as usize];
                    if ed.lane || ed.nospawn143 || !seen.insert(e) || (self.nodes[ed.a as usize].pos.y - c.y).abs() > 25.0 {
                        continue;
                    }
                    let (a, b) = (self.n2(ed.a), self.n2(ed.b));
                    if a.lerp(b, seg_t(a, b, q)).distance(q) <= r {
                        out.push(e);
                    }
                }
            }
        }
        out
    }

    /// peds37: RETAIL side-plane spawn (sub_8240E538): every active edge centre line is intersected with the
    /// vertical camera frustum side plane through `cam` along the horizontal direction `dir` (sub_8262B000);
    /// a hit is kept when its xz distance to the camera is <= `r` (9.8 m x max(1, zoom)); up to 100 hits, one
    /// picked at random. The ped stands on that edge strip at the hit (lateral 0.15..0.85, GUESSED), >= 3 m
    /// from `avoid` (GUESSED, keeps two spawns from stacking).
    pub(crate) fn plane_spawn37(&self, cam: Vec3, dir: Vec2, r: f32, rng: &mut Rng, avoid: &[Vec3]) -> Option<Vec3> {
        let c = Vec2::new(cam.x, cam.z);
        let n = dir.perp();
        let mut hits: Vec<(usize, f32)> = Vec::new();
        for e in self.edges_near37(cam, r + 2.0) {
            let ed = &self.edges[e as usize];
            let (a, b) = (self.n2(ed.a), self.n2(ed.b));
            let (sa, sb) = ((a - c).dot(n), (b - c).dot(n));
            if sa * sb > 0.0 || (sa - sb).abs() < 1e-5 {
                continue;
            }
            let t = sa / (sa - sb);
            if a.lerp(b, t).distance(c) <= r && hits.len() < 100 {
                hits.push((e as usize, t));
            }
        }
        self.pick37(&hits, rng, avoid)
    }

    /// peds37: RETAIL forward spawn (sub_8240EC88): edges whose end points lie on both sides of the circle of
    /// radius `r` (80 m x max(1, zoom)) around the camera; the crossing point must lie inside the horizontal
    /// view cone (dot with the camera forward >= `cos_half`, cos(fov/2) from obj+5608).
    pub(crate) fn circle_spawn37(&self, cam: Vec3, fwd: Vec2, r: f32, cos_half: f32, rng: &mut Rng, avoid: &[Vec3]) -> Option<Vec3> {
        let c = Vec2::new(cam.x, cam.z);
        let mut hits: Vec<(usize, f32)> = Vec::new();
        for e in self.edges_near37(cam, r) {
            let ed = &self.edges[e as usize];
            let (a, b) = (self.n2(ed.a), self.n2(ed.b));
            let (da, db) = (a.distance_squared(c) - r * r, b.distance_squared(c) - r * r);
            if da * db > 0.0 {
                continue;
            }
            // |a + t (b - a) - c| = r, the root inside 0..1
            let (d, f) = (b - a, a - c);
            let (qa, qb, qc) = (d.dot(d), 2.0 * f.dot(d), f.dot(f) - r * r);
            let disc = qb * qb - 4.0 * qa * qc;
            if qa < 1e-6 || disc < 0.0 {
                continue;
            }
            let sq = disc.sqrt();
            let t = [(-qb - sq) / (2.0 * qa), (-qb + sq) / (2.0 * qa)].into_iter().find(|t| (0.0..=1.0).contains(t));
            let Some(t) = t else { continue };
            let p = a.lerp(b, t);
            if (p - c).normalize_or_zero().dot(fwd) >= cos_half && hits.len() < 100 {
                hits.push((e as usize, t));
            }
        }
        self.pick37(&hits, rng, avoid)
    }

    fn pick37(&self, hits: &[(usize, f32)], rng: &mut Rng, avoid: &[Vec3]) -> Option<Vec3> {
        for _ in 0..hits.len().min(6) {
            let (e, t) = hits[rng.below(hits.len())];
            let p = self.strip_point(e, t, rng.range(0.15, 0.85));
            if !avoid.iter().any(|o| Vec2::new(o.x - p.x, o.z - p.z).length() < 3.0) {
                return Some(p);
            }
        }
        None
    }

    /// Retail-style sidewalking route from `from`: join the nearest strip, walk to one end, at
    /// every node take a random other edge (U-turn only at dead ends) until `range` metres.
    /// peds39 (user s39 "wide crowd still feels clunky"): a sidewalk route that CONTINUES the previous one
    /// (same edge, direction and lateral offset) instead of re-rolling the direction (50% U-turn) and the
    /// lateral offset (side-step) every 15-60 m. `cont` = (edge, t, forward, lateral s) where the last route
    /// ended; None = start on the nearest strip like [`Sidewalk::route`]. Returns the points and the end state.
    /// GUESSED: retail sidewalking continuation (humans keep a nav node pointer +392, peds34).
    pub(crate) fn route39(&self, from: Vec3, cont: Option<(usize, f32, bool, f32)>, rng: &mut Rng, range: (f32, f32)) -> Option<(Vec<Vec3>, (usize, f32, bool, f32))> {
        self.route39x(from, cont, rng, range, None)
    }
    /// car140 XWALK140: route39 with a road-ground test (ped nav: Some(true) = road, None = not loaded) for the crossing rule.
    pub(crate) fn route39x(&self, from: Vec3, cont: Option<(usize, f32, bool, f32)>, rng: &mut Rng, (d_min, d_max): (f32, f32), road: Option<&dyn Fn(Vec3) -> Option<bool>>) -> Option<(Vec<Vec3>, (usize, f32, bool, f32))> {
        let (mut e, mut t, mut fwd, s) = match cont {
            Some(c) if c.0 < self.edges.len() => c,
            _ => { let (e, t, _) = self.join143(from, road)?; (e, t, rng.unit() < 0.5, rng.range(0.2, 0.8)) }
        };
        let goal = rng.range(d_min, d_max);
        let mut pts: Vec<Vec3> = Vec::with_capacity(16);
        let mut last = from;
        let mut acc = 0.0f32;
        for _ in 0..24 {
            let ed = &self.edges[e];
            let tend = if fwd { 1.0 } else { 0.0 };
            let span = ed.len * (tend - t).abs();
            let steps = ((span / 6.0).ceil() as usize).max(1);
            for k in 1..=steps {
                let tt = t + (tend - t) * k as f32 / steps as f32;
                let p = self.curb150(e, tt, if fwd { s } else { 1.0 - s }, road);
                acc += Vec2::new(p.x - last.x, p.z - last.z).length();
                last = p;
                pts.push(p);
                if acc >= goal && pts.len() >= 2 {
                    return Some((pts, (e, tt, fwd, s)));
                }
            }
            let node = if fwd { ed.b } else { ed.a };
            let nexts: Vec<u32> = self.nodes[node as usize].edges.iter().copied().filter(|&x| x as usize != e).collect();
            let nx = self.next140(e, &nexts, rng, road); // car140 XWALK140
            e = nx as usize;
            fwd = self.edges[e].a == node;
            t = if fwd { 0.0 } else { 1.0 };
        }
        let end = (e, t, fwd, s);
        (!pts.is_empty()).then_some((pts, end))
    }

    /// car140 XWALK140 (#208, USER s139 'peds cross the road whenever they want and far too often'): next edge at a node. Was a
    /// uniform pick over all other edges, so at a corner with one road crossing (lane-linked edge, +44) next to one or two
    /// sidewalk edges every 2nd-3rd walker crossed the street. Now a crossing is taken with XWALK140_P (GUESSED, retail
    /// next-edge choice not decoded) when a sidewalk edge goes on; dead ends / crossing-only nodes as before.
    /// STILWATER_XWALK140=0 = old uniform pick.
    fn next140(&self, e: usize, nexts: &[u32], rng: &mut Rng, road: Option<&dyn Fn(Vec3) -> Option<bool>>) -> u32 {
        use std::sync::atomic::AtomicU32;
        static N140: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
        if nexts.is_empty() { return e as u32; }
        // bugs143 ALONG143 (#227): never turn onto a strip that runs along the carriageway while anything else goes on; only those = U-turn
        let keep143: Vec<u32> = if along143_on() { nexts.iter().copied().filter(|&x| !self.along143(x, road)).collect() } else { nexts.to_vec() };
        static A143: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
        if keep143.len() < nexts.len() {
            let k = A143[0].fetch_add(1, Ordering::Relaxed) + 1;
            if keep143.is_empty() && !self.along143(e as u32, road) { A143[1].fetch_add(1, Ordering::Relaxed); }
            if k % 100 == 0 { log::info!("along143: {k} node picks skipped a strip along the road, {} U-turns", A143[1].load(Ordering::Relaxed)); }
        }
        if keep143.is_empty() && !self.along143(e as u32, road) { return e as u32; }
        let nexts: &[u32] = if keep143.is_empty() { nexts } else { &keep143 };
        let nx = if xwalk140_on() {
            let (cross, walk): (Vec<u32>, Vec<u32>) = nexts.iter().copied().partition(|&x| self.road140(x, road));
            if cross.is_empty() || walk.is_empty() { nexts[rng.below(nexts.len())] }
            else if rng.unit() < xwalk140_p() { cross[rng.below(cross.len())] } else { walk[rng.below(walk.len())] }
        } else { nexts[rng.below(nexts.len())] };
        let n = N140[0].fetch_add(1, Ordering::Relaxed) + 1;
        let rc = u32::from(self.road140(nx, road));
        let c = N140[1].fetch_add(rc, Ordering::Relaxed) + rc;
        if n % 200 == 0 { log::info!("xwalk140: {n} node picks, {c} road crossings ({:.0}%), on {}", 100.0 * c as f32 / n as f32, xwalk140_on()); }
        nx
    }

    /// life150 CURB150 (#227 'peds walk ON the road'): the authored strips are straight quads, so on the curb side a walker's point can
    /// lie on ROAD ground (gutter / parking lane, 1.6-3.2 m from the lane centre, about 5-7 % of the calm walkers). On a strip that is
    /// not a crossing such a point now slides across the strip to the nearest spot that is not road (a bit further in, so the body is
    /// off the curb); a strip that is road over its whole width is left alone. STILWATER_CURB150=0 = old.
    fn curb150(&self, e: usize, t: f32, s: f32, road: Option<&dyn Fn(Vec3) -> Option<bool>>) -> Vec3 {
        use std::sync::atomic::AtomicU32;
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        static N: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];
        let p = self.strip_point(e, t, s);
        let Some(rd) = road else { return p };
        if self.road140(e as u32, road) { return p; }
        let n = N[0].fetch_add(1, Ordering::Relaxed) + 1;
        if n % 4000 == 0 { log::info!("curb150: {n} route points, {} on road ground, {} moved off it", N[1].load(Ordering::Relaxed), N[2].load(Ordering::Relaxed)); }
        let ed = &self.edges[e];
        let w = ed.quad[0].lerp(ed.quad[1], t).distance(ed.quad[3].lerp(ed.quad[2], t)).max(0.3);
        let m = (0.35 / w).min(0.3); // body margin, GUESSED
        if rd(p) != Some(true) && rd(self.strip_point(e, t, (s - m).max(0.0))) != Some(true) && rd(self.strip_point(e, t, (s + m).min(1.0))) != Some(true) { return p; }
        N[1].fetch_add(1, Ordering::Relaxed);
        if !*ON.get_or_init(|| std::env::var("STILWATER_CURB150").map_or(true, |v| v.trim() != "0")) { return p; }
        for k in 1..=10 {
            for sg in [-1.0f32, 1.0] {
                let q = s + sg * k as f32 * 0.1;
                if !(0.0..=1.0).contains(&q) { continue; }
                let far = q + sg * m;
                if rd(self.strip_point(e, t, q)) == Some(false) && (!(0.0..=1.0).contains(&far) || rd(self.strip_point(e, t, far)) == Some(false)) {
                    N[2].fetch_add(1, Ordering::Relaxed);
                    return self.strip_point(e, t, far.clamp(0.0, 1.0));
                }
            }
        }
        p
    }

    /// car140 XWALK140: edge `x` crosses a road = lane-linked, or its strip centre line lies on road ground (2 of 3 samples, ped
    /// nav classes; cached once the nav knew all 3). 13654: lane-linked edges were never picked, the peds on the road walked
    /// ordinary graph edges whose strips run over the carriageway.
    fn road140(&self, x: u32, road: Option<&dyn Fn(Vec3) -> Option<bool>>) -> bool {
        let ed = &self.edges[x as usize];
        if ed.lane || ed.road140 { return true; }
        static C140: std::sync::Mutex<Option<HashMap<u32, bool>>> = std::sync::Mutex::new(None);
        if let Ok(g) = C140.lock() && let Some(v) = g.as_ref().and_then(|m| m.get(&x)) { return *v; }
        let Some(road) = road else { return false };
        let smp: Vec<Option<bool>> = [0.25f32, 0.5, 0.75].iter().map(|t| road(self.strip_point(x as usize, *t, 0.5))).collect();
        let n = smp.iter().filter(|v| **v == Some(true)).count();
        let is = n >= 2;
        if smp.iter().all(|v| v.is_some()) && let Ok(mut g) = C140.lock() { g.get_or_insert_with(HashMap::new).insert(x, is); }
        is
    }

    /// bugs143 ALONG143 (#227 USER s141 'peds walk ON the road, along the carriageway'): edge `x` lies on road ground AND runs along the
    /// nearest lane (within ~37 deg, >= 5 m long, GUESSED) - not a crossing.
    pub(crate) fn along143(&self, x: u32, road: Option<&dyn Fn(Vec3) -> Option<bool>>) -> bool {
        let ed = &self.edges[x as usize];
        ed.par143 && ed.len >= 5.0 && self.road140(x, road)
    }
    /// bugs143 ALONG143: the strip a walker joins: like `nearest_edge`, but a strip along the carriageway is only taken when there is
    /// no other within 40 m (old: a ped standing at / pushed onto the road joined the road strip and walked down the street).
    fn join143(&self, from: Vec3, road: Option<&dyn Fn(Vec3) -> Option<bool>>) -> Option<(usize, f32, f32)> {
        let near = self.nearest_edge(from, 40.0)?;
        if !along143_on() || !self.along143(near.0 as u32, road) { return Some(near); }
        let q = Vec2::new(from.x, from.z);
        let mut best: Option<(usize, f32, f32)> = None;
        for e in self.edges_near37(from, 40.0) {
            let ed = &self.edges[e as usize];
            if ed.road140 || self.along143(e, road) { continue; }
            let (a, b) = (self.n2(ed.a), self.n2(ed.b));
            let t = seg_t(a, b, q);
            let d = a.lerp(b, t).distance(q) + (self.edge_y(e as usize, t) - from.y).abs() * 2.0;
            if best.is_none_or(|x| d < x.2) { best = Some((e as usize, t, d)); }
        }
        best.or(Some(near))
    }

    /// car140 diag: `p` inside edge `e`'s strip quad.
    pub(crate) fn on_strip140(&self, e: usize, p: Vec3) -> bool { in_quad(&self.edges[e].quad, Vec2::new(p.x, p.z)) }

    pub(crate) fn route(&self, from: Vec3, rng: &mut Rng, (d_min, d_max): (f32, f32)) -> Option<Vec<Vec3>> {
        let (mut e, mut t, _) = self.join143(from, None)?;
        let goal = rng.range(d_min, d_max);
        let s = rng.range(0.2, 0.8);
        let mut fwd = rng.unit() < 0.5;
        let mut pts: Vec<Vec3> = Vec::with_capacity(16);
        let mut last = from;
        let mut acc = 0.0f32;
        for _ in 0..24 {
            let ed = &self.edges[e];
            let tend = if fwd { 1.0 } else { 0.0 };
            let span = ed.len * (tend - t).abs();
            let steps = ((span / 6.0).ceil() as usize).max(1);
            for k in 1..=steps {
                let tt = t + (tend - t) * k as f32 / steps as f32;
                let p = self.strip_point(e, tt, if fwd { s } else { 1.0 - s });
                acc += Vec2::new(p.x - last.x, p.z - last.z).length();
                last = p;
                pts.push(p);
                if acc >= goal && pts.len() >= 2 {
                    return Some(pts);
                }
            }
            let node = if fwd { ed.b } else { ed.a };
            let nexts: Vec<u32> = self.nodes[node as usize].edges.iter().copied().filter(|&x| x as usize != e).collect();
            let nx = self.next140(e, &nexts, rng, None); // car140 XWALK140
            e = nx as usize;
            fwd = self.edges[e].a == node;
            t = if fwd { 0.0 } else { 1.0 };
        }
        (!pts.is_empty()).then_some(pts)
    }
}

/// car140 XWALK140 (#208): switch, DEFAULT ON. STILWATER_XWALK140=0 = old uniform next-edge pick.
pub(crate) fn xwalk140_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_XWALK140").map_or(true, |v| v.trim() != "0"))
}
/// bugs143 ALONG143 (#227): switch, DEFAULT ON since s176 (fix176: third A/B at strip e2429: calm peds on a lane 3.4 % vs 8.6 %, walking ALONG it 0 vs 2), =0 = old.
pub(crate) fn along143_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALONG143").map_or(true, |v| v.trim() != "0"))
}
/// car140: chance to take a road crossing at a node that also continues along the sidewalk (GUESSED; STILWATER_XWALK140_P).
static XWALK140_PV: OnceLock<f32> = OnceLock::new();
fn xwalk140_p() -> f32 { *XWALK140_PV.get_or_init(|| std::env::var("STILWATER_XWALK140_P").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.15)) }
/// car140 XWALK140 (#208): flag edges whose strip centre line (t 0.3 / 0.5 / 0.7, 2 of 3) lies within ROAD140_R of a retail traffic
/// lane centre line (bbcity section 1, same file) = the walk crosses the carriageway. 13655: lane-linked (+44) edges were never on a
/// walked route, the peds walking over the road were on such unflagged edges.
const ROAD140_R: f32 = 2.0; // GUESSED: lane half width ~1.75 m (sidewalk strip centres lie >= ~3 m from the nearest lane centre)
fn mark_road140(sw: &mut Sidewalk, lanes: &[stilwater_traffic2::retail_net::RetailLane]) {
    let mut grid: HashMap<(i32, i32), Vec<(Vec3, Vec3)>> = HashMap::new();
    for l in lanes {
        for w in l.points.windows(2) {
            let (a, b) = (w[0], w[1]);
            let (x0, z0) = cell(a.x.min(b.x) - ROAD140_R, a.z.min(b.z) - ROAD140_R);
            let (x1, z1) = cell(a.x.max(b.x) + ROAD140_R, a.z.max(b.z) + ROAD140_R);
            if x1 - x0 > 8 || z1 - z0 > 8 { continue; }
            for x in x0..=x1 { for z in z0..=z1 { grid.entry((x, z)).or_default().push((a, b)); } }
        }
    }
    let near = |p: Vec3| grid.get(&cell(p.x, p.z)).is_some_and(|v| v.iter().any(|&(a, b)| {
        let (a2, b2, p2) = (Vec2::new(a.x, a.z), Vec2::new(b.x, b.z), Vec2::new(p.x, p.z));
        let t = seg_t(a2, b2, p2);
        let q = a + (b - a) * t;
        a2.lerp(b2, t).distance(p2) < ROAD140_R && (q.y - p.y).abs() < 3.0
    }));
    // bugs143 ALONG143: direction of the nearest lane within PAR143_R of the strip middle
    const PAR143_R: f32 = 8.0; // GUESSED
    let mut g143: HashMap<(i32, i32), Vec<(Vec3, Vec3)>> = HashMap::new();
    for l in lanes { for w in l.points.windows(2) {
        let (x0, z0) = cell(w[0].x.min(w[1].x) - PAR143_R, w[0].z.min(w[1].z) - PAR143_R);
        let (x1, z1) = cell(w[0].x.max(w[1].x) + PAR143_R, w[0].z.max(w[1].z) + PAR143_R);
        if x1 - x0 > 24 || z1 - z0 > 24 { continue; }
        for x in x0..=x1 { for z in z0..=z1 { g143.entry((x, z)).or_default().push((w[0], w[1])); } }
    } }
    let _ = LANES144.set(grid.clone()); // fix144b: lane centre lines for the #227 'peds on the carriageway' live metric
    let (mut par, mut along) = (0, 0);
    let mut n = 0;
    for e in 0..sw.edges.len() {
        let hit = [0.3f32, 0.5, 0.7].iter().filter(|t| near(sw.strip_point(e, **t, 0.5))).count();
        if hit >= 2 { sw.edges[e].road140 = true; n += 1; }
        let m = sw.strip_point(e, 0.5, 0.5);
        let (a, b) = (sw.n2(sw.edges[e].a), sw.n2(sw.edges[e].b));
        let dir = (b - a).normalize_or_zero();
        let best = g143.get(&cell(m.x, m.z)).into_iter().flatten().filter(|(p, q)| (p.y.min(q.y) - m.y).abs() < 4.0).map(|&(p, q)| {
            let (p2, q2, c) = (Vec2::new(p.x, p.z), Vec2::new(q.x, q.z), Vec2::new(m.x, m.z));
            (p2.lerp(q2, seg_t(p2, q2, c)).distance(c), (q2 - p2).normalize_or_zero())
        }).min_by(|x, y| x.0.total_cmp(&y.0));
        if best.is_some_and(|(d, l)| d < PAR143_R && l.dot(dir).abs() > 0.8) { sw.edges[e].par143 = true; par += 1; if hit >= 2 && sw.edges[e].len >= 5.0 { along += 1; } }
        sw.edges[e].nospawn143 = along143_on() && sw.edges[e].road140;
    }
    log::info!("xwalk140: {n} of {} sidewalk edges lie on a traffic lane ({} lanes); along143: {par} run parallel to their lane, {along} of those ON it", sw.edges.len(), lanes.len());
}

/// fix144b (#227 measurement): retail traffic lane centre segments per CELL (from mark_road140).
static LANES144: OnceLock<HashMap<(i32, i32), Vec<(Vec3, Vec3)>>> = OnceLock::new();
/// fix144b: nearest lane centre line within 3.2 m of `p` (same height band): (lateral distance, lane direction xz).
pub(crate) fn lane144(p: Vec3) -> Option<(f32, Vec2)> {
    let g = LANES144.get()?;
    let p2 = Vec2::new(p.x, p.z);
    g.get(&cell(p.x, p.z))?.iter().filter_map(|&(a, b)| {
        let (a2, b2) = (Vec2::new(a.x, a.z), Vec2::new(b.x, b.z));
        let t = seg_t(a2, b2, p2);
        let q = a + (b - a) * t;
        let d = a2.lerp(b2, t).distance(p2);
        (d < 3.2 && (q.y - p.y).abs() < 3.0).then(|| (d, (b2 - a2).normalize_or_zero()))
    }).min_by(|x, y| x.0.total_cmp(&y.0))
}
impl Sidewalk {
    /// fix144b: edge direction (xz, a->b).
    pub(crate) fn edge_dir144(&self, e: usize) -> Vec2 { (self.n2(self.edges[e].b) - self.n2(self.edges[e].a)).normalize_or_zero() }
}
