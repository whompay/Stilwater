// SPDX-License-Identifier: Apache-2.0
//! homie145 BOARD145 (#240 homies teleport to the car, #241 doors not opened on a moving car, #245 homies walk through props / cars
//! while boarding; USER s144, c144_1). New file, owner homie145 (session 145).
//!
//! VERIFIED causes (car128.rs + actors.rs, USER log c144_1 'walks to the front_passenger seat (0.0 m ..., car 2.7 m/s)'):
//!  (a) a car faster than 3 m/s, or a homie > 40 m away, = 'is put in' its seat / hidden ride at the player = the teleport, no door;
//!  (b) a homie who joined the party (or had no board state for one frame) while the player sat in a car was moved onto the player the
//!      same frame, the seat walk then started at 0.0 m;
//!  (c) the seat walk (veh_enter::Seq Approach) is a straight line in CAR space: through props and other cars, dragged by the car.
//! Now a homie walks / sprints to his door in WORLD space: corner-graph path round car + prop boxes (this file) on top of the static
//! grid path followers use (sr2_nav65 steer125), steps stopped by every collider (detour123). The door sequence starts at the door and
//! only while the car is slower than SLOW128. He is put in the seat only as a last resort (WARP_*).
//! GUESSED (no retail table for the homie behaviour): all distances / times below. STILWATER_BOARD145=0 = old.

use glam::{Mat4, Quat, Vec2, Vec3};
use sr_physics::PhysicsWorld;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOARD145").map_or(true, |v| v.trim() != "0"))
}

/// veh156 PROBE156 (#240 #245, s156 job 14200 tss02 jack: Julius stood 13 m from the car door beside a sidewalk utility box for 4.5 s,
/// path = straight at the door): the plan's edge test only cast rays at 0.5 / 1.0 m and only had corner nodes round CAR boxes, so a
/// prop / wall piece the walk steps (rays 0.3 .. 1.4 m, wall_step115) stop at was not routed round. Now the edge test uses the walk's
/// ray heights and, when no way is found, side nodes beside the first blocker (1 .. 4 m left / right, before + past it) are tried.
/// GUESSED distances. STILWATER_PROBE156=0 = old.
pub fn probe156_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PROBE156").map_or(true, |v| v.trim() != "0"))
}

/// Put in the seat when farther than this and the camera does not see him ...
/// play173 BOARD173 (#245 docks stall, people12 17750 log): at the tss02 docks the door spot lay behind a thin full-height wall piece
/// (static face x 685.5, z 375.5..378.7, normal +x; the top-down map does not see it). The corner plan (car / prop boxes) found no
/// way, the followers' grid (steer125) returned the door itself ('grid-raw') or the homie's own spot (hold) -> he ran into the wall /
/// stood 7-14 s, then the WARP put him in the seat. Now, when the board walk has no real plan, a bounded A* on a 1.0 m grid with the
/// board walk's own step rays (all colliders, 0.35 / 1.1 m, walls = |normal y| < 0.6) + a floor ray per cell (step <= 0.5 m) + the car / prop
/// boxes finds the way round (1.0 m cells, 4-way, <= 3 ms per step, one step per homie per 0.2 s, the search goes on over the next
/// steps, <= 3000 nodes). Cell / budget GUESSED. STILWATER_BOARD173=0 = old.
pub fn board173_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOARD173").map_or(true, |v| v.trim() != "0"))
}

/// play173 BOARD173: one homie's grid A* (kept between frames: each try runs <= BUDGET173 s and goes on where the last stopped).
struct Search173 { done: Option<(Vec<Vec2>, bool)>, a: Vec2, b: Vec2, y: f32, lo: Vec2, nx: i32, nz: i32, sc: (i32, i32), gc: (i32, i32), g: Vec<f32>, fy: Vec<f32>, fl: Vec<f32>, from: Vec<usize>, st: Vec<u8>, open: Vec<(f32, (i32, i32))>, seen: usize }
static SEARCH173: LazyLock<Mutex<HashMap<u64, Search173>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const C173: f32 = 1.0;
const BUDGET173: f32 = 0.003;

/// Edge test of the A*: the walk's step rays (all colliders) at knee / chest + the car / prop boxes.
fn wall173(phys: &PhysicsWorld, y: f32, p: Vec2, q: Vec2, bx: &[Boxy], hs: &[f32]) -> bool {
    let (o, t) = (Vec3::new(p.x, y, p.y), Vec3::new(q.x, y, q.y));
    let d = t - o;
    let l = d.length();
    if l < 1e-3 { return false; }
    hs.iter().any(|&h| phys.raycast(o + Vec3::Y * h, d / l, l + 0.3).is_some_and(|x| x.distance > 0.01 && x.normal.y.abs() < 0.6))
        || bx.iter().any(|x| x.crosses(p, q, R - 0.1))
}

