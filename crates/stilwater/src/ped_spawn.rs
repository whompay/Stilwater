// SPDX-License-Identifier: Apache-2.0
//! spawn20: ambient ped SPAWN point selection (who may appear where).
//!
//! Retail ambient peds appear only on the pedestrian navmesh, on paved walkable
//! ground, out of the player's sight. The s19 crowd fell back to a raw collision
//! raycast (`peds::find_spawn`) whenever the ped navmesh was not loaded yet, so
//! the whole first fill landed on whatever collision was under the ring: the sea
//! floor at the beach (user s20 shot -494 2 1251), roads, roofs, inside houses.
//!
//! Rules here (all ON by default):
//! 1. With the ped navmesh enabled, never spawn before it covers the spot (no raycast fallback).
//! 2. Every candidate is classified: water (feet under the water surface), road, indoor
//!    (ceiling overhead + walls around), roof/ledge (drops on most sides), off the ped mesh.
//!    Anything but `Ok` is rejected.
//! 3. Top-ups (not the first fill) must not pop in where the camera can see them: inside the
//!    view cone up to `POPIN_RANGE` with a clear line of sight = rejected.
//! 4. Metrics: `spawn20 SPAWNS` every 10 s (accepted / rejected by reason) and `spawn20 LIVE`
//!    (where the live crowd stands: % water / road / indoor / roof) - target 0 %.
//! `STILWATER_SPAWN20=0` = old behaviour (A/B).

use crate::ped_nav::{Ground, PedNav};
use crate::peds::{RayWorld, Rng, WET, find_spawn, wet_depth};
use glam::Vec3;
use std::sync::Mutex;

/// peds34: the retail sidewalk graph (bbcity section 2) - spawns + routes. // peds34
pub(crate) mod sidewalk;

/// Candidate verdicts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Ok,
    Water,
    Road,
    Indoor,
    Roof,
    OffMesh,
    Popin,
}
const NV: usize = 7;
const NAMES: [&str; NV] = ["ok", "water", "road", "indoor", "roof", "offmesh", "popin"];

/// Camera sight test range for top-up spawns (m).
const POPIN_RANGE: f32 = 140.0;
const W_POP_FAR: f32 = 85.0; // peds28
/// Horizontal view cone (cos of half angle) for the pop-in test; wider than the 16:9 fov.
const POPIN_COS: f32 = 0.45;

fn dbg() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPAWN20_DBG").is_ok_and(|v| !v.is_empty() && v != "0"))
}

pub(crate) fn enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPAWN20").map_or(true, |v| v != "0"))
}

struct Stats {
    cand: [u64; NV],
    waits: u64,
    /// crowd21: leisure (grass / sand) spots accepted / tried.
    leisure: (u64, u64),
    t: f32,
    live_t: f32,
}
/// Candidate checks allowed per frame (each = 1 spawn_point search + ~13 rays); reset by `audit`.
const FRAME_CHECKS: u32 = 12;
static BUDGET: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(FRAME_CHECKS);
static STATS: Mutex<Stats> = Mutex::new(Stats { cand: [0; NV], waits: 0, leisure: (0, 0), t: 0.0, live_t: 0.0 });

