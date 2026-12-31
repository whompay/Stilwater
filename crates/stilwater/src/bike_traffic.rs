// SPDX-License-Identifier: Apache-2.0
//! biketraffic43: motorbikes in ambient road traffic (default ON with motorbikes since biketraffic44; STILWATER_BIKETRAFFIC43=0 off).
//!
//! - Bikes are bike43's externally driven `crate::bike::Bikes` (BikeSim physics, SR2 rider, drawing);
//!   this file only spawns / recycles them and drives their controls.
//! - Lanes: the traffic director's lane graph (`traffic.director.graph`, the retail SR1 network), same
//!   edges / `next_lanes` as the cars; pure-pursuit steering on the lane polyline.
//! - Spacing: brake behind cars / bikes / the player in the lane ahead (gap = 4 m + 1.2 s x speed,
//!   GUESSED like the cars); cars brake for bikes (bike points appended to `director.obstacles`) and are
//!   separated from them (bike boxes appended to `director.solid_boxes`).
//! - Mix: bike share of ambient traffic = retail SR2 'Default Spawn' bike weight / total weight
//!   (Sr2Tables::ambient_cars, weights GUESSED rule there), else 10% GUESSED; STILWATER_BIKETRAFFIC43_SHARE
//!   overrides. Bike type picked by its retail table weight.
//! - Recycle: > 190 m away, fallen for 8 s out of view, or stuck 25 s out of view.

use std::sync::Mutex;

use glam::{Quat, Vec3};
use sr_physics::PhysicsWorld;
use sr_vehicle::bike::{BikeControls, BikeState};

use crate::bike::{BikeId, Bikes, TRAFFIC_BIKES};
use crate::traffic::TrafficRuntime;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // biketraffic44: DEFAULT ON with motorbikes (bike42_on, default ON since bike44) - qa44 round 2 green
    // (bikecam: traffic motorbikes moving). STILWATER_BIKETRAFFIC43=0 = off.
    *ON.get_or_init(|| crate::bike::bike42_on() && std::env::var("STILWATER_BIKETRAFFIC43").map_or(true, |v| v.trim() != "0"))
}

/// (bike share of ambient traffic, (bike name, relative weight)) - loaded on a thread.
static MIX: std::sync::OnceLock<(f32, Vec<(String, f32)>)> = std::sync::OnceLock::new();
const SHARE_GUESS: f32 = 0.10;

fn start_mix() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new().name("biketraffic43-mix".into()).spawn(|| {
            let mut share = SHARE_GUESS;
            let mut w: Vec<(String, f32)> = Vec::new();
            if let Some(t) = crate::sr2_cars::sr2_tables() {
                // bike47: retail share - spawn groups list bikes (ambient_vehicles47 keeps them; ambient_cars
                // dropped them via Useable_by_AI_LIFE False). STILWATER_BIKE47_SHARE=0 = s45 (no bikes -> 0.10 GUESS).
                let cars = if share47_on() { t.ambient_vehicles47(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, false) } else { t.ambient_cars(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, false) };
                let total: f32 = cars.iter().map(|a| a.weight).sum();
                let bikes: Vec<(String, f32)> = cars.iter().filter(|a| t.vehicle(&a.name).is_some_and(|v| v.is_bike())).map(|a| (a.name.clone(), a.weight)).collect();
                let bw: f32 = bikes.iter().map(|b| b.1).sum();
                log::info!("biketraffic43: retail Default Spawn: {} vehicles total weight {total:.3}, bikes {:?} weight {bw:.3}", cars.len(), bikes);
                if total > 0.0 && bw > 0.0 {
                    share = bw / total;
                }
                w = bikes.into_iter().filter(|b| TRAFFIC_BIKES.iter().any(|n| n.eq_ignore_ascii_case(&b.0))).collect();
            }
            if let Some(s) = std::env::var("STILWATER_BIKETRAFFIC43_SHARE").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
                share = s;
            }
            if w.is_empty() {
                w = TRAFFIC_BIKES.iter().map(|n| (n.to_string(), 1.0)).collect(); // GUESSED: equal mix
            }
            if let Ok(m) = std::env::var("STILWATER_BIKE55_QA_MIX") {
                w = m.split(',').map(|n| (n.trim().to_string(), 1.0)).filter(|n| !n.0.is_empty()).collect(); // bike55 QA: forced bike types
            }
            log::info!("biketraffic43: bike share {:.3}, types {:?}", share, w);
            let _ = MIX.set((share.clamp(0.0, 0.9), w));
        });
    });
}

/// bike47: bike share + type mix from the retail spawn table (default ON; STILWATER_BIKE47_SHARE=0 = s45 0.10 GUESS).
fn share47_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(share47_on_raw146); } share47_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn share47_on_raw146() -> bool {
    std::env::var("STILWATER_BIKE47_SHARE").map_or(true, |v| v.trim() != "0")
}

struct Rider {
    id: BikeId,
    edge: usize,
    along: f32,
    next: Option<usize>,
    stuck: f32,
    down: f32,
    wheelbase: f32,
    name: String,
}

#[derive(Default)]
struct State {
    riders: Vec<Rider>,
    rng: u64,
    spawn_t: f32,
    log_t: f32,
    spawned: u32,
    recycled: u32,
    hold: u32,
    /// bike-car box overlaps seen (bike-frames) / closest bike-car gap since the last log.
    overlaps: u32,
    min_gap: f32,
    /// biketraffic44: bike-vs-car crashes (bikes.crash calls) since start.
    crashes: u32,
    /// biketraffic44 QA: last crashed bike + seconds left the bikecam stays on it.
    qa_focus: Option<(BikeId, f32)>,
}

impl State {
    fn rand(&mut self) -> f32 {
        self.rng = self.rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.rng >> 40) as f32) / (1u64 << 24) as f32
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
/// QA (qa_live ROUTE=bikecam): (position, forward) of the traffic bikes, refreshed each frame.
pub static QA_BIKES: Mutex<Vec<(Vec3, Vec3)>> = Mutex::new(Vec::new());

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// crash132 CRASH132 (#174): the player's car (an sr-physics car) pushed bike box `id28` by `dv` (momentum exchange with the
/// retail bike mass). An upright bike pushed >= KNOCK132 is knocked over (ridden: the rider is thrown like the biketraffic45
/// victims) and takes the push; lying bikes slide on. Old: the push was dropped and the bike stopped the car like a wall.
pub(crate) fn knock132(bikes: &mut Bikes, id28: u32, dv: Vec3) {
    let Some(id) = bikes.id132(id28) else { return };
    let Some(v) = bikes.view(id) else { return };
    let h = flat(dv);
    let s = h.length();
    if s < 0.05 { return; }
    let d = h / s;
    let knock = match v.state { BikeState::Parked => s >= crate::bike::KNOCK132_PARKED, BikeState::Ridden => s >= crate::bike::KNOCK132_RIDDEN, _ => false };
    if knock {
        if v.state == BikeState::Ridden && victim45_on() {
            let f = flat(v.forward).normalize_or_zero();
            let vel = f * v.speed * 0.7 + d * s * 0.6 + Vec3::Y * 3.0; // = biketraffic45 launch (GUESSED)
            if let Some(l) = loose45().as_mut() { l.throw(v.pos + Vec3::Y * 0.8, v.yaw, vel); }
        }
        bikes.crash(id, d, s);
        log::info!("crash132: car knocked bike {id} ({:?}) over, push {s:.1} m/s", v.state);
    } else if s > 0.5 {
        log::info!("crash132: car pushed bike {id} ({:?}) {s:.1} m/s", v.state);
    }
    bikes.push132(id, h, knock.then_some(v.speed));
}