/// play173 BOARD173: grid A* a -> b (feet height y) for homie `id`. Some(points: exclude a, end with b) = found; None = not (yet).
fn astar173(id: u64, phys: &PhysicsWorld, y: f32, a: Vec2, b: Vec2, boxes: &[Boxy]) -> Option<Vec<Vec2>> {
    const M: f32 = 10.0;
    let t0 = std::time::Instant::now();
    let bx: Vec<Boxy> = boxes.iter().filter(|x| x.sd(a) > 0.05 && x.sd(b) > 0.05).copied().collect();
    let mut all = SEARCH173.lock().ok()?;
    if all.len() > 16 { all.clear(); }
    let fresh = all.get(&id).is_none_or(|s| s.b.distance(b) > 1.0 || s.a.distance(a) > 3.0 || (s.y - y).abs() > 1.0);
    if fresh {
        let lo = a.min(b) - Vec2::splat(M);
        let hi = a.max(b) + Vec2::splat(M);
        let (nx, nz) = ((((hi.x - lo.x) / C173).ceil() as i32).min(70), (((hi.y - lo.y) / C173).ceil() as i32).min(70));
        let cell = |p: Vec2| (((p.x - lo.x) / C173).floor() as i32, ((p.y - lo.y) / C173).floor() as i32);
        let (sc, gc) = (cell(a), cell(b));
        let n = (nx * nz) as usize;
        let mut s = Search173 { done: None, a, b, y, lo, nx, nz, sc, gc, g: vec![f32::MAX; n], fy: vec![y; n], fl: vec![f32::NAN; n], from: vec![usize::MAX; n], st: vec![0; n], open: vec![(0.0, sc)], seen: 0 };
        if sc.0 >= 0 && sc.1 >= 0 && sc.0 < nx && sc.1 < nz { let i = (sc.1 * nx + sc.0) as usize; s.g[i] = 0.0; } else { s.open.clear(); }
        all.insert(id, s);
    }
    let s = all.get_mut(&id)?;
    let (lo, nx, nz, sc, gc, a0, b0) = (s.lo, s.nx, s.nz, s.sc, s.gc, s.a, s.b);
    let idx = |c: (i32, i32)| (c.1 * nx + c.0) as usize;
    let inb = |c: (i32, i32)| c.0 >= 0 && c.1 >= 0 && c.0 < nx && c.1 < nz;
    let ctr = |c: (i32, i32)| Vec2::new(lo.x + (c.0 as f32 + 0.5) * C173, lo.y + (c.1 as f32 + 0.5) * C173);
    if !inb(gc) { return None; }
    if let Some((pts, reached)) = s.done.clone() {
        drop(all);
        if !reached && !noway173(id, pts.last().copied(), b) { return None; } // no way (see below)
        return Some(pull173(phys, y, a, &pts, &bx, reached));
    }
    let mut found = s.st[idx(gc)] == 2;
    while !found && let Some(k) = (0..s.open.len()).min_by(|&x, &y| s.open[x].0.total_cmp(&s.open[y].0)) {
        if s.seen > 3000 || t0.elapsed().as_secs_f32() > if cfg!(test) { 2.0 } else { BUDGET173 } { break; }
        let (_, c) = s.open.swap_remove(k);
        let ic = idx(c);
        if s.st[ic] == 2 { continue; }
        s.st[ic] = 2;
        if c == gc { found = true; break; }
        s.seen += 1;
        let pc = if c == sc { a0 } else { ctr(c) };
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let nc = (c.0 + dx, c.1 + dz);
            if !inb(nc) { continue; }
            let i = idx(nc);
            if s.st[i] >= 2 { continue; }
            let pn = if nc == gc { b0 } else { ctr(nc) };
            let fp = s.fy[ic];
            // floor: a step of <= 0.5 m from the cell he comes from (ramps / stairs / kerbs, no pier edge / water), not inside a box
            if s.fl[i].is_nan() {
                s.fl[i] = phys.raycast(Vec3::new(pn.x, fp + 1.0, pn.y), Vec3::NEG_Y, 2.2).map_or(f32::INFINITY, |h| h.point.y);
                if nc != gc && bx.iter().any(|x| x.sd(pn) < R - 0.1) { s.st[i] = 3; continue; }
            }
            let fh = if nc == gc && !s.fl[i].is_finite() { fp } else { s.fl[i] };
            if !fh.is_finite() || (fh - fp).abs() > 0.5 { continue; }
            let ng = s.g[ic] + pc.distance(pn);
            if ng >= s.g[i] { continue; }
            if wall173(phys, fp.max(fh), pc, pn, &bx, &[0.35, 1.1]) { continue; }
            s.g[i] = ng;
            s.from[i] = ic;
            s.fy[i] = fh;
            s.st[i] = 1;
            s.open.push((ng + pn.distance(b0), nc));
        }
    }
    let ms = t0.elapsed().as_secs_f32() * 1000.0;
    let exhausted = !found && (s.open.is_empty() || s.seen > 3000);
    if !found && !exhausted {
        if dbg173() { log::info!("board173dbg: astar173 {id} searching ({} nodes, {ms:.2} ms)", s.seen); }
        return None;
    }
    // found: the way to the door; no way: the way to the reached cell closest to the door (he waits there, the WARP rule decides)
    let end = if found { idx(gc) } else {
        (0..s.st.len()).filter(|&i| s.st[i] == 2).min_by(|&x, &y| ctr(((x as i32) % nx, (x as i32) / nx)).distance(b0).total_cmp(&ctr(((y as i32) % nx, (y as i32) / nx)).distance(b0)))?
    };
    let mut cells = vec![end];
    while let Some(&l) = cells.last() { let f = s.from[l]; if f == usize::MAX || f == idx(sc) { break; } cells.push(f); }
    cells.reverse();
    let gi = idx(gc);
    let pts: Vec<Vec2> = cells.iter().map(|&i| if i == gi { b0 } else { ctr(((i as i32) % nx, (i as i32) / nx)) }).collect();
    let seen = s.seen;
    s.done = Some((pts.clone(), found));
    s.g = Vec::new(); s.from = Vec::new(); s.st = Vec::new(); s.open = Vec::new(); s.fy = Vec::new(); s.fl = Vec::new();
    drop(all);
    if !found && !noway173(id, pts.last().copied(), b0) { if dbg173() { log::info!("board173dbg: astar173 {id} no way ({seen} nodes) - not stuck yet, walk unchanged"); } return None; }
    let out = pull173(phys, y, a, &pts, &bx, found);
    if dbg173() { log::info!("board173dbg: astar173 {id} {} {} pts ({seen} nodes, {ms:.2} ms) {:?}", if found { "way" } else { "NO WAY, to the closest spot" }, out.len(), out.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>()); }
    Some(out)
}

