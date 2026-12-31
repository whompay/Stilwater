// SPDX-License-Identifier: Apache-2.0
//! esc67: SR2 police response, part 2 (tss01 escape + general).
//! - Mission police cars DRIVE: chase cars (vehicle_chase) and scripted path cars (vehicle_pathfind_to) are steered as
//!   sr-physics cars. Chase cars follow the RETAIL SR2 road lanes (sr2_city.city_pc via sr2_map64::roads, routed with the
//!   GPS Dijkstra of mission/gps.rs), path cars follow the mission's cts path navpoints. Lookahead steering, corner +
//!   arrival braking, reverse-and-retry when stuck (no straight-line kinematic slide any more); after 3 failed retries
//!   a chase car gives up and its cops get out (GUESSED retail AI behaviour).
//! - vehicle_set_sirens / vehicle_set_sirenlights (retail natives tss01 calls on every police car): POLICE_SIREN_LOOP
//!   (audio_boot.idx_map bank 'Vehicle Sfx Streaming') follows the car + a red/blue light bar on the roof.
//! - SR2 notoriety (police): retail notoriety_levels.xtbl limits/decay + notoriety.xtbl police/civilian events from
//!   sr2_combat hits, clamped by the script's notoriety_set_min / _max (tss01: max 0 in the prison, min=max=1 on the
//!   docks stage) -> the retail HUD meter (hud.lua sr2_notoriety 'police' row, sr2_hud59).
//! STILWATER_ESC67=0 = esc66 behaviour.

use crate::sr2_mission::Io;
use glam::{Quat, Vec3};
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ESC67").map_or(true, |v| v.trim() != "0"))
}

fn arg_str(a: &MultiValue, i: usize) -> Option<String> { match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None } }
fn arg_num(a: &MultiValue, i: usize) -> Option<f64> { match a.get(i)? { Value::Integer(n) => Some(*n as f64), Value::Number(n) => Some(*n), _ => None } }
fn arg_bool(a: &MultiValue, i: usize) -> Option<bool> { match a.get(i)? { Value::Boolean(b) => Some(*b), Value::Nil => None, _ => Some(true) } }
fn g2e(p: Vec3) -> Vec3 { Vec3::new(-p.x, p.y, p.z) }
fn flat(v: Vec3) -> Vec3 { Vec3::new(v.x, 0.0, v.z) }

// ------------------------------------------------------------------------------------------------
// driving

/// chase cruise speed (m/s). GUESSED (retail police AI speeds live in the exe); path cars use the script speed.
const CHASE_CRUISE: f32 = 19.0;
/// chase cars stop this far from the target (m, GUESSED: retail cops pull up a car length away)
const CHASE_STOP: f32 = 9.0;
/// comfortable braking deceleration for the arrival speed curve (m/s^2, GUESSED)
const DECEL: f32 = 5.5;

#[derive(Default)]
struct Drv {
    /// engine-space route (road lane dots or path nodes)
    route: Vec<Vec3>,
    ri: usize,
    replan: f32,
    gps: crate::mission::gps::Gps,
    /// progress watchdog: (pos at last progress, seconds without 1.2 m progress)
    prog: (Vec3, f32),
    /// > 0: reversing for this many seconds
    rev: f32,
    rev_steer: f32,
    retries: u32,
    gave_up: bool,
    speed: f32,
    log_t: f32,
    roads: bool,
    /// esc69: goal of the current police route
    goal69: Vec3,
    age69: f32,
    warped69: bool,
}

/// scripted path drive (vehicle_pathfind_to) on a physics car: original speed restored at the end
struct PathDrv { cruise: f32 }

