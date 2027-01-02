// SPDX-License-Identifier: Apache-2.0
//! lc01: story missions in the exe.
//!
//! - [`defs`]: `.cts` layout (navpoints, triggers, humans, groups, movers) and
//!   the string table.
//! - [`script`]: the mission's original Lua on `sr-script` with the natives a
//!   story mission needs; emits [`script::Command`]s.
//! - [`actors`]: mission NPCs (spawn, patrol, attack, shoot back, die).
//! - [`hud`]: objective / help / blips / cutscene card / end screen.
//! - [`headless`]: fake-world run (test + `--mission-headless`).
//!
//! [`Mission`] ties them to the exe: the mission start marker (walk into it,
//! or `--mission lc01`), per-frame ticking (after `Player::frame`, before
//! `World::update`), command application, equipment (movers) that the player
//! destroys by shooting it or pressing E next to it, end screen + reward.
//! Debug: F9 warps the player to the current waypoint / kill marker.

#![allow(dead_code)] // part of the API is for later missions and tests

pub mod actors;
pub mod defs;
pub mod gps;
pub mod headless;
pub mod hud;
pub mod script;
pub mod shot;
pub mod vehicles33; // mission33: live mission vehicles
pub mod route178; // drive178: road routes of script-driven cars (#316)
pub mod tss01; // s15-tss01_live: typed retail first-mission contract
pub mod comp110; // comp110: retail mission complete + UNLOCKED screens
pub mod npcgun178; // mis178 NPCGUN178: mission gunmen use their own retail weapon
pub mod mover185; // mover185: scripted moving world objects (gate, garage, train, jet)
pub mod nat178; // mis178 NAT178: script natives that were silent stubs (scripted cameras, NPC flags, force_fire ...)
pub mod gunai123; // gunai123 (s123 #113): retail gunfight AI for armed mission gunmen

use crate::combat::Combat;
use crate::player::Player;
use defs::{MissionDefs, Strings};
use glam::Vec3;
use script::{Command, MissionScript, Outcome, Source};
use sr_render::{FlyCamera, ParticleCard, Renderer};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use winit::keyboard::KeyCode;

/// Walk this close to the start marker to start the mission (metres; guess).
pub const START_RADIUS: f32 = 2.5;
/// Shots that destroy one piece of equipment (guess).
pub const EQUIPMENT_HITS: u32 = 3;
/// Shot hits within this radius of the equipment point count (metres).
const EQUIPMENT_RADIUS: f32 = 1.2;
/// E destroys equipment within this distance (metres).
const PLANT_RADIUS: f32 = 2.5;
/// End screen duration (seconds).
const END_SECONDS: f32 = 6.0;

/// Navpoint that marks a mover's position: `lc01_l2_equipment` ->
/// `lc01_l2_drug` (the mission puts its kill marker there). The movers
/// themselves (`DrugStillA01` in `sr_chunk16_DL`) are not placed by our
/// world yet, so the marker navpoint stands in for them (guess).
pub fn equipment_nav(mover: &str) -> String {
    let m = mover.to_ascii_lowercase();
    match m.strip_suffix("_equipment") {
        Some(base) => format!("{base}_drug"),
        None => m,
    }
}

/// Script team name -> notoriety faction.
/// fight133 (#173): tss01 hit Saints / Julius / Troy fight back (STILWATER_FIGHT133=0 = old).
pub fn fight133_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FIGHT133").map_or(true, |v| v.trim() != "0"))
}

fn faction(team: &str) -> Option<sr_gameplay::Faction> {
    use sr_gameplay::Faction;
    let t: String = team.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    match t.as_str() {
        "loscarnales" | "carnales" => Some(Faction::LosCarnales),
        "vicekings" | "vicelords" => Some(Faction::ViceKings), // mission21: retail table name "Vice Lords"
        "westsiderollerz" | "rollerz" | "rollers" => Some(Faction::Rollers),
        "police" | "cops" => Some(Faction::Police),
        _ => None,
    }
}

/// Notoriety points at the start of `level`.
fn level_points(n: &sr_gameplay::Notoriety, level: u8) -> f32 {
    n.tables.levels.iter().filter(|l| l.level == level).map(|l| l.limit).next().unwrap_or(level as f32 * 100.0)
}

/// End screen state.
struct End {
    outcome: Outcome,
    t: f32,
    /// comp110: screen index (0 = mission complete, 1.. = unlocks), its age, the unlocks the success
    /// function granted (unlockable_unlock order).
    screen110: usize,
    screen_t110: f32,
    unlocks110: Vec<String>,
}

pub struct Mission {
    name: String,
    source: Option<Source>,
    strings: Strings,
    defs: Rc<MissionDefs>,
    marker: Option<(Vec3, f32)>,
    script: Option<MissionScript>,
    pub actors: Actors,
    equipment_hits: HashMap<String, u32>,
    completed: bool,
    autostart: bool,
    end: Option<End>,
    prev_keys: HashSet<KeyCode>,
    display_name: String,
    time: f32,
    /// Waypoint / marker the F9 debug warp goes to next.
    reward_text: Vec<String>,
    player_spared: bool, // play16
    /// mission21: the store menu is open (set by the app before `update`).
    pub store_open: bool,
    /// play16: retail mission_start(name) from the success function; the app arms it.
    next: Option<String>,
    /// front22: `next` came from the testing respect waiver (walk into its marker, no autostart).
    next_waived: bool,
    /// scene22: ambient (peds, cars) spawning while this mission runs: script spawning_* calls and the
    /// spawning_* calls of the mission's cutscenes persist (tss01_scene01 turns peds off until tss01's spawning_on).
    pub ambient: (bool, bool),
    /// mission33: live mission vehicles (vehicles33.rs).
    pub veh33: vehicles33::Veh33,
    /// fight133: tss01 NPCs whose on_take_damage was already reported (lower case).
    fight133_cb: HashSet<String>,
}

use actors::Actors;