/// play173 BOARD173: the A* found no way. Only once the homie has made no progress for 2 s and the closest reachable spot is >= 2.5 m
/// from the door: he walks to that spot and is put in at once when unseen, after ~4 s in view (old: 6 / 14 s pushing into the wall
/// or standing). Returns true = use the closest-spot path. GUESSED times.
fn noway173(id: u64, closest: Option<Vec2>, door: Vec2) -> bool {
    if closest.is_some_and(|c| c.distance(door) < 2.5) { return false; }
    let Ok(mut g) = WALKS.lock() else { return false };
    let Some(w) = g.get_mut(&id) else { return false };
    if w.stuck < 2.0 { return false; }
    w.stuck = w.stuck.max(STUCK_SEEN - 4.0);
    true
}

/// play173 BOARD173: string-pull the A* cells from where the homie is now (the walk's own ray heights).
fn pull173(phys: &PhysicsWorld, y: f32, a: Vec2, pts: &[Vec2], bx: &[Boxy], _found: bool) -> Vec<Vec2> {
    let mut out = Vec::new();
    let mut cur = a;
    let mut k = 0;
    while k < pts.len() {
        let mut far = k;
        for j in (k + 1..pts.len()).rev() { if !wall173(phys, y, cur, pts[j], bx, &[0.3, 0.8, 1.4]) { far = j; break; } }
        cur = pts[far];
        out.push(cur);
        k = far + 1;
    }
    out
}

/// play173 BOARD173: last A* step per homie (real time, at most one per 0.19 s).
static TRY173: LazyLock<Mutex<HashMap<u64, std::time::Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// play173 QA (STILWATER_BOARD173_DBG=1): log every board-walk plan + the blocking hits of a blocked step (#245 docks stall).
pub fn dbg173() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BOARD173_DBG").is_ok_and(|v| v.trim() == "1"))
}

