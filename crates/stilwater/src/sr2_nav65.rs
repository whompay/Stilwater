// SPDX-License-Identifier: Apache-2.0
//! story65 NAV65: mission npc move_to around walls / through door openings.
//! New file, owner story65 (session 65).
//!
//! WHY (job tex16_7601, user path): after 'Kill the guards' the script orders Carlos move_to tss01_$obtain_key
//! (tss01_carlos_move -> move_to_safe); sr2_combat MoveTo walks a straight line and slides on walls, so Carlos stood
//! 0.6 m beside the FDoor05 opening forever (pos -1625.6 -1052.3, door gap x -1625.0..-1623.6) -> move_to_check_done
//! never true -> 'Follow Carlos up to the roof' stalled. Retail moves npcs on the SR2 navmesh (GUESSED equivalent):
//! when the straight line to the goal is blocked (or the npc makes no progress for 1 s) we plan a grid A* path on
//! the static collision (0.35 m cells, knee + chest rays, 0.3 m wall clearance, floor ray) and feed sr2_combat
//! MoveTo the path corners one by one. Same floor only (|dy| < 1.2 m per cell step via a floor ray).
//! STILWATER_NAV65=0 = old (straight line).

use glam::Vec3;
use std::cell::RefCell;
use std::collections::{BinaryHeap, HashMap};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NAV65").map_or(true, |v| v.trim() != "0"))
}

#[derive(Default)]
struct Nav {
    goal: Vec3,
    path: Vec<Vec3>,
    idx: usize,
    last: Vec3,
    still: f32,
    tries: u32,
    sent: Option<Vec3>,
}

thread_local! { static NAV: RefCell<HashMap<String, Nav>> = RefCell::new(HashMap::new()); }

const CELL: f32 = 0.35;
const KNEE: f32 = 0.5;
const CHEST: f32 = 1.3;
const CLEAR: f32 = 0.3;

fn ray(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) -> bool {
    let d = Vec3::new(b.x - a.x, 0.0, b.z - a.z);
    let l = d.length();
    if l < 1e-4 { return false; }
    rs(p, a + Vec3::Y * KNEE, d, l) || rs(p, a + Vec3::Y * CHEST, d, l)
}

/// npc71: closed, unlocked, usable door leaves (engine segments hinge -> free edge, base y, height) - npcs open them on
/// approach (sr2_door61 NPC_REACH), so the planner treats them as doorways (retail navmesh has door portals; GUESSED equivalent).
thread_local! { static DOORS71: RefCell<Vec<(Vec3, Vec3, f32)>> = const { RefCell::new(Vec::new()) }; }
pub(crate) fn on71() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_NAV71").map_or(true, |v| v.trim() != "0"))
}
/// npc71 (sr2_map after door61.frame): door leaf list for the planner.
pub(crate) fn doors71(d: &crate::sr2_door61::Doors61) {
    if !on71() { return; }
    let v: Vec<(Vec3, Vec3, f32)> = d.leaves.iter().filter(|l| !l.locked && !crate::sr2_door65::fixed(l.flags65) && l.target == 0.0)
        .map(|l| { let e = l.hinge + glam::Quat::from_rotation_y(l.angle) * l.along * l.width; (l.hinge, e, l.height) }).collect();
    if cache72_on() {
        // npc72: a door leaf opened / closed -> forget the cached cells + edges within 3 m of it
        let changed: Vec<Vec3> = DOORS71.with(|x| { let o = x.borrow(); o.iter().filter(|a| !v.contains(a)).chain(v.iter().filter(|a| !o.contains(a))).map(|a| a.0).collect() });
        if !changed.is_empty() { CACHE72.with(|c| { let mut c = c.borrow_mut(); let near = |wx: i32, wz: i32| { let q = Vec3::new((wx as f32 + 0.5) * CELL, 0., (wz as f32 + 0.5) * CELL); changed.iter().any(|h| Vec3::new(h.x - q.x, 0., h.z - q.z).length() < 3.0) }; c.0.retain(|k, _| !near(k.0, k.1)); c.1.retain(|k, _| !near(k.0, k.1)); }); }
    }
    DOORS71.with(|x| *x.borrow_mut() = v);
}
/// npc72: STILWATER_NAVC72 (default ON with NAV72, =0 = per-plan cell tests as npc71/coord72). Runtime A* plans re-tested the same
/// static cells (4 clearance rays x2 heights + floor ray) and cell edges (2 rays) on every plan for every npc (job 8560: 9000-cell plans
/// 22-234 ms; coord72 then cut plans at 3 ms = partial paths into dead ends). Now cell + edge answers are cached on a world-aligned
/// 0.35 m grid (static collision does not move; entries near a door leaf that opened / closed are dropped, cache capped at 400k).
pub(crate) fn cache72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| nav72_on() && std::env::var("STILWATER_NAVC72").map_or(true, |v| v.trim() != "0"))
}
type Cache72 = (HashMap<(i32, i32, i32), Option<f32>>, HashMap<(i32, i32, i32, u8), bool>);
thread_local! { static CACHE72: RefCell<Cache72> = RefCell::new((HashMap::new(), HashMap::new())); }
fn yb72(y: f32) -> i32 { (y / 0.75).round() as i32 }
/// npc71: is `h` (a ray hit) on a passable door leaf?
fn on_door71(h: Vec3) -> bool {
    DOORS71.with(|x| x.borrow().iter().any(|(a, b, ht)| {
        if h.y < a.y.min(b.y) - 0.3 || h.y > a.y.max(b.y) + ht + 0.3 { return false; }
        let ab = Vec3::new(b.x - a.x, 0., b.z - a.z);
        let t = (Vec3::new(h.x - a.x, 0., h.z - a.z).dot(ab) / ab.length_squared().max(1e-4)).clamp(0., 1.);
        Vec3::new(h.x - (a.x + ab.x * t), 0., h.z - (a.z + ab.z * t)).length() < 0.2
    }))
}
/// npc71: static ray that passes through passable door leaves (true = blocked).
fn rs(p: &sr_physics::PhysicsWorld, o: Vec3, d: Vec3, l: f32) -> bool {
    let d = d.normalize_or_zero();
    let mut o = o;
    let mut l = l;
    let walls125 = FLAG125.with(|f| f.get());
    for _ in 0..3 {
        let Some(h) = p.raycast_static(o, d, l) else { return false };
        // follow125: SR1 follower plans count walls only (|normal y| < 0.6 like actors::wall_step115): the church stair ramps (normal y
        // +-0.6, hit at chest height) blocked every cell at the stair foot = a closed pocket round Troy (job 12804 nav125 dbg)
        if walls125 && h.normal.y.abs() >= 0.6 { let adv = h.distance + 0.05; if adv >= l { return false; } o += d * adv; l -= adv; continue; }
        if !on71() || !on_door71(h.point) { return true; }
        let adv = h.distance + 0.12;
        if adv >= l { return false; }
        o += d * adv;
        l -= adv;
    }
    true
}