impl Mission {
    /// `packs_dir`: packfiles folder (None: missions off); `autostart`:
    /// start at once (`--mission <name>`).
    pub fn new(packs_dir: Option<PathBuf>, name: &str, autostart: bool) -> Self {
        let mut m = Self {
            name: name.to_ascii_lowercase(),
            source: None,
            strings: Strings::default(),
            defs: Rc::new(MissionDefs::default()),
            marker: None,
            script: None,
            actors: Actors::new(packs_dir.clone()),
            equipment_hits: HashMap::new(),
            completed: false,
            autostart,
            end: None,
            prev_keys: HashSet::new(),
            display_name: name.to_owned(),
            time: 0.0,
            reward_text: Vec::new(),
            player_spared: false, // play16
            store_open: false,
            next: None,
            next_waived: false,
            ambient: (true, true), // scene22
            veh33: Default::default(), // mission33
            fight133_cb: HashSet::new(), // fight133
        };
        let Some(dir) = packs_dir else { return m };
        let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
            Ok(p) => std::sync::Arc::new(p),
            Err(e) => {
                log::warn!("mission: cannot open {}: {e}", dir.display());
                return m;
            }
        };
        let source: Source = Rc::new(move |n: &str| packs.read(n).ok());
        let source = crate::mission_creator::wrap(&m.name, source); // dev144 (#150): custom mission cm144 only, else unchanged
        let source = crate::activity145::wrap(&m.name, source); // act145 (#254): generated activity mission only, else unchanged
        let mut defs = MissionDefs::default();
        // mission49: wr02 races on wr_racing01 (race007 checkpoints are navpoints of that file, RACE49_LUA drives them).
        let race49 = if script::on49() && m.name.eq_ignore_ascii_case("wr02") { "wr_racing01.cts" } else { "" };
        for f in ["mission_start.cts", &format!("{}.cts", m.name), race49] {
            if f.is_empty() { continue; } // mission49
            match source(f).map(|b| defs.add_cts(&b)) {
                Some(Ok(())) => {}
                Some(Err(e)) => log::warn!("mission: {f}: {e}"),
                None => log::warn!("mission: {f} not found"),
            }
        }
        // play130 #168 GPS130: retail district navpoints are always loaded; tss02's drop-off GPS saintsrow_church1_gps is one
        // (saintsrow.cts, VERIFIED) -> was None = no GPS / waypoint dot. STILWATER_GPS130=0 = old.
        if script::gps130_on() && !m.name.is_empty() {
            match source("saintsrow.cts").map(|b| defs.add_global_navs(&b)) {
                Some(Ok(n)) => log::info!("gps130: {n} saintsrow.cts navpoints added for {}", m.name),
                Some(Err(e)) => log::warn!("gps130: saintsrow.cts: {e}"),
                None => log::warn!("gps130: saintsrow.cts not found"),
            }
        }
        m.strings = source("US_Strings.txt").map(|b| Strings::parse(&b)).unwrap_or_default();
        if defs::help139_on() { /* play139 #178 HELP139 */
            match source("mission_help.xtbl") {
                Some(b) => { let n = m.strings.add_mission_help139(&b); log::info!("help139: {n} mission_help DisplayText aliases"); }
                None => log::warn!("help139: mission_help.xtbl not found"),
            }
        }
        m.defs = Rc::new(defs);
        m.source = Some(source);
        // play16: tss01 is a fist fight (the script strips all inventories).
        m.actors.unarmed = m.name == "tss01";
        // Learn the start marker from the script's mission_add record.
        match m.load_script() {
            Ok(s) => {
                m.marker = m.defs.nav(&s.info.start_nav).map(|n| (n.pos, n.engine_yaw()));
                log::info!(
                    "mission: {} marker {} at {:?} ({} strings, {} navpoints, {} triggers, {} humans){}",
                    m.name,
                    s.info.start_nav,
                    m.marker.map(|x| x.0),
                    m.strings.len(),
                    m.defs.navs.len(),
                    m.defs.triggers.len(),
                    m.defs.humans.len(),
                    if autostart { "; starting now" } else { "; walk into the marker to start" }
                );
            }
            Err(e) => log::warn!("mission: {}: {e:#}", m.name),
        }
        let dn = m.strings.resolve(&format!("MSN_{}_DISPLAY_NAME", m.name));
        if !dn.starts_with("MSN_") {
            m.display_name = dn;
        }
        m
    }

    fn load_script(&self) -> anyhow::Result<MissionScript> {
        let src = self.source.clone().ok_or_else(|| anyhow::anyhow!("no packfiles"))?;
        MissionScript::load(src, self.defs.clone(), &self.name)
    }

    /// load30: the first cutscene the mission script plays (`cutscene_play("tss01_scene01", ..)` in
    /// `<mission>.lua`, first in file order): the exe preloads it while the player walks up to the marker.
    pub fn first_cutscene(&self) -> Option<String> {
        let src = self.source.as_ref()?;
        let bytes = src(&format!("{}.lua", self.name))?;
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines() {
            let code = line.split("--").next().unwrap_or("");
            let Some(at) = code.find("cutscene_play(") else { continue };
            let rest = &code[at + "cutscene_play(".len()..];
            let Some(q0) = rest.find('"') else { continue };
            let Some(len) = rest[q0 + 1..].find('"') else { continue };
            let name = rest[q0 + 1..q0 + 1 + len].trim();
            if !name.is_empty() {
                return Some(name.to_owned());
            }
        }
        None
    }

    /// Variant chunks (mission interiors) the world must stream now.
    pub fn wanted_variants(&self) -> &[String] {
        if self.active() { &self.defs.variant_chunks } else { &[] }
    }

    /// A mission is running (or its end screen is up).
    /// play16: next story mission to arm (once).
    pub fn take_next(&mut self) -> Option<String> {
        self.next.take()
    }

    /// front22: the armed next mission came from the respect waiver (walk-in start, not autostart).
    pub fn next_waived(&self) -> bool {
        self.next_waived
    }

    /// play16: the mission was finished (success handled) in this session.
    pub fn completed(&self) -> bool {
        self.completed
    }

    pub fn active(&self) -> bool {
        self.script.is_some()
    }

    /// homie188: seconds left to revive party member `id` (None = he stands).
    pub(crate) fn down188(&self, id: u64) -> Option<f32> { self.actors.down188(id) }
    pub(crate) fn can_revive188(&self, me: Vec3) -> bool { self.actors.can_revive188(me) }

    /// follow110 (user s110): mission party members (retail party_add) for the HUD follower slots next to the
    /// health cluster: (combat id, hud_sheet_11 portrait). Story faces VERIFIED cells (recruit_story_*); the
    /// name -> face match and the fallback face for others (rap artist, Stephan) are GUESSED.
    pub fn followers110(&self) -> Vec<(u64, &'static str)> {
        if std::env::var("STILWATER_FOLLOW110").as_deref() == Ok("0") {
            return Vec::new();
        }
        self.actors.list.iter().filter(|a| a.follow && a.alive).map(|a| {
            let n = format!("{} {}", a.name, a.preset).to_ascii_lowercase();
            let face = [
                ("troy", "recruit_story_troy"), ("julius", "recruit_story_julius"), ("gat", "recruit_story_jgat"),
                ("johnny", "recruit_story_jgat"), ("benking", "recruit_story_bking"), ("ben_king", "recruit_story_bking"),
                ("dex", "recruit_story_dex"), ("aisha", "recruit_story_aisha"), ("tobias", "recruit_drug_tobias"),
                ("marvin", "recruit_drug_marvin"), ("laura", "recruit_homie_laura"), ("lin", "recruit_homie_lin"),
                ("wong", "recruit_homie_wong"), ("latino", "recruit_wb_m_hispanic"), ("hispanic", "recruit_wb_m_hispanic"),
                ("asian", "recruit_wb_m_asian"), ("white", "recruit_wb_m_white"),
            ].iter().find(|(k, _)| n.contains(k)).map(|x| x.1);
            // recruit167 (#305): retail portrait = follower_heads.xtbl[persona of the drawn model variant] (sub_822DE800), was
            // the name match above with a black male face for everyone else (vk01 hos). No row: the name match (story bodies
            // without a persona, GUESSED) else the retail default recruit_wb_f_asian.
            let face = match crate::recruit167::head_row(&a.preset, self.actors.gpu_char(&a.preset).and_then(|c| c.ch.variant.as_deref()), a.id) {
                Some(Some(h)) => h,
                Some(None) => face.unwrap_or(crate::recruit167::HEAD_DEFAULT),
                None => face.unwrap_or("recruit_wb_m_black"),
            };
            (a.id, face)
        }).collect()
    }

    /// comp110: the retail end screen is up (pad A = continue, not reload).
    pub fn end_screen_active(&self) -> bool {
        comp110::on() && self.end.as_ref().is_some_and(|e| e.outcome == Outcome::Success || comp110::fail113_on()) // fail113: failures too
    }

    /// comp110: (screen index, seconds on it) of the end sequence, for QA captures.
    /// Also returns the seconds after which that screen takes A / Enter.
    pub fn end_screen110(&self) -> Option<(usize, f32, f32)> {
        let respect = self.script.as_ref().map_or(0, |s| s.info.respect);
        self.end.as_ref().filter(|_| self.end_screen_active()).map(|e| {
            let wait = if e.outcome != Outcome::Success { 2.0 } else if e.screen110 == 0 { if respect != 0 { 4.5 } else { 2.8 } } else { 1.6 }; // fail113
            (e.screen110, e.screen_t110, wait)
        })
    }

    /// comp110: resolve the current end screen.
    fn view110(&self, e: &End) -> comp110::View {
        let continue_text = self.strings.resolve("HUD_CONTINUE_TEXT");
        let continue_text = if continue_text.contains("%s") { continue_text } else { "Press %s to continue.".to_owned() };
        if let Outcome::Failure(r) = &e.outcome {
            // fail113: retail 'SG Failure': name, MISSION FAILED, the reason as help text
            let title = self.strings.resolve("MISSION_FAILURE_SUB_TEXT");
            let title = if title == "MISSION_FAILURE_SUB_TEXT" { self.strings.resolve("MISSION_FAILED") } else { title };
            let help = if r.is_empty() || r == "MISSION_FAILED" { String::new() } else { self.strings.resolve(r) };
            let screen = comp110::Screen::Failed { gang: comp110::gang_of(&self.name), name: self.display_name.clone(), title, help };
            return comp110::View { screen, t: e.screen_t110, continue_text };
        }
        let screen = match e.screen110.checked_sub(1).and_then(|i| e.unlocks110.get(i)) {
            Some(u) => {
                let (dn, desc, img) = comp110::unlockable(u).unwrap_or(("", "", "lock-misc_mission"));
                comp110::Screen::Unlock {
                    title: self.strings.resolve("UNLOCKABLE_TITLE_CAPS"),
                    name: if dn.is_empty() { u.clone() } else { self.strings.resolve(dn) },
                    desc: if desc.is_empty() { String::new() } else { self.strings.resolve(desc) },
                    image: comp110::image_key(img),
                }
            }
            None => {
                let (cash, respect) = self.script.as_ref().map(|s| (s.info.cash, s.info.respect)).unwrap_or((0, 0));
                comp110::Screen::Complete {
                    gang: comp110::gang_of(&self.name),
                    name: self.display_name.clone(),
                    title: self.strings.resolve("MISSION_SUCCESS_SUB_TEXT"),
                    cash_label: self.strings.resolve("SUCCESS_CASH_TEXT"),
                    respect_label: self.strings.resolve("SUCCESS_RESPECT_TEXT"),
                    cash,
                    respect,
                }
            }
        };
        comp110::View { screen, t: e.screen_t110, continue_text }
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.script.as_ref().and_then(|s| s.outcome())
    }

    /// Start the mission now.
    pub fn start(&mut self) {
        if self.script.is_some() {
            return;
        }
        match self.load_script() {
            Ok(mut s) => {
                mover185::mission_start(); // mover185: gate open, train hidden, nothing left over from the last try
                s.start();
                // s14-missions (front15 adopt): retail tss01_start expects tss01_fighters to have been
                // loaded by the cutscene system; bootstrap the CTS group in the exe-owned path.
                if self.name.eq_ignore_ascii_case("tss01") {
                    s.bootstrap_group("tss01_fighters");
                }
                self.script = Some(s);
                self.ambient = (true, true); // scene22
                self.equipment_hits.clear();
                self.end = None;
                self.reward_text.clear();
            }
            Err(e) => log::error!("mission: start {}: {e:#}", self.name),
        }
    }

    pub fn skip_cutscene(&mut self) {
        if let Some(s) = &mut self.script {
            s.skip_cutscene();
        }
    }

    /// cutscene9: name of the cutscene the script is waiting on (cutscene_play_do).
    pub fn cutscene_request(&self) -> Option<String> {
        self.script.as_ref().and_then(|s| s.view().cutscene.map(|c| c.name))
    }

    /// cutscene9: the real cutscene is playing; the placeholder waits.
    pub fn hold_cutscene(&mut self) {
        if let Some(s) = &mut self.script {
            s.hold_cutscene();
        }
    }

    /// Move the player (walk mode, on the ground under `pos` once collision is there).
    pub fn teleport(player: &mut Player, camera: &mut FlyCamera, pos: Vec3, yaw: f32) {
        camera.pos = pos + Vec3::Y * 1.0;
        camera.yaw_deg = (-yaw).to_degrees();
        if player.active {
            player.toggle(camera);
        }
        player.toggle(camera);
        log::info!("mission: player teleported to {pos:?}");
    }

    fn pressed(&self, keys: &HashSet<KeyCode>, k: KeyCode) -> bool {
        keys.contains(&k) && !self.prev_keys.contains(&k)
    }

    /// One frame. Call after `Player::frame` (and drive), before `World::update`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        dt: f32,
        keys: &HashSet<KeyCode>,
        player: &mut Player,
        camera: &mut FlyCamera,
        combat: &mut Combat,
        renderer: Option<&mut Renderer>,
    ) {
        self.time += dt;
        crate::beat140::strip_frame(self.script.as_ref().is_some_and(|s| s.strip140()), &mut combat.ctl.inventory); // play140 #199 STRIP140
        if self.source.is_none() {
            return;
        }
        let ppos = player.position();
        MARKER33_EYE.with(|e| e.set(Some(camera.pos))); // marker33: fade by the camera, not the player
        // Results of last frame's shooting (combat runs after us).
        let fired = !combat.shots.is_empty();
        for (id, killed) in std::mem::take(&mut combat.extra_hits) {
            if fight133_on() && self.name == "tss01" { self.fight133(id); } // fight133 (#173)
            // mission37: retail turn_invulnerable -> the hit lands (flinch) but never kills.
            // mission50: retail invulnerable = except to the player (vk08.lua:276) -> the player's hits kill (lc05).
            let killed = killed && (script::on50() || !self.actors.list.iter().find(|a| a.id == id).is_some_and(|a| self.script().is_some_and(|s| s.invuln37(&a.name))));
            if killed && self.actors.knock188(id, ppos) { continue; } // homie188: a party member goes down first
            self.actors.on_hit(id, killed, ppos);
        }
        let shots = std::mem::take(&mut combat.shots);
        let e_pressed = self.pressed(keys, KeyCode::KeyE);
        if e_pressed && player.active && !player.in_vehicle() { self.actors.revive188(ppos, combat); } // homie188
        let skip = self.pressed(keys, KeyCode::Space) || self.pressed(keys, KeyCode::Enter);
        let warp = self.pressed(keys, KeyCode::F9);
        self.prev_keys = keys.iter().copied().filter(|k| matches!(k, KeyCode::KeyE | KeyCode::Space | KeyCode::Enter | KeyCode::F9)).collect();

        // Not running: the start marker.
        if self.script.is_none() {
            let near = self.marker.is_some_and(|(p, _)| (ppos - p).length() < START_RADIUS);
            if self.autostart || (!self.completed && player.on_ground() && near && !crate::respect176::blocked(&self.name) /* act176: default off */) {
                self.autostart = false;
                self.start();
            }
            if warp && !self.completed && let Some((p, y)) = self.marker {
                Self::teleport(player, camera, p + Vec3::new(3.0, 0.0, 0.0), y);
            }
        }
        let mut cards = Vec::new();
        if let Some(script) = &mut self.script {
            if skip {
                script.skip_cutscene();
            }
            let dead = combat.ctl.health.health.is_dead();
            script.set_player(ppos, dead);
            // play17 (s17-tss01a_flow): tss01a asks is_player_in_vehicle / inv_have_item.
            script.set_player_in_vehicle(player.in_vehicle());
            if let Some((w, ..)) = combat.hud().weapon {
                script.set_inventory_item(&w, true);
            }
            // mission21: every carried weapon (a gun bought at Friendly Fire sits in its slot unequipped),
            // the store menu, and the live notoriety levels (tss01a waits for vice_kings to decay to 0).
            for (_, w, ..) in combat.ctl.inventory.listing() {
                script.set_inventory_item(&w, true);
            }
            script.set_store_open(self.store_open);
            for f in sr_gameplay::Faction::ALL {
                let lvl = combat.ctl.notoriety.get_level(f);
                script.set_notoriety(f.script_name(), lvl);
                script.set_notoriety(f.table_name(), lvl);
            }
            if combat.ctl.notoriety.get_level(sr_gameplay::Faction::ViceKings) > 0 {
                script.set_notoriety("vice lords", combat.ctl.notoriety.get_level(sr_gameplay::Faction::ViceKings));
            }
            // play16: retail on_damage(cb, #PLAYER#, 0.25): the beating ends there (tss01_lose ->
            // scene02 -> success), so the attackers stand down and the player cannot die of it.
            if script.report_player_health(combat.ctl.health.health.fraction()) {
                self.actors.calm_all();
                self.player_spared = true;
            }
            if self.player_spared && combat.ctl.health.health.fraction() < 0.05 {
                combat.ctl.health.health.heal(1000.0 * 0.05);
            }
            {
                let v = script.view();
                self.actors.hold = v.cutscene.is_some() || v.fade > 0.5 || (comp110::freeze115_on() && self.end.is_some()); // play16; cine115 #15: no attacks under the end splash
            }
            for n in script.take_revive53() { // mission53: npc_revive
                for a in self.actors.list.iter_mut().filter(|a| a.name.eq_ignore_ascii_case(&n)) { a.alive = true; a.dead_t = 0.0; }
            }
            for a in &self.actors.list {
                let pos = if script::on77() && a.follow && a.in_car && player.active && player.in_vehicle() { ppos } else { a.pos }; // sr1mis77
                script.report_actor(&a.name, pos, a.alive);
            }
            // Equipment: shots and E.
            let live: Vec<(String, Vec3)> = script
                .live_movers()
                .into_iter()
                .filter_map(|m| self.defs.nav(&equipment_nav(&m)).map(|n| (m, n.pos)))
                .collect();
            for (m, c) in &live {
                let hits = shots
                    .iter()
                    .filter(|(o, d, dist)| {
                        let t = (*c - *o).dot(*d);
                        t > 0.0 && t < *dist + EQUIPMENT_RADIUS && (*o + *d * t - *c).length() < EQUIPMENT_RADIUS
                    })
                    .count() as u32;
                let n = self.equipment_hits.entry(m.clone()).or_default();
                *n += hits;
                let planted = e_pressed && (ppos - *c).length() < PLANT_RADIUS + 1.0;
                if *n >= EQUIPMENT_HITS || planted {
                    log::info!("mission: equipment {m} destroyed ({} hits{})", n, if planted { ", E" } else { "" });
                    script.mover_destroyed(m);
                    for k in 0..6 {
                        let off = Vec3::new((k as f32 * 1.7).sin(), 0.3 * k as f32, (k as f32 * 2.3).cos()) * 0.5;
                        combat.fx.muzzle_flash(*c + off, Vec3::Y);
                        combat.fx.impact(*c + off, Vec3::Y, Vec3::NEG_Y);
                    }
                }
            }
            if e_pressed && !live.iter().any(|(_, c)| (ppos - *c).length() < PLANT_RADIUS + 1.0) {
                let near = live.iter().map(|(m, c)| (m.as_str(), (ppos - *c).length())).min_by(|a, b| a.1.total_cmp(&b.1));
                log::info!("mission: E at {ppos:?}: no equipment in reach (nearest {near:?})");
            }
            script.tick(dt);
            if crate::mvoice119::on() { for (cue, who, ty) in script.take_voice_lines() {
                let (h188, ty) = crate::mvoice119::split188(&ty); // talk188: the script's handle
                if !crate::voice167::on() { crate::mvoice119::play188(&cue, &who, h188); continue; }
                // voice167 #304: tagged requests (cellphone ring / conversation, persona lines of a script character)
                if ty == "persona167" {
                    match self.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(&who)) {
                        Some(a) => { let g = (1.0 - ((a.pos - ppos).length() - 3.0).max(0.0) / 37.0).clamp(0.0, 1.0); crate::mvoice119::play_persona188("", &a.preset, a.id, &cue, g, h188); }
                        None => { log::info!("voice167: persona line '{cue}' for {who}: no such mission character (player is silent in SR1)"); crate::mvoice119::none188(h188); }
                    }
                } else { crate::mvoice119::play_tagged167(&cue, &who, &crate::mvoice119::tag188((h188 > 0).then_some(h188), ty)); }
            } crate::mvoice119::frame(); } // play119 #65: mission dialogue
            if crate::persona128::on() && ((player.active && player.in_vehicle()) || crate::persona128::qa()) { /* play128 #60: party members riding with the player (in_car, or beside it while CAR128 seats them) */
                let riders: Vec<String> = self.actors.list.iter().filter(|a| a.alive && a.follow && (a.in_car || (a.pos - ppos).length() < 6.0 || crate::persona128::qa())).map(|a| a.name.clone()).collect();
                crate::persona128::frame(dt, &riders);
            }
            for cmd in script.take_commands() {
                if let Command::Spawning { peds, cars } = &cmd {
                    // scene22
                    if let Some(p) = peds { self.ambient.0 = *p; }
                    if let Some(c) = cars { self.ambient.1 = *c; }
                    log::info!("scene22: mission {} ambient spawning peds {} cars {}", self.name, self.ambient.0, self.ambient.1);
                    continue;
                }
                match &cmd { // mission33: groups own their .cts vehicles
                    Command::SpawnGroup(g) => { self.veh33.groups.insert(g.to_ascii_lowercase()); }
                    Command::DestroyGroup(g) => { self.veh33.groups.remove(&g.to_ascii_lowercase()); }
                    // mission34: a script teleport of the player out of a car (GUESSED retail: teleport_do moves the human).
                    Command::TeleportPlayer { pos, yaw } if script::on34() => { self.veh33.exit34 = Some(Some((*pos, *yaw))); }
                    Command::PlayerExitVehicle34 => { if self.veh33.exit34.is_none() { self.veh33.exit34 = Some(None); } continue; }
                    _ => {}
                }
                apply(cmd, &self.defs, &mut self.actors, player, camera, combat, &mut self.reward_text);
            }
            // Equipment glow + kill markers + waypoint beam.
            let view = script.view();
            let pulse = 0.75 + 0.25 * (self.time * 4.0).sin();
            for (_, c) in &live {
                if marker27_on() { break; } // markers27: retail marks equipment with the icon_red arrow (script effect), no glow
                cards.push(flare(*c, 0.6 * pulse, [3.0, 0.5, 0.3, 0.9]));
            }
            // front24: retail-style light cylinder markers (STILWATER_MARKER24=0 = old beams).
            if marker27_on() {
                // markers27: retail in-mission markers by effect name (effects.xtbl + the .effect_xbox2 files).
                mission_markers27(&mut cards, &view, ppos, self.time);
            } else if marker24_on() {
                for (_, p) in &view.ingame {
                    world_marker(&mut cards, *p, ppos, self.time, MARKER_LOCATION);
                }
                if let Some((_, p)) = view.waypoint
                    && !view.ingame.iter().any(|(_, q)| (*q - p).length() < 2.0)
                {
                    world_marker(&mut cards, p, ppos, self.time, MARKER_LOCATION);
                }
            } else {
                for (_, p) in &view.ingame {
                    cards.push(beam(*p, 6.0, 0.25, [2.5, 0.25, 0.2, 0.8]));
                }
                if let Some((_, p)) = view.waypoint
                    && (p - ppos).length() > 15.0
                {
                    cards.push(beam(p, 40.0, 0.6, [1.4, 0.6, 2.4, 0.7]));
                }
            }
            if warp {
                let target = view.ingame.first().map(|x| x.1).or(view.waypoint.map(|x| x.1));
                if let Some(p) = target {
                    Self::teleport(player, camera, p + Vec3::new(0.0, 0.5, -4.0), 0.0);
                }
            }
            // End of mission.
            if let Some(o) = script.outcome() {
                let end = self.end.get_or_insert_with(|| {
                    log::info!("mission: {} ended: {o:?}", self.name);
                    End { outcome: o.clone(), t: 0.0, screen110: 0, screen_t110: 0.0, unlocks110: Vec::new() }
                });
                end.t += dt;
                // comp110: retail success sequence = MISSION COMPLETED, then one UNLOCKED screen per
                // unlockable_unlock, each waiting for A / Enter once its continue prompt is up.
                let finished = if comp110::on() && (end.outcome == Outcome::Success || comp110::fail113_on()) {
                    let prev115 = if end.screen_t110 == 0.0 { -1.0 } else { end.screen_t110 }; // cine115 #15: screen audio events
                    end.screen_t110 += dt;
                    if end.outcome == Outcome::Success {
                        end.unlocks110.extend(script.take_unlocks110());
                    }
                    if comp110::freeze115_on() { let v = if end.outcome != Outcome::Success { comp110::Screen::Failed { gang: "", name: String::new(), title: String::new(), help: String::new() } } else if end.screen110 == 0 { comp110::Screen::Complete { gang: "", name: String::new(), title: String::new(), cash_label: String::new(), respect_label: String::new(), cash: 0, respect: script.info.respect } } else { comp110::Screen::Unlock { title: String::new(), name: String::new(), desc: String::new(), image: String::new() } }; comp110::audio115(&v, prev115, end.screen_t110); } // cine115
                    let wait = if end.outcome != Outcome::Success {
                        2.0 // fail113
                    } else if end.screen110 == 0 {
                        comp110::continue_at(&comp110::Screen::Complete { gang: "", name: String::new(), title: String::new(), cash_label: String::new(), respect_label: String::new(), cash: 0, respect: script.info.respect })
                    } else {
                        1.6
                    };
                    let bot = (std::env::var("STILWATER_MISSION_BOT").is_ok_and(|v| v != "0") || crate::qa_live::punch136()) && end.screen_t110 > wait + 1.0; // BOT33 runs press on // world136: + QA ROUTE=punch136
                    if (skip || bot) && end.screen_t110 >= wait {
                        end.screen110 += 1;
                        end.screen_t110 = 0.0;
                        comp110::audio115_continue(); // cine115 #15
                        log::info!("comp110: continue -> screen {} of {}", end.screen110, 1 + end.unlocks110.len());
                    }
                    end.screen110 > end.unlocks110.len()
                } else {
                    end.t > END_SECONDS
                };
                if finished {
                    let outcome = end.outcome.clone();
                    if outcome == Outcome::Success {
                        self.next = script.next_mission(); // play16
                        if self.next.is_none() {
                            // front22: respect waived for story testing (user 2026-11-21): arm the next story mission.
                            self.next = waived_next(&self.name);
                            self.next_waived = self.next.is_some();
                        }
                    }
                    self.end = None;
                    self.script = None;
                    self.ambient = (true, true); // scene22: mission over -> ambient back on
                    match outcome {
                        Outcome::Success => {
                            self.completed = true;
                            self.player_spared = false;
                            combat.ctl.health.health.revive_full(); // play16: retail set_current_hit_points(max)
                            self.actors.release_group_all();
                        }
                        Outcome::Failure(r) => {
                            self.actors.clear();
                            combat.ctl.health.health.revive_full();
                            if let Some((p, y)) = self.marker.filter(|_| r != crate::death33::DIED_KEY) { // death33: died -> the hospital respawn stays
                                Self::teleport(player, camera, p + Vec3::new(4.0, 0.0, 0.0), y);
                            }
                        }
                    }
                }
            }
        } else if !self.completed
            && let Some((p, _)) = self.marker
        {
            if marker24_on() {
                world_marker(&mut cards, p, ppos, self.time, MARKER_MISSION_START); // front24
                if std::env::var("STILWATER_MARKER27_DEMO").as_deref() == Ok("1") {
                    // markers27 debug: retail in-mission markers beside the start marker for a side-by-side look.
                    world_marker_scaled(&mut cards, p + Vec3::new(5.0, 0.0, 0.0), ppos, self.time, MARKER_LOCATION27, 1.25);
                    icon_arrow27(&mut cards, p + Vec3::new(-4.0, 2.05, 0.0), ppos, self.time, [0.741, 0.31, 0.31], false);
                    icon_arrow27(&mut cards, p + Vec3::new(-6.0, 2.05, 0.0), ppos, self.time, [0.651, 0.816, 0.635], false);
                }
            } else {
                let pulse = 0.8 + 0.2 * (self.time * 3.0).sin();
                cards.push(beam(p, 3.0, 0.9 * pulse, [2.4, 1.1, 0.2, 0.55]));
                cards.push(flare(p + Vec3::Y * 0.2, 1.2 * pulse, [2.0, 0.9, 0.2, 0.6]));
            }
        }
        // mission40: seated mission NPCs follow their vehicle (actors.rs seat40).
        if script::on40() {
            let seated = self.script().map(|s| s.seated40()).unwrap_or_default();
            for a in self.actors.list.iter_mut() {
                a.seat40 = seated.iter().find(|(n, _)| a.name.eq_ignore_ascii_case(n)).map(|x| x.1);
            }
        }
        if actors::ally125_on() { // loot125 #129: turn_invulnerable NPCs take no damage from NPC bullets
            let inv: std::collections::HashSet<u64> = self.actors.list.iter().filter(|a| self.script().is_some_and(|s| s.invuln37(&a.name))).map(|a| a.id).collect();
            crate::combat::NPC_INVULN125.with(|s| *s.borrow_mut() = inv);
            self.actors.invuln125 = self.actors.list.iter().filter(|a| self.script().is_some_and(|s| s.hidden125(&a.name))).map(|a| a.id).collect(); // (field reused: hidden ids)
        }
        self.actors.update(dt, player, fired, combat, renderer);
        // alley163b: keep the other systems' targets (clerks (1<<48)+(1<<36).., bowling alley crowd (1<<48)+(1<<37)..,
        // police (1<<48)+(1<<40)..): the plain assignment wiped them every frame -> fists and guns passed through clerks + crowd
        combat.extra_targets.retain(|t| t.id >= crate::clerks::ID_BASE);
        combat.extra_targets.extend(self.actors.targets());
        combat.extra_cards = cards;
    }

    /// Mission NPCs; `gun` = the pistol model they hold (`Combat::weapon_model`).
    pub fn instances<'a>(&'a self, gun: Option<&'a sr_render::GpuModel>) -> Vec<sr_render::EntityInstance<'a>> {
        self.actors.instances(gun)
    }
    /// mis178 NPCGUN178: + each gunman's own weapon model.
    pub(crate) fn instances178<'a>(&'a self, gun: Option<&'a sr_render::GpuModel>, models: &'a HashMap<String, (sr_render::GpuModel, Vec3)>) -> Vec<sr_render::EntityInstance<'a>> {
        self.actors.instances178(gun, models)
    }

    /// front25: like `string` but with the retail markup kept.
    pub fn string_rich(&self, tag: &str) -> Option<String> {
        let s = self.strings.format_rich(tag, &[]);
        (s != tag).then_some(s)
    }

    /// act176: `string` with its %s / %d filled in.
    pub fn string_args176(&self, tag: &str, args: &[String]) -> String { self.strings.format(tag, args) }

    /// front14: a retail US_Strings.txt text (script tag or MSN_<tag>), None when missing.
    pub fn string(&self, tag: &str) -> Option<String> {
        let s = self.strings.format(tag, &[]);
        (s != tag).then_some(s)
    }

    /// Overlay contents for this frame.
    pub fn hud(&self, player_pos: Vec3) -> hud::MissionHud {
        let mut h = hud::MissionHud::default();
        let Some(script) = &self.script else {
            if !self.completed && let Some((p, _)) = self.marker {
                h.start_icons.push(p);
                // front25: retail shows no prompt at a mission start marker (user s25 item 7).
                if std::env::var("STILWATER_OBJ_OLD").as_deref() == Ok("1") && (p - player_pos).length() < 25.0 {
                    h.prompt = Some(format!("{}: walk into the marker to start", self.display_name));
                }
            }
            return h;
        };
        let v = script.view();
        if script::on34() { h.timer34 = script.timer34().map(|ms| (ms / 1000.0) as f32); } // mission34
        if script::on35() { h.bars35 = script.bars35().into_iter().map(|(ty, l, f)| (self.string(&l).unwrap_or(ty), f)).collect(); } // mission35
        if script::dmg118_on() { h.dmg118 = script.dmg118().map(|(l, f)| (if l.is_empty() { String::new() } else { self.string(&l).unwrap_or(l) }, f)); } // dmg118
        h.tail154 = script.tail_rings154(); // vk154 (#284)
        h.objective = v.objective.as_ref().map(|(k, a)| self.strings.format(k, a));
        h.help = v.help.as_ref().map(|(k, a)| self.strings.format(k, a));
        h.objective_rich = v.objective.as_ref().map(|(k, a)| self.strings.format_rich(k, a)); // front25
        h.help_rich = v.help.as_ref().map(|(k, a)| self.strings.format_rich(k, a)); // front25
        if hud::hud33_on() {
            // hud33 (user s33 item 8): retail help lines are timed (7 s, then fade); a help line
            // mirrored into the objective slot (front23) must not stay on screen forever.
            if v.objective_from_help {
                h.objective = None;
                h.objective_rich = None;
            }
            if v.help.is_some() {
                h.help_alpha = Some(hud::help_alpha33(v.help_left));
            }
        }
        h.waypoint = v.waypoint.as_ref().map(|w| w.1);
        h.waypoint_dist = h.waypoint.map(|p| (p - player_pos).length());
        h.kill_icons = v.minimap.iter().map(|m| m.1).chain(v.veh_markers.iter().map(|m| m.1)).collect(); // mission33: + marked mission cars (icon GUESSED)
        if script::mapicon130_on() {
            // play130 #168 MAPICON130: retail minimap_icon_add_trigger/_navpoint(name, bitmap) - map_act_location (tss02 docks /
            // church drop-off, VERIFIED tss02.lua:238/664) is the location blip, not the red kill square. Kill / unknown = old.
            let (mut kill, mut other) = (Vec::new(), Vec::new());
            for (i, m) in v.minimap.iter().enumerate() {
                let icon = v.minimap_icon130.get(i).cloned().unwrap_or_default();
                if icon.is_empty() || icon.contains("kill") || sr_ui::map_icon(&icon).is_none() { kill.push(m.1); } else { other.push((m.1, icon)); }
            }
            kill.extend(v.veh_markers.iter().map(|m| m.1));
            h.kill_icons = kill;
            h.map_icons130 = other;
        }
        // mission126 #146 M3FIX126: retail minimap_icon_add_npc(npc, MINIMAP_ICON_KILL) (tss02 lieutenants) on the radar, clamped to the ring
        h.kill_icons.extend(v.npc_icons126.iter().filter(|x| x.1.contains("kill")).map(|x| x.0));
        h.fade = v.fade;
        if let Some(c) = &v.cutscene {
            let title = self.strings.resolve(&c.name);
            let story = self.strings.format(&format!("MSN_{}_STORY", self.name), &[]);
            h.cutscene = Some((title, story, c.t / c.duration.max(0.01)));
        }
        // Equipment prompt.
        for m in script.live_movers() {
            if let Some(n) = self.defs.nav(&equipment_nav(&m))
                && (n.pos - player_pos).length() < PLANT_RADIUS + 1.0
                && v.ingame.iter().any(|x| x.0.eq_ignore_ascii_case(&n.name))
            {
                h.prompt = Some(if crate::input_device::glyph122_on() { "Shoot the equipment or press {Interact} to wreck it".to_owned() } else { crate::input_device::plain("Shoot the equipment or press {Interact} to wreck it") }); // pad27: E / Y by device; cine122 #93 glyph
            }
        }
        if let Some(e) = &self.end {
            let a = (e.t * 3.0).min(1.0) * ((END_SECONDS - e.t) * 2.0).clamp(0.0, 1.0);
            let (title, sub, lines) = match &e.outcome {
                Outcome::Success => (
                    self.strings.resolve("MISSION_COMPLETE"),
                    format!("{} - {}", self.display_name, self.strings.resolve("MISSION_SUCCESS_SUB_TEXT")),
                    self.reward_text.clone(),
                ),
                Outcome::Failure(r) if r == crate::death33::DIED_KEY => (self.strings.resolve("MISSION_FAILED"), self.strings.resolve(r), vec![]), // death33: "You died."
                Outcome::Failure(_) => (self.strings.resolve("MISSION_FAILED"), self.display_name.clone(), vec![]),
            };
            h.end = Some((title, sub, lines, a));
            h.help = None;
            if comp110::on() && (e.outcome == Outcome::Success || comp110::fail113_on()) {
                h.comp110 = Some(self.view110(e));
                h.prompt = None;
                h.objective = None;
                h.objective_rich = None;
                h.help_rich = None;
            }
        }
        h
    }

    /// One-line state for logs / the screenshot flag.
    pub fn status(&self) -> String {
        match &self.script {
            None => format!("{}: {}", self.name, if self.completed { "completed" } else { "idle (marker)" }),
            Some(s) => {
                let v = s.view();
                let obj = v.objective.as_ref().map(|(k, a)| self.strings.format(k, a)).unwrap_or_default();
                let alive = self.actors.list.iter().filter(|a| a.alive).count();
                format!(
                    "{}: objective '{obj}', waypoint {:?}, markers {}, npcs {alive}/{}, cutscene {}, outcome {:?}, npc shots {} hits {}",
                    self.name,
                    v.waypoint.map(|w| w.0),
                    v.ingame.len(),
                    self.actors.list.len(),
                    v.cutscene.is_some(),
                    v.outcome,
                    self.actors.shots,
                    self.actors.hits
                )
            }
        }
    }

    /// fight133 (#173): the player hit mission NPC `id` during tss01 (initiation fight in the churchyard).
    /// Retail tss01.lua VERIFIED: on_take_damage("tss01_stop_exploit", tss01_troy/dex/gat/julius) -> all four set_team
    /// "Vice Lords" + attack("#PLAYER#"); the beating ends at 25 % health (on_damage -> tss01_lose -> scene02 ->
    /// mission_end_success, never a failure). So the hit on Julius/Troy is reported to the script (the exe only reported
    /// mission-vehicle hits). The spectators / waiting thugs (team "Civilian", no callback) get no script rule: GUESSED
    /// from the USER (retail they join in) - the one who was hit turns on the player (was kept on the player's side by
    /// ALLY125 'TS_ = Saint', which must not apply inside tss01 - #57/#107 stay for the open world).
    fn fight133(&mut self, id: u64) {
        let Some(a) = self.actors.list.iter().find(|a| a.id == id && a.alive && !a.follow) else { return };
        let name = a.name.clone();
        let fired = self.fight133_cb.contains(&name.to_ascii_lowercase());
        if !fired && let Some(s) = self.script.as_mut() && s.report_take_damage35(&name, "#PLAYER#") {
            self.fight133_cb.insert(name.to_ascii_lowercase());
            log::info!("fight133: {name} hit by the player -> on_take_damage (retail tss01_stop_exploit)");
            return;
        }
        if fired { return; }
        let Some(a) = self.actors.find_mut(&name) else { return };
        if a.ally124 || !a.aware {
            a.ally124 = false;
            a.aware = true;
            self.actors.saints125.remove(&id);
            log::info!("fight133: {name} hit by the player in the initiation -> fights back");
        }
    }

    pub fn script(&self) -> Option<&MissionScript> {
        self.script.as_ref()
    }

    /// act145 (#254): run a function of the activity script / fail it (only used while the generated mission `act145` runs).
    pub(crate) fn act145_call(&mut self, f: &str) { if let Some(s) = &mut self.script { s.call145(f); } }
    pub(crate) fn act145_fail(&mut self, reason: &str) { if let Some(s) = &mut self.script { s.fail(reason); } }

    /// front15: mission id (lower case).
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn marker(&self) -> Option<(Vec3, f32)> {
        self.marker
    }

    pub fn defs(&self) -> &MissionDefs {
        &self.defs
    }
}