/// play173 QA: top-down height map (0.5 m cells) round the first board walk, once: ' ' none, '.' level +-0.3, 1-9 rise in 0.5 m bands,
/// '^' > 4.5 m, 'v' lower, 'P' a prop/car box above the static ground, S homie, G door. Written to out/s173/play173/hmap173.txt.
fn hmap173(p: &PhysicsWorld, a: Vec3, b: Vec3) {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if (a - b).with_y(0.0).length() < 8.0 || DONE.swap(true, std::sync::atomic::Ordering::Relaxed) { return; }
    let lo = a.min(b) - Vec3::splat(12.0);
    let hi = a.max(b) + Vec3::splat(12.0);
    let c = 0.5f32;
    let (nx, nz) = (((hi.x - lo.x) / c) as i32, ((hi.z - lo.z) / c) as i32);
    let to_c = |v: Vec3| (((v.x - lo.x) / c) as i32, ((v.z - lo.z) / c) as i32);
    let (s, g) = (to_c(a), to_c(b));
    let mut t = format!("hmap173 {a:?} -> {b:?} lo {lo:?} cell {c} nx {nx} nz {nz} (rows z high->low, cols x low->high)\n");
    for z in (0..nz).rev() {
        for x in 0..nx {
            if (x, z) == s { t.push('S'); continue; }
            if (x, z) == g { t.push('G'); continue; }
            let o = Vec3::new(lo.x + (x as f32 + 0.5) * c, a.y + 8.0, lo.z + (z as f32 + 0.5) * c);
            let st = p.raycast_static(o, Vec3::NEG_Y, 16.0);
            let al = p.raycast(o, Vec3::NEG_Y, 16.0);
            if let (Some(x1), Some(x2)) = (al, st) && x1.point.y > x2.point.y + 0.3 { t.push('P'); continue; }
            t.push(match st { None => ' ', Some(h) => { let r = h.point.y - a.y; if r < -0.5 { 'v' } else if r <= 0.3 { '.' } else if r > 4.5 { '^' } else { char::from(b'0' + ((r / 0.5).ceil() as u8).min(9)) } } });
        }
        t.push('\n');
    }
    let _ = std::fs::create_dir_all("out/s173/play173");
    let _ = std::fs::write("out/s173/play173/hmap173.txt", t);
}

pub const WARP_HIDDEN: f32 = 45.0;
/// ... or farther than this in any case ...
pub const WARP_FAR: f32 = 90.0;
/// ... or no progress toward the door for this long (unseen / seen).
pub const STUCK_HIDDEN: f32 = 6.0;
pub const STUCK_SEEN: f32 = 14.0;
/// The door sequence takes over this close to the door spot.
pub const HANDOVER: f32 = 1.3;
/// Seconds a follower without a board state keeps following on foot before the hidden ride (bike / heli) takes him.
pub const GRACE: f32 = 0.5;
/// Body radius kept to car / prop boxes.
const R: f32 = 0.45;
const REACH: f32 = 14.0;

/// One homie on his way to a door.
#[derive(Clone, Debug)]
pub struct Walk {
    pub car: sr_physics::VehicleId,
    pub slot: usize,
    /// Door spot, car space (feet).
    pub start: Vec3,
    /// Door spot, world.
    pub goal: Vec3,
    /// Horizontal car speed.
    pub car_speed: f32,
    pub best: f32,
    pub stuck: f32,
    sprint: bool,
    path: Vec<Vec3>,
    plan_t: f32,
}

static WALKS: LazyLock<Mutex<HashMap<u64, Walk>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static GRACES: LazyLock<Mutex<HashMap<u64, f32>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn get(id: u64) -> Option<Walk> { WALKS.lock().ok()?.get(&id).cloned() }
pub fn clear() { if let Ok(mut w) = WALKS.lock() { w.clear(); } }
pub fn drop_walk(id: u64) { if let Ok(mut w) = WALKS.lock() { w.remove(&id); } }
pub fn retain(f: impl Fn(u64) -> bool) { if let Ok(mut w) = WALKS.lock() { w.retain(|id, _| f(*id)); } }
pub fn slots(car: sr_physics::VehicleId) -> Vec<(u64, usize)> { WALKS.lock().map(|w| w.iter().filter(|x| x.1.car == car).map(|x| (*x.0, x.1.slot)).collect()).unwrap_or_default() }

