// SPDX-License-Identifier: Apache-2.0
//! col33: `STILWATER_COL33_LIVE=freeway|city` fast-drive collision streaming QA in the normal game loop.
//! Walk mode -> spawn a car -> get in -> the car is put on the nearest retail traffic lane of that
//! class (freeway = lane flag 0x10) and paced along a chain of lanes (straightest next lane) at
//! `STILWATER_COL33_SPEED` m/s (default 40 = 144 km/h; horizontal velocity + heading are set every
//! frame, the vehicle sim keeps doing suspension / gravity / ground). Counts DROP events (car more
//! than 2.5 m under the lane height = fell through / off the deck) and FREEZE events (vehicle sim
//! froze: no ground found), logs the collision streaming summary. Shots out/<STILWATER_COL33_TAG>_NN.png
//! every second. Run length `STILWATER_COL33_SECS` (default 40).

use glam::{Quat, Vec3};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use winit::keyboard::KeyCode;

#[derive(Default)]
struct Live {
    started: bool,
    fly: f32,
    settle: f32,
    t: f32,
    phase: u32,
    phase_t: f32,
    spawned: bool,
    route: Vec<Vec3>,
    idx: usize,
    offset: Option<f32>,
    drops: u32,
    in_drop: bool,
    freezes: u32,
    in_freeze: bool,
    dist: f32,
    last: Option<Vec3>,
    log_t: f32,
    shot_t: f32,
    shots: u32,
    worst: f32,
    hold_frames: u32,
    frames: u32,
    stuck: f32,    // drive39: REAL mode: seconds slow with throttle held
    reverse: f32,  // drive39: REAL mode: reversing out of a stuck spot
    stucks: u32,   // drive39
    max_off: f32,  // drive39: worst distance from the route line
}

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_COL33_LIVE").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// Chain of lanes of one class from the lane nearest `from`, always taking the straightest next lane.
fn build_route(g: &stilwater_traffic2::LaneGraph, from: Vec3, freeway: bool, len: f32) -> Vec<Vec3> {
    let class = |e: &stilwater_traffic2::LaneEdge| (e.speed_mps > 15.0) == freeway;
    let mut best: Option<(f32, usize, usize)> = None;
    for e in g.edges.iter().filter(|e| class(e)) {
        for (i, p) in e.polyline.iter().enumerate() {
            let d = flat(*p - from).length();
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, e.id, i));
            }
        }
    }
    let Some((_, mut e, i0)) = best else { return Vec::new() };
    let mut outs: HashMap<usize, Vec<usize>> = HashMap::new();
    for x in g.edges.iter().filter(|e| class(e)) {
        outs.entry(x.from).or_default().push(x.id);
    }
    let mut route: Vec<Vec3> = g.edges[e].polyline[i0..].to_vec();
    let mut seen = HashSet::new();
    seen.insert(e);
    let mut total = 0.0;
    while total < len {
        total = route.windows(2).map(|w| flat(w[1] - w[0]).length()).sum();
        let n = route.len();
        let dir = if n >= 2 { flat(route[n - 1] - route[n - 2]).normalize_or_zero() } else { Vec3::Z };
        let next = outs.get(&g.edges[e].to).into_iter().flatten().filter(|x| !seen.contains(*x)).max_by(|a, b| {
            let da = |id: usize| {
                let pl = &g.edges[id].polyline;
                pl.get(1.min(pl.len() - 1)).map_or(-1.0, |p| flat(*p - pl[0]).normalize_or_zero().dot(dir))
            };
            da(**a).total_cmp(&da(**b))
        });
        let Some(&nx) = next else { break };
        seen.insert(nx);
        e = nx;
        route.extend(g.edges[e].polyline.iter().skip(1));
    }
    // Resample to <= 4 m steps (smooth heading).
    let mut out = Vec::new();
    for w in route.windows(2) {
        let n = (flat(w[1] - w[0]).length() / 4.0).ceil().max(1.0) as usize;
        for k in 0..n {
            out.push(w[0].lerp(w[1], k as f32 / n as f32));
        }
    }
    if let Some(l) = route.last() {
        out.push(*l);
    }
    out
}

