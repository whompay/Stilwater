// SPDX-License-Identifier: Apache-2.0
//! gamesel56: NEW GAME > SAINTS ROW / SAINTS ROW 2 glue for app.rs (child module of app, so it
//! reaches `Running`): SR2 start from the menu (opening cutscene, then the SR2 creator), the SR2
//! pause menu (Esc: SAVE/LOAD + OPTIONS) and the SR2 saves (saves\sr2, locked by
//! saves::Game). STILWATER_GAMESEL56=0 = old behaviour (no choice, no SR2 pause / saves).
//! STILWATER_GAMESEL56_INTRO = SR2 opening cutscene (default tssp01-01, 0 = none).

use super::Running;
use crate::frontend::{Action, SaveRef};
use crate::saves::{Game, Saves};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use winit::keyboard::KeyCode;

/// Open the SR2 creator once the opening cutscene is over.
static CREATOR_PENDING: AtomicBool = AtomicBool::new(false);
/// SR2-mode message (quicksave ...), seconds left.
static TOAST: Mutex<Option<(String, f32)>> = Mutex::new(None);

/// fix64: LOADCARD64 (default ON, =0 old) - NEW GAME > SAINTS ROW 2 first shows a loading card (2 frames),
/// then runs the SR2 load (the last ~0.9 s ward freeze) behind it instead of freezing on the menu frame.
pub(crate) fn loadcard64_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(loadcard64_on_raw146); } loadcard64_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn loadcard64_on_raw146() -> bool { std::env::var("STILWATER_LOADCARD64").map_or(true, |v| v.trim() != "0") }
/// fix64: frames left before the deferred SR2 start (0 = none pending).
static LOADCARD64: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// fix64: the deferred StartSr2 is running now (skip the defer).
static LOADCARD64_GO: AtomicBool = AtomicBool::new(false);
/// fix64: card shown at (for the log).
static LOADCARD64_T: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// fix64: LOADCARD64 QA evidence - one harness screenshot '<STILWATER_QA_TAG>_loadcard' while the card is up.
pub(crate) fn loadcard64_cap() -> Option<String> {
    if LOADCARD64.load(Ordering::Relaxed) != 2 { return None; }
    std::env::var("STILWATER_QA_TAG").ok().map(|t| format!("{}_loadcard", t.trim()))
}

/// fix64: LOADCARD64 card quads (full-screen black + 'LOADING'); GUESSED style (retail SR2 uses a load screen + spinner).
pub(crate) fn loadcard64_quads(quads: &mut Vec<sr_ui::UiQuad>, font: Option<&sr_ui::FontAtlas>, w: u32, h: u32) {
    if LOADCARD64.load(Ordering::Relaxed) == 0 && !LOADCARD64_GO.load(Ordering::Relaxed) { return; }
    let (w, h) = (w as f32, h as f32);
    quads.push(sr_ui::UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 1.0]));
    if let Some(f) = font {
        sr_ui::text(quads, f, "SAINTS ROW 2", w * 0.5, h * 0.5 - 40.0, 40.0, [1.0; 4], sr_ui::Align::Center);
        sr_ui::text(quads, f, "LOADING...", w - 60.0, h - 70.0, 24.0, [0.85, 0.75, 0.95, 1.0], sr_ui::Align::Right);
    }
}

fn say(m: impl Into<String>) {
    let m = m.into();
    log::info!("gamesel56: {m}");
    *TOAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((m, 3.0));
}

fn intro() -> Option<String> {
    let v = std::env::var("STILWATER_GAMESEL56_INTRO").unwrap_or_else(|_| "tssp01-01".into());
    let v = v.trim();
    (!v.is_empty() && v != "0").then(|| v.to_owned())
}

impl Running {
    /// fix64: LOADCARD64 - call at frame start: after the card was presented, run the deferred SR2 start.
    pub(super) fn loadcard64_tick(&mut self) {
        let n = LOADCARD64.load(Ordering::Relaxed);
        if n == 0 { return; }
        if n > 1 { LOADCARD64.store(n - 1, Ordering::Relaxed); return; }
        LOADCARD64_GO.store(true, Ordering::Relaxed);
        let t = std::time::Instant::now();
        let _ = self.gamesel56_action(&Action::StartSr2);
        LOADCARD64.store(0, Ordering::Relaxed);
        LOADCARD64_GO.store(false, Ordering::Relaxed);
        let shown = LOADCARD64_T.lock().unwrap_or_else(|e| e.into_inner()).take().map_or(0.0, |s| s.elapsed().as_secs_f32());
        log::info!("fix64 loadcard64: SR2 load ran behind the card in {:.2} s (card up {:.2} s)", t.elapsed().as_secs_f32(), shown);
    }

