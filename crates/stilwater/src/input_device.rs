// SPDX-License-Identifier: Apache-2.0
//! front27: game pad input (XInput) + the "last used input device" that picks
//! the on-screen button glyph set (pad sprites vs keyboard key caps).
//!
//! * XInput is loaded at run time (xinput1_4.dll, then xinput9_1_0.dll), so the
//!   exe has no new link dependency and runs without a pad.
//! * `using_pad()` is false (keyboard + mouse) until a pad button is pressed or
//!   a stick / trigger is pushed; any key / mouse event switches back.
//! * pspad179: DualShock 4 / DualSense pads come from `ps_pad` (HID) in the same
//!   layout. The pad in use (XInput or Sony) also picks the 360 or PlayStation glyphs.
//! * env: STILWATER_PAD=0 disables polling, STILWATER_PSPAD=0 only the Sony pads,
//!   STILWATER_GLYPHS=xbox|ps|kbm forces the glyph set (screenshots / A-B checks).
//! Button masks: XINPUT_GAMEPAD_* (same values as the 360 masks used by
//! frontend::MenuKey::from_pad_buttons).

#![allow(dead_code)] // pad27: shared glyph API (front27 / shops27 / markers27 call parts of it)

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

pub const DPAD_UP: u32 = 0x0001;
pub const DPAD_DOWN: u32 = 0x0002;
pub const DPAD_LEFT: u32 = 0x0004;
pub const DPAD_RIGHT: u32 = 0x0008;
pub const START: u32 = 0x0010;
pub const BACK: u32 = 0x0020;
pub const LS: u32 = 0x0040;
pub const RS: u32 = 0x0080;
pub const LB: u32 = 0x0100;
pub const RB: u32 = 0x0200;
pub const A: u32 = 0x1000;
pub const B: u32 = 0x2000;
pub const X: u32 = 0x4000;
pub const Y: u32 = 0x8000;
// virtual digital bits for analog inputs
pub const LT: u32 = 0x1_0000;
pub const RT: u32 = 0x2_0000;
pub const LS_UP: u32 = 0x4_0000;
pub const LS_DOWN: u32 = 0x8_0000;
pub const LS_LEFT: u32 = 0x10_0000;
pub const LS_RIGHT: u32 = 0x20_0000;

static PAD_ACTIVE: AtomicBool = AtomicBool::new(false);
/// pspad179: the last used pad is a PlayStation pad.
static PAD_IS_PS: AtomicBool = AtomicBool::new(false);
/// 0 = follow the last device, 1 = force keyboard, 2 = force 360 pad, 3 = force PlayStation pad.
static FORCE: AtomicU8 = AtomicU8::new(255);

fn force() -> u8 {
    let f = FORCE.load(Ordering::Relaxed);
    if f != 255 {
        return f;
    }
    // pad27: STILWATER_PAD_FORCE=1 = pad glyph set (screenshots), =0 / kbm = keyboard set
    if let Ok(v) = std::env::var("STILWATER_PAD_FORCE") {
        let f = if v == "0" || v.eq_ignore_ascii_case("kbm") { 1 } else if v.eq_ignore_ascii_case("ps") { 3 } else { 2 };
        FORCE.store(f, Ordering::Relaxed);
        return f;
    }
    let v = match std::env::var("STILWATER_GLYPHS").ok().as_deref() {
        Some("pad") | Some("PAD") | Some("xbox") => 2,
        Some("kbm") | Some("KBM") | Some("keyboard") => 1,
        Some("ps") | Some("PS") | Some("playstation") => 3,
        _ => 0,
    };
    FORCE.store(v, Ordering::Relaxed);
    v
}

/// True when the glyphs should show pad buttons (last input came from a pad).
pub fn using_pad() -> bool {
    match force() {
        1 => false,
        2 | 3 => true,
        _ => PAD_ACTIVE.load(Ordering::Relaxed),
    }
}

/// pspad179: `using_pad()` and that pad is a PlayStation pad (glyphs: cross / circle / L1 ...).
pub fn using_ps() -> bool {
    match force() {
        1 | 2 => false,
        3 => true,
        _ => PAD_ACTIVE.load(Ordering::Relaxed) && PAD_IS_PS.load(Ordering::Relaxed),
    }
}

/// A keyboard / mouse event happened.
pub fn note_kbm() {
    if PAD_ACTIVE.swap(false, Ordering::Relaxed) {
        log::info!("front27: input device -> keyboard/mouse");
    }
}

fn note_pad(ps: bool) {
    let kind = PAD_IS_PS.swap(ps, Ordering::Relaxed) != ps;
    if !PAD_ACTIVE.swap(true, Ordering::Relaxed) || kind {
        log::info!("front27: input device -> {}", if ps { "PlayStation pad" } else { "XInput pad" });
    }
}