/// Returns (done, screenshot label).
pub fn frame(dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera, traffic: &crate::traffic::TrafficRuntime) -> (bool, Option<String>) {
    if !running() {
        return (false, None);
    }
    let mode = std::env::var("STILWATER_COL33_LIVE").unwrap_or_default().trim().to_string();
    let tag = std::env::var("STILWATER_COL33_TAG").unwrap_or_else(|_| format!("col33/{mode}"));
    let speed: f32 = std::env::var("STILWATER_COL33_SPEED").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(40.0);
    let secs: f32 = std::env::var("STILWATER_COL33_SECS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(40.0);
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        if !l.started {
            l.started = true;
            log::info!("col33 live: start {mode} speed {speed} m/s secs {secs} (col33 on: {})", crate::col33::on());
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(150));
                log::error!("col33 live: watchdog exit");
                crate::exit147(4);
            });
        }
        if blocked {
            return (false, None);
        }
        if !player.active && l.phase == 0 {
            l.fly += dt;
            if l.fly > 1.0 {
                l.fly = 0.0;
                player.toggle(camera);
                log::info!("col33 live: walk mode on");
            }
            return (false, None);
        }
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft, KeyCode::Space] {
            keys.remove(&k);
        }
        if l.settle < 4.0 {
            l.settle += dt;
            return (false, None);
        }
        l.t += dt;
        l.phase_t += dt;
        if l.t > 140.0 {
            log::error!("col33 live: timeout phase {}", l.phase);
            return (true, None);
        }
        match l.phase {
            0 => {
                // Route from the retail lane network.
                let Some(g) = traffic.director.graphs.get("retail") else {
                    if l.phase_t > 30.0 {
                        log::error!("col33 live: no retail lane network");
                        return (true, None);
                    }
                    return (false, None);
                };
                l.route = build_route(g, player.position(), mode == "freeway", speed * secs + 200.0);
                if l.route.len() < 10 {
                    log::error!("col33 live: no route");
                    return (true, None);
                }
                let len: f32 = l.route.windows(2).map(|w| flat(w[1] - w[0]).length()).sum();
                log::info!("col33 live: route {} pts {len:.0} m from ({:.1},{:.1},{:.1}) to ({:.1},{:.1},{:.1})", l.route.len(), l.route[0].x, l.route[0].y, l.route[0].z, l.route.last().unwrap().x, l.route.last().unwrap().y, l.route.last().unwrap().z);
                let d = l.route[1] - l.route[0];
                player.place(l.route[0] + Vec3::Y * 0.3, (-d.x).atan2(-d.z));
                l.phase = 1;
                l.phase_t = 0.0;
            }
            1 => {
                // Wait for ground at the start, spawn + enter a car.
                if l.phase_t < 3.0 {
                    return (false, None);
                }
                if !l.spawned {
                    l.spawned = drive.spawn_beside(player);
                    if !l.spawned && l.phase_t > 30.0 {
                        log::error!("col33 live: could not spawn a car");
                        return (true, None);
                    }
                    return (false, None);
                }
                if !drive.driving() {
                    l.fly += dt;
                    if !drive.in_sequence() && l.fly > 2.0 {
                        l.fly = 0.0;
                        drive.request_toggle();
                    }
                    return (false, None);
                }
                if drive.in_sequence() {
                    return (false, None);
                }
                // Put the car on the lane start, heading down the route.
                let Some(id) = drive.driving_id() else { return (false, None) };
                let d = flat(l.route[2] - l.route[0]).normalize_or_zero();
                if let Some(v) = player.physics_mut().vehicle_mut(id) {
                    v.sim.position = l.route[0] + Vec3::Y * 0.6;
                    v.sim.rotation = Quat::from_rotation_y(d.x.atan2(d.z));
                    v.sim.velocity = Vec3::ZERO;
                    v.sim.angular_velocity = Vec3::ZERO;
                }
                log::info!("col33 live: in the car at t {:.1}, on the route start", l.t);
                l.phase = 2;
                l.phase_t = 0.0;
            }
            2 => {
                // Settle on the lane, then measure the car-origin to lane-height offset.
                if l.phase_t < 2.5 {
                    return (false, None);
                }
                let Some((cp, _, _)) = drive.car_pose(player.physics()) else { return (false, None) };
                let ly = l.route[0].y;
                l.offset = Some(cp.y - ly);
                log::info!("col33 live: GO, car y {:.2} lane y {ly:.2} offset {:.2}; {}", cp.y, cp.y - ly, player.col33_summary());
                l.phase = 3;
                l.phase_t = 0.0;
            }
            3 => {
                let Some(id) = drive.driving_id() else {
                    log::error!("col33 live: lost the car");
                    return (true, None);
                };
                let Some((cp, sp, hd)) = drive.car_pose(player.physics()) else { return (false, None) };
                // drive39: STILWATER_COL33_REAL=1: really DRIVE the route with the keys (W/S/A/D/Space, normal handling)
                // instead of pacing the car - free-roam drive QA (lamp posts, props, handbrake, curbs).
                let real = std::env::var("STILWATER_COL33_REAL").is_ok_and(|v| v.trim() == "1");
                if !real { keys.insert(KeyCode::KeyW); }
                let adv = if real { 5.0 } else { 14.0 };
                // Advance along the route.
                while l.idx + 1 < l.route.len() {
                    let a = l.route[l.idx];
                    let ahead = flat(a - cp);
                    let seg = flat(l.route[(l.idx + 1).min(l.route.len() - 1)] - a);
                    if ahead.length() < adv || ahead.dot(seg) < 0.0 {
                        l.idx += 1;
                    } else {
                        break;
                    }
                }
                let end = l.idx + 1 >= l.route.len();
                let tgt = l.route[l.idx];
                let dir = flat(tgt - cp).normalize_or_zero();
                let ramp = (l.phase_t / 2.0).min(1.0);
                let frozen = player.physics().vehicle(id).is_some_and(|v| v.frozen);
                if real {
                    // drive39: pure pursuit on a look-ahead point, slow for the bend ahead, handbrake in sharp turns.
                    let n = l.route.len();
                    let look = (sp * 0.9).max(9.0);
                    let mut k = l.idx;
                    while k + 1 < n && flat(l.route[k] - cp).length() < look { k += 1; }
                    let d = flat(l.route[k] - cp);
                    let mut err = d.x.atan2(d.z).to_degrees() - hd;
                    while err > 180.0 { err -= 360.0; }
                    while err < -180.0 { err += 360.0; }
                    let a = flat(l.route[(l.idx + 1).min(n - 1)] - l.route[l.idx]).normalize_or_zero();
                    let b = flat(l.route[(l.idx + 9).min(n - 1)] - l.route[(l.idx + 7).min(n - 1)]).normalize_or_zero();
                    let bend = a.dot(b).clamp(-1.0, 1.0).acos().to_degrees();
                    let want = speed * (1.0 - bend / 90.0).clamp(0.3, 1.0);
                    if l.reverse > 0.0 {
                        l.reverse -= dt;
                        keys.insert(KeyCode::KeyS);
                        if err > 0.0 { keys.insert(KeyCode::KeyD); } else { keys.insert(KeyCode::KeyA); }
                    } else {
                        if sp < want - 0.5 { keys.insert(KeyCode::KeyW); } else if sp > want + 3.0 { keys.insert(KeyCode::KeyS); }
                        if err > 3.0 { keys.insert(KeyCode::KeyA); } else if err < -3.0 { keys.insert(KeyCode::KeyD); }
                        if err.abs() > 45.0 && sp > 8.0 { keys.insert(KeyCode::Space); }
                        l.stuck = if sp < 1.0 && l.phase_t > 3.0 { l.stuck + dt } else { 0.0 };
                        if l.stuck > 2.5 {
                            l.stuck = 0.0;
                            l.reverse = 1.5;
                            l.stucks += 1;
                            log::warn!("drive39 route: STUCK {} at ({:.1},{:.1},{:.1}) err {err:.0} | {}", l.stucks, cp.x, cp.y, cp.z, drive.qa33_telemetry(player.physics()).unwrap_or_default());
                        }
                    }
                    let near = l.route[l.idx.saturating_sub(3)..(l.idx + 3).min(n)].iter().map(|p| flat(*p - cp).length()).fold(f32::MAX, f32::min);
                    l.max_off = l.max_off.max(near);
                    if (l.phase_t * 2.0) as i32 != ((l.phase_t - dt) * 2.0) as i32 {
                        log::info!("drive39 route: t {:.1} sp {sp:.1} want {want:.1} err {err:.0} bend {bend:.0} off {near:.1} idx {}/{n} | {}", l.phase_t, l.idx, drive.qa33_telemetry(player.physics()).unwrap_or_default());
                    }
                }
                if let Some(v) = player.physics_mut().vehicle_mut(id).filter(|_| !real) {
                    if dir != Vec3::ZERO {
                        let f = v.sim.rotation * Vec3::Z;
                        let dy = dir.x.atan2(dir.z) - f.x.atan2(f.z);
                        v.sim.rotation = (Quat::from_rotation_y(dy) * v.sim.rotation).normalize();
                        v.sim.velocity = dir * speed * ramp + Vec3::Y * v.sim.velocity.y;
                        v.sim.angular_velocity.y = 0.0;
                    }
                }
                // Lane height at the nearest route point.
                let near = l.route[l.idx.saturating_sub(4)..(l.idx + 2).min(l.route.len())].iter().copied().min_by(|a, b| flat(*a - cp).length().total_cmp(&flat(*b - cp).length())).unwrap_or(tgt);
                let off = l.offset.unwrap_or(0.0);
                let below = (near.y + off) - cp.y; // > 0 = under the lane
                l.worst = l.worst.max(below);
                if below > 2.5 && flat(near - cp).length() < 8.0 {
                    if !l.in_drop {
                        l.drops += 1;
                        log::warn!("col33 live: DROP {} at ({:.1},{:.1},{:.1}) lane y {:.2} ({below:.1} m under); {}", l.drops, cp.x, cp.y, cp.z, near.y, player.col33_summary());
                    }
                    l.in_drop = true;
                } else if below < 1.0 {
                    l.in_drop = false;
                }
                if frozen && !l.in_freeze {
                    l.freezes += 1;
                    log::warn!("col33 live: FREEZE {} at ({:.1},{:.1},{:.1}); {}", l.freezes, cp.x, cp.y, cp.z, player.col33_summary());
                }
                l.in_freeze = frozen;
                l.frames += 1;
                if player.col33_holding() {
                    l.hold_frames += 1;
                }
                if let Some(p0) = l.last {
                    l.dist += flat(cp - p0).length();
                }
                l.last = Some(cp);
                l.log_t += dt;
                if l.log_t >= 0.5 {
                    l.log_t = 0.0;
                    log::info!("col33 live: t {:.1} speed {sp:.1} at ({:.1},{:.1},{:.1}) lane y {:.2} under {below:.2} frozen {frozen} hold {} dist {:.0}", l.phase_t, cp.x, cp.y, cp.z, near.y, player.col33_holding(), l.dist);
                }
                if l.phase_t >= secs || end {
                    log::info!(
                        "col33 RESULT mode {mode} col33 {} speed {speed} dist {:.0} m in {:.1} s: DROPS {} FREEZES {} worst-under {:.2} m hold-frames {}/{} | {}",
                        crate::col33::on(), l.dist, l.phase_t, l.drops, l.freezes, l.worst, l.hold_frames, l.frames, player.col33_summary()
                    );
                    if real { log::info!("drive39 route RESULT dist {:.0} m in {:.1} s, stuck {}, max off-route {:.1} m", l.dist, l.phase_t, l.stucks, l.max_off); }
                    return (true, None);
                }
                l.shot_t += dt;
                if l.shot_t >= 1.0 {
                    l.shot_t = 0.0;
                    l.shots += 1;
                    return (false, Some(format!("{tag}_{:02}", l.shots)));
                }
            }
            _ => {}
        }
        (false, None)
    })
}
