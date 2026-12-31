// SPDX-License-Identifier: Apache-2.0
//! mods175 (USER s175): the game side of the mods/ folder (child module of app.rs, reaches `Running`). NEW GAME / LOAD GAME turn the
//! player's choices into the active set ([`crate::mods175::apply`]); what changed is swapped in the running engine on the next
//! frame, so nothing needs a restart: the city is built again (near + far layer), collision of the touched chunks, custom
//! doors, knockable props and building models are dropped, bowling / basketball leave whatever game was open.
//! QA: STILWATER_MODS175_QA="t:verb t:verb ..." (seconds since the main menu): up down left right ok back pl pr (real menu keys) |
//! click=x,y (window pixels) | start (creator -> game) | tp=x,y,z,yaw | hold=<w|a|s|d|e|space>*<s> | shot=<label> | save=<slot> |
//! load=<slot> | quit (to the main menu) | log | exit.

use super::{Args, Running};
use crate::frontend::{Action, MenuKey, SaveRef, Screen};
use glam::Vec3;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock};
use winit::keyboard::KeyCode;

static ASSETS: OnceLock<Arc<crate::assets::Assets>> = OnceLock::new();
pub(super) fn set_assets(a: Arc<crate::assets::Assets>) {
    let _ = ASSETS.set(a);
}
pub(super) fn assets176() -> Option<Arc<crate::assets::Assets>> {
    ASSETS.get().cloned()
}
/// mods176: a game was started or loaded: scripts start from the beginning, their people go (also when the mod set is the same).
static RESTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Applied at a game start, not yet swapped in: what changed + chunk stems of the old buildings.
static PENDING: Mutex<Option<(crate::mods175::Change, HashSet<String>)>> = Mutex::new(None);

impl Running {
    /// Every frontend action, before it runs.
    pub(super) fn mods175_action(&mut self, a: &Action) {
        if !crate::mods175::on() || !matches!(a, Action::OpenCreator | Action::StartGame(_) | Action::LoadGame(_)) {
            return;
        }
        if !matches!(a, Action::OpenCreator) {
            RESTART.store(true, std::sync::atomic::Ordering::Relaxed); // mods176
        }
        let old = crate::bldmod::stems175();
        if let Some(c) = crate::mods175::apply() {
            log::info!("mods175: mod set changed: {c:?}");
            let mut p = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            match p.as_mut() {
                Some((o, s)) => {
                    s.extend(old);
                    *o = crate::mods175::Change { world: o.world | c.world, bowling: o.bowling | c.bowling, basketball: o.basketball | c.basketball, missions: o.missions | c.missions, scripts: o.scripts | c.scripts };
                }
                None => *p = Some((c, old)),
            }
        }
    }

    /// Frame start: swap a changed mod set in.
    pub(super) fn mods175_frame(&mut self, args: &Args) {
        if qa_on() {
            self.mods175_qa();
        }
        let Some((c, mut stems)) = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        let t = std::time::Instant::now();
        if c.bowling {
            if !super::bowl161_app::on() {
                super::bowl161_app::reset175();
            }
            self.alley163 = Default::default();
        }
        if c.basketball && !super::hoop171::on() {
            super::hoop171::reset175();
        }
        let tex = crate::mods175::take_changed_textures176();
        if !tex.is_empty() {
            self.renderer.forget_textures176(&tex); // mods176
        }
        if c.world && let Some(assets) = ASSETS.get() {
            stems.extend(crate::bldmod::stems175());
            let mut w = crate::make_world(args, assets);
            w.radius = self.world.radius;
            w.max_full = self.world.max_full;
            w.never_unload = self.world.never_unload;
            self.world = w;
            self.interiors.first = true; // interior variants go in again
            self.player.drop_collision175(&stems);
            self.doors.drop_custom175(self.player.physics_mut());
            self.props27 = crate::props_dyn::DynProps::new();
            self.bld160 = Default::default();
        }
        log::info!("mods175: new mod set in the engine in {:.0} ms (city rebuilt: {}, chunks {stems:?})", t.elapsed().as_secs_f32() * 1000.0, c.world);
    }