/// One frame of pad state.
#[derive(Clone, Copy, Debug, Default)]
pub struct PadFrame {
    pub connected: bool,
    /// Held buttons (XInput masks + the virtual LT/RT/LS_* bits).
    pub held: u32,
    /// Buttons that went down this frame.
    pub pressed: u32,
    /// Sticks -1..1 (dead zone removed), y up = +.
    pub lx: f32,
    pub ly: f32,
    pub rx: f32,
    pub ry: f32,
    pub lt: f32,
    pub rt: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XGamepad {
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct XState {
    packet: u32,
    pad: XGamepad,
}

type GetState = unsafe extern "system" fn(u32, *mut XState) -> u32;

#[cfg(windows)]
mod sys {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn LoadLibraryA(name: *const u8) -> *mut core::ffi::c_void;
        pub fn GetProcAddress(m: *mut core::ffi::c_void, name: *const u8) -> *mut core::ffi::c_void;
    }
}

#[cfg(windows)]
fn load_xinput() -> Option<GetState> {
    for dll in [&b"xinput1_4.dll\0"[..], b"xinput1_3.dll\0", b"xinput9_1_0.dll\0"] {
        // SAFETY: NUL-terminated names; the module stays loaded for the process.
        unsafe {
            let m = sys::LoadLibraryA(dll.as_ptr());
            if m.is_null() {
                continue;
            }
            let f = sys::GetProcAddress(m, b"XInputGetState\0".as_ptr());
            if !f.is_null() {
                log::info!("front27: XInput loaded from {}", String::from_utf8_lossy(&dll[..dll.len() - 1]));
                return Some(std::mem::transmute::<*mut core::ffi::c_void, GetState>(f));
            }
        }
    }
    log::info!("front27: XInput not available (no game pad input)");
    None
}

#[cfg(not(windows))]
fn load_xinput() -> Option<GetState> {
    None
}

fn stick(v: i16, dead: f32) -> f32 {
    let f = (v as f32 / 32767.0).clamp(-1.0, 1.0);
    if f.abs() < dead { 0.0 } else { f.signum() * (f.abs() - dead) / (1.0 - dead) }
}

/// pspad179: where a pad's state comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Src {
    XInput,
    /// `ps_pad` id.
    Ps(u32),
}

/// One connected pad this frame.
#[derive(Clone, Copy)]
struct Seen {
    src: Src,
    pad: XGamepad,
    busy: bool,
}

/// Something is held or pushed.
fn busy(g: &XGamepad) -> bool {
    let far = |x: i16, y: i16, d: f32| stick(x, d) != 0.0 || stick(y, d) != 0.0;
    g.buttons != 0 || g.lt > 60 || g.rt > 60 || far(g.lx, g.ly, 0.24) || far(g.rx, g.ry, 0.27)
}

/// pspad179: only one pad drives the game at a time. The current one keeps control until it is let go
/// and another pad goes from idle to busy. One physical pad that shows up twice (a remapper such as
/// DS4Windows adds an XInput copy) therefore never gives a press twice: both copies are busy together.
fn choose(cur: Option<Src>, was: &[(Src, bool)], now: &[Seen]) -> Option<Src> {
    let was_busy = |s: Src| was.iter().find(|w| w.0 == s).is_none_or(|w| w.1); // a new pad counts as busy
    match now.iter().find(|p| Some(p.src) == cur) {
        Some(c) if c.busy => cur,
        Some(_) => now.iter().find(|p| p.busy && !was_busy(p.src)).map(|p| p.src).or(cur),
        None => now.iter().find(|p| p.busy).or(now.first()).map(|p| p.src),
    }
}

/// Polls the connected pads; the last used one drives the game.
pub struct Pad {
    /// pspad179: the pad in control, and every pad's busy flag of the last frame.
    src: Option<Src>,
    was: Vec<(Src, bool)>,
    get: Option<GetState>,
    enabled: bool,
    slot: Option<u32>,
    rescan: f32,
    prev: u32,
    last: PadFrame,
    // menu repeat
    rep_key: u32,
    rep_t: f32,
}

impl Default for Pad {
    fn default() -> Self {
        Self::new()
    }
}

impl Pad {
    pub fn new() -> Self {
        let enabled = std::env::var("STILWATER_PAD").map(|v| v != "0").unwrap_or(true);
        Self { src: None, was: Vec::new(), get: None, enabled, slot: None, rescan: 0.0, prev: 0, last: PadFrame::default(), rep_key: 0, rep_t: 0.0 }
    }

    fn read(&self, slot: u32) -> Option<XState> {
        let f = self.get?;
        let mut s = XState::default();
        // SAFETY: XInputGetState writes one XINPUT_STATE.
        (unsafe { f(slot, &mut s) } == 0).then_some(s)
    }

    pub fn last(&self) -> PadFrame {
        self.last
    }

    /// Call once per frame.
    pub fn poll(&mut self, dt: f32) -> PadFrame {
        if !self.enabled {
            return PadFrame::default();
        }
        crate::ps_pad::start();
        let mut now: Vec<Seen> = Vec::new();
        if let Some(x) = self.poll_xinput(dt) {
            now.push(Seen { src: Src::XInput, pad: x.pad, busy: busy(&x.pad) });
        }
        now.extend(crate::ps_pad::states().into_iter().map(|(id, pad)| Seen { src: Src::Ps(id), pad, busy: busy(&pad) }));
        let src = choose(self.src, &self.was, &now);
        self.was = now.iter().map(|p| (p.src, p.busy)).collect();
        if src != self.src {
            self.prev = 0;
            self.src = src;
        }
        let Some(p) = now.iter().find(|p| Some(p.src) == src) else {
            self.prev = 0;
            self.last = PadFrame::default();
            return self.last;
        };
        self.frame(p.pad, matches!(p.src, Src::Ps(_)))
    }

    /// The first connected XInput pad.
    fn poll_xinput(&mut self, dt: f32) -> Option<XState> {
        if self.get.is_none() {
            if self.rescan < 0.0 {
                return None;
            }
            self.get = load_xinput();
            if self.get.is_none() {
                self.rescan = -1.0; // never again
                return None;
            }
        }
        let mut st = None;
        if let Some(s) = self.slot {
            st = self.read(s);
            if st.is_none() {
                log::info!("front27: game pad {s} disconnected");
                self.slot = None;
            }
        }
        if st.is_none() {
            // polling empty ports is slow in XInput: rescan every 2 s
            self.rescan -= dt;
            if self.rescan <= 0.0 {
                self.rescan = 2.0;
                for s in 0..4 {
                    if let Some(x) = self.read(s) {
                        log::info!("front27: game pad connected (port {s})");
                        self.slot = Some(s);
                        st = Some(x);
                        break;
                    }
                }
            }
        }
        st
    }

