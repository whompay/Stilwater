// SPDX-License-Identifier: Apache-2.0
//! move6: `--move-script <file>`: deterministic scripted input for walk mode
//! (fixed 60 Hz steps) with a per-frame log of the controller and camera
//! and screenshots at given times. Used to judge the movement feel offline.
//!
//! Script lines (times in seconds from the script start, `#` comments):
//!   `at <t> keys W Shift`   hold exactly these keys from t (W A S D Shift
//!                           Space C Alt; `keys` alone releases all)
//!   `at <t> tap Space`      press a key for one frame
//!   `at <t> look <yaw/s> <pitch/s>`  turn the camera (degrees per second,
//!                           like the mouse) until the next look
//!   `at <t> mouse <dx> <dy>` one mouse move in pixels (SR1 PC sensitivity)
//!   `at <t> aim on|off`     weapon up + aim view (strafe)
//!   `at <t> face <deg>`     set the camera yaw (and the player's facing)
//!   `at <t> shot <name>`    screenshot to out\<name>.png
//!   `end <t>`               stop
//! The log goes to out\<script stem>.csv and the log file (every 0.25 s).

use crate::entities::Entities;
use crate::player::Player;
use crate::world::World;
use glam::Vec3;
use sr_render::{FlyCamera, Renderer};
use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use winit::keyboard::KeyCode;

#[derive(Clone, Debug, PartialEq)]
enum Cmd {
    Keys(Vec<KeyCode>),
    Tap(KeyCode),
    Look(f32, f32),
    Mouse(f32, f32),
    Aim(bool),
    Face(f32),
    Shot(String),
    Car, // motion14: get into the nearest (or a spawned) car; keys then drive it
    Lift(f32), // fall166: `at <t> lift <m>` put the player <m> m above where he is (drop test)
    Pos(Vec3), // fall166: `at <t> pos <x> <y> <z>` teleport the player (several spots in one script)
}

fn key(name: &str) -> Option<KeyCode> {
    Some(match name.to_ascii_lowercase().as_str() {
        "w" => KeyCode::KeyW,
        "a" => KeyCode::KeyA,
        "s" => KeyCode::KeyS,
        "d" => KeyCode::KeyD,
        "shift" => KeyCode::ShiftLeft,
        "space" => KeyCode::Space,
        "c" => KeyCode::KeyC,
        "alt" => KeyCode::AltLeft,
        _ => return None,
    })
}