/// Classify a spawn spot / standing ped (feet position).
pub(crate) fn classify(w: &impl RayWorld, nav: Option<&PedNav>, water: Option<&dyn Fn(f32, f32) -> Option<f32>>, feet: Vec3) -> Verdict {
    if wet_depth(w, water, feet) > WET {
        return Verdict::Water;
    }
    // The retail ped navmesh at the beach (-494 2 1251) lies ON the sea surface (mesh y -6.0 =
    // water -6.02) over a sea floor 1.5-10 m deeper: the feet look dry, the collision floor is not.
    let wh = water.and_then(|f| f(feet.x, feet.z));
    // Floor from 2 m above: the ped mesh often lies 0.2-0.6 m UNDER raised sidewalk collision
    // (church: a ray from feet+0.5 started inside the curb and missed it -> false 'off mesh').
    let floor = w.ground(feet + Vec3::Y * 2.0, Vec3::NEG_Y, 42.0).map(|h| h.point.y); // world122 PEDGND122
    if let Some(h) = wh && floor.is_none_or(|f| h - f > WET) {
        return Verdict::Water;
    }
    // Mesh floating > 1 m over the collision floor (or nothing below): not a real walk surface.
    if floor.is_none_or(|f| feet.y - f > 1.0) {
        return Verdict::OffMesh;
    }
    let feet = Vec3::new(feet.x, floor.unwrap_or(feet.y), feet.z); // tests below from the real surface
    if let Some(n) = nav {
        if n.locate_ped(feet, 1.5).is_none() {
            return Verdict::OffMesh;
        }
        // crowd21: the lane-band heuristic (is_road) only counts where the collision class does not
        // say sidewalk / grass (beach park path + lawn were flagged 'road' 17-42 % by is_road alone).
        let g = n.ground_at(feet);
        if g == Some(Ground::Road) || (n.is_road(feet) && !matches!(g, Some(Ground::Walk) | Some(Ground::Yard))) {
            return Verdict::Road;
        }
    }
    // Indoor: something overhead AND walls on at least 3 of 4 sides.
    let up = w.ray(feet + Vec3::Y * 0.3, Vec3::Y, 12.0).is_some();
    if up {
        let walls = (0..4)
            .filter(|i| {
                let a = *i as f32 * std::f32::consts::FRAC_PI_2 + 0.4;
                w.ray(feet + Vec3::Y * 1.2, Vec3::new(a.sin(), 0.0, a.cos()), 12.0).is_some()
            })
            .count();
        if walls >= 3 {
            return Verdict::Indoor;
        }
    }
    // Roof / ledge: the ground drops away (> 2.5 m) on most sides 4 m out.
    let drops = (0..8)
        .filter(|i| {
            let a = *i as f32 * std::f32::consts::FRAC_PI_4;
            let p = feet + Vec3::new(a.sin() * 4.0, 1.0, a.cos() * 4.0);
            w.ground(p, Vec3::NEG_Y, 4.5).is_none() // world122 PEDGND122
        })
        .count();
    if drops >= 4 {
        if dbg() {
            let d: Vec<String> = (0..8)
                .map(|i| {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4;
                    let p = feet + Vec3::new(a.sin() * 4.0, 1.0, a.cos() * 4.0);
                    w.ground(p, Vec3::NEG_Y, 30.0).map_or("-".into(), |h| format!("{:.1}", h.point.y - feet.y)) // world122 PEDGND122
                })
                .collect();
            log::info!("spawn20 DBG roof ({:.1},{:.2},{:.1}) drops {drops} dy [{}]", feet.x, feet.y, feet.z, d.join(" "));
        }
        return Verdict::Roof;
    }
    Verdict::Ok
}

/// True when the camera would see a ped standing at `feet` (pop-in).
fn visible(w: &impl RayWorld, (cam, fwd): (Vec3, Vec3), feet: Vec3) -> bool {
    let to = Vec3::new(feet.x - cam.x, 0.0, feet.z - cam.z);
    let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    // peds28: beyond W_POP_FAR m a new walker is a few pixels tall in the haze (retail streams walkers in
    // far down the street the same way) - allowed in view so the far sidewalks fill. STILWATER_PEDS28=0 = old.
    if crate::peds::peds28_wide() && to.length() > if crate::peds::crowd118() { 80.0 } else { W_POP_FAR } { // crowd118: retail forward spawn circle 80 m (0x82089400, VERIFIED)
        return false;
    }
    if to.length() > POPIN_RANGE || f == Vec3::ZERO || to.normalize_or_zero().dot(f) < POPIN_COS {
        return false;
    }
    // Visible if the head or the chest is in clear line of sight.
    [1.7f32, 1.0].iter().any(|h| {
        let t = feet + Vec3::Y * *h;
        let d = t - cam;
        let len = d.length();
        len < 0.5 || w.ray(cam, d / len, len - 0.4).is_none()
    })
}