/// clear walk from a to b with the npc's width (centre + both sides)
fn walk_clear(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) -> bool {
    let d = Vec3::new(b.x - a.x, 0.0, b.z - a.z).normalize_or_zero();
    let side = Vec3::new(-d.z, 0.0, d.x) * (CLEAR - 0.05);
    !ray(p, a, b + d * 0.2) && !ray(p, a + side, b + side) && !ray(p, a - side, b - side)
}

/// floor height under a cell (None = no floor within 1.2 m)
fn floor(p: &sr_physics::PhysicsWorld, c: Vec3, y: f32) -> Option<f32> {
    p.raycast_static(Vec3::new(c.x, y + 1.0, c.z), Vec3::NEG_Y, 2.2).map(|h| h.point.y)
}

/// grid A* from `a` to `b` on the static collision (engine coords). Returns corners (excluding `a`).
pub(crate) fn find_path(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) -> Option<Vec<Vec3>> { find_path_n(p, a, b, 30000, 12.0) }

/// npc71: A* with an expansion budget and search margin (runtime steering uses a smaller budget).
pub(crate) fn find_path_n(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3, max_seen: usize, margin: f32) -> Option<Vec<Vec3>> {
    let lo = a.min(b) - Vec3::splat(margin);
    let c72 = cache72_on();
    let lo = if c72 { Vec3::new((lo.x / CELL).floor() * CELL, lo.y, (lo.z / CELL).floor() * CELL) } else { lo }; // npc72: world-aligned cells (cache keys)
    let (ox, oz) = ((lo.x / CELL).round() as i32, (lo.z / CELL).round() as i32);
    let f125 = FLAG125.with(|f| f.get()); // follow125: own cell cache (walls-only rays)
    let mut cache = if c72 { if f125 { CACHE125.with(|c| std::mem::take(&mut *c.borrow_mut())) } else { CACHE72.with(|c| std::mem::take(&mut *c.borrow_mut())) } } else { Default::default() };
    if cache.0.len() > 400_000 || cache.1.len() > 400_000 { cache.0.clear(); cache.1.clear(); }
    let r = find_path_c72(p, a, b, max_seen, lo, margin, ox, oz, c72, &mut cache);
    if c72 { if f125 { CACHE125.with(|c| *c.borrow_mut() = cache); } else { CACHE72.with(|c| *c.borrow_mut() = cache); } }
    r
}
#[allow(clippy::too_many_arguments)]
fn find_path_c72(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3, max_seen: usize, lo: Vec3, margin: f32, ox: i32, oz: i32, c72: bool, cache: &mut Cache72) -> Option<Vec<Vec3>> {
    let deadline72 = DEADLINE72.with(|d| d.get()); // coord72: runtime plans stop at a time budget (job 8560: 22-234 ms plans on the main thread)
    let hi = a.max(b) + Vec3::splat(margin);
    let nx = (((hi.x - lo.x) / CELL) as i32).min(220);
    let nz = (((hi.z - lo.z) / CELL) as i32).min(220);
    let cell = |x: i32, z: i32| Vec3::new(lo.x + (x as f32 + 0.5) * CELL, 0.0, lo.z + (z as f32 + 0.5) * CELL);
    let to_c = |v: Vec3| (((v.x - lo.x) / CELL) as i32, ((v.z - lo.z) / CELL) as i32);
    let (s, g) = (to_c(a), to_c(b));
    let mut ok: HashMap<(i32, i32), Option<f32>> = HashMap::new(); // cell -> floor y (None = blocked)
    let (cells72, edges72) = (&mut cache.0, &mut cache.1);
    let mut free = |x: i32, z: i32, y: f32| -> Option<f32> {
        *ok.entry((x, z)).or_insert_with(|| {
            let c = cell(x, z);
            // wall clearance (relaxed to 0.15 m next to the start / goal: npcs often stand close to a wall or door frame)
            let r = if Vec3::new(c.x - a.x, 0.0, c.z - a.z).length() < 1.0 || Vec3::new(c.x - b.x, 0.0, c.z - b.z).length() < 1.0 { 0.15 } else { CLEAR };
            let key = (x + ox, z + oz, yb72(y));
            if c72 && r == CLEAR && let Some(v) = cells72.get(&key) { return v.filter(|fy| (fy - y).abs() <= 1.2); } // npc72 cache
            let test = || -> Option<f32> {
                let fy = floor(p, c, y)?;
                let c = Vec3::new(c.x, fy, c.z);
                for d in [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z] { if rs(p, c + Vec3::Y * KNEE, d, r) || rs(p, c + Vec3::Y * CHEST, d, r) { return None; } }
                Some(fy)
            };
            let v = test();
            if c72 && r == CLEAR { cells72.insert(key, v); }
            v.filter(|fy| (fy - y).abs() <= 1.2)
        })
    };
    #[derive(PartialEq)]
    struct N(f32, (i32, i32));
    impl Eq for N {}
    impl PartialOrd for N { fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> { Some(self.cmp(o)) } }
    impl Ord for N { fn cmp(&self, o: &Self) -> std::cmp::Ordering { o.0.total_cmp(&self.0) } }
    let h = |c: (i32, i32)| (((c.0 - g.0) as f32).hypot((c.1 - g.1) as f32)) * CELL;
    let mut open = BinaryHeap::new();
    let mut cost: HashMap<(i32, i32), f32> = HashMap::new();
    let mut from: HashMap<(i32, i32), (i32, i32)> = HashMap::new();
    let mut ys: HashMap<(i32, i32), f32> = HashMap::new();
    cost.insert(s, 0.0);
    ys.insert(s, a.y);
    open.push(N(h(s), s));
    let mut seen = 0;
    let mut best = None;
    let mut near = (f32::MAX, s);
    let mut timed72 = false;
    while let Some(N(_, c)) = open.pop() {
        seen += 1;
        if seen > max_seen { break; }
        if seen % 32 == 0 && deadline72.is_some_and(|d| std::time::Instant::now() > d) { timed72 = true; break; } // coord72
        if h(c) < near.0 { near = (h(c), c); }
        if (c.0 - g.0).abs() <= 1 && (c.1 - g.1).abs() <= 1 { best = Some(c); break; }
        let cc = cost[&c];
        let cy = ys[&c];
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1)] {
            let n = (c.0 + dx, c.1 + dz);
            if n.0 < 0 || n.1 < 0 || n.0 >= nx || n.1 >= nz { continue; }
            let Some(fy) = free(n.0, n.1, cy) else { continue };
            let (pa, pb) = (cell(c.0, c.1) + Vec3::Y * cy, cell(n.0, n.1) + Vec3::Y * fy);
            let blocked = if c72 {
                let ek = (c.0 + ox, c.1 + oz, yb72(cy), ((dx + 1) * 3 + (dz + 1)) as u8);
                *edges72.entry(ek).or_insert_with(|| ray(p, pa, pb)) // npc72 cache
            } else { ray(p, pa, pb) };
            if blocked { continue; }
            let nc = cc + if dx != 0 && dz != 0 { CELL * 1.4142 } else { CELL };
            if cost.get(&n).is_none_or(|&o| nc < o) {
                cost.insert(n, nc);
                from.insert(n, c);
                ys.insert(n, fy);
                open.push(N(nc + h(n), n));
            }
        }
    }
    // goal cell itself unreachable (goal against a wall): end at the closest reached cell if it is within 1.5 m
    if best.is_none() && near.0 < 1.5 { best = Some(near.1); }
    // coord72: out of time -> a partial path to the reached cell closest to the goal (the npc walks there and plans again)
    // follow127 STAIR127: an SR1 follower / goal-walk plan that ran out of time returns 'pending' (the cells + edges are cached, the
    // next frame's plan gets further) instead of a partial path to the cell closest to the goal: job 13400 vs follow126 12903 = the
    // 12 ms plan from the church timed out and the partial path led Troy onto the top of the stone block (a dead end 1.7 m above the street)
    if best.is_none() && timed72 && NOPART127.with(|c| c.get()) { TIMED127.with(|c| c.set(true)); return None; }
    let partial72 = best.is_none() && timed72 && near.1 != s && near.0 + 1.0 < h(s);
    if partial72 { best = Some(near.1); }
    if best.is_none() && std::env::var("STILWATER_NAV125_DBG").is_ok_and(|v| v.trim() == "1") { dbg125(p, &ok, &cost, s, g, lo, a, b); } // follow125 QA only
    let Some(mut c) = best else { log::info!("nav65: NO path {a:?} -> {b:?} ({seen} cells searched, closest {:.1} m)", near.0); return None };
    let mut pts = if partial72 { vec![] } else { vec![b] };
    while let Some(&pr) = from.get(&c) { pts.push(cell(c.0, c.1) + Vec3::Y * ys[&c]); c = pr; }
    pts.reverse();
    // string pulling: from each kept point jump to the farthest point that is still walk-clear
    let mut out = Vec::new();
    let mut cur = a;
    let mut i = 0;
    let s127 = st127();
    while i < pts.len() {
        let mut j = pts.len() - 1;
        while j > i && !(walk_clear(p, cur, pts[j]) && (!s127 || pull_ok127(p, cur, pts[j], &pts[i..j]))) { j -= 1; }
        out.push(pts[j]);
        cur = pts[j];
        i = j + 1;
    }
    log::info!("nav65: path {a:?} -> {b:?}: {} cells searched, {} corners {:?}", seen, out.len(), out.iter().map(|v| (v.x as i32, v.z as i32)).collect::<Vec<_>>());
    Some(out)
}