/// Parse a script: (time, command) sorted by time, and the end time.
fn parse(text: &str) -> Result<(Vec<(f32, Cmd)>, f32), String> {
    let mut out = Vec::new();
    let mut end = 0.0f32;
    for (n, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let w: Vec<&str> = line.split_whitespace().collect();
        let num = |i: usize| w.get(i).and_then(|s| s.parse::<f32>().ok()).filter(|v| v.is_finite()).ok_or(format!("line {}: bad number", n + 1));
        if w[0] == "end" {
            end = num(1)?;
            continue;
        }
        if w[0] != "at" || w.len() < 3 {
            return Err(format!("line {}: expected `at <t> <cmd>`", n + 1));
        }
        let t = num(1)?;
        let cmd = match w[2] {
            "keys" => Cmd::Keys(w[3..].iter().map(|k| key(k).ok_or(format!("line {}: unknown key {k}", n + 1))).collect::<Result<_, _>>()?),
            "tap" => Cmd::Tap(w.get(3).and_then(|k| key(k)).ok_or(format!("line {}: tap needs a key", n + 1))?),
            "look" => Cmd::Look(num(3)?, num(4)?),
            "mouse" => Cmd::Mouse(num(3)?, num(4)?),
            "aim" => Cmd::Aim(w.get(3) == Some(&"on")),
            "face" => Cmd::Face(num(3)?),
            "car" => Cmd::Car, // motion14
            "lift" => Cmd::Lift(num(3)?), // fall166
            "pos" => Cmd::Pos(Vec3::new(num(3)?, num(4)?, num(5)?)), // fall166
            "shot" => Cmd::Shot(w.get(3).ok_or(format!("line {}: shot needs a name", n + 1))?.to_string()),
            c => return Err(format!("line {}: unknown command {c}", n + 1)),
        };
        end = end.max(t);
        out.push((t, cmd));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok((out, end))
}

fn shot(path: &Path, player: &Player, ents: &Entities, drive: &crate::drive::Drive, cam: &FlyCamera, world: &World, renderer: &mut Renderer) {
    let placeholder = if ents.has_player_body() { None } else { player.mesh() };
    let mut instances = ents.instances();
    instances.extend(drive.instances(player.physics())); // motion14: cars in the shot
    match renderer.render_to_image_with(&cam.view(crate::NEAR, crate::FAR), world.meshes().chain(placeholder), &instances) {
        Ok((w, h, rgba, _)) => match sr_render::save_png(path, w, h, &rgba) {
            Ok(()) => log::info!("move-script: wrote {}", path.display()),
            Err(e) => log::error!("move-script: {}: {e:#}", path.display()),
        },
        Err(e) => log::error!("move-script: render failed: {e:#}"),
    }
}

/// Run the script after the walk-mode settle loop of a screenshot.
pub fn run(script: &Path, player: &mut Player, ents: &mut Entities, drive: &mut crate::drive::Drive, cam: &mut FlyCamera, world: &World, renderer: &mut Renderer) {
    let text = match std::fs::read_to_string(script) {
        Ok(t) => t,
        Err(e) => {
            log::error!("move-script: {}: {e}", script.display());
            return;
        }
    };
    let (cmds, end) = match parse(&text) {
        Ok(c) => c,
        Err(e) => {
            log::error!("move-script: {}: {e}", script.display());
            return;
        }
    };
    let stem = script.file_stem().and_then(|s| s.to_str()).unwrap_or("move").to_string();
    // motion13: STILWATER_MS_HZ=N steps the script at N Hz (default 60) so the
    // same input can be compared at 30 / 60 / 240 fps; csv gets a _<N>hz suffix.
    let hz: f32 = std::env::var("STILWATER_MS_HZ").ok().and_then(|v| v.trim().parse().ok()).filter(|h: &f32| *h >= 5.0 && *h <= 2000.0).unwrap_or(60.0);
    let stem = if std::env::var("STILWATER_MS_HZ").is_ok() { format!("{stem}_{}hz", hz.round() as i32) } else { stem };
    let csv_path = Path::new("out").join(format!("{stem}.csv"));
    let mut csv = std::fs::File::create(&csv_path).ok().map(std::io::BufWriter::new);
    if let Some(f) = csv.as_mut() {
        let _ = writeln!(
            f,
            "t,state,speed,body_speed,facing_deg,x,y,z,on_ground,clip,clip_t,stamina,cam_x,cam_y,cam_z,cam_yaw,cam_pitch,cam_dist,fov,cam_idle,car_x,car_y,car_z,car_speed,car_heading_deg"
        );
    }
    log::info!("move-script {}: {} commands, {end:.1} s, log {}", script.display(), cmds.len(), csv_path.display());
    // Simulated time runs much faster than the collision worker: wait for
    // every requested chunk first (and below whenever the player is frozen).
    let wait_collision = |player: &mut Player, cam: &mut FlyCamera, renderer: &mut Renderer, why: &str| {
        let t0 = std::time::Instant::now();
        let keys = HashSet::new();
        while t0.elapsed().as_secs() < 90 {
            let (_, pending) = player.collision_stats();
            if pending == 0 && (player.on_ground() || t0.elapsed().as_secs_f32() > 3.0) {
                break;
            }
            player.frame(&keys, 0.0, cam, world, renderer);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        log::info!("move-script: collision ready ({why}) after {:.1}s: {:?}", t0.elapsed().as_secs_f32(), player.collision_stats());
    };
    wait_collision(player, cam, renderer, "start");
    crate::movement::set_ledge_log(true);
    let dt = 1.0 / hz; // motion13: was fixed 1/60
    let mut held: HashSet<KeyCode> = HashSet::new();
    let mut look = (0.0f32, 0.0f32);
    let mut aim = false;
    let mut next = 0;
    let frames = (end / dt).ceil() as usize + 1;
    for f in 0..frames {
        let t = f as f32 * dt;
        let mut keys = held.clone();
        let mut shots = Vec::new();
        while next < cmds.len() && cmds[next].0 <= t + dt * 0.5 {
            match &cmds[next].1 {
                Cmd::Keys(k) => {
                    held = k.iter().copied().collect();
                    keys = held.clone();
                }
                Cmd::Tap(k) => {
                    keys.insert(*k);
                }
                Cmd::Look(y, p) => look = (*y, *p),
                Cmd::Mouse(dx, dy) => {
                    let k = crate::camera_follow::MOUSE_DEG_PER_PIXEL;
                    cam.rotate(-dx * k, -dy * k);
                }
                Cmd::Aim(on) => aim = *on,
                Cmd::Face(d) => {
                    cam.yaw_deg = d.rem_euclid(360.0);
                    player.set_facing(d.to_radians());
                }
                Cmd::Shot(name) => shots.push(name.clone()),
                Cmd::Lift(h) => {
                    let p = player.position();
                    log::info!("move-script t {t:.3} lift {h:.2} m from y {:.2}", p.y);
                    player.place(p + Vec3::Y * *h, player.facing());
                }
                Cmd::Pos(p) => {
                    log::info!("move-script t {t:.3} pos {p:.2?}");
                    player.place(*p, player.facing());
                }
                Cmd::Car => {
                    // motion14: drive harness (same input at any STILWATER_MS_HZ)
                    let ok = drive.script_enter(player, ents, cam, world, renderer);
                    log::info!("move-script t {t:.3} car: {}", if ok { "driving" } else { "no car" });
                }
            }
            next += 1;
        }
        if look != (0.0, 0.0) {
            cam.rotate(look.0 * dt, look.1 * dt);
        }
        player.set_combat(aim, aim);
        if player.collision_stats().1 > 0 && !player.on_ground() {
            wait_collision(player, cam, renderer, "frozen");
        }
        player.frame(&keys, dt, cam, world, renderer);
        drive.frame(&keys, dt, cam, player, ents, renderer); // motion14: no-op unless driving / cars loaded
        ents.update(dt, player, renderer);
        let p = player.position();
        let fc = player.follow_cam();
        let te = t + dt; // motion14: the row is the state at the END of this step
        let car = drive.car_pose(player.physics()).map_or(",,,,".to_string(), |(cp, sp, hd)| format!("{:.3},{:.3},{:.3},{:.3},{:.2}", cp.x, cp.y, cp.z, sp, hd));
        if let Some(o) = player.move_output() {
            let line = format!(
                "{te:.4},{},{:.3},{:.3},{:.1},{:.3},{:.3},{:.3},{},{},{:.3},{:.3},{:.3},{:.3},{:.3},{:.2},{:.2},{:.3},{:.2},{:.2},{car}",
                o.state.name(),
                o.speed,
                player.horizontal_speed(),
                o.facing.to_degrees(),
                p.x,
                p.y,
                p.z,
                player.on_ground(),
                o.animation.name,
                o.animation.time,
                o.stamina,
                cam.pos.x,
                cam.pos.y,
                cam.pos.z,
                cam.yaw_deg,
                cam.pitch_deg,
                fc.last_dist,
                cam.fov_y_deg,
                fc.idle
            );
            if let Some(f) = csv.as_mut() {
                let _ = writeln!(f, "{line}");
            }
            if f % ((hz / 4.0).round().max(1.0) as usize) == 0 { // motion13: every 0.25 s at any rate
                log::info!("move-script {line}");
            }
            for e in &o.events {
                log::info!("move-script t {t:.3} event {e:?}");
            }
            if let Some(l) = &o.land55 {
                log::info!("move-script t {t:.3} land55 kind {} speed {:.1} {}", l.kind, l.speed, crate::player55::line166(l, 1000.0)); // fall166
            }
        } else if car != ",,,," {
            // motion14: in a car there is no on-foot output: camera + car columns only.
            let line = format!(
                "{te:.4},car,,,,{:.3},{:.3},{:.3},,,,,{:.3},{:.3},{:.3},{:.2},{:.2},,{:.2},,{car}",
                p.x, p.y, p.z, cam.pos.x, cam.pos.y, cam.pos.z, cam.yaw_deg, cam.pitch_deg, cam.fov_y_deg
            );
            if let Some(f) = csv.as_mut() {
                let _ = writeln!(f, "{line}");
            }
            if f % ((hz / 4.0).round().max(1.0) as usize) == 0 {
                log::info!("move-script {line}");
            }
        }
        for name in shots {
            let out = Path::new("out").join(format!("{name}.png"));
            shot(&out, player, ents, drive, cam, world, renderer);
        }
    }
    if let Some(mut f) = csv {
        let _ = f.flush();
    }
    let _ = Vec3::ZERO;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_script() {
        let (c, end) = parse("# x\nat 0 keys W Shift\nat 1.5 tap Space\nat 2 look 90 0\nat 3 shot a\nend 4\n").unwrap();
        assert_eq!(end, 4.0);
        assert_eq!(c.len(), 4);
        assert_eq!(c[0].1, Cmd::Keys(vec![KeyCode::KeyW, KeyCode::ShiftLeft]));
        assert!(parse("at x keys W").is_err());
        assert!(parse("at 1 keys Q").is_err());
    }
}
