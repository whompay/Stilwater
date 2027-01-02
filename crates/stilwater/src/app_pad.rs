// SPDX-License-Identifier: Apache-2.0
//! pad27: game pad (XInput) -> menus, character creator and in-game controls.
//!
//! Retail SR1 Xbox 360 layout (StrategyWiki "Saints Row/Controls", the 360 manual):
//! on foot  LS move, RS camera, X jump, Y enter car / action, A reload / pick up, B (hold)
//!          weapon radial, RB sprint, LB kick, RT fire / right punch, LT left punch (+ aim
//!          here), LT+RT block, d-pad left/right radio, Start pause.
//!          pers165 EMOTEKEY165 (USER s165): on foot d-pad left = taunt, right = compliment (radio stays in vehicles).
//! vehicle  LS steer, A accelerate, X reverse, LT handbrake, RT drive-by fire, Y exit,
//!          LS click horn, RS camera.
//! The pad is mapped onto the keyboard path (`Running::keys`, `lmb`/`rmb`, combat input), so the
//! player / drive / mission code is unchanged. Analog walk: a half-pushed stick walks (Alt).
//! Env: STILWATER_PAD=0 = no polling.

use super::Running;
use crate::input_device::{self as pad, PadFrame};
use std::collections::HashSet;
use winit::keyboard::KeyCode;

/// Right stick camera speed (degrees / s at full deflection, before Options sensitivity). GUESSED.
pub(super) const PAD_YAW_DPS: f32 = 170.0;
pub(super) const PAD_PITCH_DPS: f32 = 100.0;
/// Stick -> digital key threshold and the walk zone below `WALK_MAX` magnitude.
pub(super) const STICK_KEY: f32 = 0.30;
pub(super) const WALK_MAX: f32 = 0.55;

/// Pad state kept by `Running` (keys the pad holds down in `Running::keys`, fire/aim latches).
#[derive(Default)]
pub struct PadGlue {
    pub pad: pad::Pad,
    pub(super) keys: HashSet<KeyCode>,
    lmb: bool,
    rmb: bool,
    pub(super) p187: super::sr2_pad187::Glue187, // pad187
}