/// New walk to a door.
pub fn begin(id: u64, car: sr_physics::VehicleId, slot: usize, start: Vec3) {
    if let Ok(mut w) = WALKS.lock() {
        w.insert(id, Walk { car, slot, start, goal: Vec3::ZERO, car_speed: 0.0, best: f32::MAX, stuck: 0.0, sprint: false, path: Vec::new(), plan_t: 0.0 });
    }
}

/// Per frame: the door spot moves with the car. Returns (distance to the door spot, seconds without progress).
pub fn track(id: u64, m: &Mat4, pos: Vec3, car_speed: f32, dt: f32) -> (f32, f32) {
    let Ok(mut g) = WALKS.lock() else { return (f32::MAX, 0.0) };
    let Some(w) = g.get_mut(&id) else { return (f32::MAX, 0.0) };
    w.goal = m.transform_point3(w.start);
    w.car_speed = car_speed;
    let d = (w.goal - pos).with_y(0.0).length();
    // progress clock: only counts while the car is slow enough to be boarded
    if d < w.best - 0.7 { w.best = d; w.stuck = 0.0; }
    else if car_speed < 3.0 { w.stuck += dt; }
    else { w.best = w.best.max(d); }
    (d, w.stuck)
}

/// true once a follower has been without a board state for GRACE seconds while the player is in a vehicle.
pub fn grace_over(id: u64, dt: f32) -> bool {
    let Ok(mut g) = GRACES.lock() else { return true };
    let t = g.entry(id).or_insert(0.0);
    *t += dt;
    *t > GRACE
}
pub fn grace_reset(id: u64) { if let Ok(mut g) = GRACES.lock() && !g.is_empty() { g.remove(&id); } }

/// Gait of the board walk (retail follower gaits, car128 approach run 4.5 m/s): sprint when far or the car rolls.
pub fn gait(id: u64, dist: f32) -> f32 {
    use stilwater_move::sr1::{VERIFIED_RUN_ROOT_SPEED_MPS as RUN, VERIFIED_SPRINT_ROOT_SPEED_MPS as SPRINT};
    let Ok(mut g) = WALKS.lock() else { return RUN };
    let Some(w) = g.get_mut(&id) else { return RUN };
    w.sprint = if w.sprint { dist > 4.0 || w.car_speed > 2.5 } else { dist > 10.0 || (w.car_speed > 2.5 && dist > 2.0) };
    if w.sprint { SPRINT } else { RUN }
}

#[derive(Clone, Copy, Debug)]
pub struct Boxy { c: Vec2, ax: Vec2, az: Vec2, h: Vec2, y0: f32, y1: f32 }
impl Boxy {
    pub fn new(c: Vec3, q: Quat, h: Vec3) -> Option<Boxy> {
        // yaw frame of the box + its height band (a tilted box uses the projected extents)
        let (x, y, z) = (q * Vec3::X, q * Vec3::Y, q * Vec3::Z);
        let f = if z.y.abs() < 0.8 { z } else { y };
        let az = Vec2::new(f.x, f.z).normalize_or_zero();
        if az == Vec2::ZERO { return None; }
        let ax = Vec2::new(az.y, -az.x);
        let ext = |a: Vec2| (Vec2::new(x.x, x.z).dot(a) * h.x).abs() + (Vec2::new(y.x, y.z).dot(a) * h.y).abs() + (Vec2::new(z.x, z.z).dot(a) * h.z).abs();
        let hy = (x.y * h.x).abs() + (y.y * h.y).abs() + (z.y * h.z).abs();
        Some(Boxy { c: Vec2::new(c.x, c.z), ax, az, h: Vec2::new(ext(ax), ext(az)), y0: c.y - hy, y1: c.y + hy })
    }
    fn local(&self, p: Vec2) -> Vec2 { let d = p - self.c; Vec2::new(d.dot(self.ax), d.dot(self.az)) }
    /// Distance outside the box (< 0 inside).
    fn sd(&self, p: Vec2) -> f32 {
        let q = self.local(p).abs() - self.h;
        if q.x > 0.0 || q.y > 0.0 { q.max(Vec2::ZERO).length() } else { q.x.max(q.y) }
    }
    /// Does a -> b cross the box grown by m?
    fn crosses(&self, a: Vec2, b: Vec2, m: f32) -> bool {
        let (p, q) = (self.local(a), self.local(b));
        let h = self.h + Vec2::splat(m);
        let d = q - p;
        let (mut t0, mut t1) = (0.0f32, 1.0f32);
        for k in 0..2 {
            if d[k].abs() < 1e-6 { if p[k].abs() >= h[k] { return false; } continue; }
            let (a, b) = ((-h[k] - p[k]) / d[k], (h[k] - p[k]) / d[k]);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
        }
        t0 + 1e-4 < t1
    }
    fn corners(&self, m: f32) -> [Vec2; 4] {
        let h = self.h + Vec2::splat(m);
        [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)].map(|(x, z)| self.c + self.ax * h.x * x + self.az * h.y * z)
    }
}