    /// Pad state -> one frame of input (dead zones, virtual buttons, presses).
    fn frame(&mut self, g: XGamepad, ps: bool) -> PadFrame {
        let (lx, ly) = (stick(g.lx, 0.24), stick(g.ly, 0.24));
        let (rx, ry) = (stick(g.rx, 0.27), stick(g.ry, 0.27));
        let (lt, rt) = (g.lt as f32 / 255.0, g.rt as f32 / 255.0);
        let mut held = g.buttons as u32;
        // hysteresis: 0.5 to press, 0.35 to hold
        let on = |v: f32, bit: u32, prev: u32| if prev & bit != 0 { v > 0.35 } else { v > 0.5 };
        let p = self.prev;
        if on(lt, LT, p) { held |= LT; }
        if on(rt, RT, p) { held |= RT; }
        if on(ly, LS_UP, p) { held |= LS_UP; }
        if on(-ly, LS_DOWN, p) { held |= LS_DOWN; }
        if on(-lx, LS_LEFT, p) { held |= LS_LEFT; }
        if on(lx, LS_RIGHT, p) { held |= LS_RIGHT; }
        let pressed = held & !self.prev;
        self.prev = held;
        if pressed != 0 || rx.abs() > 0.3 || ry.abs() > 0.3 {
            note_pad(ps);
        }
        self.last = PadFrame { connected: true, held, pressed, lx, ly, rx, ry, lt, rt };
        self.last
    }

    /// Menu navigation with auto-repeat: Up/Down/Left/Right (d-pad or left
    /// stick) repeat after 0.35 s every 0.1 s (same as frontend::MenuRepeat).
    /// Returns the direction bit (DPAD_*) that fires this frame, if any.
    pub fn nav_repeat(&mut self, f: &PadFrame, dt: f32) -> Option<u32> {
        let dir = |h: u32| {
            if h & (DPAD_UP | LS_UP) != 0 { DPAD_UP }
            else if h & (DPAD_DOWN | LS_DOWN) != 0 { DPAD_DOWN }
            else if h & (DPAD_LEFT | LS_LEFT) != 0 { DPAD_LEFT }
            else if h & (DPAD_RIGHT | LS_RIGHT) != 0 { DPAD_RIGHT }
            else { 0 }
        };
        let d = dir(f.held);
        if d != self.rep_key {
            self.rep_key = d;
            self.rep_t = 0.0;
            return (d != 0).then_some(d);
        }
        if d == 0 {
            return None;
        }
        self.rep_t += dt.max(0.0);
        if self.rep_t < 0.35 {
            return None;
        }
        self.rep_t -= 0.10;
        Some(d)
    }
}

/// Menu keys of one pad frame (new presses + repeated directions).
pub fn menu_keys(f: &PadFrame, nav: Option<u32>) -> Vec<crate::frontend::MenuKey> {
    use crate::frontend::MenuKey as M;
    let mut v = Vec::new();
    match nav {
        Some(DPAD_UP) => v.push(M::Up),
        Some(DPAD_DOWN) => v.push(M::Down),
        Some(DPAD_LEFT) => v.push(M::Left),
        Some(DPAD_RIGHT) => v.push(M::Right),
        _ => {}
    }
    let p = f.pressed;
    if p & A != 0 { v.push(M::Accept); }
    if p & (B | BACK) != 0 { v.push(M::Back); }
    if p & START != 0 { v.push(M::Start); }
    if p & (LB | LT) != 0 { v.push(M::PageLeft); }
    if p & (RB | RT) != 0 { v.push(M::PageRight); }
    if p & X != 0 && crate::mp3player180::on() { v.push(M::Alt); } // play180
    if let Some(up) = stick_menu180(f) { v.push(if up { M::StickUp } else { M::StickDown }); } // play180
    v
}

/// play180: right stick up / down as a menu key (edge, then a repeat every 0.15 s after 0.35 s).
pub(crate) fn stick_menu180(f: &PadFrame) -> Option<bool> {
    static ST: std::sync::Mutex<Option<(bool, std::time::Instant)>> = std::sync::Mutex::new(None);
    if !crate::mp3player180::on() { return None; }
    let now = std::time::Instant::now();
    let mut s = ST.lock().unwrap_or_else(|e| e.into_inner());
    let up = f.ry > 0.0;
    if f.ry.abs() < 0.5 { *s = None; return None; }
    match *s {
        Some((u, at)) if u == up && now < at => None,
        Some((u, _)) if u == up => { *s = Some((up, now + std::time::Duration::from_millis(150))); Some(up) }
        _ => { *s = Some((up, now + std::time::Duration::from_millis(350))); Some(up) }
    }
}

/// Creator actions of one pad frame (retail: A select, B back, X randomize,
/// Y begin game, LT/RT tabs, RS zoom/rotate - the stick is read continuously
/// by the caller).
pub fn creator_actions(f: &PadFrame, nav: Option<u32>) -> Vec<crate::creator::CreatorAction> {
    use crate::creator::CreatorAction as C;
    let mut v = Vec::new();
    match nav {
        Some(DPAD_UP) => v.push(C::Up),
        Some(DPAD_DOWN) => v.push(C::Down),
        Some(DPAD_LEFT) => v.push(C::Left),
        Some(DPAD_RIGHT) => v.push(C::Right),
        _ => {}
    }
    let p = f.pressed;
    if p & A != 0 { v.push(C::Accept); }
    if p & B != 0 { v.push(C::Back); }
    if p & X != 0 { v.push(C::Randomize); }
    if p & Y != 0 { v.push(C::StartGame); }
    if p & (LT | LB) != 0 { v.push(C::PageLeft); }
    if p & (RT | RB) != 0 { v.push(C::PageRight); }
    if p & RS != 0 { v.push(C::Reset); }
    v
}