/// fix168b VARIANT168 (default ON, STILWATER_VARIANT168=0 = c167_1): a mission human whose cts entry names no `+Variant` and
/// whose character type lists several VariantAssociations (character.xtbl: PD_W_F_HO-01 = White / Black / Asian / Hispanic
/// Ho -> personas WF/BF/AF/HF_HO1) spawned as variant 0 every time (vk01: both warehouse hos 'White Ho' = WF_HO1, whose
/// recruit reply does not exist, while vk01.lua overrides the AF/BF/HF hos' recruit + dismiss lines and its locked-door
/// line is a BFHO1 line - so retail spawns mixed variants). Now each such actor gets one of the type's variants (seeded by
/// mission/actor, the next unused one within the group) plus a seeded look: preset `type#Variant@seed`, so the drawn
/// model, bark128/voice persona and recruit portrait all agree. Retail pick rule (random?) GUESSED; types with one
/// association, named variants and seeded generic types are unchanged.
fn variant168(group: &str, actor: &str, char_type: &str, variant: Option<&str>, preset: String, used: &mut Vec<String>) -> String {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_VARIANT168").map_or(true, |v| v.trim() != "0")) { return preset; }
    let has_var = variant.is_some_and(|v| { let v = v.trim().trim_matches('"').trim(); !v.is_empty() && !v.eq_ignore_ascii_case("undefined") });
    if has_var || preset.contains('#') || preset.contains('@') || char_type.contains('#') { return preset; }
    let Some(vars) = crate::recruit167::variants168(char_type) else { return preset };
    if vars.len() < 2 { return preset; }
    let seed = sr_hash::volition_crc(format!("{}/{}", group.to_ascii_lowercase(), actor.to_ascii_lowercase()).as_bytes()) | 1;
    let mut i = (seed as usize >> 3) % vars.len();
    for _ in 0..vars.len() { if !used.contains(&vars[i]) { break; } i = (i + 1) % vars.len(); }
    used.push(vars[i].clone());
    let p = format!("{char_type}#{}@{seed}", vars[i]);
    log::info!("variant168: {actor} ({char_type}, no +Variant, {} variants) -> {p}", vars.len());
    p
}