    fn mods175_qa(&mut self) {
        struct Qa {
            t0: Option<std::time::Instant>,
            steps: Vec<(f32, String)>,
            held: Vec<(f32, KeyCode)>,
        }
        static QA: Mutex<Option<Qa>> = Mutex::new(None);
        let (now, due) = {
            let mut g = QA.lock().unwrap_or_else(|e| e.into_inner());
            let q = g.get_or_insert_with(|| {
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(std::env::var("STILWATER_MODS175_QA_MAX").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(300)));
                    log::error!("mods175 QA: watchdog exit");
                    crate::exit147(5);
                });
                let s = std::env::var("STILWATER_MODS175_QA").unwrap_or_default();
                Qa { t0: None, held: Vec::new(), steps: s.split_whitespace().filter_map(|e| e.split_once(':')).filter_map(|(t, v)| Some((t.parse().ok()?, v.to_owned()))).collect() }
            });
            if q.t0.is_none() && (self.frontend.booting() || self.frontend.screen == Screen::Legal) {
                return;
            }
            let now = q.t0.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f32();
            q.held.retain(|(end, k)| {
                let keep = now < *end;
                if keep { self.keys.insert(*k); } else { self.keys.remove(k); }
                keep
            });
            let (d, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut q.steps).into_iter().partition(|(t, _)| *t <= now);
            q.steps = rest;
            for (_, v) in &d {
                if let Some(h) = v.strip_prefix("hold=") {
                    let (k, s) = h.split_once('*').unwrap_or((h, "0.2"));
                    let code = match k { "w" => KeyCode::KeyW, "a" => KeyCode::KeyA, "s" => KeyCode::KeyS, "d" => KeyCode::KeyD, "e" => KeyCode::KeyE, "space" => KeyCode::Space, "enter" => KeyCode::Enter, "k" => KeyCode::KeyK, "j" => KeyCode::KeyJ, _ => continue };
                    q.held.push((now + s.parse().unwrap_or(0.2), code));
                }
            }
            (now, d)
        };
        for (_, v) in due {
            log::info!("mods175 QA {now:.1} s: {v} (screen {:?})", self.frontend.screen);
            let key = match v.as_str() {
                "up" => Some(MenuKey::Up), "down" => Some(MenuKey::Down), "left" => Some(MenuKey::Left), "right" => Some(MenuKey::Right),
                "ok" => Some(MenuKey::Accept), "back" => Some(MenuKey::Back), "pl" => Some(MenuKey::PageLeft), "pr" => Some(MenuKey::PageRight),
                _ => None,
            };
            let packs = self.cs_packs.clone();
            let nums = |s: &str| s.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).collect::<Vec<_>>();
            if let Some(k) = key {
                let a = self.frontend.key(k);
                self.menu_action(a, packs.as_deref());
            } else if let Some(p) = v.strip_prefix("click=") {
                let n = nums(p);
                if n.len() == 2 {
                    self.frontend.mouse_move(n[0], n[1]);
                    let a = self.frontend.click();
                    self.menu_action(a, packs.as_deref());
                }
            } else if let Some(b) = v.strip_prefix("pad=") { // a fake pad frame through the real pad -> menu mapping
                use crate::input_device as pad;
                let btn = |b: &str| match b { "a" => pad::A, "b" => pad::B, "lb" => pad::LB, "rb" => pad::RB, "start" => pad::START, _ => 0 };
                let nav = match b { "up" => Some(pad::DPAD_UP), "down" => Some(pad::DPAD_DOWN), "left" => Some(pad::DPAD_LEFT), "right" => Some(pad::DPAD_RIGHT), _ => None };
                let f = pad::PadFrame { pressed: btn(b), ..Default::default() };
                for k in pad::menu_keys(&f, nav) {
                    let a = self.frontend.key(k);
                    self.menu_action(a, packs.as_deref());
                }
            } else if v == "kill" { // the target of a mod mission
                let me = self.player.position();
                let ids: Vec<u64> = self.mission.actors.list.iter().filter(|a| a.alive && a.name.eq_ignore_ascii_case("cm144_target")).map(|a| a.id).collect();
                log::info!("mods175 QA: {} target(s)", ids.len());
                for id in ids {
                    self.mission.actors.on_hit(id, true, me);
                }
            } else if v == "start" {
                self.creator7_exit(crate::creator::CreatorExit::Start, packs.as_deref());
            } else if let Some(p) = v.strip_prefix("tp=") {
                let n = nums(p);
                if n.len() == 4 {
                    crate::mission::Mission::teleport(&mut self.player, &mut self.camera, Vec3::new(n[0], n[1], n[2]), n[3].to_radians());
                    if let Some(h) = std::env::var("STILWATER_MODS175_QA_HOUR").ok().and_then(|h| h.trim().parse::<f32>().ok()) {
                        let d = h - self.look.hour;
                        self.step_time(d);
                    }
                }
            } else if let Some(l) = v.strip_prefix("shot=") {
                // mods176: kept until the draw: other QA hooks later in the frame set melee_cap back to None (18203 wrote no pictures)
                *SHOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("{}/{}_{l}", std::env::var("STILWATER_MODS175_QA_OUT").unwrap_or_else(|_| "s176/mods176".into()), std::env::var("STILWATER_QA_TAG").unwrap_or_else(|_| "x".into())));
            } else if let Some(s) = v.strip_prefix("save=") {
                self.menu_action(Action::SaveGame(s.parse().unwrap_or(2)), packs.as_deref());
            } else if let Some(s) = v.strip_prefix("load=") {
                self.menu_action(Action::LoadGame(SaveRef::Slot(s.parse().unwrap_or(2))), packs.as_deref());
            } else if v == "quit" {
                self.frontend.in_game = false;
                self.frontend.go(Screen::Main);
                self.menu_action(Action::ToMainMenu, packs.as_deref());
            } else if v == "log" {
                let p = self.player.position();
                log::info!("mods175 QA log: feet {p:.2?} ground {:?} bowling {} basketball {} prompt {:?} mission {} active {} people {} | {:?}", self.player.ground_at(p), super::bowl161_app::on(), super::hoop171::on(),
                    self.hud.mission.as_ref().and_then(|m| m.prompt.clone()), self.mission.name(), self.mission.active(), self.mission.actors.list.len(), crate::mods175::entries(false).iter().map(|e| (e.m.id.clone(), e.chosen, e.status.clone())).collect::<Vec<_>>());
            } else if let Some(n) = v.strip_prefix("goprop=") { // mods176: stand 5 m from the nearest knockable prop with this in its name
                let me = self.player.position();
                if let Some((name, at)) = self.props27.nearest176(n, me) {
                    log::info!("mods175 QA: nearest '{n}' = {name} at {at:.1?}");
                    crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at + Vec3::new(0.0, 0.3, 4.0), 0.0);
                }
            } else if v == "info" { // mods176: the P key of the modder tools
                self.mods176_info();
            } else if let Some(p) = v.strip_prefix("look=") { // mods176: yaw,pitch of the view
                let n = nums(p);
                if n.len() == 2 {
                    self.camera.yaw_deg = n[0];
                    self.camera.pitch_deg = n[1];
                }
            } else if v == "exit" {
                self.flow_done = true;
            }
        }
    }
}

