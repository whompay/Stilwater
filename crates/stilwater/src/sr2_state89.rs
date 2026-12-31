// SPDX-License-Identifier: Apache-2.0
//! state89 (session 89): world state that leaked across NEW GAME / LOAD GAME / quit to main menu.
//! STILWATER_STATE89 (default ON, =0 old).
//! 1. NEW GAME via the main menu: WalkMap::load samples the SR2 time of day at whatever hour the renderer had (the SR1 menu
//!    backdrop's MENU_HOUR 20:00), then app.rs menu6_backdrop put the SR1 menu clock back with look::set_time = the SR1
//!    time_of_day table over the SR2 lighting when the menu closed (load88 skipped this only right after a save load).
//!    Now: while an SR2 game runs the SR1 clock is never applied to the renderer (the SR1 hour is still restored to
//!    look.hour for SR1 mode), and NEW GAME sets the SR2 clock explicitly (NEW_GAME_HOUR89) with the SR2 table.
//! 2. Police notoriety (sr2_esc67 thread-local, incl. the mission's notoriety_set_min/max clamps + sirens) is reset on every
//!    save load, quit to main menu and new game.
//! 3. Player weapon inventory (sr2_weap75 thread-local) belongs to the game: cleared on NEW GAME / quit to menu, written into
//!    the SR2 save (look block lines weap89v/weap89/ammo89) and restored on load; saves without the block keep the old behaviour.
//! 4. Mission-scoped thread-locals that outlived the mission on a load (tss03 destroyed shanties, civ67 mission civilians,
//!    crew81 riders) are reset with the mission teardown.
//! RETAIL truth: SR2 rebuilds the world from the save on load and starts a new game clean; exact values below are GUESSED
//! where marked (the load path is in the exe, not in the lua/xtbl data).

/// STILWATER_STATE89=0 = old behaviour.
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STATE89").map_or(true, |v| v.trim() != "0"))
}

/// NEW GAME clock (hours). GUESSED: 20:00 = the hour the SR2 new game already started at on the user path (the menu
/// backdrop hour that WalkMap::load sampled; light86e tuned the TSSP01-01 intro grade against it). tss01.lua then sets its
/// own retail set_time_of_day(3,0). STILWATER_STATE89_HOUR overrides (QA).
pub(crate) fn new_game_hour89() -> f32 { if crate::envc146::on() { static C146: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); return *C146.get_or_init(new_game_hour89_raw146); } new_game_hour89_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn new_game_hour89_raw146() -> f32 {
    std::env::var("STILWATER_STATE89_HOUR").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(20.0)
}

/// app.rs menu6_backdrop: true = do not apply the SR1 menu clock (SR1 time_of_day table) to the renderer, an SR2 game owns it.
pub(crate) fn keep_sr2_clock89(sr2_running: bool, hour: f32) -> bool {
    if !(on() && sr2_running) { return false; }
    log::info!("state89: menu closed over the SR2 game - SR1 clock {hour:.2} not applied to the SR2 lighting");
    true
}

/// sr2_teardown88::teardown88 (save load + quit to main menu): reset the world state that is not part of the WalkMap.
pub(crate) fn world_reset89(why: &str) {
    if !on() { return; }
    crate::sr2_esc67::reset89(why);
    crate::sr2_tss69::reset89();
    crate::sr2_civ67::reset();
    crate::sr2_crew81::reset81();
    if why.contains("main menu") { crate::sr2_weap75::reset89(); } // the next game (new / loaded) brings its own inventory
    log::info!("state89: world reset ({why}): notoriety, mission world state{}", if why.contains("main menu") { ", weapons" } else { "" });
}