fn apply(
    cmd: Command,
    defs: &MissionDefs,
    actors: &mut Actors,
    player: &mut Player,
    camera: &mut FlyCamera,
    combat: &mut Combat,
    reward: &mut Vec<String>,
) {
    let now = combat.ctl.now;
    match cmd {
        Command::SpawnGroup(g) => {
            let mut used168: Vec<String> = Vec::new(); // fix168b VARIANT168: variants already given in this group
            for h in defs.group_members(&g) {
                let nav = defs.nav(&h.start_nav);
                let pos = nav.map(|n| n.pos).unwrap_or_default();
                let yaw = nav.map(|n| n.engine_yaw()).unwrap_or(0.0);
                let preset139 = crate::tss139::preset139(&g, &h.name, &h.char_type, h.variant.as_deref()); // tss139 SEED139 (#195): generic types get a per-actor look
                let preset139 = variant168(&g, &h.name, &h.char_type, h.variant.as_deref(), preset139, &mut used168); // fix168b VARIANT168
                actors.spawn(&h.name, &preset139, &g, pos, yaw, h.leash, h.attack_on_sight);
                if h.team.as_deref().is_some_and(|t| t.trim().trim_matches('"').eq_ignore_ascii_case("playas")) && let Some(x) = actors.find_mut(&h.name) { x.ally124 = true; } // gang124 ALLY124: team Playas = the player's side
                // loot125: retail +Item (#133 body drop); TS_ (Saints) char type without AttackPlayerOnSight and without another
                // team = the player's side (#129: tss02_ts1/ts2 VERIFIED tss02.cts: TS_X_M_Thug2-01, no team, in tss02_badguys)
                let id125 = actors.find_mut(&h.name).map(|x| x.id);
                if let (Some(id), Some(it)) = (id125, h.item.as_deref()) { actors.items125.insert(id, it.trim().trim_matches('"').trim().to_ascii_lowercase()); }
                let team125 = h.team.as_deref().map(|t| t.trim().trim_matches('"').to_ascii_lowercase());
                // vk154 CIV154 (#285): a civilian without a cts +Item is unarmed and never turns on the player
                if actors::civ154_on() && let Some(id) = id125 && actors::civilian154(team125.as_deref(), &h.char_type, h.item.is_some(), h.attack_on_sight) {
                    actors.civ154.insert(id);
                    log::info!("civ154: {} ({}) is a civilian -> unarmed, not hostile", h.name, h.char_type);
                }
                if actors::ally125_on() && h.char_type.to_ascii_lowercase().starts_with("ts_") && !h.attack_on_sight && team125.as_deref().is_none_or(|t| t == "playas" || t.contains("saint"))
                    && let Some(x) = actors.find_mut(&h.name) {
                    x.ally124 = true;
                    let id = x.id;
                    actors.saints125.insert(id);
                    log::info!("ally125: {} ({}) is a Saint -> on the player's side", h.name, h.char_type);
                }
            }
            log::info!("mission: group {g} spawned ({} npcs)", defs.group_members(&g).len());
        }
        Command::DestroyGroup(g) => actors.remove_group(&g),
        Command::ReleaseGroup(g) => actors.release_group(&g),
        Command::TeleportPlayer { pos, yaw } => Mission::teleport(player, camera, pos, yaw),
        Command::TeleportActor { actor, pos, yaw } => {
            if let Some(a) = actors.find_mut(&actor) {
                log::info!("follow126: teleport {actor} to ({:.2},{:.2},{:.2})", pos.x, pos.y, pos.z); // follow126
                a.pos = pos;
                a.yaw = yaw;
            }
        }
        Command::MoveTo { actor, target, speed, .. } => actors.move_to(&actor, target, speed),
        // mission48: attack(npc, other_npc) is an NPC-vs-NPC order (vk08 ambush cops attack the Kings, vk08.lua:503-507):
        // it made the 8 cops shoot the player's car (destroyed + died, job audio12_5453). A non-party NPC target no longer
        // turns the attacker on the player (NPC-vs-NPC fights not modelled). STILWATER_MISSION48=0 = old.
        Command::Attack { actor, target } => {
            actors.arm154(&actor, "script attack order"); // vk154 CIV154
            let npc_target = actors.list.iter().any(|t| t.name.eq_ignore_ascii_case(&target) && !t.follow);
            if script::on48() && npc_target { log::info!("mission48: {actor} attacks NPC {target} (not the player)"); } else { actors.attack(&actor); }
            // loot125 #129 ALLY125: the NPC-vs-NPC order is fought (tss02_ts1/ts2 vs tss02_wr1 at the docks); an explicit attack on the
            // player takes a Saint off the player's side (tss01 initiation beating: attack("tss01_thug2", "#PLAYER#")).
            if actors::ally125_on() {
                let aid = actors.find_mut(&actor).map(|x| x.id);
                let tid = actors.list.iter().find(|t| t.name.eq_ignore_ascii_case(&target) && !t.follow).map(|t| t.id);
                if let Some(aid) = aid {
                    if npc_target && let Some(tid) = tid { actors.npcfight125.insert(aid, tid); }
                    if !npc_target && actors.saints125.remove(&aid) && let Some(x) = actors.find_mut(&actor) { x.ally124 = false; x.aware = true; log::info!("ally125: {actor} ordered to attack the player -> hostile"); }
                }
            }
        }
        Command::NotorietyMin { team, level } => {
            if let Some(f) = faction(&team) {
                let p = level_points(&combat.ctl.notoriety, level);
                // mission21: a one-shot raise, not a floor: tss01a sets min 2 after the last VK dies and then
                // waits for notoriety_get("vice_kings") == 0 (the player loses the gang), so the retail
                // level must be able to decay below it.
                if combat.ctl.notoriety.get_points(f) < p {
                    combat.ctl.notoriety.set_points(f, p, now);
                }
                log::info!("mission: notoriety {team} raised to level {level} ({p} pts)");
            }
        }
        Command::NotorietyMax { team, level } => {
            if let Some(f) = faction(&team) {
                let p = level_points(&combat.ctl.notoriety, level + 1) - 0.01;
                combat.ctl.notoriety.set_max(f, Some(p.max(0.0)), now);
            }
        }
        // heli51: retail notoriety_set(team, decimal): sets the level (lc08 ramp); fraction = share of the next level.
        Command::NotorietySet51 { team, value } => {
            if let Some(f) = faction(&team) {
                let lv = value.floor() as u8;
                let p0 = level_points(&combat.ctl.notoriety, lv);
                let p1 = if lv >= 5 { p0 } else { level_points(&combat.ctl.notoriety, lv + 1) };
                let p = p0 + (p1 - p0) * value.fract();
                let old = combat.ctl.notoriety.get_level(f);
                combat.ctl.notoriety.set_points(f, p, now);
                let new = combat.ctl.notoriety.get_level(f);
                if new != old { log::info!("heli51: notoriety_set {team} {value:.2} -> level {old} -> {new} ({p:.0} pts)"); }
            }
        }
        Command::NotorietyReset { team } => {
            if let Some(f) = faction(&team) {
                combat.ctl.notoriety.set_min(f, 0.0, now);
                combat.ctl.notoriety.set_max(f, None, now);
                combat.ctl.notoriety.reset(f, now);
            }
        }
        Command::PartyAdd(n) => actors.set_follow(&n, true), // mission21
        Command::Invuln37(n, on) => log::info!("mission37: {n} invulnerable {on}"), // mission37 (checked in the hit loop)
        Command::Arm154(n) => actors.arm154(&n, "script weapon"), // vk154 CIV154
        Command::Friendly36(n) => { if let Some(x) = actors.find_mut(&n) { x.friendly36 = true; x.aware = false; log::info!("mission36: {n} is an ally (never hostile)"); } }
        Command::PartyDismiss(n) => actors.set_follow(&n, false),
        Command::Spawning { .. } => {} // scene22: handled in Mission::update
        Command::PlayerExitVehicle34 => {} // mission34: handled in Mission::update + app.rs
        Command::Nat178(c) => nat178_apply(c, actors, player, combat), // mis178
        Command::Reward { cash, respect } => {
            combat.ctl.wallet.add(cash);
            log::info!("mission: reward ${cash}, respect {respect}");
            reward.push(format!("Cash ${cash}"));
            reward.push(format!("Respect {respect}"));
        }
    }
}

