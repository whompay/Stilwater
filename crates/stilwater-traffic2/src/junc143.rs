// SPDX-License-Identifier: Apache-2.0
//! bugs143 JUNC143 (#219 USER s141 '12 cars stopped in and across the junction, nose to nose, nobody moves'): right-of-way on the
//! retail lane network by the PATHS cars take through the box (was: one reservation per node cluster, only the first car was tracked,
//! followers were unknown to the crossing traffic, and everybody drove in after 5 s of waiting = gridlock).
//! Turn lanes = retail lanes that leave a node with several exits or end in a node with several entries (explicit turn curves of
//! sr_city.bbcity_xbox2). A car may pass its stop line only when (1) no car on / committed to a turn lane that crosses or merges with
//! its own is in the box, (2) its exit lane has room for it behind the last car ('do not enter the box unless the exit is clear'),
//! (3) no longer-waiting crossing car could go first. A car whose exit stays jammed picks another turn.
//! No retail right-of-way constants were found: all distances / times GUESSED. fix144a s144: DEFAULT ON (LOOKED 150 s old vs new at 846,225, out/s144/fix144a/j2sheet.jpg), STILWATER_JUNC143=0 = old.
use crate::lane_graph::LaneGraph;
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JUNC143").map_or(true, |v| v.trim() != "0")) // fix144a s144: DEFAULT ON (LOOKED j2sheet.jpg), =0 old
}
/// [commits, holds because the exit is full (car-frames), re-chosen turns, fail-safe entries] (log).
pub static STATS: [AtomicU32; 4] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];

const NEAR: f32 = 2.3; // two lane centres closer than this = the cars would touch (car width ~2 m)
const ROOM: f32 = 1.5; // free metres wanted behind a car on the exit lane
const CLAIM_T: f32 = 3.0; // a car waiting this long goes before later arrivals that cross it
const REROUTE_T: f32 = 6.0;
const FAIL_T: f32 = 20.0;

/// Per lane of the graph: is it a turn lane inside a junction box, and which other lanes cross / merge with it.
#[derive(Clone, Debug, Default)]
pub struct Net { pub turn: Vec<bool>, pub conf: Vec<Vec<u32>> }

impl Net {
    pub fn build(g: &LaneGraph) -> Net {
        let n = g.edges.len();
        let (mut outs, mut ins) = (vec![0u32; g.nodes.len()], vec![0u32; g.nodes.len()]);
        for e in &g.edges {
            if let Some(o) = outs.get_mut(e.from) { *o += 1; }
            if let Some(i) = ins.get_mut(e.to) { *i += 1; }
        }
        let len: Vec<f32> = g.edges.iter().map(|e| LaneGraph::polyline_length(&e.polyline)).collect();
        let mut turn: Vec<bool> = g.edges.iter().map(|e| len[e.id] < 60.0 && (outs.get(e.from).is_some_and(|&x| x > 1) || ins.get(e.to).is_some_and(|&x| x > 1))).collect();
        // samples every 1 m of the lanes that can matter (turns + short links)
        let mut grid: HashMap<(i32, i32), Vec<(u32, Vec3)>> = HashMap::new();
        let mut pts: Vec<Vec<Vec3>> = vec![Vec::new(); n];
        for e in &g.edges {
            if !turn[e.id] && len[e.id] > 30.0 { continue; }
            let cut = if turn[e.id] { 0.0 } else { 3.0 }; // ends of a plain link touch the turns that lead to it
            let mut s = 0.0f32;
            for w in e.polyline.windows(2) {
                let l = w[0].with_y(0.0).distance(w[1].with_y(0.0));
                let k = (l.ceil() as usize).max(1);
                for i in 0..=k {
                    let t = i as f32 / k as f32;
                    let d = s + l * t;
                    if d < cut || d > len[e.id] - cut { continue; }
                    pts[e.id].push(w[0].lerp(w[1], t));
                }
                s += l;
            }
            for p in &pts[e.id] { grid.entry(((p.x / 3.0).floor() as i32, (p.z / 3.0).floor() as i32)).or_default().push((e.id as u32, *p)); }
        }
        let mut conf: Vec<HashSet<u32>> = vec![HashSet::new(); n];
        for e in &g.edges {
            for p in &pts[e.id] {
                let (cx, cz) = ((p.x / 3.0).floor() as i32, (p.z / 3.0).floor() as i32);
                for dx in -1..=1 { for dz in -1..=1 {
                    for &(o, q) in grid.get(&(cx + dx, cz + dz)).map(|v| v.as_slice()).unwrap_or(&[]) {
                        let oe = &g.edges[o as usize];
                        if o as usize == e.id || oe.from == e.from || oe.to == e.from || oe.from == e.to { continue; } // same approach / follows
                        if (q.y - p.y).abs() < 3.0 && q.with_y(0.0).distance_squared(p.with_y(0.0)) < NEAR * NEAR { conf[e.id].insert(o); }
                    }
                }}
            }
        }
        for i in 0..n { if !turn[i] && !conf[i].is_empty() { turn[i] = true; } } // a one-way link that crosses other lanes = box
        let conf = conf.into_iter().map(|s| { let mut v: Vec<u32> = s.into_iter().collect(); v.sort_unstable(); v }).collect();
        Net { turn, conf }
    }
    fn is_turn(&self, e: usize) -> bool { self.turn.get(e).copied().unwrap_or(false) }
    fn cross(&self, a: &[u32], b: &[u32]) -> bool { a.iter().any(|&x| self.conf.get(x as usize).is_some_and(|c| b.iter().any(|y| c.binary_search(y).is_ok()))) }
}

