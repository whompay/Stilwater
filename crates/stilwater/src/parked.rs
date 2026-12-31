// SPDX-License-Identifier: Apache-2.0
//! crowd22: ambient PARKED CARS at the curbs (retail SR1 look: cars standing along the street sides).
//!
//! - Spots: no retail-authored parking nodes exist (incoming/s21-parked_cars). Derived at start on a
//!   worker thread from the retail lane network (`sr_city.bbcity_xbox2`, `retail_net::parse_lanes`):
//!   straight non-freeway lane stretches, a point every [`SPACING`] m, offset [`CURB_OFF`] m to the
//!   side, kept only where no other lane centre is within [`LANE_CLEAR`] m (= the outermost lane, the
//!   curb side) and away from lane ends (junction mouths). GUESSED: offset, spacing, clearances.
//! - Each frame tick (every [`TICK`] s) near the focus: occupied spots (deterministic hash below the
//!   day/night occupancy) get a real car: an asleep `sr-physics` vehicle owned by `Drive` (enterable
//!   with F, solid, damageable), model = one of the ambient traffic types already loaded by
//!   `TrafficRuntime`. A spot is used only when it is on asphalt (traffic road mask) with sidewalk /
//!   grass beside it, on open ground (no roof above, nothing in the car's box), no car / ped there,
//!   and HIDDEN from the camera (outside the view or behind a wall) - no pop-in.
//! - Despawn: far ([`DESPAWN_FAR`] m) and hidden, or very far. Cars the player entered are his.
//! - crowd23: DEFAULT ON (verified s23 church/street), STILWATER_PARKED=0 = off.
use crate::drive::Drive;
use glam::Vec3;
use sr_physics::{PhysicsWorld, VehicleId};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Receiver;

const SPACING: f32 = 6.5;
const CURB_OFF: f32 = 2.85;
const LANE_CLEAR: f32 = 3.0;
const END_SKIP: f32 = 15.0;
const NODE_CLEAR: f32 = 11.0;
const CELL: f32 = 32.0;
const TICK: f32 = 0.35;
const SPAWN_MIN: f32 = 10.0;
const SPAWN_MAX: f32 = 80.0;
const DESPAWN_FAR: f32 = 115.0;
const DESPAWN_ALWAYS: f32 = 190.0;
const MAX_CARS: usize = 14;
/// crowd23: nearest curb (m from the lane centre) that takes a parked car; car centre offset floor.
const CURB_MIN: f32 = 2.75;
const CAR_MIN_OFF: f32 = 2.05;
/// crowd23: car centre this far inside the curb (2306: 1.0 put the curb-side wheels on the curb top; mask is 0.5 m cells).
const CURB_GAP: f32 = 1.3;
/// crowd24: parked cars wait until this many non-cab traffic models are loaded (2307: the first 13 cars all
/// spawned in the first 3 s from the 2 models up by then - a street of clones), at most [`TYPE_WAIT`] s.
const MIN_TYPES: usize = 5;
const TYPE_WAIT: f32 = 25.0;

/// crowd24: parked car (position, unit vector lane->curb) list for the QA close-up camera (qa_live ROUTE=parkcam).
pub static QA_PARKED: std::sync::Mutex<Vec<(Vec3, Vec3)>> = std::sync::Mutex::new(Vec::new());

