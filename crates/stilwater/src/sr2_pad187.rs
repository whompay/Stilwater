// SPDX-License-Identifier: Apache-2.0
//! pad187: game pad in SR2 play (walking, fighting, driving, map, shops, prompts, creator, cutscenes).
//!
//! VERIFIED layout: retail control_scheme_text.xtbl "Scheme A".
//! on foot  LS move, RS camera, RT primary / LT secondary attack, LB grab (tap = quick throw), RB sprint, A reload / pick up,
//!          X jump, Y action, B (hold) weapon radial + LS pick, LS click crouch, RS click fine aim, Start pause, Back map.
//! vehicle  LS steer, A accelerate, X brake / reverse, LT handbrake, RT primary attack, RB look back, RS click horn, Y get out,
//!          d-pad left / right radio.
//! Not in the engine for SR2 (no key either): recruit, taunt, compliment, cancel activity, cruise control, hydraulics.
//! GUESSED: stick thresholds and camera speeds (= the SR1 pad), A or Start skips a cutscene, Start / A closes a tutorial.
//! The pad presses the keys / mouse buttons of the same action, so the game code is shared with the keyboard.
//! STILWATER_SR2PAD187=0 = old (pad only in the pause menu + radio).
//! QA: STILWATER_PAD187_QA="t:secs:mask(hex):lx:ly:rx:ry ..." = fake pad, clock from the first SR2 frame.

use super::app_pad::{PAD_PITCH_DPS, PAD_YAW_DPS, STICK_KEY, WALK_MAX};
use super::Running;
use crate::input_device::{self as pad, PadFrame};
use std::cell::Cell;
use std::collections::HashSet;
use std::sync::OnceLock;
use winit::event::MouseButton;
use winit::keyboard::KeyCode as K;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2PAD187").map_or(true, |v| v.trim() != "0"))
}

thread_local! { static STEER: Cell<Option<f32>> = const { Cell::new(None) }; }

/// The player's car controls: the stick's own deflection instead of the full-lock A / D keys.
pub(crate) fn steer187(mut c: sr_vehicle::sim::Controls) -> sr_vehicle::sim::Controls {
    if let Some(s) = STEER.with(Cell::get) && s.abs() > 0.01 { c.steer = s.clamp(-1.0, 1.0); }
    c
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Ctx {
    #[default]
    OnFoot,
    Vehicle,
    Fly,
    Cutscene,
    Tutorial,
    /// dialog, mission end screen, shop
    Menu,
    Creator,
    Map,
}

impl Ctx {
    fn play(self) -> bool { matches!(self, Ctx::OnFoot | Ctx::Vehicle | Ctx::Fly) }
}

/// One frame of pad input as keys / mouse buttons.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Map187 {
    /// held keys
    pub keys: Vec<K>,
    /// one key press each
    pub tap: Vec<K>,
    /// left, right, middle mouse button
    pub mouse: [bool; 3],
    pub action: bool,
    pub steer: Option<f32>,
    pub wheel: Option<(f32, f32)>,
    pub look: bool,
}

