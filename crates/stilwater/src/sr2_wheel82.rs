// SPDX-License-Identifier: Apache-2.0
//! wheel82 (session 82): SR2 WEAPON WHEEL on Q, like the SR1 radial (wheel20) - but drawn and run by the RETAIL SR2 hud.lua
//! radial menu (hud.vint_doc radial_grp, already loaded by sr2_hud59). STILWATER_WHEEL82 (default ON; =0 old: no wheel,
//! Q = secondary attack only). Needs STILWATER_WEAP75=1 (the inventory) and the retail HUD (SR2HUD60).
//! RETAIL DATA (hud.lua, VERIFIED _engine_scratch/s76/gun76/hud.lua):
//! - engine feeds datagroup sr2_local_player_inventory rows (slot_num, availability, item_name_crc, bmp_name, ammo_cur,
//!   ammo_max, dual_wield, ammo_infinite, is_current_wpn) -> hud_radial_menu_update (icons, ammo arcs, infinity sign).
//! - raw input "inventory" (button, value > 0.5 = down) -> hud_inventory_show (radial_grp visible, SYS_WEP_MENU sound,
//!   thread hud_inventory_process); "inventory_x"/"inventory_y" (stick -1..1) -> selection: slot 0 = up, clockwise 1..7,
//!   magnitude > 0.5; release -> use_radial_menu_item(slot) (engine side: equip) + SYS_RADIAL_WEAPON_EQUIP, hide.
//! - MP only: a tap (< 0.2 s, hud_inventory_delayed_show delay(0.2)) = quick switch. We use the same 0.2 s to tell a tap
//!   (Q tap = the old SR2 secondary attack / hostage release, sent on release) from a hold (wheel).
//! GUESSED (marked): PC mouse -> stick (90 px = full deflection, SR1 wheel20 WHEEL_DIR_MAX); world slowed to 0.25 while the
//!   wheel is open (STILWATER_WHEEL82_SLOW, 1 = no slow, 0 = pause); radial slot categories (sr2_weap75::radial82);
//!   LMB while open = equip now.
//! QA: STILWATER_QA_KEYS61 'm5:Q*2' (hold Q) + 'm5.5:mouse=dx;dy' (mouse move while open, sr2_qa55).
use std::cell::RefCell;
use std::collections::HashSet;
use winit::keyboard::KeyCode;
use crate::sr2_vint::DV;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_weap75::on() && std::env::var("STILWATER_WHEEL82").map_or(true, |v| v.trim() != "0"))
}

/// wheel83: STILWATER_WHEEL83 (=0 = wheel82): retail radial slots (Inv_Slot order), Q press opens at once (retail SP),
/// empty food rows 8..11, keys 1..8, mouse x Options sensitivity.
pub(crate) fn on83() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_WHEEL83").map_or(true, |v| v.trim() != "0"))
}

/// wheel84: STILWATER_WHEEL84 (default ON; =0 old). The wheel/inventory no longer need STILWATER_WEAP75=1 from the launcher
/// (sr2_weap75::env84), and QA 'mouse=dx;dy' goes through the SAME app.rs SR2 mouse handler as a real mouse
/// (capture check, Options sensitivity, wheel-or-camera) instead of calling mouse82 directly.
pub(crate) fn on84() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHEEL84").map_or(true, |v| v.trim() != "0"))
}
thread_local! { static QA_MOUSE84: RefCell<Vec<(f32, f32)>> = const { RefCell::new(Vec::new()) }; }
/// wheel84: sr2_qa55 queues a mouse move; app.rs feeds it to the real SR2 mouse handler (same as DeviceEvent::MouseMotion).
pub(crate) fn qa_mouse84(dx: f32, dy: f32) { QA_MOUSE84.with(|q| q.borrow_mut().push((dx, dy))); }
pub(crate) fn take_qa_mouse84() -> Vec<(f32, f32)> { QA_MOUSE84.with(|q| std::mem::take(&mut *q.borrow_mut())) }
thread_local! { static QA_BTN84: RefCell<Vec<(winit::event::MouseButton, bool)>> = const { RefCell::new(Vec::new()) }; }
/// wheel84: QA LMB/RMB -> app.rs runs the same code as WindowEvent::MouseInput (LMB press captures the mouse, then mouse57).
/// WHEEL84=0: old direct sr2_combat::mouse57 call.
pub(crate) fn qa_button84(b: winit::event::MouseButton, pressed: bool) {
    if on84() { QA_BTN84.with(|q| q.borrow_mut().push((b, pressed))); } else { crate::sr2_combat::mouse57(b, pressed); }
}
pub(crate) fn take_qa_button84() -> Vec<(winit::event::MouseButton, bool)> { QA_BTN84.with(|q| std::mem::take(&mut *q.borrow_mut())) }