/// per frame (sr2_map mission_frame55): steer mission npcs with a move_to goal around walls.
pub(crate) fn frame65(m: &crate::sr2_mission::Sr2Mission, p: &sr_physics::PhysicsWorld, dt: f32) {
    if !on() { return; }
    frame71(); // npc71
    let goals: Vec<(String, Vec3, f32)> = m.io.borrow().actors.iter().filter(|(_, a)| !a.dead && !a.removed).filter_map(|(n, a)| a.goal.map(|(g, sp, _)| (n.clone(), Vec3::new(-g.x, g.y, g.z), sp))).collect();
    NAV.with(|nv| {
        let mut nv = nv.borrow_mut();
        nv.retain(|n, v| goals.iter().any(|(g, e, _)| g == n && e.distance(v.goal) < 0.05));
        for (n, goal, sp) in goals {
            let Some((pos, _)) = crate::sr2_combat::pos(&n) else { continue };
            let v = nv.entry(n.clone()).or_insert_with(|| Nav { goal, last: pos, ..Default::default() });
            let far = Vec3::new(goal.x - pos.x, 0.0, goal.z - pos.z).length() > 0.8;
            if v.path.is_empty() {
                if !far { continue; }
                let moved = pos.distance(v.last);
                v.last = pos;
                if moved < 0.05 * dt.max(1e-3) * 60.0 { v.still += dt; } else { v.still = 0.0; }
                let blocked = v.tries == 0 && (goal.y - pos.y).abs() < 1.5 && !walk_clear(p, pos, goal);
                if (blocked || v.still > 1.0) && v.tries < 3 {
                    v.tries += 1;
                    v.still = 0.0;
                    if let Some(pts) = find_path(p, pos, goal) && pts.len() > 1 { v.path = pts; v.idx = 0; v.sent = None; log::info!("nav65: {n} move_to blocked ({}) -> {} corners", if blocked { "wall" } else { "no progress" }, v.path.len()); }
                }
                continue;
            }
            // follow the corners (last corner = the goal itself)
            while v.idx + 1 < v.path.len() && Vec3::new(v.path[v.idx].x - pos.x, 0.0, v.path[v.idx].z - pos.z).length() < 0.45 { v.idx += 1; }
            let c = v.path[v.idx];
            if v.sent.is_none_or(|s| s.distance(c) > 0.01) {
                v.sent = Some(c);
                crate::sr2_combat::order(&n, crate::sr2_combat::Order::MoveTo { at: c, speed: sp });
            }
            if v.idx + 1 == v.path.len() { v.path.clear(); v.last = pos; v.still = 0.0; }
        }
    });
}

