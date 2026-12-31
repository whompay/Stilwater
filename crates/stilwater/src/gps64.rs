// SPDX-License-Identifier: Apache-2.0
//! gps64 (session 64): SR1 radar / GPS retail-feel fixes + QA autopilot.
//! QA: `STILWATER_GPS64_QA=walk|drive` (with STILWATER_QA_LIVE + STILWATER_QA_ROUTE=stand) follows the GPS route:
//! walk = sprint along the dots (camera yaw steers), drive = spawn a car, enter, drive along the dots (A/D/W/S).
//! `STILWATER_GPS64_QA_WRONG=<s>` (drive): from that QA second on, steer AWAY from the route for 3 s (wrong turn).
//! Logs 'gps64 qa' lines once per second (pos, speed, dots, first-dot distance, recalcs).

use glam::Vec3;
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Mutex;
use winit::keyboard::KeyCode;

/// gps64: last route dots (copied by mission/gps.rs on every recalculation) for the QA autopilot.
pub static ROUTE: Mutex<Vec<Vec3>> = Mutex::new(Vec::new());
pub static RECALCS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// gps64: env switch helper, default ON (=0 = old behaviour).
pub fn flag(name: &str) -> bool {
    std::env::var(name).as_deref() != Ok("0")
}

#[derive(Default)]
struct Qa {
    t: f32,
    log_t: f32,
    spawned: bool,
    entered: bool,
    last_pos: Option<Vec3>,
    speed: f32,
    wp_set: bool,
}

thread_local! { static QA: RefCell<Qa> = RefCell::new(Qa::default()); }

fn mode() -> Option<String> {
    std::env::var("STILWATER_GPS64_QA").ok().map(|v| v.trim().to_owned()).filter(|v| !v.is_empty() && v != "0")
}

/// Lookahead target on the route: the first dot at least `ahead` m from `me` after the nearest dot.
fn target(me: Vec3, ahead: f32) -> Option<(Vec3, f32, usize)> {
    let r = ROUTE.lock().ok()?;
    if r.is_empty() { return None; }
    let flat = |a: Vec3, b: Vec3| (a.x - b.x).hypot(a.z - b.z);
    let (near, nd) = r.iter().enumerate().map(|(i, p)| (i, flat(*p, me))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    let t = r.iter().skip(near).find(|p| flat(**p, me) >= ahead).or(r.last())?;
    Some((*t, nd, r.len()))
}

pub fn qa_frame(dt: f32, blocked: bool, wp: &mut Option<[f32; 2]>, keys: &mut HashSet<KeyCode>, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) {
    let Some(mode) = mode() else { return };
    if blocked || !player.active { return; }
    if let Some([x, z]) = std::env::var("STILWATER_GPS64_WP").ok().and_then(|v| { let mut it = v.split_whitespace().filter_map(|w| w.parse::<f32>().ok()); Some([it.next()?, it.next()?]) }) {
        QA.with(|c| if !c.borrow().wp_set { c.borrow_mut().wp_set = true; *wp = Some([x, z]); log::info!("gps64 qa: waypoint {x} {z}"); });
    }
    QA.with(|c| {
        let mut q = c.borrow_mut();
        q.t += dt;
        let t = q.t;
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft] { keys.remove(&k); }
        let start: f32 = std::env::var("STILWATER_GPS64_QA_START").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(3.0);
        let wrong: Option<f32> = std::env::var("STILWATER_GPS64_QA_WRONG").ok().and_then(|v| v.trim().parse().ok());
        let car = drive.car_pose(player.physics());
        let me = car.map(|c| c.0).unwrap_or_else(|| player.position());
        if let Some(l) = q.last_pos { if dt > 0.0 { q.speed = q.speed * 0.8 + 0.2 * (me - l).length() / dt; } }
        q.last_pos = Some(me);
        let tg = target(me, if car.is_some() { 14.0 } else { 6.0 });
        if t - q.log_t >= 1.0 {
            q.log_t = t;
            log::info!("gps64 qa t {t:.1} mode {mode} pos ({:.1},{:.1},{:.1}) speed {:.1} m/s car {} dots {} first-dot {:.1} m recalcs {}",
                me.x, me.y, me.z, q.speed, car.is_some(), tg.map_or(0, |x| x.2), tg.map_or(-1.0, |x| x.1), RECALCS.load(std::sync::atomic::Ordering::Relaxed));
        }
        if t < start { return; }
        if mode == "drive" {
            if !q.spawned { q.spawned = drive.spawn_beside(player); if q.spawned { log::info!("gps64 qa: car spawned"); } return; }
            if !q.entered { if t > start + 1.0 { q.entered = true; drive.request_toggle(); log::info!("gps64 qa: F (enter)"); } return; }
            let Some((_, _, hdg)) = car else { return };
            let Some((goal, _, _)) = tg else { return };
            let h = hdg.to_radians();
            let f = [h.sin(), h.cos()];
            let right = [-f[1], f[0]];
            let d = [goal.x - me.x, goal.z - me.z];
            let fw = d[0] * f[0] + d[1] * f[1];
            let mut side = d[0] * right[0] + d[1] * right[1];
            let wrong_now = wrong.is_some_and(|w| (w..w + 3.0).contains(&t));
            if wrong_now { side = -side.abs() - 5.0; } // keep turning left (wrong turn)
            let ang = side.atan2(fw).to_degrees();
            if ang > 6.0 { keys.insert(KeyCode::KeyD); } else if ang < -6.0 { keys.insert(KeyCode::KeyA); }
            let max_v = if ang.abs() > 50.0 { 6.0 } else if ang.abs() > 20.0 { 11.0 } else { 22.0 };
            if q.speed < max_v { keys.insert(KeyCode::KeyW); } else if q.speed > max_v + 4.0 { keys.insert(KeyCode::KeyS); }
        } else if let Some((goal, _, _)) = tg {
            let d = goal - me;
            let want = (-d.x).atan2(-d.z).to_degrees();
            let diff = (want - camera.yaw_deg + 540.0).rem_euclid(360.0) - 180.0;
            camera.yaw_deg += diff * (dt * 6.0).min(1.0);
            keys.insert(KeyCode::KeyW);
            keys.insert(KeyCode::ShiftLeft);
        }
    });
}