#[derive(Default)]
struct St {
    io_ptr: usize,
    drv: HashMap<String, Drv>,
    paths: HashMap<String, PathDrv>,
    sirens: HashMap<String, (bool, bool)>, // vehicle -> (audio, lights)
    siren_h: HashMap<String, i64>,
    poses: HashMap<String, (Vec3, Quat, f32, f32)>, // engine pos, rot, roof y (local), half width
    /// esc69: retail light-bar points per vehicle (car space, colour 0 red 1 blue 2 white)
    lightpts: HashMap<String, Vec<(Vec3, u8)>>,
    /// esc69: siren points per flow62 vehicle kind (boat_speed01 'Siren_*'), None = loading
    kindpts: HashMap<String, Option<Vec<(Vec3, u8)>>>,
    kind_ch: Option<(std::sync::mpsc::Sender<(String, Vec<(Vec3, u8)>)>, std::sync::mpsc::Receiver<(String, Vec<(Vec3, u8)>)>)>,
    cards: Vec<sr_render::ParticleCard>,
    /// ride76 LBAR76: lit red / blue lamps this frame (engine pos, 0 red 1 blue) for carfx73's light-bar ground cast
    casts76: Vec<(Vec3, u8)>,
    /// look81: flow62 (boat / heli) lamp cards / casts in hull space: (index in cards / casts76, vehicle, local point) -> re-placed
    /// on the hull's current draw xform (sr2_look81::pose81) when read, so they ride the drawn hull (bob / pitch / roll / tilt, no lag)
    loc81: Vec<(usize, String, Vec3)>,
    cast81: Vec<(usize, String, Vec3)>,
    t: f32,
    noto: Noto,
    events: Vec<(String, bool, Option<String>)>, // (victim, killed, by)
    ev_last: HashMap<&'static str, f32>,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

/// esc67: speed of a mission car this frame (m/s), for esc66's arrival test.
pub(crate) fn speed(v: &str) -> f32 { ST.with(|s| s.borrow().drv.get(v).map_or(0.0, |d| d.speed.abs())) }
/// esc67: the chase car gave up (stuck after its retries) -> its cops get out (esc66).
pub(crate) fn gave_up(v: &str) -> bool { ST.with(|s| s.borrow().drv.get(v).is_some_and(|d| d.gave_up)) }
/// esc67: forget a car's driver state (chase ended).
pub(crate) fn forget(v: &str) { ST.with(|s| { s.borrow_mut().drv.remove(v); }) }
/// esc67: this physics car is driven along its script path by esc67 (veh65 must not teleport it to Io.pos).
pub(crate) fn owns_path(v: &str) -> bool { on() && ST.with(|s| s.borrow().paths.contains_key(v)) }

fn steer_to(pos: Vec3, fwd: Vec3, aim: Vec3) -> f32 {
    let to = flat(aim - pos);
    let f = flat(fwd).normalize_or_zero();
    to.dot(Vec3::Y.cross(f)).atan2(to.dot(f)) // > 0 = aim on the left (esc66 pursue sign, VERIFIED 7782)
}

// ------------------------------------------------------------------------------------------------
// esc69: police router. Chase cars route on the retail SR2 road lanes (sr2_city.city_pc) treating every lane as two-way
// (GUESSED retail cop behaviour: pursuit cars use the opposite lane / wrong way). The GPS router (mission/gps.rs) follows
// lane directions only: in 8200 the run_gun cars got routes whose first points were behind / across the island, never
// advanced (route 0/23) and gave up after 3 reverse retries at their spawn.

/// nearest point on the lane network: (edge, along m, point, cost distance). Height difference counts x3 (no snapping to
/// a road on another level, e.g. the bridge deck above).
fn snap69(g: &stilwater_traffic2::LaneGraph, p: Vec3) -> Option<(usize, f32, Vec3, f32)> {
    let mut best: Option<(usize, f32, Vec3, f32)> = None;
    for (ei, e) in g.edges.iter().enumerate() {
        let pl = &e.polyline;
        if pl.len() < 2 { continue; }
        // cheap reject: first point farther than 600 m
        if flat(pl[0] - p).length_squared() > 600.0 * 600.0 { continue; }
        let mut along = 0.0;
        for w in pl.windows(2) {
            let (a, b) = (w[0], w[1]);
            let ab = b - a;
            let l = ab.length();
            let t = if l > 1e-4 { ((p - a).dot(ab) / (l * l)).clamp(0.0, 1.0) } else { 0.0 };
            let q = a + ab * t;
            let c = flat(q - p).length() + (q.y - p.y).abs() * 3.0;
            if best.is_none_or(|b| c < b.3) { best = Some((ei, along + l * t, q, c)); }
            along += l;
        }
    }
    best
}

/// points of edge `e` between along a and along b (either direction), excluding nothing.
fn walk69(e: &[Vec3], a: f32, b: f32) -> Vec<Vec3> {
    let mut cum = vec![0.0f32];
    for w in e.windows(2) { cum.push(cum.last().unwrap() + w[0].distance(w[1])); }
    let at = |d: f32| -> Vec3 {
        for k in 0..e.len() - 1 { if d <= cum[k + 1] || k + 2 == e.len() { let l = (cum[k + 1] - cum[k]).max(1e-4); return e[k].lerp(e[k + 1], ((d - cum[k]) / l).clamp(0.0, 1.0)); } }
        *e.last().unwrap()
    };
    let mut out = vec![at(a)];
    if b >= a { for k in 0..e.len() { if cum[k] > a && cum[k] < b { out.push(e[k]); } } }
    else { for k in (0..e.len()).rev() { if cum[k] < a && cum[k] > b { out.push(e[k]); } } }
    out.push(at(b));
    out
}

/// esc69: two-way shortest route on the lane graph from `from` to `to` (engine space), as a point list.
fn route69(g: &stilwater_traffic2::LaneGraph, from: Vec3, to: Vec3) -> Option<(Vec<Vec3>, f32, f32)> {
    use std::cmp::Reverse;
    let (se, sa, _, sd) = snap69(g, from)?;
    let (ge, ga, _, gd) = snap69(g, to)?;
    let len = |e: usize| stilwater_traffic2::LaneGraph::polyline_length(&g.edges[e].polyline);
    let n = g.nodes.len();
    let mut adj: Vec<Vec<(usize, usize, bool)>> = vec![Vec::new(); n]; // (edge, other node, forward)
    for (i, e) in g.edges.iter().enumerate() { adj[e.from].push((i, e.to, true)); adj[e.to].push((i, e.from, false)); }
    let mut cost = vec![f32::INFINITY; n];
    let mut prev: Vec<Option<(usize, usize, bool)>> = vec![None; n]; // (edge, from node, forward)
    let mut q = std::collections::BinaryHeap::new();
    let key = |c: f32| Reverse((c * 100.0) as u64);
    let (sf, st) = (g.edges[se].from, g.edges[se].to);
    cost[sf] = sa; cost[st] = len(se) - sa;
    q.push((key(cost[sf]), sf)); q.push((key(cost[st]), st));
    while let Some((Reverse(c), u)) = q.pop() {
        if c as f32 / 100.0 > cost[u] + 0.02 { continue; }
        for &(ei, v, fwd) in &adj[u] {
            let nc = cost[u] + len(ei);
            if nc < cost[v] { cost[v] = nc; prev[v] = Some((ei, u, fwd)); q.push((key(nc), v)); }
        }
    }
    let (gf, gt) = (g.edges[ge].from, g.edges[ge].to);
    let via_from = cost[gf] + ga;
    let via_to = cost[gt] + len(ge) - ga;
    let direct = if se == ge { Some((sa - ga).abs()) } else { None };
    let best = via_from.min(via_to);
    if !best.is_finite() && direct.is_none() { return None; }
    if let Some(d) = direct && d <= best { return Some((walk69(&g.edges[se].polyline, sa, ga), sd, gd)); }
    let end_node = if via_from <= via_to { gf } else { gt };
    // node chain back to a start node
    let mut chain = Vec::new();
    let mut u = end_node;
    while let Some((ei, w, fwd)) = prev[u] { chain.push((ei, fwd)); u = w; if chain.len() > 4000 { break; } }
    chain.reverse();
    let first_node = u;
    let mut pts = walk69(&g.edges[se].polyline, sa, if first_node == sf { 0.0 } else { len(se) });
    for (ei, fwd) in chain {
        let pl = &g.edges[ei].polyline;
        if fwd { pts.extend(pl.iter().skip(1).copied()); } else { pts.extend(pl.iter().rev().skip(1).copied()); }
    }
    pts.extend(walk69(&g.edges[ge].polyline, if end_node == gf { 0.0 } else { len(ge) }, ga).into_iter().skip(1));
    pts.dedup_by(|a, b| a.distance(*b) < 0.5);
    Some((pts, sd, gd))
}

/// esc69: car-only lane graph for police routing: retail lane flag 0x400 (roads) without 0x40000 (boat lanes, y -5 on the
/// water). The GPS graph (sr2_map64 flags & 0x500) also holds 0x100 = PEDESTRIAN paths (8201: the run_gun cars were routed up
/// the prison stairs, start snap (-1572 17.4 -1197) = a zig-zag stair lane). VERIFIED by plotting the lanes around the island
/// (_agents/world12/tools/lanes69.py): 0x400/0x401 = the island roads, 0x100/0x101 = stairs + footpaths, 0x40001 = sea lanes.
fn police_roads69() -> Option<std::sync::Arc<stilwater_traffic2::LaneGraph>> {
    static G: std::sync::OnceLock<Option<std::sync::Arc<stilwater_traffic2::LaneGraph>>> = std::sync::OnceLock::new();
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if !STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        let _ = std::thread::Builder::new().name("esc69 police roads".into()).spawn(|| {
            let g = sr_formats::sr2_tables::Sr2Install::find_default().and_then(|i| i.read("sr2_city.city_pc")).and_then(|d| crate::sr2_map64::parse_lanes(&d)).map(|l| {
                let roads: Vec<crate::sr2_map64::Lane> = l.into_iter().filter(|x| x.flags & 0x400 != 0 && x.flags & 0x40000 == 0).collect();
                std::sync::Arc::new(crate::sr2_map64::build_graph(&roads))
            });
            log::info!("esc69: police road graph {}", g.as_ref().map_or("FAILED".to_string(), |g| format!("{} nodes {} lanes (flag 0x400, no sea lanes)", g.nodes.len(), g.edges.len())));
            let _ = G.set(g);
        });
    }
    G.get().cloned().flatten()
}

