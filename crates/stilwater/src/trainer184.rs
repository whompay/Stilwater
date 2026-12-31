// SPDX-License-Identifier: Apache-2.0
//! trainer184: in-game trainer (cheat menu) for SR1 and SR2, opened and closed with F10 (pad: both sticks clicked together).
//!
//! - Everything is OFF at start. While a cheat is off its hook does nothing, so the game runs exactly as without this file.
//! - Cheats are never written to a save or to the options. They switch off on a new game, a load (also F8), quit to the main
//!   menu and a change of game. What a cheat already gave (cash, respect, weapons, ammo) is normal progress and is saved
//!   when the player saves.
//! - A row the running game cannot do is drawn grey with the reason and does nothing.
//! - The world keeps running while the menu is open; only the player's controls are held.
//!
//! This is a child module of `app` so that it can reach the private fields of `Running`.
//! QA: STILWATER_TRAINER184_QA="t:cmd t:cmd ..." (seconds since the first frame in a game; commands in `qa`).
use super::Running;
use crate::frontend::MenuKey;
use crate::input_device::{self as pad, Act, PadFrame};
use glam::Vec3;
use sr_gameplay::notoriety::Faction;
use sr_ui::{Align, UiQuad};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub(crate) enum Row { God, Ammo, Money, Respect, Sprint, Wanted, AllGuns, Gun, Cash, Health, Clear, Repair, Car, Hour, Waypoint }
const N: usize = 15;
const ROWS: [Row; N] = [Row::God, Row::Ammo, Row::Money, Row::Respect, Row::Sprint, Row::Wanted, Row::AllGuns, Row::Gun, Row::Cash, Row::Health, Row::Clear, Row::Repair, Row::Car, Row::Hour, Row::Waypoint];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind { Toggle, Action, Pick, Step }

impl Row {
    fn kind(self) -> Kind {
        match self {
            Row::God | Row::Ammo | Row::Money | Row::Respect | Row::Sprint | Row::Wanted => Kind::Toggle,
            Row::Gun | Row::Cash | Row::Car => Kind::Pick,
            Row::Hour => Kind::Step,
            _ => Kind::Action,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Row::God => "God mode", Row::Ammo => "Infinite ammo, no reload", Row::Money => "Infinite money", Row::Respect => "Infinite respect",
            Row::Sprint => "Infinite sprint", Row::Wanted => "Never wanted", Row::AllGuns => "Give all weapons", Row::Gun => "Give weapon",
            Row::Cash => "Add money", Row::Health => "Fill health", Row::Clear => "Clear notoriety", Row::Repair => "Repair vehicle",
            Row::Car => "Spawn vehicle", Row::Hour => "Time of day", Row::Waypoint => "Teleport to waypoint",
        }
    }
    fn help(self) -> &'static str {
        match self {
            Row::God => "You take no damage.",
            Row::Ammo => "The weapon in your hand stays full.",
            Row::Money => "Your cash never goes down and is at least $1,000,000.",
            Row::Respect => "Keeps the respect meter full.",
            Row::Sprint => "The sprint meter stays full.",
            Row::Wanted => "Police and gang notoriety stay at zero.",
            Row::AllGuns => "The strongest weapon for every slot, with full ammo.",
            Row::Gun => "Pick a weapon with left / right. It replaces the one in its slot.",
            Row::Cash => "Pick an amount with left / right.",
            Row::Health => "Sets your health to full.",
            Row::Clear => "Police and gangs forget you now.",
            Row::Repair => "Fixes the vehicle you are driving.",
            Row::Car => "Pick a vehicle with left / right. It appears next to you.",
            Row::Hour => "Left / right moves the clock by one hour.",
            Row::Waypoint => "Takes you to the waypoint on your map.",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Row::God => "god", Row::Ammo => "ammo", Row::Money => "money", Row::Respect => "respect", Row::Sprint => "sprint", Row::Wanted => "wanted",
            Row::AllGuns => "allguns", Row::Gun => "gun", Row::Cash => "cash", Row::Health => "health", Row::Clear => "clear", Row::Repair => "repair",
            Row::Car => "car", Row::Hour => "hour", Row::Waypoint => "waypoint",
        }
    }
}

// ---------------------------------------------------------------- switches

/// One bit per toggle row; 0 = no cheat runs.
static ON: AtomicU32 = AtomicU32::new(0);
static OPEN: AtomicBool = AtomicBool::new(false);
fn is(r: Row) -> bool { ON.load(Relaxed) & (1 << r as u32) != 0 }
fn flip(r: Row) -> bool { ON.fetch_xor(1 << r as u32, Relaxed) & (1 << r as u32) == 0 }
/// The trainer menu is on screen.
pub(crate) fn open() -> bool { OPEN.load(Relaxed) }
/// SR2 sprint meter hook (sr2_player.rs).
pub(crate) fn sprint2() -> bool { is(Row::Sprint) }
/// SR2 notoriety hooks (sr2_esc67.rs, sr2_mis103.rs).
pub(crate) fn never_wanted2() -> bool { is(Row::Wanted) }

/// SR2: what the mission script wants for the player's `invulnerable` flag, given back when god mode goes off.
static BASE_INVULN2: AtomicBool = AtomicBool::new(false);
/// sr2_combat::set_invulnerable on the player while god mode is on: remember it, keep the flag on.
pub(crate) fn player_invuln2(want: bool) -> bool {
    if !is(Row::God) { return want; }
    BASE_INVULN2.store(want, Relaxed);
    true
}

// ---------------------------------------------------------------- pure rules (unit tests below)

const CASH_FLOOR: i64 = 1_000_000;
const AMOUNTS: [i64; 5] = [1_000, 10_000, 100_000, 1_000_000, 10_000_000];
/// Infinite money: (new floor, cash to set). The floor only goes up, so earned money stays and spent money comes back.
fn hold_cash(floor: i64, cash: i64) -> (i64, Option<i64>) {
    let f = floor.max(CASH_FLOOR).max(cash);
    (f, (cash < f).then_some(f))
}
/// Respect total that shows a full meter in every respect mode: 99 full bars + one point below the next.
fn full_respect(spent: i32, bar: i32) -> i32 { (spent.max(0) / bar + if spent % bar > 0 { 1 } else { 0 }) * bar + 100 * bar - 1 }
fn step(i: usize, dir: i32, n: usize) -> usize { if n == 0 { 0 } else { (i as i64 + dir as i64).rem_euclid(n as i64) as usize } }
fn money(v: i64) -> String {
    let s = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(c); }
    format!("{}${out}", if v < 0 { "-" } else { "" })
}
/// Best weapon per slot: (slot, name, score) -> names. Ties keep the first in name order.
fn best_per_slot(mut list: Vec<(String, String, f32)>) -> Vec<String> {
    list.sort_by(|a, b| a.0.cmp(&b.0).then(b.2.total_cmp(&a.2)).then(a.1.cmp(&b.1)));
    list.dedup_by(|b, a| a.0 == b.0);
    list.into_iter().map(|x| x.1).collect()
}
/// SR1 weapon score: damage per second at the muzzle (melee and thrown: damage only).
fn score1(w: &sr_gameplay::weapon::Weapon) -> f32 {
    let d = w.damage_max_npc.max(w.damage_max_player) * w.shots_per_round.max(1) as f32;
    let c = w.category.to_ascii_uppercase();
    if c.contains("MELEE") || c.contains("THROWN") || w.refire_ms == 0 { d } else { d * 1000.0 / w.refire_ms as f32 }
}

// ---------------------------------------------------------------- menu state