/// mis178 NAT178: script orders of nat178_script.rs.
fn nat178_apply(c: script::nat178_script::Cmd178, actors: &mut actors::Actors, player: &Player, combat: &mut Combat) {
    use script::nat178_script::Cmd178;
    match c {
        Cmd178::Cash(n) => { if n >= 0 { combat.ctl.wallet.add(n); } else { combat.ctl.wallet.remove(-n); } log::info!("nat178: cash_add {n}"); }
        Cmd178::OnSight { npc, player: p, enemies } => {
            // The same two bits as the .cts AttackPlayerOnSight / AttackEnemiesOnSight. The player is a Playa: a rival gang member
            // (not a Saint) with 'enemies' attacks him too (GUESSED from the team relation).
            let Some(a) = actors.find_mut(&npc) else { return };
            let (id, saint) = (a.id, a.ally124 || a.follow || a.friendly36);
            let old = a.attack_on_sight;
            if let Some(on) = p.or(enemies.filter(|_| !saint)) { a.attack_on_sight = on && !saint; if !on { a.aware = false; } }
            if a.attack_on_sight != old { log::info!("nat178: {npc} attacks the player on sight: {}", a.attack_on_sight); }
            if saint && let Some(on) = enemies { if on { actors.saints125.insert(id); } else { actors.saints125.remove(&id); } }
        }
        Cmd178::Flee { npc, from } => {
            let ppos = player.position();
            if let Some(a) = actors.find_mut(&npc).filter(|a| a.alive) {
                let d = Vec3::new(a.pos.x - from.x, 0.0, a.pos.z - from.z).normalize_or(Vec3::X);
                a.aware = false;
                a.attack_on_sight = false;
                let to = a.pos + d * 60.0;
                log::info!("nat178: {npc} flees from ({:.1},{:.1}), {:.1} m from the player", from.x, from.z, (a.pos - ppos).length());
                nat178::set_flags(&npc, |f| f.combat_off = true);
                actors.move_to(&npc, to, 2.0);
            }
        }
        Cmd178::Equip(w) => {
            let slot = combat.ctl.inventory.listing().into_iter().find(|l| l.1.eq_ignore_ascii_case(&w)).map(|l| l.0);
            log::info!("nat178: inv_item_equip {w} -> slot {slot:?}");
            if let Some(i) = slot { combat.ctl.inventory.select(i as u8 + 1); }
        }
    }
}

fn flare(pos: Vec3, size: f32, colour: [f32; 4]) -> ParticleCard {
    ParticleCard {
        pos,
        size,
        colour,
        texture: Some(crate::fx::TEX_FLARE.to_owned()),
        additive: true,
        soft: true,
        ..Default::default()
    }
}

fn beam(base: Vec3, height: f32, width: f32, colour: [f32; 4]) -> ParticleCard {
    ParticleCard { pos: base, axis: Vec3::Y * height, size: width, colour, additive: true, soft: true, ..Default::default() }
}

