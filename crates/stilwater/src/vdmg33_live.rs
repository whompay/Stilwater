// SPDX-License-Identifier: Apache-2.0
//! car33: `STILWATER_VDMG33_LIVE=demo|crash` visible vehicle damage checks in the normal game loop.
//! - demo: walk mode, a car is put beside the player, 4 orbit shots (before), three synthetic
//!   crashes (front 16 m/s, driver side 12 m/s, rear 11 m/s) through the normal damage path,
//!   4 orbit shots (after).
//! - crash: get in, full throttle straight ahead (STILWATER_VDMG33_AT="x,z" = steer at that
//!   point) until the car stops hard or 10 s, wait, get out, 4 orbit shots of the car.
//! Screenshots out/<STILWATER_VDMG33_TAG>_<nn>.png.

use glam::{Quat, Vec3};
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
    spawn_t: f32,
    phase: u32,
    phase_t: f32,
    shots: u32,
    orbit: u32,
    car: Option<(Vec3, Quat)>,
    last_speed: f32,
    peak: f32,
    entered: bool,
    log_t: f32,
    hits: u32,
}

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_VDMG33_LIVE").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

fn yaw_to(d: Vec3) -> f32 {
    (-d.x).atan2(-d.z).to_degrees()
}

/// Camera on an orbit around the car: k = 0 front-left, 1 front-right, 2 rear-right, 3 rear-left.
fn orbit_cam(camera: &mut sr_render::FlyCamera, pos: Vec3, rot: Quat, k: u32) {
    let (sx, sz) = match k % 4 { 0 => (1.0, 1.0), 1 => (-1.0, 1.0), 2 => (-1.0, -1.0), _ => (1.0, -1.0) };
    let off = rot * Vec3::new(sx * 3.6, 0.0, sz * 4.6) + Vec3::Y * 2.1;
    let look = pos + Vec3::Y * 0.6;
    camera.pos = pos + off;
    let d = look - camera.pos;
    camera.yaw_deg = yaw_to(d);
    camera.pitch_deg = (d.y / d.length()).asin().to_degrees();
}