fn visible(t: &TrafficRuntime, p: Vec3) -> bool {
    t.director.view.is_some_and(|v| {
        let d = p - v.position;
        let l = d.length();
        l < 260.0 && (l < 8.0 || v.forward.dot(d / l) > (v.horizontal_half_fov + 0.25).min(1.5).cos())
    })
}

/// Next lane after `edge` (no U-turns when another way exists).
fn pick_next(g: &sr_ai::roads::LaneGraph, edge: usize, r: f32) -> Option<usize> {
    let e = g.edges.get(edge)?;
    let n = g.next_lanes(edge, e.to);
    let dir_end = e.polyline.len().checked_sub(2).map(|k| flat(e.polyline[k + 1] - e.polyline[k]).normalize_or_zero()).unwrap_or(Vec3::Z);
    let ok: Vec<usize> = n
        .iter()
        .copied()
        .filter(|&k| g.edges.get(k).is_some_and(|x| x.polyline.len() >= 2 && flat(x.polyline[1] - x.polyline[0]).normalize_or_zero().dot(dir_end) > -0.5))
        .collect();
    let pool = if ok.is_empty() { n } else { ok };
    if pool.is_empty() {
        return None;
    }
    Some(pool[((r * pool.len() as f32) as usize).min(pool.len() - 1)])
}

