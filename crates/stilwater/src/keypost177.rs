// SPDX-License-Identifier: Apache-2.0
//! fix177 QA only (#149): real key presses for unattended runs. STILWATER_KEYPOST177_QA="<s>:<key> <s>:<key> ..." posts WM_KEYDOWN +
//! WM_KEYUP to the game's OWN window (seconds from the first frame), so a key takes the whole path Windows -> winit ->
//! `window_event` -> handler. Never sends anything to another window. Without the variable nothing happens.

use std::sync::Mutex;

/// (virtual key, scan code incl. the 0xE000 extended flag)
fn code(name: &str) -> Option<(usize, u32)> {
    Some(match name.to_ascii_lowercase().as_str() {
        "f5" => (0x74, 0x3F), "f8" => (0x77, 0x42), "f10" => (0x79, 0x44), "f11" => (0x7A, 0x57), "f12" => (0x7B, 0x58),
        "esc" => (0x1B, 0x01), "ok" | "enter" => (0x0D, 0x1C), "space" => (0x20, 0x39),
        "up" => (0x26, 0xE048), "down" => (0x28, 0xE050), "left" => (0x25, 0xE04B), "right" => (0x27, 0xE04D),
        "q" => (0x51, 0x10), "e" => (0x45, 0x12),
        _ => return None,
    })
}

/// lParam of WM_KEYDOWN / WM_KEYUP: repeat count 1, scan code, extended bit, previous state + transition bits on release.
fn lparam(scan: u32, up: bool) -> isize {
    let ext = u32::from(scan & 0xE000 == 0xE000);
    (1 | (scan & 0xFF) << 16 | ext << 24 | if up { 0xC000_0000 } else { 0 }) as isize
}

fn parse(s: &str) -> Vec<(f32, String)> {
    s.split_whitespace().filter_map(|e| e.split_once(':')).filter_map(|(t, k)| Some((t.parse::<f32>().ok()?, k.to_owned()))).collect()
}

/// app.rs, once per frame.
pub fn frame(window: &winit::window::Window) {
    static Q: Mutex<Option<(std::time::Instant, Vec<(f32, String)>)>> = Mutex::new(None);
    let mut g = Q.lock().unwrap_or_else(|e| e.into_inner());
    let q = g.get_or_insert_with(|| (std::time::Instant::now(), parse(&std::env::var("STILWATER_KEYPOST177_QA").unwrap_or_default())));
    if q.1.is_empty() { return; }
    let now = q.0.elapsed().as_secs_f32();
    let (due, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut q.1).into_iter().partition(|(t, _)| *t <= now);
    q.1 = rest;
    for (_, k) in due {
        let Some((vk, scan)) = code(&k) else { log::warn!("keypost177: unknown key {k}"); continue };
        log::info!("keypost177: {k} posted = {}", post(window, vk, scan));
    }
}

#[cfg(windows)]
fn post(window: &winit::window::Window, vk: usize, scan: u32) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn PostMessageW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> i32;
    }
    let Ok(h) = window.window_handle() else { return false };
    let RawWindowHandle::Win32(h) = h.as_raw() else { return false };
    // Windows sends F10 as a "system" key (WM_SYSKEYDOWN / UP), like the real keyboard does.
    let (down, up) = if vk == 0x79 { (0x0104, 0x0105) } else { (0x0100, 0x0101) };
    // SAFETY: plain message post to our own live window; no pointers are passed.
    unsafe { PostMessageW(h.hwnd.get(), down, vk, lparam(scan, false)) != 0 && PostMessageW(h.hwnd.get(), up, vk, lparam(scan, true)) != 0 }
}
#[cfg(not(windows))]
fn post(_: &winit::window::Window, _: usize, _: u32) -> bool { false }

#[cfg(test)]
mod tests {
    #[test]
    fn keypost177_lparam() {
        assert_eq!(super::lparam(0x57, false), 0x0057_0001);
        assert_eq!(super::lparam(0xE048, false), 0x0148_0001);
        assert_eq!(super::lparam(0x57, true) as u32, 0xC057_0001);
        assert_eq!(super::parse("3:F11 x 4.5:esc").len(), 2);
    }
}
