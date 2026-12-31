// SPDX-License-Identifier: Apache-2.0
//! coord34: special cars that drive to a moving goal (police response cars).
//! Retail notoriety_spawn.xtbl: police arrive in `car_4dr_police01` (2 occupants; FBI `suv_4dr_fbi01`
//! at level 5). The exe asks for a car with `spawn34` (a lane point out of sight, 60-140 m away, from
//! which the lane network reaches the goal), keeps the goal current with `pursue34`, halts the car
//! with `halt34` when it pulled up, and gives it back to ambient rules with `release34`.
//! Routing = Dijkstra over the lane edges (same turn rules as `choose_next_on`), replanned every
//! 1.5 s or when the goal moved > 12 m. While pursuing the car drives "panicked" (faster, no
//! junction waits). GUESSED: distances, speeds, replan rate.

use super::*;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug)]
pub struct Pursuit34 {
    pub goal: Vec3,
    pub planned_goal: Vec3,
    pub replan: f32,
    /// Path end reached within this XZ distance of the goal at the last plan.
    pub reach: f32,
    /// police35: the goal (player) is driving: chase him (direct steering when close) instead of pulling up.
    pub chase: bool,
    /// police35: goal velocity (m/s, for the lead point).
    pub goal_vel: Vec3,
}

/// police35: chase radius / speeds. GUESSED (retail has no pursuit steering constants in the xtbls,
/// incoming/s25-police_pursuit REPORT.md): direct steering inside 45 m on about the same level,
/// lead point = goal + velocity * time-to-reach (max 1.2 s), speed = player speed + 6 m/s (min 12,
/// max 34 m/s); inside 12 m aim at the car itself at +3 m/s = bump / ram from behind.
pub const CHASE_R35: f32 = 45.0;

/// police35: (steering target, desired speed) for a chasing car at `pos`, None = follow the lane route.
pub(crate) fn chase_goal35(p: &Pursuit34, pos: Vec3) -> Option<(Vec3, f32)> {
    if !p.chase || !chase_on35() { return None; }
    let d = xz(pos, p.goal);
    if d > CHASE_R35 || (p.goal.y - pos.y).abs() > 4.0 { return None; }
    let gv = p.goal_vel.with_y(0.0);
    let gs = gv.length();
    if d < 12.0 {
        return Some((p.goal + gv * 0.25, (gs + 3.0).clamp(4.0, 34.0)));
    }
    let lead = (d / (gs + 6.0).max(8.0)).min(1.2);
    Some((p.goal + gv * lead, (gs + 6.0).clamp(12.0, 34.0)))
}

/// sr1qa76: CHASE76 - lane-route speed of a far chasing cop car. police35 = player speed + 8 m/s (14..30): a car
/// that spawned 115 m back closed only ~5 m/s net (job render12_9420: 114 -> 62 m in 11 s at 13 m/s). CHASE76 adds
/// a catch-up term beyond the 45 m direct-steer radius: + 0.12 m/s per m (14..38 m/s). GUESSED (no retail numbers).
pub fn chase_far76(p: &Pursuit34, pos: Vec3) -> f32 {
    let gs = p.goal_vel.with_y(0.0).length();
    if !chase76_on() { return (gs + 8.0).clamp(14.0, 30.0); }
    let extra = (xz(pos, p.goal) - CHASE_R35).max(0.0) * 0.12;
    (gs + 8.0 + extra).clamp(14.0, 38.0)
}

/// sr1qa76: STILWATER_CHASE76=1 = faster catch-up + chase spawns 40-110 m (default OFF until verified), =0 old.
pub fn chase76_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CHASE76").map(|v| v.trim() == "1").unwrap_or(false))
}

/// police35: STILWATER_CHASE35=0 = old (cop cars follow the lane route and pull up beside a driving player).
pub fn chase_on35() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CHASE35").map(|v| v.trim() != "0").unwrap_or(true))
}