static SHOT: Mutex<Option<String>> = Mutex::new(None);
/// mods176: label of the QA picture asked for in this frame (app.rs, right before the draw).
pub(super) fn shot176() -> Option<String> {
    if !qa_on() { return None; }
    SHOT.lock().unwrap_or_else(|e| e.into_inner()).take()
}
pub(super) fn qa_on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MODS175_QA").is_ok_and(|v| !v.trim().is_empty()))
}

// ---------------------------------------------------------------- content that runs in the game: missions + scripts
/// Mission start marker: this close on foot shows the prompt (as activities, GUESSED).
const START_M: f32 = 2.0;
/// Things one script may have in the world.
const MAX_PEOPLE: u32 = 16;
const MAX_CARS: u32 = 8;

struct ModMission {
    id: String,
    author: String,
    c: crate::mission_creator::Custom,
    near: bool,
}
#[derive(Default)]
struct Live {
    /// mod set these belong to
    gn: Option<u32>,
    missions: Vec<ModMission>,
    /// story mission to come back to after a mod mission + it has started
    prev: Option<String>,
    started: bool,
    scripts: Vec<(crate::mods175_lua::Script, u32, u32)>,
    keys: HashSet<KeyCode>,
    t: f32,
    message: Option<(String, f32)>,
    prompt: Option<String>,
}
thread_local! { static LIVE: std::cell::RefCell<Live> = std::cell::RefCell::new(Live::default()); }

