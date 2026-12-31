// SPDX-License-Identifier: Apache-2.0
//! veh27: `STILWATER_VEH27_LIVE=1` scripted check of the vehicle enter / exit sequence in the normal
//! game loop: walk mode on, a car is put beside the player, F (enter) -> seated -> F (exit).
//! Screenshots out/<STILWATER_VEH27_TAG>_<nn>.png every STILWATER_VEH27_EVERY s (default 0.25) from a
//! fixed camera beside the driver door (chase camera while driving). STILWATER_VEH27_SIDE=pass puts
//! the player on the passenger side (walks around the car).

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
    spawn_t: f32,
    entered: bool,
    seated_t: f32,
    exiting: bool,
    out_t: f32,
    shots: u32,
    next_shot: f32,
    cam: Option<(Vec3, f32, f32)>,
    free_cam: bool, // car32: chase camera for the moving-exit check
    flip: u8,       // drive39: STILWATER_VEH27_FLIP=1: 0 = not yet, 1 = flipped, waiting to settle
    flip_still: f32, // drive39
    side55: f32, // veh55: player side of the car for STILWATER_VEH55_CAM
}

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_VEH27_LIVE").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

fn yaw_to(d: Vec3) -> f32 {
    (-d.x).atan2(-d.z).to_degrees()
}