/// cops147 SPAWNVIS147 (#265, default ON, =0 old): police response cars and roadblock vans only spawn where the camera
/// cannot see them (outside the view cone + margin, or roof and body behind collision) and at least 45 m away; when no
/// such lane point exists the spawn waits (caller retries) instead of popping in. Retail rule GUESSED (no exe proof).
pub fn spawnvis147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPAWNVIS147").map(|v| v.trim() != "0").unwrap_or(true))
}
/// play170 SPAWNVIS170 (#265 SWAT vans pop in view): SPAWNVIS147 tested only ONE point (the lane point, roof + centre) for a
/// whole roadblock, but the vans stand 6 m apart across the road (+-3 m / +-6 m from that point) and are ~6 m long, so a
/// pillar / lamp / corner hiding the middle let vans spawn in plain view. Now every van spot and both of its ends must be
/// hidden (police response cars: both ends too). Rule GUESSED (retail placement not recovered). STILWATER_SPAWNVIS170=0 = old.
pub fn spawnvis170_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPAWNVIS170").map(|v| v.trim() != "0").unwrap_or(true))
}
/// play170 SPAWNVIS170: every van of an `n`-car roadblock at lane point `p` (lane heading `h`) hidden, centre + both ends
/// (vans stand across the lane = along the road normal, placed like spawn_block35 does).
fn block_hidden170<G: Ground>(view: Option<&TrafficView>, ground: &G, p: Vec3, h: Vec3, n: usize) -> bool {
    let h = h.with_y(0.0).normalize_or_zero();
    let nrm = Vec3::new(h.z, 0.0, -h.x);
    (0..n.max(1)).all(|k| {
        let at = p + nrm * ((k as f32 - (n.max(1) as f32 - 1.0) * 0.5) * 6.0);
        [0.0f32, -3.0, 3.0].iter().all(|&o| hidden(view, ground, at + nrm * o))
    })
}
/// police36: STILWATER_POLICE36=0 = police35 behaviour (spawn anywhere around, no ped ignore, lost at 220 m).
pub fn spawn36_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_POLICE36").map(|v| v.trim() != "0").unwrap_or(true))
}
static SPAWN_VEL36: std::sync::Mutex<[f32; 3]> = std::sync::Mutex::new([0.0; 3]);
/// police36: the pursued player's velocity for the next `spawn34` (police.rs sets it every frame).
pub fn set_spawn_vel36(v: Vec3) { if let Ok(mut g) = SPAWN_VEL36.lock() { *g = v.to_array(); } }
static SPAWN_DETOUR36: std::sync::Mutex<[f32; 2]> = std::sync::Mutex::new([-1.0; 2]);
/// police36: (route detour m, straight distance m) of the last chase spawn; taken once (-1 = none).
pub fn take_spawn_detour36() -> [f32; 2] { SPAWN_DETOUR36.lock().map(|mut g| std::mem::replace(&mut *g, [-1.0; 2])).unwrap_or([-1.0; 2]) }
fn spawn_vel36() -> Vec3 { SPAWN_VEL36.lock().map(|g| Vec3::from_array(*g)).unwrap_or(Vec3::ZERO) }

#[derive(PartialEq)]
struct Node(f32, usize);
impl Eq for Node {}
impl PartialOrd for Node { fn partial_cmp(&self, o: &Self) -> Option<Ordering> { Some(self.cmp(o)) } }
impl Ord for Node { fn cmp(&self, o: &Self) -> Ordering { o.0.total_cmp(&self.0).then(self.1.cmp(&o.1)) } }

fn xz(a: Vec3, b: Vec3) -> f32 { a.with_y(0.0).distance(b.with_y(0.0)) }

/// Closest XZ distance from `goal` to a lane polyline (vertices + segment projections).
fn edge_goal_dist(pl: &[Vec3], goal: Vec3) -> f32 {
    let g = goal.with_y(0.0);
    let mut best = f32::MAX;
    for w in pl.windows(2) {
        let (a, b) = (w[0].with_y(0.0), w[1].with_y(0.0));
        let s = b - a; let l2 = s.length_squared();
        let t = if l2 > 1e-6 { ((g - a).dot(s) / l2).clamp(0.0, 1.0) } else { 0.0 };
        best = best.min((a + s * t).distance(g));
    }
    if pl.len() == 1 { best = xz(pl[0], goal); }
    best
}