// ===================================================================== pad27: button glyphs
//
// Shared helper for every on-screen button hint (creator, menus, dialogs, stores, HUD prompts).
// PAD: retail sprites of hud_sheet_15 / hud_sheet_10 (uploaded by creator::load_ui at boot).
// PS (pspad179): the generated atlas of ps_glyphs.rs.
// KBM: a drawn key cap (light rounded key, dark label, wider for ENTER / ESC / SPACE) showing the
// key that is really bound to the action, or a mouse icon.

use sr_ui::{Align, FontAtlas, UiQuad};

/// What a hint stands for. The glyph shown depends on the last input device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// A / Enter (menus, creator select, dialog yes).
    Accept,
    /// B / Esc.
    Back,
    /// X / R (creator randomize).
    Randomize,
    /// Y / Y (creator begin game).
    StartGame,
    /// LT (creator) or LB (menus) / Q.
    PageLeft,
    /// RT / E.
    PageRight,
    /// RS / mouse drag + wheel (creator zoom and rotate).
    ZoomRotate,
    /// d-pad up/down / W S.
    UpDown,
    /// d-pad left/right / A D.
    LeftRight,
    /// Start / Esc.
    Pause,
    /// Y / E (shops, mission start, "perform an action").
    Interact,
    /// Y / F.
    EnterVehicle,
    /// X / Space.
    Jump,
    /// RB / Shift.
    Sprint,
    /// LS click / C.
    Crouch,
    /// RT / left mouse.
    Fire,
    /// LT / right mouse.
    Aim,
    /// A / R.
    Reload,
    /// B hold / Q hold.
    Radial,
    /// LB / X.
    Kick,
    /// A / Space (cutscene skip).
    Skip,
    /// A / E (store buy).
    Buy,
    /// B / Q (store leave).
    Leave,
    /// Back / M.
    Map,
}

/// Retail 360 buttons (SR1 manual layout).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadBtn {
    A,
    B,
    X,
    Y,
    LB,
    RB,
    LT,
    RT,
    LS,
    RS,
    Start,
    Back,
    DPad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseBtn {
    Left,
    Right,
    Wheel,
    /// Drag + wheel (rotate / zoom).
    Any,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    Pad(PadBtn),
    Key(&'static str),
    Mouse(MouseBtn),
}

/// The retail pad button of an action (SR1 360 manual: X jump, Y enter/action, A reload,
/// B hold radial, RB sprint, LB kick, RT fire, LT left punch / aim; creator A/B/X/Y + LT/RT + RS).
pub fn pad_btn(a: Act) -> PadBtn {
    match a {
        Act::Accept | Act::Reload | Act::Skip | Act::Buy => PadBtn::A,
        Act::Back | Act::Radial | Act::Leave => PadBtn::B,
        Act::Randomize | Act::Jump => PadBtn::X,
        Act::StartGame | Act::Interact | Act::EnterVehicle => PadBtn::Y,
        Act::PageLeft | Act::Aim => PadBtn::LT,
        Act::PageRight | Act::Fire => PadBtn::RT,
        Act::ZoomRotate => PadBtn::RS,
        Act::UpDown | Act::LeftRight => PadBtn::DPad,
        Act::Pause => PadBtn::Start,
        Act::Map => PadBtn::Back,
        Act::Sprint => PadBtn::RB,
        Act::Kick => PadBtn::LB,
        Act::Crouch => PadBtn::LS,
    }
}

/// The keyboard / mouse glyph of an action = the key the engine really reads for it
/// (frontend::MenuKey::from_key, Creator::key, app.rs window_event, player.rs / combat.rs).
pub fn kbm_glyph(a: Act) -> Glyph {
    match a {
        Act::Accept => Glyph::Key("ENTER"),
        Act::Back | Act::Pause => Glyph::Key("ESC"),
        Act::Randomize | Act::Reload => Glyph::Key("R"),
        Act::StartGame => Glyph::Key("Y"),
        Act::PageLeft | Act::Leave | Act::Radial => Glyph::Key("Q"),
        Act::PageRight | Act::Interact | Act::Buy => Glyph::Key("E"),
        Act::ZoomRotate => Glyph::Mouse(MouseBtn::Any),
        Act::UpDown => Glyph::Key("W/S"),
        Act::LeftRight => Glyph::Key("A/D"),
        Act::EnterVehicle => Glyph::Key("F"),
        Act::Jump | Act::Skip => Glyph::Key("SPACE"),
        Act::Sprint => Glyph::Key("SHIFT"),
        Act::Crouch => Glyph::Key("C"),
        Act::Fire => Glyph::Mouse(MouseBtn::Left),
        Act::Aim => Glyph::Mouse(MouseBtn::Right),
        Act::Kick => Glyph::Key("X"),
        Act::Map => Glyph::Key("M"),
    }
}

/// The glyph of an action for the current input device.
pub fn glyph(a: Act) -> Glyph {
    if using_pad() { Glyph::Pad(pad_btn(a)) } else { kbm_glyph(a) }
}

/// Short text of an action's button for plain-text prompts ("E", "Y", "LMB").
pub fn label(a: Act) -> &'static str {
    match glyph(a) {
        Glyph::Key(k) => k,
        Glyph::Mouse(MouseBtn::Left) => "LMB",
        Glyph::Mouse(MouseBtn::Right) => "RMB",
        Glyph::Mouse(_) => "MOUSE",
        Glyph::Pad(b) => pad_name(b),
    }
}