/// One frame: recycle, spawn, drive. Call before `traffic.update` (after obstacles / solid_boxes are set).
pub fn frame(bikes: &mut Bikes, traffic: &mut TrafficRuntime, focus: Vec3, dt: f32, physics: &PhysicsWorld) {
    if !on() || !traffic.enabled || !dt.is_finite() {
        return;
    }
    start_mix();
    let Ok(mut guard) = STATE.lock() else { return };
    let st = guard.get_or_insert_with(|| State { rng: 0x6269_6b65, min_gap: f32::MAX, ..State::default() });
    let dt = dt.clamp(0.0, 0.1);
    let alive: Vec<BikeId> = bikes.ids_external();
    st.riders.retain(|r| alive.contains(&r.id));

    // ---- recycle
    let mut gone = Vec::new();
    for r in st.riders.iter_mut() {
        let Some(v) = bikes.view(r.id) else { continue };
        let far = v.pos.distance(focus) > 190.0;
        if v.state != BikeState::Ridden { r.down += dt; } else { r.down = 0.0; }
        let hidden = !visible(traffic, v.pos);
        if far || (hidden && (r.down > 8.0 || r.stuck > 25.0)) {
            gone.push(r.id);
        }
    }
    for id in &gone {
        if bikes.despawn(*id) {
            st.recycled += 1;
        }
    }
    st.riders.retain(|r| !gone.contains(&r.id));

    let g = &traffic.director.graph;
    // ---- spawn: keep bikes / (cars + bikes) at the share
    st.spawn_t -= dt;
    if let Some((share, types)) = MIX.get()
        && bikes.ready()
        && !g.edges.is_empty()
        && st.spawn_t <= 0.0
    {
        st.spawn_t = 0.7;
        let cars = traffic.director.cars.len() as f32;
        let max: usize = std::env::var("STILWATER_BIKETRAFFIC43_MAX").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(8);
        let want = ((cars * share / (1.0 - share).max(0.1)).round() as usize).min(max);
        if st.riders.len() < want {
            // QA: STILWATER_BIKETRAFFIC43_NEAR=1 spawns 20-70 m away, in view allowed (shots only)
            let near = std::env::var("STILWATER_BIKETRAFFIC43_NEAR").is_ok_and(|v| v.trim() == "1");
            let pts = if near { g.spawn_points(focus, 20.0, 70.0) } else { g.spawn_points(focus, 45.0, 150.0) };
            let tries = pts.len().min(6);
            for _ in 0..tries {
                let sp = &pts[((st.rand() * pts.len() as f32) as usize).min(pts.len() - 1)];
                if !near && visible(traffic, sp.position) && sp.position.distance(focus) < 110.0 {
                    continue; // never pop in in view
                }
                let free = !traffic.director.cars.iter().any(|c| c.sim.position.distance(sp.position) < 12.0)
                    && !st.riders.iter().any(|r| bikes.view(r.id).is_some_and(|v| v.pos.distance(sp.position) < 12.0));
                if !free {
                    continue;
                }
                let Some(hit) = physics.raycast_static(sp.position + Vec3::Y * 3.0, Vec3::NEG_Y, 8.0) else { continue };
                let total: f32 = types.iter().map(|t| t.1).sum::<f32>().max(1e-6);
                let mut x = st.rand() * total;
                let mut name = types[types.len() - 1].0.clone();
                for t in types.iter() {
                    if x < t.1 { name = t.0.clone(); break; }
                    x -= t.1;
                }
                let yaw = sp.heading.x.atan2(sp.heading.z);
                if let Some(id) = bikes.spawn_ridden(&name, hit.point, yaw) {
                    let wheelbase = bikes.params(&name).wheelbase.max(0.8);
                    st.riders.push(Rider { id, edge: sp.edge, along: sp.along, next: None, stuck: 0.0, down: 0.0, wheelbase, name: name.clone() });
                    st.spawned += 1;
                    log::info!("biketraffic43: spawned {name} at {:?} edge {} ({} bikes, want {want}, cars {cars})", hit.point, sp.edge, st.riders.len());
                }
                break;
            }
        }
    }

    // ---- drive
    let player = focus;
    let views: Vec<(BikeId, crate::bike::BikeView)> = st.riders.iter().filter_map(|r| bikes.view(r.id).map(|v| (r.id, v))).collect();
    let mut holds = 0;
    let mut rs: Vec<f32> = (0..st.riders.len()).map(|_| 0.0).collect();
    for x in rs.iter_mut() { *x = st.rand(); }
    for (ri, r) in st.riders.iter_mut().enumerate() {
        let Some(v) = bikes.view(r.id) else { continue };
        if v.state != BikeState::Ridden {
            continue;
        }
        // advance `along` to the lane point level with the bike, switch edges at the end
        let mut guard_n = 0;
        loop {
            guard_n += 1;
            if guard_n > 80 { break; }
            let Some(e) = g.edges.get(r.edge) else { break };
            let len = sr_ai::roads::LaneGraph::polyline_length(&e.polyline);
            if r.next.is_none() { r.next = pick_next(g, r.edge, rs[ri]); }
            if r.along >= len {
                match r.next.take() {
                    Some(n) => { r.along -= len; r.edge = n; continue; }
                    None => { r.along = len; break; }
                }
            }
            let Some((p, d)) = g.sample_edge(r.edge, r.along) else { break };
            if flat(v.pos - p).dot(flat(d).normalize_or_zero()) > 0.5 { r.along += 0.5; } else { break; }
        }
        let Some(e) = g.edges.get(r.edge) else { continue };
        let len = sr_ai::roads::LaneGraph::polyline_length(&e.polyline);
        let look = 5.0 + v.speed.max(0.0) * 0.35;
        let target = if r.along + look <= len {
            g.sample_edge(r.edge, r.along + look).map(|x| x.0)
        } else {
            r.next.and_then(|n| g.sample_edge(n, r.along + look - len)).map(|x| x.0).or_else(|| g.sample_edge(r.edge, len).map(|x| x.0))
        };
        let Some(target) = target else { continue };
        let fwd = flat(v.forward).normalize_or_zero();
        let to = flat(target - v.pos);
        let ld = to.length().max(0.5);
        let alpha = fwd.cross(to / ld).y.atan2(fwd.dot(to / ld));
        let params = bikes.params(&r.name);
        let delta = (2.0 * r.wheelbase * alpha.sin() / ld).atan();
        let steer = params.steer_for_angle(delta, v.speed); // bike55
        let mut want = e.speed_mps.clamp(6.0, 22.0) * 0.9; // GUESSED: a bit under the lane speed, like the cars
        if alpha.abs() > 0.35 { want *= 0.6; }
        if r.next.is_none() && len - r.along < 15.0 { want = want.min((len - r.along - 3.0).max(0.0) * 0.6); } // dead end
        // follow gap: nearest thing ahead in the lane cone
        let mut gap = f32::MAX;
        let mut consider = |p: Vec3, half: f32| {
            let d = flat(p - v.pos);
            let l = d.length();
            if l > 0.3 && l < 40.0 && (p.y - v.pos.y).abs() < 3.0 {
                let ahead = fwd.dot(d);
                let side = fwd.cross(d).y.abs();
                if ahead > 0.0 && side < 1.6 + half * 0.5 {
                    gap = gap.min(ahead - half - 1.0);
                }
            }
        };
        for c in &traffic.director.cars {
            let h = (c.model.bbox_max - c.model.bbox_min) * 0.5;
            consider(c.sim.position, h.z.max(h.x).clamp(1.5, 4.0));
        }
        for (id, o) in &views {
            if *id != r.id { consider(o.pos, 1.0); }
        }
        consider(player, 0.4);
        if gap < f32::MAX {
            let v_gap = ((gap - 4.0) / 1.2).max(0.0); // GUESSED: 4 m standstill, 1.2 s headway
            if v_gap < want { want = v_gap; holds += 1; }
        }
        if v.speed < 0.5 && want > 2.0 { r.stuck += dt; } else if v.speed > 1.0 { r.stuck = 0.0; }
        let dv = want - v.speed;
        bikes.set_controls(r.id, BikeControls { throttle: (dv * 0.5).clamp(0.0, 1.0), brake: (-dv * 0.4).clamp(0.0, 1.0), steer });
    }
    st.hold = holds;

    // ---- metric: bike boxes overlapping AI car boxes (cars must not drive through bikes)
    for (_, v) in &views {
        let rb = Quat::from_rotation_y(v.yaw);
        for c in &traffic.director.cars {
            let h = (c.model.bbox_max - c.model.bbox_min) * 0.5;
            let cc = c.sim.position + c.sim.rotation * ((c.model.bbox_max + c.model.bbox_min) * 0.5);
            let d = flat(cc - v.pos).length() - h.x.min(h.z) - 0.45;
            if st.min_gap > d { st.min_gap = d; }
            if (cc.y - v.pos.y).abs() < 3.0 && stilwater_traffic2::director::obb_overlap_xz(v.pos + Vec3::Y * 0.6, rb, Vec3::new(0.4, 0.6, 1.0), cc, c.sim.rotation, h).is_some() {
                st.overlaps += 1;
            }
        }
    }
    // ---- biketraffic44: bike-vs-car crash. A car box (AI traffic car or physics car: player / parked)
    // touching a ridden bike with a closing speed >= CRASH_MPS knocks the bike over (bikes.crash: bike
    // falls away from the hit, rider removed - no ragdoll yet). Threshold GUESSED (retail SR2 eject /
    // impact thresholds NOT FOUND, Codex s25-sr2_bikecrash43). STILWATER_BIKETRAFFIC44_CRASH=0 off,
    // =<m/s> sets the threshold.
    let crash_mps: f32 = match std::env::var("STILWATER_BIKETRAFFIC44_CRASH").ok().map(|v| v.trim().to_string()) {
        Some(v) if v == "0" => f32::INFINITY,
        Some(v) => v.parse().unwrap_or(3.0),
        None => 3.0,
    };
    if crash_mps.is_finite() {
        let mut boxes: Vec<(Vec3, Quat, Vec3, Vec3)> = traffic
            .director
            .cars
            .iter()
            .map(|c| {
                let h = (c.model.bbox_max - c.model.bbox_min) * 0.5;
                (c.sim.position + c.sim.rotation * ((c.model.bbox_max + c.model.bbox_min) * 0.5), c.sim.rotation, h, c.sim.velocity)
            })
            .collect();
        for vid in physics.vehicle_ids() {
            if let Some(v) = physics.vehicle(vid) {
                boxes.push((v.sim.position + v.sim.rotation * v.chassis.center, v.sim.rotation, v.chassis.half, v.sim.velocity));
            }
        }
        let mut hits: Vec<(BikeId, Vec3, f32)> = Vec::new();
        for (id, v) in &views {
            if v.state != BikeState::Ridden {
                continue;
            }
            let rb = Quat::from_rotation_y(v.yaw);
            let bc = v.pos + Vec3::Y * 0.6;
            let bvel = flat(v.forward).normalize_or_zero() * v.speed;
            for (cc, cr, h, cv) in &boxes {
                if (cc.y - bc.y).abs() > 3.0 || flat(*cc - bc).length() > 8.0 {
                    continue;
                }
                // a little slack (5 cm) so a car resting on the bike box counts as touching
                if stilwater_traffic2::director::obb_overlap_xz(bc, rb, Vec3::new(0.45, 0.6, 1.05), *cc, *cr, *h + Vec3::splat(0.05)).is_none() {
                    continue;
                }
                let d = flat(bc - *cc).normalize_or_zero();
                let closing = (flat(*cv) - bvel).dot(d);
                if closing >= crash_mps {
                    hits.push((*id, d, closing));
                    break;
                }
            }
        }
        // bike53 QA: STILWATER_BIKE53_QA_KNOCK=<s> - every <s> s (Bikes clock) the ridden traffic bike nearest the
        // focus within 40 m is knocked off from its right at 9 m/s (as if a car hit it). Test only.
        if let Some(every) = std::env::var("STILWATER_BIKE53_QA_KNOCK").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.5) {
            static LAST: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
            let now = bikes.clock45();
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if hits.is_empty() && now - *last >= every {
                if let Some((id, v)) = views.iter().filter(|(_, v)| v.state == BikeState::Ridden && v.speed > 3.0).min_by(|a, b| a.1.pos.distance(focus).total_cmp(&b.1.pos.distance(focus))).filter(|(_, v)| v.pos.distance(focus) < 40.0) {
                    *last = now;
                    let f = flat(v.forward).normalize_or_zero();
                    hits.push((*id, Vec3::new(f.z, 0.0, -f.x), 9.0));
                    log::info!("bike53 QA: knock traffic bike {id} at {:.1} m/s ({:.1} m from focus)", v.speed, v.pos.distance(focus));
                }
            }
        }
        for (id, d, s) in hits {
            // biketraffic45: the rider is thrown (CRSR_Ext_Fast_Eject_Drvr), lands, gets up, runs - not removed
            if victim45_on() && let Some(v) = views.iter().find(|x| x.0 == id).map(|x| x.1) {
                let f = flat(v.forward).normalize_or_zero();
                // launch: 70% of the bike speed + 60% of the closing speed along the push + 3 m/s up (GUESSED)
                let vel = f * v.speed * 0.7 + d * s * 0.6 + Vec3::Y * 3.0;
                if let Some(l) = loose45().as_mut() { l.throw(v.pos + Vec3::Y * 0.8, v.yaw, vel); }
            }
            if bikes.crash(id, d, s) {
                st.crashes += 1;
                if std::env::var("STILWATER_BIKETRAFFIC44_QAFOCUS").is_ok_and(|v| v.trim() == "1") { st.qa_focus = Some((id, 8.0)); }
                log::info!("biketraffic44: CRASH bike {id} hit by a car at {s:.1} m/s (crashes {})", st.crashes);
            }
        }
    }
    // biketraffic44 QA: STILWATER_BIKETRAFFIC44_QAFOCUS=1 - after a crash the bikecam (QA_BIKES) shows only the
    // crashed bike for 8 s (list of 2 copies so bikecam's start condition holds).
    if let Some((_, t)) = st.qa_focus.as_mut() { *t -= dt; }
    let focus_view = st.qa_focus.filter(|f| f.1 > 0.0).and_then(|f| bikes.view(f.0));
    if let Ok(mut q) = QA_BIKES.lock() {
        *q = match focus_view {
            Some(v) => vec![(v.pos, flat(v.forward).normalize_or_zero()); 2],
            None => views.iter().map(|(_, v)| (v.pos, flat(v.forward).normalize_or_zero())).collect(),
        };
    }
    // QA: STILWATER_BIKETRAFFIC44_NOYIELD=1 - cars do not see the bikes (no brake points / solid boxes), so
    // cars behind a bike run into it (crash test only).
    let noyield = std::env::var("STILWATER_BIKETRAFFIC44_NOYIELD").is_ok_and(|v| v.trim() == "1");
    // ---- cars see the bikes: brake points + solid boxes
    for (_, v) in views.iter().filter(|_| !noyield) {
        let f = flat(v.forward).normalize_or_zero();
        traffic.director.obstacles.extend([v.pos, v.pos + f * 1.0, v.pos - f * 1.0]);
        traffic.director.solid_boxes.push((v.pos + Vec3::Y * 0.6, Quat::from_rotation_y(v.yaw), Vec3::new(0.45, 0.6, 1.1)));
    }

    victims45_frame(bikes, traffic, focus, dt, physics); // biketraffic45

    st.log_t -= dt;
    if st.log_t <= 0.0 {
        st.log_t = 5.0;
        let speeds: Vec<String> = views.iter().map(|(_, v)| format!("{:.1}", v.speed)).collect();
        log::info!("biketraffic43: {} bikes (spawned {} recycled {}), {} following, cars {}, speeds {:?}, share {:?}, car overlaps {} min car gap {:.1} m, crashes {}", st.riders.len(), st.spawned, st.recycled, st.hold, traffic.director.cars.len(), speeds, MIX.get().map(|m| m.0), st.overlaps, st.min_gap, st.crashes);
        if victim45_on() && let Some(l) = loose45().as_ref() { log::info!("biketraffic45: victims {} (pulled {} thrown {}, ready {})", l.count(), l.pulled, l.thrown, l.ready()); }
        st.overlaps = 0;
        st.min_gap = f32::MAX;
    }
}