pub(crate) fn map187(f: &PadFrame, ctx: Ctx, nav: Option<u32>) -> Map187 {
    let mut m = Map187::default();
    let (h, p) = (|b: u32| f.held & b != 0, |b: u32| f.pressed & b != 0);
    let stick = |m: &mut Map187, y: bool| {
        if y && f.ly > STICK_KEY { m.keys.push(K::KeyW); }
        if y && f.ly < -STICK_KEY { m.keys.push(K::KeyS); }
        if f.lx > STICK_KEY { m.keys.push(K::KeyD); }
        if f.lx < -STICK_KEY { m.keys.push(K::KeyA); }
    };
    m.look = ctx.play();
    match ctx {
        Ctx::OnFoot => {
            if h(pad::B) {
                m.keys.push(K::KeyQ);
                m.wheel = Some((f.lx, f.ly));
            } else {
                stick(&mut m, true);
                let mag = f.lx.hypot(f.ly);
                if mag > STICK_KEY && mag < WALK_MAX && !h(pad::RB) { m.keys.push(K::AltLeft); }
            }
            for (b, k) in [(pad::RB, K::ShiftLeft), (pad::X, K::Space), (pad::LB, K::ControlLeft), (pad::A, K::KeyR)] { if h(b) { m.keys.push(k); } }
            m.mouse = [h(pad::RT), h(pad::LT), h(pad::RS)];
            if p(pad::LS) { m.tap.push(K::KeyC); }
            m.action = p(pad::Y);
        }
        Ctx::Vehicle => {
            stick(&mut m, false);
            m.steer = Some(-f.lx); // > 0 = left
            for (b, k) in [(pad::A, K::KeyW), (pad::X, K::KeyS), (pad::LT, K::Space), (pad::RB, K::KeyX), (pad::RS, K::KeyH)] { if h(b) { m.keys.push(k); } }
            m.mouse[0] = h(pad::RT);
            m.action = p(pad::Y);
        }
        Ctx::Fly => stick(&mut m, true),
        Ctx::Cutscene => if p(pad::A | pad::START) { m.tap.push(K::Enter); },
        Ctx::Tutorial => if p(pad::A | pad::START) { m.tap.push(K::Escape); },
        Ctx::Menu | Ctx::Creator => {
            match nav {
                Some(pad::DPAD_UP) => m.tap.push(K::ArrowUp),
                Some(pad::DPAD_DOWN) => m.tap.push(K::ArrowDown),
                Some(pad::DPAD_LEFT) => m.tap.push(K::ArrowLeft),
                Some(pad::DPAD_RIGHT) => m.tap.push(K::ArrowRight),
                _ => {}
            }
            for (b, k) in [(pad::A, K::Enter), (pad::B, K::Escape), (pad::LB | pad::LT, K::PageUp), (pad::RB | pad::RT, K::PageDown)] { if p(b) { m.tap.push(k); } }
        }
        Ctx::Map => {
            stick(&mut m, true);
            if h(pad::LT) { m.keys.push(K::PageDown); }
            if h(pad::RT) { m.keys.push(K::PageUp); }
            for (b, k) in [(pad::DPAD_LEFT, K::ArrowLeft), (pad::DPAD_RIGHT, K::ArrowRight), (pad::A, K::Enter), (pad::B | pad::BACK | pad::START, K::KeyM)] { if p(b) { m.tap.push(k); } }
        }
    }
    if ctx.play() {
        if p(pad::START) { m.tap.push(K::Escape); } else if p(pad::BACK) { m.tap.push(K::KeyM); }
    }
    m
}

/// What the pad drives now + the buttons to ignore until they are let go (B that left a shop must not open the radial).
#[derive(Default)]
pub(super) struct Glue187 {
    ctx: Ctx,
    mute: u32,
    mouse: [bool; 3],
}

const MOUSE: [MouseButton; 3] = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];

impl Glue187 {
    fn filter(&mut self, f: PadFrame, ctx: Ctx) -> PadFrame {
        if ctx != self.ctx && !(ctx.play() && self.ctx.play()) { self.mute = f.held; }
        self.ctx = ctx;
        self.mute &= f.held;
        PadFrame { held: f.held & !self.mute, pressed: f.pressed & !self.mute, ..f }
    }
    /// Let go of the mouse buttons the pad holds.
    pub(super) fn release(&mut self) {
        STEER.with(|s| s.set(None));
        for (b, d) in MOUSE.iter().zip(&mut self.mouse) { if std::mem::take(d) { crate::sr2_combat::mouse57(*b, false); } }
    }
}

impl Running {
    fn ctx187(&self) -> Ctx {
        use crate::{sr2_hud59 as hud, sr2_shop87, sr2_store89};
        let Some(m) = self.sr2.as_ref() else { return Ctx::Menu };
        if m.creator.is_some() { Ctx::Creator }
        else if m.cutscene.is_some() { Ctx::Cutscene }
        else if hud::ui62_open() & 1 != 0 { Ctx::Tutorial }
        else if hud::modal67() || hud::ui62_open() != 0 || sr2_store89::open89() || sr2_shop87::modal87() { Ctx::Menu }
        else if crate::sr2_map64::is_open() { Ctx::Map }
        else if m.mode == crate::sr2_map::Sr2Mode::Fly { Ctx::Fly }
        else if m.veh65.driving() || m.traffic77.driving() { Ctx::Vehicle }
        else { Ctx::OnFoot }
    }

    /// The pause menu has the pad: what is held now does nothing after it closes.
    pub(super) fn pad187_paused(&mut self, f: &PadFrame) { self.pad_release(); self.pad.p187.filter(*f, Ctx::Menu); }