fn route_on69() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(route_on69_raw146); } route_on69_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn route_on69_raw146() -> bool { std::env::var("STILWATER_ESC69_ROUTE").map_or(true, |v| v.trim() != "0") }

/// One driving step (engine space). `goal` = chase target or the last path node; `stop` = stop distance from goal;
/// `route_nodes` = Some(path nodes) for script paths, None = route on the SR2 road lanes.
fn drive_step(d: &mut Drv, name: &str, pos: Vec3, fwd: Vec3, speed: f32, goal: Vec3, stop: f32, cruise: f32, route_nodes: Option<&[Vec3]>, dt: f32) -> sr_vehicle::sim::Controls {
    use sr_vehicle::sim::Controls;
    d.speed = speed;
    let dist_goal = flat(goal - pos).length();
    // route
    d.replan -= dt;
    if let Some(n) = route_nodes {
        if d.route.len() != n.len() || d.route.first() != n.first() { d.route = n.to_vec(); d.ri = 0; }
    } else if d.replan <= 0.0 {
        d.replan = 1.0; // GUESSED replan rate (police34 uses 1.5 s)
        let g = crate::sr2_map64::roads();
        d.roads = g.is_some();
        let pg = if route_on69() { police_roads69() } else { None };
        if dist_goal > 30.0 && let Some(g) = pg.as_deref() {
            // esc69: two-way police route (see route69); replanned every 3 s or when the goal moved > 15 m
            d.age69 += 1.0;
            if d.route.is_empty() || d.age69 >= 4.0 || d.goal69.distance(goal) > 15.0 {
                d.age69 = 0.0;
                d.goal69 = goal;
                match route69(g, pos, goal) {
                    Some((pts, sd, gd)) if !pts.is_empty() => {
                        log::info!("esc69 route {name}: {} pts {:.0} m, start snap {:.1} m first ({:.1} {:.1} {:.1}), goal snap {:.1} m", pts.len(), stilwater_traffic2::LaneGraph::polyline_length(&pts), sd, pts[0].x, pts[0].y, pts[0].z, gd);
                        d.route = pts; d.ri = 0;
                    }
                    _ => { log::info!("esc69 route {name}: none"); d.route.clear(); d.ri = 0; }
                }
            }
        } else if !route_on69() && dist_goal > 30.0 && let Some(g) = g.as_deref() {
            d.gps.update(Some(g), pos, Some((goal, true)));
            let dots: Vec<Vec3> = d.gps.dots.iter().copied().collect();
            if !dots.is_empty() { d.route = dots; d.ri = 0; }
        } else { d.route.clear(); d.ri = 0; }
    }
    // reversing (stuck recovery)
    if d.rev > 0.0 {
        d.rev -= dt;
        if d.rev <= 0.0 { d.prog = (pos, 0.0); d.replan = 0.0; d.age69 = 99.0; }
        return Controls { throttle: -0.75, brake: 0.0, steer: d.rev_steer, handbrake: false };
    }
    // aim point: closest route point ahead, then the first one >= lookahead away
    let look = if route_nodes.is_some() { 4.0 + speed.max(0.0) * 0.4 } else { 7.0 + speed.max(0.0) * 0.55 }; // esc69: script paths hold the line tighter
    let mut aim = goal;
    let mut far = goal;
    if !d.route.is_empty() && dist_goal > if route_nodes.is_some() { 3.0 } else { 22.0 } { // esc69: script paths follow the line to the end
        let (mut best, mut bd) = (d.ri, f32::INFINITY);
        for k in d.ri..(d.ri + 12).min(d.route.len()) { let x = flat(d.route[k] - pos).length(); if x < bd { bd = x; best = k; } }
        d.ri = best;
        let mut k = best;
        while k + 1 < d.route.len() && flat(d.route[k] - pos).length() < look { k += 1; }
        aim = d.route[k];
        let mut j = k;
        while j + 1 < d.route.len() && flat(d.route[j] - pos).length() < look * 2.2 { j += 1; }
        far = d.route[j];
        // script path: drop passed nodes so vehicle_pathfind_check_done / riders see the progress
    }
    let ang = steer_to(pos, fwd, aim);
    let ang_far = steer_to(pos, fwd, far);
    let steer = (ang * 1.7).clamp(-1.0, 1.0);
    // desired speed: cruise, slower for the heading error + the coming corner, arrival curve
    let turn = ang.abs().max(ang_far.abs() * 0.8);
    let mut want = cruise * (1.0 - turn / 1.4).clamp(0.3, 1.0);
    want = want.min((2.0 * DECEL * (dist_goal - stop).max(0.0)).sqrt());
    if ang.abs() > 1.9 { want = want.min(5.0); } // aim behind: crawl round in a tight turn (GUESSED)
    let (throttle, brake) = if speed < want - 0.5 { (((want - speed) / 4.0).clamp(0.35, 1.0), 0.0) } else if speed > want + 1.0 { (0.0, ((speed - want) / 5.0).clamp(0.25, 1.0)) } else { (0.15, 0.0) };
    // stuck watchdog: wanted to move but < 1.2 m progress in 2.2 s -> reverse 1.6 s with the opposite steer, replan
    if d.prog.0.distance(pos) > 1.2 { d.prog = (pos, 0.0); } else if want > 2.0 { d.prog.1 += dt; } else { d.prog.1 = 0.0; }
    if d.prog.1 > 2.2 {
        d.retries += 1;
        d.prog = (pos, 0.0);
        if d.retries > 3 { if !d.gave_up { log::info!("esc67: {name} stuck after 3 reverse retries at engine ({:.1} {:.1} {:.1}), {:.0} m from goal -> gives up", pos.x, pos.y, pos.z, dist_goal); } d.gave_up = true; }
        else { d.rev = 1.6; d.rev_steer = if steer >= 0.0 { -1.0 } else { 1.0 }; log::info!("esc67: {name} stuck ({:.0} m from goal) -> reverse retry {}", dist_goal, d.retries); }
    }
    d.log_t -= dt;
    if d.log_t <= 0.0 {
        d.log_t = 2.0;
        log::info!("esc67: drive {name} pos ({:.1} {:.1} {:.1}) v {:.1} want {:.1} goal {:.0} m route {}/{} roads {} steer {:.2}", pos.x, pos.y, pos.z, speed, want, dist_goal, d.ri, d.route.len(), d.roads, steer);
    }
    if d.gave_up { return Controls { throttle: 0.0, brake: 1.0, steer: 0.0, handbrake: true }; }
    Controls { throttle, brake, steer, handbrake: false }
}

