// SPDX-License-Identifier: Apache-2.0
//! dev144 (#70 #147 #150): the director-mode actions that need the running game (child module of app.rs so it
//! can reach `Running`). Everything returns at once unless director mode (F10) is ON, a custom mission
//! (mission_creator.rs, id cm144) is running, or the QA script STILWATER_DIR144_QA is set.
//!   L  load the last director_repro.txt block: director camera, player position, hour, mission (GUESSED: a
//!      different story mission in the file is created fresh at its start marker, started if it was active)
//!   C / V  car / ped at the crosshair (ped = a mission-layer NPC, presets cycle; car = SPAWN_CAR or STILWATER_CRASH132_CAR)
//!   Y / U  weather slider (director.rs apply_weather) - only while director is ON, restored on exit
//!   M + 1..7  mission creator (6 = play now: register + Mission::new("cm144") + player to the start marker,
//!      7 = load only: walk into the marker). After MISSION COMPLETE the previous story mission comes back.
//! QA: STILWATER_DIR144_QA="t:TOKEN,t:TOKEN" (t = seconds since the first frame). TOKEN = F10 | a key letter |
//!   a digit | +W / -W (hold / release) | pitch=<deg> | cam=x/y/z/yaw/pitch | tp=goal | tp=start | kill (cm144 target)
//!   | shot (fps70 screenshot, any screen) | key=Enter|Space|E (one game-key frame, e.g. continue on MISSION COMPLETE).
use glam::Vec3;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub(super) struct Dir144 {
    t: f32,
    qa: Option<Vec<(f32, String)>>,
    base_fog: Option<(f32, f32)>, // fog_density, fog_start before the weather slider touched them
    peds: u32,
    prev_mission: Option<String>, // story mission to restore after the custom one
    cm_started: bool,
    qa_release: Vec<KeyCode>, // QA key=<K> presses: released the next frame
}

static ST: std::sync::Mutex<Option<Dir144>> = std::sync::Mutex::new(None);

const PED_PRESETS: [&str; 5] = ["TS_X_M_Thug2-01", "LC_X_M_Killa1-01", "WR_X_M_Thug1-01", "VK_X_M_Killa1-02", "WR_X_F_Thug1-01"]; // seen spawning in s126+ logs

fn key_of(s: &str) -> Option<KeyCode> {
    Some(match s.to_ascii_uppercase().as_str() {
        "F10" => KeyCode::F10, "W" => KeyCode::KeyW, "A" => KeyCode::KeyA, "S" => KeyCode::KeyS, "D" => KeyCode::KeyD,
        "Q" => KeyCode::KeyQ, "E" => KeyCode::KeyE, "SHIFT" => KeyCode::ShiftLeft,
        "L" => KeyCode::KeyL, "C" => KeyCode::KeyC, "V" => KeyCode::KeyV, "Y" => KeyCode::KeyY, "U" => KeyCode::KeyU,
        "O" => KeyCode::KeyO, "M" => KeyCode::KeyM, "P" => KeyCode::KeyP, "N" => KeyCode::KeyN, "J" => KeyCode::KeyJ,
        "T" => KeyCode::KeyT, "G" => KeyCode::KeyG,
        "1" => KeyCode::Digit1, "2" => KeyCode::Digit2, "3" => KeyCode::Digit3, "4" => KeyCode::Digit4,
        "5" => KeyCode::Digit5, "6" => KeyCode::Digit6, "7" => KeyCode::Digit7, "8" => KeyCode::Digit8,
        _ => return None,
    })
}

impl super::Running {
    /// Once per frame (app.rs Running::frame, after the director70 block). `raw` = real frame time.
    pub(super) fn dir144_frame(&mut self, raw: f32) {
        let mut g = ST.lock().unwrap_or_else(|e| e.into_inner());
        let st = g.get_or_insert_with(|| {
            let qa = std::env::var("STILWATER_DIR144_QA").ok().filter(|v| !v.trim().is_empty()).map(|v| {
                v.split(',').filter_map(|p| { let (t, k) = p.split_once(':')?; Some((t.trim().parse::<f32>().ok()?, k.trim().to_string())) }).collect::<Vec<_>>()
            });
            if let Some(q) = &qa { log::info!("dev144 qa: {} steps", q.len()); }
            Dir144 { qa, ..Default::default() }
        });
        let mut s = std::mem::take(st);
        drop(g);
        self.dir144_inner(&mut s, raw);
        *ST.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
    }