/// biketraffic44: hijack a traffic motorbike. In play the player walks up to a traffic bike (bikes stop
/// 4 m short of a player standing in their lane) and presses F: bike.rs `request_toggle` / `mount` takes
/// the nearest bike within reach, ridden traffic bikes included (its AI is dropped, speed kept, rider
/// replaced by the player; bike_traffic stops tracking it next frame because it is no longer external).
/// QA: STILWATER_BIKETRAFFIC44_HIJACK_QA=<s> - at s seconds (player ready, on foot) the player is put
/// 0.9 m to the LEFT of the nearest moving ridden traffic bike within 80 m and F is pressed
/// (STILWATER_BIKETRAFFIC44_HIJACK_QA_EVERY=<s> repeats after getting off). Call before `bikes.frame`.
pub fn hijack_frame44(bikes: &mut Bikes, player: &mut crate::player::Player, dt: f32) {
    static QA: Mutex<(f32, Option<f32>, Option<(BikeId, f32)>)> = Mutex::new((0.0, None, None));
    let Ok(mut q) = QA.lock() else { return };
    if !player.active {
        return;
    }
    let env = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<f32>().ok());
    if victim45_on() && !bikes.riding() && let Some(l) = loose45().as_mut() { l.foot = Some(player.position()); } // biketraffic45: hijack side
    q.0 += dt;
    if q.1.is_none() {
        q.1 = Some(env("STILWATER_BIKETRAFFIC44_HIJACK_QA").unwrap_or(f32::INFINITY));
    }
    // report the result one second after the F press
    if let Some((id, t)) = q.2 {
        if q.0 - t > 1.0 {
            q.2 = None;
            let taken = !bikes.ids_external().contains(&id);
            log::info!("biketraffic44 hijack: bike {id} {} (player riding {}, bike speed {:?})", if taken { "TAKEN" } else { "NOT taken" }, bikes.riding(), bikes.view(id).map(|v| (v.speed * 10.0).round() / 10.0));
        }
    }
    let Some(at) = q.1 else { return };
    if q.0 < at || !player.ready() || bikes.riding() || player.in_vehicle() {
        return;
    }
    q.1 = Some(env("STILWATER_BIKETRAFFIC44_HIJACK_QA_EVERY").map_or(f32::INFINITY, |e| q.0 + e));
    let p = player.position();
    let best = bikes
        .ids_external()
        .into_iter()
        .filter_map(|id| bikes.view(id).map(|v| (id, v)))
        .filter(|(_, v)| v.state == BikeState::Ridden && v.speed > 2.0 && v.pos.distance(p) < 80.0)
        .min_by(|a, b| a.1.pos.distance(p).total_cmp(&b.1.pos.distance(p)));
    let Some((id, v)) = best else {
        log::info!("biketraffic44 hijack QA: no moving traffic motorbike within 80 m");
        return;
    };
    let f = flat(v.forward).normalize_or_zero();
    let left = Vec3::new(f.z, 0.0, -f.x); // bike44: left of forward
    let side = v.pos + left * 0.9 + f * 0.3;
    let feet = player.physics().raycast_static(side + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0).map_or(side, |g| g.point + Vec3::Y * 0.05);
    let d = -left; // face the bike
    player.place(feet, (-d.x).atan2(-d.z));
    if victim45_on() && let Some(l) = loose45().as_mut() { l.foot = Some(feet); } // biketraffic45
    let ok = bikes.request_toggle(player);
    log::info!("biketraffic44 hijack QA: player put left of traffic bike {id} ({:.1} m/s) at {feet:?}, F -> {ok}", v.speed);
    q.2 = Some((id, q.0));
}

// ======================================================================================
// biketraffic45: the NPC rider of a traffic motorbike no longer vanishes.
// - Hijack (player takes a ridden bike, bike45 `Bikes::jacked45`): the rider plays the retail victim
//   clip CRSR_ExtL_Extctd_Pull_Drvr (or ExtR by the player's side; retail row 'Exit Left Extracted Pull
//   Driver', 1.467 s, paired with the player's CRSR_EntrL_Extct_Pull - s25-sr2_bikejack44 VERIFIED),
//   root motion from the clip header (VERIFIED: ends 3.62 m to the side, 0.80 m down = on the ground),
//   stands STAND45 s, then runs off away from the player (SR2 ambient run clip).
// - Knock-off (bike-vs-car crash): retail 'ride killed' CRSR_Ext_Fast_Eject_Drvr pose (0.067 s launch
//   pose, header root motion up 1.34 m / fwd 1.05 m) while thrown on a ballistic arc (GUESSED speeds -
//   retail ragdolls him, no ragdoll here), lands -> gml1_fl_bk_down, lies LIE45 s, gml1_fl_bk_getup,
//   then runs off. Sequence GUESSED; clips retail.
// - Body: the same SR2 character as bike.rs's traffic riders (STILWATER_BIKE43_RIDER_CHAR, default
//   npc_business_male, seed 7), own upload. Draw: app.rs `loose45()` guard + `instances45`.
// STILWATER_BIKETRAFFIC45_VICTIM: DEFAULT ON since bike47 (qa47 green), =0 off.
// ======================================================================================

use sr_anim::sr2_pose::{Sr2Clip, Sr2PedClips, Sr2PedState, Sr2Player, blend_local, global_from_local, skin_matrices_mirror_x};
use glam::Mat4;

const STAND45: f32 = 1.0; // GUESSED: seconds the pulled rider stands before running
const LIE45: f32 = 1.2; // GUESSED: seconds a knocked-off rider lies before getting up
const FLEE_MAX45: f32 = 20.0; // run at most this long (then removed when out of view / far)
const BLEND45: f32 = 0.2; // GUESSED cross-fade between clips
const MAX_VICTIMS45: usize = 6;

