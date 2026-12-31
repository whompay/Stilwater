// SPDX-License-Identifier: Apache-2.0
//! police35: `STILWATER_POLICE35_LIVE=chase` police chase harness in the normal game loop.
//! Walk mode, a car is spawned beside the player, he gets in and drives along the lanes (mostly straight
//! on) at STILWATER_P35_SPEED m/s (default 13) from the start; the wanted level comes from
//! STILWATER_POLICE33_QA=<secs>:<level>. After STILWATER_P35_DRIVE s (default 40) he stops for
//! STILWATER_P35_STOP s (default 12: cops pull up and get out), then drives on for STILWATER_P35_AGAIN s
//! (default 15: officers run back, get in, chase again). Every STILWATER_P35_EVERY s (default 2) a
//! screenshot, every other one from a camera 9 m in front of the car looking back (cops behind).
//! Screenshots out/<STILWATER_P35_TAG>_<nn>[r].png. Log tag 'police35 live'.

use glam::Vec3;
use std::cell::RefCell;
use std::collections::HashSet;
use winit::keyboard::KeyCode;

#[derive(Default)]
struct Live {
    started: bool,
    fly: f32,
    settle: f32,
    t: f32,
    spawned: bool,
    phase: u32,
    phase_t: f32,
    shots: u32,
    entered: bool,
    path: Vec<Vec3>,
    seed: u32,
    shot_t: f32,
    rear: bool,
    rear_n: u32,
    log_t: f32,
    path_t: f32,
    blocked_t: f32, // police37
}

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_POLICE35_LIVE").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

