// SPDX-License-Identifier: Apache-2.0
//! veh21: `STILWATER_VEH21_LIVE=walk|drive|driver` vehicle collision / driver checks in the NORMAL
//! game loop (app.rs; only drives input + camera and captures, no gameplay change).
//! - walk: walk mode on; 3 times pick the nearest traffic car and walk/run straight at it for 7 s
//!   (camera aimed at the car). Logs whether the player's feet ever get inside a car footprint
//!   ("inside" frames) - with car colliders this stays 0.
//! - drive: press F (get into / spawn a car), drive at the nearest traffic car ahead for 16 s,
//!   logs pushes (momentum given to AI cars) and player car speed.
//! - driver: fly camera close beside the nearest moving traffic car's driver door (driver close-ups).
//! Screenshots out/<STILWATER_VEH21_TAG>_<nn>.png every STILWATER_VEH21_EVERY s (default 1).

use glam::{Quat, Vec3};
use std::collections::HashSet;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub struct Live {
    init: bool,
    mode: String,
    tag: String,
    every: f32,
    t: f32,
    fly: f32,
    wait: f32,
    shots: u32,
    seg: i32,
    target: Option<u32>,
    tried: Vec<u32>,
    inside: u32,
    frames: u32,
    min_surf: f32,
    log_t: f32,
    entered: bool,
    steer_sign: f32,
    pushes0: u32,
}

fn yaw_to(d: Vec3) -> f32 {
    (-d.x).atan2(-d.z).to_degrees()
}