pub fn victim45_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // bike47: DEFAULT ON (qa47 GREEN 12:59Z job render12_5451: knock-off + hijack pull, get-up, runs off).
    // STILWATER_BIKETRAFFIC45_VICTIM=0 = s45 (rider vanishes).
    *ON.get_or_init(|| on() && std::env::var("STILWATER_BIKETRAFFIC45_VICTIM").map_or(true, |v| v.trim() != "0"))
}

struct Assets45 {
    rig: sr_anim::Rig,
    pull: [Option<Sr2Clip>; 2],
    eject: Option<Sr2Clip>,
    down: Option<Sr2Clip>,
    getup: Option<Sr2Clip>,
    /// bike53: face-down get-up (retail 'fwd getup', GML1_Vehicles.xtbl) after a ragdoll landing on the front
    getup_fr: Option<Sr2Clip>,
    peds: Sr2PedClips,
    body: Option<crate::sr2_peds::CpuBody>,
}

fn load45() -> Option<Assets45> {
    let rig = crate::sr2_peds::load_rig2()?;
    let dir = sr_formats::sr2_vpp::find_sr2_install()?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()?;
    let mut get = |n: &str| {
        let f = format!("{n}.anim_pc");
        vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())
    };
    let clip = |n: &str| {
        let c = get(n).and_then(|d| Sr2Clip::parse(n, &d, &rig).ok()).filter(|k| k.anim.ticks > 0 && k.mapped >= 30);
        log::info!("biketraffic45: clip {n}: {}", c.as_ref().map_or("MISSING".to_string(), |k| format!("{:.3} s, root motion {:?}", k.duration(), k.anim.root_motion_translation)));
        c
    };
    let pull = [clip("CRSR_ExtL_Extctd_Pull_Drvr"), clip("CRSR_ExtR_Extctd_Pull_Drvr")];
    let eject = clip("CRSR_Ext_Fast_Eject_Drvr");
    let down = clip("gml1_fl_bk_down");
    let getup = clip("gml1_fl_bk_getup");
    let getup_fr = clip("gml1_fl_fr_getup"); // bike53
    let peds = Sr2PedClips::load(&rig, false, &mut get);
    let ch = std::env::var("STILWATER_BIKE43_RIDER_CHAR").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| "npc_business_male".into());
    let body = crate::sr2_peds::load_one_body(&rig, ch.trim(), 7);
    log::info!("biketraffic45: victim body {ch}: {}", if body.is_some() { "loaded" } else { "MISSING" });
    Some(Assets45 { rig, pull, eject, down, getup, getup_fr, peds, body })
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase45 {
    /// pulled off: clip time; side 0 = left, 1 = right
    Pull { t: f32, side: usize },
    /// thrown: velocity (world)
    Fly { vel: Vec3, t: f32 },
    Down { t: f32 },
    Getup { t: f32 },
    Stand { t: f32 },
    Flee { t: f32, dir: Vec3 },
    /// bike53: thrown as a physics ragdoll (bike_traffic::ragdoll53 hook drives it); started = body built
    Rag53 { t: f32, started: bool },
}

struct Victim45 {
    phase: Phase45,
    /// Pull: seat frame (world, at the hijack; carried by `vel`). Others: model origin = feet / pelvis.
    frame: Mat4,
    vel: Vec3,
    yaw: f32,
    pos: Vec3,
    player: Sr2Player,
    last: Option<Vec<(Quat, Vec3)>>,
    from: Option<Vec<(Quat, Vec3)>>,
    fade: f32,
    log_q: i32,
    /// bike53: ragdoll key, last (model, rig-space pose), last world bones, rest test, landing side
    key: u64,
    rag: Option<(Mat4, Vec<Mat4>)>,
    world: Vec<Mat4>,
    local_fwd: Vec3,
    last_pel: Option<Vec3>,
    pel_dt: f32,
    still: f32,
    front: bool,
}

#[derive(Default)]
pub struct Loose45 {
    rx: Option<std::sync::mpsc::Receiver<Option<Assets45>>>,
    started: bool,
    assets: Option<Assets45>,
    gpu: Option<crate::sr2_peds::GpuBody>,
    victims: Vec<Victim45>,
    draw: Vec<(Mat4, Vec<Vec<Mat4>>)>,
    last_jack: Option<f32>,
    /// player feet on foot (set by hijack_frame44 every frame before bikes.frame)
    foot: Option<Vec3>,
    pub pulled: u32,
    pub thrown: u32,
}

static LOOSE45: Mutex<Option<Loose45>> = Mutex::new(None);

/// app.rs: hold this guard across the instance list (declare it BEFORE `instances`).
pub fn loose45() -> std::sync::MutexGuard<'static, Option<Loose45>> {
    LOOSE45.lock().unwrap_or_else(|e| e.into_inner())
}

/// app.rs (renderer available): start the loader, upload the body when it arrives.
pub fn receive45(renderer: &mut sr_render::Renderer) {
    if !victim45_on() {
        return;
    }
    let mut g = loose45();
    let l = g.get_or_insert_with(Loose45::default);
    if !l.started {
        l.started = true;
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("biketraffic45-victim".into()).spawn(move || { let _ = tx.send(load45()); }).is_ok() {
            l.rx = Some(rx);
        }
    }
    let Some(rx) = &l.rx else { return };
    let Ok(got) = rx.try_recv() else { return };
    l.rx = None;
    let Some(mut a) = got else { log::warn!("biketraffic45: victim assets not loaded (SR2 install / rig missing)"); return };
    if let Some(mut b) = a.body.take() {
        b.lods.truncate(1);
        l.gpu = crate::sr2_peds::upload_body(renderer, b);
    }
    log::info!("biketraffic45: victim riders ready (body {})", l.gpu.is_some());
    l.assets = Some(a);
}

impl Loose45 {
    pub fn instances45<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        let Some(g) = self.gpu.as_ref() else { return };
        let Some(parts) = g.lods.first() else { return };
        for (t, pals) in &self.draw {
            for (p, pal) in parts.iter().zip(pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: *t, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
    fn ready(&self) -> bool {
        self.assets.is_some() && self.gpu.is_some()
    }
    pub fn count(&self) -> usize {
        self.victims.len()
    }
    /// Hijack: `rider_m` = the NPC rider's seat frame (bike45 jacked45), `bike_vel` world m/s, `side` 0 left / 1 right.
    fn pull(&mut self, rider_m: Mat4, bike_vel: Vec3, side: usize) {
        if !self.ready() || self.victims.len() >= MAX_VICTIMS45 { return; }
        let (_, q, p) = rider_m.to_scale_rotation_translation();
        let f = q * Vec3::Z;
        let yaw = f.x.atan2(f.z);
        // drop the lean: upright seat frame at the rider's pelvis
        let frame = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), p);
        self.victims.push(Victim45 { phase: Phase45::Pull { t: 0.0, side }, frame, vel: bike_vel, yaw, pos: p, player: Sr2Player::new(Sr2PedState::Idle, 0, 0.0), last: None, from: None, fade: 1.0, log_q: -1, key: next_key53(), rag: None, world: Vec::new(), local_fwd: Vec3::Z, last_pel: None, pel_dt: 0.0, still: 0.0, front: false });
        self.pulled += 1;
        log::info!("biketraffic45: HIJACK victim pulled off ({} side) at {p:?}, bike {:.1} m/s", if side == 0 { "LEFT" } else { "RIGHT" }, bike_vel.length());
    }
    /// Knock-off: seat point `p`, bike yaw, launch velocity.
    fn throw(&mut self, p: Vec3, yaw: f32, vel: Vec3) {
        if !self.ready() || self.victims.len() >= MAX_VICTIMS45 { return; }
        let phase = if crate::bike::crash53_on() { Phase45::Rag53 { t: 0.0, started: false } } else { Phase45::Fly { vel, t: 0.0 } }; // bike53
        self.victims.push(Victim45 { phase, frame: Mat4::IDENTITY, vel, yaw, pos: p, player: Sr2Player::new(Sr2PedState::Idle, 0, 0.0), last: None, from: None, fade: 1.0, log_q: -1, key: next_key53(), rag: None, world: Vec::new(), local_fwd: Vec3::Z, last_pel: None, pel_dt: 0.0, still: 0.0, front: false });
        self.thrown += 1;
        log::info!("biketraffic45: KNOCK-OFF rider thrown from {p:?} vel {vel:?}");
    }