/// One car as the right-of-way sees it.
#[derive(Clone, Debug)]
pub struct CarIn<'a> { pub id: u32, pub edge: usize, pub progress: f32, pub route: &'a [usize], pub speed: f32, pub half: f32, pub wait_t: f32, pub free: bool }
/// What a car at the stop line has to do this step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hold { pub stop_d: f32, pub reroute: Option<usize> }

#[derive(Clone, Debug)]
struct Commit { path: Vec<u32>, exit: Option<usize> }

#[derive(Clone, Debug, Default)]
pub struct Control { pub net: Net, commits: HashMap<u32, Commit>, /* seconds (almost) standing still per car */ pub still: HashMap<u32, f32> }

impl Control {
    pub fn reset(&mut self, net: Net) { self.net = net; self.commits.clear(); }
    pub fn in_box(&self, id: u32) -> bool { self.commits.contains_key(&id) }

    /// Cars that must stop at their line (id -> free metres to it), after updating who holds the box.
    pub fn step(&mut self, g: &LaneGraph, cars: &[CarIn], dt: f32) -> HashMap<u32, Hold> {
        let net = &self.net;
        let commits = &mut self.commits;
        let still = &mut self.still;
        let mut out = HashMap::new();
        if net.turn.is_empty() { return out; }
        let len = |e: usize| g.edges.get(e).map_or(0.0, |x| LaneGraph::polyline_length(&x.polyline));
        let chain = |route: &mut dyn Iterator<Item = usize>| -> (Vec<u32>, Option<usize>) {
            let mut p = Vec::new();
            for e in route { if net.is_turn(e) && p.len() < 6 { p.push(e as u32); } else { return (p, Some(e)); } }
            (p, None)
        };
        let live: HashSet<u32> = cars.iter().map(|c| c.id).collect();
        commits.retain(|id, _| live.contains(id));
        still.retain(|id, _| live.contains(id));
        struct Cand { i: usize, path: Vec<u32>, exit: Option<usize>, stop_d: f32, at: usize }
        let mut cands: Vec<Cand> = Vec::new();
        for (i, c) in cars.iter().enumerate() {
            let s = still.entry(c.id).or_insert(0.0);
            if c.speed < 0.5 { *s += dt; } else { *s = 0.0; }
            if net.is_turn(c.edge) { // in the box (also after a teleport / lane re-snap): keep its real path
                let (p, x) = chain(&mut std::iter::once(c.edge).chain(c.route.iter().copied()));
                if !commits.contains_key(&c.id) { STATS[0].fetch_add(1, Relaxed); }
                commits.insert(c.id, Commit { path: p, exit: x });
                continue;
            }
            // first turn lane ahead on the route
            let Some(k) = c.route.iter().position(|&e| net.is_turn(e)) else {
                if commits.get(&c.id).is_some_and(|m| m.exit != Some(c.edge) || c.progress > c.half + 0.5) { commits.remove(&c.id); }
                continue;
            };
            let d = (len(c.edge) - c.progress).max(0.0) + c.route[..k].iter().map(|&e| len(e)).sum::<f32>();
            let (path, exit) = chain(&mut c.route[k..].iter().copied());
            if let Some(m) = commits.get(&c.id) {
                if m.exit == Some(c.edge) { // tail still in the box it just crossed
                    if c.progress > c.half + 0.5 { commits.remove(&c.id); } else { continue; }
                } else if m.path == path && d < c.half + 26.0 { continue; } // going in
                else { commits.remove(&c.id); }
            }
            let stop_d = d - c.half - 1.0;
            if stop_d > (c.speed * c.speed / (2.0 * 3.5) + 3.0).max(6.0) { continue; }
            cands.push(Cand { i, path, exit, stop_d, at: k });
        }
        // longest waiting first, then the one closest to its line
        cands.sort_by(|a, b| cars[b.i].wait_t.total_cmp(&cars[a.i].wait_t).then(a.stop_d.total_cmp(&b.stop_d)).then(cars[a.i].id.cmp(&cars[b.i].id)));
        let mut claims: Vec<(Vec<u32>, usize)> = Vec::new(); // paths of long-waiting cars + their approach node
        for cand in cands {
            let c = &cars[cand.i];
            let from = cand.path.first().and_then(|&e| g.edges.get(e as usize)).map_or(usize::MAX, |e| e.from);
            let room = exit_room(g, cars, commits, cand.exit, c.id, &len);
            // fix144a s144 (#219, 13951 j3n at 780,305: a car stopped on the exit lane by the player on foot held every approach for > 30 s,
            // 10196 exit-full hold frames): after FAIL_T s of waiting the exit-full rule no longer holds the car (crossing conflicts still do). GUESSED.
            let exit_ok = room >= 2.0 * c.half + ROOM || c.wait_t > FAIL_T;
            let mut fail = false;
            let clear = commits.iter().all(|(id, m)| {
                if !net.cross(&cand.path, &m.path) { return true; }
                if c.wait_t > FAIL_T && still.get(id).is_some_and(|&t| t > FAIL_T * 0.5) { fail = true; return true; } // it is broken down there
                false
            });
            let yields = claims.iter().any(|(p, f)| *f != from && net.cross(&cand.path, p));
            if c.free || (clear && exit_ok && !yields) {
                STATS[0].fetch_add(1, Relaxed);
                if fail { STATS[3].fetch_add(1, Relaxed); }
                commits.insert(c.id, Commit { path: cand.path, exit: cand.exit });
            } else {
                if !exit_ok { STATS[1].fetch_add(1, Relaxed); }
                else if c.wait_t > CLAIM_T { claims.push((cand.path.clone(), from)); }
                let reroute = (!exit_ok && c.wait_t > REROUTE_T).then_some(cand.at);
                out.insert(c.id, Hold { stop_d: cand.stop_d, reroute });
            }
        }
        out
    }
}