/// A mission file of a mod: the mission creator's format, with limits (its text goes into generated mission files).
pub(crate) fn mod_mission(p: &std::path::Path) -> Result<crate::mission_creator::Custom, String> {
    let b = crate::mods175::read_limited(p, 1 << 20)?;
    let t = String::from_utf8(b).map_err(|_| "save it as UTF-8 text".to_string())?;
    let mut c = crate::mission_creator::Custom::parse(&t).map_err(|e| e.to_string())?;
    if !crate::mods175_lua::valid_type(&c.actor_type) {
        return Err("actor_type is not a character type name".into());
    }
    let ok = |v: Vec3| v.is_finite() && v.abs().max_element() < 10_000.0;
    if ![c.start.map(|x| x.0), c.actor.map(|x| x.0), c.goal].into_iter().flatten().all(ok) || !c.goal_radius.is_finite() {
        return Err("a position is not on the map".into());
    }
    let clean = |s: &str, n: usize| s.chars().filter(|c| !c.is_control() && *c != '"').take(n).collect::<String>();
    c.title = clean(&c.title, 60);
    c.text = clean(&c.text, 160);
    c.goal_radius = c.goal_radius.clamp(1.0, 50.0);
    c.cash = c.cash.clamp(0, 100_000);
    c.respect = c.respect.clamp(0, 10_000);
    Ok(c)
}

impl Running {
    /// Once per unpaused gameplay frame (SR1, next to bowl161_frame).
    pub(super) fn mods175_play(&mut self, dt: f32, cinematic: bool) {
        if !crate::mods175::play_on() {
            return;
        }
        LIVE.with(|l| {
            let mut s = std::mem::take(&mut *l.borrow_mut());
            self.mods175_live(&mut s, dt, cinematic);
            *l.borrow_mut() = s;
        });
    }

    fn mods175_live(&mut self, s: &mut Live, dt: f32, cinematic: bool) {
        s.t += dt;
        s.prompt = None;
        if let Some((_, left)) = s.message.as_mut() {
            *left -= dt;
            if *left <= 0.0 {
                s.message = None;
            }
        }
        if RESTART.swap(false, std::sync::atomic::Ordering::Relaxed) || s.gn != Some(crate::mods175::generation()) {
            self.mods175_load(s);
        }
        self.mods175_missions(s, cinematic);
        let hit: Vec<KeyCode> = self.keys.iter().copied().filter(|k| !s.keys.contains(k)).collect();
        s.keys = self.keys.clone();
        if cinematic || !self.player.active || s.scripts.is_empty() {
            return;
        }
        let h = &self.combat.ctl.health.health;
        let snap = crate::mods175_lua::Snap { pos: self.player.position().to_array(), facing: self.player.facing().to_degrees(), health: h.fraction() * 100.0, cash: self.combat.ctl.wallet.cash, in_vehicle: self.player.in_vehicle(), hour: self.look.hour };
        for k in 0..s.scripts.len() {
            let mut cmds = Vec::new();
            let mut calls: Vec<(&str, Option<crate::mods175_lua::Arg>)> = hit.iter().take(4).map(|c| ("on_key", Some(crate::mods175_lua::Arg::Str(key_name(*c))))).collect();
            calls.push(("on_tick", Some(crate::mods175_lua::Arg::Num(dt))));
            for (f, a) in calls {
                match s.scripts[k].0.call(f, a, snap) {
                    Ok(c) => cmds.extend(c),
                    Err(e) => crate::mods175::report(&s.scripts[k].0.id.clone(), format!("script stopped: {e}")),
                }
            }
            self.mods175_do(s, k, cmds);
        }
    }