/// Shortest way a -> b round the boxes over their corners; `clear` = extra edge test (static city). Points exclude a, end with b.
/// None = no way within the budget.
pub fn plan(a: Vec2, b: Vec2, boxes: &[Boxy], mut clear: impl FnMut(Vec2, Vec2) -> bool) -> Option<Vec<Vec2>> {
    // margin per box: the body radius, less when the homie / the door already stands closer; inside a box = box ignored
    let bx: Vec<(Boxy, f32)> = boxes.iter().filter_map(|x| { let m = R.min(x.sd(a) - 0.03).min(x.sd(b) - 0.03); (m >= 0.0).then_some((*x, m)) }).collect();
    let mut free = |p: Vec2, q: Vec2| !bx.iter().any(|(x, m)| x.crosses(p, q, *m)) && clear(p, q);
    if free(a, b) { return Some(vec![b]); }
    let mut nodes = vec![a, b];
    for (i, (x, m)) in bx.iter().enumerate() {
        for c in x.corners(m + 0.12) {
            if !bx.iter().enumerate().any(|(j, (y, n))| j != i && y.sd(c) < *n) { nodes.push(c); }
        }
    }
    let n = nodes.len();
    let (mut cost, mut from, mut done) = (vec![f32::MAX; n], vec![usize::MAX; n], vec![false; n]);
    cost[0] = 0.0;
    let mut tests = 0;
    loop {
        let i = (0..n).filter(|&i| !done[i] && cost[i] < f32::MAX).min_by(|&x, &y| (cost[x] + nodes[x].distance(b)).total_cmp(&(cost[y] + nodes[y].distance(b))))?;
        if i == 1 { break; }
        done[i] = true;
        for j in 1..n {
            if done[j] { continue; }
            let c = cost[i] + nodes[i].distance(nodes[j]);
            if c >= cost[j] { continue; }
            tests += 1;
            if tests > 900 { return None; }
            if free(nodes[i], nodes[j]) { cost[j] = c; from[j] = i; }
        }
    }
    let mut out = vec![b];
    let mut k = from[1];
    while k != 0 && k != usize::MAX { out.push(nodes[k]); k = from[k]; }
    out.reverse();
    Some(out)
}

/// Car + prop boxes a body at `pos` can run into on the way to `goal`.
fn boxes(phys: &PhysicsWorld, pos: Vec3, goal: Vec3) -> Vec<Boxy> {
    let (a, b) = (Vec2::new(pos.x, pos.z), Vec2::new(goal.x, goal.z));
    let ab = b - a;
    let (lo, hi) = (pos.y.min(goal.y) + 0.35, pos.y.max(goal.y) + 1.7);
    let mut v: Vec<(f32, Boxy)> = phys.car_boxes().into_iter().filter_map(|(c, q, h)| {
        let x = Boxy::new(c, q, h)?;
        if x.y1 < lo || x.y0 > hi { return None; }
        let t = ((x.c - a).dot(ab) / ab.length_squared().max(1e-4)).clamp(0.0, 1.0);
        let d = (a + ab * t).distance(x.c);
        (d < x.h.length() + 5.0).then_some((d, x))
    }).collect();
    v.sort_by(|x, y| x.0.total_cmp(&y.0));
    v.truncate(14);
    v.into_iter().map(|x| x.1).collect()
}

/// Edge test against the city: the follower's body-width walk test + a centre ray that also sees fences / poles / trash cans.
fn clear3(phys: &PhysicsWorld, y: f32, p: Vec2, q: Vec2) -> bool {
    let (a, b) = (Vec3::new(p.x, y, p.y), Vec3::new(q.x, y, q.y));
    let d = b - a;
    let l = d.length();
    if l < 0.05 { return true; }
    [0.5f32, 1.0].iter().all(|&h| phys.raycast(a + Vec3::Y * h, d / l, l).is_none_or(|x| x.distance <= 0.01 || x.distance >= l - 0.05 || x.normal.y.abs() >= 0.6))
        && crate::sr2_nav65::walk_clear72(phys, a, b)
}

