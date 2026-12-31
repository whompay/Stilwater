// SPDX-License-Identifier: Apache-2.0
//! door32: `STILWATER_DOOR32_LIVE=1` door tour QA in the normal game loop (user s32 item 5 "doors
//! don't open correctly half the time"). Walk mode on; for each known swing door near the start
//! (nearest first, STILWATER_DOOR32_N, default 12) and each side (front / back) the player is put
//! 2.6 m in front of the leaf centre facing it and walks in (W) for 4 s. Per attempt it logs
//! `door32 RESULT`: opened (leaf swung > 0.3 rad), passed (ended > 0.5 m beyond the door plane,
//! inside the leaf span), and a final `door32 SUMMARY`. Screenshots out/<STILWATER_DOOR32_TAG>_<nn>
//! (default door32/t) at 1.4 s and 2.8 s of the walk for the first STILWATER_DOOR32_SHOTS attempts.

use glam::{Mat4, Vec3};
use std::cell::RefCell;
use std::collections::HashSet;
use winit::keyboard::KeyCode;

#[derive(Default)]
struct Live {
    started: bool,
    fly: f32,
    settle: f32,
    list: Option<Vec<(String, String, Mat4, f32, f32, f32)>>,
    idx: usize,
    t: f32,
    placed: bool,
    skip: bool,
    max_ang: f32,
    shots: u32,
    opens: u32,
    passes: u32,
    tries: u32,
    nofloor: u32,
    fails: Vec<String>,
    wait140: f32, // play140 #200 QA: closed-and-still time before the re-closed-door walk
    waited140: f32,
    retry152: f32, // door152 QA: DOOR32_AT list retried until its chunk is in
    wait152: f32, // door152 QA: DOOR32_AT: 8 s for collision / floor after the door appeared
    end152: f32, // door152 QA: DOOR32_END view time
}

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_DOOR32_LIVE").is_ok_and(|v| !v.trim().is_empty() && v.trim() != "0")
}

fn env_f(name: &str, d: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d)
}