/// Keys the pad holds this frame + one-shot actions (pure: unit-tested).
#[derive(Debug, Default, PartialEq)]
pub struct GameMap {
    pub keys: Vec<KeyCode>,
    pub fire: bool,
    pub aim: bool,
    pub fire_pressed: bool,
    pub alt_pressed: bool,
    pub reload: bool,
    pub kick: bool,
    pub toggle_vehicle: bool,
    pub interact: bool,
    pub pause: bool,
    pub radio: i32,
    /// pers165 EMOTEKEY165: on-foot d-pad left (-1 taunt) / right (+1 compliment).
    pub emote: i32,
    pub wheel_dir: Option<(f32, f32)>,
    /// drive35: analog vehicle steer from LS x (> 0 = left).
    pub steer: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ctx {
    OnFoot,
    Vehicle,
    FreeCam,
    Cinematic,
}

/// Map one pad frame onto the engine's keyboard / mouse inputs.
pub fn game_map(f: &PadFrame, ctx: Ctx) -> GameMap {
    let mut m = GameMap::default();
    let (h, p) = (f.held, f.pressed);
    let mut k = |c: KeyCode| m.keys.push(c);
    let mag = (f.lx * f.lx + f.ly * f.ly).sqrt();
    let stick_keys = |k: &mut dyn FnMut(KeyCode), x_only: bool| {
        if !x_only {
            if f.ly > STICK_KEY { k(KeyCode::KeyW); }
            if f.ly < -STICK_KEY { k(KeyCode::KeyS); }
        }
        if f.lx > STICK_KEY { k(KeyCode::KeyD); }
        if f.lx < -STICK_KEY { k(KeyCode::KeyA); }
    };
    // d-pad doubles as digital movement (menus already use it)
    let dpad = |k: &mut dyn FnMut(KeyCode)| {
        if h & pad::DPAD_UP != 0 { k(KeyCode::KeyW); }
        if h & pad::DPAD_DOWN != 0 { k(KeyCode::KeyS); }
    };
    m.pause = p & pad::START != 0 || p & pad::BACK != 0;
    match ctx {
        Ctx::OnFoot => {
            let radial = h & pad::B != 0;
            if radial {
                k(KeyCode::KeyQ); // wheel20: hold = weapon radial; LS picks the slot
                m.wheel_dir = Some((f.lx, -f.ly));
            } else {
                stick_keys(&mut k, false);
                if crate::peds::homies::on() { // homie30: retail D-pad up = recruit (hold = dismiss)
                    if h & pad::DPAD_UP != 0 { k(KeyCode::KeyY); }
                    if h & pad::DPAD_DOWN != 0 { k(KeyCode::KeyS); }
                } else {
                    dpad(&mut k);
                }
                if mag > 0.0 && mag < WALK_MAX && h & pad::RB == 0 { k(KeyCode::AltLeft); }
            }
            if h & pad::RB != 0 { k(KeyCode::ShiftLeft); }
            if h & pad::X != 0 { k(KeyCode::Space); }
            if h & pad::LS != 0 { k(KeyCode::KeyC); }
            if h & pad::Y != 0 { k(KeyCode::KeyE); } // mission "press E" actions
            if h & pad::LT != 0 && h & pad::RT != 0 { k(KeyCode::KeyG); } // block
            m.fire = h & pad::RT != 0;
            m.aim = h & pad::LT != 0;
            m.fire_pressed = p & pad::RT != 0;
            m.alt_pressed = p & pad::LT != 0;
            m.reload = p & pad::A != 0;
            m.kick = p & pad::LB != 0;
            m.toggle_vehicle = p & pad::Y != 0;
            m.interact = p & pad::Y != 0;
        }
        Ctx::Vehicle => {
            stick_keys(&mut k, true);
            m.steer = Some(-f.lx); // drive35: analog steer (drive.rs pad_steer35)
            if h & pad::A != 0 { k(KeyCode::KeyW); }
            if h & pad::X != 0 { k(KeyCode::KeyS); }
            if h & pad::LT != 0 { k(KeyCode::Space); }
            if h & pad::LS != 0 { k(if crate::sfx::audio33_on() { KeyCode::KeyX } else { KeyCode::KeyQ }); } // horn (audio33: KeyX)
            m.fire = h & pad::RT != 0;
            m.fire_pressed = p & pad::RT != 0;
            m.toggle_vehicle = p & pad::Y != 0;
        }
        Ctx::FreeCam => {
            stick_keys(&mut k, false);
            dpad(&mut k);
            if h & pad::RT != 0 { k(KeyCode::KeyE); }
            if h & pad::LT != 0 { k(KeyCode::ControlLeft); }
            if h & pad::RB != 0 { k(KeyCode::ShiftLeft); }
        }
        Ctx::Cinematic => {
            if h & (pad::A | pad::START) != 0 { k(KeyCode::Enter); } // skip
            m.pause = false;
        }
    }
    if ctx == Ctx::OnFoot && crate::pers159::emotekey165_on() { // pers165 EMOTEKEY165: on foot the d-pad sides emote, not the radio
        if p & pad::DPAD_RIGHT != 0 { m.emote = 1; }
        if p & pad::DPAD_LEFT != 0 { m.emote = -1; }
    } else if ctx != Ctx::Cinematic {
        if p & pad::DPAD_RIGHT != 0 { m.radio = 1; }
        if p & pad::DPAD_LEFT != 0 { m.radio = -1; }
    }
    m
}

impl Running {
    /// pad27: poll the pad once per frame (call before the keys are read). True = quit the game.
    /// play180: SR2 mode never reached `pad_frame`, so its pause menu had no controller support. Menu only: Start opens the
    /// pause menu, then the pad works like the keys of the same screens (play itself: sr2_pad187.rs).
    pub(super) fn sr2_pad180(&mut self, dt: f32) {
        let on187 = super::sr2_pad187::on();
        if !crate::sr2_audio180::on() && !on187 { return; }
        let mut f = self.pad.pad.poll(dt);
        if let Some(q) = super::sr2_pad187::qa187(dt) { f = q; } // pad187 QA only
        self.trainer184_qa_pad(&mut f);
        if !f.connected { if on187 { self.pad_release(); } return; }
        if self.trainer184_pad(&f, dt) { if on187 { self.pad187_paused(&f); } return; } // trainer184
        let nav = self.pad.pad.nav_repeat(&f, dt);
        if !self.gamesel56_paused() {
            if on187 { self.pad187_frame(f, nav, dt); }
            else if f.pressed & pad::START != 0 && self.sr2.as_ref().is_some_and(|m| m.creator.is_none()) { self.gamesel56_key(KeyCode::Escape, true, false); }
            for (b, next) in [(pad::DPAD_LEFT, false), (pad::DPAD_RIGHT, true)] { if f.pressed & b != 0 { crate::sr2_radio181::key181(next); } } // radio181: retail vehicle control scheme
            return;
        }
        if on187 { self.pad187_paused(&f); }
        if crate::sr2_audio180::pad(&f, nav) { return; }
        if self.frontend.sr2_map_tab98() {
            // map98 keys: left stick pans, LT / RT zoom out / in, d-pad = filter, A = waypoint
            for (b, k) in [(pad::LS_UP, KeyCode::KeyW), (pad::LS_DOWN, KeyCode::KeyS), (pad::LS_LEFT, KeyCode::KeyA), (pad::LS_RIGHT, KeyCode::KeyD), (pad::LT, KeyCode::PageDown), (pad::RT, KeyCode::PageUp)] {
                crate::sr2_map64::pause_key98(k, f.held & b != 0);
            }
            for (b, k) in [(pad::DPAD_LEFT, KeyCode::ArrowLeft), (pad::DPAD_RIGHT, KeyCode::ArrowRight), (pad::A, KeyCode::Enter)] { if f.pressed & b != 0 { crate::sr2_map64::pause_key98(k, true); } }
        }
        let map = self.frontend.sr2_map_tab98();
        let g = if map { let m = pad::B | pad::BACK | pad::START | pad::LB | pad::RB; PadFrame { held: f.held & m, pressed: f.pressed & m, ry: 0.0, ..f } } else { f };
        let packs = self.cs_packs.clone();
        for k in pad::menu_keys(&g, if map { None } else { nav }) {
            crate::sfx::menu_key(k);
            let a = self.frontend.key(k);
            if self.menu_action(a, packs.as_deref()) { self.flow_done = true; }
            if !self.frontend.open() { break; }
        }
    }