pub fn pad_name(b: PadBtn) -> &'static str {
    if using_ps() {
        return crate::ps_glyphs::name(b);
    }
    match b {
        PadBtn::A => "A",
        PadBtn::B => "B",
        PadBtn::X => "X",
        PadBtn::Y => "Y",
        PadBtn::LB => "LB",
        PadBtn::RB => "RB",
        PadBtn::LT => "LT",
        PadBtn::RT => "RT",
        PadBtn::LS => "LS",
        PadBtn::RS => "RS",
        PadBtn::Start => "START",
        PadBtn::Back => "BACK",
        PadBtn::DPad => "D-PAD",
    }
}

/// hud33: `{Name}` token -> action (for the retail help-style prompt).
pub fn act_named(n: &str) -> Option<Act> { act_by_name(n) }

fn act_by_name(n: &str) -> Option<Act> {
    Some(match n {
        "Accept" => Act::Accept,
        "Back" => Act::Back,
        "Randomize" => Act::Randomize,
        "StartGame" => Act::StartGame,
        "PageLeft" => Act::PageLeft,
        "PageRight" => Act::PageRight,
        "ZoomRotate" => Act::ZoomRotate,
        "UpDown" => Act::UpDown,
        "LeftRight" => Act::LeftRight,
        "Pause" => Act::Pause,
        "Interact" => Act::Interact,
        "EnterVehicle" => Act::EnterVehicle,
        "Jump" => Act::Jump,
        "Sprint" => Act::Sprint,
        "Crouch" => Act::Crouch,
        "Fire" => Act::Fire,
        "Aim" => Act::Aim,
        "Reload" => Act::Reload,
        "Radial" => Act::Radial,
        "Kick" => Act::Kick,
        "Skip" => Act::Skip,
        "Buy" => Act::Buy,
        "Leave" => Act::Leave,
        "Map" => Act::Map,
        _ => return None,
    })
}

/// cine122 (SR1 #93): prompts keep their `{Interact}` token so the HUD draws the key-cap glyph (door + wreck prompts
/// were flattened to a plain "E"). STILWATER_GLYPH122=0 = old (plain letter).
pub fn glyph122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GLYPH122").as_deref() != Ok("0"))
}

/// `"{Interact} Buy"` -> `"E Buy"` (KBM) / `"Y Buy"` (pad) / `"TRIANGLE Buy"` (PlayStation). Unknown tokens stay.
pub fn plain(text: &str) -> String {
    let mut out = String::new();
    for (tok, is_act) in tokens(text) {
        match is_act {
            Some(a) => out.push_str(label(a)),
            None => out.push_str(tok),
        }
    }
    out
}

fn tokens(text: &str) -> Vec<(&str, Option<Act>)> {
    let mut v = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find('{') {
        let Some(j) = rest[i..].find('}') else { break };
        let name = &rest[i + 1..i + j];
        match act_by_name(name) {
            Some(a) => {
                if i > 0 {
                    v.push((&rest[..i], None));
                }
                v.push((&rest[i..i + j + 1], Some(a)));
            }
            None => v.push((&rest[..i + j + 1], None)),
        }
        rest = &rest[i + j + 1..];
    }
    if !rest.is_empty() {
        v.push((rest, None));
    }
    v
}

// --- retail sprite rects (measured on hud_sheet_15 768x512 / hud_sheet_10 512x512 alpha) ---
pub const SHEET15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
pub const SHEET10: (&str, f32, f32) = ("hud_sheet_10.tga", 512.0, 512.0);
const P_LS: [f32; 4] = [4.0, 386.0, 39.0, 39.0];
const P_RS: [f32; 4] = [49.0, 386.0, 39.0, 39.0];
const P_LB: [f32; 4] = [93.0, 386.0, 39.0, 29.0];
const P_RB: [f32; 4] = [137.0, 386.0, 39.0, 29.0];
const P_LT: [f32; 4] = [94.0, 420.0, 37.0, 29.0];
const P_RT: [f32; 4] = [137.0, 420.0, 37.0, 29.0];
const P_A: [f32; 4] = [68.0, 456.0, 29.0, 29.0];
const P_A_OFF: [f32; 4] = [102.0, 456.0, 29.0, 29.0];
const P_B: [f32; 4] = [136.0, 456.0, 29.0, 29.0];
const P_B_OFF: [f32; 4] = [170.0, 458.0, 29.0, 29.0];
const P_X: [f32; 4] = [204.0, 458.0, 29.0, 29.0];
const P_X_OFF: [f32; 4] = [238.0, 458.0, 29.0, 29.0];
const P_Y: [f32; 4] = [167.0, 167.0, 47.0, 48.0]; // hud_sheet_10 (the only Y face)

/// True once the retail sheets are on the GPU (set by creator::load_ui).
pub static SHEETS: AtomicBool = AtomicBool::new(false);

fn sheet_sprite(q: &mut Vec<UiQuad>, sheet: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
    let mut u = UiQuad::solid(x, y, w, h, c);
    u.texture = Some(sheet.0.to_owned());
    u.uv = sr_ui::rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
    q.push(u);
}

fn pad_sprite(b: PadBtn, on: bool) -> Option<((&'static str, f32, f32), [f32; 4], f32)> {
    // (sheet, rect, drawn size relative to a 23 px A face)
    Some(match b {
        PadBtn::A => (SHEET15, if on { P_A } else { P_A_OFF }, 1.0),
        PadBtn::B => (SHEET15, if on { P_B } else { P_B_OFF }, 1.0),
        PadBtn::X => (SHEET15, if on { P_X } else { P_X_OFF }, 1.0),
        PadBtn::Y => (SHEET10, P_Y, 1.0),
        PadBtn::LB => (SHEET15, P_LB, 1.1),
        PadBtn::RB => (SHEET15, P_RB, 1.1),
        PadBtn::LT => (SHEET15, P_LT, 1.1),
        PadBtn::RT => (SHEET15, P_RT, 1.1),
        PadBtn::LS => (SHEET15, P_LS, 1.3),
        PadBtn::RS => (SHEET15, P_RS, 1.3),
        PadBtn::Start | PadBtn::Back | PadBtn::DPad => return None,
    })
}

/// Text helper: label with its capitals centred on `yc` (px_thin-like metrics).
fn label_text(q: &mut Vec<UiQuad>, f: &FontAtlas, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4]) {
    let px = cap / 0.68;
    sr_ui::text(q, f, t, x, yc - px * 0.56, px, c, Align::Left);
}