struct Info {
    sr2: bool,
    why: [Option<&'static str>; N],
    value: [String; N],
}
struct St {
    sel: usize,
    gun: usize,
    amount: usize,
    car: usize,
    guns: Vec<String>,
    cars: Vec<String>,
    info: Info,
    msg: (String, f32),
    /// row rectangles of the last drawn frame (mouse)
    rects: Vec<[f32; 4]>,
    mouse: Option<[f32; 2]>,
    /// the mouse was captured by the game when the menu opened
    captured: bool,
    /// pad buttons of the closing press must be let go before the game sees the pad again
    pad_wait: bool,
    chord: bool,
    floor: i64,
    /// "Clear notoriety" (SR1): events already queued are held down for this long
    clear_t: f32,
    /// game the toggles belong to
    game: Option<bool>,
    /// SR2 retail fonts (header, body)
    fonts2: Option<Arc<(sr_ui::FontAtlas, sr_ui::FontAtlas)>>,
    qa: Option<Vec<(f32, String)>>,
    qa_t: f32,
    qa_hold: Vec<(f32, KeyCode)>,
    qa_fire: f32,
}
static ST: Mutex<St> = Mutex::new(St {
    sel: 0, gun: 0, amount: 2, car: 0, guns: Vec::new(), cars: Vec::new(),
    info: Info { sr2: false, why: [None; N], value: [const { String::new() }; N] },
    msg: (String::new(), 0.0), rects: Vec::new(), mouse: None, captured: false, pad_wait: false, chord: false,
    floor: 0, clear_t: 0.0, game: None, fonts2: None, qa: None, qa_t: 0.0, qa_hold: Vec::new(), qa_fire: 0.0,
});
fn st<R>(f: impl FnOnce(&mut St) -> R) -> R { f(&mut ST.lock().unwrap_or_else(|e| e.into_inner())) }
/// Message line of the menu and the log; text after " | " goes to the log only.
fn say(m: impl Into<String>) { let m = m.into(); log::info!("trainer184: {m}"); st(|s| s.msg = (on_screen(&m).to_owned(), 4.0)); }
fn on_screen(m: &str) -> &str { m.split(" | ").next().unwrap_or(m) }

// ---------------------------------------------------------------- game side

impl Running {
    /// May the menu be up right now? Err = why not.
    fn trainer184_ready(&self) -> Result<(), &'static str> {
        if self.console.open { return Err("the console is open"); }
        if let Some(m) = self.sr2.as_ref() {
            if self.gamesel56_paused() { return Err("the pause menu is open"); }
            if m.creator.is_some() { return Err("the character creator is open"); }
            if m.cutscene.is_some() { return Err("a cutscene is running"); }
            if crate::sr2_hud59::modal67() || crate::sr2_hud59::ui62_open() != 0 { return Err("a message is on the screen"); }
            if crate::sr2_store89::open89() || crate::sr2_shop87::modal87() { return Err("a store is open"); }
            if crate::sr2_map64::is_open() { return Err("the map is open"); }
            return Ok(());
        }
        if self.frontend.open() { return Err("a menu is open"); }
        if !self.player.active { return Err("the player is not in the game"); }
        if self.cutscene9_active() { return Err("a cutscene is running"); }
        if self.mission.end_screen_active() { return Err("the mission end screen is up"); }
        if crate::director::on() || crate::replay170::editing() { return Err("director mode or the replay editor is on"); }
        if self.shops.menu_open() { return Err("a store is open"); }
        Ok(())
    }

    fn trainer184_toggle(&mut self) {
        if open() { self.trainer184_close(true); return; }
        if let Err(why) = self.trainer184_ready() { log::info!("trainer184: not opened: {why}"); return; }
        self.trainer184_release();
        st(|s| { s.captured = self.captured; s.mouse = None; s.msg.1 = 0.0; s.rects.clear(); s.guns.clear(); s.cars.clear(); });
        self.set_capture(false);
        OPEN.store(true, Relaxed);
        self.trainer184_lists();
        self.trainer184_info();
        log::info!("trainer184: menu OPEN ({}), cheats on: {:?}", if self.sr2.is_some() { "SR2" } else { "SR1" }, on_names());
    }

    /// `back`: give the mouse back to the game (not when another menu took over).
    fn trainer184_close(&mut self, back: bool) {
        if !OPEN.swap(false, Relaxed) { return; }
        self.trainer184_release();
        let was = st(|s| { s.pad_wait = true; std::mem::take(&mut s.captured) });
        if back && was { self.set_capture(true); }
        log::info!("trainer184: menu CLOSED, cheats on: {:?}", on_names());
    }

    /// Let go of every key and button the game thinks is held.
    fn trainer184_release(&mut self) {
        self.keys.clear();
        self.pad_release();
        (self.lmb, self.rmb) = (false, false);
        self.combat_in = Default::default();
        if self.sr2.is_some() { for b in [MouseButton::Left, MouseButton::Right] { crate::sr2_combat::mouse57(b, false); } }
    }

    /// All cheats off (new game, load, quit to the menu, other game).
    pub(super) fn trainer184_reset(&mut self, why: &str) {
        self.trainer184_close(false);
        if ON.load(Relaxed) == 0 { return; }
        log::info!("trainer184: {why}: cheats off (were {:?})", on_names());
        if is(Row::God) { self.trainer184_god_off(); }
        ON.store(0, Relaxed);
        st(|s| { s.floor = 0; s.clear_t = 0.0; });
    }

    fn trainer184_god_off(&mut self) {
        self.combat.ctl.health.health.invulnerable = false;
        crate::sr2_combat::raw_invuln184(BASE_INVULN2.load(Relaxed));
    }

    /// Window events before anything else sees them. True = used.
    pub(super) fn trainer184_event(&mut self, ev: &WindowEvent) -> bool {
        match ev {
            WindowEvent::KeyboardInput { event, .. } => {
                let PhysicalKey::Code(code) = event.physical_key else { return false };
                if self.console.open || crate::director::on() { return false; } // director: F10 leaves it, as before
                let down = event.state == ElementState::Pressed;
                let mods = self.console.modifiers;
                if code == KeyCode::F10 && !mods.shift_key() {
                    if down && !event.repeat { self.trainer184_toggle(); }
                    return true;
                }
                if !open() || matches!(code, KeyCode::F11 | KeyCode::F12) || (mods.control_key() && mods.shift_key()) { return false; }
                if down { self.trainer184_key(code, event.repeat); } else { self.keys.remove(&code); }
                true
            }
            WindowEvent::CursorMoved { position, .. } if open() => {
                let p = [position.x as f32, position.y as f32];
                st(|s| {
                    let moved = s.mouse.is_some_and(|m| (m[0] - p[0]).abs() + (m[1] - p[1]).abs() > 0.5); // the first event is only where the mouse stands
                    s.mouse = Some(p);
                    if moved && let Some(i) = hit(&s.rects, p) { s.sel = i; }
                });
                true
            }
            WindowEvent::MouseInput { state, button, .. } if open() => {
                if *state == ElementState::Pressed { self.trainer184_click(*button); }
                true
            }
            WindowEvent::MouseWheel { delta, .. } if open() => {
                let y = match delta { MouseScrollDelta::LineDelta(_, y) => *y, MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32 };
                if y != 0.0 { self.trainer184_menu(if y > 0.0 { MenuKey::Up } else { MenuKey::Down }); }
                true
            }
            _ => false,
        }
    }

    fn trainer184_click(&mut self, button: MouseButton) {
        if button == MouseButton::Right { return self.trainer184_menu(MenuKey::Back); }
        if button != MouseButton::Left { return; }
        let Some((i, x)) = st(|s| { let p = s.mouse?; let i = hit(&s.rects, p)?; s.sel = i; let r = s.rects[i]; Some((i, (p[0] - r[0]) / r[2].max(1.0))) }) else { return };
        // rows with a value: the arrows at the two ends of the value column change it, the rest runs the row
        let dir = match ROWS[i].kind() { Kind::Pick | Kind::Step if (0.40..0.48).contains(&x) => MenuKey::Left, Kind::Pick | Kind::Step if x > 0.92 => MenuKey::Right, _ => MenuKey::Accept };
        self.trainer184_menu(dir);
    }