/// Returns (done, screenshot label).
pub fn frame(dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) -> (bool, Option<String>) {
    if let Some(cap) = crate::sr2_cars::take_cap55() { return (false, Some(cap)); } // veh55 QA
    if !running() {
        return (false, None);
    }
    let tag = std::env::var("STILWATER_VEH27_TAG").unwrap_or_else(|_| "veh27/seq".into());
    let every: f32 = std::env::var("STILWATER_VEH27_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.25);
    let pass = std::env::var("STILWATER_VEH27_SIDE").is_ok_and(|v| v.trim() == "pass");
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        if !l.started {
            l.started = true;
            log::info!("veh27 live: start");
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(150));
                log::error!("veh27 live: watchdog exit");
                crate::exit147(4);
            });
        }
        if blocked {
            return (false, None);
        }
        if !player.active {
            l.fly += dt;
            if l.fly > 1.0 {
                l.fly = 0.0;
                player.toggle(camera);
                log::info!("veh27 live: walk mode on");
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
                if pass {
                    // The car is 4 m to the right with its driver side to us: stand on its far side.
                    let face = player.facing();
                    let fwd = Vec3::new(-face.sin(), 0.0, -face.cos());
                    let right = Vec3::new(-fwd.z, 0.0, fwd.x);
                    let p = player.position() + right * 7.0 + Vec3::Y * 0.5;
                    player.place(p, face);
                }
                log::info!("veh27 live: car spawned at t {t:.1}");
                // car32: STILWATER_CAR32_QA_CAM=1: game cameras (walk follow / sequence orbit / chase).
                if std::env::var("STILWATER_CAR32_QA_CAM").is_ok_and(|v| v.trim() == "1") {
                    l.free_cam = true;
                }
            } else if t > 30.0 {
                log::error!("veh27 live: could not spawn a car");
                return (true, None);
            }
            return (false, None);
        }
        let since = t - l.spawn_t;
        if l.cam.is_none() && !l.free_cam && since > 0.6 {
            let p = player.position();
            let face = player.facing();
            let fwd = Vec3::new(-face.sin(), 0.0, -face.cos());
            let right = Vec3::new(-fwd.z, 0.0, fwd.x);
            let side = if pass { -1.0 } else { 1.0 }; // camera on the player's side, looking at the car
            let pos = p - fwd * 4.0 - right * side * 1.6 + Vec3::Y * 1.9;
            let look = p + right * side * 2.0 + Vec3::Y * 0.7 + fwd * 0.3;
            let d = look - pos;
            let pitch = (d.y / d.length()).asin().to_degrees();
            l.cam = Some((pos, yaw_to(d), pitch));
            drive.set_cam_locked(true);
        }
        // veh55: STILWATER_VEH55_ROOF=1: drop the player on the car's roof / hood / trunk instead of entering.
        if std::env::var("STILWATER_VEH55_ROOF").is_ok_and(|v| v.trim() == "1") {
            return roof55(&mut l, since, drive, player, camera, &tag);
        }
        let driving = drive.driving();
        let seq = drive.in_sequence();
        if since > 1.2 && !l.entered {
            l.entered = true;
            drive.request_toggle();
            log::info!("veh27 live: F (enter) at t {t:.2}");
            if let Some((id, car)) = drive.last_car55() && let Some(v) = player.physics().vehicle(id) { // veh55: is the car on its wheels?
                let g = player.physics().raycast_static(v.sim.position + Vec3::Y * 2.0, Vec3::NEG_Y, 6.0).map(|h| h.point.y);
                let wb = car.wheels.iter().map(|w| w.position.y - w.radius).fold(f32::MAX, f32::min);
                log::info!("veh55 car: {} pos y {:.3} ground {:?} wheel-bottom local {:.3} -> gap {:?} contacts {}/{} comp [{}] asleep {} frozen {}", car.name, v.sim.position.y, g, wb,
                    g.map(|g| v.sim.position.y + wb - g), v.sim.wheels.iter().filter(|w| w.contact).count(), v.sim.wheels.len(), v.sim.wheels.iter().map(|w| format!("{:.2}", w.compression)).collect::<Vec<_>>().join(" "), v.asleep, v.frozen);
            }
            // veh55: STILWATER_VEH55_ROLL=<m/s>: the car rolls forward (no driver) as F is pressed.
            if let Some(v) = std::env::var("STILWATER_VEH55_ROLL").ok().and_then(|v| v.trim().parse::<f32>().ok()) && let Some((id, _)) = drive.last_car55() && let Some(car) = player.physics_mut().vehicle_mut(id) {
                car.sim.velocity = car.sim.rotation * Vec3::Z * v;
                car.asleep = false;
                log::info!("veh55 roll: car {id:?} at {v:.1} m/s");
            }
        }
        // car32: STILWATER_CAR32_QA_DRIVE=<m/s>: drive forward (W) up to that speed, then F (moving exit).
        let drive_to: Option<f32> = std::env::var("STILWATER_CAR32_QA_DRIVE").ok().and_then(|v| v.trim().parse().ok());
        if let Some(target) = drive_to
            && l.entered && driving && !seq && !l.exiting
        {
            let sp = drive.car_state(player.physics()).map_or(0.0, |s| s.1);
            if !l.free_cam {
                l.cam = None;
                l.free_cam = true;
                drive.set_cam_locked(false);
            }
            if sp < target {
                keys.insert(KeyCode::KeyW);
            }
            l.seated_t += dt;
            if (sp >= target && l.seated_t > 1.5) || l.seated_t > 12.0 {
                l.exiting = true;
                drive.request_toggle();
                log::info!("car32 live: F (exit) at t {t:.2} car speed {sp:.1} m/s");
            }
        }
        if l.free_cam && t >= l.next_shot {
            l.next_shot = t + every;
            l.shots += 1;
            let p = player.position();
            log::info!("veh27 live: shot {} t {:.2} driving {driving} seq {seq} player ({:.1},{:.1},{:.1})", l.shots, since, p.x, p.y, p.z);
            if l.exiting && !driving && !seq {
                l.out_t += dt;
                if l.out_t > 1.5 {
                    return (true, None);
                }
            }
            return (false, Some(format!("{tag}_{:02}", l.shots)));
        }
        // drive39: STILWATER_VEH27_FLIP=1: seated -> turn the car onto its roof, wait until it rests, then F
        // (the overturned climb-out gml1_dr_clm_ovr path in drive.rs exit_animated).
        let flip = std::env::var("STILWATER_VEH27_FLIP").is_ok_and(|v| v.trim() == "1");
        if flip && drive_to.is_none() && l.entered && driving && !seq && !l.exiting {
            l.seated_t += dt;
            if let Some(id) = drive.driving_id() {
                if l.flip == 0 && l.seated_t > 1.0 {
                    if let Some(v) = player.physics_mut().vehicle_mut(id) {
                        v.sim.rotation = v.sim.rotation * glam::Quat::from_rotation_z(std::f32::consts::PI);
                        v.sim.position.y += 1.2;
                        v.sim.velocity = Vec3::ZERO;
                        v.sim.angular_velocity = Vec3::ZERO;
                    }
                    l.flip = 1;
                    log::info!("drive39 flip: car turned onto its roof at t {t:.2}");
                } else if l.flip == 1 {
                    if let Some(v) = player.physics().vehicle(id) {
                        let up = (v.sim.rotation * Vec3::Y).y;
                        let sp = v.sim.velocity.length();
                        l.flip_still = if up < -0.5 && sp < 0.3 { l.flip_still + dt } else { 0.0 };
                        if (l.seated_t * 2.0) as i32 != ((l.seated_t - dt) * 2.0) as i32 {
                            log::info!("drive39 flip: t {:.1} up.y {up:.2} speed {sp:.2} angvel {:.2} pos {:.2?} asleep {}", l.seated_t, v.sim.angular_velocity.length(), v.sim.position, v.asleep);
                        }
                        if l.flip_still > 1.0 || l.seated_t > 12.0 {
                            l.exiting = true;
                            // drive39: camera 6 m off the driver window side, looking at the car.
                            let out = (v.sim.rotation * Vec3::X).with_y(0.0).normalize_or_zero();
                            let fwd = (v.sim.rotation * Vec3::Z).with_y(0.0).normalize_or_zero();
                            let pos = v.sim.position + out * 4.0 - fwd * 1.0 + Vec3::Y * 3.0;
                            let d = v.sim.position + out * 1.0 - pos;
                            l.cam = Some((pos, yaw_to(d), (d.y / d.length()).asin().to_degrees()));
                            drive.set_cam_locked(true);
                            log::info!("drive39 flip: F (exit) at t {t:.2} up.y {up:.2} speed {sp:.2} car at {:.2?}", v.sim.position);
                            drive.request_toggle();
                        }
                    }
                }
            }
        } else if drive_to.is_none() && l.entered && driving && !seq && !l.exiting {
            l.seated_t += dt;
            if l.seated_t > 1.5 {
                l.exiting = true;
                drive.request_toggle();
                log::info!("veh27 live: F (exit) at t {t:.2}");
            }
        }
        if l.exiting && !driving && !seq {
            l.out_t += dt;
            if l.out_t > 1.5 {
                log::info!("veh27 live: done ({} shots)", l.shots);
                return (true, None);
            }
        }
        if since > 40.0 {
            log::error!("veh27 live: timeout (entered {} driving {driving} seq {seq})", l.entered);
            return (true, None);
        }
        // veh55: STILWATER_VEH55_CAM=1 (front-side) / 2 (rear-side): fixed camera follows the car on the player's side.
        if let Some(m) = std::env::var("STILWATER_VEH55_CAM").ok().and_then(|v| v.trim().parse::<f32>().ok()) && l.cam.is_some() {
            if let Some((id, _)) = drive.last_car55() && let Some((cp, cr)) = player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.rotation)) {
                let out = (cr * Vec3::X).with_y(0.0).normalize_or_zero();
                let fwd = (cr * Vec3::Z).with_y(0.0).normalize_or_zero();
                if l.side55 == 0.0 { l.side55 = std::env::var("STILWATER_VEH55_CAMSIDE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(if (player.position() - cp).dot(out) >= 0.0 { 1.0 } else { -1.0 }); log::info!("veh55 cam: player side {:+}", l.side55); }
                let s = l.side55;
                let pos = cp + out * s * 4.8 + fwd * if m >= 2.0 { -3.0 } else { 3.0 } + Vec3::Y * 1.3;
                let look = cp + out * s * 0.9 + Vec3::Y * 0.5;
                let d = look - pos;
                l.cam = Some((pos, yaw_to(d), (d.y / d.length()).asin().to_degrees()));
            }
        }
        if let Some((pos, yaw, pitch)) = l.cam {
            camera.pos = pos;
            camera.yaw_deg = yaw;
            camera.pitch_deg = pitch;
        }
        // veh55: STILWATER_VEH55_SHOTPHASE=GetIn (etc.): only shoot during that sequence phase
        let phase_ok = std::env::var("STILWATER_VEH55_SHOTPHASE").map_or(true, |w| drive.seq_phase55().is_some_and(|p| format!("{p:?}") == w.trim()));
        if l.cam.is_some() && t >= l.next_shot && phase_ok {
            l.next_shot = t + every;
            l.shots += 1;
            let p = player.position();
            log::info!("veh27 live: shot {} t {:.2} driving {driving} seq {seq} player ({:.1},{:.1},{:.1}) cam {:.1?}", l.shots, since, p.x, p.y, p.z, camera.pos); // drive39: + cam
            return (false, Some(format!("{tag}_{:02}", l.shots)));
        }
        (false, None)
    })
}