// ------------------------------------------------------------------------------------------------
// npc71: per-NPC path following for every sr2_combat movement (attack approach, MoveTo, follow, police firing positions).
// Retail SR2 moves npcs on its navmesh (path corners through door portals + local avoidance; GUESSED equivalent): when the
// straight walk to the target is blocked by static collision (or the npc makes no progress), plan a budgeted grid A* (above)
// and hand sr2_combat the next corner. Stuck detection: < 30 % of the wanted speed for 0.8 s -> re-plan; stuck again ->
// sidestep 0.7 s. Budget: 1 plan per frame for all npcs (plans take ~1-6 ms). STILWATER_NAV71=0 = old straight line.
// ------------------------------------------------------------------------------------------------
thread_local! { static DEADLINE72: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) }; }
/// coord72: STILWATER_NAV72 (default ON with NAV71, =0 = npc71 as built in s71). User s72: 'STILL some weird NPC behavior especially
/// in combat'. Evidence job 8560 (npc71 run): runtime A* plans took up to 234 ms on the main thread (9000-cell budget, ~10 rays
/// per cell) = hitches during every fight; guard5 looped 'no path' (49x) / 'wedged -> sidestep' (43x) against the same wall for
/// the whole run. Now: a plan stops after PLAN_MS72 (closest reached cell kept if within 1.5 m, as before); an NPC whose target is
/// unreachable (2 failed plans) or that wedged 4x holds its spot for HOLD72 s (re-checks a straight walk every 0.3 s) instead of
/// grinding into the wall. GUESSED (retail navmesh path failure behaviour not decoded).
pub(crate) fn nav72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on71() && std::env::var("STILWATER_NAV72").map_or(true, |v| v.trim() != "0"))
}
const PLAN_MS72: u64 = 3;
const HOLD72: f32 = 2.5;
#[derive(Default)]
struct Steer {
    hold72: f32,
    hold_at72: Vec3,
    fails72: u32,
    goal: Vec3,
    path: Vec<Vec3>,
    idx: usize,
    last: Vec3,
    slow_t: f32,
    check_t: f32,
    blocked: bool,
    cd: f32,
    stucks: u32,
    side_t: f32,
    side: Vec3,
    seen: u32,
    tmo127: u32,
}
thread_local! {
    static STEER: RefCell<HashMap<String, Steer>> = RefCell::new(HashMap::new());
    static BUDGET71: std::cell::Cell<(u32, u64)> = const { std::cell::Cell::new((0, 0)) };
    static FRAME71: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static MS72: std::cell::Cell<f32> = const { std::cell::Cell::new(0.) };
}
/// npc72: STILWATER_NAVL72 (default ON with NAV72): sr2_combat clamps a leashed npc to its leash AFTER steering, so a target outside
/// the leash (the player beyond a guard's post radius) made the npc walk into the leash wall = no progress = 'stuck' -> sidestep /
/// hold loops (job 8740: guard5 'wedged 4x' at one spot for 2 min, guard10 'unreachable' every 4 s). Steer to the leash edge point
/// toward the target instead (the npc stands at its leash edge facing the fight).
pub(crate) fn leash72(p: Vec3, leash: Option<(Vec3, f32)>) -> Vec3 {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| nav72_on() && std::env::var("STILWATER_NAVL72").map_or(true, |v| v.trim() != "0")) { return p; }
    let Some((c, r)) = leash else { return p };
    let o = Vec3::new(p.x - c.x, 0., p.z - c.z);
    let r = (r.max(0.5) - 0.2).max(0.3);
    if o.length() <= r { return p; }
    let e = c + o.normalize() * r;
    Vec3::new(e.x, p.y, e.z)
}
/// npc72: police66 gave `name` a new spot after a hold -> end the hold (8741: cy09 re-picked 270x in a row while the old hold ran).
pub(crate) fn release72(name: &str) { STEER.with(|st| if let Some(s) = st.borrow_mut().get_mut(name) { s.hold72 = 0.; s.fails72 = 0; s.stucks = 0; s.path.clear(); s.cd = 0.; }); }
/// npc72: is `name` holding its spot because its steer target is unreachable / it wedged (police66 picks another firing spot).
pub(crate) fn holding72(name: &str) -> bool { nav72_on() && STEER.with(|st| st.borrow().get(name).is_some_and(|s| s.hold72 > 0.)) }
/// npc72: straight walk with the npc's width (police66 firing-spot reachability).
pub(crate) fn walk_clear72(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) -> bool { (b.y - a.y).abs() < 1.2 && walk_clear(p, a, b) }