    fn trainer184_key(&mut self, code: KeyCode, repeat: bool) {
        let k = match code {
            KeyCode::ArrowUp | KeyCode::KeyW => MenuKey::Up,
            KeyCode::ArrowDown | KeyCode::KeyS => MenuKey::Down,
            KeyCode::ArrowLeft | KeyCode::KeyA => MenuKey::Left,
            KeyCode::ArrowRight | KeyCode::KeyD => MenuKey::Right,
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space if !repeat => MenuKey::Accept,
            KeyCode::Escape | KeyCode::Backspace if !repeat => MenuKey::Back,
            _ => return,
        };
        self.trainer184_menu(k);
    }

    /// Pad: both sticks clicked = open / close. True = the trainer has the pad this frame, the game gets nothing.
    pub(super) fn trainer184_pad(&mut self, f: &PadFrame, dt: f32) -> bool {
        const CHORD: u32 = pad::LS | pad::RS;
        let both = f.held & CHORD == CHORD;
        let edge = st(|s| both && !std::mem::replace(&mut s.chord, both));
        if edge { self.trainer184_toggle(); if open() { return true; } }
        if !open() {
            let wait = st(|s| { s.pad_wait &= f.connected && f.held != 0; s.pad_wait });
            if wait { self.pad_release(); }
            return wait;
        }
        let nav = self.pad.pad.nav_repeat(f, dt);
        if edge { return true; }
        let k = if f.pressed & pad::A != 0 { MenuKey::Accept } else if f.pressed & pad::B != 0 { MenuKey::Back } else {
            match nav { Some(pad::DPAD_UP) => MenuKey::Up, Some(pad::DPAD_DOWN) => MenuKey::Down, Some(pad::DPAD_LEFT) => MenuKey::Left, Some(pad::DPAD_RIGHT) => MenuKey::Right, _ => return true }
        };
        self.trainer184_menu(k);
        true
    }

    fn trainer184_menu(&mut self, k: MenuKey) {
        crate::sfx::menu_key(k);
        match k {
            MenuKey::Up => st(|s| { s.sel = step(s.sel, -1, N); s.msg.1 = 0.0; }),
            MenuKey::Down => st(|s| { s.sel = step(s.sel, 1, N); s.msg.1 = 0.0; }),
            MenuKey::Back => self.trainer184_close(true),
            MenuKey::Left | MenuKey::Right | MenuKey::Accept => {
                let row = ROWS[st(|s| s.sel)];
                self.trainer184_run(row, match k { MenuKey::Left => -1, MenuKey::Right => 1, _ => 0 });
                self.trainer184_info();
            }
            _ => {}
        }
    }

    /// Run a row: dir 0 = accept, -1 / +1 = left / right.
    fn trainer184_run(&mut self, row: Row, dir: i32) {
        self.trainer184_info();
        if let Some(why) = st(|s| s.info.why[row as usize]) { say(format!("Not available: {why} | {}", row.label())); return; }
        match (row.kind(), dir) {
            (Kind::Toggle, _) => {
                let on = flip(row);
                if row == Row::God {
                    if on { BASE_INVULN2.store(crate::sr2_combat::player_invuln184(), Relaxed); } else { self.trainer184_god_off(); }
                }
                if row == Row::Money { st(|s| s.floor = 0); }
                self.trainer184_apply();
                say(format!("{} {}", row.label(), if on { "ON" } else { "off" }));
            }
            (Kind::Pick, d) if d != 0 => st(|s| match row {
                Row::Gun => s.gun = step(s.gun, d, s.guns.len()),
                Row::Car => s.car = step(s.car, d, s.cars.len()),
                _ => s.amount = step(s.amount, d, AMOUNTS.len()),
            }),
            (Kind::Action, d) if d != 0 => {}
            _ => {
                let m = if self.sr2.is_some() { self.trainer184_do2(row, dir) } else { self.trainer184_do1(row, dir) };
                say(m);
            }
        }
    }