/// crowd141 LOT141 (#215 USER s140 01:10 "too many parked cars on the side of the roads, there's actually parking spots on
/// the map, move a lot of the curb cars over to the parking spots"): no retail-authored parking nodes exist (s21 research), so
/// parking LOTS are found from the world data at run time: asphalt (collision texture class Road, traffic road mask) that lies
/// >= LOT_LANE m from every retail traffic lane centre (= not a street). Cars stand nose-in in rows on a lattice aligned with
/// the nearest lane (LOT_W m side by side, LOT_ROW m between rows), LOT_OCC of the lattice spots used, max LOT_MAX cars.
/// The curb occupancy drops 0.32/0.20 -> CURB141_DAY/NIGHT and the curb cap 20 -> CURB141_MAX. All numbers GUESSED.
/// STILWATER_LOT141 default ON (=0 old curb-only).
pub fn lot141_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_LOT141").is_ok_and(|v| v.trim() == "0"))
}
/// life151 BAYSIDE151 (#270 USER s150 'cars parked ON the sidewalk next to a chain-link fence, the lot behind it empty', pos 880 0 113;
/// USER log c150_1: lot cars at (885.0,101.4) / (884.7,97.4) yaw 96 from wheel stops at x ~888 behind the fence): the bay side was the
/// first side a STATIC ray found free; the fence is not in that ray, so the car went across it onto the pavement. Now a side must be free
/// for a ray through every collider too, the side whose car footprint lies on lot asphalt (road mask Road) wins, and a side with no
/// asphalt at all is refused when the other side is asphalt (bay skipped). Sample points GUESSED. STILWATER_BAYSIDE151=0 = old.
fn bayside151_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BAYSIDE151").map_or(true, |v| v.trim() != "0"))
}
/// life151 BAYSIDE151: log a changed bay once.
fn once151(key: u32) -> bool {
    static SEEN: std::sync::Mutex<Option<std::collections::HashSet<u32>>> = std::sync::Mutex::new(None);
    SEEN.lock().is_ok_and(|mut g| g.get_or_insert_with(Default::default).insert(key))
}
const LOT_LANE: f32 = 10.0; // crowd141: spot centre off every lane centre (GUESSED: 2 lanes + curb strip)
const LOT_LANE_CORNER: f32 = 7.0; // crowd141: car corners off every lane centre
const LOT_W: f32 = 2.9; // crowd141: bay width GUESSED
const LOT_ROW: f32 = 5.6; // crowd141: row pitch GUESSED
const LOT_OCC: f32 = 0.4; // crowd141: GUESSED (v1 0.55: lots packed)
const LOT_CELL: f32 = 24.0; // crowd141: lattice block (one row orientation per block) GUESSED
const LOT_MAX: usize = 12; // crowd141: GUESSED
const LOT_GRID: f32 = 4.0; // crowd141: search lattice step
const CURB141_DAY: f32 = 0.12; // crowd141: GUESSED (was 0.32)
const CURB141_NIGHT: f32 = 0.08; // crowd141: GUESSED (was 0.20)
const CURB141_MAX: usize = 10; // crowd141: GUESSED (was 20)
/// crowd141 BAY141: the REAL parking bays of the map: retail chunk meshes named '*parkingBlock*' (the yellow concrete wheel
/// stops, e.g. sr_chunk02 '2g_parkingBlockA01..21' in the lot at 645-656 / 70-92, VERIFIED by mesh122 dump job world12 14904).
/// One bay per wheel stop: (chunk, [(centre at the floor, unit long axis of the stop in xz)]). The car stands nose-in on the
/// open side of the stop (side chosen at spawn by a static ray: the wall side is blocked). STILWATER_LOT141=2 also adds the
/// v2 asphalt lattice (off by default: cars on gas-station forecourts / plazas).
static BAYS141: std::sync::Mutex<Vec<(String, Vec<(Vec3, Vec3)>)>> = std::sync::Mutex::new(Vec::new());
/// crowd141 #217: world boxes (lo, hi) of chunk objects named like wrecks / husks / rubble (backup for PROPGAP141).
static WRECK141: std::sync::Mutex<Vec<(String, Vec<(Vec3, Vec3)>)>> = std::sync::Mutex::new(Vec::new());
/// crowd141 #217 PROPGAP141 / SETTLE141: bays next to a prop / wreck are skipped; no lot car in the first SETTLE141 s after a
/// load / New Game / teleport (focus jump) or without a camera view. STILWATER_PROPGAP141=0 = old.
fn propgap141_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_PROPGAP141").is_ok_and(|v| v.trim() == "0"))
}
const SETTLE141: f32 = 2.5; // crowd141 #217: GUESSED
fn wreck_near141(p: Vec3, r: f32) -> bool {
    let Ok(g) = WRECK141.lock() else { return false };
    g.iter().flat_map(|x| x.1.iter()).any(|(lo, hi)| {
        if hi.y < p.y - 1.0 || lo.y > p.y + 3.0 { return false; }
        let dx = (lo.x - p.x).max(p.x - hi.x).max(0.0);
        let dz = (lo.z - p.z).max(p.z - hi.z).max(0.0);
        dx * dx + dz * dz < r * r
    })
}
/// car142 #231 LOTFOOT142 (USER s141 13:30: lot car upside down on crates / pallets / container cages at the docks): the WHOLE
/// car footprint is tested before a lot / curb car spawns: (1) every known props_dyn prop box (spawned or not, incl. soft
/// props the static ray skips) vs the car box 5.5 x 2.7 m (5 x 2.2 + 0.25 m margin, GUESSED), 0.25..1.9 m above the floor;
/// (2) a 5 x 3 grid of down rays over the footprint through EVERY collider (pallets, low crates, soft props, other cars):
/// any hit > 0.18 m above the floor = blocked. (3) SAFETY142: a just-parked car that tilts > 20 deg, rises > 0.4 m or
/// slides > 1.5 m/s in its first 3 s is despawned and its spot marked bad (also #217). STILWATER_LOTFOOT142=0 = old.
pub fn lotfoot142_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_LOTFOOT142").is_ok_and(|v| v.trim() == "0"))
}
/// car142 #231: why the car footprint at `base` (floor point) facing `yaw` is blocked (None = clear).
fn foot142(physics: &PhysicsWorld, base: Vec3, yaw: f32) -> Option<String> {
    if std::env::var("STILWATER_LOTFOOT142").is_ok_and(|v| v.trim() == "2") { return None; } // car142 QA: =2 safety net only (footprint test off)
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
    if let Some(n) = crate::props_dyn::footprint142(base, fwd, 2.75, 1.35, 0.25, 1.9) { return Some(format!("prop {n}")); }
    for a in [-2.0f32, -1.0, 0.0, 1.0, 2.0] {
        for b in [-0.8f32, 0.0, 0.8] {
            let o = base + fwd * a + right * b + Vec3::Y * 2.2;
            if let Some(h) = physics.raycast(o, Vec3::NEG_Y, 2.4) && h.point.y > base.y + 0.18 {
                return Some(format!("ray {a:.0},{b:.1} +{:.2} m", h.point.y - base.y));
            }
        }
    }
    None
}
const SAFE142_T: f32 = 3.0; // car142 #231: watch window (s) GUESSED
const BAY_OCC: f32 = 0.6; // crowd141: share of the bays holding a car GUESSED
const BAY_CAR: f32 = 2.75; // crowd141: wheel stop -> car centre (m) GUESSED (stop ~0.5 m inside the bay end, car 4.5-5 m)
fn lattice141() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOT141").is_ok_and(|v| v.trim() == "2"))
}
/// crowd141 BAY141: called by props_dyn::extract for every loaded chunk.
pub fn harvest141(chunk: &sr_chunk::Chunk, name: &str) {
    if !lot141_on() { return; }
    let names: HashMap<usize, &str> = chunk.objects.iter().filter_map(|o| o.instance.map(|i| (i, o.name.as_str()))).collect();
    { // crowd141 #217: wrecks / husks / rubble / junk object boxes
        let w: Vec<(Vec3, Vec3)> = chunk.objects.iter().filter(|o| { let n = o.name.to_ascii_lowercase(); n.contains("husk") || n.contains("wreck") || n.contains("rubble") || n.contains("junk") || n.contains("debris") })
            .filter(|o| (o.bounds_max[0] - o.bounds_min[0]).max(o.bounds_max[2] - o.bounds_min[2]) < 15.0)
            .map(|o| (Vec3::from(o.bounds_min), Vec3::from(o.bounds_max))).collect();
        if let Ok(mut g) = WRECK141.lock() { g.retain(|x| x.0 != name); if !w.is_empty() { g.push((name.to_string(), w)); } }
    }
    let mut bays: Vec<(Vec3, Vec3)> = Vec::new();
    for m in &chunk.meshes {
        let Some(n) = names.get(&m.instance) else { continue };
        if !n.to_ascii_lowercase().contains("parkingblock") || m.positions.len() < 4 { continue; }
        let k = m.positions.len() as f32;
        let (cx, cz) = (m.positions.iter().map(|p| p[0]).sum::<f32>() / k, m.positions.iter().map(|p| p[2]).sum::<f32>() / k);
        let y = m.positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let (mut sxx, mut szz, mut sxz) = (0.0f32, 0.0f32, 0.0f32);
        for p in &m.positions { let (dx, dz) = (p[0] - cx, p[2] - cz); sxx += dx * dx; szz += dz * dz; sxz += dx * dz; }
        let ang = 0.5 * (2.0 * sxz).atan2(sxx - szz);
        let c = Vec3::new(cx, y, cz);
        if bays.iter().any(|b| b.0.distance(c) < 0.5) { continue; }
        bays.push((c, Vec3::new(ang.cos(), 0.0, ang.sin())));
    }
    if bays.is_empty() { return; }
    log::info!("crowd141 bay141: {name}: {} parking bays (wheel stops), first at ({:.1},{:.1},{:.1})", bays.len(), bays[0].0.x, bays[0].0.y, bays[0].0.z);
    if let Ok(mut g) = BAYS141.lock() {
        g.retain(|x| x.0 != name);
        g.push((name.to_string(), bays));
    }
}
/// crowd141: lane segment grid (CELL m cells) for the lot test.
type LaneGrid = HashMap<(i32, i32), Vec<(Vec3, Vec3)>>;
fn lane_grid141(lanes: &[stilwater_traffic2::retail_net::RetailLane]) -> LaneGrid {
    let mut g: LaneGrid = HashMap::new();
    for l in lanes {
        for w in l.points.windows(2) {
            let (c0, c1) = (cell(w[0].min(w[1])), cell(w[0].max(w[1])));
            for cx in c0.0..=c1.0 { for cz in c0.1..=c1.1 { g.entry((cx, cz)).or_default().push((w[0], w[1])); } }
        }
    }
    g
}
/// crowd141: nearest lane segment to `q` (xz distance, unit xz direction, segment start), searched in the 3x3 cells.
fn near_lane141(g: &LaneGrid, q: Vec3) -> Option<(f32, Vec3, Vec3)> {
    let c = cell(q);
    let mut best: Option<(f32, Vec3, Vec3)> = None;
    for dx in -1..=1 { for dz in -1..=1 {
        let Some(v) = g.get(&(c.0 + dx, c.1 + dz)) else { continue };
        for &(a, b) in v {
            if (a.y.min(b.y) - 6.0 > q.y) || (a.y.max(b.y) + 6.0 < q.y) { continue; }
            let d = seg_dist(q, a, b);
            if best.is_none_or(|x| d < x.0) {
                let dir = (b - a).with_y(0.0);
                if dir.length() > 1e-3 { best = Some((d, dir.normalize(), a)); }
            }
        }
    } }
    best
}