    /// One SR2 game frame with the pad (no pause menu, no trainer).
    pub(super) fn pad187_frame(&mut self, f: PadFrame, nav: Option<u32>, dt: f32) {
        let ctx = self.ctx187();
        if ctx != self.pad.p187.ctx { log::info!("pad187: {:?} -> {ctx:?}", self.pad.p187.ctx); }
        let f = self.pad.p187.filter(f, ctx);
        let mut m = map187(&f, ctx, nav);
        if matches!(ctx, Ctx::Menu | Ctx::Creator) && f.pressed & pad::X != 0 && !crate::sr2_shop87::modal87() { m.tap.push(K::Space); } // alt_select (the shop lists buy with Space)
        let want: HashSet<K> = m.keys.iter().copied().collect();
        for k in self.pad.keys.difference(&want) { self.keys.remove(k); }
        self.keys.extend(&want);
        self.pad.keys = want;
        STEER.with(|s| s.set(m.steer));
        let wheel = crate::sr2_wheel82::open82();
        if !wheel { // the radial swallows clicks, also a release
            m.mouse[2] &= crate::sr2_gun70::armed(); // unarmed the middle button is a kick
            for i in 0..3 {
                if m.mouse[i] != self.pad.p187.mouse[i] { self.pad.p187.mouse[i] = m.mouse[i]; crate::sr2_combat::mouse57(MOUSE[i], m.mouse[i]); }
            }
        }
        if let Some((x, y)) = m.wheel { crate::sr2_wheel82::stick187(x, y); }
        if m.look && !wheel && (f.rx != 0.0 || f.ry != 0.0) && let Some(map) = self.sr2.as_mut() {
            let o = self.frontend.options;
            let c = |v: f32| v * v.abs();
            map.camera.rotate(-c(f.rx) * PAD_YAW_DPS * o.sensitivity * dt, c(f.ry) * PAD_PITCH_DPS * o.sensitivity * if o.invert_look { -1.0 } else { 1.0 } * dt);
        }
        if ctx == Ctx::Creator && f.rx != 0.0 && let Some(c) = self.sr2.as_mut().and_then(|m| m.creator.as_mut()) { c.spin += f.rx * 3.0 * dt; }
        if m.action {
            // Y: doors, counters, revive like E; else the car like F
            if ctx == Ctx::Vehicle || !self.sr2_key55(K::KeyE) { self.sr2_key55(K::KeyF); }
        }
        for k in m.tap {
            if !self.gamesel56_key(k, true, false) { self.sr2_key55(k); }
            if self.gamesel56_paused() { self.pad187_paused(&f); break; }
        }
    }
}

/// Picture of a control on the pad in use, for `{X_IMG}` in retail lines: (sheet image, plain name). None = keyboard.
pub(crate) fn glyph187(token: &str) -> Option<(&'static str, &'static str)> {
    if !on() || !pad::using_pad() { return None; }
    glyph(token, pad::using_ps())
}

/// The PC key pictures vint_lib.lua (get_a_button ...) gives every retail menu, and the 360 names baked into some documents
/// (pause_map), -> the button of the same function on the device in use.
pub(crate) fn hint187(image: &str) -> Option<&'static str> {
    if !image.starts_with("ui_ctrl_") || !on() { return None; }
    if !pad::using_pad() { return (image == "ui_ctrl_360_btn_b").then_some("ui_ctrl_pc_key_esc"); } // pause_map
    hint(image, pad::using_ps())
}

fn hint(image: &str, ps: bool) -> Option<&'static str> {
    let (x, p) = match image {
        "ui_ctrl_pc_btn_enter" | "ui_ctrl_pc_key_enter" | "ui_ctrl_360_btn_a" => ("play180_btn_a", "play180_btn_a"),
        "ui_ctrl_pc_btn_x" | "ui_ctrl_360_btn_x" => ("play180_btn_x", "ui_ctrl_ps3_btn_square"),
        "ui_ctrl_pc_key_esc" | "ui_ctrl_360_btn_b" => ("ui_ctrl_360_btn_b", "ui_ctrl_ps3_btn_circle"),
        "ui_ctrl_pc_key_e" => ("ui_ctrl_360_btn_y", "ui_ctrl_ps3_btn_triangle"),
        "ui_ctrl_pc_key_ctrl" => ("ui_ctrl_360_btn_lt", "ui_ctrl_ps3_btn_l1"),
        "ui_ctrl_pc_key_shift" => ("ui_ctrl_360_btn_rt", "ui_ctrl_ps3_btn_r1"),
        "ui_ctrl_pc_mouse" => ("ui_ctrl_360_btn_rs", "ui_ctrl_ps3_btn_r3"),
        "ui_ctrl_pc_dpad_lr" | "ui_ctrl_360_dpad_lr" => ("ui_ctrl_360_dpad_lr", "ui_ctrl_ps3_dpad_lr"),
        _ => return None,
    };
    Some(if ps { p } else { x })
}