    /// SR1 actions. Returns the line shown in the menu.
    fn trainer184_do1(&mut self, row: Row, dir: i32) -> String {
        let (gun, car, amount) = st(|s| (s.guns.get(s.gun).cloned(), s.cars.get(s.car).cloned(), AMOUNTS[s.amount]));
        match row {
            Row::AllGuns => {
                let list = self.combat.catalog.values().filter(|(w, _)| gun1(w)).filter_map(|(w, _)| Some((crate::arsenal::slot_of(w)?.to_string(), w.name.clone(), score1(w)))).collect();
                let names = best_per_slot(list);
                for n in &names { self.trainer184_give1(n); }
                format!("Weapons given, with full ammo | {}", names.iter().map(|n| shown(n)).collect::<Vec<_>>().join(", "))
            }
            Row::Gun => match gun {
                Some(n) if self.trainer184_give1(&n) => {
                    let inv = &mut self.combat.ctl.inventory; // into the hand
                    inv.selected = inv.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.state.weapon.name.eq_ignore_ascii_case(&n))).or(inv.selected);
                    format!("Weapon given: {}", shown(&n))
                }
                _ => "That weapon could not be given".into(),
            },
            Row::Cash => { self.combat.ctl.wallet.add(amount); format!("Money added, you have {}", money(self.combat.ctl.wallet.cash)) }
            Row::Health => { let h = &mut self.combat.ctl.health.health; let was = h.current; h.set_current(h.maximum); format!("Health is full | {was:.0} -> {:.0}", h.current) }
            Row::Clear => {
                let was: Vec<u8> = Faction::ALL.iter().map(|f| self.combat.ctl.notoriety.get_level(*f)).collect();
                st(|s| s.clear_t = 0.8); // retail delays an event by 500 ms: the queued ones are cleared too
                self.trainer184_apply();
                format!("Notoriety cleared | police was {}, gangs {:?}", was[0], &was[1..])
            }
            Row::Repair => match self.drive.repair184() { Some((a, b)) => format!("Vehicle repaired | {a:.0} -> {b:.0}"), None => "This vehicle has nothing to repair".into() },
            Row::Car => {
                let Some(name) = car else { return "No vehicle is loaded yet".into() };
                let types = self.traffic.parked_types();
                let ty = types.iter().find(|t| t.0 == name).map(|t| (t.1, t.2));
                if self.drive.spawn184(&mut self.player, &name, ty) { format!("Vehicle placed: {}", shown(&name)) } else { "No free space here for a vehicle".into() }
            }
            Row::Hour => { self.step_time(if dir < 0 { -1.0 } else { 1.0 }); format!("Time {}", clock(self.look.hour)) }
            Row::Waypoint => {
                let Some(p) = self.gps.dots.last().copied() else { return "No waypoint".into() };
                let yaw = self.player.facing();
                crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p + Vec3::Y * 1.2, yaw);
                format!("You are at the waypoint | {:.0}, {:.0}", p.x, p.z)
            }
            _ => String::new(),
        }
    }

    fn trainer184_give1(&mut self, name: &str) -> bool {
        let Some(max) = self.combat.catalog.get(&name.to_ascii_lowercase()).map(|w| w.0.max_rounds) else { return false };
        let _ = self.combat.give_weapon(name, max, true); // None only means: owned already and full
        let inv = &mut self.combat.ctl.inventory;
        let Some(i) = inv.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.state.weapon.name.eq_ignore_ascii_case(name))) else { return false };
        if let Some(s) = inv.slots[i].as_mut() { fill1(s); log::info!("trainer184: gave {name} (slot {i}, {} + {})", s.state.magazine, s.state.reserve); }
        true
    }

    /// SR2 actions.
    fn trainer184_do2(&mut self, row: Row, dir: i32) -> String {
        let (gun, car, amount) = st(|s| (s.guns.get(s.gun).cloned(), s.cars.get(s.car).cloned(), AMOUNTS[s.amount]));
        match row {
            Row::AllGuns => {
                let names = best_per_slot(crate::sr2_weap75::list184().into_iter().filter(|x| !x.3).map(|x| (x.0, x.1, x.2)).collect());
                for n in &names { crate::sr2_weap75::give184(n); }
                format!("Weapons given, with full ammo | {}", names.iter().map(|n| shown(n)).collect::<Vec<_>>().join(", "))
            }
            Row::Gun => match gun {
                Some(n) if crate::sr2_weap75::give184(&n) => format!("Weapon given: {}", shown(&n)),
                _ => "That weapon could not be given".into(),
            },
            Row::Cash => { crate::sr2_shop87::set_cash(crate::sr2_shop87::cash87().saturating_add(amount)); format!("Money added, you have {}", money(crate::sr2_shop87::cash87())) }
            Row::Health => {
                use crate::sr2_combat as c;
                let (was, max) = (c::health(c::PLAYER).unwrap_or(0.0), c::max_health(c::PLAYER).unwrap_or(0.0));
                c::set_health(c::PLAYER, max);
                format!("Health is full | {was:.0} -> {:.0}", c::health(c::PLAYER).unwrap_or(0.0))
            }
            Row::Clear => { let was = crate::sr2_esc67::hud_police().unwrap_or(0.0); crate::sr2_esc67::clear184(); crate::sr2_mis103::clear184(); format!("Notoriety cleared | police was {was:.1}, now {:.1}", crate::sr2_esc67::hud_police().unwrap_or(0.0)) }
            Row::Car => {
                let Some(name) = car else { return "No vehicle is loaded yet".into() };
                if self.sr2.as_mut().is_some_and(|m| m.spawn184(&name)) { format!("Vehicle placed: {}", shown(&name)) } else { "No free space here for a vehicle".into() }
            }
            Row::Hour => {
                let h = (self.renderer.lighting.tod.hour + if dir < 0 { -1.0 } else { 1.0 }).rem_euclid(24.0);
                if let Some(m) = self.sr2.as_mut() { m.set_hour57(&mut self.renderer, h); }
                format!("Time {}", clock(self.renderer.lighting.tod.hour))
            }
            Row::Waypoint => {
                let Some(p) = crate::sr2_map64::route().last().copied() else { return "No waypoint".into() };
                let Some(m) = self.sr2.as_mut() else { return String::new() };
                let f = m.player.facing;
                m.place55(&mut self.renderer, p + Vec3::Y * 0.5, f);
                let feet = m.feet55();
                if let Some(h) = m.physics65().raycast_static(feet + Vec3::Y * 3.0, Vec3::NEG_Y, 12.0) { m.place55(&mut self.renderer, h.point + Vec3::Y * 0.1, f); }
                format!("You are at the waypoint | {:.0}, {:.0}", p.x, p.z)
            }
            _ => String::new(),
        }
    }

    /// Keep the running toggles in force. Called at the start of a frame and (SR1) again after the combat step.
    pub(super) fn trainer184_apply(&mut self) {
        let clear = st(|s| s.clear_t > 0.0);
        if ON.load(Relaxed) == 0 && !clear { return; }
        if self.sr2.is_some() {
            if is(Row::God) { crate::sr2_combat::raw_invuln184(true); }
            if is(Row::Ammo) { crate::sr2_gun70::refill184(); }
            if is(Row::Wanted) { crate::sr2_esc67::clear184(); crate::sr2_mis103::clear184(); }
            if is(Row::Money) {
                let set = st(|s| { let (f, c) = hold_cash(s.floor, crate::sr2_shop87::cash87()); s.floor = f; c });
                if let Some(c) = set { crate::sr2_shop87::set_cash(c); }
            }
            return;
        }
        let ctl = &mut self.combat.ctl;
        if is(Row::God) { ctl.health.health.invulnerable = true; }
        if is(Row::Ammo) && let Some(s) = ctl.inventory.selected.and_then(|i| ctl.inventory.slots.get_mut(i)).and_then(|s| s.as_mut()) && gun1(&s.state.weapon) { fill1(s); }
        if is(Row::Money) {
            let set = st(|s| { let (f, c) = hold_cash(s.floor, ctl.wallet.cash); s.floor = f; c });
            if let Some(c) = set { ctl.wallet.cash = c; }
        }
        if is(Row::Wanted) || clear { quiet1(&mut ctl.notoriety); }
        if is(Row::Sprint) { self.player.refill_stamina184(); }
        if is(Row::Respect) {
            let mut p = crate::activity145::progress();
            let want = full_respect(p.spent, crate::activity145::RESPECT_BAR);
            if p.respect < want { p.respect = want; crate::activity145::set_progress(p); }
        }
    }

    /// Once per frame, both games, before the game reads its input.
    pub(super) fn trainer184_frame(&mut self, raw: f32) {
        let sr2 = self.sr2.is_some();
        let other = st(|s| { let was = s.game.replace(sr2); was.is_some_and(|w| w != sr2) });
        if other { self.trainer184_reset("other game"); }
        self.trainer184_qa(raw);
        self.trainer184_apply();
        st(|s| { s.clear_t = (s.clear_t - raw).max(0.0); s.msg.1 = (s.msg.1 - raw).max(0.0); });
        if !open() { return; }
        if let Err(why) = self.trainer184_ready() { log::info!("trainer184: {why}"); self.trainer184_close(false); return; }
        self.keys.clear();
        (self.lmb, self.rmb) = (false, false);
        self.trainer184_lists();
        self.trainer184_info();
    }

    /// Weapon and vehicle names for the two pickers (they load in the background, so an empty list is asked again).
    fn trainer184_lists(&mut self) {
        let sr2 = self.sr2.is_some();
        SR2_NOW.store(sr2, Relaxed);
        load_names(sr2);
        if let Some(m) = self.sr2.as_ref() && st(|s| s.fonts2.is_none()) && let (Some(h), Some(t)) = (m.hud60.font184("header"), m.hud60.font184("body")) { st(|s| s.fonts2 = Some(Arc::new((h, t)))); }
        let (g, c) = st(|s| (s.guns.is_empty(), s.cars.is_empty()));
        if g {
            let mut l: Vec<(String, String)> = if self.sr2.is_some() { crate::sr2_weap75::list184().into_iter().map(|x| (x.0, x.1)).collect() }
                else { self.combat.catalog.values().filter(|(w, _)| gun1(w)).filter_map(|(w, _)| Some((crate::arsenal::slot_of(w)?.to_string(), w.name.clone()))).collect() };
            l.sort();
            st(|s| { s.guns = l.into_iter().map(|x| x.1).collect(); s.gun = s.gun.min(s.guns.len().saturating_sub(1)); });
        }
        if c {
            let mut l: Vec<String> = match self.sr2.as_ref() {
                Some(m) => m.traffic77.kinds184(),
                None => { let mut l: Vec<String> = self.traffic.parked_types().iter().map(|t| t.0.to_owned()).collect(); if self.drive.has184(crate::drive::SPAWN_CAR) { l.push(crate::drive::SPAWN_CAR.into()); } l }
            };
            l.sort();
            l.dedup();
            st(|s| { s.cars = l; s.car = s.car.min(s.cars.len().saturating_sub(1)); });
        }
    }

    /// What every row shows now, and why a row cannot be used.
    fn trainer184_info(&mut self) {
        let sr2 = self.sr2.is_some();
        let (guns, cars) = st(|s| (s.guns.len(), s.cars.len()));
        let mut why: [Option<&'static str>; N] = [None; N];
        let mut no = |r: Row, bad: bool, t: &'static str| if bad && why[r as usize].is_none() { why[r as usize] = Some(t); };
        no(Row::Gun, guns == 0, "weapons are still loading");
        no(Row::AllGuns, guns == 0, "weapons are still loading");
        no(Row::Car, cars == 0, "vehicles are still loading");
        let (hour, riding);
        if let Some(m) = self.sr2.as_ref() {
            no(Row::Respect, true, "SR2 respect is not in the engine yet");
            no(Row::Repair, true, "SR2 cars take no damage in the engine yet");
            for r in [Row::Money, Row::Cash] { no(r, !crate::sr2_shop87::on(), "SR2 cash is switched off"); }
            for r in [Row::Gun, Row::AllGuns, Row::Ammo] { no(r, !crate::sr2_weap75::on(), "SR2 weapons are switched off"); }
            for r in [Row::God, Row::Health] { no(r, crate::sr2_combat::health(crate::sr2_combat::PLAYER).is_none(), "the player is not ready"); }
            no(Row::Health, crate::sr2_combat::is_dead(crate::sr2_combat::PLAYER), "you are dead");
            for r in [Row::Wanted, Row::Clear] { no(r, crate::sr2_esc67::hud_police().is_none(), "SR2 police is switched off"); }
            riding = m.veh65.driving() || m.traffic77.driving();
            no(Row::Car, !crate::sr2_dup80::now80(), "this mission allows no other vehicles");
            no(Row::Waypoint, crate::sr2_map64::route().is_empty(), "set a waypoint on the map first");
            hour = self.renderer.lighting.tod.hour;
        } else {
            no(Row::Health, self.combat.ctl.health.health.is_dead(), "you are dead");
            riding = self.player.in_vehicle();
            no(Row::Repair, self.drive.hp184().is_none(), "drive a car first");
            no(Row::Repair, self.drive.hp184().is_some_and(|h| h.0 <= 0.0), "this car is wrecked");
            no(Row::Waypoint, self.gps.dots.is_empty(), "set a waypoint on the map first");
            hour = self.look.hour;
        }
        no(Row::Car, riding, "leave the vehicle first");
        no(Row::Waypoint, riding, "leave the vehicle first");
        st(|s| {
            s.info.sr2 = sr2;
            s.info.why = why;
            for r in ROWS {
                s.info.value[r as usize] = match r {
                    _ if r.kind() == Kind::Toggle => if is(r) { "ON".into() } else { "OFF".into() },
                    Row::Gun => listed(&s.guns, s.gun),
                    Row::Car => listed(&s.cars, s.car),
                    Row::Cash => money(AMOUNTS[s.amount]),
                    Row::Hour => clock(hour),
                    _ => String::new(),
                };
            }
        });
    }

    // ------------------------------------------------------------ QA

    /// STILWATER_TRAINER184_QA: "t:cmd ..."; cmd = f10 | up | down | left | right | ok | esc | pad=<mask> (one pad frame) | go=<row key> (select) | pick=<weapon> |
    /// act=<row key> (select + accept) | click=<row key> | hurt=N | spend=N | wanted=N | fire=<s> | run=<s> | way=dx,dz | drive | dent | reset=<why> | state
    fn trainer184_qa(&mut self, raw: f32) {
        let due: Vec<String> = {
            let ready = self.sr2.is_some() || (!self.frontend.open() && self.player.active);
            st(|s| {
                let q = s.qa.get_or_insert_with(|| std::env::var("STILWATER_TRAINER184_QA").unwrap_or_default().split_whitespace().filter_map(|e| { let (t, k) = e.split_once(':')?; Some((t.parse().ok()?, k.to_owned())) }).collect());
                if q.is_empty() && s.qa_hold.is_empty() && s.qa_fire <= 0.0 || !ready { return Vec::new(); }
                s.qa_t += raw;
                let now = s.qa_t;
                let (d, rest): (Vec<_>, Vec<_>) = std::mem::take(q).into_iter().partition(|(t, _)| *t <= now);
                *q = rest;
                d.into_iter().map(|x| x.1).collect()
            })
        };
        for k in due {
            log::info!("trainer184 QA {k}");
            let num = |v: &str| v.parse::<f32>().unwrap_or(1.0);
            let row = |v: &str| ROWS.iter().position(|r| r.key() == v).unwrap_or(0);
            match k.split_once('=').unwrap_or((k.as_str(), "")) {
                ("f10", _) => self.trainer184_toggle(),
                ("up", _) => self.trainer184_key(KeyCode::ArrowUp, false),
                ("down", _) => self.trainer184_key(KeyCode::ArrowDown, false),
                ("left", _) => self.trainer184_key(KeyCode::ArrowLeft, false),
                ("right", _) => self.trainer184_key(KeyCode::ArrowRight, false),
                ("ok", _) => self.trainer184_key(KeyCode::Enter, false),
                ("esc", _) => self.trainer184_key(KeyCode::Escape, false),
                ("pad", v) => { let b = u32::from_str_radix(v, 16).unwrap_or(0); crate::pers159::QA_PAD165.store(b, Relaxed); }
                ("pick", v) => st(|s| s.gun = s.guns.iter().position(|g| g.eq_ignore_ascii_case(v)).unwrap_or(0)),
                ("go", v) => st(|s| s.sel = row(v)),
                ("act", v) => { st(|s| s.sel = row(v)); self.trainer184_key(KeyCode::Enter, false); }
                ("click", v) => { st(|s| { let i = row(v); s.mouse = s.rects.get(i).map(|r| [r[0] + r[2] * 0.2, r[1] + r[3] * 0.5]); }); self.trainer184_click(MouseButton::Left); }
                ("hurt", v) => if self.sr2.is_some() { crate::sr2_combat::damage66(crate::sr2_combat::PLAYER, num(v), "trainer184 QA"); } else { let _ = self.combat.ctl.health.health.damage(num(v), sr_gameplay::health::DeathCause::Damage); },
                ("spend", v) => if self.sr2.is_some() { crate::sr2_shop87::set_cash(crate::sr2_shop87::cash87() - num(v) as i64); } else { self.combat.ctl.wallet.remove(num(v) as i64); },
                ("wanted", v) => if self.sr2.is_some() { crate::sr2_esc67::qa_level90(num(v) as usize); crate::sr2_mis103::qa_gang184(Some(200.0 * num(v))); } else { let now = self.combat.ctl.now; for f in [Faction::Police, Faction::ViceKings] { self.combat.ctl.notoriety.set_points(f, 200.0 * num(v), now); } },
                ("fire", v) => { st(|s| s.qa_fire = num(v)); self.combat_in.fire_pressed = true; }
                ("run", v) => st(|s| { let t = num(v); s.qa_hold = vec![(t, KeyCode::KeyW), (t, KeyCode::ShiftLeft)]; }),
                ("way", v) => { let (x, z) = v.split_once(',').map_or((0.0, 0.0), |(a, b)| (num(a), num(b))); if let Some(m) = self.sr2.as_ref() { let p = m.feet55(); crate::sr2_map64::qa_waypoint184(p + Vec3::new(x, 0.0, z)); } else { let p = self.player.position(); self.frontend.user_waypoint = Some([p.x + x, p.z + z]); } }
                ("drive", _) => if self.sr2.is_none() { self.drive.request_toggle(); },
                ("dent", _) => { let r = self.drive.hurt184(0.4); log::info!("trainer184 QA dent: {r:?}"); }
                ("reset", v) => self.trainer184_reset(v),
                _ => {}
            }
            self.trainer184_state();
        }
        let (held, over, fire) = st(|s| {
            for h in s.qa_hold.iter_mut() { h.0 -= raw; }
            let over: Vec<KeyCode> = s.qa_hold.iter().filter(|h| h.0 <= 0.0).map(|h| h.1).collect();
            s.qa_hold.retain(|h| h.0 > 0.0);
            let was = s.qa_fire > 0.0;
            s.qa_fire = (s.qa_fire - raw).max(0.0);
            (s.qa_hold.iter().map(|h| h.1).collect::<Vec<_>>(), over, was.then_some(s.qa_fire > 0.0))
        });
        for k in &over { self.keys.remove(k); }
        for k in held { self.keys.insert(k); }
        if !over.is_empty() { self.trainer184_state(); }
        if let Some(on) = fire {
            if self.sr2.is_some() { crate::sr2_combat::mouse57(MouseButton::Left, on); } else { self.lmb = on; }
            if !on { self.trainer184_state(); }
        }
    }

    /// QA fake pad press for SR2 (SR1 has the same in pad_frame).
    pub(super) fn trainer184_qa_pad(&mut self, f: &mut PadFrame) {
        let b = crate::pers159::QA_PAD165.swap(0, Relaxed);
        if b != 0 { f.connected = true; f.held |= b; f.pressed |= b; }
    }

    /// QA log line: the real game values the cheats work on.
    fn trainer184_state(&self) {
        let on = on_names();
        if let Some(m) = self.sr2.as_ref() {
            use crate::sr2_combat as c;
            log::info!("trainer184 state SR2: open {} on {on:?} | hp {:?}/{:?} invuln {} cash {} police {:?} gangs {:.0} hand {:?} owned {} sprint {:.2} hour {:.2} feet {:.1?} cars {}", open(), c::health(c::PLAYER), c::max_health(c::PLAYER), c::player_invuln184(),
                crate::sr2_shop87::cash87(), crate::sr2_esc67::hud_police(), crate::sr2_mis103::qa_gang184(None), crate::sr2_gun70::peek75(), crate::sr2_weap75::snapshot89().replace('\n', " "), crate::sr2_player::meter184(), self.renderer.lighting.tod.hour, m.feet55(), m.traffic77.count184());
        } else {
            let c = &self.combat.ctl;
            let p = crate::activity145::progress();
            log::info!("trainer184 state SR1: open {} on {on:?} | hp {:.0}/{:.0} invuln {} cash {} notoriety {:?} hand {:?} weapons {:?} stamina {:.2} respect {} bar {:.4} hour {:.2} pos {:.1?} car {:?}", open(), c.health.health.current, c.health.health.maximum, c.health.health.invulnerable, c.wallet.cash,
                Faction::ALL.map(|f| (c.notoriety.get_level(f), c.notoriety.get_points(f) as i32)), c.inventory.selected, c.inventory.listing(), self.player.stamina184(), p.respect, p.bar(), self.look.hour, self.player.position(), self.drive.hp184());
        }
    }
}