    /// The SR2 pause menu is open (SR2 world frozen, menus get the input).
    pub(super) fn gamesel56_paused(&self) -> bool {
        self.sr2.is_some() && self.frontend.sr2_mode && self.frontend.open()
    }

    /// Frontend actions of the game choice / SR2 saves. Some(quit) = handled.
    pub(super) fn gamesel56_action(&mut self, a: &Action) -> Option<bool> {
        match a {
            Action::StartSr2 => {
                if self.sr2.is_none() && loadcard64_on() && !LOADCARD64_GO.load(Ordering::Relaxed) { // fix64: LOADCARD64 - card first, load 2 frames later
                    LOADCARD64.store(3, Ordering::Relaxed);
                    *LOADCARD64_T.lock().unwrap_or_else(|e| e.into_inner()) = Some(std::time::Instant::now());
                    crate::sfx::fe_music_off58("SR2 load"); // menu music fades from the card on
                    log::info!("fix64 loadcard64: loading card up, SR2 load deferred");
                    return Some(false);
                }
                crate::sr2_map::ward_start63(self.sr2.is_none()); // load63: new game loads straight into the prison ward
                if self.gamesel56_open_sr2() {
                    if let Some(map) = self.sr2.as_mut() {
                        crate::sr2_state89::new_game89(map, &mut self.renderer); // state89: clean world + SR2 new-game clock
                        if crate::sr2_player::save89_on() { // save89: NEW GAME = retail template look + start cash (not the last game's global files)
                            map.player.set_look(crate::sr2_player::template89());
                            crate::sr2_shop87::new_game_cash89();
                            log::info!("save89: new game -> creator template look (preset {}), cash reset", crate::sr2_player::template89().preset);
                        }
                        // sr2creator58: retail order = (intro) -> creator in the prison ward -> tss01 (plays TSSP01-01)
                        let intro = if crate::sr2creator58::on() { crate::sr2creator58::intro() } else { intro() };
                        match intro {
                            Some(name) if map.cutscene.is_none() => { map.play_cutscene(&name); log::info!("gamesel56: SR2 new game -> cutscene {name}, then the SR2 creator"); }
                            _ => {}
                        }
                    }
                    CREATOR_PENDING.store(true, Ordering::Relaxed);
                    crate::sr2fix57::set_missions57(Vec::new()); // sr2fix57: new SR2 game = no mission progress
                }
                Some(false)
            }
            Action::LoadSr2(r) => {
                let saves = Saves::for_game(Game::Sr2);
                let g = match r { SaveRef::Quick => saves.load_quick(), SaveRef::Slot(s) => saves.load_slot(*s) };
                match g {
                    Ok(g) => {
                        if self.sr2.is_none() && !self.gamesel56_open_sr2() { return Some(false); }
                        self.gamesel56_apply(&g);
                        self.frontend.enter_game();
                        say("Game loaded");
                    }
                    Err(e) => self.frontend.say(format!("LOAD FAILED: {e:#}")),
                }
                Some(false)
            }
            Action::SaveSr2(slot) => {
                let saves = Saves::for_game(Game::Sr2);
                match self.gamesel56_snapshot().map(|g| saves.save_slot(*slot, &g)) {
                    Some(Ok(p)) => { log::info!("gamesel56: SR2 saved {}", p.display()); self.frontend.say("Game saved.") }
                    Some(Err(e)) => self.frontend.say(format!("SAVE FAILED: {e:#}")),
                    None => self.frontend.say("SAVE FAILED"),
                }
                self.frontend.set_saves(crate::frontend::list_saves(&saves));
                Some(false)
            }
            Action::ToMainMenu if self.sr2.is_some() => {
                // Quit Game in SR2 mode: leave SR2 mode, back to the SR1 main menu
                if crate::menu_movie::menu88_on() && let Some(map) = self.sr2.as_mut() { crate::sr2_teardown88::teardown88(map, "quit to main menu"); } // menu88: shared load88 teardown (mission/cutscene/SR2 audio/globals) before the map drops
                if let Some(map) = self.sr2.take() { self.renderer.lighting = map.previous_lighting; }
                if crate::menu_movie::menu88_on() { crate::sr2_teardown88::reset_globals88(); crate::sr2fix57::set_missions57(Vec::new()); log::info!("menu88: quit to main menu - SR2 map dropped, SR2 globals + mission records reset (next load starts like the first)"); } // menu88
                self.frontend.sr2_mode = false;
                CREATOR_PENDING.store(false, Ordering::Relaxed);
                self.window.set_title("Stilwater");
                self.set_capture(false);
                None
            }
            _ => None,
        }
    }