    /// The active set changed (or first frame): read the missions, start the scripts.
    fn mods175_load(&mut self, s: &mut Live) {
        let (gn, a) = crate::mods175::active();
        s.gn = Some(gn);
        s.missions.clear();
        s.scripts.clear();
        s.prompt = None;
        self.mission.actors.remove_group("mods175"); // mods176: 18504: people of a script stayed after it was turned off + LOAD GAME
        s.message = None;
        let author = |id: &str| crate::mods175::entries(false).into_iter().find(|e| e.m.id == id).map(|e| e.m.author).unwrap_or_default();
        for (id, p) in &a.missions {
            match mod_mission(p) {
                Ok(c) => s.missions.push(ModMission { id: id.clone(), author: author(id), c, near: false }),
                Err(e) => crate::mods175::report(id, format!("missions/{}: {e}", p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())),
            }
        }
        for (id, p) in &a.scripts {
            match crate::mods175::read_limited(p, crate::mods175::MAX_SCRIPT).and_then(|b| crate::mods175_lua::Script::new(id, &b)) {
                Ok(x) => {
                    log::info!("mods175: {id}: script started");
                    s.scripts.push((x, 0, 0));
                    let k = s.scripts.len() - 1;
                    match s.scripts[k].0.call("on_start", None, crate::mods175_lua::Snap { pos: self.player.position().to_array(), hour: self.look.hour, health: 100.0, cash: self.combat.ctl.wallet.cash, ..Default::default() }) {
                        Ok(c) => self.mods175_do(s, k, c),
                        Err(e) => crate::mods175::report(id, format!("script stopped: {e}")),
                    }
                }
                Err(e) => crate::mods175::report(id, format!("scripts/main.lua: {e}")),
            }
        }
        if !s.missions.is_empty() || !s.scripts.is_empty() {
            log::info!("mods175: {} mod mission(s), {} script(s) in this game", s.missions.len(), s.scripts.len());
        }
    }

    /// Do what script `k` asked for.
    fn mods175_do(&mut self, s: &mut Live, k: usize, cmds: Vec<crate::mods175_lua::Cmd>) {
        use crate::mods175_lua::Cmd;
        for c in cmds {
            match c {
                Cmd::Message(t) => s.message = Some((t, 5.0)),
                Cmd::Prompt(t) => s.prompt = Some(t),
                Cmd::Log(t) => log::info!("mods175: {}: {t}", s.scripts[k].0.id),
                Cmd::Cash(n) => {
                    let w = &mut self.combat.ctl.wallet;
                    w.cash = (w.cash + n).max(0);
                }
                Cmd::Heal => self.combat.ctl.health.health.revive_full(),
                Cmd::SetHour(h) => {
                    let d = h - self.look.hour;
                    self.step_time(d);
                }
                Cmd::Teleport(p, f) => {
                    if !self.player.in_vehicle() && !self.combat.ctl.health.health.is_dead() {
                        crate::mission::Mission::teleport(&mut self.player, &mut self.camera, Vec3::from(p), (-f).to_radians());
                    }
                }
                Cmd::Person { kind, at, facing, hostile } => {
                    let x = &mut s.scripts[k];
                    x.1 += 1;
                    // over the limit: the oldest one is replaced (spawn() removes the same name first)
                    let name = format!("mod_{}_{}", x.0.id, x.1 % MAX_PEOPLE);
                    self.mission.actors.spawn(&name, &kind, "mods175", Vec3::from(at), (facing + 180.0).to_radians(), None, hostile); // mods176: people / cars look along (sin yaw, cos yaw), the view along minus that
                }
                Cmd::Car { at, facing } => {
                    let x = &mut s.scripts[k];
                    if x.2 < MAX_CARS {
                        x.2 += 1;
                        let ok = self.drive.qa_spawn_parked132(self.player.physics_mut(), Vec3::from(at) + Vec3::Y * 0.3, (facing + 180.0).to_radians());
                        log::info!("mods175: {}: car {}/{MAX_CARS}: {ok}", x.0.id, x.2);
                    }
                }
            }
        }
    }