/// esc69 (veh65, chase cars): a chase car that starts off the road network (> 25 m from its route start) while the player is
/// > 60 m away is put once onto the road at its route start, facing along the route. GUESSED stand-in for the retail vehicle
/// navmesh: the tss01 run_gun cars spawn on a fenced terrace 50 m from the nearest road lane and never got out (8200-8203).
pub(crate) fn warp69(name: &str, pos: Vec3, player: Vec3) -> Option<(Vec3, f32)> {
    if !on() || !route_on69() { return None; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let d = s.drv.get_mut(name)?;
        if d.warped69 || d.route.len() < 2 { return None; }
        let r0 = d.route[0];
        if flat(r0 - pos).length() < 25.0 || flat(pos - player).length() < 60.0 { return None; }
        d.warped69 = true;
        d.prog = (r0, 0.0); d.retries = 0; d.ri = 0; d.rev = 0.0; d.gave_up = false;
        let dir = flat(d.route[3.min(d.route.len() - 1)] - r0).normalize_or_zero();
        log::info!("esc69: {name} off-road start {:.0} m from the road, player {:.0} m away -> put on the road at ({:.1} {:.1} {:.1}) (GUESSED)", flat(r0 - pos).length(), flat(pos - player).length(), r0.x, r0.y, r0.z);
        Some((r0, dir.x.atan2(dir.z)))
    })
}

/// esc67: chase controls for a physics chase car (engine space; replaces esc66::pursue).
pub(crate) fn chase(name: &str, pos: Vec3, fwd: Vec3, speed: f32, goal: Vec3, dt: f32) -> sr_vehicle::sim::Controls {
    ST.with(|s| { let mut s = s.borrow_mut(); let d = s.drv.entry(name.to_string()).or_default(); drive_step(d, name, pos, fwd, speed, goal, CHASE_STOP, CHASE_CRUISE, None, dt) })
}

/// esc67 (veh65 frame, per live physics car): take over script paths (vehicle_pathfind_to) and drive them.
/// Returns Some(controls) when esc67 drives this car on its path this frame.
pub(crate) fn path_frame(name: &str, v: &mut crate::sr2_mission::Veh, pos: Vec3, fwd: Vec3, speed: f32, dt: f32) -> Option<sr_vehicle::sim::Controls> {
    if !on() { return None; }
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let s = &mut *s;
        if v.moving && !v.path.is_empty() && !s.paths.contains_key(name) {
            let cruise = if v.speed > 0.0 { v.speed } else { 14.0 };
            log::info!("esc67: {name} drives its script path ({} nodes, cruise {cruise:.1} m/s) as a physics car", v.path.len());
            s.paths.insert(name.to_string(), PathDrv { cruise });
            s.drv.insert(name.to_string(), Drv::default());
            v.speed = 0.0; // sr2_mission stops moving it node to node (path + moving kept for vehicle_pathfind_check_done)
        }
        let cruise = s.paths.get(name)?.cruise;
        if !v.moving || v.path.is_empty() {
            s.paths.remove(name); s.drv.remove(name);
            v.speed = cruise; v.moving = false; v.path.clear();
            return None;
        }
        // pass nodes within 4.5 m (last node: within 3 m and slow) (GUESSED radii)
        let pe = |p: Vec3| g2e(p);
        while v.path.len() > 1 && flat(pe(v.path[0]) - pos).length() < 4.5 { v.path.remove(0); }
        // esc69: a node passed wide (> 4.5 m) still counts once the car is beyond it along the next segment (7962: v003 circled
        // its path end because node 0 was never within 4.5 m)
        while v.path.len() > 1 {
            let (a, b) = (pe(v.path[0]), pe(v.path[1]));
            let seg = flat(b - a);
            let l2 = seg.length_squared();
            if l2 < 0.01 { v.path.remove(0); continue; }
            let r = flat(pos - a);
            let t = r.dot(seg) / l2;
            if t > 0.0 && (r - seg * t).length() < 12.0 { v.path.remove(0); log::info!("esc69: {name} passed a path node wide (t {t:.2})"); } else { break; }
        }
        let last = pe(*v.path.last().unwrap());
        let d = s.drv.entry(name.to_string()).or_default();
        if v.path.len() == 1 && flat(last - pos).length() < 3.5 && speed.abs() < 2.0 || d.gave_up {
            log::info!("esc67: {name} reached the end of its script path{}", if d.gave_up { " (gave up stuck)" } else { "" });
            v.path.clear(); v.moving = false; v.speed = cruise;
            s.paths.remove(name); s.drv.remove(name);
            return Some(sr_vehicle::sim::Controls { brake: 1.0, handbrake: true, ..Default::default() });
        }
        // esc69: densify the script path (a point every 2 m) so the lookahead aims ON the path line (pure pursuit): with only the
        // sparse cts nodes the car cut diagonally at the next node and hit the courtyard gate post 1.5 m off path005 (8202)
        let sparse: Vec<Vec3> = v.path.iter().map(|p| pe(*p)).collect();
        let mut nodes: Vec<Vec3> = vec![sparse[0]];
        for w in sparse.windows(2) { let k = ((w[1] - w[0]).length() / 2.0).ceil().max(1.0) as usize; for i in 1..=k { nodes.push(w[0].lerp(w[1], i as f32 / k as f32)); } }
        Some(drive_step(d, name, pos, fwd, speed, last, 1.5, cruise, Some(&nodes), dt))
    })
}

/// esc67 (veh65): pose of a live physics car (engine body pos, rotation, roof height above the body origin, half width).
pub(crate) fn pose(name: &str, pos: Vec3, rot: Quat, roof: f32, half_w: f32) {
    if !on() { return; }
    ST.with(|s| { s.borrow_mut().poses.insert(name.to_string(), (pos, rot, roof, half_w)); });
}

/// ride75 LBAR75: smaller / dimmer police light bar glow cards + light cast (=0 old).
pub(crate) fn lbar75() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LBAR75").map_or(true, |v| v.trim() != "0"))
}

/// esc69 (veh65 spawn): the car's retail siren_* points (car_pc 'siren_RED/BLUE/WHITE_Light_Flasher_*'; Ultor variant skipped,
/// first point of each name kept) -> the light bar flashes at the real lamp positions instead of 2 GUESSED roof cards.
pub(crate) fn set_lights(name: &str, car: &sr_vehicle::Car) {
    seat73_set(name, car); // ride73 SEAT73
    if !on() { return; }
    let mut seen = HashSet::new();
    let pts: Vec<(Vec3, u8)> = car.locators.iter().filter_map(|l| {
        let n = l.name.to_ascii_lowercase();
        if !n.starts_with("siren_") || n.contains("ultor") || !seen.insert(n.clone()) { return None; }
        let c = if n.contains("red") { 0 } else if n.contains("blue") { 1 } else if n.contains("white") { 2 } else { return None };
        Some((Vec3::from(l.position), c | lamp_idx76(&n) << 2)) // ride76: lamp index in bits 2.. (FLASH76)
    }).collect();
    if pts.is_empty() { return; }
    log::info!("esc69: {name} light bar = {} retail siren points", pts.len());
    ST.with(|s| { s.borrow_mut().lightpts.insert(name.to_string(), pts); });
}