// ---- front24: retail-style world markers (user 14:02: "the real in-game marker instead of that orange blob").
// Retail effects.xtbl: icon_* / mission_* effects = .effectx (emitters not decoded yet), Radius 3 m,
// Fade_Distance 300 m, Near_Fade_Distance 2 m (VERIFIED values). Textures from missionind.peg_xbox2
// (exp_glow_grn glow, ds_bling128 sparkle) + marker_mp.peg_xbox2 ds_grad_blk4 (vertical gradient) (VERIFIED
// names, s24-mission_marker). The shape (a translucent light cylinder standing on the spot with a ground
// glow and rising sparkles), colours and rates are GUESSED from the textures + memory of retail play.
pub const MARKER_TEX_GRAD: &str = "ds_grad_blk4.tga";
pub const MARKER_TEX_ORNATE: &str = "ds_grad_ornate.tga"; // s31 marker31 (always_loaded.peg_xbox2)
pub const MARKER_TEX_GLOW: &str = "exp_glow_grn.tga";
pub const MARKER_TEX_BLING: &str = "ds_bling128.tga";
/// Linear RGB tints: mission start (gold), objective location (yellow-green), kill (red), protect (green).
// front25: retail mission start marker is PURPLE (user s25 item 6, u04 was gold+green). Linear tint GUESSED from
// the retail Saints purple (radar fleur icon ~ sRGB 148,0,238 -> linear 0.30,0,0.85, brightened for additive).
pub const MARKER_MISSION_START: [f32; 3] = [0.55, 0.06, 1.0];
pub const MARKER_LOCATION: [f32; 3] = [0.95, 0.8, 0.15];
#[allow(dead_code)]
pub const MARKER_KILL: [f32; 3] = [1.0, 0.12, 0.08];
#[allow(dead_code)]
pub const MARKER_PROTECT: [f32; 3] = [0.2, 1.0, 0.25];

// ---- markers27: retail in-mission markers (user s27 item 8: "the markers inside of the missions itself don't
// look correct yet"). VERIFIED from the retail files (preload_lower.vpp_xbox2, decoded by markers27):
//  * ug_lib.lua constants: INGAME_EFFECT_LOCATION = "mission_complete", _VEHICLE_LOCATION = "Mission_car_a",
//    _KILL = "icon_red", _PROTECT_ACQUIRE = "icon_green", _VEHICLE_KILL = "Icon_lg_d",
//    _VEHICLE_PROTECT_ACQUIRE = "Icon_lg_c", _CUTSCENE = "mission_purchase", _VEHICLE_CUTSCENE = "Mission_car_b".
//    add_marker_navpoint/trigger(..., "") = radar icon only, NO world effect (tss01a 'Buy a gun' store).
//  * mission_complete / mission_car_a .effect_xbox2 = the same light-cylinder effect as the mission start
//    marker (mission_saints: ds_grad_ornate cylinder, bbox r 0.74 h 2.86), colour param (0, 0.553, 0.573) =
//    TEAL (mission_saints is (0.333, 0, 0.835) = the purple start marker), scale param 1.5 (start 1.2).
//  * icon_red / icon_green / ... .effect_xbox2 = a small bevelled DOWN ARROW mesh (0.33 m wide, 0.38 m
//    tall, ds_colorbox), colours red (0.741,0.31,0.31), green (0.651,0.816,0.635), purple (0.553,0.329,0.694),
//    yellow (0.914,0.835,0.62), blue (0.494,0.475,0.859); icon_lg_* = the same, ~2.5x larger (vehicles).
//  * mission_waypoint_add = GPS/radar only (no world effect in retail).
// GUESSED: the height of the arrow above the head, spin/bob rates, engine tint brightness.
pub const MARKER_TEX_ARROW: &str = "markers27_arrow"; // generated in combat.rs loader (arrow_rgba)
/// Engine tint of the retail teal location cylinder (retail (0, 0.553, 0.573) scaled like the purple start
/// marker: retail (0.333, 0, 0.835) -> engine [0.55, 0.06, 1.0]).
pub const MARKER_LOCATION27: [f32; 3] = [0.04, 0.93, 1.0];
/// Retail mission_car_b (vehicle cutscene) / mission_purchase (cutscene) cylinder colours, engine tint.
pub const MARKER_WHITE27: [f32; 3] = [0.85, 0.95, 1.0];
pub const MARKER_PALE27: [f32; 3] = [0.65, 0.72, 1.0];

/// act145 (#254): start marker of an activity = the mission start light cylinder.
pub(crate) fn act145_marker(cards: &mut Vec<ParticleCard>, p: Vec3, viewer: Vec3, time: f32) { world_marker(cards, p, viewer, time, MARKER_MISSION_START); }

fn marker27_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(marker27_on_raw146); } marker27_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn marker27_on_raw146() -> bool {
    std::env::var("STILWATER_MARKER27").as_deref() != Ok("0")
}

/// markers27: retail colour of an icon_* arrow effect (sRGB as stored in the effect).
fn arrow_colour27(fx: &str) -> Option<([f32; 3], bool)> {
    let large = fx.starts_with("icon_lg_");
    let c = match fx {
        "icon_red" | "icon_lg_d" => [0.741, 0.310, 0.310],
        "icon_green" | "icon_lg_c" => [0.651, 0.816, 0.635],
        "icon_purple" => [0.553, 0.329, 0.694],
        "icon_yellow" => [0.914, 0.835, 0.620],
        "icon_blue" | "icon_lg_b" => [0.494, 0.475, 0.859],
        "icon_lg_a" => [0.835, 0.835, 0.835],
        _ => return None,
    };
    Some((c, large))
}

/// markers27: one retail icon arrow (down arrow) floating over `head` (a point just above the target).
pub fn icon_arrow27(cards: &mut Vec<ParticleCard>, head: Vec3, viewer: Vec3, time: f32, srgb: [f32; 3], large: bool) {
    let d = (head - viewer).length();
    // effects.xtbl icon_*: Near_Fade_Distance 2 (lg 3), Fade_Distance 300.
    let fade = ((d - 1.0) / 1.0).clamp(0.0, 1.0) * ((300.0 - d) / 60.0).clamp(0.0, 1.0);
    if fade <= 0.0 {
        return;
    }
    let k = env24("STILWATER_ARROW27_S", 1.0) * if large { 2.5 } else { 1.0 };
    // Keep a readable size far away (retail arrows stay visible across a block): grow past 25 m.
    let far = (d / 25.0).clamp(1.0, 3.0);
    let bob = 0.06 * (time * 2.2).sin();
    // Spin about the vertical axis: a camera-facing card narrowed by |cos| reads as the turning arrow mesh.
    let spin = (time * 2.0).cos().abs().max(0.25);
    let half_h = 0.19 * k * far * 1.35;
    let half_w = 0.165 * k * far * 1.35 * spin;
    let lin = |c: f32| c.powf(2.2);
    let shade = 0.75 + 0.25 * spin; // the arrow face darkens edge-on
    // Beam cards map v = 1 at `pos` and v = 0 at `pos + axis`: start at the tip (texture bottom row).
    let tip = head + Vec3::Y * bob;
    cards.push(ParticleCard {
        pos: tip,
        axis: Vec3::Y * 2.0 * half_h,
        size: half_w,
        colour: [lin(srgb[0]) * 1.6 * shade, lin(srgb[1]) * 1.6 * shade, lin(srgb[2]) * 1.6 * shade, fade],
        texture: Some(MARKER_TEX_ARROW.to_owned()),
        additive: false,
        soft: false,
        swap_uv: false,
        ..Default::default()
    });
}

/// markers27: the RGBA of the arrow card (64x64, u across, v along = top to tip): the retail arrow outline
/// (shaft 0.086 wide over the top 0.22 m, head 0.276 wide, 0.144 m deep) with a light bevel rim.
pub fn arrow_rgba27() -> (u32, u32, Vec<u8>) {
    const W: usize = 64;
    let mut px = vec![0u8; W * W * 4];
    // Retail mesh, normalised: total height 0.365 (y 0.237 .. -0.128), half width 0.138.
    let inside = |u: f32, v: f32| -> f32 {
        // u in -1..1 across (x / 0.138), v in 0..1 down from the top.
        let y = 0.237 - v * 0.365;
        let x = u * 0.138;
        if y >= 0.016 {
            0.043 - x.abs() // shaft
        } else {
            let half = 0.138 * (y + 0.128) / 0.144; // head narrows to the tip at y = -0.128
            (half - x.abs()).min(y + 0.128)
        }
    };
    for j in 0..W {
        for i in 0..W {
            let u = (i as f32 + 0.5) / W as f32 * 2.0 - 1.0;
            let v = (j as f32 + 0.5) / W as f32;
            let e = inside(u * 1.08, v * 1.04 - 0.02); // small margin so the edge is not clipped
            let a = (e / 0.006 + 0.5).clamp(0.0, 1.0);
            let rim = (1.0 - (e / 0.022).clamp(0.0, 1.0)) * 0.45; // bevel: brighter rim
            let g = ((0.7 + rim) * 255.0).min(255.0) as u8;
            let o = (j * W + i) * 4;
            px[o] = g;
            px[o + 1] = g;
            px[o + 2] = g;
            px[o + 3] = (a * 255.0) as u8;
        }
    }
    (W as u32, W as u32, px)
}

/// markers27: all world markers of a running mission, retail style.
fn mission_markers27(cards: &mut Vec<ParticleCard>, view: &script::MissionView, ppos: Vec3, time: f32) {
    for (p, fx) in &view.ingame_fx {
        if let Some((c, large)) = arrow_colour27(fx) {
            icon_arrow27(cards, *p + Vec3::Y * if large { 2.2 } else { 1.2 }, ppos, time, c, large);
            continue;
        }
        let rgb = match fx.as_str() {
            "" => continue, // retail: radar icon only
            "mission_complete" | "mission_car_a" | "?" => MARKER_LOCATION27,
            "mission_car_b" => MARKER_WHITE27,
            "mission_saints" | "mission_saints_car" => MARKER_MISSION_START,
            _ => MARKER_PALE27,
        };
        world_marker_scaled(cards, *p, ppos, time, rgb, 1.25); // retail scale 1.5 vs the start marker's 1.2
    }
    for (p, fx) in &view.npc_fx {
        if let Some((c, large)) = arrow_colour27(fx) {
            icon_arrow27(cards, *p + Vec3::Y * env24("STILWATER_ARROW27_Y", if large { 2.4 } else { 2.05 }), ppos, time, c, large);
        }
    }
    for (_, p) in &view.veh_markers {
        // mission33: retail ingame_effect_add_vehicle(.., "Icon_lg_c") = large green arrow over the mission car.
        icon_arrow27(cards, *p + Vec3::Y * 2.6, ppos, time, [0.651, 0.816, 0.635], true);
    }
    if std::env::var("STILWATER_MARKER27_WP").as_deref() == Ok("1")
        && let Some((_, p)) = view.waypoint
        && !view.ingame.iter().any(|(_, q)| (*q - p).length() < 2.0)
    {
        world_marker(cards, p, ppos, time, MARKER_LOCATION27); // old behaviour: cylinder at the GPS waypoint
    }
}

fn marker24_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(marker24_on_raw146); } marker24_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn marker24_on_raw146() -> bool {
    std::env::var("STILWATER_MARKER24").as_deref() != Ok("0")
}