fn on_names() -> Vec<&'static str> { ROWS.iter().filter(|r| r.kind() == Kind::Toggle && is(**r)).map(|r| r.key()).collect() }
// ---------------------------------------------------------------- retail names (read from the user's game files)

static SR2_NOW: AtomicBool = AtomicBool::new(false);
static NAMES1: OnceLock<(crate::mission::defs::Strings, HashMap<String, String>)> = OnceLock::new();
static NAMES2: OnceLock<(HashMap<u32, String>, HashMap<String, String>)> = OnceLock::new();

/// First <Name> / <Display_Name> pair of every <Vehicle> block.
fn car_names(xtbl: &str, out: &mut HashMap<String, String>) {
    let tag = |b: &str, t: &str| { let a = b.find(&format!("<{t}>"))? + t.len() + 2; Some(b[a..].split('<').next()?.trim().to_owned()) };
    for b in xtbl.split("<Vehicle>").skip(1) {
        let b = b.split("</Vehicle>").next().unwrap_or(b);
        if let (Some(n), Some(d)) = (tag(b, "Name"), tag(b, "Display_Name")) && !d.is_empty() { out.insert(n.to_ascii_lowercase(), d); }
    }
}
/// Load the names of a game once, on a thread.
fn load_names(sr2: bool) {
    static GO: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
    if GO[sr2 as usize].swap(true, Relaxed) { return; }
    let _ = std::thread::Builder::new().name("trainer184".into()).spawn(move || {
        let mut cars = HashMap::new();
        if sr2 {
            let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return };
            let mut s = HashMap::new();
            if let Some(d) = inst.read("static_US.le_strings") { crate::sr2_cutscene::load_le_strings(&d, &mut s); }
            for v in &inst.vpps { for e in &v.entries { if e.name.to_ascii_lowercase().ends_with("_veh.xtbl") && let Ok(d) = v.read(e) { car_names(&String::from_utf8_lossy(&d), &mut cars); } } }
            log::info!("trainer184: SR2 names: {} texts, {} vehicles", s.len(), cars.len());
            let _ = NAMES2.set((s, cars));
        } else {
            let Some(p) = crate::find_packfiles(None).and_then(|d| sr_formats::vpp::PackSet::open_dir(&d).ok()) else { return };
            if let Ok(d) = p.read("vehicles.xtbl") { car_names(&String::from_utf8_lossy(&d), &mut cars); }
            let s = p.read("US_Strings.txt").map(|b| crate::mission::defs::Strings::parse(&b)).unwrap_or_default();
            log::info!("trainer184: SR1 names: {} vehicles", cars.len());
            let _ = NAMES1.set((s, cars));
        }
    });
}
/// Shown name of a weapon or vehicle table name; the tidied table name when the game has none.
fn shown(n: &str) -> String {
    let k = n.to_ascii_lowercase();
    let t = if SR2_NOW.load(Relaxed) {
        let crc = sr_formats::sr2_charmesh::sr2_name_crc;
        NAMES2.get().and_then(|(s, cars)| cars.get(&k).cloned().or_else(|| s.get(&crc(&crate::sr2_weap75::disp184(&k).unwrap_or(k.clone()))).cloned()))
    } else {
        NAMES1.get().and_then(|(s, cars)| cars.get(&k).cloned().or_else(|| s.get(&k).map(|t| t.to_string())))
    };
    t.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| tidy(n))
}
/// "car_2dr_compact04" -> "2dr Compact04".
fn tidy(n: &str) -> String {
    n.strip_prefix("car_").unwrap_or(n).split('_').filter(|w| !w.is_empty()).map(|w| { let mut c = w.chars(); c.next().map(|a| a.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default() }).collect::<Vec<_>>().join(" ")
}
/// Name of entry `i`; a second entry with the same name gets a number.
fn listed(l: &[String], i: usize) -> String {
    let Some(n) = l.get(i) else { return String::new() };
    let t = shown(n);
    match l[..i].iter().filter(|o| shown(o) == t).count() { 0 => t, k => format!("{t} ({})", k + 1) }
}
fn clock(h: f32) -> String { let h = h.rem_euclid(24.0); format!("{:02}:{:02}", h as u32, (h.fract() * 60.0) as u32) }
fn hit(rects: &[[f32; 4]], p: [f32; 2]) -> Option<usize> { rects.iter().position(|r| p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]) }
/// SR1: a weapon the trainer hands out and refills (not a bottle or a joint, which are consumed items).
fn gun1(w: &sr_gameplay::weapon::Weapon) -> bool { crate::arsenal::carryable(w) && !w.category.trim().eq_ignore_ascii_case("WPNCAT_DRUG") }
fn fill1(s: &mut crate::combat::WeaponSlot) {
    if s.state.magazine < s.state.weapon.magazine_size { s.state.cancel_reload(); s.reload_remaining = 0.0; s.state.magazine = s.state.weapon.magazine_size; }
    s.state.reserve = s.state.reserve.max(s.state.weapon.max_rounds);
}
/// SR1: all four notoriety meters at zero, also when a mission script set a minimum (the minimum itself stays as it is).
fn quiet1(n: &mut sr_gameplay::notoriety::Notoriety) {
    for f in Faction::ALL {
        let s = n.state_mut(f);
        s.points = 0.0;
        s.level = 0;
        s.next_spawn_seconds = f32::INFINITY;
    }
}