/// Lane route from `from` toward `goal`: edges after `from`, and how close the last one gets.
pub(crate) fn plan34(graph: &LaneGraph, outgoing: &[Vec<usize>], offroad: &[u8], from: usize, goal: Vec3, reach: f32) -> Option<(Vec<usize>, f32)> {
    let n = graph.edges.len();
    if from >= n { return None; }
    let mut dist = vec![f32::MAX; n];
    let mut prev = vec![usize::MAX; n];
    let mut heap = BinaryHeap::new();
    dist[from] = 0.0;
    heap.push(Node(0.0, from));
    let mut best = (edge_goal_dist(&graph.edges[from].polyline, goal), from);
    let mut pops = 0;
    while let Some(Node(d, e)) = heap.pop() {
        if d > dist[e] { continue; }
        pops += 1;
        if pops > 40_000 { break; }
        let ed = &graph.edges[e];
        let gd = edge_goal_dist(&ed.polyline, goal);
        if gd < best.0 { best = (gd, e); }
        if gd <= reach && e != from { break; }
        let m = ed.polyline.len();
        if m < 2 { continue; }
        let dir_in = (ed.polyline[m - 1] - ed.polyline[m - 2]).with_y(0.0).normalize_or_zero();
        let Some(out) = outgoing.get(ed.to) else { continue };
        for &o in out {
            let oe = &graph.edges[o];
            if oe.to == ed.from || o == e || oe.polyline.len() < 2 { continue; }
            if offroad.get(o).copied() == Some(2) { continue; }
            let k = oe.polyline.len();
            let d0 = (oe.polyline[1] - oe.polyline[0]).with_y(0.0).normalize_or_zero();
            let de = (oe.polyline[k - 1] - oe.polyline[k - 2]).with_y(0.0).normalize_or_zero();
            if dir_in.dot(d0) < -0.5 || dir_in.dot(de) < -0.7 { continue; }
            let len = LaneGraph::polyline_length(&oe.polyline) + ed.polyline.last().zip(oe.polyline.first()).map_or(0.0, |(a, b)| xz(*a, *b));
            let nd = d + len.max(0.1);
            if nd < dist[o] { dist[o] = nd; prev[o] = e; heap.push(Node(nd, o)); }
        }
    }
    let (gd, end) = best;
    let mut path = Vec::new();
    let mut e = end;
    while e != from && e != usize::MAX { path.push(e); e = prev[e]; if path.len() > 4000 { return None; } }
    if e != from { return None; }
    path.reverse();
    Some((path, gd))
}