/// spawn20: pick a spawn spot. `nav_wanted` = the ped navmesh is enabled (even if not loaded yet).
/// `view` = camera (pos, forward) for top-ups (None on the first fill: game start / teleport).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pick(
    w: &impl RayWorld,
    nav: Option<&PedNav>,
    nav_wanted: bool,
    water: Option<&dyn Fn(f32, f32) -> Option<f32>>,
    at: Vec3,
    rng: &mut Rng,
    ring: (f32, f32),
    view: Option<(Vec3, Vec3)>,
    avoid: &[Vec3],
) -> Option<Vec3> {
    if !enabled() {
        let s = match nav {
            Some(n) => n.spawn_point(at, rng, ring, view, avoid),
            None => find_spawn(w, at, rng, ring, view, avoid),
        };
        return s.filter(|f| wet_depth(w, water, *f) <= WET);
    }
    use std::sync::atomic::Ordering::Relaxed;
    let mut st = STATS.lock().ok();
    // peds34: retail spawns ONLY on sidewalk-graph edge strips (sub_8240E538), never on the FPBB navmesh
    // (which also covers lots, construction sites, lawns, graveyards). STILWATER_PEDS34=0 = old.
    if let Some(sw) = sidewalk::get() {
        for _ in 0..3 {
            if !cfg!(test) && BUDGET.load(Relaxed) == 0 { // peds38: unit tests call Crowd::tick without audit() (budget never reset; tests share it in parallel)
                return None;
            }
            BUDGET.fetch_sub(1, Relaxed);
            let feet = sw.spawn_point(at, rng, ring, avoid)?;
            let mut v = Verdict::Ok;
            if wet_depth(w, water, feet) > WET {
                v = Verdict::Water;
            } else if let Some(vw) = view && visible(w, vw, feet) {
                v = Verdict::Popin;
            }
            // collision floor within 2 m of the graph height (not resident yet / under a bridge deck -> wait)
            let snapped = if v == Verdict::Ok {
                let h = w.ground(feet + Vec3::Y * 2.0, Vec3::NEG_Y, 4.0).filter(|h| h.normal.y.abs() >= 0.7 && !crate::peds::wall_top38(w, h.point, h.point.y)); // peds38: never onto a wall top beside the strip // world122 PEDGND122
                if h.is_none() { v = Verdict::OffMesh; }
                h.map(|h| Vec3::new(feet.x, h.point.y, feet.z))
            } else {
                None
            };
            if let Some(s) = st.as_mut() {
                s.cand[v as usize] += 1;
            }
            if v == Verdict::Ok {
                return snapped;
            }
        }
        return None;
    }
    for _ in 0..3 {
        // Per-frame cost cap (the spawn loop calls pick up to 3x target times per frame).
        if !cfg!(test) && BUDGET.load(Relaxed) == 0 { // peds38: unit tests call Crowd::tick without audit() (budget never reset; tests share it in parallel)
            return None;
        }
        BUDGET.fetch_sub(1, Relaxed);
        let spot = match nav {
            Some(n) => n.spawn_point(at, rng, ring, view, avoid),
            None if nav_wanted => {
                // Rule 1: ped navmesh not loaded yet -> nobody appears (was: raycast onto any collision).
                if let Some(s) = st.as_mut() {
                    s.waits += 1;
                }
                return None;
            }
            None => find_spawn(w, at, rng, ring, view, avoid),
        };
        let feet = spot?;
        let mut v = classify(w, nav, water, feet);
        if v == Verdict::Ok && let Some(vw) = view && visible(w, vw, feet) {
            v = Verdict::Popin;
        }
        if let Some(s) = st.as_mut() {
            s.cand[v as usize] += 1;
            if dbg() && matches!(v, Verdict::Indoor | Verdict::OffMesh) && s.cand[v as usize] % 15 == 1 {
                let floor = w.ground(feet + Vec3::Y * 2.0, Vec3::NEG_Y, 42.0).map(|h| h.point.y); // world122 PEDGND122
                let up = w.ray(feet + Vec3::Y * 0.3, Vec3::Y, 12.0).map(|h| h.distance);
                log::info!("spawn20 DBG reject {v:?} ({:.1},{:.2},{:.1}) floor {floor:?} up {up:?} ground {:?}", feet.x, feet.y, feet.z, nav.and_then(|n| n.ground_at(feet)));
            }
        }
        if v == Verdict::Ok {
            // world32: spawn ON the collision floor (u3: ped sunk to the shoulders = nav mesh 1.3 m under
            // the sidewalk collision; floating = mesh above it). No walkable floor yet -> no spawn (deferred).
            return snap_feet(w, feet);
        }
    }
    None
}