const OPEN_S: f32 = 0.2; // retail hud_inventory_delayed_show delay(0.2) = tap vs hold (VERIFIED hud.lua)
const STICK_PX: f32 = 90.0; // GUESSED: mouse pixels for a full stick deflection (SR1 wheel20)

fn slow() -> f32 {
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("STILWATER_WHEEL82_SLOW").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.25f32).clamp(0.0, 1.0))
}

#[derive(Default)]
struct St {
    q: bool,           // Q down last frame (allowed context)
    held: f32,         // seconds Q is down
    open: bool,        // wheel open (game side)
    tap: u8,           // frames left to send the Q tap to the old consumers
    x: f32, y: f32,    // virtual stick (-1..1, y up)
    stick_dirty: bool,
    want_open: bool,   // -> hud: hud_inventory_input("inventory", 1)
    want_close: bool,  // -> hud: hud_inventory_input("inventory", 0) (equips via use_radial_menu_item)
    vint: usize,       // Rc ptr of the vint ui the rows belong to
    rows: Vec<u32>,    // datagroup row handles, slots 0..7
    last: Vec<String>, // last row signature (skip identical updates)
    picked: Option<i32>,
    hud_log: String,
    mx: f32,           // wheel83: largest stick deflection while Q is down (tap = never selected)
    pass: bool,        // wheel83: Q went down while holding a hostage -> Q passes through (let go), no wheel
}
thread_local! { static S: RefCell<St> = RefCell::new(St::default()); }

/// True while the radial is open (camera holds still, LMB = equip, world slowed).
pub(crate) fn open82() -> bool { on() && S.with(|s| s.borrow().open) }

/// sr2_map::update (top): world time scale while the wheel is open (GUESSED 0.25, retail SR2 value unknown).
pub(crate) fn scale82() -> f32 { if open82() { slow() } else { 1.0 } }

/// sr2_map::update (top): Q hold / tap state machine. `allowed` = on foot in walk mode (also riding the tss01 boat), no
/// cutscene / creator / car / modal UI. Returns the keys the rest of the frame sees: Q is held back while it may still
/// become the wheel; a tap (< 0.2 s) is replayed as a one-frame Q press (old secondary attack / hostage release).
pub(crate) fn keys82(keys: &HashSet<KeyCode>, allowed: bool, dt: f32) -> Option<HashSet<KeyCode>> {
    if !on() { return None; }
    S.with(|s| {
        let mut s = s.borrow_mut();
        let q = keys.contains(&KeyCode::KeyQ) && allowed;
        if !allowed && s.open { s.open = false; s.want_close = false; s.want_open = false; s.picked = None; cancel82(); log::info!("wheel82: closed (context lost)"); }
        if q && !s.q { s.held = 0.0; s.mx = 0.0; s.pass = on83() && crate::sr2_combat::holding83(); if s.pass { log::info!("wheel83: Q with a hostage -> let go (no wheel)"); } }
        if q { s.held += dt; }
        // wheel83: retail SP hud_inventory_input shows the radial on PRESS (the 0.2 s tap delay is MP_enabled only)
        if q && !s.open && !s.pass && (s.held >= OPEN_S || on83()) {
            s.open = true; s.want_open = true; s.x = 0.0; s.y = 0.0; s.stick_dirty = true;
            crate::sr2_gun70::mouse70(winit::event::MouseButton::Left, false); // no firing on while the wheel is up
            log::info!("wheel82: OPEN (Q held {:.2} s)", s.held);
        }
        if !q && s.q {
            if s.open {
                s.open = false; s.want_close = true; log::info!("wheel82: Q released -> equip selection");
                // wheel83: a quick tap that never moved the stick also keeps the old Q action (kick); engine extra, retail PC secondary = RMB
                if on83() && s.held < OPEN_S && s.mx < 0.5 { s.tap = 2; log::info!("wheel83: Q tap {:.2} s (no slot picked) -> secondary", s.held); }
            }
            else if s.pass { s.pass = false; }
            else if allowed { s.tap = 2; log::info!("wheel82: Q tap {:.2} s -> secondary", s.held); }
        }
        s.q = q;
        if !allowed && s.tap == 0 { return None; }
        let mut k = keys.clone();
        if s.pass && q { return Some(k); } // wheel83: hostage -> Q reaches sr2_combat (let go)
        k.remove(&KeyCode::KeyQ);
        if s.tap > 0 { if s.tap == 2 { k.insert(KeyCode::KeyQ); } s.tap -= 1; }
        Some(k)
    })
}