impl TrafficDirector {
    /// coord34: one car of type `hint` on a lane `rmin..rmax` from `goal` (out of the camera's view when
    /// possible) that can drive to the goal. Returns its id; it is protected and pursues `goal`.
    pub fn spawn34<G: Ground, F: VehicleFactory>(&mut self, hint: &str, goal: Vec3, rmin: f32, rmax: f32, ground: &G, factory: &mut F) -> Option<u32> {
        if self.graph.edges.is_empty() { return None; }
        // police36: goal velocity set by the exe before the spawn (set_spawn_vel36); unit XZ direction when driving
        let vdir = if spawn36_on() { spawn_vel36().with_y(0.0) } else { Vec3::ZERO };
        let vdir = if vdir.length() > 4.0 { vdir.normalize() } else { Vec3::ZERO };
        // sr1qa76: CHASE76 - a driving player outruns cars that start 100+ m back: spawn ring 40-110 m.
        let (rmin, rmax) = if vdir != Vec3::ZERO && chase76_on() { (rmin.min(40.0), rmax.min(110.0).max(rmin.min(40.0) + 30.0)) } else { (rmin, rmax) };
        let view = self.view;
        let occupied: Vec<Vec3> = self.cars.iter().map(TrafficCar::position).collect();
        let mut cands: Vec<(f32, usize, f32, Vec3, Vec3)> = Vec::new();
        for (e, edge) in self.graph.edges.iter().enumerate() {
            let (Some(a), Some(b)) = (edge.polyline.first(), edge.polyline.last()) else { continue };
            let len = LaneGraph::polyline_length(&edge.polyline);
            if len < 16.0 || a.lerp(*b, 0.5).distance(goal) > rmax + len * 0.5 { continue; }
            if self.offroad.get(e).copied() == Some(2) { continue; }
            if !self.outgoing.get(edge.to).is_some_and(|o| !o.is_empty()) { continue; }
            let fitted = self.fit_done.get(e).copied() == Some(3);
            let mut along = 6.0;
            while along <= len - 6.0 {
                if let Some((p, h)) = self.graph.sample_edge(e, along) {
                    let d = xz(p, goal);
                    if d >= rmin && d <= rmax && h.y.abs() < 0.3 && (p.y - goal.y).abs() < if chase_on35() { 3.5 } else { 12.0 } && // police35: not on an overpass above the player (car 1 in job 3576 spawned 9 m up and drove off along it)
                        occupied.iter().all(|q| q.distance(p) > 10.0) {
                        let hid = hidden(view.as_ref(), ground, p) && (!spawnvis170_on() || [-2.6f32, 2.6].iter().all(|&o| hidden(view.as_ref(), ground, p + h.with_y(0.0).normalize_or_zero() * o))); // play170 SPAWNVIS170: both car ends too
                        if spawnvis147_on() && (!hid || d < 45.0) { along += 10.0; continue; } // cops147 SPAWNVIS147
                        // prefer: hidden, fitted to the road, nearer the inner radius, heading toward the goal
                        let toward = (goal - p).with_y(0.0).normalize_or_zero().dot(h.with_y(0.0).normalize_or_zero());
                        let mut score = (if hid { 100.0 } else { 0.0 }) + (if fitted { 30.0 } else { 0.0 }) - (d - rmin) * 0.3 + toward * 15.0 + self.rng.unit() * 6.0;
                        // police36: the goal drives: prefer a lane BEHIND him running his way (the car comes up from
                        // behind on his road instead of a route that first leads away; job 3581 car 60 fell 66->131 m).
                        if vdir != Vec3::ZERO {
                            let back = (p - goal).with_y(0.0).normalize_or_zero().dot(-vdir);
                            let along = h.with_y(0.0).normalize_or_zero().dot(vdir);
                            if back > 0.7 && along > 0.7 { score += 80.0; } else if back > 0.3 { score += 20.0; }
                        }
                        cands.push((score, e, along, p, h));
                    }
                }
                along += 10.0;
            }
        }
        cands.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut pick = None;
        if vdir == Vec3::ZERO {
            for c in cands.iter().take(16) {
                if let Some((path, gd)) = plan34(&self.graph, &self.outgoing, &self.offroad, c.1, goal, 18.0) {
                    if gd < 40.0 { pick = Some((*c, path, gd)); break; }
                }
            }
        } else {
            // police36: driving goal: of the best 24 candidates take the one whose lane route is SHORTEST relative to
            // the straight distance and whose last edges run the player's way (arrives behind him on his road).
            // Job 3582: the best-scored spot behind him had a route around the block (closing -3 m/s) -> lost.
            let mut best: Option<(f32, (f32, usize, f32, Vec3, Vec3), Vec<usize>, f32)> = None;
            for c in cands.iter().take(24) {
                let Some((path, gd)) = plan34(&self.graph, &self.outgoing, &self.offroad, c.1, goal, 18.0) else { continue };
                if gd >= 40.0 { continue; }
                let mut len = LaneGraph::polyline_length(&self.graph.edges[c.1].polyline) - c.2;
                for &e in &path { len += self.graph.edges.get(e).map_or(0.0, |x| LaneGraph::polyline_length(&x.polyline)); }
                let last = path.last().copied().unwrap_or(c.1);
                let lh = self.graph.edges.get(last).and_then(|x| {
                    let n = x.polyline.len();
                    (n >= 2).then(|| (x.polyline[n - 1] - x.polyline[0]).with_y(0.0).normalize_or_zero())
                }).unwrap_or(Vec3::ZERO);
                // + 0.6/m beyond rmin: a fast player outruns a car that starts 130 m back (job 3587: 18 m/s, cars at 130 m lost)
                let cost = (len - xz(c.3, goal)).max(0.0) + if lh.dot(vdir) > 0.5 { 0.0 } else { 60.0 } - c.0 * 0.2 + (xz(c.3, goal) - rmin).max(0.0) * 0.6;
                if best.as_ref().is_none_or(|b| cost < b.0) { best = Some((cost, *c, path, gd)); }
            }
            if let Some((cost, c, path, gd)) = best {
                if let Ok(mut g) = SPAWN_DETOUR36.lock() { *g = [cost, xz(c.3, goal)]; }
                pick = Some((c, path, gd));
            }
        }
        let ((_, edge, along, p, h), path, gd) = pick?;
        let hit = ground.raycast(p + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0)?;
        let road = p + Vec3::Y * (3.0 - hit.distance);
        let (model, params, resource) = factory.make(Some(hint), road, h).ok()?;
        if resource != hint { return None; } // type not loaded yet: no civilian stand-in
        let hp = params.hitpoints.unwrap_or(4000.0).max(1.0);
        let damage = VehicleDamage::new(hp).ok()?;
        let mut sim = VehicleSim::new(&model, &params, road);
        let low = sim.wheels.iter().map(|w| w.mount.y - w.radius - w.axle.spring_length.max(0.05) * 0.5).fold(f32::MAX, f32::min);
        let low = if low.is_finite() { low } else { model.bbox_min.y };
        sim.position = road + Vec3::Y * (0.05 - low);
        let ride = 0.05 - low;
        sim.rotation = yaw_q(h);
        let speed = self.graph.edges[edge].speed_mps.max(10.0);
        sim.velocity = sim.forward() * speed * 0.8;
        // police36: a chase spawn (out of sight, behind) starts at the player's speed (capped 25 m/s), not 8 m/s
        if vdir != Vec3::ZERO { sim.velocity = sim.forward() * spawn_vel36().with_y(0.0).length().clamp(speed * 0.8, 25.0); }
        let id = self.next_id; self.next_id = self.next_id.wrapping_add(1).max(1);
        self.cars.push(TrafficCar { id, resource, model, sim, damage, edge, progress: along,
            lane: 0, target_speed: speed, blocked_time: 0.0,
            lane_timer: 0.0, protected: true, hijacked: false, route: path, stuck_time: 0.0, ride, kinematic: false,
            steer: 0.0, kin_off: Vec3::ZERO, junction: usize::MAX, dead_end: false, waiting: false, wait_t: 0.0, dbg_desired: 0.0, dbg_limit: 0, dbg_ahead: 0, unstuck_t: 0.0, avoid: 0.0, avoid_hold: 0.0, panic_t: 1.5, panic_from: Vec3::ZERO, dbg_sep: 0, dbg_kin: 0, dbg_v: [0.0; 3], dbg_frame: 0, dbg_t25: [0.0; 4], nudge: 0.0 });
        self.events.push(TrafficEvent { vehicle_id: id, kind: TrafficEventKind::Spawned, position: road });
        self.pursue34.insert(id, Pursuit34 { goal, planned_goal: goal, replan: 1.5, reach: gd, chase: false, goal_vel: Vec3::ZERO });
        Some(id)
    }

