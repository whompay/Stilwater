// SPDX-License-Identifier: Apache-2.0
//! load88: shared SR2 game-state teardown (owner load88, session 88; menu88 calls it from quit-to-main-menu).
//! User s88: "I reloaded a save while playing and ... it loaded it and a failed mission screen showed up."
//! Cause: the SR2 in-game load (pause > SAVE/LOAD > Load Game, F8 quickload; gamesel56_apply) only cleared the
//! cutscene + creator and teleported the player: the running mission script (map.mission) kept running at the new
//! spot, its Lua monitors (abandoned homie / left area / ...) then called mission_end_failure -> retail failure screen.
//! The HUD's mission-end / failure-screen state (sr2_hud59 thread-locals END62 / FAIL67, completion + tutorial docs)
//! also survives a map drop (quit to main menu -> load).
//! RETAIL (GUESSED from retail play, the load path lives in the exe): loading a save ends the current mission with no
//! failure screen, no mission sounds, no mission UI; the world restarts from the save.
//! STILWATER_LOAD88=0 = old (no teardown).

use crate::sr2_map::WalkMap;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LOAD88").map_or(true, |v| v.trim() != "0"))
}

/// load88: end everything mission / script / cutscene related on `map` WITHOUT running any failure path
/// (no mission_end_failure, no completion screen, no retry). Call before applying a save (in-game load) and
/// before dropping the map (quit to main menu). `why` goes to the log.
pub(crate) fn teardown88(map: &mut WalkMap, why: &str) {
    crate::sr2_state89::world_reset89(why); // state89: notoriety / weapons / mission world thread-locals
    if !on() { return; }
    let name = map.mission.as_ref().map(|m| m.io.borrow().mission_name.clone());
    if let Some(n) = name.as_ref() && !n.is_empty() {
        // retail <mission>_cleanup: temporary mission weapons go (same hook as a mission end, result = not a success)
        crate::sr2_weap75::mission_end85(Some((n.clone(), Some(false))));
    }
    map.mission = None;
    map.cutscene = None;
    map.creator = None;
    map.hud60.teardown88();
    map.traffic77.drop_ride88();
    crate::sr2_combat::reset();
    crate::sr2_gun70::clear71();
    crate::sr2_audio67::reset69(why); // every SR2 sound / emitter (mission loops, voices, sirens)
    crate::sr2_amb87::reset87(); // ambience beds were stopped too -> replay on the next frame
    reset_globals88();
    log::info!("load88: teardown ({why}): mission {:?} ended without failure, cutscene/creator/mission UI cleared", name);
}

/// load88: SR2 state kept in thread-locals / statics that outlives the WalkMap (mission-end + failure-screen requests,
/// story64 marker cooldown, creator hold). Safe to call with no map.
pub(crate) fn reset_globals88() {
    if !on() { return; }
    SAVE_TOD88.store(false, std::sync::atomic::Ordering::Relaxed);
    crate::sr2_hud59::reset_globals88();
    crate::sr2_story64::reset88();
    crate::sr2_mission::creator_hold58(false);
}

/// load88: an SR2 save's time of day was just applied (gamesel56_apply). app.rs menu6_backdrop must not put the SR1
/// menu clock (SR1 time_of_day table) back over it when the main menu closes (main menu > LOAD GAME showed night /
/// a sepia SR1 grade instead of the save's hour - job 11322 c1_02.jpg, 11321 b3_10.jpg).
static SAVE_TOD88: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn save_tod88() { if on() { SAVE_TOD88.store(true, std::sync::atomic::Ordering::Relaxed); } }
pub(crate) fn take_save_tod88() -> bool { on() && SAVE_TOD88.swap(false, std::sync::atomic::Ordering::Relaxed) }