fn label_w(f: &FontAtlas, t: &str, cap: f32) -> f32 {
    let px = cap / 0.68;
    f.font.measure(t) * px / f.font.height().max(1) as f32
}

/// Rounded rectangle from 1-px strips (radius r px).
pub fn rrect(q: &mut Vec<UiQuad>, x: f32, y: f32, w: f32, h: f32, r: f32, c: [f32; 4]) {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    let rows = r.ceil() as i32;
    if rows <= 0 {
        q.push(UiQuad::solid(x, y, w, h, c));
        return;
    }
    let rf = rows as f32;
    q.push(UiQuad::solid(x, y + rf, w, (h - 2.0 * rf).max(0.0), c));
    for k in 0..rows {
        let d = r - (k as f32 + 0.5);
        let inset = r - (r * r - d * d).max(0.0).sqrt();
        q.push(UiQuad::solid(x + inset, y + k as f32, w - 2.0 * inset, 1.0, c));
        q.push(UiQuad::solid(x + inset, y + h - 1.0 - k as f32, w - 2.0 * inset, 1.0, c));
    }
}

/// Key cap width for `label` at cap height `h` px.
pub fn key_cap_w(f: &FontAtlas, label: &str, h: f32) -> f32 {
    let cap = key_cap_text(label, h);
    (label_w(f, label, cap) + h * 0.55).max(h)
}

fn key_cap_text(label: &str, h: f32) -> f32 {
    if label.chars().count() <= 1 { h * 0.50 } else { h * 0.40 }
}

/// A keyboard key cap (left edge `x`, centre line `yc`, height `h` px). Returns the width.
pub fn draw_key_cap(q: &mut Vec<UiQuad>, f: &FontAtlas, label: &str, x: f32, yc: f32, h: f32, on: bool) -> f32 {
    let w = key_cap_w(f, label, h);
    let y = (yc - h * 0.5).round();
    let x = x.round();
    let r = (h * 0.2).max(2.0);
    let a = if on { 1.0 } else { 0.55 };
    let o = (h / 24.0).max(1.0);
    // dark rim, darker key side (bottom), light top face
    rrect(q, x - o, y - o, w + 2.0 * o, h + 2.0 * o, r + o, [0.04, 0.04, 0.04, 0.9 * a]);
    rrect(q, x, y, w, h, r, [0.56, 0.56, 0.54, a]);
    let face_h = h - (h * 0.14).max(2.0);
    rrect(q, x + o, y + o * 0.5, w - 2.0 * o, face_h - o * 0.5, (r - o).max(1.5), [0.90, 0.90, 0.87, a]);
    // top highlight
    q.push(UiQuad::solid(x + r, y + o * 0.5 + 1.0, (w - 2.0 * r).max(0.0), (h * 0.06).max(1.0), [1.0, 1.0, 1.0, 0.55 * a]));
    let cap = key_cap_text(label, h);
    let tw = label_w(f, label, cap);
    label_text(q, f, label, x + (w - tw) * 0.5, y + face_h * 0.5 + o * 0.25, cap, [0.02, 0.02, 0.02, a]);
    w
}

/// A mouse icon (height `h` px). Returns the width.
pub fn draw_mouse(q: &mut Vec<UiQuad>, b: MouseBtn, x: f32, yc: f32, h: f32, on: bool) -> f32 {
    let mh = h * 1.22;
    let w = (mh * 0.68).round();
    let (x, y) = (x.round(), (yc - mh * 0.5).round());
    let a = if on { 1.0 } else { 0.55 };
    let o = (h / 24.0).max(1.0);
    let r = w * 0.48;
    rrect(q, x - o, y - o, w + 2.0 * o, mh + 2.0 * o, r + o, [0.04, 0.04, 0.04, 0.9 * a]);
    rrect(q, x, y, w, mh, r, [0.90, 0.90, 0.87, a]);
    let split = y + mh * 0.42;
    let hl = [0.95, 0.70, 0.15, a]; // gold = the button to press
    let half = (w * 0.5).floor();
    match b {
        MouseBtn::Left | MouseBtn::Any => rrect(q, x + o, y + o, half - o * 1.5, split - y - o, (r - o).max(1.0) * 0.8, hl),
        _ => {}
    }
    match b {
        MouseBtn::Right => rrect(q, x + half + o * 0.5, y + o, half - o * 1.5, split - y - o, (r - o).max(1.0) * 0.8, hl),
        _ => {}
    }
    // split line + middle line
    q.push(UiQuad::solid(x, split, w, o, [0.10, 0.10, 0.10, a]));
    q.push(UiQuad::solid(x + half - o * 0.5, y, o, split - y, [0.10, 0.10, 0.10, a]));
    // wheel
    let wc = if matches!(b, MouseBtn::Wheel | MouseBtn::Any) { hl } else { [0.30, 0.30, 0.30, a] };
    rrect(q, x + half - o * 1.5, y + mh * 0.12, o * 3.0, mh * 0.2, o * 1.5, wc);
    w
}