fn cancel82() { HIDE82.with(|c| c.set(true)); }
thread_local! { static HIDE82: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// app.rs SR2 mouse motion: true = the wheel took it (camera holds still).
pub(crate) fn mouse82(dx: f32, dy: f32) -> bool {
    if !open82() { return false; }
    S.with(|s| {
        let mut s = s.borrow_mut();
        s.x += dx / STICK_PX;
        s.y -= dy / STICK_PX;
        let l = (s.x * s.x + s.y * s.y).sqrt();
        if l > 1.0 { s.x /= l; s.y /= l; }
        s.mx = s.mx.max(l.min(1.0));
        s.stick_dirty = true;
    });
    true
}

/// pad187: the pad's stick points at a slot; let go it keeps the last one. The pad's B never kicks (`mx`).
pub(crate) fn stick187(x: f32, y: f32) {
    if !open82() { return; }
    S.with(|s| { let mut s = s.borrow_mut(); s.mx = 1.0; if x.hypot(y) > 0.3 { s.x = x; s.y = y; s.stick_dirty = true; } });
}

/// sr2_combat::mouse57: buttons while the wheel is open. LMB press = equip now (GUESSED PC click), every button swallowed.
pub(crate) fn click82(button: winit::event::MouseButton, pressed: bool) -> bool {
    if !open82() { return false; }
    if pressed && button == winit::event::MouseButton::Left {
        S.with(|s| { let mut s = s.borrow_mut(); s.open = false; s.want_close = true; s.held = -1e9; });
        log::info!("wheel82: LMB -> equip selection");
    }
    true
}

/// sr2_hud59 Hud59::frame: drive the retail radial (rows, open / stick / close) on the HUD's vint host.
pub(crate) fn frame82(vint: &crate::sr2_vint::VintHost, show: bool) {
    if !on() { return; }
    let id = std::rc::Rc::as_ptr(&vint.ui) as usize;
    let (want_open, want_close, stick, rows_new) = S.with(|s| {
        let mut s = s.borrow_mut();
        let fresh = s.vint != id;
        if fresh { s.vint = id; s.rows.clear(); s.last.clear(); }
        let st = s.stick_dirty.then_some((s.x, s.y));
        s.stick_dirty = false;
        (std::mem::take(&mut s.want_open), std::mem::take(&mut s.want_close), st, fresh)
    });
    if rows_new {
        // retail engine native: the radial asks the game to equip slot n
        let r = vint.host.register("use_radial_menu_item", |_, a| {
            let n = a.iter().next().and_then(|v| match v { mlua::Value::Integer(i) => Some(*i as i32), mlua::Value::Number(f) => Some(*f as i32), _ => None });
            log::info!("wheel82: use_radial_menu_item({n:?})");
            if let Some(n) = n { S.with(|s| s.borrow_mut().picked = Some(n)); }
            Ok(mlua::MultiValue::new())
        });
        if let Err(e) = r { log::warn!("wheel82: register use_radial_menu_item: {e}"); }
        let r = vint.host.register("hud_update_inventory", |_, _| Ok(mlua::MultiValue::new())); // engine refresh: rows are pushed every frame here
        if let Err(e) = r { log::warn!("wheel82: register hud_update_inventory: {e}"); }
        let r = vint.host.register("inventory_switch_to_next_slot", |_, _| Ok(mlua::MultiValue::new()));
        if let Err(e) = r { log::warn!("wheel82: register inventory_switch_to_next_slot: {e}"); }
        // vint math natives hud_inventory_process needs (were stubs -> nil: 'attempt to compare nil with number', 10220)
        for (n, f) in [("acos", f64::acos as fn(f64) -> f64), ("sqrt", f64::sqrt), ("asin", f64::asin), ("atan", f64::atan)] {
            let lua = vint.host.lua();
            let have = matches!(lua.globals().raw_get::<mlua::Value>(n), Ok(mlua::Value::Function(_))) && n != "acos";
            if have { continue; }
            let r = vint.host.register(n, move |_, a| { let x = a.iter().next().and_then(|v| match v { mlua::Value::Integer(i) => Some(*i as f64), mlua::Value::Number(f) => Some(*f), _ => None }).unwrap_or(0.0); Ok(mlua::MultiValue::from_iter([mlua::Value::Number(f(x.clamp(if n == "acos" || n == "asin" { -1.0 } else { f64::MIN }, if n == "acos" || n == "asin" { 1.0 } else { f64::MAX })))])) });
            if let Err(e) = r { log::warn!("wheel82: register {n}: {e}"); }
        }
        log::info!("wheel82: radial natives on hud vint {id:#x}");
    }
    rows82(vint);
    if HIDE82.with(|c| c.replace(false)) { vint.call("hud_inventory_hide", &[]); }
    if want_open && show {
        vint.call("hud_inventory_input", &[DV::S("inventory".into()), DV::N(1.0)]);
        let vis = { let u = vint.ui.borrow(); let h = u.find("radial_grp", 0, 0); u.obj(h).map(|o| o.alive) };
        log::info!("wheel82: hud_inventory_show (radial_grp {vis:?})");
    }
    if let Some((x, y)) = stick {
        vint.call("hud_inventory_input", &[DV::S("inventory_x".into()), DV::N(x as f64)]);
        vint.call("hud_inventory_input", &[DV::S("inventory_y".into()), DV::N(y as f64)]);
    }
    if want_close {
        vint.call("hud_inventory_input", &[DV::S("inventory".into()), DV::N(0.0)]);
        let p = S.with(|s| s.borrow_mut().picked.take());
        match p {
            Some(n) => { let ok = crate::sr2_weap75::equip82(n); log::info!("wheel82: equip radial slot {n} -> {ok} (hand now {:?})", crate::sr2_gun70::current()); }
            None => log::info!("wheel82: closed, selection = equipped / empty slot (no change)"),
        }
        rows82(vint);
    }
}

/// push the inventory rows (slots 0..7) when they changed.
fn rows82(vint: &crate::sr2_vint::VintHost) {
    let have = crate::sr2_weap75::rows82();
    let mut vals: Vec<Vec<DV>> = Vec::with_capacity(12);
    let mut sig: Vec<String> = Vec::with_capacity(8);
    let n83 = if on83() { 12 } else { 8 };
    for slot in 0..n83 { // wheel83: 8..11 = food d-pad rows, empty (retail hides an empty food slot: bmp nil)
        let r = have.iter().find(|r| r.slot == slot);
        let v = match r {
            Some(r) => vec![DV::N(slot as f64), DV::B(true), DV::N(if r.display.is_empty() { 0.0 } else { crate::sr2_vint::vcrc(&r.display) as f64 }), DV::S(r.icon.clone()),
                DV::N(r.ammo as f64), DV::N(r.max as f64), DV::B(false), DV::B(r.inf), DV::B(r.cur)],
            None => vec![DV::N(slot as f64), DV::B(false), DV::N(0.0), DV::Nil, DV::N(0.0), DV::N(0.0), DV::B(false), DV::B(false), DV::B(false)],
        };
        sig.push(format!("{v:?}"));
        vals.push(v);
    }
    S.with(|s| {
        let mut s = s.borrow_mut();
        if s.last == sig { return; }
        for (i, v) in vals.into_iter().enumerate() {
            if s.rows.len() <= i { let h = vint.group_insert("sr2_local_player_inventory", v); s.rows.push(h); }
            else if s.last.get(i) != sig.get(i) { vint.group_update(s.rows[i], v); }
        }
        log::info!("wheel82: inventory rows {:?}", have.iter().map(|r| format!("{}:{}{} {}/{}{}", r.slot, r.icon, if r.cur { "*" } else { "" }, r.ammo, r.max, if r.inf { " inf" } else { "" })).collect::<Vec<_>>());
        s.last = sig;
    });
}

/// sr2_weap75::hud_item77: log the HUD weapon item when it changes (icon / ammo source of the user-screenshot bug).
pub(crate) fn log_hud82(name: &str, icon: &str, ammo: u32, res: Option<u32>) {
    let k = format!("{name} {icon} {}", res.is_none());
    S.with(|s| {
        let mut s = s.borrow_mut();
        if s.hud_log != k { log::info!("wheel82 hud: held {name} -> icon {icon}, ammo {ammo}/{}", res.map_or("inf".to_string(), |r| r.to_string())); s.hud_log = k; }
    });
}