// ---------------------------------------------------------------- drawing

/// Retail SR1 menu sheets (interface-backend.peg): (texture, w, h) and piece rects, as in pause_menu.rs.
const S13: (&str, f32, f32) = ("hud_sheet_13.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const FLEUR: [f32; 4] = [2.0, 20.0, 257.0, 40.0];
const SELECT: [f32; 4] = [1.0, 108.0, 138.0, 21.0];
const ARROW_L: [f32; 4] = [261.0, 19.0, 16.0, 21.0];
const ARROW_R: [f32; 4] = [279.0, 19.0, 16.0, 21.0];
const SWIRL: [f32; 4] = [231.0, 148.0, 283.0, 87.0];

/// Painter in 720p units from the panel's top-left corner.
struct Ink<'a> { q: &'a mut Vec<UiQuad>, k: f32, x: f32, y: f32 }
impl Ink<'_> {
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) { self.q.push(UiQuad::solid(self.x + x * self.k, self.y + y * self.k, w * self.k, (h * self.k).max(1.0), c)); }
    fn round(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, c: [f32; 4]) { pad::rrect(self.q, self.x + x * self.k, self.y + y * self.k, w * self.k, h * self.k, r * self.k, c); }
    fn art(&mut self, s: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let mut u = UiQuad::solid(self.x + x * self.k, self.y + y * self.k, w * self.k, h * self.k, c);
        u.texture = Some(s.0.to_owned());
        u.uv = sr_ui::rect_uv([r[0] / s.1, r[1] / s.2, (r[0] + r[2]) / s.1, (r[1] + r[3]) / s.2]);
        self.q.push(u);
    }
    /// Text with capitals `cap` high, centred on the line `yc`; dark shadow when `sh`.
    fn text(&mut self, f: &sr_ui::FontAtlas, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], a: Align, sh: bool) {
        let px = cap * self.k / 0.68;
        let (x, y) = (self.x + x * self.k, self.y + yc * self.k - px * 0.56);
        if sh { sr_ui::text(self.q, f, t, x + 1.2 * self.k, y + 1.2 * self.k, px, [0.0, 0.0, 0.0, 0.8], a); }
        sr_ui::text(self.q, f, t, x, y, px, c, a);
    }
}
/// `t` broken into lines not wider than `w` (720p units).
fn wrap(f: &sr_ui::FontAtlas, t: &str, cap: f32, w: f32) -> Vec<String> {
    let k = cap / 0.68 / f.font.height().max(1) as f32;
    let mut out: Vec<String> = vec![String::new()];
    for word in t.split_whitespace() {
        let l = out.last_mut().unwrap();
        let next = if l.is_empty() { word.to_owned() } else { format!("{l} {word}") };
        if l.is_empty() || f.font.measure(&next) * k <= w { *l = next; } else { out.push(word.to_owned()); }
    }
    out
}