    /// police35: one parked (halted, protected) car of type `hint` at road point `at` with heading `h`.
    fn place35<G: Ground, F: VehicleFactory>(&mut self, hint: &str, at: Vec3, h: Vec3, edge: usize, along: f32, ground: &G, factory: &mut F) -> Option<u32> {
        let hit = ground.raycast(at + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0)?;
        let road = at + Vec3::Y * (3.0 - hit.distance);
        let (model, params, resource) = factory.make(Some(hint), road, h).ok()?;
        if resource != hint { return None; }
        let hp = params.hitpoints.unwrap_or(4000.0).max(1.0);
        let damage = VehicleDamage::new(hp).ok()?;
        let mut sim = VehicleSim::new(&model, &params, road);
        let low = sim.wheels.iter().map(|w| w.mount.y - w.radius - w.axle.spring_length.max(0.05) * 0.5).fold(f32::MAX, f32::min);
        let low = if low.is_finite() { low } else { model.bbox_min.y };
        sim.position = road + Vec3::Y * (0.05 - low);
        let ride = 0.05 - low;
        sim.rotation = yaw_q(h);
        sim.velocity = Vec3::ZERO;
        let id = self.next_id; self.next_id = self.next_id.wrapping_add(1).max(1);
        self.cars.push(TrafficCar { id, resource, model, sim, damage, edge, progress: along,
            lane: 0, target_speed: 0.0, blocked_time: 0.0,
            lane_timer: 0.0, protected: true, hijacked: false, route: Vec::new(), stuck_time: 0.0, ride, kinematic: false,
            steer: 0.0, kin_off: Vec3::ZERO, junction: usize::MAX, dead_end: false, waiting: false, wait_t: 0.0, dbg_desired: 0.0, dbg_limit: 0, dbg_ahead: 0, unstuck_t: 0.0, avoid: 0.0, avoid_hold: 0.0, panic_t: 0.0, panic_from: Vec3::ZERO, dbg_sep: 0, dbg_kin: 0, dbg_v: [0.0; 3], dbg_frame: 0, dbg_t25: [0.0; 4], nudge: 0.0 });
        self.events.push(TrafficEvent { vehicle_id: id, kind: TrafficEventKind::Spawned, position: road });
        self.halt34.insert(id);
        Some(id)
    }