fn glyph(token: &str, ps: bool) -> Option<(&'static str, &'static str)> {
    let (x, p) = match token {
        "PAUSE_MENU_IMG" => (("ui_ctrl_360_btn_start", "Start"), ("ui_ctrl_ps3_btn_start", "Options")),
        "ATTACK_PRIMARY_IMG" => (("ui_ctrl_360_btn_rt", "RT"), ("ui_ctrl_ps3_btn_r2", "R2")),
        "ATTACK_SECONDARY_IMG" => (("ui_ctrl_360_btn_lt", "LT"), ("ui_ctrl_ps3_btn_l2", "L2")),
        "SPRINT_IMG" => (("ui_ctrl_360_btn_rb", "RB"), ("ui_ctrl_ps3_btn_r1", "R1")),
        // SR2 PC points 360 A / X and PS3 cross at the Enter key (sr2_vint::image)
        "MENU_SELECT_IMG" | "RELOAD_IMG" => (("play180_btn_a", "A"), ("play180_btn_a", "Cross")),
        "JUMP_IMG" | "JUMP_CLIMB_IMG" => (("play180_btn_x", "X"), ("ui_ctrl_ps3_btn_square", "Square")),
        "MENU_BACK_IMG" | "WEAPON_MENU_IMG" => (("ui_ctrl_360_btn_b", "B"), ("ui_ctrl_ps3_btn_circle", "Circle")),
        "WEAPON_SELECT_IMG" => (("ui_ctrl_360_btn_ls", "LS"), ("ui_ctrl_ps3_btn_l3", "Left Stick")),
        "CROUCH_IMG" => (("ui_ctrl_360_btn_ls", "LS"), ("ui_ctrl_ps3_btn_l3", "L3")),
        "ACTION_IMG" => (("ui_ctrl_360_btn_y", "Y"), ("ui_ctrl_ps3_btn_triangle", "Triangle")),
        "MAP_IMG" => (("ui_ctrl_360_btn_back", "Back"), ("ui_ctrl_ps3_btn_select", "Create")),
        "FINE_AIM_IMG" | "SHOULDER_CAMERA_IMG" => (("ui_ctrl_360_btn_rs", "RS"), ("ui_ctrl_ps3_btn_r3", "R3")),
        _ => return None,
    };
    Some(if ps { p } else { x })
}

