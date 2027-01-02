// SPDX-License-Identifier: Apache-2.0
//! ui178 STOREMOUSE178 (rows #233 #235 #236): the mouse in the store screens. The retail game is pad only; this is the PC side: the
//! cursor is free while a store is open, hover picks a row / answer, click = purchase / yes / no / tab / legend entry, the wheel over
//! the list scrolls it (elsewhere it zooms as before), dragging turns the player. Every action goes through the same store keys.
//! The drawn screen registers its own click areas, so they always fit what is shown. DEFAULT ON since s190 (looked at in game), STILWATER_STOREMOUSE178=0 = off.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STOREMOUSE178").map_or(true, |v| v.trim() != "0") && crate::shops::retail())
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// Row at this distance from the picked one (rows up < 0).
    Row(i32),
    TabLeft,
    TabRight,
    Accept,
    Back,
    /// Dialog answer; true = this one is picked now.
    Answer(bool),
}

#[derive(Default)]
struct Areas {
    list: Vec<([f32; 4], Hit)>,
    dialog: bool,
    panel: Option<[f32; 4]>,
}

static AREAS: Mutex<Areas> = Mutex::new(Areas { list: Vec::new(), dialog: false, panel: None });
/// Last cursor position in window pixels.
static CURSOR: Mutex<Option<[f32; 2]>> = Mutex::new(None);
/// First list row shown while the mouse picks (the list must not run away under the cursor); None = centred on the pick.
static WINDOW: Mutex<Option<usize>> = Mutex::new(None);
static MUTE: AtomicBool = AtomicBool::new(false);

/// A new frame of the store screen.
pub fn begin(dialog: bool) {
    if let Ok(mut a) = AREAS.lock() { a.list.clear(); a.dialog = dialog; a.panel = None; }
}
/// Area in window pixels (x, y, w, h).
pub fn area(r: [f32; 4], h: Hit) {
    if let Ok(mut a) = AREAS.lock() { a.list.push((r, h)); }
}
pub fn panel(r: [f32; 4]) {
    if let Ok(mut a) = AREAS.lock() { a.panel = Some(r); }
}

/// First visible row: `def` (centred) for keys / pad; with the mouse the window only moves when the pick leaves it.
pub fn first_row(def: usize, sel: usize, len: usize, visible: usize) -> usize {
    let Ok(mut w) = WINDOW.lock() else { return def };
    let Some(f) = *w else { return def };
    let f = f.min(sel).max((sel + 1).saturating_sub(visible)).min(len.saturating_sub(visible));
    *w = Some(f);
    f
}