    /// Start SR2 mode from the menus (as console 'map sr2'). False = failed (message shown).
    fn gamesel56_open_sr2(&mut self) -> bool {
        if self.sr2.is_some() { self.frontend.enter_game(); self.frontend.sr2_mode = true; return true; }
        if crate::saves::sr2_install().is_none() {
            self.frontend.say("Saints Row 2 was not found - run Stilwater Setup again.");
            return false;
        }
        if self.player.active { self.player.toggle(&self.camera); }
        self.entities.set_showcase(None);
        crate::sfx::fe_music_off58("SR2 load"); // sr2audio58: menu music fades while SR2 loads (retail stops it on load)
        match crate::sr2_map::WalkMap::load(&mut self.renderer) {
            Ok(map) => {
                self.sr1_capture = self.captured;
                self.sr2 = Some(map);
                self.window.set_title("Stilwater | Saints Row 2");
                self.frontend.enter_game();
                self.frontend.sr2_mode = true;
                self.keys.clear();
                log::info!("gamesel56: SR2 mode started from the menu");
                true
            }
            Err(e) => {
                log::error!("gamesel56: SR2 load failed: {e:#}");
                self.frontend.say(format!("SAINTS ROW 2 FAILED: {e:#}"));
                false
            }
        }
    }

    fn gamesel56_snapshot(&self) -> Option<crate::savefile::SaveGame> {
        let map = self.sr2.as_ref()?;
        let mut look = map.player.look().map(|l| l.to_text()).unwrap_or_default();
        if crate::sr2_player::save89_on() && crate::sr2_shop87::on() { look.push_str(&format!("cash89={}\n", crate::sr2_shop87::cash87())); } // save89: the save's cash
        look.push_str(&crate::sr2_audio180::save_text()); // play180: radio stations + playlist
        look.push_str(&crate::sr2_state89::snapshot_text89()); // state89: the save's weapon inventory
        Some(Saves::for_game(Game::Sr2).sr2_snapshot(map.feet55(), map.player.facing, look, self.renderer.lighting.tod.hour))
    }

    fn gamesel56_apply(&mut self, g: &crate::savefile::SaveGame) {
        self.trainer184_reset("SR2 save loaded"); // trainer184
        let Some(map) = self.sr2.as_mut() else { return };
        if crate::sr2_teardown88::on() { crate::sr2_teardown88::teardown88(map, "save loaded"); } // load88: end the running mission (no failure screen) before the save is applied
        map.cutscene = None;
        map.creator = None;
        CREATOR_PENDING.store(false, Ordering::Relaxed);
        if crate::sr2_player::save89_on() {
            // save89: the save's own look + cash; old saves without them -> legacy global files (migration, GUESSED)
            let legacy = g.player_look.trim().is_empty();
            let look = if legacy { crate::sr2_player::legacy_look89() } else { crate::sr2_player::Sr2Look::from_text(&g.player_look) };
            log::info!("save89: save loaded: look preset {} hair '{}' {} clothes {:?} (from {}), cash {:?}", look.preset, look.hair, look.clothes.len(), look.clothes, if legacy { "legacy sr2_player.txt" } else { "the save" }, crate::sr2_player::cash_from_text89(&g.player_look));
            map.player.set_look(look);
            crate::sr2_shop87::restore_cash89(crate::sr2_player::cash_from_text89(&g.player_look));
        } else if !g.player_look.is_empty() {
            map.player.set_look(crate::sr2_player::Sr2Look::from_text(&g.player_look));
        }
        crate::sr2_audio180::load_text(&g.player_look); // play180
        crate::sr2_state89::apply89(&g.player_look); // state89: the save's weapon inventory
        let [x, y, z] = g.player.position;
        map.place55(&mut self.renderer, glam::Vec3::new(x, y, z), g.player.yaw);
        if crate::sr2fix57::on("STILWATER_SAVE57") { map.set_hour57(&mut self.renderer, g.time_of_day_minutes as f32 / 60.0); crate::sr2fix57::set_missions57(g.missions.clone()); log::info!("sr2fix57: SR2 save: hour {:.2} restored, {} mission records", g.time_of_day_minutes as f32 / 60.0, g.missions.len()); } // sr2fix57: SAVE57
        crate::sr2_state89::loaded90(glam::Vec3::new(x, y, z)); // state90: no mission auto start from the start marker the save stands in
        crate::sr2_teardown88::save_tod88(); // load88: keep this hour when the main menu closes
        log::info!("gamesel56: SR2 save applied: feet {:?} facing {:.2} look {} chars", g.player.position, g.player.yaw, g.player_look.len());
    }

