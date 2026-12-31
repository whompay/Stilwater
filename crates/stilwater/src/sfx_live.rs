// SPDX-License-Identifier: Apache-2.0
//! audio14: `--audio-live`: a scripted check of the game audio inside the real
//! windowed App (real device, real frame loop, uncapped). Use with
//! `--no-menu --walk --audio-live`. Once gameplay is live it waits for the
//! streaming to settle, then gets into a car (F, spawning one if needed),
//! accelerates (W), honks (Q), does a handbrake turn (W+A+Space) for the skid,
//! drives on, gets out and walks/runs; then quits. The 1 s `audio12:` stats
//! lines in the log show what was heard (bus peaks, engine rpm/layers).
//! All timing is real time (dt), never per frame.

use std::cell::RefCell;
use std::collections::HashSet;
use winit::keyboard::KeyCode;

pub fn enabled() -> bool { std::env::args().any(|a| a == "--audio-live") }

#[derive(Default)]
struct Live { t: f32, settle: f32, toggles: u32, started: bool, logged: i32, stuck: f32, rev_until: f32, fly: f32, walk_on: u32 }

thread_local! { static LIVE: RefCell<Live> = RefCell::new(Live::default()); }

const SETTLE: f32 = 8.0;
const END: f32 = 24.0;
const MANAGED: [KeyCode; 7] = [KeyCode::KeyW, KeyCode::KeyS, KeyCode::KeyA, KeyCode::KeyD, KeyCode::Space, KeyCode::KeyQ, KeyCode::ShiftLeft];

/// Scripted keys at script time `t` (seconds after the settle wait).
fn keys_at(t: f32) -> &'static [KeyCode] {
    use KeyCode::*;
    match t {
        t if t < 1.0 => &[],
        t if t < 4.0 => &[KeyW],
        t if t < 5.0 => &[KeyW, KeyQ],
        t if t < 8.0 => &[KeyW],
        t if t < 10.0 => &[KeyW, KeyA, Space],
        t if t < 12.0 => &[],
        t if t < 16.0 => &[KeyW, KeyD],
        t if t < 17.0 => &[],
        t if t < 19.5 => &[KeyW],
        t if t < 23.0 => &[KeyW, ShiftLeft],
        _ => &[],
    }
}

/// Called once per frame before the player/drive update. `live` = gameplay with
/// control (no menu, no cutscene, player active). Returns true when the test is over.
pub fn frame(dt: f32, blocked: bool, keys: &mut HashSet<KeyCode>, drive: &mut crate::drive::Drive, player: &mut crate::player::Player, camera: &sr_render::FlyCamera) -> bool {
    if !enabled() { return false; }
    let driving = drive.driving();
    let speed = drive.car_state(player.physics()).map(|c| c.1);
    let live = !blocked && player.active;
    // the App starts in fly mode: switch to walk mode (V) once the game is up
    if !blocked && !player.active && LIVE.with(|c| { let mut l = c.borrow_mut(); l.fly += dt; l.fly > 3.0 && l.toggles == 0 && l.walk_on < 3 }) {
        player.toggle(camera);
        LIVE.with(|c| { let mut l = c.borrow_mut(); l.walk_on += 1; l.fly = 0.0; });
        log::info!("audio14: audio-live: walk mode on (active={})", player.active);
    }
    LIVE.with(|c| {
        let mut l = c.borrow_mut();
        if !l.started {
            l.started = true;
            std::thread::spawn(|| { std::thread::sleep(std::time::Duration::from_secs(170)); log::error!("audio14: audio-live watchdog, exiting"); crate::exit147(4); });
        }
        if !live { return false; }
        if l.settle < SETTLE { l.settle += dt; return false; }
        l.t += dt;
        let t = l.t;
        // get in at 0.2 s (retry once at 0.8 s), out at 16.5 s
        let want_in = t < 16.5;
        if (t > 0.2 && l.toggles == 0) || (t > 0.8 && l.toggles == 1 && !driving) || (t > 16.5 && driving && l.toggles < 4) {
            if want_in != driving { drive.request_toggle(); l.toggles += 1; log::info!("audio14: audio-live t={t:.1} toggle car (driving={driving})"); }
        }
        // radio: next station at 6 s and 13 s (real key events don't exist here)
        if driving && ((t - dt) < 6.0 && t >= 6.0 || (t - dt) < 13.0 && t >= 13.0) { crate::sfx::radio_key(true); log::info!("audio14: audio-live t={t:.1} radio next"); }
        for k in MANAGED { keys.remove(&k); }
        // a car pinned against a wall: back out for 2 s (W -> S, steer swapped), real time
        let want = keys_at(t);
        if driving && want.contains(&KeyCode::KeyW) && speed.is_some_and(|v| v < 1.5) && t > l.rev_until { l.stuck += dt; } else { l.stuck = 0.0; }
        if l.stuck > 1.5 { l.stuck = 0.0; l.rev_until = t + 2.0; log::info!("audio14: audio-live t={t:.1} car stuck -> reversing"); }
        let rev = driving && t < l.rev_until;
        for k in want {
            let k = match (*k, rev) { (KeyCode::KeyW, true) => KeyCode::KeyS, (KeyCode::KeyA, true) => KeyCode::KeyD, (KeyCode::KeyD, true) => KeyCode::KeyA, (KeyCode::Space, true) => continue, (k, _) => k };
            keys.insert(k);
        }
        if t as i32 != l.logged { l.logged = t as i32; log::info!("audio14: audio-live t={t:.0} driving={driving} speed={speed:?} keys={keys:?}"); }
        if t >= END { for k in MANAGED { keys.remove(&k); } log::info!("audio14: audio-live done"); return true; }
        false
    })
}

#[cfg(test)]
mod tests {
    #[test] fn script_shape() { assert!(super::keys_at(0.5).is_empty()); assert!(super::keys_at(4.5).contains(&winit::keyboard::KeyCode::KeyQ)); assert!(super::keys_at(9.0).contains(&winit::keyboard::KeyCode::Space)); }
}