fn env24(name: &str, d: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// front24: one retail-style marker at `base` (ground point): ring of soft gradient beams = cylinder wall,
/// a ground glow, and a few sparkles rising inside. Fades in from 2 m and out towards 300 m.
pub fn world_marker(cards: &mut Vec<ParticleCard>, base: Vec3, viewer: Vec3, time: f32, rgb: [f32; 3]) {
    world_marker_scaled(cards, base, viewer, time, rgb, 1.0); // markers27
}

/// markers27: `world_marker` with a size factor (retail effect scale param relative to the start marker).
pub fn world_marker_scaled(cards: &mut Vec<ParticleCard>, base: Vec3, viewer: Vec3, time: f32, rgb: [f32; 3], scale: f32) {
    let d = (base - viewer).length();
    let fade = ((d - 0.5) / 1.5).clamp(0.0, 1.0) * ((300.0 - d) / 60.0).clamp(0.0, 1.0);
    if marker33_on() {
        marker33(cards, base, viewer, time, rgb, scale, fade); // marker33 (own camera-distance fade)
        return;
    }
    if fade <= 0.0 {
        return;
    }
    // s31 marker31: retail mission_saints effect = an open 18-sided cylinder (r 0.742 m, h 2.857 m, effect
    // scale 1.2) textured with ds_grad_ornate (v 0 at the top -> 1 at the bottom, u wraps once around).
    // Each wall segment is one beam card whose half-width is the orthographic projection of that segment
    // across the view, so together they read as the real cylinder. STILWATER_MARKER31=0 = old 28 cards.
    if std::env::var("STILWATER_MARKER31").map_or(true, |v| v != "0") {
        let r = env24("STILWATER_MARKER31_R", 0.742 * 1.2) * scale;
        let h = env24("STILWATER_MARKER31_H", 2.857 * 1.2) * scale;
        let k = env24("STILWATER_MARKER24_I", 1.0);
        let alpha = env24("STILWATER_MARKER31_A", 0.85);
        let pulse = 0.9 + 0.1 * (time * 2.5).sin();
        let c = |a: f32| [rgb[0] * k, rgb[1] * k, rgb[2] * k, a * fade];
        const SEG: usize = 18;
        for i in 0..SEG {
            let a0 = i as f32 / SEG as f32 * std::f32::consts::TAU;
            let a1 = (i + 1) as f32 / SEG as f32 * std::f32::consts::TAU;
            let p0 = base + Vec3::new(a0.cos() * r, 0.0, a0.sin() * r);
            let p1 = base + Vec3::new(a1.cos() * r, 0.0, a1.sin() * r);
            let mid = (p0 + p1) * 0.5;
            let tangent = p1 - p0;
            // Same `across` as the particle shader: cross(axis, to_eye) at the card centre.
            let to_eye = (viewer - (mid + Vec3::Y * h * 0.5)).normalize_or_zero();
            let across = Vec3::Y.cross(to_eye).normalize_or_zero();
            let proj = tangent.dot(across);
            let half = 0.5 * proj.abs();
            if half < 1.0e-3 {
                continue;
            }
            let (u0, u1) = if proj >= 0.0 {
                (i as f32 / SEG as f32, (i + 1) as f32 / SEG as f32)
            } else {
                ((i + 1) as f32 / SEG as f32, i as f32 / SEG as f32)
            };
            cards.push(ParticleCard {
                pos: mid,
                axis: Vec3::Y * h,
                size: half,
                colour: c(alpha * pulse),
                texture: Some(MARKER_TEX_ORNATE.to_owned()),
                // beam: v = uv[3] at pos (bottom), uv[1] at the end (top)
                uv: [u0, 0.0, u1, 1.0],
                additive: true,
                soft: false,
                swap_uv: false,
                ..Default::default()
            });
        }
        // Soft ground glow under the ring.
        cards.push(ParticleCard {
            pos: base + Vec3::Y * 0.1,
            size: r * 1.2,
            colour: c(0.35 * pulse),
            texture: (rgb[1] > rgb[0] && rgb[1] > rgb[2]).then(|| MARKER_TEX_GLOW.to_owned()),
            additive: true,
            soft: true,
            ..Default::default()
        });
        return;
    }
    let r = env24("STILWATER_MARKER24_R", 1.5) * scale; // markers27: * scale
    let h = env24("STILWATER_MARKER24_H", 2.6) * scale;
    let k = env24("STILWATER_MARKER24_I", 1.0);
    let pulse = 0.85 + 0.15 * (time * 2.5).sin();
    // Far away the cylinder is a few pixels wide: widen the wall cards so it stays readable (retail markers
    // stay visible across the block).
    let far = (d / 60.0).clamp(1.0, 4.0);
    let c = |a: f32| [rgb[0] * k, rgb[1] * k, rgb[2] * k, a * fade];
    // front25: 28 softer wall cards (14 read as separate flame streaks, u04).
    const N: usize = 28;
    for i in 0..N {
        let a = i as f32 / N as f32 * std::f32::consts::TAU + time * 0.4;
        let p = base + Vec3::new(a.cos() * r, 0.0, a.sin() * r);
        cards.push(ParticleCard {
            pos: p,
            axis: Vec3::Y * h * pulse.max(0.9),
            size: 0.5 * far,
            colour: c(0.2),
            texture: Some(MARKER_TEX_GRAD.to_owned()),
            additive: true,
            soft: true,
            swap_uv: true,
            ..Default::default()
        });
    }
    // Ground glow (billboard just above the ground) + a brighter core.
    cards.push(ParticleCard {
        pos: base + Vec3::Y * 0.15,
        size: r * 1.35 * pulse * far.sqrt(),
        colour: c(0.55),
        // front25: exp_glow_grn is green (u04 green blob under a purple tint); non-green markers use the plain
        // white soft disc so the tint shows.
        texture: (rgb[1] > rgb[0] && rgb[1] > rgb[2]).then(|| MARKER_TEX_GLOW.to_owned()),
        additive: true,
        soft: true,
        ..Default::default()
    });
    // Rising sparkles.
    for i in 0..6 {
        let t = (time * 0.45 + i as f32 / 6.0).fract();
        let a = i as f32 * 2.399 + time * 0.3;
        let p = base + Vec3::new(a.cos() * r * 0.6, t * h, a.sin() * r * 0.6);
        let tw = (1.0 - t) * (t * 6.0).min(1.0);
        cards.push(ParticleCard {
            pos: p,
            size: 0.18 * far,
            rotation: time * 2.0 + i as f32,
            colour: [(0.75 + 0.25 * rgb[0]) * k, (0.7 + 0.25 * rgb[1]) * k, (0.6 + 0.4 * rgb[2]) * k, 0.9 * tw * fade], // front25: sparkles take the marker tint
            texture: Some(MARKER_TEX_BLING.to_owned()),
            additive: true,
            soft: false,
            ..Default::default()
        });
    }
}

// ---- marker33 (s33 item 6: "mission marker still looks a bit off"). Retail mission_saints.effect_xbox2
// (preload_lower) decoded by marker33, VERIFIED from the file:
//  * 2 emitters. Emitter 1 = the open 18-sided cylinder mesh (r 0.742, h 2.857, u wraps once, v top->bottom),
//    texture ds_grad_ornate (always_loaded), one alpha key 0.8, no animation (no pulse, no ground glow, no
//    sparkles: the effect has no other emitters).
//  * Emitter 2 = a 3D FLEUR-DE-LIS mesh (0.876 x 0.891 x 0.083 m, 3 LODs; textures white_box + normal map
//    ds_ornate01.tgn from mission_saints.peg), keyframed over the 3.334 s effect loop: rotation about +Y one
//    full turn per 3.334 s (52 quaternion keys), centre height 2.147 -> 2.327 -> 2.147 m (43 keys, sin^2).
//  * Effect params: scale 1.2 (whole effect), colour (0.333, 0, 0.835) (+ a second colour (0.063, 0, 0.541)).
// GUESSED: the engine brightness of the additive cylinder (STILWATER_MARKER33_K), the fleur's shading (baked
// at load time from the mesh by fleur182, bevel light from the upper left), the spin direction, that the
// cylinder is drawn two-sided additive. STILWATER_MARKER33=0 = the s31 look.
pub const MARKER_TEX_FLEUR33: &str = "marker33_fleur";

thread_local! {
    /// marker33: this frame's camera position (retail effect fades are camera distances; the start marker
    /// was invisible in free-camera shots because the fade used the player, who stood in the marker).
    static MARKER33_EYE: std::cell::Cell<Option<Vec3>> = const { std::cell::Cell::new(None) };
}

fn marker33_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(marker33_on_raw146); } marker33_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn marker33_on_raw146() -> bool {
    std::env::var("STILWATER_MARKER33").as_deref() != Ok("0")
}

/// marker33: the retail fleur-de-lis (256 x 256 RGBA, covers +-0.45 m of the mesh). fleur182: drawn at load time from the
/// player's own mission_saints.effect_xbox2 (was a baked copy in the source); no file = fully transparent.
pub fn fleur_rgba33(effect: Option<Vec<u8>>) -> (u32, u32, Vec<u8>) {
    let px = effect.and_then(|d| fleur182(&d));
    if px.is_none() {
        log::warn!("fleur182: mission_saints.effect_xbox2 missing or unknown, the marker has no fleur");
    }
    (256, 256, px.unwrap_or_else(|| vec![0; 256 * 256 * 4]))
}

/// fleur182: front faces of mesh LOD 0 (VERIFIED layout: 1374 big-endian positions at 0x5260, stride 32; u16 triangle strip
/// at 0x37e0), 4 x 4 samples per pixel. Shading GUESSED as before: vertical gradient + bevel from the blurred outline.
fn fleur182(d: &[u8]) -> Option<Vec<u8>> {
    const W: usize = 256;
    const SS: usize = 4;
    const N: usize = W * SS;
    let f = |o: usize| Some(f32::from_be_bytes(d.get(o..o + 4)?.try_into().ok()?));
    let mut v = Vec::with_capacity(1374);
    for i in 0..1374 {
        let o = 0x5260 + i * 32;
        let p = Vec3::new(f(o)?, f(o + 4)?, f(o + 8)?);
        if !(p.abs().max_element() < 0.45) {
            return None; // another version of the file
        }
        v.push(p);
    }
    let strip: Vec<usize> = d.get(0x37e0..0x5260)?.chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).collect();
    let mut hit = vec![false; N * N];
    let edge = |a: Vec3, b: Vec3, x: f32, y: f32| (b.x - a.x) * (y - a.y) - (b.y - a.y) * (x - a.x);
    for t in strip.windows(3) {
        let (Some(&a), Some(&b), Some(&c)) = (v.get(t[0]), v.get(t[1]), v.get(t[2])) else { return None };
        // the flat front only: all three corners on the +z side
        if a.z < 0.0 || b.z < 0.0 || c.z < 0.0 {
            continue;
        }
        let [a, b, c] = [a, b, c].map(|p| Vec3::new((p.x / 0.9 + 0.5) * N as f32, (0.5 - p.y / 0.9) * N as f32, 0.0));
        let area = edge(a, b, c.x, c.y);
        if area.abs() < 1.0e-6 {
            continue;
        }
        let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
        for y in lo.y as usize..=(hi.y as usize).min(N - 1) {
            for x in lo.x as usize..=(hi.x as usize).min(N - 1) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                if edge(a, b, px, py) / area >= 0.0 && edge(b, c, px, py) / area >= 0.0 && edge(c, a, px, py) / area >= 0.0 {
                    hit[y * N + x] = true;
                }
            }
        }
    }
    let mut alpha = vec![0f32; W * W];
    for (i, h) in hit.iter().enumerate() {
        if *h {
            alpha[i / N / SS * W + i % N / SS] += 1.0 / (SS * SS) as f32;
        }
    }
    // two box blurs of radius 3 in x and y (each pass transposes, so four passes = back upright)
    let mut blur = alpha.clone();
    for _ in 0..4 {
        let src = std::mem::replace(&mut blur, vec![0f32; W * W]);
        for y in 0..W {
            for x in 0..W {
                blur[x * W + y] = src[y * W + x.saturating_sub(3)..y * W + (x + 4).min(W)].iter().sum::<f32>() / 7.0;
            }
        }
    }
    let mut out = Vec::with_capacity(W * W * 4);
    for y in 0..W {
        for x in 0..W {
            let at = |x: usize, y: usize| blur[y.min(W - 1) * W + x.min(W - 1)];
            let gx = (at(x + 1, y) - at(x.saturating_sub(1), y)) * 0.5;
            let gy = (at(x, y + 1) - at(x, y.saturating_sub(1))) * 0.5;
            let l = (208.7 - 37.7 * y as f32 / W as f32 - 481.7 * gx - 621.1 * gy).clamp(0.0, 255.0) as u8;
            out.extend([l, l, l, (alpha[y * W + x] * 255.0).round() as u8]);
        }
    }
    Some(out)
}