    /// police35: roadblock - `n` cars parked across the road at a lane point 45-90 m ahead of `goal` along
    /// `dir` (any direction when `dir` is zero: 40-75 m, out of sight preferred). Cars stand across the lane
    /// (turned 90 deg), 6 m apart along the road normal. GUESSED layout (retail roadblock placement not
    /// recovered: incoming/s25-police_pursuit REPORT.md); the vehicle / crew come from notoriety_spawn.xtbl.
    pub fn spawn_block35<G: Ground, F: VehicleFactory>(&mut self, hint: &str, goal: Vec3, dir: Vec3, n: usize, ground: &G, factory: &mut F) -> Vec<u32> {
        let mut out = Vec::new();
        if self.graph.edges.is_empty() { return out; }
        let dir = dir.with_y(0.0).normalize_or_zero();
        let (rmin, rmax) = if dir == Vec3::ZERO { (40.0, 75.0) } else { (45.0, 90.0) };
        let view = self.view;
        let occupied: Vec<Vec3> = self.cars.iter().map(TrafficCar::position).collect();
        let mut best: Option<(f32, usize, f32, Vec3, Vec3)> = None;
        for (e, edge) in self.graph.edges.iter().enumerate() {
            let (Some(a), Some(b)) = (edge.polyline.first(), edge.polyline.last()) else { continue };
            let len = LaneGraph::polyline_length(&edge.polyline);
            if len < 14.0 || a.lerp(*b, 0.5).distance(goal) > rmax + len * 0.5 { continue; }
            if self.offroad.get(e).copied() == Some(2) { continue; }
            let mut along = 7.0;
            while along <= len - 7.0 {
                if let Some((p, h)) = self.graph.sample_edge(e, along) {
                    let d = xz(p, goal);
                    let to = (p - goal).with_y(0.0).normalize_or_zero();
                    let ahead = if dir == Vec3::ZERO { 1.0 } else { to.dot(dir) };
                    if d >= rmin && d <= rmax && ahead > 0.8 && h.y.abs() < 0.2 && (p.y - goal.y).abs() < 6.0 && occupied.iter().all(|q| q.distance(p) > 9.0) {
                        let hid = hidden(view.as_ref(), ground, p) && (!spawnvis170_on() || block_hidden170(view.as_ref(), ground, p, h, n)); // play170 SPAWNVIS170: every van, both ends
                        if spawnvis147_on() && !hid { along += 8.0; continue; } // cops147 SPAWNVIS147: no roadblock van in view
                        // prefer: straight in front of the player, the lane running along his direction, hidden
                        let along_dir = if dir == Vec3::ZERO { 0.0 } else { h.with_y(0.0).normalize_or_zero().dot(dir).abs() };
                        let score = ahead * 40.0 + along_dir * 25.0 + if hid { 20.0 } else { 0.0 } - (d - rmin) * 0.2 + self.rng.unit() * 4.0;
                        if best.is_none_or(|x| score > x.0) { best = Some((score, e, along, p, h)); }
                    }
                }
                along += 8.0;
            }
        }
        let Some((_, e, along, p, h)) = best else { return out };
        let h = h.with_y(0.0).normalize_or_zero();
        let nrm = Vec3::new(h.z, 0.0, -h.x);
        for k in 0..n {
            let off = (k as f32 - (n as f32 - 1.0) * 0.5) * 6.0;
            let at = p + nrm * off;
            let heading = if k % 2 == 0 { nrm } else { -nrm };
            if let Some(id) = self.place35(hint, at, heading, e, along, ground, factory) { out.push(id); }
        }
        out
    }

