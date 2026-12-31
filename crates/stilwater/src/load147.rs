// SPDX-License-Identifier: Apache-2.0
//! perf147 LODWAIT147 (#255 USER s146: 'far LOD buildings shown for a few seconds after loading + in the player creator
//! background'): after a save load / new game without intro / opening the creator, the screen stays black (creator: its
//! UI stays drawn on black) until the world streamer has the detail ring around the camera resident (World::settled +
//! plan made at this position), max 10 s (GUESSED), then fades in over 0.3 s. While it holds, chunk uploads get the
//! creator123 16 ms budget. STILWATER_LODWAIT147=0 = old (no hold).

use std::sync::Mutex;
use std::time::Instant;

const TIMEOUT: f32 = 10.0; // GUESSED: never hide the game longer than this
const FADE: f32 = 0.3;
const MIN_HOLD: f32 = 0.25; // the streamer replans >= 250 ms after a teleport

struct State {
    kind: &'static str,
    t0: Instant,
    done: Option<Instant>,
}

static S: Mutex<Option<State>> = Mutex::new(None);
static CREATOR: Mutex<bool> = Mutex::new(false);

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LODWAIT147").map_or(true, |v| v.trim() != "0"))
}

/// Start holding (save load, new game without intro).
pub fn arm(kind: &'static str) {
    if !on() {
        return;
    }
    log::info!("load147: hold armed ({kind})");
    *S.lock().unwrap_or_else(|e| e.into_inner()) = Some(State { kind, t0: Instant::now(), done: None });
}

/// coord148 PRELOAD148: stream the creator spot while the menu movie hides the world (STILWATER_PRELOAD148=0 = old).
pub fn preload148_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PRELOAD148").map_or(true, |v| v.trim() != "0"))
}

/// coord148 CREATORHOLD148 (USER s148: 'NO black screen in the creator'): the creator no longer black-holds; the world is
/// preloaded behind the menu movie instead. STILWATER_CREATORHOLD148=1 = s147 black hold.
fn creator_hold148() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CREATORHOLD148").is_ok_and(|v| v.trim() == "1"))
}

/// Arms on the frame the creator screen opens.
pub fn creator_screen(open: bool) {
    let mut c = CREATOR.lock().unwrap_or_else(|e| e.into_inner());
    if open && !*c && creator_hold148() {
        drop(c);
        arm("creator");
        c = CREATOR.lock().unwrap_or_else(|e| e.into_inner());
    }
    *c = open;
}

/// True while holding (give the streamer the big upload budget).
pub fn holding() -> bool {
    S.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| s.done.is_none())
}

/// Per frame after world.update: `ready` = the detail ring at the camera is resident. Returns the black overlay alpha
/// (1 while holding, fading to 0), None when nothing is held.
pub fn frame(ready: bool) -> Option<f32> {
    let mut g = S.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.as_mut()?;
    let held = s.t0.elapsed().as_secs_f32();
    match s.done {
        None => {
            let timeout = held >= TIMEOUT;
            if (ready && held >= MIN_HOLD) || timeout {
                log::info!("load147: {} hold released after {held:.2} s ({})", s.kind, if timeout { "TIMEOUT" } else { "detail ring resident" });
                s.done = Some(Instant::now());
            }
            Some(1.0)
        }
        Some(d) => {
            let a = 1.0 - d.elapsed().as_secs_f32() / FADE;
            if a <= 0.0 {
                *g = None;
                None
            } else {
                Some(a)
            }
        }
    }
}