/// The menu over the running game, right of the player and below the HUD's health ring, clear of the minimap. Each game's own
/// look: SR1 = gold bevel title, fleur, white selection bar; SR2 = header font in capitals, grey rules, yellow selection.
pub(crate) fn quads(hud: &sr_ui::Hud, w: f32, h: f32, q: &mut Vec<UiQuad>) {
    if !open() { return; }
    st(|s| {
        let sr2 = s.info.sr2;
        let two = if sr2 { s.fonts2.clone() } else { None };
        let Some(one) = hud.font_subtitle.as_ref().or(hud.font_big.as_ref()).or(hud.font_debug.as_ref()) else { return };
        let (rowf, body) = match &two { Some(f) => (&f.0, &f.1), None => (one, one) };
        const PW: f32 = 420.0;
        const HEAD: f32 = 50.0;
        const RH: f32 = 23.0;
        const GAP: f32 = 12.0;
        const FOOT: f32 = 84.0;
        const M: f32 = 18.0;
        let ph = HEAD + RH * N as f32 + GAP + FOOT;
        let k = (h / 720.0).min(w / 520.0).max(0.4);
        let (x, y) = (w - (PW + 30.0) * k, (h - (ph + 14.0) * k).max(0.0));
        let art = crate::creator::ui_art();
        let sheets = art.is_some_and(|a| a.sheets);
        let (white, soft, dim) = ([0.95, 0.95, 0.95, 1.0], [0.78, 0.78, 0.78, 1.0], [0.42, 0.42, 0.42, 1.0]);
        let rule = [0.62, 0.62, 0.62, 0.9];
        let (gold, yellow, purple) = ([0.98, 0.78, 0.22, 1.0], [1.0, 0.86, 0.10, 1.0], [0.52, 0.20, 0.78, 1.0]);
        let mut p = Ink { q, k, x, y };
        p.solid(0.0, 0.0, PW, ph, [0.0, 0.0, 0.0, 0.84]);
        p.solid(0.0, 0.0, PW, 2.0, rule);
        p.solid(0.0, ph - 2.0, PW, 2.0, rule);
        if sr2 {
            p.text(rowf, "TRAINER", M, 25.0, 19.0, white, Align::Left, true);
        } else {
            if sheets { p.art(S15, SWIRL, PW * 0.5 - 150.0, 6.0, 300.0, 40.0, [0.30, 0.30, 0.30, 0.9]); }
            match art.and_then(|a| a.gold.as_ref()) {
                Some(g) => {
                    let px = 21.0 * k / 0.62;
                    let (tx, ty) = (x + PW * 0.5 * k, y + 25.0 * k - px * 0.52);
                    if let Some(o) = art.and_then(|a| a.outline.as_ref()) { sr_ui::text(p.q, o, "TRAINER", tx, ty, px, [1.0, 1.0, 1.0, 0.9], Align::Center); }
                    sr_ui::text(p.q, g, "TRAINER", tx, ty, px, [1.0; 4], Align::Center);
                }
                None => p.text(rowf, "TRAINER", PW * 0.5, 25.0, 19.0, gold, Align::Center, true),
            }
        }
        p.solid(M, HEAD - 5.0, PW - M * 2.0, 1.0, [rule[0], rule[1], rule[2], 0.45]);
        s.rects.clear();
        let cap = if sr2 { 13.0 } else { 12.5 };
        for (i, r) in ROWS.iter().enumerate() {
            let ry = HEAD + RH * i as f32 + if r.kind() == Kind::Toggle { 0.0 } else { GAP };
            let (sel, off, yc) = (i == s.sel, s.info.why[i].is_some(), ry + RH * 0.5);
            s.rects.push([x + 8.0 * k, y + ry * k, (PW - 16.0) * k, RH * k]);
            if sel && sr2 { p.solid(8.0, ry, PW - 16.0, RH, [1.0, 1.0, 1.0, 0.13]); }
            if sel && !sr2 { if sheets { p.art(S13, SELECT, 8.0, ry, PW - 16.0, RH, [1.0; 4]); } else { p.solid(8.0, ry, PW - 16.0, RH, white); } }
            let c = match (off, sel, sr2) { (true, true, false) => [0.35, 0.35, 0.35, 1.0], (true, ..) => dim, (_, true, true) => yellow, (_, true, false) => [0.0, 0.0, 0.0, 1.0], _ => soft };
            let sh = !(sel && !sr2);
            let put = |t: &str| if sr2 { t.to_uppercase() } else { t.to_owned() };
            p.text(rowf, &put(r.label()), M, yc, cap, c, Align::Left, sh);
            if off { p.text(rowf, &put("Not available"), PW - M, yc, cap * 0.82, c, Align::Right, sh); continue; }
            match r.kind() {
                Kind::Toggle => {
                    let on = is(*r);
                    let (sx, sw, hh) = (PW - M - 34.0, 34.0, 15.0);
                    p.round(sx, yc - hh * 0.5, sw, hh, hh * 0.5, if on { purple } else { [0.30, 0.30, 0.30, 1.0] });
                    p.round(if on { sx + sw - hh + 2.0 } else { sx + 2.0 }, yc - hh * 0.5 + 2.0, hh - 4.0, hh - 4.0, (hh - 4.0) * 0.5, if on { [1.0; 4] } else { [0.65, 0.65, 0.65, 1.0] });
                    p.text(rowf, if on { "ON" } else { "OFF" }, sx - 9.0, yc, cap, if on || sel { c } else { dim }, Align::Right, sh);
                }
                Kind::Pick | Kind::Step => {
                    let (l, rr) = (186.0, PW - M);
                    if sheets {
                        p.art(S13, ARROW_L, l, yc - 6.0, 9.0, 12.0, c);
                        p.art(S13, ARROW_R, rr - 9.0, yc - 6.0, 9.0, 12.0, c);
                    } else {
                        p.text(rowf, "<", l, yc, cap, c, Align::Left, sh);
                        p.text(rowf, ">", rr, yc, cap, c, Align::Right, sh);
                    }
                    let t = fit(rowf, &put(&s.info.value[i]), cap / 0.68, rr - l - 28.0);
                    p.text(rowf, &t, (l + rr) * 0.5, yc, cap, c, Align::Center, sh);
                }
                Kind::Action => {}
            }
        }
        p.solid(M, HEAD + RH * 6.0 + GAP * 0.5, PW - M * 2.0, 1.0, [rule[0], rule[1], rule[2], 0.35]);
        let fy = ph - FOOT;
        p.solid(M, fy + 5.0, PW - M * 2.0, 1.0, [rule[0], rule[1], rule[2], 0.45]);
        let row = ROWS[s.sel.min(N - 1)];
        let (help, hc) = if s.msg.1 > 0.0 { (s.msg.0.clone(), if sr2 { yellow } else { gold }) } else {
            (match s.info.why[row as usize] { Some(w) => format!("Not available: {w}."), None => row.help().to_owned() }, white)
        };
        let mut lines = wrap(body, &help, 11.0, PW - M * 2.0);
        if lines.len() > 2 { lines.truncate(2); lines[1].push_str("..."); }
        for (i, l) in lines.iter().enumerate() { p.text(body, l, M, fy + 18.0 + 17.0 * i as f32, 11.0, hc, Align::Left, true); }
        let hints: &[(Act, &str)] = match row.kind() {
            _ if s.info.why[row as usize].is_some() => &[(Act::UpDown, "Move"), (Act::Back, "Close")],
            Kind::Pick => &[(Act::UpDown, "Move"), (Act::LeftRight, "Change"), (Act::Accept, "Use"), (Act::Back, "Close")],
            Kind::Step => &[(Act::UpDown, "Move"), (Act::LeftRight, "Change"), (Act::Back, "Close")],
            Kind::Toggle => &[(Act::UpDown, "Move"), (Act::Accept, "On / Off"), (Act::Back, "Close")],
            Kind::Action => &[(Act::UpDown, "Move"), (Act::Accept, "Use"), (Act::Back, "Close")],
        };
        let (gh, gc) = (19.0 * k, 11.0 * k);
        let z = ((PW - M * 2.0) * k / pad::hints_w(body, hints, gh, gc).max(1.0)).min(1.0);
        pad::draw_hints(p.q, body, hints, x + M * k, y + (ph - 17.0) * k, gh * z, gc * z, white, false);
        if !sr2 && sheets { p.art(S13, FLEUR, PW * 0.5 - 90.0, -14.0, 180.0, 28.0, [1.0; 4]); }
    });
}

