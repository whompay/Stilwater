//! dup80 (s80): retail mission spawning switches for SR2 ambient traffic (STILWATER_DUP80, =0 old).
//!
//! USER BUG s80: a line of identical sedans parked nose to tail up the tss01 prison road behind the courtyard police cars.
//! ROOT CAUSE: retail tss01_start (tss01.lua:500) calls spawning_vehicles(false) ("Turn spawning off") and only
//! tss01_cleanup (tss01.lua:1110) turns it back on. Our sr2 mission host had spawning_vehicles as a logged stub, so
//! traffic77 kept spawning ambient cars on the prison island lanes; they drove into the courtyard roadblock (v002 v003 v009)
//! and queued / stuck there, and new ones kept spawning behind them.
//! FIX: the native stores the mission's state in Io.spawn_cars80; traffic77 asks cars_on() each frame: while the running
//! mission has vehicle spawning off -> no new ambient cars, and ambient cars the player is not driving are removed
//! (retail: the call is made at mission start behind the fade/intro, nothing ambient exists yet - removal GUESSED).
//! No mission / mission ended -> spawning on (retail cleanup turns it back on).

use crate::sr2_mission::Io;
use std::cell::RefCell;
use std::rc::Rc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DUP80").map_or(true, |v| v.trim() != "0"))
}

/// may ambient traffic spawn now? (false while the running mission called spawning_vehicles(false))
pub(crate) fn cars_on(io: Option<&Rc<RefCell<Io>>>) -> bool {
    if !on() { return true; }
    let Some(io) = io else { return true };
    let Ok(s) = io.try_borrow() else { return true };
    s.ended.is_none() && s.spawn_cars80 != Some(false)
}

/// QA only: STILWATER_DUP80_EYE="secs:ex;ey;ez;lx;ly;lz|secs:..." fixed camera (engine coords) from `secs` after the first call.
pub(crate) fn qa_eye() -> Option<(glam::Vec3, glam::Vec3)> {
    static SPEC: std::sync::OnceLock<Vec<(f32, glam::Vec3, glam::Vec3)>> = std::sync::OnceLock::new();
    let spec = SPEC.get_or_init(|| std::env::var("STILWATER_DUP80_EYE").unwrap_or_default().split('|').filter_map(|e| {
        let (t, r) = e.split_once(':')?;
        let f: Vec<f32> = r.split(';').filter_map(|x| x.trim().parse().ok()).collect();
        (f.len() == 6).then(|| Some((t.trim().parse().ok()?, glam::Vec3::new(f[0], f[1], f[2]), glam::Vec3::new(f[3], f[4], f[5])))).flatten()
    }).collect());
    if spec.is_empty() { return None; }
    static T0: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let t = T0.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
    spec.iter().filter(|x| x.0 <= t).last().map(|x| (x.1, x.2))
}

static NOW80: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
/// sr2_map sets this once per frame before traffic77 runs (cars_on of the current mission)
pub(crate) fn set80(on: bool) {
    let was = NOW80.swap(on, std::sync::atomic::Ordering::Relaxed);
    if was != on { log::info!("dup80: ambient vehicle spawning {} (mission spawning_vehicles)", if on { "ON" } else { "OFF -> no traffic77 spawns, ambient cars removed" }); }
}
/// traffic77: may ambient cars exist / spawn this frame?
pub(crate) fn now80() -> bool { NOW80.load(std::sync::atomic::Ordering::Relaxed) }