/// npc71: next point to walk to for npc `name` at `pos` that wants to reach `target` (engine coords).
pub(crate) fn steer71(name: &str, pos: Vec3, target: Vec3, speed: f32, phys: Option<&sr_physics::PhysicsWorld>, dt: f32) -> Vec3 {
    let Some(p) = phys else { return target };
    if !on71() { return target; }
    let flat = |a: Vec3, b: Vec3| Vec3::new(a.x - b.x, 0., a.z - b.z).length();
    let frame = FRAME71.with(|f| f.get());
    STEER.with(|st| {
        let mut st = st.borrow_mut();
        let s = st.entry(name.to_string()).or_insert_with(|| Steer { last: pos, goal: target, ..Default::default() });
        s.seen = frame as u32;
        s.cd = (s.cd - dt).max(0.);
        // progress (stuck) detection
        let moved = flat(pos, s.last);
        s.last = pos;
        let want = speed.max(0.5) * dt;
        if moved < want * 0.3 { s.slow_t += dt; } else { s.slow_t = (s.slow_t - dt * 2.).max(0.); }
        if s.side_t > 0. {
            s.side_t -= dt;
            return pos + s.side * 1.5;
        }
        if nav72_on() && s.hold72 > 0. {
            // coord72 NAV72: unreachable / wedged -> hold the spot, resume when a straight walk opens up
            s.hold72 -= dt;
            s.check_t -= dt;
            if flat(s.hold_at72, target) > 2.0 { s.hold72 = 0.; s.fails72 = 0; s.stucks = 0; } // npc72: a new target ends the hold
            if s.check_t <= 0. { s.check_t = 0.3; if (target.y - pos.y).abs() < 1.5 && wc127(p, pos, target) { s.hold72 = 0.; s.fails72 = 0; s.stucks = 0; } }
            if s.hold72 > 0. { s.slow_t = 0.; return pos; }
        }
        let d = flat(target, pos);
        if d < 1.0 && (target.y - pos.y).abs() < 1.0 { s.path.clear(); s.stucks = 0; return target; }
        // target moved away from the planned goal -> plan again (keep following meanwhile)
        let goal_moved = !s.path.is_empty() && flat(s.goal, target) > (0.25 * d).clamp(1.5, 6.0);
        // straight walk check every 0.3 s
        s.check_t -= dt;
        if s.path.is_empty() && s.check_t <= 0. {
            s.check_t = 0.3;
            s.blocked = (target.y - pos.y).abs() > 1.5 || !wc127(p, pos, target);
        }
        let stuck = s.slow_t > 0.8;
        let need = (s.path.is_empty() && s.blocked) || goal_moved || stuck;
        if need && s.cd <= 0. {
            let (n, f) = BUDGET71.with(|b| b.get());
            let n = if f != frame { 0 } else { n };
            let ms72 = if f != frame { 0. } else { MS72.with(|m| m.get()) };
            if n < 1 || (cache72_on() && n < 3 && ms72 < 4.0) { // npc72: cached plans are cheap -> up to 3 per frame within 4 ms
                BUDGET71.with(|b| b.set((n + 1, frame)));
                if stuck { s.stucks += 1; }
                s.slow_t = 0.;
                if nav72_on() && stuck && s.stucks >= 4 {
                    s.stucks = 0; s.path.clear(); s.hold72 = HOLD72; s.hold_at72 = target; s.check_t = 0.3;
                    log::info!("nav72: {name} wedged 4x at {:.1} {:.1} {:.1} -> hold {HOLD72} s (target {:.1} {:.1} {:.1} d {:.1})", pos.x, pos.y, pos.z, target.x, target.y, target.z, d);
                    return pos;
                }
                if stuck && s.stucks >= 2 && s.stucks % 2 == 0 {
                    // wedged twice: sidestep perpendicular to the wanted direction (alternating sides)
                    let dir = Vec3::new(target.x - pos.x, 0., target.z - pos.z).normalize_or_zero();
                    let sgn = if (s.stucks / 2) % 2 == 0 { 1. } else { -1. };
                    s.side = Vec3::new(-dir.z, 0., dir.x) * sgn - dir * 0.3;
                    s.side_t = 0.7;
                    s.path.clear();
                    log::info!("nav71: {name} wedged at {:.1} {:.1} {:.1} -> sidestep", pos.x, pos.y, pos.z);
                    return pos + s.side * 1.5;
                }
                let t0 = std::time::Instant::now();
                let (pms125, margin125) = PLAN125.with(|c| c.get()); // follow125
                if nav72_on() { DEADLINE72.with(|d| d.set(Some(t0 + std::time::Duration::from_millis(pms125)))); } // coord72
                let st = st127();
                NOPART127.with(|c| c.set(st && s.tmo127 < TMO127)); TIMED127.with(|c| c.set(false)); /* follow127 */
                let plan = find_path_n(p, pos, target, 9000, margin125);
                NOPART127.with(|c| c.set(false));
                DEADLINE72.with(|d| d.set(None));
                if st && TIMED127.with(|c| c.replace(false)) {
                    // follow127: plan ran out of time -> stand this frame, plan again next frame (cache makes it go further)
                    s.tmo127 += 1; s.cd = 0.; s.slow_t = 0.; if stuck { s.stucks = s.stucks.saturating_sub(1); }
                    if s.tmo127 == 1 || s.tmo127 % 10 == 0 { log::info!("stair127: {name} plan pending ({} x {pms125} ms)", s.tmo127); }
                    return pos;
                }
                MS72.with(|m| m.set(if n == 0 { 0. } else { m.get() } + t0.elapsed().as_secs_f32() * 1000.)); // npc72
                match plan {
                    Some(pts) if !pts.is_empty() => {
                        s.fails72 = 0; // coord72
                        s.tmo127 = 0;
                        log::info!("nav71: {name} {} -> {} corners in {:.1} ms", if stuck { "stuck" } else if goal_moved { "goal moved" } else { "blocked" }, pts.len(), t0.elapsed().as_secs_f32() * 1000.);
                        s.path = pts; s.idx = 0; s.goal = target; s.cd = 0.4;
                    }
                    _ => {
                        s.path.clear(); s.cd = 2.0;
                        s.fails72 += 1;
                        if nav72_on() && s.fails72 >= 2 { s.hold72 = HOLD72; s.hold_at72 = target; s.check_t = 0.3; s.fails72 = 0; log::info!("nav72: {name} target unreachable ({:.1} ms) -> hold {HOLD72} s", t0.elapsed().as_secs_f32() * 1000.); return pos; } // coord72
                        log::info!("nav71: {name} no path ({:.1} ms) -> straight", t0.elapsed().as_secs_f32() * 1000.);
                    }
                }
            }
        }
        if s.path.is_empty() { return target; }
        while s.idx + 1 < s.path.len() && (flat(s.path[s.idx], pos) < 0.5 || (s.idx + 2 < s.path.len() && flat(s.path[s.idx], pos) < 1.2 && wc127(p, pos, s.path[s.idx + 1]))) { s.idx += 1; }
        if s.idx + 1 == s.path.len() {
            // last corner = the planned goal: walk to the live target once it is in reach
            let c = s.path[s.idx];
            if flat(c, pos) < 0.6 { s.path.clear(); return target; }
            return if flat(c, target) < 1.5 { target } else { c };
        }
        s.path[s.idx]
    })
}