/// esc69: live physics mission cars within `r` m (flat) of `p` (engine): (vehicle, body pos, forward speed m/s).
/// For door61 (story69): a scripted car that drives into a gate opens it (retail tss01 courtyard showdown, v009 path005).
pub(crate) fn cars_near69(p: Vec3, r: f32) -> Vec<(String, Vec3, f32)> {
    if !on() { return Vec::new(); }
    ST.with(|s| { let s = s.borrow(); s.poses.iter().filter(|(_, x)| flat(x.0 - p).length() < r).map(|(n, x)| (n.clone(), x.0, s.drv.get(n).map_or(0.0, |d| d.speed))).collect() })
}

/// esc67: light bar cards (engine space) for sr2_marker66's particle list.
pub(crate) fn cards() -> Vec<sr_render::ParticleCard> { if !on() { return Vec::new(); } ST.with(|s| { let s = s.borrow(); let mut c = s.cards.clone(); for (i, vn, lp) in &s.loc81 { if let (Some(x), Some(m)) = (c.get_mut(*i), crate::sr2_look81::pose81(vn)) { x.pos = m.transform_point3(*lp); } } c }) } // look81

/// ride76 LBAR76: the lit red / blue light-bar lamps of this frame (engine pos, 0 red / 1 blue) - carfx73 casts its ground
/// light from these (it used to re-detect lit lamps from the card colour >= 3.0, which LBAR75's dimmer cards (x0.6) never
/// reached -> job 9144: NO cast at all with LBAR75 on). STILWATER_LBAR76=0 = old card scan.
pub(crate) fn casts76() -> Vec<(Vec3, u8)> { if !on() { return Vec::new(); } ST.with(|s| { let s = s.borrow(); let mut c = s.casts76.clone(); for (i, vn, lp) in &s.cast81 { if let (Some(x), Some(m)) = (c.get_mut(*i), crate::sr2_look81::pose81(vn)) { x.0 = m.transform_point3(*lp); } } c }) } // look81
pub(crate) fn lbar76() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LBAR76").map_or(true, |v| v.trim() != "0"))
}
/// ride76 FLASH76: light-bar flash pattern. Retail car_pc lamps = siren_RED_Light_Flasher_L1..L3 (left), siren_BLUE_..._R1..R3
/// (right), siren_WHITE_..._WL / WR (+ grill GR red / GL blue); their lightcover materials are named after the lights
/// (Light_Flasher_*), the timing itself is in the exe (not decoded) -> GUESSED: 0.8 s cycle, red side double pulse, blue side
/// double pulse half a cycle later, white takedown lamps single blips in the gaps (L then R). STILWATER_FLASH76=0 = old
/// 2.5 Hz red/blue alternation + 5 Hz white strobe.
pub(crate) fn flash76() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLASH76").map_or(true, |v| v.trim() != "0"))
}
/// ride76: lamp index from a retail siren point name: trailing digit (L1..L3, R1..R3), WL 1, WR 2, GL / GR (grill) 4.
fn lamp_idx76(n: &str) -> u8 {
    let n = n.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    if let Some(d) = n.chars().last().and_then(|c| c.to_digit(10)) { return d.min(15) as u8; }
    if n.ends_with("wl") { 1 } else if n.ends_with("wr") { 2 } else if n.ends_with("gl") || n.ends_with("gr") { 4 } else { 0 }
}
/// ride76 FLASH76: is lamp (colour c, index i) lit at time t (GUESSED pattern, see flash76).
fn lit76(c: u8, i: u8, t: f32) -> bool {
    let ph = (t / 0.8).fract();
    let win = |a: f32, b: f32| ph >= a && ph < b;
    match c {
        0 => win(0.0, 0.1) || win(0.15, 0.25),
        1 => win(0.5, 0.6) || win(0.65, 0.75),
        _ => if i % 2 == 1 { win(0.3, 0.38) } else { win(0.8, 0.88) },
    }
}

// ------------------------------------------------------------------------------------------------
// notoriety (police)

/// retail notoriety_levels.xtbl: (points to reach the level, first decay delay s, decay pts/s), levels 0..5.
const LEVELS: [(f32, f32, f32); 6] = [(0.0, 15.0, 1.0), (75.0, 8.0, 3.0), (300.0, 8.0, 5.0), (700.0, 8.0, 5.0), (1200.0, 8.0, 5.0), (2500.0, 0.0, 0.0)];
/// retail notoriety.xtbl police rows: (event, points, min level, max level).
const EVENTS: [(&str, f32, i32, i32); 5] = [("police assault", 90.0, 1, 1), ("police kill", 75.0, 1, 5), ("police shooting", 50.0, 1, 2), ("civilian assault", 10.0, 1, 0), ("civilian kill", 55.0, 1, 3)];

struct Noto { pts: f32, min: i32, max: i32, since: f32, no_spawn: bool }
impl Default for Noto { fn default() -> Self { Self { pts: 0.0, min: 0, max: 5, since: 0.0, no_spawn: false } } }
impl Noto {
    fn level(&self) -> usize { (0..6).rev().find(|&l| self.pts >= LEVELS[l].0).unwrap_or(0) }
    /// level + meter fraction (hud.lua: floor = stars, fraction = meter arc)
    fn level_f(&self) -> f32 {
        let l = self.level();
        if l >= 5 { return 5.0; }
        l as f32 + ((self.pts - LEVELS[l].0) / (LEVELS[l + 1].0 - LEVELS[l].0)).clamp(0.0, 0.999)
    }
    /// script clamp: at least min level, at most max level (meter can fill inside it; max 0 = none). GUESSED shape.
    fn clamp(&mut self) {
        let lo = LEVELS[self.min.clamp(0, 5) as usize].0;
        let m = self.max.clamp(0, 5) as usize;
        let hi = if m == 0 { 0.0 } else if m >= 5 { LEVELS[5].0 } else { LEVELS[m + 1].0 - 0.5 };
        self.pts = self.pts.clamp(lo.min(hi), hi.max(lo));
    }
    fn add(&mut self, ev: &str) {
        if crate::app::trainer184::never_wanted2() { return; } // trainer184
        let Some(&(_, p, mn, mx)) = EVENTS.iter().find(|e| e.0 == ev) else { return };
        let before = self.level_f();
        let cap = if mx >= mn && mx < 5 { LEVELS[(mx + 1) as usize].0 - 0.5 } else { f32::INFINITY };
        if self.pts < cap { self.pts = (self.pts + p).min(cap); }
        self.pts = self.pts.max(LEVELS[mn.clamp(0, 5) as usize].0);
        self.clamp();
        self.since = 0.0;
        log::info!("esc67 noto: police event '{ev}' +{p} -> {:.0} pts level {:.2} (was {before:.2}, script min {} max {})", self.pts, self.level_f(), self.min, self.max);
    }
    fn tick(&mut self, dt: f32) {
        self.since += dt;
        let (_, first, rate) = LEVELS[self.level()];
        if self.since > first && rate > 0.0 && self.pts > 0.0 { self.pts = (self.pts - rate * dt).max(0.0); }
        self.clamp();
        if crate::app::trainer184::never_wanted2() { self.pts = 0.0; } // trainer184: also over a script minimum
    }
}