    /// SR2-mode key (before the SR2 map). True = used.
    pub(super) fn gamesel56_key(&mut self, code: KeyCode, pressed: bool, repeat: bool) -> bool {
        if !crate::saves::gamesel_on() || !self.frontend.sr2_mode { return false; }
        if self.gamesel56_paused() {
            if crate::sr2_audio180::key(code, pressed, repeat) { self.keys.clear(); return true; } // play180: retail AUDIO tab
            if !repeat && crate::sr2_map64::pause_key98(code, pressed) { self.keys.clear(); return true; } // map98: SR2 pause MAP tab (pan / filter / waypoint)
            if pressed {
                if let Some(k) = crate::frontend::MenuKey::from_key(code) {
                    crate::sfx::menu_key(k);
                    let a = self.frontend.key(k);
                    let packs = self.cs_packs.clone();
                    self.menu_action(a, packs.as_deref());
                }
            }
            self.keys.clear();
            return true;
        }
        let Some(map) = self.sr2.as_mut() else { return false };
        if !pressed || repeat || map.creator.is_some() { return false; }
        if let Some(cs) = map.cutscene.as_mut() {
            // Esc / Enter / Space skip the SR2 cutscene (sr2_cutscene finishes and gives control back)
            if matches!(code, KeyCode::Escape | KeyCode::Enter | KeyCode::Space) { cs.done = true; log::info!("gamesel56: cutscene {} skipped", cs.name); return true; }
            return false;
        }
        if crate::sr2_hud59::modal67() { let _ = map.key(code); return true; } // ui67: blocking prompt: its own keys only, Esc never opens the pause menu
        if crate::sr2_store89::open89() { let _ = map.key(code); return true; } // store89: retail store screen: its own keys (Esc = store back/exit), no pause menu
        if crate::sr2_shop87::store90_on() && crate::sr2_shop87::modal87() { let _ = map.key(code); return true; } // store90: shop87 / next67 list menu open: its keys (Esc = close), no pause menu
        if crate::sr2_hud59::ui62_open() != 0 && map.hud60.key(code) { return true; } // ui62: retail tutorial popup / completion screen take Esc first
        if crate::sr2_map64::is_open() && !crate::sr2_map64::pan_key98(code) && map.key(code) { return true; } // map98: pan / zoom keys go on to the held set (map64 swallowed them -> map could not move) // map64: the open SR2 pause map takes Esc (close)
        match code {
            KeyCode::Escape => {
                self.set_capture(false);
                self.frontend.pause();
                self.keys.clear();
                true
            }
            KeyCode::F5 => {
                let saves = Saves::for_game(Game::Sr2);
                match self.gamesel56_snapshot().map(|g| saves.save_quick(&g)) {
                    Some(Ok(p)) => { log::info!("gamesel56: SR2 quicksave {}", p.display()); say("Quicksaved") }
                    Some(Err(e)) => say(format!("Quicksave failed: {e:#}")),
                    None => {}
                }
                true
            }
            KeyCode::F8 => {
                match Saves::for_game(Game::Sr2).load_quick() {
                    Ok(g) => { self.gamesel56_apply(&g); say("Quickloaded"); }
                    Err(e) => say(format!("No quicksave: {e:#}")),
                }
                true
            }
            _ => false,
        }
    }