    fn update(&mut self, dt: f32, player: Vec3, physics: &PhysicsWorld, traffic: &TrafficRuntime) {
        self.draw.clear();
        let (Some(a), Some(g)) = (self.assets.as_ref(), self.gpu.as_ref()) else { return };
        let Some(parts) = g.lods.first() else { return };
        let rig = &a.rig;
        let ground = |p: Vec3| physics.raycast_static(p + Vec3::Y * 1.5, Vec3::NEG_Y, 6.0).map(|h| h.point.y);
        let bind = || rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect::<Vec<_>>();
        for v in self.victims.iter_mut() {
            let ph = v.phase;
            let (pose, model): (Vec<(Quat, Vec3)>, Mat4) = match ph {
                Phase45::Pull { t, side } => {
                    let t = t + dt;
                    let Some(k) = a.pull[side].as_ref().or(a.pull[0].as_ref()) else { v.phase = Phase45::Stand { t: 0.0 }; continue };
                    let d = k.duration().max(1e-3);
                    let ph01 = (t / d).min(1.0);
                    // the bike's speed carries him a moment (decays, GUESSED 4/s)
                    v.frame.w_axis += (v.vel * dt).extend(0.0);
                    v.vel *= (-4.0 * dt).exp();
                    let pose = k.sample_local_trs(rig, ph01 * d);
                    // dismount root motion = phase x header total (bike.rs / sr2_rider mount_root rule)
                    let mut root = Mat4::from_rotation_translation(Quat::IDENTITY.slerp(k.anim.root_motion_rotation, ph01), k.anim.root_motion_translation * ph01);
                    // ground rule (sr2_rider): lowest foot on the ground or pelvis on the seat, whichever is higher
                    let seat_h = -k.anim.root_motion_translation.y;
                    let gl = global_from_local(rig, &pose);
                    let y = |n: &str| rig.find(n).map(|i| gl[i].w_axis.y);
                    if let (Some(pel), Some(lf), Some(rf)) = (y("Pelvis"), y("L-Foot"), y("R-Foot")) {
                        root.w_axis.y = (-seat_h - (lf.min(rf) - sr_anim::sr2_rider::SR2_RIDER_ANKLE)).max(-pel);
                    }
                    let mx = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
                    let m = v.frame * (mx * root * mx);
                    let q = (ph01 * 4.0) as i32;
                    if q != v.log_q { v.log_q = q; log::info!("biketraffic45: pull {:.2} victim at {:?}", ph01, m.w_axis.truncate()); }
                    if ph01 >= 1.0 {
                        let feet = m.w_axis.truncate();
                        let (_, rq, _) = m.to_scale_rotation_translation();
                        let f = rq * Vec3::Z;
                        v.yaw = f.x.atan2(f.z);
                        v.pos = Vec3::new(feet.x, ground(feet).unwrap_or(feet.y), feet.z);
                        // the pull clip ends LYING on the ground (looked: hk_22) -> get up first, the get-up
                        // clip's first frame turned + moved so its pelvis->head line matches the lying pose
                        let lying = bone45(rig, &gl, m, "Pelvis").zip(bone45(rig, &gl, m, "Head")).filter(|(pl, hd)| hd.y - pl.y < 0.5);
                        match (lying, a.getup.as_ref()) {
                            (Some((pw, hw)), Some(k)) => {
                                let g0 = global_from_local(rig, &k.sample_local_trs(rig, 0.0));
                                if let (Some(p0), Some(h0)) = (bone45(rig, &g0, Mat4::IDENTITY, "Pelvis"), bone45(rig, &g0, Mat4::IDENTITY, "Head")) {
                                    let ang = |d: Vec3| d.x.atan2(d.z);
                                    v.yaw = ang(hw - pw) - ang(h0 - p0);
                                    let off = Quat::from_rotation_y(v.yaw) * Vec3::new(p0.x, 0.0, p0.z);
                                    let gp = Vec3::new(pw.x - off.x, 0.0, pw.z - off.z);
                                    v.pos = Vec3::new(gp.x, ground(gp).unwrap_or(v.pos.y), gp.z);
                                }
                                v.phase = Phase45::Getup { t: 0.0 };
                                log::info!("biketraffic45: pulled rider lies at {:?} ({:.1} m from the player, head y-pelvis y {:.2}) -> get-up", v.pos, v.pos.distance(player), hw.y - pw.y);
                            }
                            _ => {
                                v.phase = Phase45::Stand { t: 0.0 };
                                log::info!("biketraffic45: pulled rider on his feet at {:?} ({:.1} m from the player)", v.pos, v.pos.distance(player));
                            }
                        }
                    } else {
                        v.phase = Phase45::Pull { t, side };
                    }
                    (pose, m)
                }
                Phase45::Rag53 { t, started } => {
                    // bike53: ragdoll pose from the hook (one frame old); until it starts: the retail eject pose
                    let t = t + dt;
                    match v.rag.as_ref() {
                        Some((m, g)) if started => (local_from_global53(rig, g), *m),
                        _ => {
                            if t > 0.5 {
                                v.phase = Phase45::Fly { vel: v.vel, t: 0.0 }; // hook never ran: old arc
                            } else {
                                v.phase = Phase45::Rag53 { t, started };
                            }
                            let pose = a.eject.as_ref().map(|k| k.sample_local_trs(rig, k.duration())).unwrap_or_else(bind);
                            (pose, Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos))
                        }
                    }
                }
                Phase45::Fly { mut vel, t } => {
                    let t = t + dt;
                    vel.y -= 9.81 * dt;
                    v.pos += vel * dt;
                    let pose = a.eject.as_ref().map(|k| k.sample_local_trs(rig, k.duration())).unwrap_or_else(bind);
                    let gy = ground(v.pos).unwrap_or(v.pos.y - 10.0);
                    // pelvis-height model origin; land when the pelvis is ~0.25 m above ground (GUESSED)
                    if (vel.y < 0.0 && v.pos.y <= gy + 0.25) || t > 3.0 {
                        v.pos.y = gy;
                        v.phase = Phase45::Down { t: 0.0 };
                        log::info!("biketraffic45: thrown rider lands at {:?} after {t:.2} s", v.pos);
                    } else {
                        v.phase = Phase45::Fly { vel, t };
                    }
                    (pose, Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos))
                }
                Phase45::Down { t } => {
                    let t = t + dt;
                    let pose = match a.down.as_ref() { Some(k) => k.sample_local_trs(rig, t.min(k.duration())), None => bind() };
                    let dd = a.down.as_ref().map_or(0.5, |k| k.duration());
                    v.phase = if t >= dd + LIE45 { Phase45::Getup { t: 0.0 } } else { Phase45::Down { t } };
                    (pose, Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos))
                }
                Phase45::Getup { t } => {
                    let t = t + dt;
                    let gk = if v.front { a.getup_fr.as_ref().or(a.getup.as_ref()) } else { a.getup.as_ref() }; // bike53: face-down landing
                    let pose = match gk { Some(k) => k.sample_local_trs(rig, t.min(k.duration())), None => bind() };
                    let gd = gk.map_or(0.5, |k| k.duration());
                    let m = Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos);
                    if t >= gd {
                        if let Some(pw) = bone45(rig, &global_from_local(rig, &pose), m, "Pelvis") {
                            log::info!("biketraffic45: rider stood up, pelvis {:.2} m from the get-up origin", Vec3::new(pw.x - v.pos.x, 0.0, pw.z - v.pos.z).length());
                            v.pos = Vec3::new(pw.x, v.pos.y, pw.z);
                        }
                        v.phase = Phase45::Stand { t: STAND45 * 0.5 };
                    } else {
                        v.phase = Phase45::Getup { t };
                    }
                    (pose, m)
                }
                Phase45::Stand { t } => {
                    let t = t + dt;
                    let pose = v.player.advance(&a.peds, rig, Sr2PedState::Idle, 0.0, dt);
                    if t >= STAND45 {
                        // run away from the player (retail flee direction NOT recovered - GUESSED: straight away)
                        let away = flat(v.pos - player).normalize_or(Vec3::new(v.yaw.sin(), 0.0, v.yaw.cos()));
                        v.phase = Phase45::Flee { t: 0.0, dir: away };
                        log::info!("biketraffic45: rider runs off from {:?} dir {away:?}", v.pos);
                    } else {
                        v.phase = Phase45::Stand { t };
                    }
                    (pose, Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos))
                }
                Phase45::Flee { t, dir } => {
                    let t = t + dt;
                    let speed = a.peds.get(Sr2PedState::Run, 0).map_or(4.0, |c| c.root_speed.max(1.0));
                    let next = v.pos + dir * speed * dt;
                    // follow the ground; a step > 0.6 m (wall / kerb drop) -> slide along it (GUESSED, no nav)
                    match ground(next) {
                        Some(gy) if (gy - v.pos.y).abs() < 0.6 => v.pos = Vec3::new(next.x, gy, next.z),
                        _ => {}
                    }
                    v.yaw = dir.x.atan2(dir.z);
                    let pose = v.player.advance(&a.peds, rig, Sr2PedState::Run, speed, dt);
                    v.phase = Phase45::Flee { t, dir };
                    (pose, Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos))
                }
            };
            // cross-fade between phases
            let kind = std::mem::discriminant(&v.phase) != std::mem::discriminant(&ph);
            if kind {
                v.from = v.last.clone();
                v.fade = 0.0;
            }
            v.fade = (v.fade + dt / BLEND45).min(1.0);
            let pose = match &v.from {
                Some(f) if v.fade < 1.0 => blend_local(f, &pose, v.fade * v.fade * (3.0 - 2.0 * v.fade)),
                _ => pose,
            };
            v.last = Some(pose.clone());
            let pal = skin_matrices_mirror_x(rig, &global_from_local(rig, &pose));
            let pals = parts.iter().map(|p| p.slots.iter().map(|&s| pal.get(s as usize).copied().unwrap_or(Mat4::IDENTITY)).collect()).collect();
            self.draw.push((model, pals));
        }
        // remove runners that are far / out of view (never pop out in view unless 60 m+)
        self.victims.retain(|v| match v.phase {
            Phase45::Flee { t, .. } => {
                let d = v.pos.distance(player);
                !(t > FLEE_MAX45 && !visible(traffic, v.pos) || d > 60.0 && !visible(traffic, v.pos) || d > 120.0)
            }
            _ => v.pos.distance(player) < 150.0 || v.frame.w_axis.truncate().distance(player) < 150.0,
        });
    }
}

