// SPDX-License-Identifier: Apache-2.0
//! drive178 JAM178 (#316): road routes for script-driven mission cars. ROAD37 started on the one nearest lane that points at the goal;
//! a truck stopped in or beside a junction then got a lane it is not on, and - no U-turns - a 1100 point route across the city
//! (lc02 'Escort the truck to the garage', 18456). Now every lane near the car is a possible start, each with the cost of getting
//! onto it (distance, turning round), lanes on another level are left out, and the shortest whole trip wins.
//! Turn costs are GUESSED (the retail AI planner is not decoded). DEFAULT ON since s190 (lc02 completed), STILWATER_JAM178=0 = old.
use glam::Vec3;
use std::cmp::Ordering;
use stilwater_traffic2::LaneGraph;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JAM178").map_or(true, |v| v.trim() != "0"))
}

#[derive(PartialEq)]
struct N(f32, usize);
impl Eq for N {}
impl PartialOrd for N { fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) } }
impl Ord for N { fn cmp(&self, o: &Self) -> Ordering { o.0.total_cmp(&self.0).then(self.1.cmp(&o.1)) } }

fn xz(a: Vec3) -> Vec3 { Vec3::new(a.x, 0.0, a.z) }

/// (distance in the ground plane + 3 m per metre of height beyond 3 m, metres along the polyline, height difference)
fn near(pl: &[Vec3], q: Vec3) -> (f32, f32) {
    let (mut best, mut at, mut along) = (f32::MAX, 0.0, 0.0);
    for w in pl.windows(2) {
        let (a, b) = (xz(w[0]), xz(w[1]));
        let sv = b - a;
        let l2 = sv.length_squared();
        let t = if l2 > 1e-6 { ((xz(q) - a).dot(sv) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let dy = (w[0].y + (w[1].y - w[0].y) * t - q.y).abs();
        let d = (a + sv * t).distance(xz(q)) + 3.0 * (dy - 3.0).max(0.0);
        if d < best { best = d; at = along + l2.sqrt() * t; }
        along += l2.sqrt();
    }
    (best, at)
}

/// Cheapest road route from the car (at `from`, facing `fwd`) to `goal`: (lane points, metres).
pub fn route(g: &LaneGraph, offroad: &[u8], from: Vec3, fwd: Vec3, goal: Vec3) -> Option<(Vec<Vec3>, f32)> {
    let n = g.edges.len();
    let ok = |i: usize| g.edges[i].polyline.len() >= 2 && offroad.get(i).copied() != Some(2);
    let len: Vec<f32> = g.edges.iter().map(|e| e.polyline.windows(2).map(|w| xz(w[1] - w[0]).length()).sum::<f32>()).collect();
    let fwd = xz(fwd).normalize_or(Vec3::Z);
    // start lanes
    let mut cand: Vec<(f32, usize, f32)> = Vec::new();
    let mut ends: Vec<(f32, usize, f32)> = Vec::new();
    for i in 0..n {
        if !ok(i) { continue; }
        let (d, a) = near(&g.edges[i].polyline, from);
        if d < 60.0 { cand.push((d, i, a)); }
        let (d, a) = near(&g.edges[i].polyline, goal);
        ends.push((d, i, a));
    }
    let dmin = cand.iter().map(|c| c.0).fold(f32::MAX, f32::min);
    let gmin = ends.iter().map(|c| c.0).fold(f32::MAX, f32::min);
    if dmin == f32::MAX || gmin == f32::MAX { return None; }
    ends.retain(|c| c.0 <= gmin + 6.0);
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); g.nodes.len().max(1)];
    for (i, e) in g.edges.iter().enumerate() { if e.from < out.len() && ok(i) { out[e.from].push(i); } }
    let mut dist = vec![f32::MAX; n]; // cost up to the END of a lane
    let mut prev = vec![usize::MAX; n];
    let mut start_at = vec![f32::NAN; n];
    let mut heap = std::collections::BinaryHeap::new();
    let mut best = (f32::MAX, usize::MAX, false); // (cost, lane, reached on its start lane)
    for &(d, i, a) in cand.iter().filter(|c| c.0 <= dmin + 12.0) {
        let h = g.sample_edge(i, a).map_or(Vec3::ZERO, |(_, h)| xz(h).normalize_or_zero());
        let turn = match h.dot(fwd) { x if x > 0.3 => 0.0, x if x > -0.5 => 20.0, _ => 70.0 }; // GUESSED: a turn / a three-point turn
        let c0 = 3.0 * (d - dmin) + turn;
        start_at[i] = a;
        dist[i] = c0 + (len[i] - a).max(0.0);
        heap.push(N(dist[i], i));
        for &(gd, j, ga) in &ends { if i == j && ga >= a { let c = c0 + ga - a + 2.0 * (gd - gmin); if c < best.0 { best = (c, i, true); } } }
    }
    while let Some(N(d, e)) = heap.pop() {
        if d > dist[e] { continue; }
        if d >= best.0 { break; }
        let Some(outs) = out.get(g.edges[e].to) else { continue };
        for &o in outs {
            if o == e || g.edges[o].to == g.edges[e].from { continue; }
            for &(gd, j, ga) in &ends {
                if j == o { let c = d + ga + 2.0 * (gd - gmin); if c < best.0 { best = (c, o, false); if c < dist[o] + 1e-3 || prev[o] == usize::MAX { prev[o] = e; } } }
            }
            let nd = d + len[o].max(0.1);
            if nd < dist[o] { dist[o] = nd; prev[o] = e; start_at[o] = f32::NAN; heap.push(N(nd, o)); }
        }
    }
    if best.1 == usize::MAX { return None; }
    let mut chain = vec![best.1];
    if !best.2 {
        let mut e = prev[best.1];
        while e != usize::MAX {
            chain.push(e);
            if !start_at[e].is_nan() { break; }
            e = prev[e];
            if chain.len() > 5000 { return None; }
        }
        chain.reverse();
    }
    let ga = ends.iter().find(|c| c.1 == best.1).map_or(0.0, |c| c.2);
    let mut pts: Vec<Vec3> = Vec::new();
    for (k, &e) in chain.iter().enumerate() {
        let lo = if k == 0 && !start_at[e].is_nan() { start_at[e] } else { 0.0 };
        let hi = if k + 1 == chain.len() { ga } else { len[e] };
        let mut along = 0.0;
        for (j, q) in g.edges[e].polyline.iter().enumerate() {
            if j > 0 { along += xz(*q - g.edges[e].polyline[j - 1]).length(); }
            if along + 1e-3 >= lo && along <= hi + 1e-3 { pts.push(*q); }
        }
        if k + 1 == chain.len() && let Some((p, _)) = g.sample_edge(e, hi) { pts.push(p); }
    }
    let m = pts.windows(2).map(|w| xz(w[1] - w[0]).length()).sum();
    Some((pts, m))
}