/// Free metres on the exit lane behind its last car, minus what cars already in the box towards it will take.
fn exit_room(g: &LaneGraph, cars: &[CarIn], commits: &HashMap<u32, Commit>, exit: Option<usize>, me: u32, len: &dyn Fn(usize) -> f32) -> f32 {
    let Some(x) = exit else { return f32::MAX };
    let mut room = f32::MAX;
    for o in cars {
        if o.id == me || o.edge != x { continue; }
        let r = o.progress - o.half + o.speed * 2.0; // a moving car makes room
        if r < room { room = r; }
    }
    // the lane continues into a plain next lane: look there too when it is short
    if room == f32::MAX && len(x) < 14.0 {
        let to = g.edges.get(x).map_or(usize::MAX, |e| e.to);
        for o in cars { if o.id != me && g.edges.get(o.edge).is_some_and(|e| e.from == to) { room = room.min(len(x) + o.progress - o.half + o.speed * 2.0); } }
    }
    if room == f32::MAX { return room; }
    for o in cars { if o.id != me && o.edge != x && commits.get(&o.id).is_some_and(|m| m.exit == Some(x)) { room -= 2.0 * o.half + ROOM; } }
    room
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lane_graph::{LaneEdge, LaneNode};
    /// 4 one-lane arms: road lanes 40 m, straight turn lanes 20 m through the box (0 = from south, 1 = from west).
    fn cross() -> LaneGraph {
        let mut g = LaneGraph::default();
        let mut node = |p: Vec3| { let id = g.nodes.len(); g.nodes.push(LaneNode { id, position: p, width: 6.0, lanes: 1, junction: false }); id };
        let v = |x: f32, z: f32| Vec3::new(x, 0.0, z);
        let (s0, s1, n0, n1) = (node(v(2.0, -50.0)), node(v(2.0, -10.0)), node(v(2.0, 10.0)), node(v(2.0, 50.0)));
        let (w0, w1, e0, e1) = (node(v(-50.0, 2.0)), node(v(-10.0, 2.0)), node(v(10.0, 2.0)), node(v(50.0, 2.0)));
        let mut edge = |a: usize, b: usize| { let id = g.edges.len(); let (p, q) = (g.nodes[a].position, g.nodes[b].position); g.edges.push(LaneEdge { id, from: a, to: b, polyline: vec![p, q], width: 3.5, lanes: 1, speed_mps: 10.0, bidirectional: false }); };
        edge(s0, s1); edge(s1, n0); edge(n0, n1); // 0 1 2
        edge(w0, w1); edge(w1, e0); edge(e0, e1); // 3 4 5
        edge(s1, e0); edge(w1, n0); // 6 7 turns
        g
    }
    fn car(id: u32, edge: usize, progress: f32, route: &[usize], speed: f32, wait_t: f32) -> CarIn<'_> { CarIn { id, edge, progress, route, speed, half: 2.4, wait_t, free: false } }
    #[test]
    fn junc143_crossing_cars_wait_and_full_exit_holds() {
        let g = cross();
        let net = Net::build(&g);
        assert!(net.turn[1] && net.turn[4] && net.turn[6] && net.turn[7] && !net.turn[0] && !net.turn[2], "{:?}", net.turn);
        assert!(net.conf[1].contains(&4) && net.conf[1].contains(&7) && !net.conf[1].contains(&6), "{:?}", net.conf);
        let mut c = Control::default();
        c.reset(net);
        // A from the south goes, B from the west (later) waits at its line
        let h = c.step(&g, &[car(1, 0, 35.0, &[1, 2], 5.0, 0.0), car(2, 3, 34.0, &[4, 5], 5.0, 0.0)], 0.1);
        assert!(!h.contains_key(&1) && h.contains_key(&2), "{h:?}");
        // A still in the box after a long wait of B: B does not drive in (old: after 5 s)
        let h = c.step(&g, &[car(1, 1, 10.0, &[2], 0.0, 0.0), car(2, 3, 36.0, &[4, 5], 0.0, 9.0)], 0.1);
        assert!(h.contains_key(&2));
        // A's tail is out: B goes
        let h = c.step(&g, &[car(1, 2, 4.0, &[], 5.0, 0.0), car(2, 3, 36.0, &[4, 5], 0.0, 9.0)], 0.1);
        assert!(h.is_empty(), "{h:?}");
        // full exit: C stays out of the empty box and asks for another turn after REROUTE_T
        c.reset(Net::build(&g));
        let h = c.step(&g, &[car(5, 5, 4.0, &[], 0.0, 0.0), car(6, 3, 36.0, &[4, 5], 0.0, 7.0)], 0.1);
        assert_eq!(h.get(&6).and_then(|x| x.reroute), Some(0), "{h:?}");
    }
    #[test]
    fn junc143_retail_network() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)) else { return };
        let Ok(d) = packs.read("sr_city.bbcity_xbox2") else { return };
        let g = crate::retail_net::retail_graph(&d).expect("retail network");
        let t0 = std::time::Instant::now();
        let n = Net::build(&g);
        let turns = n.turn.iter().filter(|t| **t).count();
        let cf: usize = n.conf.iter().map(|c| c.len()).sum();
        let long = (0..g.edges.len()).filter(|&e| n.turn[e] && LaneGraph::polyline_length(&g.edges[e].polyline) > 40.0).count();
        println!("junc143: {} lanes, {turns} turn lanes ({long} over 40 m), {:.1} conflicts each, built in {} ms", g.edges.len(), cf as f32 / turns.max(1) as f32, t0.elapsed().as_millis());
        for e in g.edges.iter().filter(|e| n.turn[e.id] && e.polyline[0].distance(Vec3::new(731.0, -3.0, 163.0)) < 30.0) {
            println!("  turn {} {:.1?} -> {:.1?} len {:.0} conf {:?}", e.id, e.polyline[0], e.polyline[e.polyline.len() - 1], LaneGraph::polyline_length(&e.polyline), n.conf[e.id]);
        }
        assert!(turns > 500 && turns < g.edges.len());
    }
}