    fn dir144_inner(&mut self, s: &mut Dir144, raw: f32) {
        s.t += raw.clamp(0.0, 0.25);
        if s.qa.is_some() { self.dir144_qa(s); }
        if crate::director::on() {
            crate::director::set_hour(self.look.hour);
            for a in crate::director::take_actions() { self.dir144_action(s, a); }
            // weather slider (resample the clock look, then grey it down)
            if crate::director::weather().is_some_and(|w| w > 0.0) {
                let base = *s.base_fog.get_or_insert((self.renderer.lighting.fog_density, self.renderer.lighting.fog_start));
                crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
                crate::director::apply_weather(&mut self.renderer.lighting, base.0, base.1);
            } else { self.dir144_weather_off(s); }
        } else { self.dir144_weather_off(s); }
        // custom mission: back to the story mission after MISSION COMPLETE / failure
        if let Some(prev) = s.prev_mission.clone() {
            if self.mission.name().eq_ignore_ascii_case(crate::mission_creator::ID) {
                if self.mission.active() { s.cm_started = true; }
                let over = self.mission.outcome().is_some() || (s.cm_started && !self.mission.active());
                if over && !self.mission.end_screen_active() {
                    log::info!("dev144 cm144: custom mission over ({:?}) -> back to story mission {prev}", self.mission.outcome());
                    self.saves.missions_done.retain(|m| !m.eq_ignore_ascii_case(crate::mission_creator::ID));
                    self.mission = crate::mission::Mission::new(self.cs_packs.clone(), &prev, false);
                    s.prev_mission = None;
                    s.cm_started = false;
                }
            } else { s.prev_mission = None; }
        }
    }

    fn dir144_weather_off(&mut self, s: &mut Dir144) {
        if let Some((d, st)) = s.base_fog.take() {
            self.renderer.lighting.fog_density = d;
            self.renderer.lighting.fog_start = st;
            crate::look::set_time(&mut self.renderer, &self.look.tod, self.look.hour);
        }
    }

    /// Point under the director crosshair (screen centre).
    fn dir144_aim(&self) -> Option<Vec3> {
        let c = crate::director::cam()?;
        self.player.physics().raycast_static(c.pos, c.forward(), 500.0).map(|h| h.point)
    }

    fn dir144_action(&mut self, s: &mut Dir144, a: crate::director::Action) {
        use crate::director::{set_msg, Action};
        let cam_yaw = crate::director::cam().map_or(0.0, |c| c.yaw_deg);
        match a {
            Action::SpawnCar => match self.dir144_aim() {
                Some(p) => {
                    let ok = self.drive.qa_spawn_parked132(self.player.physics_mut(), p + Vec3::Y * 0.3, (-cam_yaw + 90.0).to_radians());
                    set_msg(format!("car at {:.1} {:.1} {:.1}: {}", p.x, p.y, p.z, if ok { "spawned" } else { "FAILED (car type not loaded)" }));
                }
                None => set_msg("car: nothing under the crosshair"),
            },
            Action::SpawnPed => match self.dir144_aim() {
                Some(p) => {
                    let preset = PED_PRESETS[s.peds as usize % PED_PRESETS.len()];
                    s.peds += 1;
                    self.mission.actors.spawn(&format!("dir144_ped{}", s.peds), preset, "dir144", p, (-cam_yaw + 180.0).to_radians(), None, false);
                    set_msg(format!("ped {preset} at {:.1} {:.1} {:.1}", p.x, p.y, p.z));
                }
                None => set_msg("ped: nothing under the crosshair"),
            },
            Action::LoadRepro => self.dir144_load_repro(),
            Action::Creator(k @ (1..=5 | 8)) => { let m = crate::mission_creator::edit(k, self.dir144_aim(), cam_yaw); set_msg(m); }
            Action::Creator(k) => self.dir144_play(s, k == 6),
        }
    }

    /// 6 / 7: start the custom mission (6 = put the player on the start marker = starts at once).
    fn dir144_play(&mut self, s: &mut Dir144, now: bool) {
        use crate::director::set_msg;
        let c = match crate::mission_creator::for_play() { Ok(c) => c, Err(e) => { set_msg(format!("cannot play: {e}")); return; } };
        let Some((start, facing)) = c.start else { set_msg("cannot play: no start marker"); return };
        if !self.mission.name().eq_ignore_ascii_case(crate::mission_creator::ID) { s.prev_mission = Some(self.mission.name().to_string()); }
        else if s.prev_mission.is_none() { s.prev_mission = Some("tss01".into()); } // GUESSED fallback
        crate::mission_creator::register(c.clone());
        self.mission = crate::mission::Mission::new(self.cs_packs.clone(), crate::mission_creator::ID, false);
        s.cm_started = false;
        if now {
            crate::director::off();
            self.window.set_title("Stilwater");
            if self.player.in_vehicle() { self.drive.exit(&mut self.player); }
            crate::mission::Mission::teleport(&mut self.player, &mut self.camera, start, (-facing).to_radians());
        }
        set_msg(format!("custom mission '{}' loaded{}", c.title, if now { ", starting" } else { ": walk into the start marker" }));
    }