    /// QA: STILWATER_GAMESEL56_QA="t:key ..." (keys up down left right ok back esc f2 f5 f8 log), clock
    /// from the first main-menu frame; keys take the real paths (frontend / SR2 key hook / SR2 map).
    pub(super) fn gamesel56_qa(&mut self, dt: f32) {
        static QA: Mutex<Option<(f32, Vec<(f32, String)>)>> = Mutex::new(None);
        let due: Vec<String> = {
            let mut g = QA.lock().unwrap_or_else(|e| e.into_inner());
            let q = g.get_or_insert_with(|| (0.0, menu88_qa_env().split_whitespace() // menu88: + exit watchdog
                .filter_map(|e| e.split_once(':')).filter_map(|(t, k)| Some((t.parse::<f32>().ok()?, k.to_ascii_lowercase()))).collect()));
            if q.1.is_empty() || (self.sr2.is_none() && (self.frontend.booting() || self.frontend.screen == crate::frontend::Screen::Legal)) { return; }
            q.0 += dt.max(0.0);
            let now = q.0;
            let (d, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut q.1).into_iter().partition(|(t, _)| *t <= now);
            q.1 = rest;
            d.into_iter().map(|(_, k)| k).collect()
        };
        for k in due {
            let code = match k.as_str() {
                "up" => KeyCode::ArrowUp, "down" => KeyCode::ArrowDown, "left" => KeyCode::ArrowLeft, "right" => KeyCode::ArrowRight,
                "ok" => KeyCode::Enter, "back" | "esc" => KeyCode::Escape, "f2" => KeyCode::F2, "f5" => KeyCode::F5, "f8" => KeyCode::F8, "pl" => KeyCode::KeyQ, "pr" => KeyCode::KeyE, // fxmenu64: page keys (VISUALS tabs / pause tabs)
                "x" => KeyCode::KeyX, "pgup" => KeyCode::PageUp, "pgdn" => KeyCode::PageDown, // play180
                "dot" => KeyCode::Period, "comma" => KeyCode::Comma, // radio181
                "m" => KeyCode::KeyM, // map98: M through the real key path
                _ => {
                    let feet = self.sr2.as_ref().map(|m| m.feet55());
                    let names: Vec<String> = crate::frontend::list_saves(&Saves::for_game(Game::Sr2)).into_iter().map(|e| e.name).collect();
                    let names1: Vec<String> = crate::frontend::list_saves(&self.saves).into_iter().map(|e| e.name).collect();
                    if let Some(h) = k.strip_prefix("hold=").or_else(|| k.strip_prefix("release=")) { // map98: hold a key like the user (app.rs path: gamesel56_key, else the held set)
                        let (n, d) = h.split_once('*').map_or((h, 0.0), |(n, d)| (n, d.parse::<f32>().unwrap_or(1.0)));
                        let code = match n { "w" => KeyCode::KeyW, "a" => KeyCode::KeyA, "s" => KeyCode::KeyS, "d" => KeyCode::KeyD, "q" => KeyCode::KeyQ, "e" => KeyCode::KeyE, "up" => KeyCode::ArrowUp, "down" => KeyCode::ArrowDown, _ => continue };
                        if k.starts_with("hold=") {
                            if !self.gamesel56_key(code, true, false) { self.keys.insert(code); }
                            if let Some(q) = QA.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { let t = q.0 + d; q.1.push((t, format!("release={n}"))); }
                        } else { let _ = self.gamesel56_key(code, false, false); self.keys.remove(&code); }
                        log::info!("map98 QA {k}");
                        continue;
                    }
                    if let Some(v) = k.strip_prefix("mouse98=") && let Some((a, b)) = v.split_once(',') { // hud99 QA: same test as the app.rs DeviceEvent::MouseMotion line (captured && mouse98, else camera)
                        let (dx, dy) = (a.parse::<f32>().unwrap_or(0.0), b.parse::<f32>().unwrap_or(0.0));
                        let used = self.captured && crate::sr2_map64::mouse98(dx, dy, false);
                        if !used && self.captured { self.sr2_mouse84(dx as f64, dy as f64); }
                        log::info!("hud99 QA {k}: captured {} map open {} -> map pan {used}", self.captured, crate::sr2_map64::is_open());
                        continue;
                    }
                    if let Some(v) = k.strip_prefix("drag=") && let Some((a, b)) = v.split_once(',') { // map98c QA: LMB drag through the real frontend mouse path
                        let (dx, dy) = (a.parse::<f32>().unwrap_or(0.0), b.parse::<f32>().unwrap_or(0.0));
                        self.frontend.mouse_move(640.0, 400.0); let _ = self.frontend.click();
                        self.frontend.mouse_move(640.0 + dx * 0.5, 400.0 + dy * 0.5); self.frontend.mouse_move(640.0 + dx, 400.0 + dy); self.frontend.mouse_up();
                        log::info!("map98c QA {k}");
                        continue;
                    }
                    if k == "exit" { log::info!("menu88 QA exit: screen {:?} sr2 {}", self.frontend.screen, self.sr2.is_some()); self.flow_done = true; continue; } // menu88: clean exit on the presented (not offscreen) path
                    if let Some(sub) = k.strip_prefix("goto67=") { // save89 QA: stand at a next67 clothing cashier (e.g. goto67=slop)
                        let p = crate::sr2_store67::cashier89(sub);
                        log::info!("save89 QA goto67 {sub}: {p:?}");
                        if let (Some(p), Some(m)) = (p, self.sr2.as_mut()) { let f = m.player.facing; m.place55(&mut self.renderer, p + glam::Vec3::Y * 0.1, f); }
                        continue;
                    }
                    if k == "e" { if let Some(m) = self.sr2.as_mut() { let used = m.key(KeyCode::KeyE); log::info!("save89 QA key E used {used}"); } continue; } // save89 QA
                    if k == "look" { // save89 QA: the running game's look + cash
                        let l = self.sr2.as_ref().and_then(|m| m.player.look().cloned());
                        log::info!("save89 QA look: preset {:?} body gender {:?} clothes {:?} cash {} | current89 same {}", l.as_ref().map(|l| l.preset.clone()), l.as_ref().and_then(|l| l.sliders.iter().find(|x| x.0 == "body gender").map(|x| x.1)), l.as_ref().map(|l| l.clothes.clone()), crate::sr2_shop87::cash87(), crate::sr2_player::current89() == l);
                        continue;
                    }
                    if crate::sr2_state89::qa90(&k, self.sr2.as_ref(), self.renderer.lighting.tod.hour) { continue; } // state90 QA: state / wanted=N
                    if crate::sr2_tat90::qa90(&k, self.sr2.as_mut()) { continue; } // tat90 QA: tat90= / tat90strip= / tat90face=
                    if k == "shot" { crate::fps70::request_shot(); log::info!("menu88 QA shot: screen {:?} sr2 {}", self.frontend.screen, self.sr2.is_some()); continue; } // menu88
                    log::info!("gamesel56 QA log: screen {:?} sr2_mode {} sr2 {} feet {feet:?} creator {} cutscene {} | sr2 saves {names:?} | sr1 saves {names1:?} | menu list {:?}",
                        self.frontend.screen, self.frontend.sr2_mode, self.sr2.is_some(), self.sr2.as_ref().is_some_and(|m| m.creator.is_some()), self.sr2.as_ref().is_some_and(|m| m.cutscene.is_some()),
                        self.frontend.saves_for_menu(&self.saves).into_iter().map(|e| e.name).collect::<Vec<_>>());
                    continue;
                }
            };
            log::info!("gamesel56 QA key {k}: screen {:?} sr2 {}", self.frontend.screen, self.sr2.is_some());
            if self.sr2.is_some() {
                if !self.gamesel56_key(code, true, false) && let Some(m) = self.sr2.as_mut() { m.key(code); }
                crate::sr2_audio180::key(code, false, false); // play180: a QA press is a tap
            } else if let Some(mk) = crate::frontend::MenuKey::from_key(code) {
                if code == KeyCode::Escape && !self.frontend.open() { self.frontend.pause(); continue; }
                let a = self.frontend.key(mk);
                let packs = self.cs_packs.clone();
                if self.menu_action(a, packs.as_deref()) { log::info!("theme189 QA: the menu quits the game"); self.flow_done = true; }
            }
        }
    }