/// world32: `STILWATER_PEDGROUND32=0` = old (spawn at the raw nav mesh height).
pub(crate) fn ground32() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PEDGROUND32").map_or(true, |v| v != "0"))
}

/// world32: snap a spawn spot to the walkable collision floor (ray from 2 m above down to 2 m below).
/// None = no resident walkable collision there yet (the spawn waits instead of landing in/over the ground).
pub(crate) fn snap_feet(w: &impl RayWorld, feet: Vec3) -> Option<Vec3> {
    if !ground32() {
        return Some(feet);
    }
    let h = w.ground(feet + Vec3::Y * 2.0, Vec3::NEG_Y, 4.0)?; // world122 PEDGND122
    if h.normal.y.abs() < 0.7 {
        return None;
    }
    let dy = h.point.y - feet.y;
    if dy.abs() > 0.05 {
        log::debug!("world32 SPAWN snap {:.2} at ({:.1},{:.1})", dy, feet.x, feet.z);
        SNAPS.lock().map(|mut s| { s.0 += 1; if dy > 0.0 { s.1 += 1 } else { s.2 += 1 }; s.3 = s.3.max(dy.abs()) }).ok();
    }
    Some(Vec3::new(feet.x, h.point.y, feet.z))
}
/// world32: (snapped, up = was under the floor, down = was floating, max |dy|).
pub(crate) static SNAPS: Mutex<(u32, u32, u32, f32)> = Mutex::new((0, 0, 0, 0.0));