/// Returns (done, screenshot label).
pub fn frame(dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, doors: &crate::doors::WorldDoors, player: &mut crate::player::Player, camera: &mut sr_render::FlyCamera) -> (bool, Option<String>) {
    if !running() {
        return (false, None);
    }
    let tag = std::env::var("STILWATER_DOOR32_TAG").unwrap_or_else(|_| "door32/t".into());
    let max_n = env_f("STILWATER_DOOR32_N", 12.0) as usize;
    let max_shots = env_f("STILWATER_DOOR32_SHOTS", 6.0) as u32;
    let walk_t = env_f("STILWATER_DOOR32_WALK", 4.0);
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        if !l.started {
            l.started = true;
            log::info!("door32 live: start");
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(420));
                log::error!("door32 live: watchdog exit");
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
            }
            return (false, None);
        }
        for k in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD, KeyCode::ShiftLeft, KeyCode::Space] {
            keys.remove(&k);
        }
        if l.settle < 6.0 {
            l.settle += dt;
            return (false, None);
        }
        if l.list.is_none() {
            let mut at = player.position();
            // door152 QA: STILWATER_DOOR32_AT=x,z = list centre (mission runs start far away); STILWATER_DOOR32_KEY=substr of the door name
            if let Some(q) = std::env::var("STILWATER_DOOR32_AT").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<f32>>()).filter(|q| q.len() >= 2) { at = Vec3::new(q[0], at.y, q[1]); }
            let mut v = doors.qa_list();
            if let Ok(k) = std::env::var("STILWATER_DOOR32_KEY") { let k = k.to_ascii_lowercase(); v.retain(|d| match k.strip_prefix('=') { Some(e) => d.1.eq_ignore_ascii_case(e), None => d.1.to_ascii_lowercase().contains(&k) }); }
            let at152 = std::env::var("STILWATER_DOOR32_AT").is_ok();
            v.retain(|d| d.2.w_axis.truncate().distance(at) < env_f("STILWATER_DOOR32_R", 110.0));
            v.sort_by(|a, b| a.2.w_axis.truncate().distance(at).total_cmp(&b.2.w_axis.truncate().distance(at)));
            v.truncate(max_n);
            if at152 && v.is_empty() && l.retry152 < 200.0 { // door152 QA: walk-in spot far away -> put the player there once (x,z[,y]) and wait for the chunk
                if l.retry152 == 0.0 && let Some(q) = std::env::var("STILWATER_DOOR32_AT").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<f32>>()).filter(|q| q.len() == 3) {
                    player.place(Vec3::new(q[0], q[2], q[1]), 0.0);
                    log::info!("door152 QA: player put at the DOOR32_AT spot {q:?}");
                }
                l.retry152 += dt;
                return (false, None);
            }
            if at152 && l.wait152 < 8.0 { l.wait152 += dt; return (false, None); } // door152 QA
            log::info!("door32 live: {} doors to test", v.len());
            for d in &v {
                log::info!("door32 live: door {} '{}' at {:.1?}", d.0, d.1, d.2.w_axis.truncate());
            }
            l.list = Some(v);
        }
        let n = l.list.as_ref().map_or(0, |v| v.len());
        let attempt = l.idx;
        // door152 QA: STILWATER_DOOR32_END=x,z,y,yaw,pitch: after the tour the player stands there, shots <tag>_end_0..3 (1 s apart)
        if attempt >= n * 2 && let Some(q) = std::env::var("STILWATER_DOOR32_END").ok().map(|v| v.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<f32>>()).filter(|q| q.len() == 5) && l.end152 < 9.0 {
            if l.end152 == 0.0 {
                player.place(Vec3::new(q[0], q[2], q[1]), q[3].to_radians());
                log::info!("door152 QA: end view at {q:?}");
            }
            camera.yaw_deg = q[3].rem_euclid(360.0);
            camera.pitch_deg = q[4];
            let t0 = l.end152;
            l.end152 += dt;
            for k in 0..4u32 { let at = 5.0 + k as f32; if t0 < at && l.end152 >= at { return (false, Some(format!("{tag}_end_{k}"))); } }
            return (false, None);
        }
        if attempt >= n * 2 {
            log::info!(
                "door32 SUMMARY doors {n} attempts {} opened {} passed {} nofloor {} fails [{}]",
                l.tries, l.opens, l.passes, l.nofloor, l.fails.join(", ")
            );
            return (true, None);
        }
        let (key, name, hinge, dir, width, half_h) = l.list.as_ref().unwrap()[attempt / 2].clone();
        let side = if attempt % 2 == 0 { 1.0f32 } else { -1.0 };
        // Leaf centre and its normal (hinge-space +Z) in world space.
        let centre = hinge.transform_point3(Vec3::new(dir * width * 0.5, 0.0, 0.0));
        let nrm = hinge.transform_vector3(Vec3::Z);
        let nrm = Vec3::new(nrm.x, 0.0, nrm.z).normalize_or_zero();
        if !l.placed {
            l.placed = true;
            if attempt == 1 && let Ok(c) = std::env::var("STILWATER_DOOR32_UNLOCK") { crate::doors::unlock152(&c); log::info!("door152 QA: unlock152({c}) before attempt 2 (= mission mesh_mover_play_action)"); } // door152 QA
            l.t = 0.0;
            l.max_ang = 0.0;
            l.skip = false;
            let qa140 = side < 0.0 && std::env::var("STILWATER_DOOR140_QA").is_ok_and(|v| v.trim() == "1" || v.trim() == "2"); // play140 #200: re-closed door, start 4 m off (outside the 3 m hold)
            l.wait140 = 0.0;
            l.waited140 = 0.0;
            let start = centre + nrm * side * if qa140 { 4.0 } else { 2.6 };
            let feet_guess = start.y - half_h;
            let ground = player.ground_at(Vec3::new(start.x, feet_guess + 0.6, start.z)).filter(|y| (y - feet_guess).abs() < 1.2);
            let gy = match ground {
                Some(y) => y,
                None => {
                    log::info!("door32 live: {key} side {side} no floor hit yet at {start:.1?} (placing at the door's foot)");
                    l.nofloor += 1;
                    feet_guess
                }
            };
            let d = -nrm * side;
            let face = (-d.x).atan2(-d.z);
            player.place(Vec3::new(start.x, gy + 0.05, start.z), face);
            camera.yaw_deg = face.to_degrees().rem_euclid(360.0);
            camera.pitch_deg = -8.0;
            return (false, None);
        }
        let qa140 = side < 0.0 && std::env::var("STILWATER_DOOR140_QA").is_ok_and(|v| v.trim() == "1" || v.trim() == "2");
        if qa140 && l.t == 0.0 {
            // play140 #200 QA: wait until the leaf the player opened on side + is fully closed again (1 s still, max 25 s), no E press
            // (STILWATER_DOOR140_QA=2: walk in as soon as the closing leaf is nearly shut, < 0.25 rad = looks closed)
            let a = doors.angle_of(&key).unwrap_or(0.0).abs();
            l.waited140 += dt;
            let early = std::env::var("STILWATER_DOOR140_QA").is_ok_and(|v| v.trim() == "2");
            l.wait140 = if early { if a < 0.25 && l.waited140 > 1.0 { 1.0 } else { 0.0 } } else if a < 0.002 { l.wait140 + dt } else { 0.0 };
            if l.wait140 < 1.0 && l.waited140 < 25.0 { return (false, None); }
            log::info!("door140 QA: {key} closed again after {:.1} s (angle {a:.3}) -> walk into it, no action key", l.waited140);
            if early { // QA=2: step up to 1.2 m from the leaf (the 4 m wait spot let the 3 m hold run down)
                let p0 = player.position();
                let at = centre + nrm * side * 1.2;
                let d = -nrm * side;
                player.place(Vec3::new(at.x, p0.y + 0.05, at.z), (-d.x).atan2(-d.z));
            }
        }
        l.t += dt;
        let t = l.t;
        let ang = doors.angle_of(&key).unwrap_or(0.0).abs();
        l.max_ang = l.max_ang.max(ang);
        if t > 0.8 && t < 0.8 + walk_t {
            keys.insert(KeyCode::KeyW);
        }
        // door115 QA: STILWATER_DOOR115_QA=1 presses the action key 1.6 s into the walk (the prompt door opens)
        if !qa140 && crate::doors::door115_on() && std::env::var("STILWATER_DOOR115_QA").is_ok_and(|v| v.trim() == "1") && t - dt < 0.8 + 1.6 && t >= 0.8 + 1.6 {
            if std::env::var("STILWATER_PADDOOR117_QA").is_ok_and(|v| v.trim() == "1") { // fix117: press pad Y instead of E
                crate::doors::QA_PAD117.store(true, std::sync::atomic::Ordering::Relaxed);
                log::info!("door115 QA: pad Y (paddoor117) at {key}");
            } else {
            crate::doors::QA_PRESS115.store(true, std::sync::atomic::Ordering::Relaxed);
            log::info!("door115 QA: action key at {key}");
            }
        }
        let mut shot = None;
        let shot_ix = l.tries;
        // play141 #200c QA: STILWATER_DOOR141_SIDECAM=deg - before the walk the camera turns that far off the door axis (the player's
        // back hides the leaf centre otherwise), shot <nn>_9 at 0.6 s, camera back at 0.75 s.
        if let Some(off) = std::env::var("STILWATER_DOOR141_SIDECAM").ok().and_then(|v| v.trim().parse::<f32>().ok()) && shot_ix < max_shots {
            if t - dt < 0.3 && t >= 0.3 { camera.yaw_deg = (camera.yaw_deg + off).rem_euclid(360.0); camera.pitch_deg = -4.0; }
            if t - dt < 0.6 && t >= 0.6 { shot = Some(format!("{tag}_{:02}_9", shot_ix)); }
            if t - dt < 0.75 && t >= 0.75 { camera.yaw_deg = (camera.yaw_deg - off).rem_euclid(360.0); camera.pitch_deg = -8.0; }
        }
        if shot_ix < max_shots && shot.is_none() {
            for (k, at) in [(0u32, 0.8 + 1.4), (1, 0.8 + 2.8)] {
                if t - dt < at && t >= at {
                    l.shots += 1;
                    shot = Some(format!("{tag}_{:02}_{k}", shot_ix));
                }
            }
        }
        if t >= 0.8 + walk_t + 0.3 {
            let lp = hinge.inverse().transform_point3(player.position());
            let span = dir * lp.x;
            let passed = lp.z * side < -0.5 && (-0.4..width + 0.4).contains(&span);
            let opened = l.max_ang > 0.3;
            l.tries += 1;
            if opened {
                l.opens += 1;
            }
            if passed {
                l.passes += 1;
            }
            if !(opened && passed) {
                l.fails.push(format!("{name}{}", if side > 0.0 { "+" } else { "-" }));
            }
            if qa140 { log::info!("door140 RESULT {key} '{name}' re-closed door: opened {opened} max_ang {:.2} walked THROUGH {passed}", l.max_ang); }
            log::info!(
                "door32 RESULT {key} '{name}' side {side} opened {opened} max_ang {:.2} passed {passed} end_local ({:.2},{:.2},{:.2}) shot {}",
                l.max_ang, lp.x, lp.y, lp.z, shot_ix
            );
            l.idx += 1;
            l.placed = false;
        }
        (false, shot)
    })
}