/// Text cut to a width, with "..." at the end.
fn fit(f: &sr_ui::FontAtlas, t: &str, px: f32, w: f32) -> String {
    let k = px / f.font.height().max(1) as f32;
    if f.font.measure(t) * k <= w { return t.to_owned(); }
    let mut s = t.to_owned();
    while !s.is_empty() && f.font.measure(&format!("{s}...")) * k > w { s.pop(); }
    format!("{s}...")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_in_order_and_start_off() {
        for (i, r) in ROWS.iter().enumerate() { assert_eq!(*r as usize, i); }
        assert_eq!(ON.load(Relaxed), 0, "no cheat may be on at start");
        assert!(!open());
        assert!(!sprint2() && !never_wanted2());
        // off: a script's wish for the player's invulnerable flag goes through untouched
        assert!(player_invuln2(true) && !player_invuln2(false));
    }

    #[test]
    fn cash_floor_only_rises() {
        assert_eq!(hold_cash(0, 500), (CASH_FLOOR, Some(CASH_FLOOR)));
        assert_eq!(hold_cash(CASH_FLOOR, CASH_FLOOR), (CASH_FLOOR, None));
        assert_eq!(hold_cash(CASH_FLOOR, CASH_FLOOR - 300), (CASH_FLOOR, Some(CASH_FLOOR)));
        assert_eq!(hold_cash(CASH_FLOOR, 2_000_000), (2_000_000, None)); // earned money is kept
        assert_eq!(hold_cash(2_000_000, 1_999_000), (2_000_000, Some(2_000_000)));
    }

    #[test]
    fn respect_is_a_full_bar() {
        let bar = crate::activity145::RESPECT_BAR;
        for spent in [0, bar, 3 * bar, 3 * bar + 1] {
            let p = crate::activity145::Progress { respect: full_respect(spent, bar), spent, ..Default::default() };
            assert!(p.bar() > 0.99, "spent {spent}: bar {}", p.bar());
            assert!(p.bars() >= 99);
            assert_eq!(p.respect % bar, bar - 1);
        }
    }

    #[test]
    fn one_best_weapon_per_slot() {
        let l = |s: &str, n: &str, v: f32| (s.to_owned(), n.to_owned(), v);
        assert_eq!(best_per_slot(vec![l("b", "x", 1.0), l("a", "y", 5.0), l("a", "z", 9.0), l("b", "w", 1.0)]), ["z", "w"]);
    }

    #[test]
    fn notoriety_is_held_at_zero_over_a_script_minimum() {
        let mut n = sr_gameplay::notoriety::Notoriety::default();
        for f in Faction::ALL { n.set_min(f, 100.0, 0.0); n.set_points(f, 5000.0, 0.0); assert!(n.get_level(f) > 0); }
        quiet1(&mut n);
        for f in Faction::ALL {
            assert_eq!((n.get_level(f), n.get_points(f)), (0, 0.0));
            assert_eq!(n.state(f).min_points, 100.0);
            assert!(n.tick(1.0, 0.0).is_empty(), "nobody is sent");
        }
    }

    #[test]
    fn texts_and_steps() {
        assert_eq!(money(1_234_567), "$1,234,567");
        assert_eq!(money(999), "$999");
        assert_eq!((step(0, -1, 5), step(4, 1, 5), step(0, 1, 0)), (4, 0, 0));
        assert_eq!(clock(25.5), "01:30");
        assert_eq!(on_screen("Health is full | 1 -> 2"), "Health is full");
        assert_eq!(tidy("car_2dr_compact04"), "2dr Compact04");
        let mut m = HashMap::new();
        car_names("<Table><Vehicle><Name>car_A</Name><Display_Name>Aa Bb</Display_Name></Vehicle><Vehicle><Name>x</Name></Vehicle></Table>", &mut m);
        assert_eq!((m.get("car_a").map(String::as_str), m.len()), (Some("Aa Bb"), 1));
        let r = [[0.0, 0.0, 10.0, 10.0], [0.0, 10.0, 10.0, 10.0]];
        assert_eq!((hit(&r, [5.0, 12.0]), hit(&r, [50.0, 5.0])), (Some(1), None));
        for r in ROWS { assert!(!r.label().is_empty() && !r.help().is_empty()); }
    }
}