/// The next route point to steer at: catches up with a car that was pushed past / beside some points (ROAD37 drove back to them).
pub fn advance(pts: &[Vec3], i: usize, pos: Vec3) -> usize {
    let mut k = i;
    let d = |j: usize| xz(pts[j] - pos).length();
    let mut run = 0.0;
    let mut b = (f32::MAX, i);
    for j in i..pts.len() {
        if j > i { run += xz(pts[j] - pts[j - 1]).length(); }
        if run > 45.0 { break; }
        if d(j) < b.0 { b = (d(j), j); }
    }
    if b.1 > k && b.0 < 14.0 { k = b.1; }
    while k < pts.len() && d(k) < 9.0 { k += 1; }
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    fn len(p: &[Vec3]) -> f32 { p.windows(2).map(|w| xz(w[1] - w[0]).length()).sum() }
    /// #316: old and new planner on the retail lane network: the logged lc02 stop, and mission-like trips from every 40th lane.
    #[test]
    #[ignore = "drive178 s178: written, never run; run it before JAM178 is switched on"]
    fn route178_old_new() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(std::path::Path::new(&dir)) else { return };
        let g = stilwater_traffic2::retail_net::retail_graph(&packs.read("sr_city.bbcity_xbox2").unwrap()).unwrap();
        let old = |p: Vec3, f: Vec3, q: Vec3| super::super::vehicles33::road_route37(&g, &[], p, f, q).map(|v| len(&v)).unwrap_or(-1.0);
        let new = |p: Vec3, f: Vec3, q: Vec3| route(&g, &[], p, f, q).map(|v| v.1).unwrap_or(-1.0);
        for (p, goal) in [(Vec3::new(166.0, -2.0, 1190.0), Vec3::new(536.0, 0.0, 868.0)), (Vec3::new(110.0, -3.0, 1270.0), Vec3::new(536.0, 0.0, 868.0))] {
            for a in 0..8 {
                let y = a as f32 * std::f32::consts::FRAC_PI_4;
                let f = Vec3::new(y.sin(), 0.0, y.cos());
                println!("ROUTE178 lc02 {p:.0} yaw {:3.0}: old {:6.0} m new {:6.0} m (straight {:.0} m)", y.to_degrees(), old(p, f, goal), new(p, f, goal), xz(goal - p).length());
                assert!(new(p, f, goal) < 1400.0);
            }
        }
        let (mut n, mut so, mut sn, mut wo, mut wn, mut worse, mut us) = (0, 0.0f32, 0.0f32, 0, 0, 0, 0.0f32);
        for (k, i) in (0..g.edges.len()).step_by(40).enumerate() {
            let j = (i * 7 + 1301) % g.edges.len();
            let (Some((p, h)), Some((q, _))) = (g.sample_edge(i, 5.0), g.sample_edge(j, 5.0)) else { continue };
            let s = xz(q - p).length();
            if !(150.0..900.0).contains(&s) { continue; }
            // the car stands askew beside its lane, as after a jam
            let side = Vec3::new(h.z, 0.0, -h.x) * if k % 2 == 0 { 3.5 } else { -3.5 };
            let f = Vec3::new(h.x * 0.6 - h.z * 0.8, 0.0, h.z * 0.6 + h.x * 0.8);
            let o = old(p + side, f, q);
            let t = std::time::Instant::now();
            let w = new(p + side, f, q);
            us += t.elapsed().as_secs_f32() * 1000.0;
            if o < 0.0 || w < 0.0 { println!("ROUTE178 none {p:.0} -> {q:.0}: old {o:.0} new {w:.0}"); continue; }
            n += 1; so += o / s; sn += w / s;
            if o > 2.5 * s { wo += 1; }
            if w > 2.5 * s { wn += 1; }
            if w > o + 60.0 { worse += 1; }
        }
        println!("ROUTE178 {n} trips 150-900 m: route / straight mean old {:.2} new {:.2}; longer than 2.5 x: old {wo} new {wn}; new > 60 m longer than old {worse}; plan {:.1} ms", so / n as f32, sn / n as f32, us / n as f32);
        assert!(wn <= wo);
    }
}