/// state89: police notoriety + the mission's script clamps (notoriety_set_min/max, force_no_spawn), sirens and chase drivers
/// back to a fresh game. Before: the thread-local survived a save load / quit to menu -> loading during the tss01 docks stage
/// (notoriety_set_min police 1) kept 1 star forever in free roam. Retail: a loaded save starts with no notoriety (GUESSED,
/// the retail save path lives in the exe). Called by sr2_state89 (teardown88 / new game).
pub(crate) fn reset89(why: &str) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let before = (s.noto.level_f(), s.noto.min, s.noto.max, s.noto.no_spawn);
        for (_, h) in s.siren_h.drain() { crate::sr2_sfx61::stop61(h); }
        s.noto = Noto::default();
        s.events.clear(); s.ev_last.clear();
        s.drv.clear(); s.paths.clear(); s.sirens.clear(); s.poses.clear();
        s.cards.clear(); s.casts76.clear(); s.loc81.clear(); s.cast81.clear();
        s.io_ptr = 0;
        log::info!("state89: police notoriety reset ({why}): was level {:.2} (script min {} max {} no_spawn {}) -> 0", before.0, before.1, before.2, before.3);
    });
}

// wanted93: retail <mission>_cleanup notoriety part. tss01_cleanup (tss01.lua:1116-1118): notoriety_force_no_spawn("police", false) +
// notoriety_reset("police"); our SR2 mission host never runs <mission>_cleanup, so the docks-stage notoriety_set_min("police", 1) stayed
// forever (user s93: 1 star after the jailbreak, never decays). STILWATER_WANTED93=0 = old.
pub(crate) fn on93() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WANTED93").map_or(true, |v| v.trim() != "0"))
}

fn clean93(why: &str) {
    ST.with(|s| {
        let mut s = s.borrow_mut();
        let before = (s.noto.level_f(), s.noto.min, s.noto.max, s.noto.no_spawn);
        s.noto = Noto::default();
        s.events.clear(); s.ev_last.clear();
        log::info!("wanted93: police notoriety cleared ({why}): was level {:.2} (script min {} max {} no_spawn {}) -> 0, clamps 0..5, spawning on", before.0, before.1, before.2, before.3);
    });
}

/// wanted93 (Sr2Mission::start_at, before the script runs): a new mission / retry starts from clean notoriety (retail: the previous
/// run's <mission>_cleanup reset it; GUESSED for missions whose cleanup does not call notoriety_reset).
pub(crate) fn mission_start93(name: &str, restart: bool) {
    if !on() || !on93() { return; }
    clean93(&format!("mission {name} {}", if restart { "retry" } else { "start" }));
}

/// wanted93 (sr2_map frame, next to audio69): `m` = (mission name, ended) or None in free roam. Success or the mission dropped to
/// free roam (exit / abandon) = retail cleanup -> notoriety_reset. After that the normal notoriety_levels.xtbl decay runs (tick).
pub(crate) fn mission_end93(m: Option<(String, Option<bool>)>) {
    if !on() || !on93() { return; }
    thread_local! { static LAST93: RefCell<Option<(String, Option<bool>)>> = const { RefCell::new(None) }; }
    LAST93.with(|l| {
        let mut l = l.borrow_mut();
        match (&*l, &m) {
            (Some((n, e)), Some((n2, Some(true)))) if n == n2 && *e != Some(true) => clean93(&format!("mission {n} complete = retail {n}_cleanup")),
            (Some((n, e)), None) if *e != Some(true) => clean93(&format!("mission {n} left without success = retail {n}_cleanup")),
            _ => {}
        }
        *l = m;
    });
}

/// state90 QA: police notoriety at level `l` (bottom of the level, script clamps untouched).
/// trainer184: points to zero now (a mission minimum comes back on the next tick unless "never wanted" is on).
pub(crate) fn clear184() { ST.with(|s| { let mut s = s.borrow_mut(); s.noto.pts = 0.0; s.noto.since = 0.0; }); }
pub(crate) fn qa_level90(l: usize) { ST.with(|s| { let mut s = s.borrow_mut(); s.noto.pts = LEVELS[l.min(5)].0 + 1.0; s.noto.since = 0.0; }); } // state90

/// esc67: police notoriety for the HUD meter (stars + fraction), None = esc67 off.
pub(crate) fn hud_police() -> Option<f32> { if !on() { return None; } Some(ST.with(|s| s.borrow().noto.level_f())) }

/// esc67 (sr2_mission combat event loop): a combat hit / death to classify into a notoriety event.
pub(crate) fn combat_event(e: &crate::sr2_combat::Event) {
    if !on() { return; }
    let (n, killed, by) = match e {
        crate::sr2_combat::Event::Died { name, killer } => (name.clone(), true, killer.clone()),
        crate::sr2_combat::Event::Damaged { name, by, .. } => (name.clone(), false, by.clone()),
    };
    ST.with(|s| s.borrow_mut().events.push((n.to_ascii_lowercase(), killed, by)));
}

pub(crate) fn is_cop(preset: &str) -> bool { let p = preset.to_ascii_lowercase(); p.contains("cop") || (p.contains("prison") && !p.contains("prisoner")) || p.contains("swat") || p.contains("fbi") || p.contains("guard") || p.contains("police") }

// ------------------------------------------------------------------------------------------------
// natives