/// follow125 QA (STILWATER_NAV125_DBG=1): ASCII map of a failed plan: S start, G goal, . reached, # blocked cell, - floor ok but never
/// reached (edge blocked), blank = not tested. Written to out/nav125_dbg.txt (appended).
#[allow(clippy::too_many_arguments)]
fn dbg125(p: &sr_physics::PhysicsWorld, ok: &HashMap<(i32, i32), Option<f32>>, cost: &HashMap<(i32, i32), f32>, s: (i32, i32), g: (i32, i32), lo: Vec3, a: Vec3, b: Vec3) {
    let ks: Vec<&(i32, i32)> = ok.keys().collect();
    if ks.is_empty() { return; }
    let (x0, x1) = (ks.iter().map(|k| k.0).min().unwrap_or(0).min(g.0), ks.iter().map(|k| k.0).max().unwrap_or(0).max(g.0));
    let (z0, z1) = (ks.iter().map(|k| k.1).min().unwrap_or(0).min(g.1), ks.iter().map(|k| k.1).max().unwrap_or(0).max(g.1));
    let mut t = format!("nav125 dbg {a:?} -> {b:?} lo {lo:?} cell {CELL} x {x0}..{x1} z {z0}..{z1} (rows = z from high to low, cols = x)\n");
    for z in (z0..=z1).rev() {
        for x in x0..=x1 {
            let c = (x, z);
            t.push(if c == s { 'S' } else if c == g { 'G' } else if cost.contains_key(&c) { '.' } else { match ok.get(&c) { Some(None) => '#', Some(Some(_)) => '-', None => ' ' } });
        }
        t.push('\n');
    }
    // why the frontier cells (blocked, next to a reached cell) are blocked: floor ray, then the 4 clearance rays at knee / chest
    for (&c, v) in ok.iter() {
        if v.is_some() { continue; }
        if ![(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|d| cost.contains_key(&(c.0 + d.0, c.1 + d.1))) { continue; }
        let w = Vec3::new(lo.x + (c.0 as f32 + 0.5) * CELL, 0.0, lo.z + (c.1 as f32 + 0.5) * CELL);
        let fl = p.raycast_static(Vec3::new(w.x, a.y + 1.0, w.z), Vec3::NEG_Y, 2.2);
        let mut r = format!("cell {},{} ({:.2},{:.2}) floor {:?}", c.0, c.1, w.x, w.z, fl.map(|h| (h.point.y * 100.0).round() / 100.0));
        if let Some(h) = fl {
            let cc = Vec3::new(w.x, h.point.y, w.z);
            for (dn, d) in [("+x", Vec3::X), ("-x", Vec3::NEG_X), ("+z", Vec3::Z), ("-z", Vec3::NEG_Z)] {
                for hh in [KNEE, CHEST] {
                    if let Some(x) = p.raycast_static(cc + Vec3::Y * hh, d, CLEAR) { r += &format!(" | {dn}@{hh} d {:.2} n ({:.2},{:.2},{:.2}) at y {:.2}", x.distance, x.normal.x, x.normal.y, x.normal.z, x.point.y); }
                }
            }
        }
        t += &r;
        t.push('\n');
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/nav125_dbg.txt") { let _ = f.write_all(t.as_bytes()); }
}
// ---- follow127 STAIR127 (s127 #139) ----
/// follow127: STILWATER_STAIR127=0 = old. SR1 follower / goal-walk plans (FLAG125) only: (a) height-aware shortcuts: a straight walk
/// from the church porch (y -2.05) to the street (-3.86) was 'clear' because the knee / chest rays at porch height pass OVER the
/// 1.7 m stone block (job 13400: corner (745,89) -> (724,88) cut through the block, Troy wall-slid on it); now the walk must be clear
/// from both ends' heights and the skipped path points must lie near the straight line's height; (b) timed-out plans retry next frame
/// instead of a partial path (up to TMO127 frames, GUESSED; then the old partial path).
pub(crate) fn stair127_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STAIR127").map_or(true, |v| v.trim() != "0"))
}
const TMO127: u32 = 40;
thread_local! { static TIMED127: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; static NOPART127: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
fn st127() -> bool { FLAG125.with(|f| f.get()) && stair127_on() }
/// follow127: straight walk test for SR1 follower plans: clear from a's AND b's height (old: only a's).
fn wc127(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) -> bool {
    if !st127() { return walk_clear(p, a, b); }
    walk_clear(p, a, b) && walk_clear(p, b, a)
}
/// follow127: string-pull shortcut a -> b over the skipped path points `mid` allowed?
fn pull_ok127(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3, mid: &[Vec3]) -> bool {
    let l = Vec3::new(b.x - a.x, 0., b.z - a.z).length().max(1e-3);
    mid.iter().all(|m| { let t = (Vec3::new(m.x - a.x, 0., m.z - a.z).length() / l).clamp(0., 1.); (m.y - (a.y + (b.y - a.y) * t)).abs() < 0.5 }) && walk_clear(p, b, a)
}
/// follow125: SR1 mission followers steer with steer71 too -> one plan-budget frame per actors update (SR2 map not running then).
pub(crate) fn frame125() { frame71(); }
thread_local! { static FLAG125: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; static CACHE125: RefCell<Cache72> = RefCell::new((HashMap::new(), HashMap::new())); }
thread_local! { static PLAN125: std::cell::Cell<(u64, f32)> = const { std::cell::Cell::new((PLAN_MS72, 8.0)) }; }
/// follow125: steer71 for SR1 followers with a bigger plan budget (12 ms, 14 m search margin: GUESSED; job 12801 tss02 church: 3 ms
/// = 96-160 uncached cells = no path round the church stone block) - the cell cache makes the next plans cheap.
pub(crate) fn steer125(name: &str, pos: Vec3, target: Vec3, speed: f32, phys: &sr_physics::PhysicsWorld, dt: f32) -> Vec3 {
    let dbg = std::env::var("STILWATER_NAV125_DBG").is_ok_and(|v| v.trim() == "1"); // QA: wide + slow plans to map the area
    PLAN125.with(|c| c.set(if dbg { (400, 30.0) } else { (12, 24.0) }));
    FLAG125.with(|f| f.set(true));
    if dbg { hmap126(phys, pos, target); } /* follow126 QA: top-down height map once */
    let r = steer71(name, pos, target, speed, Some(phys), dt);
    FLAG125.with(|f| f.set(false));
    PLAN125.with(|c| c.set((PLAN_MS72, 8.0)));
    r
}
/// follow126 QA (STILWATER_NAV125_DBG=1): top-down height map (ray from y+8 down 16 m) round the first follower plan, once per run.
/// Chars: ' ' none, 'v' > 0.5 m lower, '.' level (+-0.3), 1-9 = rise in 0.5 m bands, '^' > 4.5 m, '/' steep top (normal y < 0.75).
/// S follower, G target. Written to out/nav126_hmap.txt.
fn hmap126(p: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
    let lo = a.min(b) - Vec3::splat(14.0);
    let hi = a.max(b) + Vec3::splat(14.0);
    let (nx, nz) = (((hi.x - lo.x) / CELL) as i32, ((hi.z - lo.z) / CELL) as i32);
    let to_c = |v: Vec3| (((v.x - lo.x) / CELL) as i32, ((v.z - lo.z) / CELL) as i32);
    let (s, g) = (to_c(a), to_c(b));
    let mut t = format!("hmap126 {a:?} -> {b:?} lo {lo:?} cell {CELL} nx {nx} nz {nz} (rows z high->low, cols x low->high)\n");
    for z in (0..nz).rev() {
        for x in 0..nx {
            if (x, z) == s { t.push('S'); continue; }
            if (x, z) == g { t.push('G'); continue; }
            let c = Vec3::new(lo.x + (x as f32 + 0.5) * CELL, a.y + 8.0, lo.z + (z as f32 + 0.5) * CELL);
            t.push(match p.raycast_static(c, Vec3::NEG_Y, 16.0) {
                None => ' ',
                Some(h) => { let r = h.point.y - a.y; if h.normal.y < 0.75 && r > -0.3 { '/' } else if r < -0.5 { 'v' } else if r <= 0.3 { '.' } else if r > 4.5 { '^' } else { char::from(b'0' + ((r / 0.5).ceil() as u8).min(9)) } }
            });
        }
        t.push('\n');
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/nav126_hmap.txt") { let _ = f.write_all(t.as_bytes()); }
}
/// npc71 (frame65): new frame for the plan budget; forget npcs that stopped steering.
fn frame71() {
    let f = FRAME71.with(|f| { f.set(f.get() + 1); f.get() });
    if f % 120 == 0 { STEER.with(|st| st.borrow_mut().retain(|_, s| (f as u32).wrapping_sub(s.seen) < 600)); }
}

thread_local! { static QA: RefCell<(Vec3, Vec<Vec3>, Vec3)> = RefCell::new((Vec3::splat(f32::MAX), Vec::new(), Vec3::splat(f32::MAX))); }

/// QA (STILWATER_QA_KEYS61 goto): next corner toward `to` for the walking player (plays like a user who walks around
/// walls instead of into them). Path re-planned when the target moves > 1 m or the player left the path.
pub(crate) fn qa_corner(p: &sr_physics::PhysicsWorld, from: Vec3, to: Vec3) -> Vec3 {
    if !on() || walk_clear(p, from, to) { return to; }
    QA.with(|q| {
        let mut q = q.borrow_mut();
        // story69: a failed plan (empty path) is retried only after the player moved 3 m (was: every frame -> 2.6 fps, s68 job 7955)
        let off = match q.1.first() { Some(c) => Vec3::new(c.x - from.x, 0.0, c.z - from.z).length() > 8.0, None => from.distance(q.2) > 3.0 };
        if q.0.distance(to) > 1.0 || off { *q = (to, find_path(p, from, to).unwrap_or_default(), from); }
        while q.1.len() > 1 && Vec3::new(q.1[0].x - from.x, 0.0, q.1[0].z - from.z).length() < 0.6 { q.1.remove(0); }
        q.1.first().copied().unwrap_or(to)
    })
}

#[cfg(test)]
mod tests {
    /// story65: headless path check on the retail prison collision (Carlos at FDoor05 -> tss01_$obtain_key, job 7601 stall).
    #[test]
    #[ignore]
    fn nav65_prison() {
        use glam::Vec3;
        use sr_formats::sr2_vpp::{Sr2Vpp, find_sr2_install};
        let root = find_sr2_install().expect("sr2 install");
        let arcs: Vec<Sr2Vpp> = ["city_load", "chunks1", "chunks2", "chunks3", "chunks4"].iter().filter_map(|p| Sr2Vpp::open(root.join(format!("{p}.vpp_pc"))).ok()).collect();
        let read = |n: &str| arcs.iter().find_map(|a| a.find(n).and_then(|e| a.read(e).ok()));
        let stem = "sr2_intsrmisprison";
        let (cpu, gpu) = (read(&format!("{stem}.chunk_pc")).expect("cpu"), read(&format!("{stem}.g_chunk_pc")).expect("gpu"));
        let ch = crate::sr2_chunk::decode_skip(&cpu, &gpu, stem, &Default::default()).expect("decode");
        let mut p = sr_physics::PhysicsWorld::new();
        let (v, t) = if crate::sr2_col65::on() { crate::sr2_col65::add_props(stem, Some(&cpu), &Default::default(), &ch.collision_vertices, &ch.collision_triangles) } else { (ch.collision_vertices.clone(), ch.collision_triangles.clone()) };
        p.add_static_mesh(stem, &v, &t).expect("mesh");
        p.sync();
        println!("nav65 test: {} collision tris", t.len());
        let cases = [(Vec3::new(-1625.6, 32.0, -1052.3), Vec3::new(-1628.0415, 32.028, -1036.9353))];
        for (a, b) in cases {
            let t0 = std::time::Instant::now();
            println!("nav65 test: walk_clear {} path {:?} in {:.1} ms", super::walk_clear(&p, a, b), super::find_path(&p, a, b), t0.elapsed().as_secs_f32() * 1000.0);
        }
    }
}