fn envf(n: &str, d: f32) -> f32 { std::env::var(n).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

/// Before drive.frame: driving keys. Returns (done, screenshot label).
pub fn frame(dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera, traffic: &crate::traffic::TrafficRuntime) -> (bool, Option<String>) {
    if !running() { return (false, None); }
    let tag = std::env::var("STILWATER_P35_TAG").unwrap_or_else(|_| "p35/c".into());
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        if !l.started {
            l.started = true;
            log::info!("police35 live: start");
            std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_secs(170)); log::error!("police35 live: watchdog exit"); crate::exit147(4); });
        }
        l.rear_n = l.rear_n.saturating_sub(1);
        l.rear = l.rear_n > 0; // the shot is taken a frame later: hold the rear camera for 2 frames
        if blocked { return (false, None); }
        if !player.active && !l.entered {
            l.fly += dt;
            if l.fly > 1.0 { l.fly = 0.0; player.toggle(camera); log::info!("police35 live: walk mode on"); }
            return (false, None);
        }
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft, KeyCode::Space] { keys.remove(&k); }
        if l.settle < 5.0 { l.settle += dt; return (false, None); }
        l.t += dt;
        let t = l.t;
        if !l.spawned {
            l.spawned = drive.spawn_beside(player);
            if l.spawned { log::info!("police35 live: car spawned at t {t:.1}"); } else if t > 30.0 { log::error!("police35 live: no car"); return (true, None); }
            return (false, None);
        }
        if t > 160.0 { log::error!("police35 live: timeout phase {}", l.phase); return (true, None); }
        l.phase_t += dt;
        let (drive_s, stop_s, again_s) = (envf("STILWATER_P35_DRIVE", 40.0), envf("STILWATER_P35_STOP", 12.0), envf("STILWATER_P35_AGAIN", 15.0));
        let mut go = false;
        match l.phase {
            0 => {
                if !drive.driving() {
                    if l.phase_t > 1.0 && !drive.in_sequence() { drive.request_toggle(); l.phase_t = 0.0; l.entered = true; }
                } else if !drive.in_sequence() { l.phase = 1; l.phase_t = 0.0; log::info!("police35 live: driving at t {t:.1}"); }
                return (false, None);
            }
            1 => { go = true; if l.phase_t > drive_s { l.phase = 2; l.phase_t = 0.0; log::info!("police35 live: STOP at t {t:.1}"); } }
            2 => { if l.phase_t > stop_s { l.phase = 3; l.phase_t = 0.0; l.path.clear(); log::info!("police35 live: DRIVE AGAIN at t {t:.1}"); } }
            3 => { go = true; if l.phase_t > again_s { log::info!("police35 live: RESULT done at t {t:.1} ({} shots)", l.shots); return (true, None); } }
            _ => {}
        }
        let Some((cp, sp, hd)) = drive.car_pose(player.physics()) else { return (false, None) };
        let fwd = Vec3::new(hd.to_radians().sin(), 0.0, hd.to_radians().cos());
        if go {
            // follow the lane path; rebuild when off it / near its end
            let near = l.path.iter().enumerate().map(|(i, p)| (p.with_y(0.0).distance(cp.with_y(0.0)), i)).min_by(|a, b| a.0.total_cmp(&b.0));
            l.path_t += dt;
            if near.is_none_or(|(d, i)| (d > 8.0 && l.path_t > 1.5) || i + 6 >= l.path.len()) {
                l.path_t = 0.0;
                l.seed = l.seed.wrapping_add(7);
                l.path = traffic.director.qa_path35(cp, fwd, 400.0, l.seed);
                log::info!("police35 live: path {} points from {cp:.0}", l.path.len());
            }
            let i = l.path.iter().enumerate().map(|(i, p)| (p.with_y(0.0).distance(cp.with_y(0.0)), i)).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(0, |x| x.1);
            let look = ((sp.abs() * 0.8).clamp(8.0, 16.0) / 4.0) as usize;
            if let Some(tp) = l.path.get((i + look).min(l.path.len().saturating_sub(1))) {
                let d = *tp - cp;
                let mut err = d.x.atan2(d.z).to_degrees() - hd;
                while err > 180.0 { err -= 360.0; }
                while err < -180.0 { err += 360.0; }
                if err > 3.0 { keys.insert(KeyCode::KeyA); } else if err < -3.0 { keys.insert(KeyCode::KeyD); }
                let want = if err.abs() > 30.0 { 7.0 } else { envf("STILWATER_P35_SPEED", 13.0) };
                // a traffic car close ahead (not a cop): brake and wait (pushing it destroys our car)
                let blocked = traffic.director.cars.iter().any(|c| {
                    let d = (c.sim.position - cp).with_y(0.0);
                    !traffic.cop_cars34.contains(&c.id) && d.dot(fwd) > 0.0 && d.dot(fwd) < 4.0 + sp * 0.8 && (d - fwd * d.dot(fwd)).length() < 2.2
                });
                // police37: a stopped traffic car that waits for us = deadlock (3588 stood 60 s) -> after 3 s blocked drive on
                if blocked { l.blocked_t += dt; } else { l.blocked_t = 0.0; }
                let blocked = blocked && l.blocked_t < 3.0;
                if blocked { keys.insert(KeyCode::KeyS); }
                else if sp < want { keys.insert(KeyCode::KeyW); } else if sp > want + 3.0 { keys.insert(KeyCode::KeyS); }
            }
        } else if sp > 0.5 {
            keys.insert(KeyCode::KeyS);
        }
        l.log_t += dt;
        if l.log_t >= 1.0 {
            l.log_t = 0.0;
            let cops: Vec<String> = traffic.cop_cars34.iter().filter_map(|&id| traffic.car_pose34(id).map(|(p, _, s, _)| {
                // police36: + closing speed, traffic desired speed / limit reason, route length (diagnose falling back)
                let (des, lim, rl, ah, close) = traffic.director.car(id).map(|c| (c.dbg_desired, c.dbg_limit, c.route.len(), c.dbg_ahead, c.sim.velocity.with_y(0.0).dot((cp - p).with_y(0.0).normalize_or_zero()))).unwrap_or((0.0, 0, 0, 0, 0.0));
                format!("{id}:{:.1}m@{:.1} cl {close:.1} des {des:.1} lim {lim} ah {ah} rt {rl}", p.distance(cp), s)
            })).collect();
            log::info!("police35 live: t {t:.1} phase {} car at ({:.0},{:.0},{:.0}) {sp:.1} m/s blk {:.1}, cop cars [{}]", l.phase, cp.x, cp.y, cp.z, l.blocked_t, cops.join(" "));
        }
        l.shot_t += dt;
        if l.shot_t >= envf("STILWATER_P35_EVERY", 2.0) {
            l.shot_t = 0.0;
            l.shots += 1;
            l.rear = l.shots % 2 == 0;
            if l.rear { l.rear_n = 3; }
            return (false, Some(format!("{tag}_{:02}{}", l.shots, if l.rear { "r" } else { "" })));
        }
        (false, None)
    })
}

/// After drive.frame / police: on a 'rear' shot frame, put the camera 9 m in front of the car looking back.
pub fn camera(player: &crate::player::Player, drive: &crate::drive::Drive, camera: &mut sr_render::FlyCamera) {
    if !running() || !LIVE.with(|c| c.borrow().rear) { return; }
    let Some((cp, _, hd)) = drive.car_pose(player.physics()) else { return };
    let fwd = Vec3::new(hd.to_radians().sin(), 0.0, hd.to_radians().cos());
    camera.pos = cp + fwd * 9.0 + Vec3::Y * 3.5;
    let d = (cp - fwd * 20.0) - camera.pos;
    camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
    camera.pitch_deg = (d.y / d.length()).asin().to_degrees();
}