fn fallback_pad(q: &mut Vec<UiQuad>, f: &FontAtlas, b: PadBtn, x: f32, yc: f32, h: f32, on: bool) -> f32 {
    let t = pad_name(b);
    let cap = h * 0.36;
    let w = (label_w(f, t, cap) + h * 0.6).max(h);
    let y = (yc - h * 0.5).round();
    let a = if on { 1.0 } else { 0.55 };
    let face = match b {
        PadBtn::A => [0.20, 0.62, 0.15, a],
        PadBtn::B => [0.75, 0.14, 0.10, a],
        PadBtn::X => [0.15, 0.40, 0.85, a],
        PadBtn::Y => [0.92, 0.75, 0.10, a],
        _ => [0.62, 0.62, 0.62, a],
    };
    rrect(q, x - 1.0, y - 1.0, w + 2.0, h + 2.0, h * 0.5, [0.05, 0.05, 0.05, 0.9 * a]);
    rrect(q, x, y, w, h, h * 0.5, face);
    let tw = label_w(f, t, cap);
    label_text(q, f, t, x + (w - tw) * 0.5, yc, cap, [0.05, 0.05, 0.05, a]);
    w
}

/// pspad179: the PlayStation atlas is the glyph set to draw now.
fn ps_art() -> bool {
    using_ps() && crate::ps_glyphs::READY.load(Ordering::Relaxed)
}

/// pspad179: a PlayStation button (left edge `x`, centre line `yc`). Returns the width.
fn draw_ps(q: &mut Vec<UiQuad>, f: &FontAtlas, b: PadBtn, x: f32, yc: f32, h: f32, on: bool) -> f32 {
    use crate::ps_glyphs as ps;
    let (r, k) = ps::cell(b);
    let gh = h * k;
    let gw = gh * r[2] / r[3];
    let a = if on { 1.0 } else { 0.45 };
    sheet_sprite(q, (ps::TEXTURE, ps::SIZE.0 as f32, ps::SIZE.1 as f32), r, x, yc - gh * 0.5, gw, gh, [1.0, 1.0, 1.0, a]);
    let t = ps::letters(b);
    if !t.is_empty() {
        let cap = gh * if t.len() == 1 { 0.34 } else { 0.44 };
        label_text(q, f, t, x + (gw - label_w(f, t, cap)) * 0.5, yc, cap, [0.93, 0.93, 0.93, a]);
    }
    gw
}

/// play180: a pad button as a plain sprite (texture, rect, sheet size), for screens drawn by the SR2 vint host.
pub(crate) fn sprite180(b: PadBtn) -> Option<(&'static str, [f32; 4], [f32; 2])> {
    if ps_art() { use crate::ps_glyphs as ps; return Some((ps::TEXTURE, ps::cell(b).0, [ps::SIZE.0 as f32, ps::SIZE.1 as f32])); }
    if !SHEETS.load(Ordering::Relaxed) { return None; }
    pad_sprite(b, true).map(|(s, r, _)| (s.0, r, [s.1, s.2]))
}

/// Width (px) of an action's glyph at height `h`.
pub fn glyph_w(f: &FontAtlas, g: Glyph, h: f32) -> f32 {
    match g {
        Glyph::Key(k) => key_cap_w(f, k, h),
        Glyph::Mouse(_) => (h * 1.22 * 0.68).round(),
        Glyph::Pad(b) if ps_art() => { let (r, k) = crate::ps_glyphs::cell(b); h * k * r[2] / r[3] }
        Glyph::Pad(b) => match pad_sprite(b, true) {
            Some((_, r, k)) if SHEETS.load(Ordering::Relaxed) => h * k * r[2] / r[3],
            _ => (label_w(f, pad_name(b), h * 0.36) + h * 0.6).max(h),
        },
    }
}

/// Draw a glyph with its left edge at `x`, vertically centred on `yc`, `h` px tall.
/// Returns the width drawn.
pub fn draw_glyph(q: &mut Vec<UiQuad>, f: &FontAtlas, g: Glyph, x: f32, yc: f32, h: f32, on: bool) -> f32 {
    match g {
        Glyph::Key(k) => draw_key_cap(q, f, k, x, yc, h, on),
        Glyph::Mouse(b) => draw_mouse(q, b, x, yc, h, on),
        Glyph::Pad(b) if ps_art() => draw_ps(q, f, b, x, yc, h, on),
        Glyph::Pad(b) => match pad_sprite(b, on) {
            Some((sheet, r, k)) if SHEETS.load(Ordering::Relaxed) => {
                let gh = h * k;
                let gw = gh * r[2] / r[3];
                let a = if on || matches!(b, PadBtn::A | PadBtn::B | PadBtn::X) { 1.0 } else { 0.55 };
                sheet_sprite(q, sheet, r, x, yc - gh * 0.5, gw, gh, [1.0, 1.0, 1.0, a]);
                gw
            }
            _ => fallback_pad(q, f, b, x, yc, h, on),
        },
    }
}

/// The glyph of `a` for the current device (see `draw_glyph`).
pub fn draw_act(q: &mut Vec<UiQuad>, f: &FontAtlas, a: Act, x: f32, yc: f32, h: f32, on: bool) -> f32 {
    draw_glyph(q, f, glyph(a), x, yc, h, on)
}

/// Width of a hint strip (glyph + gap + label, `spacing` between items).
pub fn hints_w(f: &FontAtlas, items: &[(Act, &str)], h: f32, cap: f32) -> f32 {
    let mut w = 0.0;
    for (i, (a, t)) in items.iter().enumerate() {
        if i > 0 {
            w += h * 1.3;
        }
        w += glyph_w(f, glyph(*a), h) + h * 0.3 + label_w(f, t, cap);
    }
    w
}