fn srgb_lin33(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn marker33(cards: &mut Vec<ParticleCard>, base: Vec3, viewer: Vec3, time: f32, rgb: [f32; 3], scale: f32, fade: f32) {
    const LOOP: f32 = 3.334; // effect header envelope = the keyframe loop length
    // Retail effects.xtbl mission_saints / mission_complete / mission_saints_car (VERIFIED, research/interiors/
    // xtbl/effects.xtbl ~4171): Fade_Distance 100, Near_Fade_Distance 0.0, by camera distance. The fade-out
    // curve is GUESSED (linear over the last 25 m).
    let fade = MARKER33_EYE.with(|e| e.get()).map_or(fade, |eye| {
        let d = (base - eye).length();
        ((100.0 - d) / 25.0).clamp(0.0, 1.0)
    });
    let _ = viewer;
    if fade <= 0.0 {
        return;
    }
    let s = 1.2 * scale; // retail effect scale param (start marker 1.2; callers pass relative scale)
    let saints = rgb == MARKER_MISSION_START;
    // Retail colour param for the saints marker; other markers keep their (markers27) engine tints.
    let k = env24("STILWATER_MARKER33_K", 1.7);
    let tint = if saints {
        [srgb_lin33(0.333) * k, srgb_lin33(0.0) * k, srgb_lin33(0.835) * k]
    } else {
        rgb
    };
    let alpha = env24("STILWATER_MARKER33_A", 0.8) * fade;
    let r = 0.742 * s;
    let h = 2.857 * s;
    const SEG: usize = 18;
    for i in 0..SEG {
        let a0 = i as f32 / SEG as f32 * std::f32::consts::TAU;
        let a1 = (i + 1) as f32 / SEG as f32 * std::f32::consts::TAU;
        let p0 = base + Vec3::new(a0.cos() * r, 0.0, a0.sin() * r);
        let p1 = base + Vec3::new(a1.cos() * r, 0.0, a1.sin() * r);
        let t = p1 - p0;
        cards.push(ParticleCard {
            pos: (p0 + p1) * 0.5,
            axis: Vec3::Y * h,
            size: 0.5 * t.length(),
            colour: [tint[0], tint[1], tint[2], alpha],
            texture: Some(MARKER_TEX_ORNATE.to_owned()),
            // Retail vertex v = 0 at the top .. -1 at the bottom (wrapped): texture row = height fraction, so
            // the bottom row (dark) sits on the ground, the bright band ~25 % up, fading out to the top.
            // Beam: uv.w at `pos` (bottom), uv.y at the top. (marker31 had it upside down: bright hard top.)
            uv: [i as f32 / SEG as f32, 1.0, (i + 1) as f32 / SEG as f32, 0.0],
            additive: true,
            soft: false,
            world_yaw: Some(t.z.atan2(t.x)),
            ..Default::default()
        });
    }
    if !saints || std::env::var("STILWATER_MARKER33_FLEUR").as_deref() == Ok("0") {
        return;
    }
    // Fleur: centre height (sin^2 bob) and yaw from the retail keys.
    let ph = (time / LOOP).fract();
    let y = 2.147 + 0.180 * (std::f32::consts::PI * ph).sin().powi(2);
    let yaw = ph * std::f32::consts::TAU;
    let fk = env24("STILWATER_MARKER33_FK", 1.0);
    let fc = [srgb_lin33(0.333) * 2.4 * fk, 0.0, srgb_lin33(0.835) * 2.4 * fk];
    cards.push(ParticleCard {
        pos: base + Vec3::Y * ((y - 0.45) * s),
        axis: Vec3::Y * (0.9 * s),
        size: 0.45 * s,
        colour: [fc[0], fc[1], fc[2], fade],
        texture: Some(MARKER_TEX_FLEUR33.to_owned()),
        uv: [0.0, 0.0, 1.0, 1.0],
        additive: false,
        soft: false,
        // Mesh x axis turned by +yaw about +Y: (cos, 0, -sin) -> world_yaw = -yaw.
        world_yaw: Some(-yaw),
        ..Default::default()
    });
}

impl Actors {
    /// After a success: every mission NPC becomes a world NPC.
    pub fn release_group_all(&mut self) {
        for a in &mut self.list {
            a.released = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::Assets;
    use crate::player::WalkKeys;
    use std::sync::Arc;

    /// fleur182: the marker emblem comes out of the player's own file; damaged input gives None, no panic.
    #[test]
    fn fleur182_from_retail_mesh() {
        assert!(super::fleur182(&[]).is_none() && super::fleur182(&[0xff; 0x10000]).is_none());
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let assets = Assets::open(Some(std::path::Path::new(&dir)), &[], true).unwrap();
        let (w, h, px) = super::fleur_rgba33(assets.read("mission_saints.effect_xbox2").ok());
        assert_eq!(px.len(), (w * h * 4) as usize);
        let solid = px.chunks_exact(4).filter(|p| p[3] > 127).count();
        assert!((23_000..24_500).contains(&solid), "{solid}");
        // compare with an old picture when one is given (QA only)
        if let Ok(old) = std::env::var("STILWATER_FLEUR182_OLD") {
            let old = std::fs::read(old).unwrap();
            let same = px.chunks_exact(4).zip(old.chunks_exact(4)).filter(|(a, b)| (a[3] > 127) == (b[3] > 127)).count();
            let (mut n, mut e) = (0u32, 0u32);
            for (a, b) in px.chunks_exact(4).zip(old.chunks_exact(4)).filter(|(a, b)| a[3] == 255 && b[3] == 255) {
                n += 1;
                e += a[0].abs_diff(b[0]) as u32;
            }
            println!("fleur182: outline same {:.4}, brightness error {:.2} / 255", same as f32 / 65536.0, e as f32 / n as f32);
        }
    }

    /// The exe glue on real collision: autostart, cutscene skip, teleport to
    /// the church marker, objective; then at lab two's entry the triggers fire,
    /// both groups spawn, the NPCs attack and shoot, and E wrecks the equipment.
    #[test]
    fn lc01_in_exe_glue_reaches_lab_two() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else {
            println!("SR1_PACKFILES not set; skipping");
            return;
        };
        let assets = Arc::new(Assets::open(Some(std::path::Path::new(&dir)), &[], false).expect("assets"));
        let names = ["sr_chunk02.bbchunk_xbox2", "sr_chunk16.bbchunk_xbox2", "sr_chunk17.bbchunk_xbox2"];
        let boxes: Vec<(&str, Option<(Vec3, Vec3)>)> = names
            .iter()
            .filter_map(|n| {
                let c = sr_chunk::parse(&assets.read(n).ok()?).ok()?;
                Some((*n, Some((Vec3::from(c.bounds_min), Vec3::from(c.bounds_max)))))
            })
            .collect();
        let mut player = Player::new(assets.clone());
        let mut cam = FlyCamera { pos: Vec3::new(735.0, 0.0, 103.0), ..Default::default() };
        let mut combat = Combat::new(None);
        combat.ctl.health.health = sr_gameplay::Health::with_maximum(1000.0);
        let mut m = Mission::new(Some(PathBuf::from(&dir)), "lc01", true);
        let none = HashSet::new();
        let dt = 1.0 / 30.0;
        let mut step = |m: &mut Mission, player: &mut Player, cam: &mut FlyCamera, combat: &mut Combat, keys: &HashSet<KeyCode>| {
            player.plan(boxes.iter().copied());
            player.update(WalkKeys::default(), dt, cam);
            m.update(dt, keys, player, cam, combat, None);
            combat.ctl.tick(dt);
        };
        // Cutscene, then the teleport to the marker.
        // cutscene_in fades out over 1 s first.
        for _ in 0..40 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
        }
        assert!(m.hud(player.position()).cutscene.is_some(), "cutscene card");
        m.skip_cutscene();
        let marker = m.marker().expect("marker").0;
        let t = std::time::Instant::now();
        /* verify127: the timed help line (retail 7 s, from 2 s after the teleport) can expire while the test waits WALL-CLOCK for the
           collision chunk (full parallel test run 14050: chunk 1.1 s -> ~8 s of mission steps) -> remember it when it is shown. */
        let carnales = |m: &Mission, p: Vec3| m.hud(p).help.as_deref().is_some_and(|t| t.starts_with("Go to the Carnales"));
        let mut help_seen = false;
        while !(player.on_ground() && (player.position() - marker).length() < 6.0) && t.elapsed().as_secs() < 90 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
            help_seen |= carnales(&m, player.position());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        for _ in 0..90 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
            help_seen |= carnales(&m, player.position());
        }
        println!("{}", m.status());
        assert!(player.on_ground(), "on the ground at the marker: {:?}", player.position());
        let h = m.hud(player.position());
        assert_eq!(h.objective.as_deref(), Some("Labs Left: 2"));
        assert!(help_seen, "help line 'Go to the Carnales' never shown (now {:?}) status {}", h.help, m.status()); /* verify127: shown at some point, not only at this frame */
        assert!(h.waypoint.is_some());
        assert_eq!(m.actors.list.len(), 5, "both exterior groups");
        // Lab two entry.
        let entry = m.defs().nav("lc01_$execute lua script001").expect("entry").pos;
        Mission::teleport(&mut player, &mut cam, entry, 0.0);
        let t = std::time::Instant::now();
        while !player.on_ground() && t.elapsed().as_secs() < 120 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let hp0 = combat.ctl.health.health.fraction();
        for _ in 0..150 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
        }
        println!("{} | player {:?} hp {hp0:.2} -> {:.2}", m.status(), player.position(), combat.ctl.health.health.fraction());
        // Kill marker on the equipment (the arrival help may have timed out
        // while collision loaded).
        assert_eq!(m.script().expect("running").view().ingame.len(), 1);
        assert!(m.actors.list.len() >= 9, "interior spawned: {}", m.actors.list.len());
        assert!(m.actors.list.iter().any(|a| a.aware), "someone attacks");
        // Wreck the equipment with E.
        let drug = m.defs().nav("lc01_l2_drug").expect("drug").pos;
        Mission::teleport(&mut player, &mut cam, drug + Vec3::new(0.0, 0.0, -1.5), 0.0);
        let t = std::time::Instant::now();
        while !player.on_ground() && t.elapsed().as_secs() < 60 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
        }
        combat.ctl.health.health.revive_full();
        let mut e = HashSet::new();
        e.insert(KeyCode::KeyE);
        step(&mut m, &mut player, &mut cam, &mut combat, &e);
        for _ in 0..5 {
            step(&mut m, &mut player, &mut cam, &mut combat, &none);
        }
        println!("{}", m.status());
        assert_eq!(m.hud(player.position()).objective.as_deref(), Some("Labs Left: 1"));
    }
}

/// front22: retail gates tss02 and the gang lanes behind phone calls + respect
/// (mission_global.lua, s21-m_order). User decision 2026-11-21: respect is
/// waived while testing, so after a story mission succeeds without a script
/// `mission_start` the next one in this order is armed (walk into its marker).
/// STILWATER_RETAIL_RESPECT=1 restores retail gating (nothing armed).
pub const WAIVED_STORY_ORDER: &[&str] = &["tss01", "tss01a", "tss02", "lc01", "vk01", "wr01", "lc02", "vk02", "wr02", "lc03", "vk03a", "wr03"];

/// front22: next story mission after `done` under the respect waiver.
pub fn waived_next(done: &str) -> Option<String> {
    if std::env::var("STILWATER_RETAIL_RESPECT").as_deref() == Ok("1") {
        return None;
    }
    // end111: the endgame chain (tss03 -> tss04 -> tss05) arms the next one straight away.
    if crate::sr1fix57::endgame111_on() {
        if done.eq_ignore_ascii_case("tss03") { return Some("tss04".to_owned()); }
        if done.eq_ignore_ascii_case("tss04") { return if crate::sr1fix57::phone114_on() { None } else { Some("tss05".to_owned()) }; } // fix117 PHONE117: Hughes' call arms tss05
    }
    let i = WAIVED_STORY_ORDER.iter().position(|m| m.eq_ignore_ascii_case(done))?;
    WAIVED_STORY_ORDER.get(i + 1).map(|m| (*m).to_owned())
}