/// World position of rig bone `n` drawn with model matrix `m` (palette is X-mirrored: skin_matrices_mirror_x).
fn bone45(rig: &sr_anim::Rig, g: &[Mat4], m: Mat4, n: &str) -> Option<Vec3> {
    let p = g.get(rig.find(n)?)?.w_axis.truncate();
    Some(m.transform_point3(Vec3::new(-p.x, p.y, p.z)))
}

/// biketraffic45 per frame (from `frame`): hijacks reported by bike45 -> pull victim; update + draw list.
fn victims45_frame(bikes: &Bikes, traffic: &mut TrafficRuntime, focus: Vec3, dt: f32, physics: &PhysicsWorld) {
    if !victim45_on() {
        return;
    }
    let mut g = loose45();
    let l = g.get_or_insert_with(Loose45::default);
    if let Some((id, rider_m, at)) = bikes.jacked45()
        && l.last_jack != Some(at)
    {
        l.last_jack = Some(at);
        let v = bikes.view(id);
        let vel = v.map_or(Vec3::ZERO, |v| flat(v.forward).normalize_or_zero() * v.speed);
        // side: where the player stood (on foot) relative to the bike; default left (bike45 mount clip is left)
        let f = v.map_or(Vec3::Z, |v| flat(v.forward).normalize_or_zero());
        let left = Vec3::new(f.z, 0.0, -f.x);
        let side = match (l.foot, v) {
            (Some(p), Some(v)) if flat(p - v.pos).dot(left) < -0.2 => 1,
            _ => 0,
        };
        l.pull(rider_m, vel, side);
    }
    l.update(dt, focus, physics, traffic);
    // cars brake for riders standing / lying / running on the road (same brake points as the bikes)
    for v in &l.victims {
        let p = match v.phase { Phase45::Pull { .. } => v.frame.w_axis.truncate(), _ => v.pos };
        traffic.director.obstacles.push(p);
    }
}

#[cfg(test)]
mod tests {
    /// biketraffic43: retail bike share of SR2 Default Spawn (skips without an SR2 install).
    #[test]
    fn biketraffic43_retail_share() {
        let Some(t) = crate::sr2_cars::sr2_tables() else { eprintln!("no SR2 install - skipped"); return };
        for night in [false, true] {
            let cars = t.ambient_vehicles47(sr_formats::sr2_tables::SR2_DEFAULT_CATEGORY, night); // bike47
            let total: f32 = cars.iter().map(|a| a.weight).sum();
            let bikes: Vec<(String, f32, i32)> = cars.iter().filter(|a| t.vehicle(&a.name).is_some_and(|v| v.is_bike())).map(|a| (a.name.clone(), a.weight, a.cap)).collect();
            let bw: f32 = bikes.iter().map(|b| b.1).sum();
            eprintln!("biketraffic43 night={night}: {} vehicles total {total:.4}, bike weight {bw:.4} share {:.4}: {:?}", cars.len(), bw / total.max(1e-6), bikes);
            assert!(total > 0.0);
        }
    }

    /// biketraffic45: list SR2 anims.vpp_pc clip names for rider removal / fall / get-up / flee
    /// (+ bike jack clip lengths) into _engine_scratch/s45/sr2/biketraffic45/anims.txt. Needs the SR2 install.
    #[test]
    #[ignore]
    fn biketraffic45_dump_anims() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { eprintln!("no SR2 install"); return };
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("anims.vpp_pc");
        let keys = ["getup", "get_up", "gtup", "fall", "knock", "ragdoll", "flee", "cower", "eject", "extctd", "extct_pull", "land", "flinch", "dive", "hit_by", "lie", "prone", "_down", "stand"];
        let mut out = format!("{} entries\n", vpp.entries.len());
        let rig = crate::sr2_peds::load_rig2();
        for e in &vpp.entries {
            let n = e.name.to_ascii_lowercase();
            if keys.iter().any(|k| n.contains(k)) {
                let len = rig.as_ref().and_then(|r| vpp.read(e).ok().and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(&n, &d, r).ok())).map(|c| format!("{:.3}s mapped {} rm {:?}", c.duration(), c.mapped, c.anim.root_motion_translation));
                out += &format!("{} {:?}\n", e.name, len);
            }
        }
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s45/sr2/biketraffic45/anims.txt");
        std::fs::write(&p, out).expect("write");
        eprintln!("wrote {p:?}");
    }
}