/// QA pad frame (None = the real pad).
pub(super) fn qa187(dt: f32) -> Option<PadFrame> {
    static Q: OnceLock<Vec<[f32; 7]>> = OnceLock::new();
    thread_local! { static T: Cell<(f32, u32)> = const { Cell::new((0.0, 0)) }; }
    let q = Q.get_or_init(|| std::env::var("STILWATER_PAD187_QA").unwrap_or_default().split_whitespace().map(|s| {
        let mut v = [0.0; 7];
        for (i, x) in s.split(':').take(7).enumerate() { v[i] = if i == 2 { u32::from_str_radix(x, 16).unwrap_or(0) as f32 } else { x.parse().unwrap_or(0.0) }; }
        v
    }).collect());
    if q.is_empty() { return None; }
    let (t, prev) = T.with(Cell::get);
    let mut f = PadFrame { connected: true, ..Default::default() };
    for v in q.iter().filter(|v| t >= v[0] && t < v[0] + v[1]) {
        f.held |= v[2] as u32;
        (f.lx, f.ly, f.rx, f.ry) = (f.lx + v[3], f.ly + v[4], f.rx + v[5], f.ry + v[6]);
    }
    f.pressed = f.held & !prev;
    if f.held != prev { log::info!("pad187 qa: {t:.1} s held {:x}", f.held); }
    T.with(|c| c.set((t + dt, f.held)));
    Some(f)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fr(held: u32, lx: f32, ly: f32) -> PadFrame { PadFrame { connected: true, held, pressed: held, lx, ly, ..Default::default() } }

    #[test]
    fn pad187_on_foot_scheme_a() {
        let m = map187(&fr(pad::RB | pad::X | pad::LB | pad::A, 0.0, 1.0), Ctx::OnFoot, None);
        assert_eq!(m.keys, [K::KeyW, K::ShiftLeft, K::Space, K::ControlLeft, K::KeyR]);
        assert_eq!(map187(&fr(pad::RT, 0.0, 0.0), Ctx::OnFoot, None).mouse, [true, false, false]);
        assert_eq!(map187(&fr(pad::LT | pad::RS, 0.0, 0.0), Ctx::OnFoot, None).mouse, [false, true, true]);
        assert_eq!(map187(&fr(pad::LS, 0.0, 0.0), Ctx::OnFoot, None).tap, [K::KeyC]);
        assert_eq!(map187(&fr(pad::BACK, 0.0, 0.0), Ctx::OnFoot, None).tap, [K::KeyM]);
        assert_eq!(map187(&fr(0, 0.0, 0.4), Ctx::OnFoot, None).keys, [K::KeyW, K::AltLeft]); // half push = walk
        let m = map187(&fr(pad::B, 1.0, 0.0), Ctx::OnFoot, None); // the stick picks a weapon, the player stands
        assert_eq!((m.keys, m.wheel), (vec![K::KeyQ], Some((1.0, 0.0))));
    }

    #[test]
    fn pad187_vehicle_scheme_a() {
        let m = map187(&fr(pad::A | pad::LT | pad::RB | pad::RS, -0.5, 1.0), Ctx::Vehicle, None);
        assert_eq!(m.keys, [K::KeyA, K::KeyW, K::Space, K::KeyX, K::KeyH]);
        assert_eq!((m.steer, m.mouse), (Some(0.5), [false; 3]));
        assert!(map187(&fr(pad::Y, 0.0, 0.0), Ctx::Vehicle, None).action);
        STEER.with(|s| s.set(Some(0.5)));
        assert_eq!(steer187(sr_vehicle::sim::Controls { steer: 1.0, ..Default::default() }).steer, 0.5);
        Glue187::default().release();
        assert_eq!(steer187(sr_vehicle::sim::Controls { steer: 1.0, ..Default::default() }).steer, 1.0);
    }

    #[test]
    fn pad187_menus_do_not_leak_into_play() {
        let mut g = Glue187::default();
        assert_eq!(map187(&g.filter(fr(pad::B, 0.0, 0.0), Ctx::Menu), Ctx::Menu, None).tap, Vec::<K>::new()); // still held from play
        g.filter(fr(0, 0.0, 0.0), Ctx::Menu);
        assert_eq!(map187(&g.filter(fr(pad::B, 0.0, 0.0), Ctx::Menu), Ctx::Menu, None).tap, [K::Escape]);
        assert_eq!(g.filter(fr(pad::B, 0.0, 0.0), Ctx::OnFoot).held, 0); // the shop closed, B still down: no radial
        g.filter(fr(0, 0.0, 0.0), Ctx::OnFoot);
        assert_eq!(g.filter(fr(pad::B, 0.0, 0.0), Ctx::OnFoot).held, pad::B);
        assert_eq!(g.filter(fr(pad::A, 0.0, 0.0), Ctx::Vehicle).held, pad::A); // foot <-> car keeps held buttons
    }

    #[test]
    fn pad187_glyphs() {
        assert_eq!(glyph("ACTION_IMG", false).unwrap().1, "Y");
        assert_eq!(glyph("ACTION_IMG", true).unwrap().1, "Triangle");
        assert_eq!(glyph("NOPE_IMG", true), None);
        assert_eq!((hint("ui_ctrl_pc_key_esc", false), hint("ui_ctrl_pc_key_f1", false)), (Some("ui_ctrl_360_btn_b"), None));
        assert_eq!((hint("ui_ctrl_360_btn_a", true), hint("ui_ctrl_360_btn_b", true)), (Some("play180_btn_a"), Some("ui_ctrl_ps3_btn_circle"))); // pause_map
    }
}
