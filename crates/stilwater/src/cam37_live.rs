// SPDX-License-Identifier: Apache-2.0
//! qa37: `STILWATER_CAM37_LIVE=1` camera-vs-parked-car check. Run together with the QA harness
//! (STILWATER_QA_LIVE=<s> STILWATER_QA_ROUTE=stand ... for screenshots). After 6 s in walk mode a car is
//! parked 4 m to the player's right (drive.spawn_beside) and the camera is turned so that it sits on
//! that side, i.e. straight into the car. Logs once per 0.5 s whether the camera is inside a car box.

use glam::Vec3;
use std::cell::RefCell;

#[derive(Default)]
struct Live {
    t: f32,
    spawned: bool,
    spawn_t: f32,
    acc: f32,
    frames: u32,
    inside: u32,
}

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_CAM37_LIVE").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

pub fn frame(dt: f32, blocked: bool, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) {
    if !running() || blocked || !player.active {
        return;
    }
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        l.t += dt;
        let log_only = std::env::var("STILWATER_CAM37_LIVE").is_ok_and(|v| v.trim() == "log"); // qa37: no car, only count camera-inside-car frames
        if log_only && !l.spawned {
            l.spawned = true;
            l.spawn_t = l.t;
        }
        if !l.spawned {
            if l.t < 6.0 {
                return;
            }
            l.spawned = drive.spawn_beside(player); // retried every frame (catalog loads late)
            l.spawn_t = l.t;
            if l.spawned || l.t > 20.0 {
                log::info!("cam37 live: car spawned {} at t {:.1}", l.spawned, l.t);
                l.spawned = true;
            } else {
                return;
            }
        }
        let since = l.t - l.spawn_t;
        if since < 1.0 && !log_only {
            let f = player.facing();
            let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
            let right = Vec3::new(-fwd.z, 0.0, fwd.x);
            let d = -right; // camera looks left -> sits on the right, where the car is
            camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0);
            camera.pitch_deg = 4.0;
        }
        let inside = player.physics().car_boxes().iter().any(|&(c, r, h)| {
            let l = r.inverse() * (camera.pos - c);
            l.x.abs() < h.x && l.y.abs() < h.y && l.z.abs() < h.z
        });
        if since > 1.5 {
            l.frames += 1;
            if inside {
                l.inside += 1;
            }
        }
        l.acc += dt;
        if l.acc > 0.5 {
            l.acc = 0.0;
            let gap = (camera.pos - player.position()).length();
            log::info!("cam37 live: t {:.1} cam inside car box {} | gap {:.2} m | inside frames {} of {}", since, inside, gap, l.inside, l.frames);
        }
    });
}