#[derive(Clone, Copy, Debug)]
pub struct Spot {
    /// lane centre point (the car goes beside it, at the curb found in the road mask).
    pub pos: Vec3,
    /// facing (0 = +Z), same convention as `Drive::spawn`.
    pub yaw: f32,
    /// unit xz vector from the lane centre to the spot (towards the curb).
    pub out: Vec3,
}

pub struct ParkedCars {
    rx: Option<Receiver<(Vec<Spot>, LaneGrid)>>, // crowd141: + lane grid
    lanes141: LaneGrid, // crowd141
    lot_owned: Vec<(u32, VehicleId, Vec3)>, // crowd141: lot cars (key, id, spot)
    lot_bad: HashSet<u32>, // crowd141: lot lattice keys rejected for good (ground / roof / box)
    lot_log: [u32; 6], // crowd141: lot counters [cands, spawned, mask, ground/roof/box, busy, seen]
    settle141: f32, // crowd141 #217: seconds the view has been steady (no load / teleport)
    last141: Option<Vec3>, // crowd141 #217: focus of the last frame
    gap141: u32, // crowd141 #217: bays skipped for a prop / wreck
    watch142: Vec<(VehicleId, f32, Vec3, u32, bool)>, // car142 #231 SAFETY142: (car, age s, spawn pos, lot key / curb spot, lot?)
    foot142: [u32; 3], // car142 #231: [footprint rejects (prop), footprint rejects (ray), safety despawns]
    spots: Vec<Spot>,
    grid: HashMap<(i32, i32), Vec<u32>>,
    owned: Vec<(u32, VehicleId)>,
    used: HashSet<u32>,
    models: HashMap<u32, String>, // crowd24: spot -> model of its car (no two equal models side by side)
    t: f32,
    log_t: f32,
    age: f32, // crowd24: seconds since start (model-variety wait)
    pub enabled: bool,
    /// counters: spawned, despawned, rejected (mask, ground, roof, box, busy, seen).
    pub stats: [u32; 8],
}

/// crowd23: taxis / cab-sign variants never park at the curb (car_4dr_standard08 carries the roof sign).
/// mix118 (#22): parked cars pick SR1 / SR2 by the parked cars out now (live mix held at the share), not only by the spot
/// hash. STILWATER_MIX118=0 = old (spot hash only). The 'mix118 view' log runs either way.
pub fn mix118_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_MIX118").is_ok_and(|v| v.trim() == "0"))
}
fn is_cab(name: &str) -> bool { name.contains("taxi") || name.contains("standard08") }

/// crowd24: murmur3 fmix32 (the old `hash` correlates neighbouring spot ids -> 4 equal models in a row).
fn mix(mut x: u32) -> u32 {
    x ^= x >> 16; x = x.wrapping_mul(0x85eb_ca6b); x ^= x >> 13; x = x.wrapping_mul(0xc2b2_ae35); x ^= x >> 16; x
}

fn cell(p: Vec3) -> (i32, i32) { ((p.x / CELL).floor() as i32, (p.z / CELL).floor() as i32) }