/// spawn20: metrics, once per frame from `Peds::update` (cheap: one classify pass every 5 s).
pub(crate) fn audit(dt: f32, w: &impl RayWorld, nav: Option<&PedNav>, water: Option<&dyn Fn(f32, f32) -> Option<f32>>, peds: &[Vec3]) {
    BUDGET.store(if crate::peds::crowd118() { FRAME_CHECKS * 2 } else { FRAME_CHECKS }, std::sync::atomic::Ordering::Relaxed); // crowd118: 24 checks/frame
    let Ok(mut s) = STATS.lock() else { return };
    s.t += dt;
    s.live_t += dt;
    if s.t >= 10.0 {
        s.t = 0.0;
        let tot: u64 = s.cand.iter().sum();
        let parts: Vec<String> = (0..NV).map(|i| format!("{} {}", NAMES[i], s.cand[i])).collect();
        log::info!("spawn20 SPAWNS candidates {tot}: {} | nav-wait {} | crowd21 leisure ok {} of {} (cumulative)", parts.join(" "), s.waits, s.leisure.0, s.leisure.1);
        if let Ok(k) = SNAPS.lock() {
            log::info!("world32 SPAWN snaps {} (up from under the floor {}, down from the air {}, max {:.2} m)", k.0, k.1, k.2, k.3);
        }
    }
    if s.live_t >= 5.0 && !peds.is_empty() {
        s.live_t = 0.0;
        drop(s);
        let mut c = [0usize; NV];
        let mut xwalk = 0usize;
        for p in peds {
            let mut v = classify(w, nav, water, *p);
            // A ped on a crosswalk is where it should be: only road OFF the crosswalk counts as bad.
            if v == Verdict::Road && nav.is_some_and(|n| n.truth_at(*p) == 1) {
                xwalk += 1;
                v = Verdict::Ok;
            }
            c[v as usize] += 1;
            if dbg() {
                let wh = water.and_then(|f| f(p.x, p.z));
                let floor = w.ground(*p + Vec3::Y * 1.0, Vec3::NEG_Y, 30.0).map(|h| h.point.y); // world122 PEDGND122
                let mesh = nav.and_then(|n| n.locate_ped(*p, 3.0)).map(|(_, y)| y);
                let g = nav.and_then(|n| n.ground_at(*p));
                log::info!("spawn20 DBG ped ({:.1},{:.2},{:.1}) {v:?} water {wh:?} floor {floor:?} mesh {mesh:?} ground {g:?}", p.x, p.y, p.z);
            }
        }
        // world32: feet vs the collision floor right under them (u3: sunk to the shoulders / floating).
        let (mut sunk, mut air, mut worst) = (0usize, 0usize, 0.0f32);
        for p in peds {
            if let Some(h) = w.ground(*p + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0) { // world122 PEDGND122
                let dy = h.point.y - p.y;
                if dy > 0.25 { sunk += 1; }
                if dy < -0.25 && dy > -4.0 { air += 1; }
                if dy.abs() > worst.abs() && dy > -4.0 { worst = dy; }
            }
        }
        log::info!("world32 LIVE ground peds {}: sunk {sunk} floating {air} worst {worst:.2} m", peds.len());
        // peds34: live peds ON a retail sidewalk strip / node quad (the authored ped walk areas). Logged with
        // PEDS34=0 too (graph still loaded) = the before/after number. off = standing anywhere else.
        if let Some(sw) = sidewalk::graph() {
            let calm: Vec<Vec3> = crate::peds::CALM34.lock().map(|g| g.clone()).unwrap_or_default();
            let peds: &[Vec3] = if calm.is_empty() { peds } else { &calm }; // calm walkers only (fleeing peds run anywhere)
            let mut off = Vec::new();
            let on_n = peds.iter().filter(|p| { let o = sw.on_strip(**p, 2.5); if !o { off.push(**p); } o }).count();
            let near = off.iter().filter(|p| sw.nearest_edge(**p, 4.0).is_some()).count();
            let far: Vec<String> = off.iter().filter(|p| sw.nearest_edge(**p, 4.0).is_none()).take(if std::env::var("STILWATER_PEDS34_DBG").is_ok() { 80 } else { 6 }).map(|p| format!("({:.0},{:.1},{:.0})", p.x, p.y, p.z)).collect();
            { // fix144b (#227): peds ON a traffic lane (< 1.6 m from its centre line) / at its edge (1.6-3.2 m), calm walkers by the strip they follow
                let all_v: Vec<Vec3> = crate::peds::PED_POS.lock().map(|g| g.clone()).unwrap_or_default();
                let all: &[Vec3] = &all_v;
                let band = |v: &[Vec3]| { let (mut a, mut b) = (0, 0); for p in v { match sidewalk::lane144(*p) { Some((d, _)) if d < 1.6 => a += 1, Some(_) => b += 1, None => {} } } (a, b) };
                let (ca, cb) = band(peds);
                let (aa, ab) = band(all);
                let (mut cross, mut along, mut nostrip) = (0usize, 0usize, 0usize);
                let mut ex: Vec<String> = Vec::new();
                for p in peds {
                    let Some((d, ld)) = sidewalk::lane144(*p) else { continue };
                    if d > 1.6 { continue; }
                    match sw.nearest_edge(*p, 4.0) {
                        None => nostrip += 1,
                        Some((e, _, _)) => {
                            let ed = &sw.edges[e];
                            if sw.edge_dir144(e).dot(ld).abs() > 0.8 { along += 1; if ex.len() < 8 { ex.push(format!("e{e}({:.0},{:.0} len {:.0} road {} par {} lane {})", p.x, p.z, ed.len, ed.road140, ed.par143, ed.lane)); } } else { cross += 1; }
                        }
                    }
                }
                log::info!("along144 LIVE calm {}: ON a lane {ca} (crossing {cross} ALONG {along} no strip {nostrip}) lane edge {cb} | all peds {}: ON a lane {aa} lane edge {ab} | along143={} {}", peds.len(), all.len(), sidewalk::along143_on(), ex.join(" "));
            }
            log::info!("peds34 LIVE peds {}: on sidewalk {on_n} ({:.0}%) | off but <4 m from a strip {near} | far off {} {} active={}", peds.len(), 100.0 * on_n as f32 / peds.len() as f32, off.len() - near, far.join(" "), sidewalk::on());
        }
        let n = peds.len() as f32;
        let pc = |v: Verdict| 100.0 * c[v as usize] as f32 / n;
        log::info!(
            "spawn20 LIVE peds {} (on crosswalks {xwalk}): water {:.0}% road(off crosswalk) {:.0}% indoor {:.0}% roof {:.0}% offmesh {:.0}% (bad = water+road+indoor+roof {:.0}%)",
            peds.len(),
            pc(Verdict::Water),
            pc(Verdict::Road),
            pc(Verdict::Indoor),
            pc(Verdict::Roof),
            pc(Verdict::OffMesh),
            pc(Verdict::Water) + pc(Verdict::Road) + pc(Verdict::Indoor) + pc(Verdict::Roof)
        );
    }
}