/// veh156 PROBE156: edge test at the board walk's own step ray heights (wall_step115: 0.3 .. 1.4 m, walls = |normal.y| < 0.6).
fn clear156(phys: &PhysicsWorld, y: f32, p: Vec2, q: Vec2) -> bool {
    let (a, b) = (Vec3::new(p.x, y, p.y), Vec3::new(q.x, y, q.y));
    let d = b - a;
    let l = d.length();
    if l < 0.05 { return true; }
    [0.3f32, 0.55, 0.8, 1.05, 1.4].iter().all(|&h| phys.raycast(a + Vec3::Y * h, d / l, l + 0.35).is_none_or(|x| x.distance <= 0.01 || x.normal.y.abs() >= 0.6))
        && crate::sr2_nav65::walk_clear72(phys, a, b)
}

/// veh156 PROBE156: no way round the boxes -> a side node beside the first blocker on a -> b (before it or past it), then on to b.
fn probe156(phys: &PhysicsWorld, y: f32, a: Vec2, b: Vec2, boxes: &[Boxy]) -> Option<Vec<Vec2>> {
    let ab = b - a;
    let l = ab.length();
    if l < 0.6 { return None; }
    let d = ab / l;
    let perp = Vec2::new(-d.y, d.x);
    let d3 = Vec3::new(d.x, 0.0, d.y);
    let o = Vec3::new(a.x, y, a.y);
    let hit = [0.3f32, 0.55, 0.8, 1.05, 1.4].iter().filter_map(|&h| phys.raycast(o + Vec3::Y * h, d3, l).filter(|x| x.distance > 0.01 && x.normal.y.abs() < 0.6).map(|x| x.distance)).fold(l, f32::min);
    let mut best: Option<(f32, Vec<Vec2>)> = None;
    for s in [1.0f32, 1.8, 2.8, 4.0] {
        for sg in [1.0f32, -1.0] {
            for along in [(hit - 0.7).max(0.0), hit + 1.2] {
                if along > l { continue; }
                let w = a + d * along + perp * s * sg;
                let cost = a.distance(w) + w.distance(b);
                if best.as_ref().is_some_and(|x| x.0 <= cost) { continue; }
                if !clear156(phys, y, a, w) || boxes.iter().any(|x| x.sd(w) < R) { continue; }
                let Some(rest) = plan(w, b, boxes, |p, q| clear156(phys, y, p, q)) else { continue };
                let mut v = vec![w];
                v.extend(rest);
                best = Some((cost, v));
            }
        }
    }
    best.map(|x| x.1)
}