pub(crate) fn natives67(h: &ScriptHost, _io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    let team_ok = |a: &MultiValue| arg_str(a, 0).is_some_and(|t| t.eq_ignore_ascii_case("police"));
    h.register("notoriety_set_max", move |_, a| { if team_ok(&a) { let l = arg_num(&a, 1).unwrap_or(5.0) as i32; ST.with(|s| { let mut s = s.borrow_mut(); s.noto.max = l; s.noto.clamp(); log::info!("esc67 noto lua: set_max police {l} -> level {:.2}", s.noto.level_f()); }); } Ok(MultiValue::new()) })?;
    h.register("notoriety_set_min", move |_, a| { if team_ok(&a) { let l = arg_num(&a, 1).unwrap_or(0.0) as i32; ST.with(|s| { let mut s = s.borrow_mut(); s.noto.min = l; s.noto.clamp(); log::info!("esc67 noto lua: set_min police {l} -> level {:.2}", s.noto.level_f()); }); } Ok(MultiValue::new()) })?;
    h.register("notoriety_reset", move |_, a| { if team_ok(&a) { ST.with(|s| { let mut s = s.borrow_mut(); let ns = s.noto.no_spawn; s.noto = Noto { no_spawn: ns, ..Default::default() }; }); log::info!("esc67 noto lua: reset police"); } Ok(MultiValue::new()) })?;
    h.register("notoriety_set", move |_, a| { if team_ok(&a) { let l = arg_num(&a, 1).unwrap_or(0.0).clamp(0.0, 5.0) as usize; ST.with(|s| { let mut s = s.borrow_mut(); s.noto.pts = LEVELS[l].0; s.noto.since = 0.0; s.noto.clamp(); }); } Ok(MultiValue::new()) })?;
    h.register("notoriety_get", move |_, a| { let l = if team_ok(&a) { ST.with(|s| s.borrow().noto.level()) } else { 0 }; Ok(MultiValue::from_iter([Value::Integer(l as i64)])) })?;
    h.register("notoriety_force_no_spawn", move |_, a| { if team_ok(&a) { let b = arg_bool(&a, 1).unwrap_or(true); ST.with(|s| s.borrow_mut().noto.no_spawn = b); log::info!("esc67 noto lua: force_no_spawn police {b} (no dynamic police spawning while set, retail)"); } Ok(MultiValue::new()) })?;
    h.register("vehicle_set_sirens", move |_, a| { if let Some(v) = arg_str(&a, 0) { let b = arg_bool(&a, 1).unwrap_or(true); ST.with(|s| { s.borrow_mut().sirens.insert(v.to_ascii_lowercase(), (b, b)); }); log::info!("esc67 lua: vehicle_set_sirens {v} {b}"); } Ok(MultiValue::new()) })?;
    h.register("vehicle_set_sirenlights", move |_, a| { if let Some(v) = arg_str(&a, 0) { let b = arg_bool(&a, 1).unwrap_or(true); ST.with(|s| { let mut s = s.borrow_mut(); let e = s.sirens.entry(v.to_ascii_lowercase()).or_insert((false, false)); e.1 = b; }); log::info!("esc67 lua: vehicle_set_sirenlights {v} {b}"); } Ok(MultiValue::new()) })?;
    log::info!("esc67: natives registered (notoriety set_min/max/reset/set/get/force_no_spawn, vehicle_set_sirens/_sirenlights)");
    Ok(())
}

// ------------------------------------------------------------------------------------------------
// per frame

/// esc67 (from veh65 frame, after the cars stepped): notoriety events + decay, sirens + light bars.
pub(crate) fn tick(io: Option<&Rc<RefCell<Io>>>, dt: f32) {
    if !on() { return; }
    ST.with(|st| {
        let mut st = st.borrow_mut();
        let st = &mut *st;
        st.t += dt;
        if let Some(io) = io {
            let ptr = Rc::as_ptr(io) as usize;
            if ptr != st.io_ptr {
                st.io_ptr = ptr;
                st.drv.clear(); st.paths.clear(); st.sirens.clear(); st.poses.clear();
                for (_, h) in st.siren_h.drain() { crate::sr2_sfx61::stop61(h); }
            }
            let s = io.borrow();
            // notoriety events (victim class from its cts preset), retail Delay 500 ms per event
            for (n, killed, by) in std::mem::take(&mut st.events) {
                if !by.as_deref().is_some_and(|b| b.eq_ignore_ascii_case(crate::sr2_combat::PLAYER)) { continue; }
                let Some(preset) = s.chars.get(&n).map(|c| c.0.clone()) else { continue };
                let ev: &'static str = match (is_cop(&preset), killed) { (true, true) => "police kill", (true, false) => "police assault", (false, true) => "civilian kill", (false, false) => "civilian assault" };
                if st.ev_last.get(ev).is_some_and(|t| st.t - *t < 0.5) { continue; }
                st.ev_last.insert(ev, st.t);
                st.noto.add(ev);
            }
            if let Some((_, rx)) = st.kind_ch.as_ref() { while let Ok((k, pts)) = rx.try_recv() { log::info!("esc69: {k} light bar = {} retail siren points (flow62 vehicle)", pts.len()); st.kindpts.insert(k, Some(pts)); } }
            // sirens: audio loop follows the car while 'sirens' is on; light bar while sirens or sirenlights
            st.cards.clear();
            st.casts76.clear(); // ride76
            st.loc81.clear(); st.cast81.clear(); // look81
            let phase = (st.t * 2.5) as i64 % 2 == 0; // GUESSED 2.5 Hz (police35)
            let mut alive = HashSet::new();
            for (vn, (audio, lights)) in st.sirens.iter() {
                let Some(v) = s.vehicles.get(vn) else { continue };
                if !v.shown || v.destroyed { continue; }
                // esc69: boats / helis (flow62 draws, no physics pose): siren + light bar at the script pose (xform62)
                let phys = crate::sr2_missionveh65::owns(&v.kind);
                let pose = if phys { st.poses.get(vn).copied() } else { Some((g2e(v.pos), Quat::from_rotation_y(-v.yaw), 1.5, 1.0)) };
                let Some((p, q, roof, hw)) = pose else { continue };
                let kind = v.kind.to_ascii_lowercase();
                if !phys && *lights && !st.kindpts.contains_key(&kind) {
                    st.kindpts.insert(kind.clone(), None);
                    let tx = st.kind_ch.get_or_insert_with(std::sync::mpsc::channel).0.clone();
                    std::thread::spawn(move || {
                        let pts: Vec<(Vec3, u8)> = sr_formats::sr2_vehicle::load_sr2_vehicle(&kind).map(|x| {
                            let mut seen = HashSet::new();
                            x.points.iter().filter_map(|pt| {
                                let n = pt.name.to_ascii_lowercase();
                                if !n.starts_with("siren_") || n.contains("ultor") || !seen.insert(n.clone()) { return None; }
                                let c = if n.contains("red") { 0 } else if n.contains("blue") { 1 } else if n.contains("white") { 2 } else { return None };
                                Some((Vec3::new(-pt.pos[0], pt.pos[1], pt.pos[2]), c | lamp_idx76(&n) << 2)) // ride76
                            }).collect()
                        }).unwrap_or_default();
                        let _ = tx.send((kind, pts));
                    });
                }
                let kpts = if phys { st.lightpts.get(vn) } else { st.kindpts.get(&v.kind.to_ascii_lowercase()).and_then(|x| x.as_ref()).filter(|x| !x.is_empty()) };
                if *audio {
                    alive.insert(vn.clone());
                    let top = p + q * Vec3::new(0.0, roof, 0.0);
                    let game = Vec3::new(-top.x, top.y, top.z);
                    match st.siren_h.get(vn) {
                        Some(&h) if crate::sr2_sfx61::is_playing61(h) => crate::sr2_sfx61::move61(h, game),
                        _ => if let Some((h, _)) = crate::sr2_sfx61::cue61("POLICE_SIREN_LOOP", Some(game)) { log::info!("esc67: siren on {vn} (#{h})"); st.siren_h.insert(vn.clone(), h); },
                    }
                }
                if *lights && let Some(pts) = kpts {
                    // esc69: retail lamp points; red / blue alternate at 2.5 Hz (GUESSED), white strobes at 5 Hz (GUESSED)
                    let fast = (st.t * 5.0) as i64 % 2 == 0;
                    for &(lp, c) in pts {
                        let (c, li) = (c & 3, c >> 2); // ride76: lamp index bits
                        let (col, lit, size) = match c { 0 => ([4.0, 0.25, 0.15, 1.0], phase, 0.42), 1 => ([0.2, 0.45, 4.0, 1.0], !phase, 0.42), _ => ([3.0, 3.0, 3.0, 1.0], fast, 0.28) };
                        // ride75 LBAR75: the lamp glow cards were ~1 m white blobs over the roof (job 9143 c_27) - retail shows small lamp
                        // flares on the bar. GUESSED smaller / dimmer cards (size x0.5, colour x0.6). STILWATER_LBAR75=0 old.
                        let (col, size) = if lbar75() { ([col[0] * 0.6, col[1] * 0.6, col[2] * 0.6, 1.0], size * 0.5) } else { (col, size) };
                        let lit = if flash76() { lit76(c, li, st.t) } else { lit }; // ride76 FLASH76
                        let colour = if lit { col } else { [col[0] * 0.12, col[1] * 0.12, col[2] * 0.12, 1.0] };
                        let m81 = if !phys { crate::sr2_look81::pose81(vn) } else { None }; // look81: lamps on the drawn hull xform
                        let wp = |l: Vec3| m81.map_or(p + q * l, |m| m.transform_point3(l));
                        if m81.is_some() { let (i, j) = (st.cards.len(), st.casts76.len()); st.loc81.push((i, vn.clone(), lp + Vec3::Y * 0.04)); if lit && c < 2 { st.cast81.push((j, vn.clone(), lp)); } }
                        st.cards.push(sr_render::ParticleCard { pos: wp(lp + Vec3::Y * 0.04), size, colour, additive: true, soft: true, ..Default::default() });
                        if lit && c < 2 { st.casts76.push((wp(lp), c)); } // ride76 LBAR76
                    }
                } else if *lights && phys {
                    let x = (hw * 0.4).clamp(0.25, 0.5);
                    let (l, r) = (p + q * Vec3::new(-x, roof + 0.05, 0.0), p + q * Vec3::new(x, roof + 0.05, 0.0));
                    let (red, blue) = ([4.0, 0.25, 0.15, 1.0], [0.2, 0.45, 4.0, 1.0]);
                    let dim = |c: [f32; 4]| [c[0] * 0.15, c[1] * 0.15, c[2] * 0.15, 1.0];
                    let card = |pos: Vec3, colour: [f32; 4]| sr_render::ParticleCard { pos, size: 0.45, colour, additive: true, soft: true, ..Default::default() };
                    st.cards.push(card(l, if phase { red } else { dim(red) }));
                    st.cards.push(card(r, if phase { dim(blue) } else { blue }));
                    st.casts76.push(if phase { (l, 0) } else { (r, 1) }); // ride76 LBAR76
                }
            }
            let dead: Vec<String> = st.siren_h.keys().filter(|k| !alive.contains(*k)).cloned().collect();
            for k in dead { if let Some(h) = st.siren_h.remove(&k) { crate::sr2_sfx61::stop61(h); log::info!("esc67: siren off {k}"); } }
        } else {
            st.cards.clear();
            st.casts76.clear(); // ride76
            st.loc81.clear(); st.cast81.clear(); // look81
            for (_, h) in st.siren_h.drain() { crate::sr2_sfx61::stop61(h); }
            if on93() { st.events.clear(); } // wanted93: no mission = no cts victims to classify; don't carry them into the next mission
        }
        st.noto.tick(dt);
    });
}