/// Returns (done, screenshot label).
pub fn frame(dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) -> (bool, Option<String>) {
    if !running() {
        return (false, None);
    }
    let mode = std::env::var("STILWATER_VDMG33_LIVE").unwrap_or_default().trim().to_string();
    let tag = std::env::var("STILWATER_VDMG33_TAG").unwrap_or_else(|_| format!("car33/{mode}"));
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        if !l.started {
            l.started = true;
            log::info!("car33 live: start {mode}");
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(140));
                log::error!("car33 live: watchdog exit");
                crate::exit147(4);
            });
        }
        if blocked {
            return (false, None);
        }
        if !player.active && !l.entered {
            l.fly += dt;
            if l.fly > 1.0 {
                l.fly = 0.0;
                player.toggle(camera);
                log::info!("car33 live: walk mode on");
            }
            return (false, None);
        }
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft, KeyCode::Space] {
            keys.remove(&k);
        }
        if l.settle < 5.0 {
            l.settle += dt;
            return (false, None);
        }
        l.t += dt;
        let t = l.t;
        if !l.spawned {
            l.spawned = drive.spawn_beside(player);
            l.spawn_t = t;
            if l.spawned {
                log::info!("car33 live: car spawned at t {t:.1}");
            } else if t > 30.0 {
                log::error!("car33 live: could not spawn a car");
                return (true, None);
            }
            return (false, None);
        }
        if t > 120.0 {
            log::error!("car33 live: timeout phase {}", l.phase);
            return (true, None);
        }
        let me = player.position();
        l.phase_t += dt;
        // play141b (#206): STILWATER_VDMG141_DOORS=<0..1> opens both front doors of the damaged demo car for the 'after' shots.
        if mode == "demo" && l.phase == 3 && let Some(f) = std::env::var("STILWATER_VDMG141_DOORS").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            drive.qa141_doors(player.physics(), me, [f, f]);
        }
        // Orbit phases: free fly camera (the walk follow camera would re-aim at the player).
        let orbiting = matches!((mode.as_str(), l.phase), ("demo", 1) | ("demo", 2) | ("demo", 3) | ("crash", 4));
        if orbiting && player.active && !drive.driving() {
            player.toggle(camera);
            l.entered = true;
        }
        // Orbit phase helper: 4 shots, one every 0.35 s (camera set, shot on the next step).
        let mut orbit = |l: &mut Live, camera: &mut sr_render::FlyCamera, label: &str| -> Option<Option<String>> {
            let (pos, rot) = l.car?;
            drive.set_cam_locked(true);
            orbit_cam(camera, pos, rot, l.orbit);
            if l.phase_t >= 0.35 {
                l.phase_t = 0.0;
                l.shots += 1;
                let k = l.orbit;
                l.orbit += 1;
                log::info!("car33 live: shot {} {label} orbit {k}", l.shots);
                return Some(Some(format!("{tag}_{:02}_{label}{k}", l.shots)));
            }
            Some(None)
        };
        match (mode.as_str(), l.phase) {
            ("demo", 0) => {
                l.car = drive.qa33_car(player.physics(), me);
                if l.phase_t > 1.0 && l.car.is_some() {
                    l.phase = 1;
                    l.phase_t = 0.0;
                    l.orbit = 0;
                }
            }
            ("demo", 1) | ("demo", 3) | ("crash", 4) => {
                let label = if l.phase == 1 { "before" } else { "after" };
                let r = orbit(&mut l, camera, label);
                if l.orbit >= 4 && l.phase_t > 0.3 {
                    l.phase += 1;
                    l.phase_t = 0.0;
                    l.orbit = 0;
                }
                if let Some(s) = r.flatten() {
                    return (false, Some(s));
                }
            }
            ("demo", 2) => {
                // keep the camera still while the hits land
                if let Some((pos, rot)) = l.car { orbit_cam(camera, pos, rot, 0); }
                let p = player.physics();
                let due = (l.phase_t / 0.25) as u32;
                if l.hits < 3 && due >= l.hits {
                    let mut hits = [(Vec3::NEG_Z, 16.0), (Vec3::NEG_X, 12.0), (Vec3::Z, 11.0)];
                    // play141b (#206): STILWATER_VDMG141_HIT=1 = the 2nd hit lands on the driver-side front corner / A-pillar (door hinge)
                    if std::env::var("STILWATER_VDMG141_HIT").is_ok_and(|v| v.trim() == "1") { hits[1] = (Vec3::new(-1.0, 0.0, -1.0).normalize(), 16.0); }
                    let (dir, sp) = hits[l.hits as usize]; // front, driver side (+X), rear
                    drive.qa33_hit(p, me, dir, sp);
                    l.hits += 1;
                }
                if l.phase_t > 1.0 {
                    let (d, g) = drive.qa33_state(player.physics(), me);
                    log::info!("car33 live: demo hits done: {d} dents, {g} panes broken");
                    l.phase = 3;
                    l.phase_t = 0.0;
                }
            }
            ("demo", _) | ("crash", 5) => {
                let (d, g) = drive.qa33_state(player.physics(), l.car.map_or(me, |c| c.0));
                log::info!("car33 RESULT {mode}: {d} dents, {g} panes broken, {} shots", l.shots);
                return (true, None);
            }
            ("feel", 0) | ("crash", 0) | ("cam", 0) | ("turn", 0) => { // drive34: + cam // drive35: + turn
                if !drive.driving() {
                    if l.phase_t > 1.0 && !drive.in_sequence() {
                        drive.request_toggle();
                        l.phase_t = 0.0;
                        l.entered = true;
                    }
                } else if !drive.in_sequence() {
                    l.phase = 1;
                    l.phase_t = 0.0;
                    log::info!("car33 live: driving at t {t:.1}");
                }
            }
            ("crash", 1) => {
                let Some((cp, sp, hd)) = drive.car_pose(player.physics()) else { return (false, None) };
                // drive38: STILWATER_VDMG38_HOLD=secs keeps the throttle on after a crash (wall climb QA), logs y + telemetry.
                let hold38: Option<f32> = std::env::var("STILWATER_VDMG38_HOLD").ok().and_then(|v| v.trim().parse().ok());
                keys.insert(KeyCode::KeyW);
                if let Some((x, z)) = std::env::var("STILWATER_VDMG33_AT").ok().and_then(|v| {
                    let mut it = v.split(',').map(|s| s.trim().parse::<f32>());
                    Some((it.next()?.ok()?, it.next()?.ok()?))
                }) {
                    let d = Vec3::new(x - cp.x, 0.0, z - cp.z);
                    let mut err = d.x.atan2(d.z).to_degrees() - hd;
                    while err > 180.0 { err -= 360.0; }
                    while err < -180.0 { err += 360.0; }
                    if err > 4.0 { keys.insert(KeyCode::KeyA); } else if err < -4.0 { keys.insert(KeyCode::KeyD); }
                }
                l.peak = l.peak.max(sp);
                let crashed = l.last_speed - sp > 4.0 * (dt / 0.016).max(0.5) || (l.peak > 8.0 && sp < l.peak * 0.4);
                l.last_speed = sp;
                l.log_t += dt;
                if l.log_t > 0.5 {
                    l.log_t = 0.0;
                    log::info!("car33 live: t {:.1} speed {sp:.1} peak {:.1} at ({:.1},{:.1})", l.phase_t, l.peak, cp.x, cp.z);
                    if hold38.is_some() { log::info!("drive38 hold: t {:.1} y {:.2} {}", l.phase_t, cp.y, drive.qa33_telemetry(player.physics()).unwrap_or_default()); }
                }
                if (crashed && hold38.is_none()) || l.phase_t > hold38.unwrap_or(10.0) {
                    log::info!("car33 live: crash/stop at {:.1} s speed {sp:.1} (peak {:.1})", l.phase_t, l.peak);
                    l.phase = 2;
                    l.phase_t = 0.0;
                }
                if (l.phase_t * 2.0) as i32 != ((l.phase_t - dt) * 2.0) as i32 {
                    l.shots += 1;
                    return (false, Some(format!("{tag}_{:02}_drive", l.shots)));
                }
            }
            ("cam", 1) => {
                // drive34: chase-camera QA. Straight 3 s, left turn 2.5 s, straight 1.5 s, right turn 2 s,
                // straight. STILWATER_CARCAM34_JITTER=1 nudges the camera yaw 0.4 deg every 0.5 s (mouse noise).
                let t1 = l.phase_t;
                let steer = match t1 { t if (3.0..5.5).contains(&t) => 1, t if (7.0..9.0).contains(&t) => -1, _ => 0 };
                keys.insert(KeyCode::KeyW);
                if steer > 0 { keys.insert(KeyCode::KeyA); } else if steer < 0 { keys.insert(KeyCode::KeyD); }
                if steer == 0 && t1 < 3.0 {
                    if let (Some((cp, _, hd)), Some((x, z))) = (drive.car_pose(player.physics()), std::env::var("STILWATER_VDMG33_AT").ok().and_then(|v| {
                        let mut it = v.split(',').map(|s| s.trim().parse::<f32>());
                        Some((it.next()?.ok()?, it.next()?.ok()?))
                    })) {
                        let d = Vec3::new(x - cp.x, 0.0, z - cp.z);
                        let mut err = d.x.atan2(d.z).to_degrees() - hd;
                        while err > 180.0 { err -= 360.0; }
                        while err < -180.0 { err += 360.0; }
                        if err > 4.0 { keys.insert(KeyCode::KeyA); } else if err < -4.0 { keys.insert(KeyCode::KeyD); }
                    }
                }
                if std::env::var("STILWATER_CARCAM34_JITTER").is_ok_and(|v| v == "1") && (t1 * 2.0) as i32 != ((t1 - dt) * 2.0) as i32 {
                    camera.yaw_deg += 0.4;
                }
                l.log_t += dt;
                if l.log_t >= 0.25 {
                    l.log_t = 0.0;
                    if let Some((cp, sp, hd)) = drive.car_pose(player.physics()) {
                        let to = cp + Vec3::Y * 0.8 - camera.pos;
                        let f = camera.forward();
                        let off_h = (to.x.atan2(to.z) - f.x.atan2(f.z)).to_degrees();
                        let off_h = (off_h + 540.0).rem_euclid(360.0) - 180.0;
                        let behind = (camera.yaw_deg - (hd + 180.0) + 540.0).rem_euclid(360.0) - 180.0;
                        let dist = Vec3::new(to.x, 0.0, to.z).length();
                        log::info!("drive34 cam t {t1:.2} steer {steer} speed {sp:.1} heading {hd:.0} camyaw {:.0} lag {behind:+.1} deg dist {dist:.2} m off_h {off_h:+.1} deg fov {:.0}", camera.yaw_deg, camera.fov_y_deg);
                        if sp.abs() < 1.0 { log::info!("drive34 slow at ({:.1},{:.1},{:.1}) {}", cp.x, cp.y, cp.z, drive.qa33_telemetry(player.physics()).unwrap_or_default()); }
                    }
                }
                if (t1 * 2.0) as i32 != ((t1 - dt) * 2.0) as i32 && t1 > 0.9 {
                    l.shots += 1;
                    return (false, Some(format!("{tag}_{:02}", l.shots)));
                }
                if t1 > 10.6 {
                    log::info!("drive34 RESULT cam done");
                    return (true, None);
                }
            }
            ("turn", 1) => {
                // drive35: turning QA. Throttle straight STILWATER_TURN35_THR s (heading hold to AT), then hold
                // throttle + full steer (STILWATER_TURN35_SIDE 1 = A, -1 = D) for STILWATER_TURN35_HOLD s.
                // Logs speed, yaw rate, heading, radius = v / yaw rate every 0.25 s.
                let f = |n: &str, d: f32| std::env::var(n).ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(d);
                let (a, side, hold) = (f("STILWATER_TURN35_THR", 2.0), f("STILWATER_TURN35_SIDE", 1.0), f("STILWATER_TURN35_HOLD", 4.0));
                let thr_on = f("STILWATER_TURN35_THROTTLE", 1.0) > 0.5;
                let t1 = l.phase_t;
                let mut steer = if t1 >= a && t1 < a + hold { side as i32 } else { 0 };
                // STILWATER_TURN35_SLALOM=p: during the hold, steer for p s, then the other way for p s, ...
                let sl = f("STILWATER_TURN35_SLALOM", 0.0);
                if sl > 0.0 && steer != 0 && ((t1 - a) / sl) as i32 % 2 == 1 { steer = -steer; }
                if t1 < a || thr_on { keys.insert(KeyCode::KeyW); }
                // STILWATER_TURN35_PAD=x: steer with an analog pad stick at deflection x instead of the A/D keys.
                let pad = f("STILWATER_TURN35_PAD", 0.0);
                if pad > 0.0 && steer != 0 {
                    drive.pad_steer35 = Some(steer as f32 * pad);
                } else if steer > 0 { keys.insert(KeyCode::KeyA); } else if steer < 0 { keys.insert(KeyCode::KeyD); }
                if steer == 0 && t1 < a {
                    if let (Some((cp, _, hd)), Some((x, z))) = (drive.car_pose(player.physics()), std::env::var("STILWATER_VDMG33_AT").ok().and_then(|v| {
                        let mut it = v.split(',').map(|s| s.trim().parse::<f32>());
                        Some((it.next()?.ok()?, it.next()?.ok()?))
                    })) {
                        let d = Vec3::new(x - cp.x, 0.0, z - cp.z);
                        let mut err = d.x.atan2(d.z).to_degrees() - hd;
                        while err > 180.0 { err -= 360.0; }
                        while err < -180.0 { err += 360.0; }
                        if err > 4.0 { keys.insert(KeyCode::KeyA); } else if err < -4.0 { keys.insert(KeyCode::KeyD); }
                    }
                }
                l.log_t += dt;
                let tel = drive.qa33_telemetry(player.physics()).unwrap_or_default();
                if l.log_t >= 0.25 || (tel.contains("impacts [n") && l.log_t >= 0.1) {
                    l.log_t = 0.0;
                    if let Some((cp, sp, hd)) = drive.car_pose(player.physics()) {
                        log::info!("drive35 turn t {t1:.2} steer {steer} at ({:.1},{:.1},{:.1}) hd {hd:.0} sp {sp:.1} dt {:.4} | {}", cp.x, cp.y, cp.z, dt, drive.qa33_telemetry(player.physics()).unwrap_or_default());
                    }
                }
                // play141b (#205): STILWATER_STEER141_CAM=1 = locked camera in front of the windscreen, looking at the driver's arms.
                if std::env::var("STILWATER_STEER141_CAM").is_ok_and(|v| v.trim() == "1") && let Some((cp, rot)) = drive.qa33_car(player.physics(), player.position()) {
                    drive.set_cam_locked(true);
                    // fix173 QA (#205 wheel LOOK): STILWATER_STEER173_CAM=ox,oy,oz,tx,ty,tz = camera + target in car space
                    let o173: Vec<f32> = std::env::var("STILWATER_STEER173_CAM").ok().map(|v| v.split(',').filter_map(|s| s.trim().parse().ok()).collect()).unwrap_or_default();
                    let (co, ct) = if o173.len() == 6 { (Vec3::new(o173[0], o173[1], o173[2]), Vec3::new(o173[3], o173[4], o173[5])) } else { (Vec3::new(0.9, 1.25, 2.3), Vec3::new(0.4, 0.45, -0.2)) };
                    camera.pos = cp + rot * co;
                    let d = cp + rot * ct - camera.pos;
                    camera.yaw_deg = yaw_to(d);
                    camera.pitch_deg = (d.y / d.length()).asin().to_degrees();
                }
                if (t1 * 2.0) as i32 != ((t1 - dt) * 2.0) as i32 && t1 > 0.9 {
                    l.shots += 1;
                    return (false, Some(format!("{tag}_{:02}", l.shots)));
                }
                if t1 > a + hold + 1.0 {
                    log::info!("drive35 RESULT turn done");
                    return (true, None);
                }
            }
            ("feel", 1) => {
                // car33 drive feel: scripted inputs + telemetry every 0.25 s.
                // drive34: STILWATER_FEEL34_THR=secs of straight throttle first (default 1.7 = car33 route).
                let t1 = l.phase_t;
                let a = std::env::var("STILWATER_FEEL34_THR").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.7);
                let t1 = t1 - (a - 1.7);
                let (thr, steer, brake, hb) = match t1 {
                    t if t < 1.7 => (true, 0, false, false),
                    t if t < 3.2 => (false, 1, false, true),
                    t if t < 4.5 => (true, 0, false, false),
                    _ => (false, 0, false, false),
                };
                if thr { keys.insert(KeyCode::KeyW); }
                if brake { keys.insert(KeyCode::KeyS); }
                if hb { keys.insert(KeyCode::Space); }
                if steer > 0 { keys.insert(KeyCode::KeyA); } else if steer < 0 { keys.insert(KeyCode::KeyD); }
                // No scripted steer: keep heading for STILWATER_VDMG33_AT="x,z" (down the street).
                if steer == 0 && t1 < 1.7 {
                    if let (Some((cp, _, hd)), Some((x, z))) = (drive.car_pose(player.physics()), std::env::var("STILWATER_VDMG33_AT").ok().and_then(|v| {
                        let mut it = v.split(',').map(|s| s.trim().parse::<f32>());
                        Some((it.next()?.ok()?, it.next()?.ok()?))
                    })) {
                        let d = Vec3::new(x - cp.x, 0.0, z - cp.z);
                        let mut err = d.x.atan2(d.z).to_degrees() - hd;
                        while err > 180.0 { err -= 360.0; }
                        while err < -180.0 { err += 360.0; }
                        if err > 4.0 { keys.insert(KeyCode::KeyA); } else if err < -4.0 { keys.insert(KeyCode::KeyD); }
                    }
                }
                l.log_t += dt;
                if l.log_t >= 0.25 {
                    l.log_t = 0.0;
                    let pos = drive.car_pose(player.physics()).map_or(Vec3::ZERO, |p| p.0);
                    log::info!("car33 feel t {t1:.2} [{}{}{}{}] at ({:.1},{:.1},{:.1}) {}", if thr { "W" } else { "" }, if brake { "S" } else { "" }, if hb { "H" } else { "" }, match steer { 1 => "A", -1 => "D", _ => "" }, pos.x, pos.y, pos.z, drive.qa33_telemetry(player.physics()).unwrap_or_default());
                }
                if (t1 * 4.0) as i32 != ((t1 - dt) * 4.0) as i32 && t1 > 1.2 {
                    l.shots += 1;
                    return (false, Some(format!("{tag}_{:02}", l.shots)));
                }
                if t1 > 5.0 {
                    log::info!("car33 RESULT feel done");
                    return (true, None);
                }
            }
            ("crash", 2) => {
                if l.phase_t > 1.5 {
                    drive.request_toggle();
                    l.phase = 3;
                    l.phase_t = 0.0;
                }
            }
            ("crash", 3) => {
                if !drive.driving() && !drive.in_sequence() && l.phase_t > 1.0 {
                    l.car = drive.qa33_car(player.physics(), player.position());
                    l.phase = 4;
                    l.phase_t = 0.0;
                    l.orbit = 0;
                } else if l.phase_t > 8.0 {
                    l.phase = 5;
                }
            }
            _ => return (true, None),
        }
        (false, None)
    })
}