    pub(super) fn pad_frame(&mut self, dt: f32) -> bool {
        let mut f = self.pad.pad.poll(dt);
        let b165 = crate::pers159::QA_PAD165.swap(0, std::sync::atomic::Ordering::Relaxed); // pers165 QA: fake d-pad press
        if b165 != 0 { f = PadFrame { connected: true, held: f.held | b165, pressed: f.pressed | b165, ..f }; }
        if let Some(q) = crate::replay170::qa_pad171() { f = q; } // main171 REPLAY171 QA only: fake pad for the replay editor
        if crate::doors::QA_PAD117.swap(false, std::sync::atomic::Ordering::Relaxed) { // fix117 PADDOOR117 QA only
            f = PadFrame { connected: true, held: f.held | pad::Y, pressed: f.pressed | pad::Y, ..f };
            log::info!("paddoor117 QA: fake pad Y press (prompt {})", self.door_prompt115.is_some());
        }
        // pause29 (item C): pause MAP tab: left stick pans, LT zoom out / RT zoom in (or right stick y);
        // the stick / triggers then do not navigate (d-pad still changes the filter, LB/RB the tab, A waypoint).
        let on_map = f.connected && self.frontend.map_open();
        self.frontend.map_pad = if on_map { [f.lx, -f.ly, (f.lt - f.rt + if crate::map55::on() { f.ry } else { -f.ry }).clamp(-1.0, 1.0)] /* map55: retail RS up = zoom OUT (map55r capture) */ } else { [0.0; 3] };
        let f = if on_map {
            let mut g = f;
            let m = !(pad::LT | pad::RT | pad::LS_UP | pad::LS_DOWN | pad::LS_LEFT | pad::LS_RIGHT);
            g.held &= m;
            g.pressed &= m;
            g
        } else { f };
        if !f.connected {
            self.pad_release();
            return false;
        }
        if self.trainer184_pad(&f, dt) { return false; } // trainer184: LS + RS opens, then the pad drives the menu
        if crate::replay170::editing() && crate::replay170::v2_on() { self.pad_release(); crate::replay170::pad171(&f); return false; } // main171 REPLAY171: the pad drives the replay editor
        let nav = self.pad.pad.nav_repeat(&f, dt);
        let packs = self.cs_packs.clone();
        if self.frontend.open() {
            self.pad_release();
            if self.frontend.screen == crate::frontend::Screen::Creator {
                let acts = pad::creator_actions(&f, nav);
                for a in acts {
                    let exit = match self.frontend.creator.as_mut() {
                        Some(c) => c.act(a),
                        None => break,
                    };
                    self.creator7_exit(exit, packs.as_deref());
                    if self.frontend.screen != crate::frontend::Screen::Creator {
                        break;
                    }
                }
                // RS: rotate (x) / zoom (y), like the mouse drag + wheel
                if let Some(c) = self.frontend.creator.as_mut().filter(|_| self.frontend.screen == crate::frontend::Screen::Creator) {
                    if f.rx != 0.0 {
                        c.orbit(f.rx * 260.0 * dt, 0.0);
                    }
                    if f.ry != 0.0 {
                        c.zoom(f.ry * 3.0 * dt);
                    }
                }
                return false;
            }
            for k in pad::menu_keys(&f, nav) {
                crate::sfx::menu_key(k); // audio12: same clicks as the keyboard
                let a = self.frontend.key(k);
                if self.menu_action(a, packs.as_deref()) {
                    return true;
                }
                if !self.frontend.open() {
                    break;
                }
            }
            return false;
        }
        let ctx = if self.cutscene9_active() || self.mission.end_screen_active() { // comp110: A = continue on the end screen
            Ctx::Cinematic
        } else if !self.player.active {
            Ctx::FreeCam
        } else if self.player.in_vehicle() || self.drive.driving() {
            Ctx::Vehicle
        } else {
            Ctx::OnFoot
        };
        let store = self.shops.menu_open();
        let mut m = if store { GameMap::default() } else { game_map(&f, ctx) };
        if ctx == Ctx::Vehicle && !store && self.bikes.riding() { crate::sr1fix57::pad_bike_trick(f.lx, f.ly, &mut m.keys); } // sr1fix57 PADTRICK57: LS back = wheelie, forward = stoppie lean
        if store {
            self.store_rs143 = (f.rx, f.ry); // cam143: RS = rotate / zoom (CONTROL_ZOOM_AND_ROTATE)
            if crate::shops::surgeon143::editing() {
                let mut key = |c: KeyCode| { let _ = self.shops.key(c, &mut self.combat); };
                if f.pressed & pad::X != 0 { key(KeyCode::KeyX); }
                if f.pressed & pad::Y != 0 { key(KeyCode::KeyY); }
            }
            if nav.is_some() || f.pressed != 0 { crate::store_mouse178::keys_used(); } // ui178
            // store menu: d-pad / stick select, A buy, B leave (the store reads keys W/S/E/Q)
            let mut key = |c: KeyCode| { let _ = self.shops.key(c, &mut self.combat); };
            match nav {
                Some(pad::DPAD_UP) => key(KeyCode::KeyW),
                Some(pad::DPAD_DOWN) => key(KeyCode::KeyS),
                Some(pad::DPAD_LEFT) if crate::shops::retail() => key(KeyCode::KeyA), // shop30: category tabs
                Some(pad::DPAD_RIGHT) if crate::shops::retail() => key(KeyCode::KeyD),
                _ => {}
            }
            if crate::shops::retail() {
                // shop30: A purchase / yes, B back, LB/RB (LT/RT) tabs
                if f.pressed & pad::A != 0 { key(KeyCode::Enter); }
                if f.pressed & pad::B != 0 { key(KeyCode::Escape); }
                if f.pressed & (pad::LB | if crate::store_mouse178::on() { pad::LT } else { 0 }) != 0 { key(KeyCode::KeyQ); } // ui178: + LT / RT = the caps on the screen
                if f.pressed & (pad::RB | if crate::store_mouse178::on() { pad::RT } else { 0 }) != 0 { key(KeyCode::KeyE); }
            } else {
            if f.pressed & pad::A != 0 { key(KeyCode::KeyE); }
            if f.pressed & pad::B != 0 { key(KeyCode::KeyQ); }
            }
            m.pause = f.pressed & pad::START != 0;
        }
        if crate::item168::on() && !store && self.combat.wheel.held { // wheel168 (#307): while the radial is held the d-pad picks items (no emote / radio / recruit)
            if let Some(d) = crate::item168::dpad_dir(f.pressed) { self.combat.item_press168(d); }
            m.emote = 0;
            m.radio = 0;
            m.keys.retain(|k| *k != KeyCode::KeyY);
        }
        if m.pause {
            self.pad_release();
            self.set_capture(false);
            self.frontend.pause();
            self.keys.clear();
            self.lmb = false;
            self.rmb = false;
            return false;
        }
        // held keys: release what the pad held last frame and no longer holds
        let want: HashSet<KeyCode> = m.keys.iter().copied().collect();
        for k in self.pad.keys.difference(&want) {
            self.keys.remove(k);
        }
        for k in &want {
            self.keys.insert(*k);
        }
        self.pad.keys = want;
        self.drive.pad_steer35 = m.steer; // drive35
        if m.fire != self.pad.lmb {
            self.pad.lmb = m.fire;
            self.lmb = m.fire;
        }
        if m.aim != self.pad.rmb {
            self.pad.rmb = m.aim;
            self.rmb = m.aim;
        }
        if m.fire_pressed { self.combat_in.fire_pressed = true; }
        if m.alt_pressed { self.combat_in.alt_pressed = true; }
        if m.reload { let _ = self.combat_in.key(KeyCode::KeyR); }
        if m.kick { let _ = self.combat_in.key(KeyCode::KeyX); }
        if m.radio != 0 { crate::sfx::radio_key(m.radio > 0); }
        if m.emote != 0 && !super::bowl161_app::busy() && !self.death33.busy() { // pers165 EMOTEKEY165
            log::info!("pers165: pad d-pad {} -> {}", if m.emote > 0 { "right" } else { "left" }, if m.emote > 0 { "compliment" } else { "taunt" });
            crate::pers159::trigger(m.emote > 0);
        }
        if let Some((x, y)) = m.wheel_dir {
            // the radial reads accumulated mouse pixels: steer it to the stick direction
            if self.combat.wheel.grabs_mouse() && (x != 0.0 || y != 0.0) {
                if sr_ui::wheel32_on() { self.combat.wheel.stick(x, y) } else { self.combat.wheel.mouse(x * 25.0, y * 25.0) } // hud32: absolute stick (inner ring)
            }
        }
        let call188 = (m.interact || m.toggle_vehicle) && crate::phone188::try_answer(); // phone188: Y answers a ringing phone, it does not get the player out of the car
        if !call188 && (m.interact || m.toggle_vehicle) {
            // eng116 PADDOOR116: pad action (Y) opens the door the retail 'Press %s to open the door.' prompt is on,
            // like E (DOOR115); before shops / cars. DEFAULT OFF at the s116 wrap (not runtime-tested): STILWATER_PADDOOR116=1 opts in.
            let door116 = m.interact && ctx == Ctx::OnFoot && crate::doors::paddoor116_on() /* fix117 PADDOOR117: default ON */
                && self.door_prompt115.is_some() && { let p = self.player.position(); self.doors.open115(p) };
            if door116 { self.door_prompt115 = None; }
            let shop = !door116 && m.interact && ctx == Ctx::OnFoot && self.shops.key(KeyCode::KeyE, &mut self.combat);
            if !shop && !door116 && m.toggle_vehicle {
                // cars53 (U6): pad Y like F: heli / motorbike in reach first, then the nearest car, never a spawned one
                crate::veh_enter::toggle_nearest53(&mut self.drive, &mut self.bikes, &mut self.helis, &self.player);
            }
        }
        // right stick camera (not while the radial holds the view)
        if ctx != Ctx::Cinematic && !self.combat.wheel.grabs_mouse() && (f.rx != 0.0 || f.ry != 0.0) {
            let o = self.frontend.options;
            let inv = if o.invert_look { -1.0 } else { 1.0 };
            // response curve: fine aim near the centre
            let c = |v: f32| v * v.abs();
            self.camera.rotate(-c(f.rx) * PAD_YAW_DPS * o.sensitivity * dt, c(f.ry) * PAD_PITCH_DPS * o.sensitivity * inv * dt);
        }
        false
    }