    fn mods175_missions(&mut self, s: &mut Live, cinematic: bool) {
        use crate::mission_creator as mc;
        // back to the story mission after the mod's one (dir144.rs does the same for the F10 mission creator)
        if let Some(prev) = s.prev.clone() {
            if self.mission.name().eq_ignore_ascii_case(mc::ID) {
                s.started |= self.mission.active();
                let over = self.mission.outcome().is_some() || (s.started && !self.mission.active());
                if over && !self.mission.end_screen_active() {
                    log::info!("mods175: mod mission over ({:?}) -> back to story mission {prev}", self.mission.outcome());
                    self.saves.missions_done.retain(|m| !m.eq_ignore_ascii_case(mc::ID));
                    self.mission = crate::mission::Mission::new(self.cs_packs.clone(), &prev, false);
                    s.prev = None;
                }
            } else {
                s.prev = None;
            }
            return;
        }
        for m in s.missions.iter_mut() {
            m.near = false;
        }
        if cinematic || s.missions.is_empty() || self.mission.active() || !self.player.active {
            return;
        }
        let me = self.player.position();
        for m in &s.missions {
            if let Some((p, _)) = m.c.start.filter(|x| x.0.distance(me) < 300.0) {
                crate::mission::act145_marker(&mut self.combat.extra_cards, p, me, s.t);
            }
        }
        if self.player.in_vehicle() || self.combat.ctl.health.health.is_dead() {
            return;
        }
        let Some(m) = s.missions.iter_mut().find(|m| m.c.start.is_some_and(|(p, _)| (p - me).with_y(0.0).length() < START_M && (p.y - me.y).abs() < 3.0)) else { return };
        m.near = true;
        let by = if m.author.is_empty() { String::new() } else { format!(" (by {})", m.author) };
        s.prompt = Some(format!("Press E to start: {}{by}", m.c.title));
        if self.keys.contains(&KeyCode::KeyE) && !s.keys.contains(&KeyCode::KeyE) {
            log::info!("mods175: {}: mission '{}' starts, story mission {} put aside", m.id, m.c.title, self.mission.name());
            s.prev = Some(self.mission.name().to_owned());
            s.started = false;
            mc::register(m.c.clone());
            self.mission = crate::mission::Mission::new(self.cs_packs.clone(), mc::ID, false); // the player stands on its marker: it starts
            s.prompt = None;
        }
    }
}

/// Marker cards are rebuilt every frame by the other users of extra_cards; texts of the mods go into the mission HUD.
pub(super) fn mods175_hud(h: &mut crate::mission::hud::MissionHud) {
    LIVE.with(|l| {
        let s = l.borrow();
        if h.prompt.is_none() && let Some(p) = &s.prompt {
            h.prompt = Some(p.clone());
        }
        if let Some((m, left)) = &s.message {
            h.help = Some(m.clone());
            h.help_rich = None;
            h.help_alpha = Some((left / 0.5).min(1.0));
        }
    });
}

/// Key names for on_key: "A".."Z", "0".."9", "F1".., "Space", "ArrowUp" ...
fn key_name(k: KeyCode) -> String {
    let t = format!("{k:?}");
    t.strip_prefix("Key").or_else(|| t.strip_prefix("Digit")).map_or(t.clone(), str::to_owned)
}

#[cfg(test)]
mod tests {
    #[test]
    fn mods175_mission_files_are_checked() {
        let p = std::env::temp_dir().join(format!("mods175_mission_{}.txt", std::process::id()));
        let base = "title = A \"quoted\" title\nobjective = kill\nstart = 1 2 3 0\nactor = 5 2 3 0\n";
        let run = |extra: &str| {
            std::fs::write(&p, format!("{base}{extra}")).unwrap();
            super::mod_mission(&p)
        };
        let c = run("cash = 999999999\nrespect = -5\ngoal_radius = 5000\n").unwrap();
        assert_eq!((c.title.as_str(), c.cash, c.respect, c.goal_radius), ("A quoted title", 100_000, 0, 50.0));
        // nothing from the file may end a string in the generated mission script
        assert!(run("actor_type = x\")os.exit()--\n").is_err());
        assert!(run("goal = NaN 0 0\n").is_err());
        assert!(run("objective = fly\n").is_err());
        assert!(run("just text\n").is_err());
        std::fs::write(&p, [0xffu8, 0xfe]).unwrap();
        assert!(super::mod_mission(&p).is_err());
        let _ = std::fs::remove_file(&p);
    }
}