    /// Each SR2 frame: mark any SR2 start as an SR2 game, open the creator after the intro,
    /// draw the pause menu / toast. Call before the overlay is set.
    pub(super) fn gamesel56_ui(&mut self, quads: &mut Vec<sr_ui::UiQuad>, dt: f32) {
        if !crate::saves::gamesel_on() { return; }
        self.gamesel56_qa(dt);
        { // hud99: open M map grabs the mouse once per opening (app.rs mouse98 pans only while captured; uncaptured after load / pause / cutscene until a click)
            static GRAB99: AtomicBool = AtomicBool::new(false);
            let m = self.sr2.is_some() && crate::sr2_map64::m_open99() && crate::sr2_map64::hud99();
            if !m { GRAB99.store(false, Ordering::Relaxed); }
            else if !GRAB99.swap(true, Ordering::Relaxed) && !self.captured && !self.console.open && !self.gamesel56_paused() { self.capture84("M map open (hud99)"); }
        }
        let Some(map) = self.sr2.as_mut() else {
            self.frontend.sr2_mode = false;
            return;
        };
        if !self.frontend.sr2_mode {
            // console 'map sr2' / STILWATER_SR2_MAP=1: an SR2 game too (pause + SR2 saves)
            self.frontend.enter_game();
            self.frontend.sr2_mode = true;
        }
        static QA58: AtomicBool = AtomicBool::new(false); // sr2creator58: QA = the new-game flow on STILWATER_SR2_MAP=1
        if std::env::var("STILWATER_SR2PCR58_QA").is_ok_and(|v| v.trim() == "1") && !QA58.swap(true, Ordering::Relaxed) {
            if let Some(n) = crate::sr2creator58::intro() { map.play_cutscene(&n); }
            CREATOR_PENDING.store(true, Ordering::Relaxed);
        }
        if CREATOR_PENDING.load(Ordering::Relaxed) && map.cutscene.is_none() && map.creator.is_none() {
            CREATOR_PENDING.store(false, Ordering::Relaxed);
            if crate::sr2creator58::on() { map.creator_ward58(&mut self.renderer); } else { map.key(KeyCode::F2); } // sr2creator58
            log::info!("gamesel56: SR2 creator opened (new game)");
        }
        self.frontend.tick(dt);
        let (w, h) = self.renderer.size();
        let tab98 = self.frontend.sr2_map_tab98(); // map98: SR2 pause MAP tab = the retail pause_map screen under the tab strip
        crate::sr2_map64::set_pause98(tab98);
        if tab98 { crate::sr2_map64::pause_tick98(dt); map.hud60.draw_pause98(&mut self.renderer, quads, w as f32, h as f32); }
        let tab180 = self.frontend.sr2_audio_tab180().map(|t| (t, self.frontend.options.music)); // play180: AUDIO tab = the retail screen, its own strip
        let audio180 = tab180.is_some();
        match crate::sr2_audio180::tick(tab180, dt, &mut self.renderer, quads, w as f32, h as f32) {
            crate::sr2_audio180::Out::Stay => {}
            crate::sr2_audio180::Out::Tab(n) => self.frontend.sr2_pick_tab180(n),
            crate::sr2_audio180::Out::Closed => { let a = self.frontend.key(crate::frontend::MenuKey::Start); let packs = self.cs_packs.clone(); self.menu_action(a, packs.as_deref()); }
        }
        if audio180 {
        } else if self.frontend.open() {
            quads.extend(self.frontend.quads(self.hud.hud.font_big.as_ref(), w, h));
        } else if let Some(font) = self.hud.hud.font_debug.as_ref().or(self.hud.hud.font_big.as_ref()) {
            if let Some(m) = crate::sr2_door61::take_msg63() { *TOAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((m, 1.5)); } // door63: 'Locked'
            let mut t = TOAST.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((m, left)) = t.as_mut() {
                sr_ui::text(quads, font, m, w as f32 * 0.5, h as f32 - 80.0, 20.0, [1.0; 4], sr_ui::Align::Center);
                *left -= dt;
                if *left <= 0.0 { *t = None; }
            }
        }
    }
}

/// menu88: STILWATER_GAMESEL56_QA; a script with an 'exit' key also gets a 300 s watchdog (runs on the presented path,
/// without QA_LIVE's offscreen renderer, so menu frame pacing is the user's).
fn menu88_qa_env() -> String {
    let v = std::env::var("STILWATER_GAMESEL56_QA").unwrap_or_default();
    if v.split_whitespace().any(|e| e.ends_with(":exit")) {
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(300));
            log::error!("menu88 QA: watchdog exit");
            crate::exit147(5);
        });
    }
    v
}