    /// coord34: new goal for a pursuing car.
    pub fn pursue34(&mut self, id: u32, goal: Vec3) { if let Some(p) = self.pursue34.get_mut(&id) { p.goal = goal; } }
    /// police35: chase a driving goal (velocity for the lead point); false = drive up and pull up.
    pub fn chase35(&mut self, id: u32, on: bool, goal_vel: Vec3) { if let Some(p) = self.pursue34.get_mut(&id) { p.chase = on; p.goal_vel = goal_vel; } }
    /// police35: a halted car drives on again (pursuit resumes toward `goal`).
    pub fn resume35(&mut self, id: u32, goal: Vec3) {
        self.halt34.remove(&id);
        if let Some(c) = self.car_mut(id) { c.protected = true; c.route.clear(); c.dead_end = false; }
        self.pursue34.insert(id, Pursuit34 { goal, planned_goal: goal, replan: 0.0, reach: f32::MAX, chase: false, goal_vel: Vec3::ZERO });
    }
    /// police35: the car leaves: drives on with ambient rules (not halted, not protected, recycled out of sight).
    pub fn leave35(&mut self, id: u32) {
        self.halt34.remove(&id);
        self.pursue34.remove(&id);
        if let Some(c) = self.car_mut(id) { c.protected = false; c.route.clear(); c.dead_end = false; c.panic_t = 0.0; }
    }
    /// coord34: brake to a stop and stay (pulled up).
    pub fn halt34(&mut self, id: u32) { self.pursue34.remove(&id); self.halt34.insert(id); }
    /// coord34: back to ambient rules (stays parked if halted; may be recycled out of sight).
    pub fn release34(&mut self, id: u32) {
        self.pursue34.remove(&id);
        if let Some(c) = self.car_mut(id) { c.protected = false; }
    }

    /// coord34 (step_cars): replan the route of a pursuing car.
    pub(crate) fn step_pursuit34(graph: &LaneGraph, outgoing: &[Vec<usize>], offroad: &[u8], car: &mut TrafficCar, p: &mut Pursuit34, dt: f32) {
        p.replan -= dt;
        car.panic_t = car.panic_t.max(1.5);
        car.protected = true;
        if p.replan > 0.0 && p.planned_goal.distance(p.goal) < 12.0 && !car.route.is_empty() { return; }
        p.replan = 1.5;
        p.planned_goal = p.goal;
        if let Some((path, gd)) = plan34(graph, outgoing, offroad, car.edge, p.goal, 18.0) {
            if !path.is_empty() { car.route = path; car.dead_end = false; }
            p.reach = gd;
        }
    }
}

impl TrafficDirector {
    /// police35 (QA harness): a drive path along the lanes from the lane nearest `pos` heading `fwd`,
    /// mostly straight on (turns where the street ends), avoiding off-road lanes; points every ~4 m, `len` m long.
    pub fn qa_path35(&self, pos: Vec3, fwd: Vec3, len: f32, seed: u32) -> Vec<Vec3> {
        let mut out = Vec::new();
        let Some((mut e, along)) = nearest_lane_heading(&self.graph, pos, fwd.with_y(0.0).normalize_or_zero()) else { return out };
        let mut a = along;
        let mut total = 0.0;
        let mut k = seed;
        for _ in 0..200 {
            let el = LaneGraph::polyline_length(&self.graph.edges[e].polyline);
            while a < el { if let Some((p, _)) = self.graph.sample_edge(e, a) { out.push(p); } a += 4.0; total += 4.0; if total > len { return out; } }
            let ed = &self.graph.edges[e];
            let m = ed.polyline.len();
            if m < 2 { break; }
            let dir_in = (ed.polyline[m - 1] - ed.polyline[m - 2]).with_y(0.0).normalize_or_zero();
            let Some(outs) = self.outgoing.get(ed.to) else { break };
            let mut c: Vec<(f32, usize)> = outs.iter().copied().filter(|&o| o != e && self.graph.edges[o].to != ed.from && self.graph.edges[o].polyline.len() >= 2 && self.offroad.get(o).copied() != Some(2))
                .map(|o| { let pl = &self.graph.edges[o].polyline; ((pl[1] - pl[0]).with_y(0.0).normalize_or_zero().dot(dir_in), o) }).filter(|x| x.0 > -0.3).collect();
            if c.is_empty() { break; }
            c.sort_by(|x, y| y.0.total_cmp(&x.0));
            // straight on when there is a straight lane; else alternate left / right turns by seed
            k = k.wrapping_mul(1664525).wrapping_add(1013904223);
            e = if c[0].0 > 0.9 { c[0].1 } else { c[((k >> 16) as usize) % c.len()].1 };
            a = 0.0;
        }
        out
    }
}

fn yaw_q(h: Vec3) -> glam::Quat {
    let h = Vec3::new(h.x, 0.0, h.z).normalize_or_zero();
    if h == Vec3::ZERO { glam::Quat::IDENTITY } else { glam::Quat::from_rotation_y(h.x.atan2(h.z)) }
}