/// veh55: roof / hood / trunk drop test (STILWATER_VEH55_ROOF=1). Each spot 2.5 s: the player is put 0.8 m over
/// the highest point of the car at that spot, falls, and after 2 s the feet height (car space) is logged against
/// the drawn mesh top there and the old box top; side camera 6 m off the car, shot at 2.2 s.
fn roof55(l: &mut Live, since: f32, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera, tag: &str) -> (bool, Option<String>) {
    const SPOTS: [(&str, f32); 4] = [("roof", -0.05), ("hood", 0.33), ("trunk", -0.40), ("roof_edge", -0.05)];
    let Some((id, car)) = drive.last_car55() else { return (true, None) };
    let Some((pos, rot, cb)) = player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.rotation, v.chassis)) else { return (true, None) };
    let t = since - 1.2;
    if t < 0.0 {
        return (false, None);
    }
    let k = (t / 2.5) as usize;
    if k >= SPOTS.len() {
        log::info!("veh55 roof: done");
        return (true, None);
    }
    let (name, zf) = SPOTS[k];
    let (lo, hi) = (car.bbox_min, car.bbox_max);
    let z = (lo.z + hi.z) * 0.5 + zf * (hi.z - lo.z);
    let x = if name == "roof_edge" { hi.x * 0.55 } else { 0.0 };
    let local_t = t - k as f32 * 2.5;
    let fwd = (rot * Vec3::Z).with_y(0.0).normalize_or_zero();
    let out = (rot * Vec3::X).with_y(0.0).normalize_or_zero();
    let spot = pos + rot * Vec3::new(x, 0.0, z);
    let cpos = spot - out * 7.0 + Vec3::Y * 0.9;
    let d = spot + Vec3::Y * 0.4 - cpos;
    l.cam = Some((cpos, yaw_to(d), (d.y / d.length()).asin().to_degrees()));
    if let Some((p, yaw, pitch)) = l.cam {
        camera.pos = p;
        camera.yaw_deg = yaw;
        camera.pitch_deg = pitch;
    }
    let key = k as u32 * 10;
    if l.shots < key + 1 {
        l.shots = key + 1;
        player.place(pos + rot * Vec3::new(x, hi.y + 0.8, z), fwd.x.atan2(fwd.z));
        return (false, None);
    }
    if local_t >= 2.0 && l.shots < key + 2 {
        l.shots = key + 2;
        let feet = rot.inverse() * (player.position() - pos);
        let mesh = sr_physics::mesh_top55(car, feet.x, feet.z);
        let shape = sr_physics::CarShape55::from_car(car, cb.center.y - cb.half.y, cb.center);
        log::info!("veh55 roof: {} {name} spot ({x:.2},{z:.2}) feet local ({:.2},{:.3},{:.2}) mesh top {} old box top {:.3} new map top {} -> above mesh {} carcol55 {} slices {}",
            car.name, feet.x, feet.y, feet.z, mesh.map_or("none".into(), |m| format!("{m:.3}")), cb.center.y + cb.half.y,
            shape.as_ref().and_then(|s| s.top_at(feet.x, feet.z)).map_or("none".into(), |m| format!("{m:.3}")),
            mesh.map_or("?".into(), |m| format!("{:+.3}", feet.y - m)), sr_physics::carcol55_on(), shape.as_ref().map_or(0, |s| s.slices));
    }
    if local_t >= 2.2 && l.shots < key + 3 {
        l.shots = key + 3;
        return (false, Some(format!("{tag}_{name}")));
    }
    (false, None)
}