impl Live {
    pub fn running(&self) -> bool {
        std::env::var("STILWATER_VEH21_LIVE").is_ok_and(|v| !v.trim().is_empty())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera, drive: &mut crate::drive::Drive, traffic: &crate::traffic::TrafficRuntime) -> (bool, Option<String>) {
        if !self.init {
            self.init = true;
            self.mode = std::env::var("STILWATER_VEH21_LIVE").unwrap_or_default().trim().to_string();
            self.tag = std::env::var("STILWATER_VEH21_TAG").unwrap_or_else(|_| format!("veh21/{}", self.mode));
            self.every = std::env::var("STILWATER_VEH21_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0);
            self.min_surf = f32::MAX;
            self.steer_sign = 1.0;
            if !self.mode.is_empty() {
                log::info!("veh21 live: mode {}", self.mode);
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(110));
                    log::error!("veh21 live: watchdog exit");
                    crate::exit147(4);
                });
            }
        }
        if self.mode.is_empty() || blocked {
            return (false, None);
        }
        let driver_cam = self.mode == "driver";
        if !driver_cam && !player.active {
            self.fly += dt;
            if self.fly > 1.0 {
                player.toggle(camera);
                self.fly = 0.0;
                log::info!("veh21 live: walk mode on");
            }
            return (false, None);
        }
        let me = if player.active { player.position() } else { camera.pos };
        let cars = &traffic.director.cars;
        let near_n = cars.iter().filter(|c| c.sim.position.distance(me) < 60.0).count();
        if near_n == 0 && self.wait < 30.0 {
            self.wait += dt;
            return (false, None);
        }
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft] {
            keys.remove(&k);
        }
        if self.t == 0.0 {
            log::info!("veh21 live: clock start (waited {:.1} s, {} cars within 60 m)", self.wait, near_n);
        }
        let before = self.t;
        self.t += dt;
        let t = self.t;
        let mut done = false;
        match self.mode.as_str() {
            "walk" => {
                let seg = (t / 7.0) as i32;
                if seg != self.seg || self.target.is_none() {
                    self.seg = seg;
                    if seg >= 3 {
                        done = true;
                    } else {
                        let slow141 = std::env::var("STILWATER_VEH21_SLOW").is_ok_and(|v| v.trim() == "1"); /* car141 #209: only cars standing still (stopped at a crossing) */
                        let pick = cars.iter().filter(|c| !self.tried.contains(&c.id) && (!slow141 || c.sim.velocity.length() < 1.0)).min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me)));
                        self.target = pick.map(|c| c.id);
                        if let Some(c) = pick {
                            self.tried.push(c.id);
                            log::info!("veh21 walk: segment {seg} target car {} {} at {:.1} m", c.id, c.resource, c.sim.position.distance(me));
                        }
                    }
                }
                if let Some(c) = self.target.and_then(|id| cars.iter().find(|c| c.id == id)) {
                    let (cc, half) = foot(c);
                    let centre = c.sim.position + c.sim.rotation * cc;
                    let d = (centre - me).with_y(0.0);
                    camera.yaw_deg = yaw_to(d);
                    camera.pitch_deg = -12.0;
                    keys.insert(KeyCode::KeyW);
                    if (t % 7.0) > 3.5 {
                        keys.insert(KeyCode::ShiftLeft);
                    }
                    let surf = surface(me, centre, c.sim.rotation, half);
                    self.frames += 1;
                    if surf < 0.0 {
                        self.inside += 1;
                    }
                    self.min_surf = self.min_surf.min(surf);
                    self.log_t += dt;
                    if self.log_t >= 0.5 {
                        self.log_t = 0.0;
                        log::info!("veh21 walk: t {:.1} car {} surface dist {:+.2} m, car speed {:.1}, player speed {:.1}, inside frames {}", t, c.id, surf, c.sim.velocity.length(), player.horizontal_speed(), self.inside);
                    }
                }
            }
            "drive" => {
                if !self.entered {
                    if !drive.driving() {
                        if (t * 2.0) as i32 != (before * 2.0) as i32 {
                            drive.request_toggle();
                        }
                        if t > 15.0 {
                            log::info!("veh21 drive: could not get into a car");
                            done = true;
                        }
                    } else {
                        self.entered = true;
                        self.pushes0 = traffic.push_log.0;
                        log::info!("veh21 drive: driving at t {t:.1}");
                        self.t = 0.0;
                        return (false, None);
                    }
                } else {
                    let pose = drive.car_pose(player.physics());
                    if let Some((cp, sp, hd)) = pose {
                        let fwd = Vec3::new(hd.to_radians().sin(), 0.0, hd.to_radians().cos());
                        let tgt = cars.iter().filter(|c| (c.sim.position - cp).with_y(0.0).normalize_or_zero().dot(fwd) > 0.3).min_by(|a, b| a.sim.position.distance(cp).total_cmp(&b.sim.position.distance(cp)));
                        keys.insert(KeyCode::KeyW);
                        // npc22: STILWATER_VEH21_TARGET=peds drives at the nearest ped ahead instead (ped dodge / knockdown test)
                        let ped_tgt = if std::env::var("STILWATER_VEH21_TARGET").is_ok_and(|v| v.trim() == "peds") {
                            crate::peds::PED_POS.lock().ok().and_then(|g| g.iter().copied().filter(|p| (*p - cp).with_y(0.0).normalize_or_zero().dot(fwd) > 0.5 && p.distance(cp) < 45.0).min_by(|a, b| a.distance(cp).total_cmp(&b.distance(cp))))
                        } else if std::env::var("STILWATER_VEH21_TARGET").is_ok_and(|v| v.trim() == "props") {
                            // world27: drive at the nearest knockable / blocking street prop ahead (car vs prop test)
                            crate::props_dyn::PROP_POS.lock().ok().and_then(|g| g.iter().copied().filter(|p| (*p - cp).with_y(0.0).normalize_or_zero().dot(fwd) > 0.6 && p.distance(cp) > 3.0 && p.distance(cp) < 45.0).min_by(|a, b| a.distance(cp).total_cmp(&b.distance(cp))))
                        } else if std::env::var("STILWATER_VEH21_TARGET").is_ok_and(|v| v.trim() == "fences") {
                            // render55: drive at the nearest knockable fence panel ahead (FENCE55 test)
                            crate::props_dyn::FENCE_POS.lock().ok().and_then(|g| g.iter().copied().filter(|p| (*p - cp).with_y(0.0).normalize_or_zero().dot(fwd) > 0.5 && p.distance(cp) > 3.0 && p.distance(cp) < 45.0).min_by(|a, b| a.distance(cp).total_cmp(&b.distance(cp))))
                        } else { None };
                        // render55: STILWATER_VEH21_AT=x,z = drive at this fixed point (A/B through the same fence)
                        let at55 = std::env::var("STILWATER_VEH21_AT").ok().and_then(|v| { let q: Vec<f32> = v.split(',').filter_map(|t| t.trim().parse().ok()).collect(); (q.len() == 2).then(|| Vec3::new(q[0], cp.y, q[1])) });
                        let ped_tgt = at55.or(ped_tgt);
                        let tgt_pos = ped_tgt.or(tgt.map(|c| c.sim.position));
                        if let Some(tp) = tgt_pos {
                            let tid = if ped_tgt.is_some() { u32::MAX } else { tgt.map(|c| c.id).unwrap_or(0) };
                            let d = (tp - cp).with_y(0.0);
                            let want = d.x.atan2(d.z).to_degrees();
                            let mut err = want - hd;
                            while err > 180.0 { err -= 360.0; }
                            while err < -180.0 { err += 360.0; }
                            // + err = target towards +X of our heading; which key turns there is learnt (steer_sign)
                            if err * self.steer_sign > 4.0 { keys.insert(KeyCode::KeyA); } else if err * self.steer_sign < -4.0 { keys.insert(KeyCode::KeyD); }
                            self.log_t += dt;
                            if self.log_t >= 0.5 {
                                self.log_t = 0.0;
                                log::info!("veh21 drive: t {:.1} speed {:.1} m/s target car {} at {:.1} m err {:+.0} deg | pushes {} (max dv {:.1})", t, sp, tid, d.length(), err, traffic.push_log.0 - self.pushes0, traffic.push_log.1);
                            }
                        }
                        camera.pitch_deg = camera.pitch_deg.min(-8.0);
                    }
                    if t > 18.0 {
                        done = true;
                    }
                }
            }
            "driver" => {
                let pick = self.target.and_then(|id| cars.iter().find(|c| c.id == id)).filter(|c| c.sim.position.distance(camera.pos) < 25.0);
                let c = match pick {
                    Some(c) => Some(c),
                    None => {
                        let n = cars.iter().filter(|c| c.sim.velocity.length() > 1.0 || true).min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me)));
                        self.target = n.map(|c| c.id);
                        n
                    }
                };
                if let Some(c) = c {
                    // driver door side: the car's -X (engine) side at the front seat; camera 2.6 m out, 1.4 m up
                    // traffic23: the driver locator's side (engine space), 0.5 m above the seat point
                    let sl = crate::traffic_drivers::seat_of(&c.model).w_axis.truncate();
                    let side = c.sim.rotation * Vec3::new(if sl.x >= 0.0 { 1.0 } else { -1.0 }, 0.0, 0.0);
                    let seat = c.sim.position + c.sim.rotation * (sl + Vec3::Y * 0.5);
                    if (t % 6.0) < dt * 1.5 { log::info!("traffic23 driver cam: car {} {} seat {:?} drivers {}", c.id, c.resource, sl, traffic.drivers.count()); }
                    let mut want = seat + side * 1.7 + Vec3::Y * 0.35 + c.sim.rotation * Vec3::Z * 0.9; // traffic23: closer (see the driver through the side window)
                    // traffic24: STILWATER_VEH21_DRVCAM=front = look back at the driver through the windscreen (3.2 m ahead, 0.5 m up).
                    if std::env::var("STILWATER_VEH21_DRVCAM").is_ok_and(|v| v.trim() == "front") {
                        want = seat + c.sim.rotation * Vec3::Z * 3.2 + Vec3::Y * 0.5;
                    }
                    camera.pos = if (t % 6.0) < dt * 1.5 { want } else { camera.pos.lerp(want, (dt * 8.0).min(1.0)) };
                    let d = seat - camera.pos;
                    camera.yaw_deg = yaw_to(d);
                    camera.pitch_deg = (d.y / d.with_y(0.0).length().max(0.1)).atan().to_degrees();
                }
                if t > 14.0 {
                    done = true;
                }
            }
            "fender" => {
                // car141 QA (#209, STILWATER_VEH21_LIVE=fender): 4 segments of 5 s: the nearest traffic car standing still (else the
                // nearest one) not tried yet; the player is put 1.3 m beside its driver-side front fender, faces it and walks (W)
                // into it 4 s. Logs the deepest XZ penetration of the feet into the car's MESH footprint (bbox; < 0 = inside the
                // drawn body) per car. Side camera on the fender (VQA_CAM124).
                let seg = (t / 5.0) as i32;
                if seg != self.seg || self.target.is_none() {
                    if self.target.is_some() { log::info!("veh21 fender RESULT car {:?}: deepest {:+.2} m", self.target, self.min_surf); }
                    self.seg = seg;
                    self.min_surf = f32::MAX;
                    if seg >= 6 { done = true; if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; } }
                    else {
                        let pick = cars.iter().filter(|c| !self.tried.contains(&c.id) && c.sim.velocity.length() < 1.0 && c.sim.position.distance(me) < 120.0).min_by(|a, b| a.sim.position.distance(me).total_cmp(&b.sim.position.distance(me))); /* stopped cars only (13703: moving ones drove off) */
                        self.target = pick.map(|c| c.id);
                        if let Some(c) = pick {
                            self.tried.push(c.id);
                            let (cc, half) = foot(c);
                            let (side, fwd) = (c.sim.rotation * Vec3::X, c.sim.rotation * Vec3::Z);
                            let contact = c.sim.position + c.sim.rotation * cc + fwd * half.z * 0.62 + side * half.x;
                            let start = contact + side * 1.3;
                            crate::mission::Mission::teleport(player, camera, start + Vec3::Y * 0.5, 0.0);
                            camera.yaw_deg = yaw_to(-side);
                            camera.pitch_deg = -10.0;
                            let cam = contact + fwd * 3.2 + side * 2.2 + Vec3::Y * 1.5;
                            let look = (contact + Vec3::Y * 0.5) - cam;
                            if let Ok(mut q) = crate::mission::actors::VQA_CAM124.lock() { *q = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                            log::info!("veh21 fender: segment {seg} car {} {} (sr2 {}) speed {:.1} bbox half {:.2?} start ({:.1},{:.1},{:.1})", c.id, c.resource, crate::sr2_cars::is_sr2(&c.resource), c.sim.velocity.length(), half, start.x, start.y, start.z);
                        }
                    }
                }
                if let Some(c) = self.target.and_then(|id| cars.iter().find(|c| c.id == id)) && (t % 5.0) > 0.6 {
                    let (cc, half) = foot(c);
                    camera.yaw_deg = yaw_to(-(c.sim.rotation * Vec3::X));
                    keys.insert(KeyCode::KeyW);
                    /* life150 QA (#209): STILWATER_FENDER150_JUMP=1 = jump (Space) at 0.8 s, let go of W at 1.7 s (= he should stand on the hood) */
                    if std::env::var("STILWATER_FENDER150_JUMP").is_ok_and(|v| v.trim() == "1") {
                        let ts = t % 5.0;
                        if (0.8..0.95).contains(&ts) { keys.insert(KeyCode::Space); } else { keys.remove(&KeyCode::Space); }
                        if ts > 1.7 { keys.remove(&KeyCode::KeyW); }
                    } else if std::env::var("STILWATER_FENDER150_JUMP").is_ok_and(|v| v.trim() == "2") {
                        /* life151 QA (#209): =2 jump only once the player touches the body (surface < 0.45 m; =1 jumped at 0.8 s while still
                           1.2 m away), keep W 1.0 s after the jump, then let go; log feet height every 0.2 s */
                        static J151: std::sync::Mutex<(i32, f32)> = std::sync::Mutex::new((-1, -1.0));
                        let ts = t % 5.0;
                        let sf = surface(me, c.sim.position + c.sim.rotation * cc, c.sim.rotation, half);
                        let mut j = J151.lock().unwrap();
                        if j.0 != seg { *j = (seg, -1.0); }
                        if j.1 < 0.0 && sf < 0.45 && ts > 0.3 { j.1 = ts; log::info!("fender151: jump at t {ts:.1} (surface {sf:+.2})"); }
                        if j.1 >= 0.0 && ts - j.1 < 0.15 { keys.insert(KeyCode::Space); } else { keys.remove(&KeyCode::Space); }
                        if j.1 >= 0.0 && ts - j.1 > 1.0 { keys.remove(&KeyCode::KeyW); }
                        if (t * 5.0) as i32 != (before * 5.0) as i32 { log::info!("fender151: t {ts:.1} feet {:.2} m over the tyre bottom, surface {sf:+.2}", me.y - (c.sim.position.y + c.model.bbox_min.y)); }
                        if (t * 5.0) as i32 != (before * 5.0) as i32 { log::info!("fender150: t {ts:.1} feet {:.2} m over the tyre bottom, surface {:+.2}", me.y - (c.sim.position.y + c.model.bbox_min.y), surface(me, c.sim.position + c.sim.rotation * cc, c.sim.rotation, half)); }
                    }
                    let surf = surface(me, c.sim.position + c.sim.rotation * cc, c.sim.rotation, half);
                    self.min_surf = self.min_surf.min(surf);
                    if surf < 0.0 { self.inside += 1; }
                    self.frames += 1;
                    self.log_t += dt;
                    if self.log_t >= 0.5 { self.log_t = 0.0; log::info!("veh21 fender: t {:.1} car {} surface {:+.2} m car speed {:.1} player speed {:.1} feet y {:.2}", t, c.id, surf, c.sim.velocity.length(), player.horizontal_speed(), me.y); }
                }
            }
            "donut" => {
                // car141 QA (#216, STILWATER_VEH21_LIVE=donut): get into / spawn a car, then 0-2.5 s W, 2.5-7.5 W+D (power donut),
                // 7.5-9 coast, 9-14 W+A+Space (handbrake donut), 14-16 coast. Fixed high camera over the start spot (VQA_CAM124).
                if !self.entered {
                    if !drive.driving() {
                        if (t * 2.0) as i32 != (before * 2.0) as i32 { drive.request_toggle(); }
                        if t > 15.0 { log::info!("veh21 donut: could not get into a car"); done = true; }
                    } else {
                        self.entered = true;
                        log::info!("veh21 donut: driving at t {t:.1}");
                        self.t = 0.0;
                        return (false, None);
                    }
                } else {
                    keys.remove(&KeyCode::Space);
                    if t < 1.2 { keys.insert(KeyCode::KeyW); }
                    else if t < 2.5 {}
                    else if t < 7.5 { keys.insert(KeyCode::KeyW); keys.insert(KeyCode::KeyD); }
                    else if t < 9.0 {}
                    else if t < 14.0 { keys.insert(KeyCode::KeyW); keys.insert(KeyCode::KeyA); keys.insert(KeyCode::Space); }
                    if let Some(v) = drive.driving_id().and_then(|id| player.physics().vehicle(id)) {
                        let p = v.sim.position;
                        if !std::env::var("STILWATER_VEH21_DONUTCAM").is_ok_and(|v| v.trim() == "low") {   /* overhead camera following the car (world offset, so the marks behind it stay in view) */
                            let cam = p + Vec3::new(0.0, 16.0, 10.0);
                            let look = p - cam;
                            if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                        } else { /* car141: low camera 7 m off the car, 1.6 m up (tyre smoke) */
                            let cam = p + Vec3::new(5.0, 1.6, 5.0);
                            let look = (p + Vec3::Y * 0.3) - cam;
                            if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                        }
                        self.log_t += dt;
                        if self.log_t >= 0.25 {
                            self.log_t = 0.0;
                            let f = v.sim.rotation * Vec3::Z;
                            log::info!("veh21 donut: t {t:.2} speed {:.1} yaw rate {:+.2} rad/s heading {:.0} deg pos ({:.1},{:.1}) slip {:?}", v.sim.velocity.length(), v.sim.angular_velocity.y, f.x.atan2(f.z).to_degrees(), p.x, p.z,
                                v.sim.wheels.iter().map(|w| (w.slip141 * 10.0).round() / 10.0).collect::<Vec<_>>());
                        }
                    }
                    if t > 16.0 {
                        if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
                        done = true;
                    }
                }
            }
            _ => done = true,
        }
        let mut shot = None;
        if (t / self.every) as i32 != (before / self.every) as i32 {
            self.shots += 1;
            shot = Some(format!("{}_{:02}", self.tag, self.shots));
            log::info!("veh21 live: t {:.1} shot {} pos ({:.1},{:.1},{:.1}) | {}", t, self.shots, me.x, me.y, me.z, traffic.near_line(me));
        }
        if done {
            log::info!("veh21 RESULT {}: walk inside-car frames {} of {} (min surface {:.2} m) | pushes {} max dv {:.1} m/s | AI overlap fixes {} deepest {:.2} m", self.mode, self.inside, self.frames, self.min_surf, traffic.push_log.0, traffic.push_log.1, traffic.director.sep_stats.0, traffic.director.sep_stats.1);
            return (true, shot);
        }
        (false, shot)
    }
}

/// Car footprint (car space centre, half extents) from the mesh bounds.
fn foot(c: &stilwater_traffic2::TrafficCar) -> (Vec3, Vec3) {
    let (mn, mx) = (c.model.bbox_min, c.model.bbox_max);
    ((mn + mx) * 0.5, (mx - mn) * 0.5)
}

/// Signed XZ distance from point p to the box (negative = inside).
fn surface(p: Vec3, c: Vec3, r: Quat, h: Vec3) -> f32 {
    let l = r.inverse() * (p - c);
    let (dx, dz) = (l.x.abs() - h.x, l.z.abs() - h.z);
    if dx < 0.0 && dz < 0.0 { dx.max(dz) } else { (dx.max(0.0).powi(2) + dz.max(0.0).powi(2)).sqrt() }
}