fn hash(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

/// Distance from `p` to segment a-b in xz.
fn seg_dist(p: Vec3, a: Vec3, b: Vec3) -> f32 {
    let (p, a, b) = (p.with_y(0.0), a.with_y(0.0), b.with_y(0.0));
    let ab = b - a;
    let l2 = ab.length_squared();
    let t = if l2 > 1e-6 { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
    (a + ab * t).distance(p)
}

/// Curb spots from the retail lanes (worker thread).
pub fn derive_spots(lanes: &[stilwater_traffic2::retail_net::RetailLane]) -> Vec<Spot> {
    // lane segments + lane end points on a grid (for clearance queries)
    let mut segs: HashMap<(i32, i32), Vec<(u32, Vec3, Vec3)>> = HashMap::new();
    let mut ends: HashMap<(i32, i32), Vec<(u32, Vec3)>> = HashMap::new();
    for (li, l) in lanes.iter().enumerate() {
        for w in l.points.windows(2) {
            let (mn, mx) = (w[0].min(w[1]) - Vec3::splat(LANE_CLEAR), w[0].max(w[1]) + Vec3::splat(LANE_CLEAR));
            let (c0, c1) = (cell(mn), cell(mx));
            for cx in c0.0..=c1.0 { for cz in c0.1..=c1.1 { segs.entry((cx, cz)).or_default().push((li as u32, w[0], w[1])); } }
        }
        for &p in [l.points.first(), l.points.last()].into_iter().flatten() {
            ends.entry(cell(p)).or_default().push((li as u32, p));
        }
    }
    let near_ends = |q: Vec3, own: u32| -> bool {
        let c = cell(q);
        for dx in -1..=1 { for dz in -1..=1 {
            if let Some(v) = ends.get(&(c.0 + dx, c.1 + dz)) {
                if v.iter().any(|&(li, p)| li != own && p.with_y(0.0).distance(q.with_y(0.0)) < NODE_CLEAR && (p.y - q.y).abs() < 4.0) { return true; }
            }
        } }
        false
    };
    let clear = |q: Vec3, own: u32| -> bool {
        let Some(v) = segs.get(&cell(q)) else { return true };
        !v.iter().any(|&(li, a, b)| li != own && (a.y.min(b.y) - 4.0 < q.y && a.y.max(b.y) + 4.0 > q.y) && seg_dist(q, a, b) < LANE_CLEAR)
    };
    let mut out: Vec<Spot> = Vec::new();
    let mut taken: HashMap<(i32, i32), Vec<Vec3>> = HashMap::new();
    for (li, l) in lanes.iter().enumerate() {
        if l.flags & 0x10 != 0 { continue; }
        let total: f32 = l.points.windows(2).map(|w| w[0].distance(w[1])).sum();
        if total < 2.0 * END_SKIP + SPACING { continue; }
        // arclength sampling (retail curves are subdivided into ~2 m steps; nearly straight Beziers too)
        let mut cum = Vec::with_capacity(l.points.len());
        let mut acc = 0.0f32;
        cum.push(0.0);
        for w in l.points.windows(2) { acc += w[0].distance(w[1]); cum.push(acc); }
        let at = |s: f32| -> Vec3 {
            let s = s.clamp(0.0, total);
            let k = cum.partition_point(|&c| c <= s).clamp(1, l.points.len() - 1);
            let (c0, c1) = (cum[k - 1], cum[k]);
            let t = if c1 - c0 > 1e-4 { (s - c0) / (c1 - c0) } else { 0.0 };
            l.points[k - 1].lerp(l.points[k], t)
        };
        let mut s = END_SKIP;
        while s <= total - END_SKIP {
            let (pb, p, pf) = (at(s - 4.0), at(s), at(s + 4.0));
            s += SPACING;
            let (d0, d1) = ((p - pb).with_y(0.0), (pf - p).with_y(0.0));
            if d0.length() < 1.0 || d1.length() < 1.0 { continue; }
            let (d0, d1) = (d0.normalize(), d1.normalize());
            if d0.dot(d1) < 0.99 || (pf.y - pb.y).abs() / 8.0 > 0.12 { continue; } // straight, flat stretch only
            let d = (d0 + d1).normalize();
            let n = Vec3::new(-d.z, 0.0, d.x);
            for sign in [1.0f32, -1.0] {
                let o = n * sign;
                let q = p + o * CURB_OFF;
                // curb side: no other lane beside the spot nor further out (the twin / inner lanes are on the other side)
                if !clear(q, li as u32) || !clear(p + o * 6.0, li as u32) || near_ends(q, li as u32) { continue; }
                let c = cell(q);
                let dup = (-1..=1).any(|dx| (-1..=1).any(|dz| taken.get(&(c.0 + dx, c.1 + dz)).is_some_and(|v| v.iter().any(|t| t.distance(q) < 3.5))));
                if dup { continue; }
                taken.entry(c).or_default().push(q);
                out.push(Spot { pos: p, yaw: d.x.atan2(d.z), out: o });
            }
        }
    }
    out
}

impl ParkedCars {
    pub fn new(packs_dir: Option<std::path::PathBuf>, enabled: bool) -> Self {
        let enabled = enabled && !std::env::var("STILWATER_PARKED").is_ok_and(|v| v.trim() == "0"); // crowd23: DEFAULT ON (verified 2306 church/street shots), STILWATER_PARKED=0 off
        let rx = packs_dir.filter(|_| enabled).and_then(|dir| {
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new().name("parked".into()).spawn(move || {
                let t0 = std::time::Instant::now();
                let r = sr_formats::vpp::PackSet::open_dir(&dir).map_err(|e| e.to_string())
                    .and_then(|p| p.read("sr_city.bbcity_xbox2").map_err(|e| e.to_string()))
                    .and_then(|d| stilwater_traffic2::retail_net::parse_lanes(&d));
                match r {
                    Ok(lanes) => {
                        let spots = derive_spots(&lanes);
                        log::info!("crowd22 parked: {} curb spots from {} retail lanes in {} ms", spots.len(), lanes.len(), t0.elapsed().as_millis());
                        let g = if lot141_on() { lane_grid141(&lanes) } else { HashMap::new() }; // crowd141
                        let _ = tx.send((spots, g));
                    }
                    Err(e) => log::warn!("crowd22 parked: no retail lanes ({e}) - no parked cars"),
                }
            }).ok()?;
            Some(rx)
        });
        Self { rx, lanes141: HashMap::new(), lot_owned: Vec::new(), lot_bad: HashSet::new(), lot_log: [0; 6], settle141: 0.0, last141: None, gap141: 0, watch142: Vec::new(), foot142: [0; 3], spots: Vec::new(), grid: HashMap::new(), owned: Vec::new(), used: HashSet::new(), models: HashMap::new(), t: 0.0, log_t: 0.0, age: 0.0, enabled, stats: [0; 8] }
    }

    fn receive(&mut self) {
        let Some(rx) = &self.rx else { return };
        match rx.try_recv() {
            Ok((s, g)) => {
                self.spots = s;
                self.lanes141 = g; // crowd141
                for (i, s) in self.spots.iter().enumerate() { self.grid.entry(cell(s.pos)).or_default().push(i as u32); }
                // crowd24: QA helper: STILWATER_CROWD24_PROBE="x,z;x,z" logs the nearest street (lane) point to each probe
                if let Ok(v) = std::env::var("STILWATER_CROWD24_PROBE") {
                    for q in v.split(';').filter_map(|p| { let mut it = p.split(',').filter_map(|x| x.trim().parse::<f32>().ok()); Some(Vec3::new(it.next()?, 0.0, it.next()?)) }) {
                        if let Some(sp) = self.spots.iter().min_by(|a, b| a.pos.with_y(0.0).distance(q).total_cmp(&b.pos.with_y(0.0).distance(q))) {
                            log::info!("crowd24 probe ({:.0},{:.0}) -> street ({:.1},{:.1},{:.1})", q.x, q.z, sp.pos.x, sp.pos.y, sp.pos.z);
                        }
                    }
                }
                self.rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    /// Fraction of the curb spots holding a car (GUESSED policy, s21-parked_cars density_policy).
    fn occupancy(hour: f32) -> f32 {
        if lot141_on() { return if (7.0..20.0).contains(&hour) { CURB141_DAY } else { CURB141_NIGHT }; } // crowd141
        if (7.0..20.0).contains(&hour) { 0.32 } else { 0.2 }
    }

    /// crowd141 LOT141: lot lattice spots 12..70 m from `focus`: (distance, ground point guess, yaw, key), occupied ones only.
    fn lot_cands141(&mut self, focus: Vec3, masks: &stilwater_traffic2::road_mask::RoadMasks) -> Vec<(f32, Vec3, f32, u32)> {
        let mut out: Vec<(f32, Vec3, f32, u32)> = Vec::new();
        // BAY141: real bays first. yaw = NaN marks a bay; p = wheel-stop centre, the long axis is packed into the key's slot below
        if let Ok(g) = BAYS141.lock() {
            for (_, v) in g.iter() {
                for &(c, a) in v {
                    let d = c.with_y(0.0).distance(focus.with_y(0.0));
                    if !(10.0..70.0).contains(&d) || (c.y - focus.y).abs() > 8.0 { continue; }
                    let key = mix(((c.x * 4.0).round() as i32 as u32).wrapping_mul(73_856_093) ^ ((c.z * 4.0).round() as i32 as u32).wrapping_mul(19_349_663)) | 1;
                    if self.lot_bad.contains(&key) || self.lot_owned.iter().any(|o| o.0 == key) || hash(key ^ 0xBA75) >= BAY_OCC { continue; }
                    self.lot_log[0] += 1;
                    out.push((d, c, a.z.atan2(a.x) + 1000.0, key)); // yaw slot >= 1000 = bay (long-axis angle + 1000)
                }
            }
        }
        if !lattice141() { out.sort_by(|a, b| a.0.total_cmp(&b.0)); return out; }
        let n = (70.0 / LOT_GRID).ceil() as i32;
        let (fx, fz) = ((focus.x / LOT_GRID).round() as i32, (focus.z / LOT_GRID).round() as i32);
        let road = |p: Vec3| matches!(masks.surface(p, 2.0), Some(Some(stilwater_traffic2::Surface::Road)));
        for gx in -n..=n { for gz in -n..=n {
            let q = Vec3::new((fx + gx) as f32 * LOT_GRID, focus.y, (fz + gz) as f32 * LOT_GRID);
            let d = q.with_y(0.0).distance(focus.with_y(0.0));
            if !(12.0..70.0).contains(&d) { continue; }
            if !road(q) { continue; }
            let Some((ld, _, _)) = near_lane141(&self.lanes141, q) else { continue };
            if ld < LOT_LANE - LOT_GRID { continue; }
            // snap onto a bay lattice: ONE orientation + origin per LOT_CELL m block (the lane nearest the block centre),
            // so a lot's cars stand in parallel rows (v1 took the lane nearest each point -> mixed angles in one lot)
            let (bx, bz) = ((q.x / LOT_CELL).floor(), (q.z / LOT_CELL).floor());
            let bc = Vec3::new((bx + 0.5) * LOT_CELL, q.y, (bz + 0.5) * LOT_CELL);
            let Some((_, dir, _)) = near_lane141(&self.lanes141, bc).or_else(|| near_lane141(&self.lanes141, q)) else { continue };
            let a = Vec3::new(bx * LOT_CELL, q.y, bz * LOT_CELL);
            let nrm = Vec3::new(-dir.z, 0.0, dir.x);
            let rel = (q - a).with_y(0.0);
            let (ui, vi) = ((rel.dot(dir) / LOT_W).round(), (rel.dot(nrm) / LOT_ROW).round());
            let p = Vec3::new(a.x, focus.y, a.z) + dir * (ui * LOT_W) + nrm * (vi * LOT_ROW);
            let key = mix(((p.x * 2.0).round() as i32 as u32).wrapping_mul(73_856_093) ^ ((p.z * 2.0).round() as i32 as u32).wrapping_mul(19_349_663)) | 1;
            if out.iter().any(|o| o.3 == key) || self.lot_bad.contains(&key) || self.lot_owned.iter().any(|o| o.0 == key) { continue; }
            if hash(key) >= LOT_OCC { continue; }
            self.lot_log[0] += 1;
            let corners = [p + nrm * 2.4 + dir * 1.0, p + nrm * 2.4 - dir * 1.0, p - nrm * 2.4 + dir * 1.0, p - nrm * 2.4 - dir * 1.0];
            if near_lane141(&self.lanes141, p).is_none_or(|x| x.0 < LOT_LANE)
                || corners.iter().any(|&c| !road(c) || near_lane141(&self.lanes141, c).is_some_and(|x| x.0 < LOT_LANE_CORNER)) { self.lot_log[2] += 1; continue; }
            let row = mix((bx as i32 as u32).wrapping_mul(73_856_093) ^ (bz as i32 as u32).wrapping_mul(19_349_663) ^ (vi as i32 as u32).wrapping_mul(83_492_791));
            let face = if hash(row) < 0.5 { nrm } else { -nrm }; // one facing per row
            out.push((p.with_y(0.0).distance(focus.with_y(0.0)), p, face.x.atan2(face.z), key));
        } }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// One frame. `view` = (eye, forward, half fov h, half fov v); None = headless (radius rules only).
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, dt: f32, focus: Vec3, hour: f32, view: Option<(Vec3, Vec3, f32, f32)>, drive: &mut Drive,
        traffic: &crate::traffic::TrafficRuntime, physics: &mut PhysicsWorld) {
        if !self.enabled { return; }
        self.receive();
        self.t += dt;
        self.log_t += dt;
        self.age += dt;
        self.view118(dt, view, drive, traffic, physics); // mix118
        { // crowd141 #217 SETTLE141: restart on a focus jump (load / New Game / teleport) or with no camera view
            let jump = self.last141.is_none_or(|q| q.distance(focus) > 30.0);
            self.last141 = Some(focus);
            if jump || view.is_none() || dt > 0.25 { self.settle141 = 0.0; } else { self.settle141 += dt; }
        }
        if lotfoot142_on() && !self.watch142.is_empty() { // car142 #231 SAFETY142
            let mut keep = Vec::with_capacity(self.watch142.len());
            for (id, age, p0, key, lot) in std::mem::take(&mut self.watch142) {
                let age = age + dt;
                let Some(v) = physics.vehicle(id) else { continue };
                let (pos, rot, vel) = (v.sim.position, v.sim.rotation, v.sim.velocity);
                let tilt = (rot * Vec3::Y).y.clamp(-1.0, 1.0).acos().to_degrees();
                let rise = pos.y - p0.y;
                let slide = if age > 0.25 && pos.with_y(0.0).distance(focus.with_y(0.0)) > 10.0 { vel.with_y(0.0).length() } else { 0.0 };
                if tilt > 20.0 || rise > 0.4 || slide > 1.5 {
                    if drive.unpark(physics, id) {
                        log::info!("car142 safety142: despawned {} car at ({:.1},{:.1},{:.1}) age {age:.2} s tilt {tilt:.0} deg rise {rise:.2} m slide {slide:.1} m/s", if lot { "lot" } else { "curb" }, p0.x, p0.y, p0.z);
                        self.foot142[2] += 1;
                        if lot { self.lot_bad.insert(key); self.lot_owned.retain(|x| x.1 != id); } else { self.owned.retain(|x| x.1 != id); self.used.insert(key); }
                        continue;
                    }
                }
                if age < SAFE142_T { keep.push((id, age, p0, key, lot)); }
            }
            self.watch142 = keep;
        }
        if self.t < TICK { return; }
        self.t = 0.0;
        let t0 = std::time::Instant::now();
        let hidden = |physics: &PhysicsWorld, p: Vec3| -> bool {
            let Some((eye, fwd, hh, hv)) = view else { return true };
            let to = p + Vec3::Y * 0.8 - eye;
            let d = to.length();
            if d < 1.0 { return false; }
            let f = fwd.normalize_or_zero();
            let z = to.dot(f);
            let inside = z > 0.0 && {
                let r = f.cross(Vec3::Y).normalize_or_zero();
                let u = r.cross(f);
                let m = 3.0; // car half-length margin
                (to.dot(r).abs() - m) / z < hh.tan() && (to.dot(u).abs() - m) / z < hv.tan()
            };
            if !inside { return true; }
            [p + Vec3::Y * 1.6, p + Vec3::Y * 0.6].iter().all(|&t| {
                let to = t - eye;
                let d = to.length();
                d > 1.0 && physics.raycast_static(eye, to / d, d - 2.8).is_some()
            })
        };
        // forget cars the player took (Drive drops them from its ambient list), despawn far ones
        let ambient: HashSet<VehicleId> = drive.ambient_ids().iter().copied().collect();
        let mut keep = Vec::with_capacity(self.owned.len());
        for (si, id) in std::mem::take(&mut self.owned) {
            if !ambient.contains(&id) { self.used.remove(&si); continue; }
            let p = physics.vehicle(id).map_or(self.spots[si as usize].pos, |v| v.sim.position);
            let d = p.with_y(0.0).distance(focus.with_y(0.0));
            if d > DESPAWN_ALWAYS || (d > DESPAWN_FAR && hidden(physics, p)) {
                if drive.unpark(physics, id) { self.used.remove(&si); self.stats[1] += 1; continue; }
            }
            keep.push((si, id));
        }
        self.owned = keep;
        if lot141_on() { // crowd141: lot cars despawn like the curb cars
            let mut keep = Vec::with_capacity(self.lot_owned.len());
            for (k, id, sp) in std::mem::take(&mut self.lot_owned) {
                if !ambient.contains(&id) { continue; }
                let p = physics.vehicle(id).map_or(sp, |v| v.sim.position);
                let d = p.with_y(0.0).distance(focus.with_y(0.0));
                if (d > DESPAWN_ALWAYS || (d > DESPAWN_FAR && hidden(physics, p))) && drive.unpark(physics, id) { self.stats[1] += 1; continue; }
                keep.push((k, id, sp));
            }
            self.lot_owned = keep;
        }
        // spawn (at most one per tick: a handful of raycasts)
        let types = traffic.parked_types();
        let variety = types.iter().filter(|t| !is_cab(t.0)).count() >= MIN_TYPES || !traffic.loading() || self.age > TYPE_WAIT; // crowd24
        if let Ok(mut q) = QA_PARKED.lock() { // crowd24
            q.clear();
            for &(si, id) in &self.owned {
                let p = physics.vehicle(id).map_or(self.spots[si as usize].pos, |v| v.sim.position);
                q.push((p, self.spots[si as usize].out));
            }
        }
        let mut lot_done = false; // crowd141: one spawn per tick (lot first)
        if lot141_on() && (!propgap141_on() || (self.settle141 >= SETTLE141 && view.is_some())) && variety && self.lot_owned.len() < LOT_MAX && !types.is_empty() && !self.lanes141.is_empty() {
            let cands = self.lot_cands141(focus, &traffic.director.masks);
            let boxes = physics.vehicle_boxes();
            let cars: Vec<Vec3> = traffic.positions().into_iter().map(|c| c.0).collect();
            let peds = &traffic.director.obstacles;
            let civ: Vec<_> = types.iter().filter(|t| !is_cab(t.0)).collect();
            for (_, p, yaw, key) in cands.into_iter().take(8) {
                // BAY141: a wheel stop -> the car on its open side, nose to the stop
                let (p, yaw) = if yaw >= 900.0 {
                    let ang = yaw - 1000.0;
                    let n = Vec3::new(-ang.sin(), 0.0, ang.cos());
                    let o = p + Vec3::Y * 0.7;
                    let open = |s: f32| physics.raycast_static(o, n * s, 5.6).is_none();
                    let side = if open(1.0) { 1.0 } else if open(-1.0) { -1.0 } else { self.lot_bad.insert(key); self.lot_log[3] += 1; continue };
                    // life151 BAYSIDE151 (#270): pick by the floor under the car too, not only the static ray (chain-link fences are not in it)
                    let side = if bayside151_on() {
                        let masks = &traffic.director.masks;
                        let road = |sd: f32| { let c = p + n * sd * BAY_CAR; let r = Vec3::new(n.z, 0.0, -n.x);
                            [c, c + n * 1.8, c - n * 1.8, c + r * 0.8, c - r * 0.8].iter().filter(|q| matches!(masks.surface(**q, 2.0), Some(Some(stilwater_traffic2::Surface::Road)))).count() };
                        let car_hit = |q: Vec3| boxes.iter().any(|b| { let l = b.1.inverse() * (q - b.0); l.x.abs() < b.2.x + 0.3 && l.y.abs() < b.2.y + 0.5 && l.z.abs() < b.2.z + 0.3 })
                            || cars.iter().any(|c| c.with_y(0.0).distance(q.with_y(0.0)) < 2.8);
                        let all = |sd: f32| physics.raycast(o, n * sd, BAY_CAR + 2.4).is_none_or(|h| car_hit(h.point)); // + soft props (chain-link fences); parked / traffic cars do not count
                        let (ra, rb) = (road(1.0), road(-1.0));
                        let ok = |sd: f32| open(sd) && all(sd);
                        let pick = match (ok(1.0), ok(-1.0)) { (true, true) => Some(if rb >= ra + 2 { -1.0 } else if ra >= rb + 2 { 1.0 } else { side }), (true, false) => Some(1.0), (false, true) => Some(-1.0), _ => None };
                        let pick = pick.filter(|sd| { let (me, other) = if *sd > 0.0 { (ra, rb) } else { (rb, ra) }; !(me == 0 && other >= 3) });
                        match pick {
                            Some(sd) => { if sd != side && once151(key) { log::info!("bayside151: bay at ({:.1},{:.1},{:.1}) side {sd} (old {side}) road {ra}/{rb} rayall {}/{}", p.x, p.y, p.z, all(1.0), all(-1.0)); } sd }
                            None => { log::info!("bayside151: bay at ({:.1},{:.1},{:.1}) skipped (old side {side}) road {ra}/{rb} open {}/{} rayall {}/{}", p.x, p.y, p.z, open(1.0), open(-1.0), all(1.0), all(-1.0)); self.lot_bad.insert(key); self.lot_log[3] += 1; continue }
                        }
                    } else { side };
                    let face = -n * side;
                    (p + n * side * BAY_CAR, face.x.atan2(face.z))
                } else { (p, yaw) };
                if propgap141_on() && (crate::props_dyn::near_prop141(p, 2.8) || wreck_near141(p, 2.8)) { self.lot_bad.insert(key); self.gap141 += 1; log::info!("crowd141 propgap141: bay at ({:.1},{:.1},{:.1}) skipped (prop {} wreck {})", p.x, p.y, p.z, crate::props_dyn::near_prop141(p, 2.8), wreck_near141(p, 2.8)); continue; } // crowd141 #217: wreck / rubble in the bay
                let Some(g) = physics.raycast_static(p + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0) else { self.lot_log[3] += 1; continue };
                if g.normal.y < 0.95 || (g.point.y - p.y).abs() > 1.5 { self.lot_bad.insert(key); self.lot_log[3] += 1; continue; } // crowd141 v3: vs the spot height
                let base = g.point;
                if physics.raycast_static(base + Vec3::Y * 1.5, Vec3::Y, 30.0).is_some() { self.lot_bad.insert(key); self.lot_log[3] += 1; continue; } // roof / indoor garage
                let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
                let right = Vec3::new(-fwd.z, 0.0, fwd.x);
                let body = [(base + Vec3::Y * 0.8 - fwd * 2.7, fwd, 5.4), (base + Vec3::Y * 0.8 - right * 1.1, right, 2.2),
                    (base + Vec3::Y * 0.8 - fwd * 2.4 - right * 1.0, fwd, 4.8), (base + Vec3::Y * 0.8 - fwd * 2.4 + right * 1.0, fwd, 4.8)];
                if body.iter().any(|&(o, d, l)| physics.raycast_static(o, d, l).is_some()) { self.lot_bad.insert(key); self.lot_log[3] += 1; continue; }
                let busy = boxes.iter().any(|b| b.0.with_y(0.0).distance(base.with_y(0.0)) < LOT_W - 0.2)
                    || cars.iter().any(|c| c.with_y(0.0).distance(base.with_y(0.0)) < 7.0)
                    || peds.iter().any(|c| c.with_y(0.0).distance(base.with_y(0.0)) < 3.0)
                    || focus.with_y(0.0).distance(base.with_y(0.0)) < 6.0;
                if busy { self.lot_log[4] += 1; continue; }
                if lotfoot142_on() && let Some(why) = foot142(physics, base, yaw) { // car142 #231
                    log::info!("car142 lotfoot142: lot spot ({:.1},{:.1},{:.1}) yaw {:.0} skipped: {why}", base.x, base.y, base.z, yaw.to_degrees());
                    self.lot_bad.insert(key); self.foot142[if why.starts_with("prop") { 0 } else { 1 }] += 1; continue;
                }
                if !hidden(physics, base) && !std::env::var("STILWATER_LOT141_QA").is_ok_and(|v| v.trim() == "1") { self.lot_log[5] += 1; continue; } // crowd141: QA may spawn in view
                let n = civ.len().max(1);
                let Some(&&(name, car, params)) = civ.get(mix(key ^ 0x5EED_CA75) as usize % n).or(civ.first()) else { break };
                if let Some(id) = drive.park(physics, name, car, params, base, yaw) {
                    log::info!("crowd141 lot parked: {name} at ({:.1},{:.1},{:.1}) yaw {:.0} deg", base.x, base.y, base.z, yaw.to_degrees());
                    self.lot_owned.push((key, id, base));
                    if lotfoot142_on() && let Some(v) = physics.vehicle(id) { self.watch142.push((id, 0.0, v.sim.position, key, true)); } // car142 #231
                    self.lot_log[1] += 1;
                    self.stats[0] += 1;
                    lot_done = true;
                }
                break;
            }
        }
        if !lot_done && variety && self.owned.len() < if lot141_on() { CURB141_MAX } else if crate::traffic::crowd118_on() { 20 } else { MAX_CARS } && !types.is_empty() && !self.spots.is_empty() { // crowd141: curb cap
            let occ = Self::occupancy(hour);
            let c = cell(focus);
            let r = (SPAWN_MAX / CELL).ceil() as i32;
            let mut cand: Vec<(f32, u32)> = Vec::new();
            for dx in -r..=r { for dz in -r..=r {
                let Some(v) = self.grid.get(&(c.0 + dx, c.1 + dz)) else { continue };
                for &i in v {
                    if self.used.contains(&i) || hash(i) >= occ { continue; }
                    let s = &self.spots[i as usize];
                    let d = s.pos.with_y(0.0).distance(focus.with_y(0.0));
                    if (SPAWN_MIN..SPAWN_MAX).contains(&d) && (s.pos.y - focus.y).abs() < 25.0 { cand.push((d, i)); }
                }
            } }
            cand.sort_by(|a, b| a.0.total_cmp(&b.0));
            let masks = &traffic.director.masks;
            let boxes = physics.vehicle_boxes();
            let cars: Vec<Vec3> = traffic.positions().into_iter().map(|c| c.0).collect();
            let peds = &traffic.director.obstacles;
            for (_, i) in cand.into_iter().take(10) {
                let s = self.spots[i as usize];
                // the curb: first non-asphalt cell going out from the lane centre (traffic road mask)
                let mut curb = None;
                let mut unknown = false;
                let mut k = 1.5f32;
                while k <= 7.0 {
                    match masks.surface(s.pos + s.out * k, 1.5) {
                        None => { unknown = true; break; }
                        Some(Some(stilwater_traffic2::Surface::Road)) => {}
                        Some(Some(_)) => { curb = Some(k); break; }
                        Some(None) => { curb = Some(k); break; } // no floor (drop / water edge)
                    }
                    k += 0.25;
                }
                if unknown { continue; } // mask not loaded yet: try later
                // crowd23: retail streets have NO parking strip: the outer lane centre is 2.75-3.25 m from the curb
                // (2301 scans: RRRRRR|WWW, lane y 1 m above asphalt). Car centre 1.0 m inside the curb but at least
                // CAR_MIN_OFF off the lane centre so moving AI cars (half width ~1 m, no look-ahead for parked boxes) pass.
                let beyond = curb.map(|c| masks.surface(s.pos + s.out * (c + 0.5), 2.0));
                if self.stats[2] < 12 && !curb.is_some_and(|c| c >= CURB_MIN) {
                    let scan: String = (0..=22).map(|k| match masks.surface(s.pos + s.out * (1.5 + k as f32 * 0.25), 1.5) { Some(Some(stilwater_traffic2::Surface::Road)) => 'R', Some(Some(stilwater_traffic2::Surface::Walk)) => 'W', Some(Some(_)) => 'Y', Some(None) => '_', None => '?' }).collect();
                    let scan2: String = (0..=22).map(|k| match masks.surface(s.pos - s.out * (1.5 + k as f32 * 0.25), 1.5) { Some(Some(stilwater_traffic2::Surface::Road)) => 'R', Some(Some(stilwater_traffic2::Surface::Walk)) => 'W', Some(Some(_)) => 'Y', Some(None) => '_', None => '?' }).collect();
                    log::info!("crowd22 parked reject spot {i} lane ({:.1},{:.1},{:.1}) out ({:.2},{:.2}) curb {curb:?} scan out {scan} in {scan2}", s.pos.x, s.pos.y, s.pos.z, s.out.x, s.out.z);
                }
                let Some(off) = curb.filter(|c| *c >= CURB_MIN).map(|c| (c - CURB_GAP).max(CAR_MIN_OFF)) else { self.used.insert(i); self.stats[2] += 1; continue };
                if !matches!(beyond, Some(Some(Some(stilwater_traffic2::Surface::Walk | stilwater_traffic2::Surface::Yard)))) {
                    self.used.insert(i); self.stats[2] += 1; continue; // no sidewalk / grass beyond (drop, wall)
                }
                let s = Spot { pos: s.pos + s.out * off, ..s };
                let Some(g) = physics.raycast_static(s.pos + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0) else { self.stats[3] += 1; continue };
                if g.normal.y < 0.92 || (g.point.y - s.pos.y).abs() > 1.2 { self.used.insert(i); self.stats[3] += 1; continue; }
                let base = g.point;
                if physics.raycast_static(base + Vec3::Y * 1.5, Vec3::Y, 30.0).is_some() { self.used.insert(i); self.stats[4] += 1; continue; } // roof / bridge / indoor
                let fwd = Vec3::new(s.yaw.sin(), 0.0, s.yaw.cos());
                let right = Vec3::new(-fwd.z, 0.0, fwd.x);
                let body = [(base + Vec3::Y * 0.8 - fwd * 2.7, fwd, 5.4), (base + Vec3::Y * 0.8 - right * 1.1, right, 2.2),
                    (base + Vec3::Y * 0.8 - fwd * 2.4 - right * 1.0, fwd, 4.8), (base + Vec3::Y * 0.8 - fwd * 2.4 + right * 1.0, fwd, 4.8)];
                if body.iter().any(|&(o, d, l)| physics.raycast_static(o, d, l).is_some()) { self.used.insert(i); self.stats[5] += 1; continue; } // post, hydrant, wall
                let busy = boxes.iter().any(|b| b.0.with_y(0.0).distance(base.with_y(0.0)) < 6.0)
                    || cars.iter().any(|p| p.with_y(0.0).distance(base.with_y(0.0)) < 7.0)
                    || peds.iter().any(|p| p.with_y(0.0).distance(base.with_y(0.0)) < 3.5)
                    || focus.with_y(0.0).distance(base.with_y(0.0)) < 6.0;
                if busy { self.stats[6] += 1; continue; }
                if lotfoot142_on() && let Some(why) = foot142(physics, base, s.yaw) { // car142 #231
                    log::info!("car142 lotfoot142: curb spot ({:.1},{:.1},{:.1}) skipped: {why}", base.x, base.y, base.z);
                    self.used.insert(i); self.foot142[if why.starts_with("prop") { 0 } else { 1 }] += 1; continue;
                }
                if !hidden(physics, base) { self.stats[7] += 1; continue; }
                // crowd24: well-mixed pick, skipping models already parked within 25 m (no row of clones)
                let civ: Vec<_> = types.iter().filter(|t| !is_cab(t.0)).collect();
                // cars53 (U2): the spot hash picks SR2 or SR1 by the same share as traffic (sr2_cars::share), so
                // the curbs carry both games' cars (old: uniform over all loaded types, SR2 types load first).
                let civ: Vec<_> = if crate::sr2_cars::on() && crate::sr2_cars::carmix53_on() {
                    let mut want2 = (mix(i ^ 0x0C42_5353) & 0xFFFF) as f32 / 65536.0 < crate::sr2_cars::share();
                    if mix118_on() { // mix118: keep the parked cars that are out now at the share (user s117 log: 43 SR2 : 24 SR1 spots)
                        let n2 = self.owned.iter().filter(|(sj, _)| self.models.get(sj).is_some_and(|m| crate::sr2_cars::looks2_118(m))).count() as f32; // by look
                        let n = self.owned.len() as f32;
                        let dev = n2 - crate::sr2_cars::share() * n;
                        if dev > 0.5 { want2 = false; } else if dev < -0.5 { want2 = true; }
                    }
                    let mut pool: Vec<_> = civ.iter().copied().filter(|t| crate::sr2_cars::is_sr2(t.0) == want2).collect();
                    if mix118_on() { // mix118: SR1-looking = SR1-only types; SR2-looking = SR2 models, 1 in 5 spots (GUESSED) an SR1 type SR2 also has
                        let take_b = want2 && (mix(i ^ 0x0B11_8118) & 0xFFFF) as f32 / 65536.0 < 0.2;
                        let p2: Vec<_> = civ.iter().copied().filter(|t| if want2 { if take_b { crate::sr2_cars::shared118(t.0) } else { crate::sr2_cars::is_sr2(t.0) } } else { !crate::sr2_cars::looks2_118(t.0) }).collect();
                        if !p2.is_empty() { pool = p2; }
                    }
                    if pool.is_empty() && !want2 && traffic.loading() { self.stats[7] += 1; continue; } // cars53: SR1 types still loading - try later
                    if pool.is_empty() { civ } else { pool }
                } else { civ };
                let near: Vec<&str> = self.owned.iter().filter(|(sj, _)| self.spots[*sj as usize].pos.distance(s.pos) < 25.0)
                    .filter_map(|(sj, _)| self.models.get(sj).map(|m| m.as_str())).collect();
                let n = civ.len().max(1);
                let start = mix(i ^ 0x5EED_CA75) as usize % n;
                let pick = (0..n).map(|k| civ.get((start + k) % n)).find(|t| t.is_some_and(|t| !near.contains(&t.0))).flatten()
                    .or(civ.get(start)).copied().or(types.first());
                let Some(&(name, car, params)) = pick else { break };
                if let Some(id) = drive.park(physics, name, car, params, base, s.yaw) {
                    log::info!("crowd22 parked: {name} at ({:.1},{:.1},{:.1}) yaw {:.0} deg, {:.1} m from the lane", base.x, base.y, base.z, s.yaw.to_degrees(), off);
                    self.owned.push((i, id));
                    if lotfoot142_on() && let Some(v) = physics.vehicle(id) { self.watch142.push((id, 0.0, v.sim.position, i, false)); } // car142 #231
                    self.models.insert(i, name.to_string()); // crowd24
                    self.used.insert(i);
                    self.stats[0] += 1;
                }
                break;
            }
        }
        let ms = t0.elapsed().as_secs_f32() * 1000.0;
        crate::perf15::sub("parked", ms);
        if self.log_t > 5.0 {
            self.log_t = 0.0;
            let st = self.stats;
            log::info!("crowd22 parked: {} cars (spots {} near-used {}), spawned {} despawned {}, rejects mask {} ground {} roof {} box {} busy {} seen {}, tick {:.2} ms",
                self.owned.len(), self.spots.len(), self.used.len(), st[0], st[1], st[2], st[3], st[4], st[5], st[6], st[7], ms);
            if lot141_on() { // crowd141
                let tex: Vec<String> = { let m = &traffic.director.masks; [Vec3::X, Vec3::Z, -Vec3::X, -Vec3::Z].iter().map(|d| format!("{:?}", m.texture(focus + *d * 15.0))).collect() };
                log::info!("crowd141 lot: prop/wreck-skipped bays {} settle {:.1} s", self.gap141, self.settle141); // crowd141 #217
                log::info!("car142 lotfoot142: footprint rejects prop {} ray {}, safety despawns {}", self.foot142[0], self.foot142[1], self.foot142[2]); // car142 #231
                log::info!("crowd141 lot: {} lot cars, {} curb cars, cands {} spawned {} rej lane/mask {} ground/roof/box {} busy {} seen {}, tex+-15m {:?}",
                    self.lot_owned.len(), self.owned.len(), self.lot_log[0], self.lot_log[1], self.lot_log[2], self.lot_log[3], self.lot_log[4], self.lot_log[5], tex);
            }
        }
    }

    /// mix118 (#22): what the player SEES - every traffic + parked car in the camera view (<= 160 m), with its model,
    /// source game + source file (SR1 = '<name>.car_xbox2' from the SR1 vpp_xbox2 packs, SR2 = 'sr2:' model from the SR2
    /// str2 packs), distance, occluded (static ray), screen x/y (-1..1). Every 5 s, every N s with STILWATER_MIX118_LOG=N.
    fn view118(&mut self, dt: f32, view: Option<(Vec3, Vec3, f32, f32)>, _drive: &Drive, traffic: &crate::traffic::TrafficRuntime, physics: &PhysicsWorld) {
        static T: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
        static EVERY: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
        let every = *EVERY.get_or_init(|| std::env::var("STILWATER_MIX118_LOG").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.0).unwrap_or(5.0)); // secs
        let Ok(mut t) = T.lock() else { return };
        *t += dt;
        if *t < every { return; }
        *t = 0.0;
        let Some((eye, fwd, hh, hv)) = view else { return };
        let f = fwd.normalize_or_zero();
        let r = f.cross(Vec3::Y).normalize_or_zero();
        let u = r.cross(f);
        let mut list: Vec<(f32, String)> = Vec::new();
        let mut n = [[0u32; 2]; 2]; // [traffic|parked][SR1|SR2], visible only
        let (mut look1, mut look2) = (0u32, 0u32); // visible, by look (SR1-only vs SR2 model / SR1 type SR2 also has)
        let mut look = |kind: usize, name: &str, p: Vec3| {
            if crate::traffic::special34(name) { return; }
            let to = p + Vec3::Y * 0.8 - eye;
            let d = to.length();
            let z = to.dot(f);
            if z <= 0.5 || d > 160.0 { return; }
            let sx = to.dot(r) / z / hh.tan();
            let sy = to.dot(u) / z / hv.tan();
            if sx.abs() > 1.05 || sy.abs() > 1.05 { return; }
            let occ = physics.raycast_static(eye, to / d, (d - 2.5).max(0.1)).is_some();
            let g2 = crate::sr2_cars::is_sr2(name);
            if !occ { n[kind][g2 as usize] += 1; if crate::sr2_cars::shared118(name) || g2 { look2 += 1 } else { look1 += 1 } }
            let src = if g2 { format!("SR2 str2 model {}", name.trim_start_matches(crate::sr2_cars::PREFIX)) } else if crate::sr2_cars::shared118(name) { format!("SR1 vpp {name}.car_xbox2, SR2 has this car too") } else { format!("SR1 vpp {name}.car_xbox2, SR1-only") };
            list.push((d, format!("{} {} [{}] d {:.0} m scr ({:+.2},{:+.2}){}", if kind == 0 { "traffic" } else { "parked" }, name, src, d, sx, sy, if occ { " OCCLUDED" } else { "" })));
        };
        for c in &traffic.director.cars { look(0, &c.resource, c.position()); }
        for (sj, _) in &self.owned { if let (Some(m), Some(s)) = (self.models.get(sj), self.spots.get(*sj as usize)) { look(1, m, s.pos); } }
        list.sort_by(|a, b| a.0.total_cmp(&b.0));
        log::info!("mix118 view: visible traffic SR1 {} SR2 {} | parked SR1 {} SR2 {} | total SR1 {} SR2 {} | looks SR1 {} SR2 {} (in frustum incl. occluded {}) cam ({:.1},{:.1},{:.1})",
            n[0][0], n[0][1], n[1][0], n[1][1], n[0][0] + n[1][0], n[0][1] + n[1][1], look1, look2, list.len(), eye.x, eye.y, eye.z);
        for (_, l) in &list { log::info!("mix118 view car: {l}"); }
    }

    /// Positions of the parked cars (QA / logs).
    #[allow(dead_code)]
    pub fn count(&self) -> usize { self.owned.len() }
}