/// crowd21: dry grass / sand spot (beach lawn and sand strip, church lawn, parks) for an ambient
/// ped who stands there a while (alone, on the phone, or chatting in a group). The sidewalk pick
/// (`PedNav::spawn_point`) only accepts the street band, so the beach -494 2 1251 (bay + sand strip +
/// lawn above the seawall) never got anybody (qa20 r3/r4: 0 peds). Rules: on the ped mesh, ground
/// class Yard (grass/sand/dirt), not in the road band, dry with >= 2 m of dry ground around it
/// (never at the waterline or in/on the sea), passes `classify` (indoor / roof / off-mesh) and, for
/// top-ups, the pop-in test.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_leisure(
    w: &impl RayWorld,
    nav: Option<&PedNav>,
    water: Option<&dyn Fn(f32, f32) -> Option<f32>>,
    at: Vec3,
    rng: &mut Rng,
    (r_min, r_max): (f32, f32),
    view: Option<(Vec3, Vec3)>,
    avoid: &[Vec3],
) -> Option<Vec3> {
    if !enabled() || !leisure_on() || sidewalk::get().is_some() { // peds34: retail has no lawn/sand spawns (sidewalk edges only)
        return None;
    }
    let n = nav?;
    use std::sync::atomic::Ordering::Relaxed;
    if !cfg!(test) && BUDGET.load(Relaxed) == 0 { // peds38: unit tests call Crowd::tick without audit() (budget never reset; tests share it in parallel)
        return None;
    }
    BUDGET.fetch_sub(1, Relaxed);
    let mut st = STATS.lock().ok();
    for _ in 0..24 {
        let a = rng.range(0.0, std::f32::consts::TAU);
        let r = rng.range(r_min * r_min, r_max * r_max).sqrt();
        let p = at + Vec3::new(a.sin() * r, 0.0, a.cos() * r);
        if let Some((cam, fwd)) = view {
            let to = Vec3::new(p.x - cam.x, 0.0, p.z - cam.z);
            let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
            if f != Vec3::ZERO && to.length() < crate::peds::VIEW_SPAWN_CLEAR && to.normalize_or_zero().dot(f) > 0.5 {
                continue;
            }
        }
        let Some((_, y)) = n.locate_ped(p, 6.0) else { continue };
        let feet = Vec3::new(p.x, y, p.z);
        if n.ground_at(feet) != Some(Ground::Yard) || n.is_road(feet) || n.wet(feet) {
            continue;
        }
        if avoid.iter().any(|o| Vec3::new(o.x - feet.x, 0.0, o.z - feet.z).length() < 3.0) {
            continue;
        }
        if let Some(s) = st.as_mut() {
            s.leisure.1 += 1;
        }
        // Dry margin: the ground 2.5 m around must be dry too (floor above the water surface).
        let near_water = (0..4).any(|i| {
            let a = i as f32 * std::f32::consts::FRAC_PI_2 + 0.3;
            let q = feet + Vec3::new(a.sin() * 2.5, 0.0, a.cos() * 2.5);
            let Some(h) = water.and_then(|f| f(q.x, q.z)) else { return false };
            w.ray(q + Vec3::Y * 2.0, Vec3::NEG_Y, 8.0).is_none_or(|hit| hit.point.y < h + 0.25)
        });
        if near_water {
            continue;
        }
        let mut v = classify(w, Some(n), water, feet);
        if v == Verdict::Ok && let Some(vw) = view && visible(w, vw, feet) {
            v = Verdict::Popin;
        }
        if let Some(s) = st.as_mut() {
            s.cand[v as usize] += 1;
        }
        if v == Verdict::Ok {
            if let Some(s) = st.as_mut() {
                s.leisure.0 += 1;
            }
            return snap_feet(w, feet); // world32
        }
        return None; // one full classify per budget unit
    }
    None
}

/// crowd21: `STILWATER_CROWD21_LEISURE=0` turns the grass / sand leisure spawns off (A/B).
pub(crate) fn leisure_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CROWD21_LEISURE").map_or(true, |v| v != "0"))
}