/// A row of hints "[glyph] Label   [glyph] Label". `x` is the left edge, or the right edge when
/// `right` is true. `cap` = label capital height px. Returns each item's screen rect (mouse hits).
#[allow(clippy::too_many_arguments)]
pub fn draw_hints(q: &mut Vec<UiQuad>, f: &FontAtlas, items: &[(Act, &str)], x: f32, yc: f32, h: f32, cap: f32, colour: [f32; 4], right: bool) -> Vec<[f32; 4]> {
    let mut x = if right { x - hints_w(f, items, h, cap) } else { x };
    let mut rects = Vec::new();
    for (i, (a, t)) in items.iter().enumerate() {
        if i > 0 {
            x += h * 1.3;
        }
        let x0 = x;
        x += draw_act(q, f, *a, x, yc, h, true) + h * 0.3;
        label_text(q, f, t, x + cap * 0.08, yc + cap * 0.08, cap, [0.0, 0.0, 0.0, colour[3] * 0.8]);
        label_text(q, f, t, x, yc, cap, colour);
        x += label_w(f, t, cap);
        rects.push([x0, yc - h * 0.6, x - x0, h * 1.2]);
    }
    rects
}

/// Text with `{Act}` tokens drawn as glyphs ("{Interact} Buy"). `x` left edge, returns the width.
#[allow(clippy::too_many_arguments)]
pub fn draw_rich(q: &mut Vec<UiQuad>, f: &FontAtlas, text: &str, x: f32, yc: f32, h: f32, cap: f32, colour: [f32; 4]) -> f32 {
    let x0 = x;
    let mut x = x;
    for (tok, a) in tokens(text) {
        match a {
            Some(a) => x += draw_act(q, f, a, x + h * 0.1, yc, h, true) + h * 0.2,
            None => {
                label_text(q, f, tok, x, yc, cap, colour);
                x += label_w(f, tok, cap);
            }
        }
    }
    x - x0
}

/// Width of `draw_rich` text.
pub fn rich_w(f: &FontAtlas, text: &str, h: f32, cap: f32) -> f32 {
    tokens(text).iter().map(|(t, a)| match a {
        Some(a) => glyph_w(f, glyph(*a), h) + h * 0.3,
        None => label_w(f, t, cap),
    }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stick_dead_zone() {
        assert_eq!(stick(1000, 0.24), 0.0);
        assert!((stick(32767, 0.24) - 1.0).abs() < 1e-4);
        assert!(stick(-32768, 0.24) <= -0.999);
    }

    #[test]
    fn repeat_edge_then_delay() {
        let mut p = Pad::new();
        let f = PadFrame { held: DPAD_DOWN, ..Default::default() };
        assert_eq!(p.nav_repeat(&f, 0.016), Some(DPAD_DOWN));
        assert_eq!(p.nav_repeat(&f, 0.1), None);
        assert_eq!(p.nav_repeat(&f, 0.3), Some(DPAD_DOWN));
        let f0 = PadFrame::default();
        assert_eq!(p.nav_repeat(&f0, 0.016), None);
    }

    #[test]
    fn pad27_glyph_tokens() {
        FORCE.store(1, Ordering::Relaxed);
        assert_eq!(plain("{Interact} Buy  {Leave} Leave"), "E Buy  Q Leave");
        assert_eq!(plain("press {Nope} x"), "press {Nope} x");
        assert_eq!(label(Act::Accept), "ENTER");
        assert_eq!(label(Act::Fire), "LMB");
        FORCE.store(2, Ordering::Relaxed);
        assert_eq!(plain("{Interact} Buy"), "Y Buy");
        assert_eq!(label(Act::Jump), "X");
        assert_eq!(label(Act::PageLeft), "LT");
        FORCE.store(3, Ordering::Relaxed); // pspad179
        assert!(using_pad() && using_ps());
        assert_eq!(plain("{Interact} Buy"), "TRIANGLE Buy");
        assert_eq!(label(Act::Accept), "CROSS");
        assert_eq!(label(Act::PageLeft), "L2");
        FORCE.store(0, Ordering::Relaxed); // follow the last used device
        note_pad(true);
        assert_eq!(label(Act::Accept), "CROSS");
        note_pad(false);
        assert_eq!(label(Act::Accept), "A");
        note_kbm();
        assert_eq!(label(Act::Accept), "ENTER");
        FORCE.store(255, Ordering::Relaxed);
    }

    #[test]
    fn pspad179_choose_pad() {
        let (x, p) = (Src::XInput, Src::Ps(0));
        let s = |src, busy| Seen { src, busy, pad: XGamepad::default() };
        // first pad seen, then the one that gets used
        assert_eq!(choose(None, &[], &[s(x, false), s(p, false)]), Some(x));
        assert_eq!(choose(Some(x), &[(x, false), (p, false)], &[s(x, false), s(p, true)]), Some(p));
        // the current pad keeps control while it is held
        assert_eq!(choose(Some(x), &[(x, true), (p, false)], &[s(x, true), s(p, true)]), Some(x));
        // one pad seen twice: the copy that lets go last does not take over (no second press)
        assert_eq!(choose(Some(p), &[(x, true), (p, true)], &[s(x, true), s(p, false)]), Some(p));
        // unplugged
        assert_eq!(choose(Some(p), &[(x, false), (p, false)], &[s(x, false)]), Some(x));
        assert_eq!(choose(Some(p), &[(p, false)], &[]), None);
    }

    /// pad27: on the user's PC: XInput loads and reports which ports have a pad.
    /// `test -p stilwater --bin stilwater pad27_xinput_probe -- --nocapture`
    #[test]
    fn pad27_xinput_probe() {
        let Some(get) = load_xinput() else {
            eprintln!("PAD27 xinput: not available");
            return;
        };
        for slot in 0..4 {
            let mut st = XState::default();
            // SAFETY: XInputGetState writes one XINPUT_STATE.
            let r = unsafe { get(slot, &mut st) };
            eprintln!("PAD27 xinput port {slot}: {}", if r == 0 { format!("CONNECTED buttons {:04x} lx {} ly {}", st.pad.buttons, st.pad.lx, st.pad.ly) } else { format!("none ({r})") });
        }
    }
}