/// gamesel56 StartSr2 (NEW GAME > SAINTS ROW 2), after the map exists: clean world + the new-game SR2 clock.
pub(crate) fn new_game89(map: &mut crate::sr2_map::WalkMap, renderer: &mut sr_render::Renderer) {
    if !on() { return; }
    crate::sr2_esc67::reset89("new game");
    crate::sr2_tss69::reset89();
    crate::sr2_civ67::reset();
    crate::sr2_crew81::reset81();
    crate::sr2_weap75::reset89();
    crate::sr2_audio180::load_text(""); // play180: all stations on, empty playlist
    let h = new_game_hour89();
    map.set_hour57(renderer, h);
    log::info!("state89: new game -> SR2 clock {h:.2} (SR2 time_of_day table), notoriety 0, no weapons");
}

/// gamesel56_snapshot: text appended to the save's look block (weapon inventory).
pub(crate) fn snapshot_text89() -> String { if on() { crate::sr2_weap75::snapshot89() } else { String::new() } }

/// gamesel56_apply: a save's own state on top of the teardown (weapon inventory when the save has it).
pub(crate) fn apply89(look_text: &str) {
    if !on() { return; }
    let had = crate::sr2_weap75::restore89(look_text);
    if !had && on90() { crate::sr2_weap75::reset89(); log::info!("state90: save has no weapon block (older save) - empty inventory (not the previous game's guns)"); return; } // state90
    if !had { log::info!("state89: save has no weapon block (older save) - inventory kept"); }
}

// ------------------------------------------------------------------------------------------------
// state90 (session 90): STILWATER_STATE90 (default ON, =0 = state89 behaviour).
// 1. A save made while standing in a mission start marker (e.g. the tss01 start spot in the prison ward right after the
//    creator) restarted that mission + its intro cutscene (TSSP01-01) the first frame after the load (story64 auto start on
//    entering a marker). Now the marker the player stands in right after a load is held (story64 cooldown) until the player
//    leaves it (> 6 m) and walks back in - the same rule story64 already uses after a finished mission. GUESSED: retail never
//    saves inside a start marker (no saving before tss01 / in missions), so there is no retail load behaviour to copy.
// 2. A save without the weap89 block (older save) now loads with an empty inventory instead of keeping the guns of the game
//    that was running before the load.

/// STILWATER_STATE90=0 = state89 behaviour.
pub(crate) fn on90() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STATE90").map_or(true, |v| v.trim() != "0"))
}

/// gamesel56_apply, after the save's position + mission records are applied: hold the start marker under the player.
pub(crate) fn loaded90(feet: glam::Vec3) {
    if !on90() { return; }
    match crate::sr2_story64::hold90(feet) {
        Some((id, d)) => log::info!("state90: save loaded inside the {id} start marker ({d:.1} m) - not started until the player leaves it and walks back in"),
        None => log::info!("state90: save loaded, no mission start marker under the player"),
    }
}

/// QA verbs for STILWATER_GAMESEL56_QA (state90): 'state' = log clock / notoriety / weapons / mission,
/// 'wanted=N' = police notoriety level N (as if the player earned it). True = handled.
pub(crate) fn qa90(k: &str, map: Option<&crate::sr2_map::WalkMap>, hour: f32) -> bool {
    if let Some(v) = k.strip_prefix("wanted=") {
        let l = v.trim().parse::<usize>().unwrap_or(0);
        crate::sr2_esc67::qa_level90(l);
        log::info!("state90 QA: notoriety set to level {l}");
        return true;
    }
    if k != "state" { return false; }
    let w = crate::sr2_weap75::snapshot89().replace('\n', " ");
    let m = map.and_then(|m| m.mission.as_ref().map(|x| x.io.borrow().mission_name.clone()));
    log::info!("state90 QA state: renderer tod hour {hour:.2} | police {:?} | weapons [{}] | mission {m:?} | creator {} cutscene {}", crate::sr2_esc67::hud_police(), w.trim(),
        map.is_some_and(|m| m.creator.is_some()), map.and_then(|m| m.cutscene.as_ref().map(|c| c.name.clone())).unwrap_or_default());
    true
}