/// Where homie `id` (feet `pos`) walks next on the way to his door. Returns (point, distance to the door spot).
pub fn steer(id: u64, name: &str, pos: Vec3, speed: f32, phys: &PhysicsWorld, dt: f32) -> Option<(Vec3, f32)> {
    let (goal, mut path, plan_t) = { let mut g = WALKS.lock().ok()?; let w = g.get_mut(&id)?; w.plan_t -= dt; (w.goal, w.path.clone(), w.plan_t) };
    let dist = (goal - pos).with_y(0.0).length();
    if plan_t <= 0.0 || path.is_empty() {
        let v2 = |p: Vec3| Vec2::new(p.x, p.z);
        let p156 = probe156_on(); // veh156 PROBE156
        let local = |to: Vec3| { let bx = boxes(phys, pos, to); (if p156 { plan(v2(pos), v2(to), &bx, |p, q| clear156(phys, pos.y, p, q)).or_else(|| probe156(phys, pos.y, v2(pos), v2(to), &bx)) } else { plan(v2(pos), v2(to), &bx, |p, q| clear3(phys, pos.y, p, q)) }).map(|v| v.into_iter().map(|p| Vec3::new(p.x, pos.y, p.y)).collect::<Vec<_>>()) };
        // near: straight to the door round the boxes; far / a wall between: the followers' static grid path, boxes avoided on its next leg
        let mut br173 = "local";
        path = if dist < REACH && let Some(p) = local(goal) { p } else {
            let t = crate::sr2_nav65::steer125(name, pos, goal, speed, phys, dt);
            br173 = "grid";
            local(t).unwrap_or_else(|| { br173 = "grid-raw"; vec![t] })
        };
        // play173 BOARD173: no real plan (grid gave the door itself through a wall / his own spot) -> bounded grid A*
        let mut keep173 = 0.2;
        if board173_on() && dist > 2.0 && (br173 == "grid-raw" || (br173 == "grid" && path.len() == 1 && (path[0] - pos).with_y(0.0).length() < 0.5)) {
            let now = std::time::Instant::now();
            let go = TRY173.lock().map(|mut t| { if t.len() > 64 { t.clear(); } match t.get(&id) { Some(l) if now.duration_since(*l).as_secs_f32() < 0.19 => false, _ => { t.insert(id, now); true } } }).unwrap_or(false);
            if go && let Some(r) = astar173(id, phys, pos.y, v2(pos), v2(goal), &boxes(phys, pos, goal)) {
                path = r.into_iter().map(|p| Vec3::new(p.x, pos.y, p.y)).collect();
                br173 = "astar173";
                keep173 = 1.5;
            }
        }
        if dbg173() { hmap173(phys, pos, goal); }
        if dbg173() { log::info!("board173dbg: {name} plan {br173} at ({:.1},{:.1},{:.1}) dist {dist:.1} path {:?}", pos.x, pos.y, pos.z, path.iter().map(|p| (p.x, p.z)).collect::<Vec<_>>()); } // play173 QA
        if let Ok(mut g) = WALKS.lock() && let Some(w) = g.get_mut(&id) { w.path = path.clone(); w.plan_t = keep173; } // play173: was 0.2
    }
    while path.len() > 1 && (path[0] - pos).with_y(0.0).length() < 0.3 { path.remove(0); if let Ok(mut g) = WALKS.lock() && let Some(w) = g.get_mut(&id) { w.path = path.clone(); } }
    if (path.len() == 1 && dist < REACH) || path.is_empty() { return Some((if dist < 2.0 || path.is_empty() { goal } else { path[0] }, dist)); }
    Some((path[0], dist))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn car(x: f32, z: f32, yaw: f32) -> Boxy { Boxy::new(Vec3::new(x, 0.7, z), Quat::from_rotation_y(yaw), Vec3::new(1.0, 0.7, 2.4)).unwrap() }
    fn ok(a: Vec2, path: &[Vec2], b: &[Boxy]) {
        let mut p = a;
        for q in path { for x in b { assert!(!x.crosses(p, *q, 0.2), "leg {p} -> {q} crosses {x:?}"); } p = *q; }
    }
    /// #245: a parked car between homie and door: the way goes round it and round the player's own car to the far door.
    #[test]
    fn round_cars145() {
        let b = [car(0.0, 0.0, 0.0), car(-6.0, 0.0, 0.0), car(-6.0, 6.0, 0.4)];
        let (a, g) = (Vec2::new(-12.0, 0.5), Vec2::new(-1.7, 0.2));
        let p = plan(a, g, &b, |_, _| true).unwrap();
        assert!(p.len() >= 2, "{p:?}");
        ok(a, &p, &b);
        let far = Vec2::new(1.7, 0.2);
        let p = plan(a, far, &b, |_, _| true).unwrap();
        ok(a, &p, &b);
        assert_eq!(*p.last().unwrap(), far);
        // open ground = straight
        assert_eq!(plan(a, Vec2::new(-12.0, 9.0), &b, |_, _| true).unwrap().len(), 1);
    }

    /// play173 BOARD173 (#245): a thin full-height wall plane between homie and door (the docks case) -> the A* goes round its end.
    #[test]
    fn astar173_round_wall() {
        let mut w = sr_physics::PhysicsWorld::new();
        let v = [[-20.0, 0.0, -20.0], [20.0, 0.0, -20.0], [20.0, 0.0, 20.0], [-20.0, 0.0, 20.0], [0.0, 0.0, -4.0], [0.0, 0.0, 4.0], [0.0, 3.0, 4.0], [0.0, 3.0, -4.0]];
        let t = [[0u32, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7]];
        w.add_static_mesh("t173", &v, &t).unwrap();
        w.sync();
        let (a, g) = (Vec2::new(3.0, 0.0), Vec2::new(-3.0, 0.0));
        let p = super::astar173(1, &w, 0.0, a, g, &[]).expect("a way round the wall");
        assert_eq!(*p.last().unwrap(), g);
        assert!(p.iter().any(|q| q.y.abs() > 4.0), "{p:?}");
        let mut prev = a;
        for q in &p { assert!(!(prev.x > 0.0 && q.x < 0.0 && ((prev.y + q.y) * 0.5).abs() < 4.0), "leg crosses the wall {prev:?} -> {q:?}"); prev = *q; }
    }
}