// ======================================================================================
// bike53: knocked-off traffic riders fly as physics ragdolls (ragdoll.rs keyed extra bodies, same as the
// player's Crash53 in bike.rs), then the retail get-up (gml1_fl_bk_getup / gml1_fl_fr_getup by landing,
// 'back getup' / 'fwd getup' rows, cx5_bike53_sr2_bike_thrown53), then stand + run off as before.
// Only with STILWATER_BIKECRASH53=1 (else the s45 ballistic arc). Hook: Bikes::player_pose53 (app.rs).
// ======================================================================================

fn next_key53() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    u64::MAX - 5300 - N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 1000
}

/// rig-space global pose -> local (rotation, translation) per bone.
fn local_from_global53(rig: &sr_anim::Rig, g: &[Mat4]) -> Vec<(Quat, Vec3)> {
    rig.bones.iter().enumerate().map(|(i, b)| {
        let gi = g.get(i).copied().unwrap_or(Mat4::IDENTITY);
        let l = match b.parent.and_then(|p| g.get(p)) { Some(pm) => pm.inverse() * gi, None => gi };
        let (_, q, t) = l.to_scale_rotation_translation();
        (q.normalize(), t)
    }).collect()
}

/// bike53 hook (every frame, from Bikes::player_pose53): start / step / settle the thrown riders' ragdolls.
pub(crate) fn ragdoll53(ragdolls: &mut crate::ragdoll::Ragdolls, phys: &mut PhysicsWorld, dt: f32) {
    if !victim45_on() || !crate::bike::crash53_on() {
        return;
    }
    let dt = dt.clamp(0.0, 0.1);
    let mut g = loose45();
    let Some(l) = g.as_mut() else { return };
    let Some(a) = l.assets.as_ref() else { return };
    let rig = &a.rig;
    let (Some(pi), Some(hi)) = (rig.find("Pelvis"), rig.find("Head")) else { return };
    for v in l.victims.iter_mut() {
        let Phase45::Rag53 { t, started } = v.phase else { continue };
        if !started {
            let pose = a.eject.as_ref().map(|k| k.sample_local_trs(rig, k.duration())).unwrap_or_else(|| rig.bones.iter().map(|b| (Quat::IDENTITY, b.local_offset)).collect());
            let gl = global_from_local(rig, &pose);
            // job 6009 trace: the eject pose hangs ~1 m below the pelvis-height origin -> legs started inside the
            // ground patch and the body stopped at once (0.5 m travel at 8 m/s). Lift so the lowest bone clears the ground.
            let low = gl.iter().map(|m| m.w_axis.y).fold(f32::INFINITY, f32::min);
            let gy = phys.raycast_static(v.pos + Vec3::Y * 0.5, Vec3::NEG_Y, 4.0).map(|h| h.point.y);
            let mut at = v.pos;
            if let Some(gy) = gy.filter(|_| low.is_finite()) {
                at.y = at.y.max(gy + 0.15 - low);
            }
            let model = Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), at);
            if ragdolls.extra_start(v.key, rig, phys, model, &gl, v.vel * crate::bike::CRASH53_IMP) {
                log::info!("bike53: traffic rider ragdoll STARTED at {:.2?} launch {:.2?}", v.pos, v.vel);
                v.rag = Some((model, gl));
                v.phase = Phase45::Rag53 { t: 0.0, started: true };
            } else {
                log::info!("bike53: traffic rider ragdoll FAILED (limit / rig) -> s45 arc");
                v.phase = Phase45::Fly { vel: v.vel, t: 0.0 };
            }
            continue;
        }
        match ragdolls.extra_pose(v.key, dt) {
            Some(w) if w.len() > pi.max(hi) => {
                let pel = w[pi].w_axis.truncate();
                if v.world.is_empty() {
                    let f = Vec3::new(v.yaw.sin(), 0.0, v.yaw.cos());
                    v.local_fwd = w[pi].inverse().transform_vector3(f).normalize_or(Vec3::Z);
                }
                // speed over >= 0.1 s windows (a frame without a physics substep reads 0 m/s - job 6010 trace)
                v.pel_dt += dt;
                let sp = v.last_pel.map_or(0.0, |p| (pel - p).length() / v.pel_dt.max(1e-4));
                if v.last_pel.is_none() || v.pel_dt >= 0.1 {
                    v.still = if v.last_pel.is_some() && sp < 0.35 { v.still + v.pel_dt } else { 0.0 };
                    v.last_pel = Some(pel);
                    v.pel_dt = 0.0;
                }
                let mut model = v.rag.as_ref().map_or(Mat4::IDENTITY, |r| r.0);
                model.w_axis = (pel - Vec3::Y * 0.9).extend(1.0);
                v.rag = Some((model, crate::peds::rag_global(model, &w)));
                v.pos = pel;
                v.world = w;
                if (t * 4.0) as i32 != ((t + dt) * 4.0) as i32 {
                    log::info!("bike53: traffic rider ragdoll t {:.2} pelvis {pel:.2?} speed {sp:.2}", t + dt);
                }
                let t = t + dt;
                v.phase = Phase45::Rag53 { t, started: true };
                // same rest rule as the player crash (GUESSED = ragdoll.rs peds: >= 1.4 s, still 0.35 s, <= 6 s)
                if t >= 6.0 || (t >= 1.4 && v.still >= 0.35) {
                    ragdolls.extra_stop(v.key);
                    getup53(v, rig, phys, pi, hi, t);
                }
            }
            _ => {
                if v.world.len() > pi.max(hi) {
                    getup53(v, rig, phys, pi, hi, t);
                } else {
                    v.phase = Phase45::Fly { vel: v.vel, t: 0.0 };
                }
            }
        }
    }
    let live: Vec<u64> = l.victims.iter().filter(|v| matches!(v.phase, Phase45::Rag53 { started: true, .. })).map(|v| v.key).collect();
    for k in ragdolls.extra_keys() {
        // coord123 DEATHRAG123: only this module's rider ragdolls (was: every extra ragdoll not a live rider was stopped each frame -
        // mission actor death ragdolls (keys = actor ids >= mission ID_BASE) were dropped the frame they started).
        if k >= crate::mission::actors::ID_BASE && k < u64::MAX - 10_000 { continue; } // rider keys are u64::MAX - 5300 - n
        if !live.contains(&k) {
            ragdolls.extra_stop(k);
        }
    }
}

/// bike53: settled ragdoll -> re-root at the pelvis, face the get-up direction (peds rag_settle rule), fade in.
fn getup53(v: &mut Victim45, rig: &sr_anim::Rig, phys: &PhysicsWorld, pi: usize, hi: usize, t: f32) {
    let w = &v.world;
    let p = w[pi].w_axis.truncate();
    let head = w[hi].w_axis.truncate();
    let face_up = w[pi].transform_vector3(v.local_fwd).y >= 0.0;
    let along = Vec3::new(head.x - p.x, 0.0, head.z - p.z).normalize_or(Vec3::new(v.yaw.sin(), 0.0, v.yaw.cos()));
    let fwd = if face_up { -along } else { along };
    v.yaw = fwd.x.atan2(fwd.z);
    let gy = phys.raycast_static(p + Vec3::Y * 0.5, Vec3::NEG_Y, 4.0).map_or(p.y - 0.15, |h| h.point.y);
    v.pos = Vec3::new(p.x, gy, p.z);
    let model = Mat4::from_rotation_translation(Quat::from_rotation_y(v.yaw), v.pos);
    let local = local_from_global53(rig, &crate::peds::rag_global(model, w));
    v.from = Some(local.clone());
    v.last = Some(local);
    v.fade = 0.0;
    v.front = !face_up;
    v.rag = None;
    v.phase = Phase45::Getup { t: 0.0 };
    log::info!("bike53: traffic rider ragdoll settled after {t:.2} s at {:.2?} face_up {face_up} -> {} get-up", v.pos, if face_up { "back" } else { "front" });
}
