// SPDX-License-Identifier: Apache-2.0
//! traffic18: `STILWATER_TRAFFIC_LIVE=<secs>` live traffic check in the NORMAL game loop (app.rs).
//! Walk mode on at the start position, the player stands still, the camera keeps the start look.
//! Every `STILWATER_TRAFFIC_EVERY` s (default 4) a screenshot `out/<tag>_<n>.png`
//! (`STILWATER_TRAFFIC_TAG`, default traffic_live) and a log line with the cars near the player.

use std::collections::HashSet;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub struct Live {
    secs: Option<f32>,
    init: bool,
    fly: f32,
    t: f32,
    every: f32,
    shots: u32,
    tag: String,
    yaw: Option<(f32, f32)>,
    wait: f32,
}

/// traffic19: the live harness is running (car tracks are recorded for the debug map).
pub fn active() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TRAFFIC_LIVE").is_ok())
}

impl Live {
    pub fn running(&self) -> bool {
        self.secs.is_some()
    }

    /// Returns (run over, screenshot label this frame).
    pub fn frame(&mut self, dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera, traffic: &crate::traffic::TrafficRuntime) -> (bool, Option<String>) {
        if !self.init {
            self.init = true;
            self.secs = std::env::var("STILWATER_TRAFFIC_LIVE").ok().and_then(|v| v.trim().parse().ok());
            self.every = std::env::var("STILWATER_TRAFFIC_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(4.0);
            self.tag = std::env::var("STILWATER_TRAFFIC_TAG").unwrap_or_else(|_| "traffic_live".into());
            if let Some(s) = self.secs {
                log::info!("traffic18 live: {s} s");
                let hard = s as u64 + 90;
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(hard));
                    log::error!("traffic18 live: watchdog exit");
                    crate::exit147(4);
                });
            }
        }
        let Some(end) = self.secs else { return (false, None) };
        if self.yaw.is_none() { self.yaw = Some((camera.yaw_deg, camera.pitch_deg)); }
        if !blocked && !player.active {
            self.fly += dt;
            if self.fly > 1.0 {
                player.toggle(camera);
                self.fly = 0.0;
                log::info!("traffic18 live: walk mode on");
            }
            return (false, None);
        }
        if blocked { return (false, None); }
        // the clock starts once cars are on the road (car types load 5-20 s), at most 30 s later.
        if traffic.director.cars.is_empty() && self.wait < 30.0 { self.wait += dt; return (false, None); }
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] { keys.remove(&k); }
        if let Some((y, p)) = self.yaw { camera.yaw_deg = y; camera.pitch_deg = p; }
        let before = self.t;
        self.t += dt;
        // traffic24: STILWATER_TRAFFIC_ALARM=<s> = a gunfire alarm at the player at <s> s (cars must speed off).
        if let Some(a) = std::env::var("STILWATER_TRAFFIC_ALARM").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            if before < a && self.t >= a {
                let me = if player.active { player.position() } else { camera.pos };
                log::info!("traffic24 live: ALARM (gunfire) at {me:.1}");
                crate::traffic::note_danger(me, 50.0);
            }
        }
        let mut shot = None;
        if (self.t / self.every) as i32 != (before / self.every) as i32 {
            self.shots += 1;
            shot = Some(format!("{}_{}", self.tag, self.shots));
            let me = if player.active { player.position() } else { camera.pos };
            log::info!("traffic18 live: t {:.1} shot {} at {:.1} | {}", self.t, self.shots, me, traffic.near_line(me));
            // traffic19: top-down map of the road mask, lanes, car tracks (out/<tag>_<n>_map.ppm).
            traffic.dump_map(&format!("out/{}_{}_map.ppm", self.tag, self.shots), me, std::env::var("STILWATER_TRAFFIC_MAP").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(240.0));
        }
        if self.t >= end {
            log::info!("traffic18 live: done");
            return (true, shot);
        }
        (false, shot)
    }
}