// ride73 SEAT73: user s72 'cops are INVISIBLE inside the car until they get out'. SEAT70 put the seated crew at the flow62
// 'driver' / 'passenger_i' point added to the cts vehicle pos (= nav GROUND level, v.pos = body - lift), but car_pc points are
// relative to the car mesh origin, which sits ~0.83 m above the wheel bottoms (sr2cars42 'ground -0.83'): the pelvis ended
// 0.23 m below the ground, the whole cop inside the underbody. SEAT73 = seat point of the LIVE physics body (veh65 sim pose,
// same frame as the light-bar points, VERIFIED lamps on the roof) -> the seated clip puts the pelvis on the real seat.
// STILWATER_SEAT73=0 = old.
pub(crate) fn seat73_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEAT73").map_or(true, /* coord74 ON */ |v| v.trim() != "0")) // ride73: default OFF until a visual user-path check (=1 on)
}
thread_local! { static SEAT73: RefCell<HashMap<String, (Vec<Vec3>, f32)>> = RefCell::new(HashMap::new()); } // seats, wheel ground y (car space)
fn seat73_set(name: &str, car: &sr_vehicle::Car) {
    if !seat73_on() { return; }
    let d = car.locator("driver").map(|l| Vec3::from(l.position));
    let seats: Vec<Vec3> = (0..4).filter_map(|i| {
        let n = if i == 0 { "driver".to_string() } else { format!("passenger_{i}") };
        car.locator(&n).map(|l| Vec3::from(l.position)).or_else(|| d.map(|d| Vec3::new(if i % 2 == 0 { d.x } else { -d.x }, d.y, d.z - 0.9 * (i / 2) as f32)))
    }).collect();
    let ground = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
    log::info!("seat73: {name} seats (car space) {seats:?}, wheel ground {ground:.2}");
    let ground = if ground == f32::MAX { car.bbox_min.y } else { ground };
    SEAT73.with(|s| { s.borrow_mut().insert(name.to_ascii_lowercase(), (seats, ground)); });
}
/// ride73 SEAT73: engine seat point + car rotation of seat `k` in the live physics car `veh` (None = not a veh65 car / no pose yet).
pub(crate) fn seat73(veh: &str, k: usize) -> Option<(Vec3, Quat)> {
    if !seat73_on() || !on() { return None; }
    let v = veh.to_ascii_lowercase();
    let local = SEAT73.with(|s| s.borrow().get(&v).and_then(|x| x.0.get(k.min(3)).copied()))?;
    let (pos, rot) = ST.with(|s| s.borrow().poses.get(&v).map(|x| (x.0, x.1)))?;
    Some((pos + rot * local, rot))
}
/// ride73 SEAT73: engine ground height under the live physics car `veh` (body origin + wheel bottoms), for EXIT71's landing.
pub(crate) fn ground73(veh: &str) -> Option<f32> {
    if !seat73_on() || !on() { return None; }
    let v = veh.to_ascii_lowercase();
    let g = SEAT73.with(|s| s.borrow().get(&v).map(|x| x.1))?;
    ST.with(|s| s.borrow().poses.get(&v).map(|x| (x.0 + x.1 * Vec3::new(0.0, g, 0.0)).y))
}
