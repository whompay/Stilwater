// SPDX-License-Identifier: Apache-2.0
//! play121 #56 GUNWHIP121 (USER decision s119): RMB = retail LT = gun melee / pistol-whip with any firearm
//! (weapons.xtbl MeleeAttacks StandingSecondary / MovingSecondary / ProneAttackSecondary, melee.xtbl moves,
//! GML1 'melee' / 'melee moving' clips; unarmed RMB stays the left punch). The old RMB fine aim moves to a
//! key (default Z, rebindable: options.txt `key_aim=<key>`, e.g. `key_aim=C` or `key_aim=Mouse4`).
//! Retail SR1 has no aim button (free aim). STILWATER_GUNWHIP121=0 = old (RMB aims, no gun melee).

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use winit::keyboard::KeyCode;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUNWHIP121").map_or(true, |v| v.trim() != "0"))
}

/// Aim binding: index into KEYS (keyboard) or 200+ = mouse button 4/5.
static AIM: AtomicU8 = AtomicU8::new(25); // 'Z'

const KEYS: [(&str, KeyCode); 40] = [
    ("A", KeyCode::KeyA), ("B", KeyCode::KeyB), ("C", KeyCode::KeyC), ("D", KeyCode::KeyD), ("E", KeyCode::KeyE),
    ("F", KeyCode::KeyF), ("G", KeyCode::KeyG), ("H", KeyCode::KeyH), ("I", KeyCode::KeyI), ("J", KeyCode::KeyJ),
    ("K", KeyCode::KeyK), ("L", KeyCode::KeyL), ("M", KeyCode::KeyM), ("N", KeyCode::KeyN), ("O", KeyCode::KeyO),
    ("P", KeyCode::KeyP), ("Q", KeyCode::KeyQ), ("R", KeyCode::KeyR), ("S", KeyCode::KeyS), ("T", KeyCode::KeyT),
    ("U", KeyCode::KeyU), ("V", KeyCode::KeyV), ("W", KeyCode::KeyW), ("X", KeyCode::KeyX), ("Y", KeyCode::KeyY),
    ("Z", KeyCode::KeyZ), ("Tab", KeyCode::Tab), ("CapsLock", KeyCode::CapsLock), ("Shift", KeyCode::ShiftLeft),
    ("Ctrl", KeyCode::ControlLeft), ("Alt", KeyCode::AltLeft), ("Space", KeyCode::Space), ("RShift", KeyCode::ShiftRight),
    ("RCtrl", KeyCode::ControlRight), ("Backquote", KeyCode::Backquote), ("F1", KeyCode::F1), ("F2", KeyCode::F2),
    ("F3", KeyCode::F3), ("F4", KeyCode::F4), ("Enter", KeyCode::Enter),
];
const MOUSE4: u8 = 200;
const MOUSE5: u8 = 201;

/// options.txt `key_aim=<name>`; unknown names keep the default.
pub(crate) fn set_aim_key(name: &str) {
    let n = name.trim();
    let v = if n.eq_ignore_ascii_case("mouse4") { Some(MOUSE4) } else if n.eq_ignore_ascii_case("mouse5") { Some(MOUSE5) } else {
        KEYS.iter().position(|(k, _)| k.eq_ignore_ascii_case(n)).map(|i| i as u8)
    };
    match v {
        Some(v) => AIM.store(v, Ordering::Relaxed),
        None => log::warn!("gunwhip121: options.txt key_aim={n:?} unknown (keys A-Z, Tab, CapsLock, Shift, Ctrl, Alt, Space, F1-F4, Mouse4, Mouse5)"),
    }
}

/// Name of the aim binding (options.txt / Controls screen).
pub(crate) fn aim_key_name() -> &'static str {
    match AIM.load(Ordering::Relaxed) {
        MOUSE4 => "Mouse4",
        MOUSE5 => "Mouse5",
        i => KEYS.get(i as usize).map_or("Z", |k| k.0),
    }
}

static M4: AtomicBool = AtomicBool::new(false);
static M5: AtomicBool = AtomicBool::new(false);

/// app: mouse Back (4) / Forward (5) button state.
pub(crate) fn mouse_side(forward: bool, held: bool) {
    if forward { M5.store(held, Ordering::Relaxed) } else { M4.store(held, Ordering::Relaxed) }
}

/// The aim binding is held (keys = held keyboard keys; Mouse4/5 from `mouse_side`).
pub(crate) fn aim_held(keys: &std::collections::HashSet<KeyCode>) -> bool {
    match AIM.load(Ordering::Relaxed) {
        MOUSE4 => M4.load(Ordering::Relaxed),
        MOUSE5 => M5.load(Ordering::Relaxed),
        i => KEYS.get(i as usize).is_some_and(|k| keys.contains(&k.1)),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn gunwhip121_aim_key_names() {
        assert_eq!(super::aim_key_name(), "Z");
        let mut keys = std::collections::HashSet::new();
        keys.insert(winit::keyboard::KeyCode::KeyZ);
        assert!(super::aim_held(&keys));
        super::set_aim_key("bogus");
        assert_eq!(super::aim_key_name(), "Z");
        super::set_aim_key("mouse4");
        assert!(!super::aim_held(&keys));
        super::mouse_side(false, true);
        assert!(super::aim_held(&keys));
        super::mouse_side(false, false);
        super::set_aim_key("z");
        assert_eq!(super::aim_key_name(), "Z");
    }
}