    fn dir144_load_repro(&mut self) {
        use crate::director::set_msg;
        let path = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("director_repro.txt"))).unwrap_or_else(|| "director_repro.txt".into());
        let text = match std::fs::read_to_string(&path) { Ok(t) => t, Err(e) => { set_msg(format!("no repro file {}: {e}", path.display())); return; } };
        let Some(block) = text.rsplit("--- director70 repro").next().filter(|b| b.contains("camera:")) else { set_msg("repro file has no block"); return };
        let nums = |l: &str| l.split_whitespace().filter_map(|x| x.parse::<f32>().ok()).collect::<Vec<_>>();
        let mut done = Vec::new();
        for line in block.lines() {
            let line = line.trim();
            if let Some(r) = line.strip_prefix("camera:") {
                let n = nums(&r.replace("--pos", " ").replace("--look", " ").replace("fov", " "));
                if n.len() >= 5 { crate::director::set_cam(Vec3::new(n[0], n[1], n[2]), n[3], n[4], n.get(5).copied()); done.push("camera"); }
            } else if let Some(r) = line.strip_prefix("player:") {
                let n = nums(r);
                if n.len() >= 3 {
                    if self.player.in_vehicle() { self.drive.exit(&mut self.player); }
                    let yaw = crate::director::cam().map_or(0.0, |c| (-c.yaw_deg).to_radians());
                    crate::mission::Mission::teleport(&mut self.player, &mut self.camera, Vec3::new(n[0], n[1], n[2]), yaw);
                    done.push("player");
                }
            } else if let Some(r) = line.strip_prefix("hour:") {
                if let Some(h) = nums(r).first() { let d = h - self.look.hour; self.step_time(d); done.push("hour"); }
            } else if let Some(r) = line.strip_prefix("mission:") {
                let r = r.trim();
                let name = r.split_whitespace().next().unwrap_or("-").to_ascii_lowercase();
                let active = r.contains("(active true)");
                if name != "-" && !name.is_empty() && name != crate::mission_creator::ID && !name.eq_ignore_ascii_case(self.mission.name()) {
                    self.mission = crate::mission::Mission::new(self.cs_packs.clone(), &name, active); // GUESSED: fresh at its start
                    done.push("mission");
                }
            }
        }
        set_msg(format!("repro loaded ({}): {}", path.file_name().map_or("?".into(), |f| f.to_string_lossy().to_string()), if done.is_empty() { "nothing".into() } else { done.join(", ") }));
    }

    fn dir144_qa(&mut self, s: &mut Dir144) {
        for k in std::mem::take(&mut s.qa_release) { self.keys.remove(&k); }
        let due: Vec<String> = { let q = s.qa.as_mut().unwrap(); let (now, later): (Vec<_>, Vec<_>) = q.drain(..).partition(|(t, _)| *t <= s.t); *q = later; now.into_iter().map(|x| x.1).collect() };
        for tok in due {
            log::info!("dev144 qa t {:.1}: {tok}", s.t);
            if tok.eq_ignore_ascii_case("F10") {
                crate::director::toggle(&self.camera);
                if !crate::director::on() { self.window.set_title("Stilwater"); }
            } else if let Some(v) = tok.strip_prefix("pitch=") {
                if let (Some(c), Ok(p)) = (crate::director::cam(), v.parse::<f32>()) { crate::director::set_cam(c.pos, c.yaw_deg, p, None); }
            } else if let Some(v) = tok.strip_prefix("cam=") {
                let n: Vec<f32> = v.split('/').filter_map(|x| x.parse().ok()).collect();
                if n.len() >= 5 { crate::director::set_cam(Vec3::new(n[0], n[1], n[2]), n[3], n[4], None); }
            } else if let Some(v) = tok.strip_prefix("tp=") {
                let c = crate::mission_creator::for_play().ok();
                let p = c.and_then(|c| if v == "goal" { c.goal } else { c.start.map(|x| x.0) });
                if let Some(p) = p { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p, 0.0); }
            } else if tok.eq_ignore_ascii_case("shot") {
                crate::fps70::request_shot(); // saved as <exe dir>/Screenshots/stilwater_sr2_<unix>.png (any screen, end screens too)
            } else if let Some(k) = tok.strip_prefix("key=") {
                let code = match k.to_ascii_lowercase().as_str() { "enter" => Some(KeyCode::Enter), "space" => Some(KeyCode::Space), "e" => Some(KeyCode::KeyE), _ => None };
                if let Some(c) = code { self.keys.insert(c); s.qa_release.push(c); } // game key (not director): one frame down
            } else if tok.eq_ignore_ascii_case("kill") {
                let me = self.player.position();
                let ids: Vec<u64> = self.mission.actors.list.iter().filter(|a| a.alive && a.name.eq_ignore_ascii_case("cm144_target")).map(|a| a.id).collect();
                log::info!("dev144 qa: kill {} cm144 target(s)", ids.len());
                for id in ids { self.mission.actors.on_hit(id, true, me); }
            } else if let Some(k) = tok.strip_prefix('+').and_then(key_of) {
                crate::director::key(k, true, false);
            } else if let Some(k) = tok.strip_prefix('-').and_then(key_of) {
                crate::director::key(k, false, false);
            } else if let Some(k) = key_of(&tok) {
                crate::director::key(k, true, false);
                crate::director::key(k, false, false);
            } else { log::warn!("dev144 qa: unknown token {tok}"); }
        }
    }
}
