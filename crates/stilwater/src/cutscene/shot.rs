// SPDX-License-Identifier: Apache-2.0
//! cutscene9: `--cutscene <name> --screenshot out.png --cs-time <s>` and
//! `--cutscene-check` (load every cutscene headless, report problems).

use super::{Cutscene, def};
use crate::Args;
use crate::assets::Assets;
use sr_render::{FlyCamera, Renderer};
use std::time::{Duration, Instant};

/// Put the start camera at the cutscene camera at `--cs-time`.
pub fn shot_args(mut args: Args, assets: &Assets) -> Args {
    let (Some(name), Some(dir)) = (args.cutscene.clone(), assets.packs_dir.clone()) else { return args };
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
        Ok(p) => p,
        Err(e) => {
            log::error!("cutscene: packfiles: {e}");
            return args;
        }
    };
    match def::load(&packs, &name) {
        Ok(d) => {
            let t = args.cs_time.clamp(0.0, d.duration());
            if let Some(s) = d.camera.sample(t) {
                let mut cam = FlyCamera { pos: d.world(s.pos), ..Default::default() };
                cam.look_at(cam.pos + d.world_dir(s.rot.inverse() * glam::Vec3::Z)); // cutscene10: inverse rotation
                args.pos = Some(cam.pos);
                args.look = Some((cam.yaw_deg, cam.pitch_deg));
                log::info!("cutscene {name}: t {t:.2} shot {} camera {:?} yaw {:.1} pitch {:.1}", s.shot + 1, cam.pos, cam.yaw_deg, cam.pitch_deg);
            }
            args.cs_chunks = d.chunks.clone();
            // cutscene10: the scene's set_time_of_day (tss_intro: 22:00).
            if let Some(h) = d.time_of_day {
                args.time = h.rem_euclid(24.0);
                log::info!("cutscene {name}: time of day {:.2} h", args.time);
            }
        }
        Err(e) => log::error!("cutscene {name}: {e}"),
    }
    args
}

/// Load the cutscene (blocking), seek to `--cs-time`, pose, set the camera.
pub fn prepare(args: &Args, assets: &Assets, renderer: &mut Renderer, cam: &mut FlyCamera) -> Option<Cutscene> {
    let name = args.cutscene.as_deref()?;
    let mut c = Cutscene::new(assets.packs_dir.clone(), name);
    let t0 = Instant::now();
    while c.loading() && t0.elapsed() < Duration::from_secs(180) {
        c.update(0.0, None, renderer);
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(e) = &c.error {
        log::error!("cutscene {name}: {e}");
        return None;
    }
    c.seek(args.cs_time);
    // cutscene10: STILWATER_CS_AUDIO=1 -> decode the soundtrack once and log it (no device in shots)
    if std::env::args().any(|a| a == "--cs-audio")
        && let (Some(cue), Some(dir)) = (c.def.as_ref().and_then(|d| d.audio.clone()), assets.packs_dir.as_deref())
    {
        if let Err(e) = super::audio_cs::decode(dir, &cue) {
            log::warn!("cutscene audio: {e}");
        }
    }
    c.pose(None);
    c.apply_faces(renderer, None); // face16
    c.apply_camera(cam);
    renderer.lighting.local_lights = c.point_lights(); // cutscene11: s11-lights in shots
    if c.apply_light_ambient(&mut renderer.lighting) { log::info!("scene24: shot light-set ambient {:?}", renderer.lighting.tod.ambient); } // scene24
    {
        let n = c.point_lights().iter().filter(|l| l.radius > 0.0).count();
        log::info!("cutscene11: {name} t {:.2}: {n} named lights active ({} records)", c.t, c.def.as_ref().map_or(0, |d| d.light_records.len()));
    }
    for (a, p) in c.actor_positions() {
        log::info!("cutscene10: {name} t {:.2} actor {a} at {p:?} dist {:.1}", c.t, p.distance(cam.pos)); // cutscene10
    }
    log::info!("cutscene {name}: loaded in {:.1}s, shot at {:.2} s, camera {:?} fov {:.1}", t0.elapsed().as_secs_f32(), c.t, cam.pos, cam.fov_y_deg);
    Some(c)
}

/// `--cutscene-check`: every cutscene: def, clips, actor presets.
pub fn check(assets: &Assets) -> anyhow::Result<()> {
    let dir = assets.packs_dir.clone().ok_or_else(|| anyhow::anyhow!("--cutscene-check needs packfiles"))?;
    let packs = std::sync::Arc::new(sr_formats::vpp::PackSet::open_dir(&dir)?);
    let chars = sr_character::Assets::from_packset(packs.clone());
    let mut presets: std::collections::HashMap<String, Result<usize, String>> = Default::default();
    let mut lines = vec!["name,ok,duration,shots,actors,clips,clips_ok,presets_failed,audio,chunks,problems".to_string()];
    let (mut ok_n, mut all_n) = (0, 0);
    for name in def::all_names(&packs) {
        all_n += 1;
        let mut problems: Vec<String> = Vec::new();
        let (mut dur, mut shots, mut actors, mut clips, mut clips_ok, mut pfail) = (0.0, 0, 0, 0, 0, 0);
        let (mut audio, mut chunks) = (String::new(), String::new());
        match def::load(&packs, &name) {
            Ok(d) => {
                dur = d.duration();
                shots = d.camera.shots.len();
                actors = d.actors.len();
                audio = d.audio.clone().unwrap_or_default();
                chunks = d.chunks.join(" ");
                for a in &d.actors {
                    let r = presets
                        .entry(a.preset.to_ascii_lowercase())
                        .or_insert_with(|| sr_character::Character::assemble(&chars, &a.preset).map(|c| c.rig.bones.len()).map_err(|e| e.to_string()));
                    if let Err(e) = r {
                        pfail += 1;
                        problems.push(format!("{}={}: {e}", a.name, a.preset));
                    }
                    for c in a.clips() {
                        clips += 1;
                        match chars.anim(c) {
                            Ok(_) => clips_ok += 1,
                            Err(e) => problems.push(format!("{c}: {e}")),
                        }
                    }
                }
                log::info!("scene21 check {name}: subs {} spawning {:?} other {:?}", d.subtitles.len(), d.spawning, d.other_calls.iter().take(40).collect::<Vec<_>>()); // scene21
                if d.camera.shots.is_empty() || dur <= 0.0 {
                    problems.push("empty camera".into());
                }
            }
            Err(e) => problems.push(e),
        }
        let ok = problems.is_empty();
        ok_n += ok as usize;
        log::info!("cutscene-check {name}: {} {dur:.1}s shots {shots} actors {actors} clips {clips_ok}/{clips} {:?}", if ok { "OK" } else { "PROBLEM" }, problems);
        lines.push(format!("{name},{ok},{dur:.2},{shots},{actors},{clips},{clips_ok},{pfail},{audio},{chunks},\"{}\"", problems.join("; ").replace('"', "'")));
    }
    let _ = std::fs::create_dir_all("out");
    std::fs::write("out/cutscene9_check.csv", lines.join("\n"))?;
    log::info!("cutscene-check: {ok_n}/{all_n} cutscenes load without problems; wrote out/cutscene9_check.csv");
    Ok(())
}