    /// Let go of every key / button the pad holds (menu opened, pad unplugged).
    pub(super) fn pad_release(&mut self) {
        self.drive.pad_steer35 = None; // drive35
        self.pad.p187.release(); // pad187
        if !self.pad.keys.is_empty() {
            for k in std::mem::take(&mut self.pad.keys) {
                self.keys.remove(&k);
            }
        }
        if self.pad.lmb {
            self.pad.lmb = false;
            self.lmb = false;
        }
        if self.pad.rmb {
            self.pad.rmb = false;
            self.rmb = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(held: u32, pressed: u32, lx: f32, ly: f32) -> PadFrame {
        PadFrame { connected: true, held, pressed, lx, ly, ..Default::default() }
    }

    #[test]
    fn pers165_dpad_emotes_on_foot() {
        // EMOTEKEY165 default ON: on foot d-pad left = taunt, right = compliment, no radio; vehicle keeps the radio
        let m = game_map(&frame(pad::DPAD_LEFT, pad::DPAD_LEFT, 0.0, 0.0), Ctx::OnFoot);
        assert_eq!((m.emote, m.radio), (-1, 0));
        let m = game_map(&frame(pad::DPAD_RIGHT, pad::DPAD_RIGHT, 0.0, 0.0), Ctx::OnFoot);
        assert_eq!((m.emote, m.radio), (1, 0));
        assert!(!m.keys.contains(&KeyCode::KeyA) && !m.keys.contains(&KeyCode::KeyD));
        let m = game_map(&frame(pad::DPAD_RIGHT, pad::DPAD_RIGHT, 0.0, 0.0), Ctx::Vehicle);
        assert_eq!((m.emote, m.radio), (0, 1));
    }

    #[test]
    fn pad27_on_foot_retail_layout() {
        let m = game_map(&frame(pad::X | pad::RB, pad::X, 0.0, 1.0), Ctx::OnFoot);
        assert!(m.keys.contains(&KeyCode::KeyW));
        assert!(m.keys.contains(&KeyCode::Space)); // X = jump
        assert!(m.keys.contains(&KeyCode::ShiftLeft)); // RB = sprint
        assert!(!m.keys.contains(&KeyCode::AltLeft));
        let m = game_map(&frame(pad::RT | pad::Y, pad::RT | pad::Y | pad::A, 0.3, 0.2), Ctx::OnFoot);
        assert!(m.fire && m.fire_pressed && m.reload && m.toggle_vehicle && m.interact);
        assert!(m.keys.contains(&KeyCode::AltLeft)); // half stick = walk
        let m = game_map(&frame(pad::B, 0, 0.0, 1.0), Ctx::OnFoot);
        assert!(m.keys.contains(&KeyCode::KeyQ) && !m.keys.contains(&KeyCode::KeyW)); // radial grabs LS
        let m = game_map(&frame(pad::LT | pad::RT, 0, 0.0, 0.0), Ctx::OnFoot);
        assert!(m.keys.contains(&KeyCode::KeyG) && m.aim && m.fire); // block
    }

    #[test]
    fn pad27_vehicle_layout() {
        let m = game_map(&frame(pad::A | pad::LT, 0, -0.9, 0.9), Ctx::Vehicle);
        assert!(m.keys.contains(&KeyCode::KeyW)); // A = accelerate
        assert!(m.keys.contains(&KeyCode::KeyA)); // steer left
        assert!(m.keys.contains(&KeyCode::Space)); // LT = handbrake
        assert_eq!(m.keys.iter().filter(|k| **k == KeyCode::KeyW).count(), 1); // stick up does not throttle
        let m = game_map(&frame(pad::X, pad::Y, 0.0, 0.0), Ctx::Vehicle);
        assert!(m.keys.contains(&KeyCode::KeyS) && m.toggle_vehicle);
        let m = game_map(&frame(pad::START, pad::START, 0.0, 0.0), Ctx::Vehicle);
        assert!(m.pause);
    }

    #[test]
    fn pad27_cinematic_skip_no_pause() {
        let m = game_map(&frame(pad::A, pad::A, 0.0, 0.0), Ctx::Cinematic);
        assert!(m.keys.contains(&KeyCode::Enter) && !m.pause);
    }
}