fn inside(r: &[f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

fn at(p: [f32; 2]) -> Option<Hit> {
    let a = AREAS.lock().ok()?;
    a.list.iter().rev().find(|(r, h)| inside(r, p) && (!a.dialog || matches!(h, Hit::Answer(_)))).map(|x| x.1)
}

pub fn muted() -> bool {
    MUTE.load(Ordering::Relaxed)
}

/// The keys that do what the cursor asks for: hover (`click` false) or left click.
pub fn keys(p: [f32; 2], click: bool) -> Vec<winit::keyboard::KeyCode> {
    use winit::keyboard::KeyCode as K;
    let Some(h) = at(p) else { return Vec::new() };
    let mut v = match h {
        Hit::Row(d) => vec![if d < 0 { K::KeyW } else { K::KeyS }; d.unsigned_abs() as usize],
        Hit::Answer(picked) => if picked { Vec::new() } else { vec![K::KeyD] },
        _ if !click => return Vec::new(),
        Hit::TabLeft => return vec![K::KeyA],
        Hit::TabRight => return vec![K::KeyD],
        Hit::Back => return vec![K::Escape],
        Hit::Accept => Vec::new(),
    };
    if click { v.push(K::Enter); }
    v
}

fn run(shops: &mut crate::shops::Shops, combat: &mut crate::combat::Combat, keys: Vec<winit::keyboard::KeyCode>, first: Option<usize>) {
    if keys.is_empty() { return; }
    if let Ok(mut w) = WINDOW.lock() { if w.is_none() { *w = first; } }
    let n = keys.len();
    for (i, k) in keys.into_iter().enumerate() {
        MUTE.store(i + 1 < n && !matches!(k, winit::keyboard::KeyCode::Enter), Ordering::Relaxed); // a jump over many rows = one click sound
        let _ = shops.key(k, combat);
    }
    MUTE.store(false, Ordering::Relaxed);
}

/// First row the last drawn screen showed.
static SHOWN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
pub fn shown(first: usize) {
    SHOWN.store(first, Ordering::Relaxed);
}

pub fn moved(shops: &mut crate::shops::Shops, combat: &mut crate::combat::Combat, x: f32, y: f32) {
    if let Ok(mut c) = CURSOR.lock() { *c = Some([x, y]); }
    run(shops, combat, keys([x, y], false), Some(SHOWN.load(Ordering::Relaxed)));
}
/// Left click; true = it hit something (no drag starts).
pub fn click(shops: &mut crate::shops::Shops, combat: &mut crate::combat::Combat) -> bool {
    let Some(p) = CURSOR.lock().ok().and_then(|c| *c) else { return false };
    if at(p).is_none() { return AREAS.lock().is_ok_and(|a| a.dialog); }
    let k = keys(p, true);
    log::info!("storemouse178: click at {p:.0?} -> {k:?}");
    run(shops, combat, k, Some(SHOWN.load(Ordering::Relaxed)));
    true
}
/// Wheel over the list = one row; false = not over the list (the caller zooms).
pub fn wheel(shops: &mut crate::shops::Shops, combat: &mut crate::combat::Combat, steps: f32) -> bool {
    use winit::keyboard::KeyCode as K;
    let over = CURSOR.lock().ok().and_then(|c| *c).is_some_and(|p| AREAS.lock().is_ok_and(|a| !a.dialog && a.panel.as_ref().is_some_and(|r| inside(r, p))));
    if !over || steps == 0.0 { return false; }
    let _ = shops.key(if steps > 0.0 { K::KeyW } else { K::KeyS }, combat);
    true
}
/// A key or pad press: the list is centred on the pick again.
pub fn keys_used() {
    if let Ok(mut w) = WINDOW.lock() { *w = None; }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::keyboard::KeyCode as K;
    #[test]
    fn storemouse178_hits_and_window() {
        begin(false);
        area([100.0, 100.0, 200.0, 20.0], Hit::Row(-2));
        area([100.0, 120.0, 200.0, 20.0], Hit::Row(0));
        area([400.0, 10.0, 40.0, 20.0], Hit::TabRight);
        area([10.0, 600.0, 90.0, 20.0], Hit::Back);
        assert_eq!(keys([150.0, 105.0], false), vec![K::KeyW, K::KeyW]);
        assert_eq!(keys([150.0, 105.0], true), vec![K::KeyW, K::KeyW, K::Enter]);
        assert!(keys([150.0, 125.0], false).is_empty());
        assert_eq!(keys([150.0, 125.0], true), vec![K::Enter]);
        assert_eq!(keys([410.0, 15.0], true), vec![K::KeyD]);
        assert!(keys([410.0, 15.0], false).is_empty());
        assert_eq!(keys([20.0, 610.0], true), vec![K::Escape]);
        begin(true); // a dialog blocks the rest
        area([100.0, 100.0, 200.0, 20.0], Hit::Row(3));
        area([300.0, 300.0, 50.0, 20.0], Hit::Answer(false));
        assert!(keys([150.0, 105.0], true).is_empty());
        assert_eq!(keys([310.0, 305.0], true), vec![K::KeyD, K::Enter]);
        // the list window stays put until the pick leaves it
        *WINDOW.lock().unwrap() = Some(4);
        assert_eq!(first_row(0, 9, 30, 10), 4);
        assert_eq!(first_row(0, 14, 30, 10), 5);
        assert_eq!(first_row(0, 2, 30, 10), 2);
        keys_used();
        assert_eq!(first_row(7, 12, 30, 10), 7);
    }
}
