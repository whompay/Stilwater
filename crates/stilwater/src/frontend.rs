// SPDX-License-Identifier: Apache-2.0
//! menu6: the SR1 frontend (Xbox 360 retail layout), drawn over the live city.
//!
//! Flow: legal screen -> title ("PRESS ENTER") -> main menu (the 7 retail items)
//! -> NEW GAME -> character creator (creator.rs) -> game; LOAD GAME (saves.rs);
//! OPTIONS (Controls / Display / Audio); EXTRAS (Credits from credits_full.xtbl).
//! In game Esc opens the pause menu (tabs, Save/Load, Options, Quit Game).
//! Confirm dialogs for quitting / loading / overwriting / restoring defaults.
//! Keyboard (arrows/WASD, Enter, Esc, Q/E) and mouse (hover, click, right
//! click = back, wheel) both drive every screen.
//!
//! Layout is in the coordinates of the 1920x1080 reference capture
//! (`_engine_scratch/claude_agents/menu_ref/real_main_menu_1080.png`) and
//! scaled by height. VERIFIED (measured on the capture / data): main menu item
//! strings + order, panel rect (709,445)-(1213,806) black ~0.81, row pitch
//! 41.7 px, gold gradient selection bar (721..1200, 42 px high) with BLACK text
//! (cap 24 px) and grey (0.31) unselected text (cap 19 px), logo rect.
//! Strings are the retail US_Strings.txt values. Display option rows are the
//! ones the recompiled game builds (research/OPTIONS_MENU_HANDOFF.md).
//! GUESSED: the panel ornament composition, title / legal / pause / options /
//! dialog / credits geometry, pause tab set and order, the font (px_thin: the
//! capture's sans face matches it; the px_* UI font family is the retail one).

use crate::creator::{Creator, CreatorAction, CreatorInput, CreatorPage, PlayerLook};
use sr_ui::{Align, FontAtlas, UiQuad};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};
#[path = "mods175_menu.rs"]
mod mods175_menu; // mods175: MODS screen
#[path = "pause_menu.rs"]
pub(crate) mod pause_menu; // front27: retail pause menu + confirm dialog

/// s27: retail boot flow (boot movies -> main menu). STILWATER_OLD_BOOT=1 keeps legal art + PRESS ENTER.
fn retail_boot() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(retail_boot_raw146); } retail_boot_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn retail_boot_raw146() -> bool {
    std::env::var_os("STILWATER_OLD_BOOT").is_none()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Legal,
    Title,
    Main,
    Load,
    Options,
    Controls,
    Display,
    Audio,
    Graphics, // gfx53
    Tweaks, // settings70: ADVANCED pages (tweak70 registry)
    Extras,
    Mods, // mods175
    Credits,
    Creator,
    Pause,
    InGame,
}

/// menu6: `--menu-shot` extra state (dialog / pause tab) parsed with the screen.
static SHOT_VARIANT: Mutex<String> = Mutex::new(String::new());
/// menu6: `--menu-shot main@x,y,z,yaw,pitch` camera override (tuning shots).
static SHOT_CAMERA: Mutex<Option<([f32; 3], f32, f32)>> = Mutex::new(None);
/// menu7: `--menu-shot main@x,y,z,yaw,pitch,fov,hour` optional FOV / hour override.
static SHOT_FOV_HOUR: Mutex<(Option<f32>, Option<f32>)> = Mutex::new((None, None));

impl Screen {
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.to_ascii_lowercase();
        let (s, cam) = s.split_once('@').unwrap_or((s.as_str(), ""));
        let v: Vec<f32> = cam.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        if v.len() >= 5 {
            *SHOT_CAMERA.lock().unwrap_or_else(|e| e.into_inner()) = Some(([v[0], v[1], v[2]], v[3], v[4]));
            *SHOT_FOV_HOUR.lock().unwrap_or_else(|e| e.into_inner()) = (v.get(5).copied(), v.get(6).copied());
        }
        let (base, variant) = s.split_once(':').unwrap_or((s, ""));
        *SHOT_VARIANT.lock().unwrap_or_else(|e| e.into_inner()) = variant.to_owned();
        Some(match base {
            "legal" => Self::Legal,
            "title" => Self::Title,
            "main" => Self::Main,
            "load" => Self::Load,
            "options" => Self::Options,
            "controls" => Self::Controls,
            "display" => Self::Display,
            "audio" => Self::Audio,
            "graphics" => Self::Graphics, // gfx53
            "advanced" | "tweaks" => Self::Tweaks, // settings70
            "extras" => Self::Extras,
            "mods" => Self::Mods, // mods175
            "credits" => Self::Credits,
            "creator" => Self::Creator,
            "pause" => Self::Pause,
            "ingame" | "bare" => Self::InGame, // menu7: backdrop only (camera tuning)
            _ => return None,
        })
    }

    fn is_options(self) -> bool {
        matches!(self, Self::Options | Self::Controls | Self::Display | Self::Audio | Self::Graphics | Self::Tweaks) // gfx53 // settings70
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    Accept,
    Back,
    PageLeft,
    PageRight,
    /// s10-menu_input: Xbox 360 Start; kept separate from A/Accept because
    /// Start resumes the pause screen but must not activate the first row.
    Start,
    /// play180: X (pad) / R (keyboard); right stick up / down (pad only). Used by the audio players.
    Alt,
    StickUp,
    StickDown,
}

impl MenuKey {
    pub fn from_key(code: winit::keyboard::KeyCode) -> Option<Self> {
        use winit::keyboard::KeyCode as K;
        Some(match code {
            K::ArrowUp | K::KeyW => Self::Up,
            K::ArrowDown | K::KeyS => Self::Down,
            K::ArrowLeft | K::KeyA => Self::Left,
            K::ArrowRight | K::KeyD => Self::Right,
            K::Enter | K::NumpadEnter | K::Space => Self::Accept,
            K::Escape | K::Backspace => Self::Back,
            K::KeyQ | K::PageUp => Self::PageLeft,
            K::KeyE | K::PageDown | K::Tab => Self::PageRight,
            K::KeyR if crate::mp3player180::on() => Self::Alt, // play180
            _ => return None,
        })
    }

    /// s10-menu_input: verified Xbox 360 button masks from
    /// `tools/rexglue-sdk/include/rex/input/input.h:35-50` and
    /// `stilwater/docs/research/codex/sx_input.answer.md`.
    pub fn from_pad_buttons(buttons: u16) -> Option<Self> {
        const DPAD_UP: u16 = 0x0001;
        const DPAD_DOWN: u16 = 0x0002;
        const DPAD_LEFT: u16 = 0x0004;
        const DPAD_RIGHT: u16 = 0x0008;
        const START: u16 = 0x0010;
        const B: u16 = 0x2000;
        const LB: u16 = 0x0100;
        const RB: u16 = 0x0200;
        const A: u16 = 0x1000;
        if buttons & DPAD_UP != 0 { Some(Self::Up) }
        else if buttons & DPAD_DOWN != 0 { Some(Self::Down) }
        else if buttons & DPAD_LEFT != 0 { Some(Self::PageLeft) }
        else if buttons & DPAD_RIGHT != 0 { Some(Self::PageRight) }
        else if buttons & START != 0 { Some(Self::Start) }
        else if buttons & B != 0 { Some(Self::Back) }
        else if buttons & LB != 0 { Some(Self::PageLeft) }
        else if buttons & RB != 0 { Some(Self::PageRight) }
        else if buttons & A != 0 { Some(Self::Accept) }
        else { None }
    }
}

/// s10-menu_input: edge/repeat adapter for a polled pad. The button masks and
/// edge semantics are verified; 350 ms initial delay / 100 ms repeat are
/// GUESSED pending a retail input trace.
#[derive(Clone, Copy, Debug, Default)]
pub struct MenuRepeat {
    held: Option<MenuKey>,
    elapsed: f32,
}

impl MenuRepeat {
    pub fn clear(&mut self) {
        self.held = None;
        self.elapsed = 0.0;
    }

    /// Returns one action on the press edge, then repeats navigation actions.
    pub fn poll(&mut self, key: Option<MenuKey>, dt: f32) -> Option<MenuKey> {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        let repeatable = matches!(key, Some(MenuKey::Up | MenuKey::Down | MenuKey::Left | MenuKey::Right | MenuKey::PageLeft | MenuKey::PageRight));
        if key != self.held {
            self.held = key;
            self.elapsed = 0.0;
            return key;
        }
        if !repeatable {
            return None;
        }
        self.elapsed += dt;
        if self.elapsed < 0.35 {
            return None;
        }
        self.elapsed -= 0.10;
        key
    }
}

/// Which save a load / overwrite refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveRef {
    Quick,
    Slot(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    None,
    /// Build the creator (needs the character assets) and show it.
    OpenCreator,
    /// Leave the menus and play (the look the creator produced, if any).
    StartGame(Option<PlayerLook>),
    Resume,
    /// Exit the program.
    Quit,
    /// Pause > Options > Quit Game confirmed: back to the main menu.
    ToMainMenu,
    /// The Load / Save list was opened: call `set_saves(list_saves(..))`.
    OpenSaves,
    LoadGame(SaveRef),
    SaveGame(u8),
    /// gamesel56: NEW GAME > SAINTS ROW 2: start SR2 mode.
    StartSr2,
    /// gamesel56: load / write an SR2 save (saves\\sr2).
    LoadSr2(SaveRef),
    SaveSr2(u8),
}

/// Player options (Options screens), saved to `options.txt`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// Controls > Invert Y.
    pub invert_look: bool,
    /// Controls > Mouse Sensitivity (PC row; multiplier).
    pub sensitivity: f32,
    /// Display > HUD (engine row).
    pub show_hud: bool,
    pub invert_rotation: bool,
    pub stick_accel: bool,
    pub brightness: f32,
    pub gamma: f32,
    pub subtitles: bool,
    /// Display > Mini Map View: true = rotating.
    pub minimap_rotate: bool,
    pub sfx: f32,
    pub music: f32,
    pub voice: f32,
    pub ambience: f32,
    pub radio_on_entry: bool,
    /// Controls > Vibration. No gamepad backend is present in the current exe.
    pub vibration: bool,
    /// Display > Resolution: 0 keeps the startup size; 1..=3 are retail PC presets.
    pub resolution: u8,
    /// gfx53: Graphics page settings (options.rs GfxSettings, gfx_* keys).
    pub gfx: crate::options::GfxSettings,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            invert_look: false,
            sensitivity: 1.0,
            show_hud: true,
            invert_rotation: false,
            stick_accel: false,
            brightness: 0.5,
            gamma: 0.5,
            subtitles: true,
            minimap_rotate: true,
            sfx: 0.8,
            music: 0.8,
            voice: 0.8,
            ambience: 0.8,
            radio_on_entry: true,
            vibration: true,
            resolution: 0,
            gfx: crate::options::GfxSettings::default(), // gfx53
        }
    }
}

impl Options {
    fn path() -> std::path::PathBuf {
        std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("options.txt"))).unwrap_or_else(|| "options.txt".into())
    }

    pub fn load() -> Self {
        let mut o = Self::default();
        let text = std::fs::read_to_string(Self::path()).unwrap_or_default(); // gfx53: no file = defaults (+ QA override below)
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let b = v == "1" || v.eq_ignore_ascii_case("true");
            let f = v.parse::<f32>().ok().filter(|f| f.is_finite());
            match k {
                "invert_y" => o.invert_look = b,
                "invert_rotation" => o.invert_rotation = b,
                "stick_accel" => o.stick_accel = b,
                "mouse_sensitivity" => o.sensitivity = f.unwrap_or(1.0).clamp(0.2, 3.0),
                "hud" => o.show_hud = b,
                "brightness" => o.brightness = f.unwrap_or(0.5).clamp(0.0, 1.0),
                "gamma" => o.gamma = f.unwrap_or(0.5).clamp(0.0, 1.0),
                "subtitles" => o.subtitles = b,
                "minimap_rotate" => o.minimap_rotate = b,
                "sfx" => o.sfx = f.unwrap_or(0.8).clamp(0.0, 1.0),
                "music" => o.music = f.unwrap_or(0.8).clamp(0.0, 1.0),
                "voice" => o.voice = f.unwrap_or(0.8).clamp(0.0, 1.0),
                "ambience" => o.ambience = f.unwrap_or(0.8).clamp(0.0, 1.0),
                "radio_on_entry" => o.radio_on_entry = b,
                "vibration" => o.vibration = b,
                "menu_theme" => crate::menu_theme189::parse(v), // theme189
                "key_aim" => crate::gunwhip121::set_aim_key(v), // play121 GUNWHIP121: aim binding (default Z)
                "resolution" => o.resolution = f.map(|v| v as i32).unwrap_or(0).clamp(0, RESOLUTION_LABELS.len() as i32 - 1) as u8, // gfx53: 6 presets
                _ if crate::tweak70::parse_kv(k, v) => {} // settings70: tw_<key> (tweak70 registry)
                _ => { o.gfx.parse_kv(k, v); } // gfx53
            }
        }
        // gfx53: QA override STILWATER_GFX53_SET="fov=6;draw_peds=0" (gfx_* keys without the prefix, menu indices) - A/B runs in one job.
        if let Ok(set) = std::env::var("STILWATER_GFX53_SET") {
            for kv in set.split([';', ',']) {
                if let Some((k, v)) = kv.split_once('=') { o.gfx.parse_kv(&format!("gfx_{}", k.trim()), v.trim()); }
            }
            log::info!("gfx53 QA set {set:?} -> {:?}", o.gfx);
        }
        crate::tweak70::mirror71(o.subtitles, o.minimap_rotate, o.show_hud); // settings71: SR2 HUD reads the Display page
        o
    }

    pub fn save(&self) {
        crate::tweak70::mirror71(self.subtitles, self.minimap_rotate, self.show_hud); // settings71: live in SR2
        let b = |v: bool| if v { 1 } else { 0 };
        let text = format!(
            "invert_y={}\ninvert_rotation={}\nstick_accel={}\nmouse_sensitivity={:.2}\nhud={}\nbrightness={:.2}\ngamma={:.2}\nsubtitles={}\nminimap_rotate={}\nsfx={:.2}\nmusic={:.2}\nvoice={:.2}\nambience={:.2}\nradio_on_entry={}\nvibration={}\nresolution={}\n",
            b(self.invert_look),
            b(self.invert_rotation),
            b(self.stick_accel),
            self.sensitivity,
            b(self.show_hud),
            self.brightness,
            self.gamma,
            b(self.subtitles),
            b(self.minimap_rotate),
            self.sfx,
            self.music,
            self.voice,
            self.ambience,
            b(self.radio_on_entry),
            b(self.vibration),
            self.resolution
        ) + &format!("key_aim={}\n", crate::gunwhip121::aim_key_name()) // play121 GUNWHIP121
            + &if crate::menu_theme189::enabled() { crate::menu_theme189::save_line() } else { String::new() } // theme189
            + &self.gfx.save_lines() + &crate::tweak70::save_lines(); // gfx53 // settings70: + tw_ keys
        if let Err(e) = std::fs::write(Self::path(), text) {
            log::warn!("options: save failed: {e}");
        }
    }
}

/// One row of the Load / Save list.
#[derive(Clone, Debug)]
pub struct SaveEntry {
    pub r: SaveRef,
    pub game: crate::saves::Game, // gamesel56
    pub ms: u64, // gamesel56: save time (sort across games)
    pub name: String,
    pub date: String,
    pub time: String,
}

/// Every save that exists (quicksave + the three engine slots), newest first.
pub fn list_saves(saves: &crate::saves::Saves) -> Vec<SaveEntry> {
    let mut out: Vec<(u64, SaveEntry)> = Vec::new();
    let mut push = |r: SaveRef, g: crate::savefile::SaveGame| {
        let (date, time) = date_time(g.timestamp_ms);
        let name = match r {
            SaveRef::Quick => format!("Quicksave - {}", g.display_name),
            SaveRef::Slot(_) => g.display_name.clone(),
        };
        let game = crate::saves::game_of(&g); // gamesel56
        out.push((g.timestamp_ms, SaveEntry { r, name, date, time, game, ms: g.timestamp_ms }));
    };
    if let Ok(g) = saves.load_quick() {
        push(SaveRef::Quick, g);
    }
    // s10-menu_extras: SaveStore::path accepts 0..=2.  The old 0..10 scan
    // silently hid the mismatch and the save fallback later emitted slot 9.
    for slot in 0..3u8 {
        if let Ok(g) = saves.load_slot(slot) {
            push(SaveRef::Slot(slot), g);
        }
    }
    out.sort_by(|a, b| b.0.cmp(&a.0));
    out.into_iter().map(|(_, e)| e).collect()
}

/// gamesel56: main menu LOAD GAME = the saves of both games, each tagged with its game
/// (an entry loads into its own game). Saves::load_* already drop the other game's files.
pub fn list_saves_all(sr1: &crate::saves::Saves) -> Vec<SaveEntry> {
    use crate::saves::{Game, Saves};
    let sr2 = Saves::for_game(Game::Sr2);
    let mut v: Vec<SaveEntry> = list_saves(sr1).into_iter().chain(list_saves(&sr2)).collect();
    for e in &mut v {
        e.name = format!("{}: {}", match e.game { crate::saves::Game::Sr1 => "SR1", crate::saves::Game::Sr2 => "SR2" }, e.name); // short tag: the long title ran into the date column
    }
    v.sort_by_key(|e| std::cmp::Reverse(e.ms)); // newest first across both games
    v
}

/// `dd.mm.yy`, `hh:mm:ss` (UTC) of a unix time in ms, like SAVELOAD_DATE/TIME.
fn date_time(ms: u64) -> (String, String) {
    let secs = ms / 1000;
    let days = (secs / 86400) as i64;
    let rem = secs % 86400;
    // Civil from days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    (format!("{:02}.{:02}.{:02}", m, d, y % 100), format!("{:02}:{:02}:{:02}", rem / 3600, rem / 60 % 60, rem % 60))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DialogKind {
    QuitDesktop,
    QuitToMain,
    Notice,
    Mp3Del, // play180: delete the playlist
    Mp3Note, // play180: notice with a retail title
    Restore(Screen),
    Load(SaveRef),
    Overwrite(u8),
}

#[derive(Clone, Debug)]
struct Dialog {
    kind: DialogKind,
    title: &'static str,
    text: String,
    buttons: Vec<&'static str>,
    cursor: usize,
}

impl Dialog {
    fn confirm(kind: DialogKind, text: &str) -> Self {
        // MENU_TITLE_CONFIRM, CONTROL_YES / CONTROL_NO; default on NO (GUESSED).
        Self { kind, title: "CONFIRM", text: text.to_owned(), buttons: vec!["YES", "NO"], cursor: 1 }
    }
    fn notice(text: &str) -> Self {
        Self { kind: DialogKind::Notice, title: "NOTICE", text: text.to_owned(), buttons: vec!["OK"], cursor: 0 }
    }
}

/// What a mouse position hits (filled while drawing).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit {
    Row(usize),
    Tab(usize),
    Button(usize),
    Filter(usize), // front27: pause map filter icon
    /// Slider / choice arrows of a row: (row, -1 | +1).
    Step(usize, i32),
    /// gfxmenu64: VISUALS page tab.
    Page(usize),
    /// play180: something on the audio player tab.
    Mp3(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum RowKind {
    Link,
    Toggle(bool),
    Slider(f32),
    Choice(&'static str),
    /// Shown but not usable (text only).
    Info,
}

#[derive(Clone, Debug)]
struct Row {
    label: String,
    kind: RowKind,
}

impl Row {
    fn link(l: &str) -> Self {
        Self { label: l.to_owned(), kind: RowKind::Link }
    }
    fn info(l: &str) -> Self {
        Self { label: l.to_owned(), kind: RowKind::Info }
    }
}

/// Main menu (MAINMENU_* strings, retail order from the capture).
/// gamesel56: NEW GAME choice (SR1 = the retail new game flow, SR2 = SR2 mode).
const GAME_ITEMS: [&str; 2] = ["SAINTS ROW", "SAINTS ROW 2"];
const SR2_MISSING_TEXT: &str = "Saints Row 2 was not found.\nRun Stilwater Setup again and choose your Saints Row 2 folder.";
const MAIN_ITEMS: [&str; 7] = ["NEW GAME", "LOAD GAME", "XBOX LIVE", "SYSTEM LINK", "OPTIONS", "DOWNLOADABLE CONTENT", "EXTRAS"];
// s10-menu_options_apply: PC resolutions recovered in research/OPTIONS_MENU_HANDOFF.md.
// gfx53: + 1600 x 900 / 1920 x 1080 appended (old saved indices 0..3 keep their meaning); RESOLUTION_ORDER = menu cycle order.
pub const RESOLUTION_LABELS: [&str; 6] = ["Current", "1280 x 720", "2560 x 1440", "3840 x 2160", "1600 x 900", "1920 x 1080"];
pub const RESOLUTION_SIZES: [(u32, u32); 6] = [(0, 0), (1280, 720), (2560, 1440), (3840, 2160), (1600, 900), (1920, 1080)];
pub const RESOLUTION_ORDER: [u8; 6] = [0, 1, 4, 5, 2, 3];
/// gfx53: next resolution index in menu order.
pub fn resolution_step(cur: u8, d: i32) -> u8 {
    let n = RESOLUTION_ORDER.len() as i32;
    let at = RESOLUTION_ORDER.iter().position(|&r| r == cur).unwrap_or(0) as i32;
    RESOLUTION_ORDER[(at + d).rem_euclid(n) as usize]
}

// s10-menu_options_apply: resolution 0 intentionally means the command-line/window startup size.
pub fn resolution_size(index: u8, fallback: (u32, u32)) -> (u32, u32) {
    let (w, h) = RESOLUTION_SIZES.get(index as usize).copied().unwrap_or((0, 0));
    if w == 0 || h == 0 { fallback } else { (w, h) }
}
/// Pause tabs (PAUSEMENU_CAT_* strings). menu7: set + order VERIFIED: the story
/// pause builder sub_822BFA88 adds MAP 26, INFO 32, HELP 42, PHONE 29, MP3 27
/// (label "AUDIO PLAYER"), SAVE/LOAD 44, OPTIONS 43 (tab name, menu id).
const PAUSE_TABS: [&str; 7] = ["MAP", "INFO", "HELP", "HOMIES", "AUDIO PLAYER", "SAVE/LOAD", "OPTIONS"];
const TAB_MAP: usize = 0;
const TAB_INFO: usize = 1; // menu7
const TAB_HELP: usize = 2; // menu7
const TAB_AUDIO: usize = 4; // play180
const TAB_SAVELOAD: usize = 5;
const TAB_OPTIONS: usize = 6;
/// menu7: INFO tab rows (INFO_* strings, order as in US_Strings.txt - GUESSED).
const INFO_ROWS: [&str; 6] = ["Objectives", "Message Log", "Story", "Activities", "Statistics", "Achievements"];
/// menu7: INFO child page titles (INFO_*_TITLE).
const INFO_TITLES: [&str; 6] = ["OBJECTIVES", "MESSAGE LOG", "STORY", "ACTIVITIES", "STATISTICS", "ACHIEVEMENTS"];

/// menu7: one HELP tab category (help_screen_categories.xtbl, VERIFIED data):
/// label (HELP_CAT_*), pages (title, text) from help_screens.xtbl `OnPage`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HelpCat {
    pub name: String,
    pub label: String,
    pub pages: Vec<(String, String)>,
}

/// menu7: US_Strings.txt (UTF-16 LE `KEY=value` lines, `\n` escapes).
pub fn parse_us_strings(b: &[u8]) -> std::collections::HashMap<String, String> {
    let b = b.strip_prefix(&[0xFF, 0xFE]).unwrap_or(b);
    let u: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    String::from_utf16_lossy(&u)
        .lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.replace("\\n", "\n").trim_end().to_owned()))
        .collect()
}

fn xml_blocks<'s>(s: &'s str, tag: &str) -> Vec<&'s str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = rest.find(&open) {
        let body = &rest[i + open.len()..];
        // nested <_Editor><Category> blocks never contain the outer tag again at depth 0
        // for these two tables except `Category` inside `_Editor`: skip those.
        let Some(j) = find_close(body, &open, &close) else { break };
        out.push(&body[..j]);
        rest = &body[j + close.len()..];
    }
    out
}

fn find_close(body: &str, open: &str, close: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = 0usize;
    loop {
        let o = body[i..].find(open).map(|x| x + i);
        let c = body[i..].find(close).map(|x| x + i)?;
        match o {
            Some(o) if o < c => {
                depth += 1;
                i = o + open.len();
            }
            _ => {
                if depth == 0 {
                    return Some(c);
                }
                depth -= 1;
                i = c + close.len();
            }
        }
    }
}

fn xml_field<'s>(block: &'s str, tag: &str) -> Option<&'s str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let i = block.find(&open)? + open.len();
    let j = block[i..].find(&close)? + i;
    Some(block[i..j].trim())
}

/// menu7: the story-mode HELP tab: categories in table order whose DisplayMask
/// is Single or Both (Multi = multiplayer only), each with its pages.
pub fn parse_help(cats: &[u8], pages: &[u8], strings: &std::collections::HashMap<String, String>) -> Vec<HelpCat> {
    let text = |k: &str| strings.get(k).cloned().unwrap_or_else(|| k.to_owned());
    let story = |b: &str| !matches!(xml_field(b, "DisplayMask"), Some("Multi"));
    let cats = String::from_utf8_lossy(cats);
    let pages = String::from_utf8_lossy(pages);
    let page_blocks = xml_blocks(&pages, "HelpPage");
    let table = xml_field(&cats, "Table").unwrap_or(&cats).to_owned();
    xml_blocks(&table, "Category")
        .into_iter()
        .filter(|b| xml_field(b, "Name").is_some() && story(b))
        .map(|b| {
            let name = xml_field(b, "Name").unwrap_or_default().to_owned();
            let label = text(xml_field(b, "DisplayName").unwrap_or_default());
            let pages = page_blocks
                .iter()
                .filter(|p| xml_field(p, "OnPage").is_some_and(|o| o.eq_ignore_ascii_case(&name)) && story(p))
                .map(|p| (text(xml_field(p, "DisplayName").unwrap_or_default()), text(xml_field(p, "DisplayText").unwrap_or_default())))
                .collect();
            HelpCat { name, label, pages }
        })
        .collect()
}

pub const LOGO_PEG: &str = "interface-backend.peg_xbox2";
pub const LOGO_TEXTURE: &str = "hud_sheet_15.tga";
/// missions10: second frontend sheet (512x512: fleur divider, bars, MP3 player).
pub const ORN_TEXTURE: &str = "hud_sheet_13.tga"; // menu11: = menu_ref tex-1352 (help atlas; VERIFIED by decoded dump)
pub const ORN_PEG: &str = LOGO_PEG; // menu11: interface-backend.peg_xbox2
const LEGAL_PEG: &str = "startup-interface.peg_xbox2";
const LEGAL_TEXTURE: &str = "startup_loading.tga";
const TITLE_PEG: &str = "interface-startup.peg_xbox2";
const TITLE_TEXTURE: &str = "interface-startup.tga";
// s10-menu_extras: asset inventory names this sheet in interface-credits.peg.
const CREDITS_PEG: &str = "interface-credits.peg_xbox2";
const CREDITS_TEXTURE: &str = "ui_credits_default.tga";
const FONT: &str = "px_thin.vf3_xbox2";

/// hud_sheet_15 pieces as fractions of the atlas, measured on the 640x427
/// dump of the 768x512 atlas (menu_ref/tex-1351). [u0, v0, u1, v1].
fn atlas(x: f32, y: f32, w: f32, h: f32) -> [f32; 4] {
    [x / 640.0, y / 427.0, (x + w) / 640.0, (y + h) / 427.0]
}

// Colours measured on the capture.
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const ITEM_GREY: [f32; 4] = [0.31, 0.31, 0.31, 1.0];
const DIM_GREY: [f32; 4] = [0.19, 0.19, 0.19, 1.0];
const LIGHT: [f32; 4] = [0.78, 0.78, 0.78, 1.0];
/// The capture blends in gamma space; the overlay blends in linear (sRGB
/// targets). A black quad of gamma-space alpha `a` = linear alpha 1-(1-a)^2.2.
const fn black(a_lin: f32) -> [f32; 4] {
    [0.0, 0.0, 0.0, a_lin]
}
/// Panel: measured 0.81 (gamma) -> 0.974 linear.
const PANEL: [f32; 4] = black(0.974);
/// Gold bar gradient: left, middle, right (capture x 740 / 960 / 1180).
const GOLD_L: [f32; 3] = [0.761, 0.667, 0.353];
const GOLD_M: [f32; 3] = [0.686, 0.510, 0.082];
const GOLD_R: [f32; 3] = [0.580, 0.384, 0.012];
const GOLD: [f32; 4] = [0.82, 0.62, 0.10, 1.0];

/// Reference-space metrics of the main menu (1920x1080 capture).
const PANEL_X: f32 = 709.0;
const PANEL_W: f32 = 504.0;
const ROW_PITCH: f32 = 41.67;
const MAIN_FIRST_ROW: f32 = 498.5;
const CAP_ITEM: f32 = 19.0;
const CAP_SELECTED: f32 = 24.0;

/// Camera of the menus: the street corner south-east of the Saints' church,
/// looking at its spire and rose window at dusk (GUESSED pose matched by eye
/// to the capture). (pos, yaw, pitch), time of day.
/// missions10: fitted to real_main_menu_1080.png by a masked edge-correlation
/// search over ~200 renders (_engine_scratch/menu10/fit.py); spire, telephone
/// pole, curb corner and crosswalk line up within a few px. Still a fit, not
/// a recovered retail constant.
pub const MENU_CAMERA: ([f32; 3], f32, f32) = ([728.77, -3.13, 21.15], 201.85, 14.2);
/// missions10: 20.0 = the `Dusk1` key of time_of_day.xtbl (Time=2000).
pub const MENU_HOUR: f32 = 20.0;
/// menu7: vertical FOV of the menu backdrop (creator pages leave a narrower one).
pub const MENU_CAMERA_FOV: f32 = 48.4; // missions10: fitted (was 65)

/// menu7: time of day a headless `--menu-shot` must use (the menus force their
/// own dusk, whatever `--time` says); None for screens without the backdrop.
pub fn shot_hour(screen: Screen) -> Option<f32> {
    let o = SHOT_FOV_HOUR.lock().unwrap_or_else(|e| e.into_inner()).1;
    if o.is_some() {
        return o;
    }
    (screen != Screen::Creator && screen != Screen::Pause && screen != Screen::InGame).then_some(MENU_HOUR)
}

/// Credits roll line.
#[derive(Clone, Debug)]
struct CreditLine {
    text: String,
    /// 0 section, 1 heading, 2 sub heading, 3 entry, 4 gap.
    style: u8,
}

/// A loaded menu font with its cap metrics (atlas pixels).
struct MenuFont {
    atlas: FontAtlas,
    cap_top: f32,
    cap_h: f32,
}

/// theme189: the SR2 menu (made when it is first shown), its font and highlight for the other screens.
#[derive(Default)]
struct Theme189 {
    menu: Option<crate::menu_theme189::Menu>,
    font: Option<std::rc::Rc<MenuFont>>,
    glow: Option<[(String, [f32; 4]); 2]>, // middle, left side
    failed: bool,
}

pub struct Frontend {
    pub screen: Screen,
    pub options: Options,
    cursor: usize,
    /// Screen to go back to from Options.
    options_from: Screen,
    pub creator: Option<Creator>,
    t: f32,
    /// Seconds on the current screen.
    screen_t: f32,
    dialog: Option<Dialog>,
    pause_tab: usize,
    /// Load list (true) / save list (false).
    saves_load: bool,
    saves_from: Screen,
    saves: Vec<SaveEntry>,
    credits: Vec<CreditLine>,
    // s10-menu_extras: interface-credits.peg_xbox2 is a separate retail sheet.
    have_credits: bool,
    font: Option<MenuFont>,
    have_logo: bool,
    have_orn: bool, // missions10
    have_legal: bool,
    have_title_bg: bool,
    have_map: bool,
    hits: RefCell<Vec<([f32; 4], Hit)>>,
    /// A game is running (pause menu reachable, main menu NEW GAME restarts).
    pub in_game: bool,
    /// Player position (engine X/Z) for the pause map.
    pub player_xz: [f32; 2],
    /// menu7: HELP tab data and the pause sub page: (row, page) of INFO / HELP.
    pub help: Vec<HelpCat>,
    pause_sub: Option<(usize, Option<usize>)>,
    pause_filter: usize, // front27: pause map filter (PAUSE_MAP_FILTER_*)
    pause_zoom: f32, // front27: pause map zoom (1 = ~1500 m across)
    pause_pan: [f32; 2], // front27: pause map pan (m, x/z)
    /// pause28: pause map state (player heading x/z, icons, mission objective, waypoint, input).
    pub player_dir: [f32; 2],
    // s25-map_filter: (engine x, engine z, retail sprite, FILTERS index).
    pub map_pois: Vec<(f32, f32, sr_ui::Sprite, u8)>,
    pub map_objective: Option<[f32; 2]>,
    pub map_gps: std::sync::Arc<[glam::Vec3]>,
    pub map_in_mission: bool,
    pub user_waypoint: Option<[f32; 2]>,
    pub map_pad: [f32; 3],
    map_held: [bool; 4],
    map_drag: Option<([f32; 2], bool)>,
    map_was_open: bool,
    map_view: std::cell::Cell<Option<pause_menu::MapView>>,
    /// Short message shown in the pause menu (save result ...).
    toast: Option<(String, f32)>,
    /// Last mouse position (window pixels).
    mouse: [f32; 2],
    /// Time of day before the menus forced the dusk look (app restores it).
    pub saved_hour: Option<f32>,
    /// front14: retail THQ + Volition logo movies before the legal screen.
    boot: Option<crate::boot_logos::BootLogos>,
    /// gamesel56: main menu shows the NEW GAME choice SAINTS ROW / SAINTS ROW 2.
    game_sel: bool,
    /// gamesel56: the running game is SR2 mode (pause = SAVE/LOAD + OPTIONS, SR2 saves only).
    pub sr2_mode: bool,
    /// gfxmenu64: VISUALS page shown (options::PAGES64 index).
    gfx_page: usize,
    /// settings70: ADVANCED page shown (tweak70::pages() index).
    tw_page: usize,
    /// fxmenu64: main-menu VISUALS edits Saints Row 2's look ("Look For" row).
    gfx_look_sr2: bool,
    theme189: RefCell<Theme189>, // theme189: SR2 look of the main menu
    mods: mods175_menu::ModsUi, // mods175
    mp3: pause_menu::mp3menu180::Mp3Ui, // play180
    mp3_shot: Option<Vec<usize>>,
}

impl Frontend {
    pub fn new(start: Screen) -> Self {
        let mut f = Self {
            screen: start,
            options: Options::load(),
            cursor: 0,
            options_from: Screen::Main,
            creator: None,
            t: 0.0,
            screen_t: 0.0,
            dialog: None,
            pause_tab: 0,
            saves_load: true,
            saves_from: Screen::Main,
            saves: Vec::new(),
            credits: Vec::new(),
            have_credits: false,
            font: None,
            have_logo: false,
            have_orn: false,
            have_legal: false,
            have_title_bg: false,
            have_map: false,
            hits: RefCell::new(Vec::new()),
            in_game: start == Screen::InGame,
            player_xz: [0.0, 0.0],
            help: Vec::new(),
            pause_sub: None,
            pause_filter: 0, // front27
            pause_zoom: 1.0, // front27
            pause_pan: [0.0, 0.0], // front27
            player_dir: [0.0, -1.0], map_pois: Vec::new(), map_objective: None, map_in_mission: false, user_waypoint: None, // pause28
            map_gps: Default::default(),
            map_pad: [0.0; 3], map_held: [false; 4], map_drag: None, map_was_open: false, map_view: std::cell::Cell::new(None),
            // pause28 coord29
            toast: None,
            mouse: [-1.0, -1.0],
            saved_hour: None,
            boot: None, // front14
            game_sel: false, // gamesel56
            sr2_mode: false, // gamesel56
            gfx_page: 0, // gfxmenu64
            tw_page: 0, // settings70
            gfx_look_sr2: false, // fxmenu64
            theme189: Default::default(), // theme189
            mods: Default::default(), // mods175
            mp3: Default::default(), // play180
            mp3_shot: None,
        };
        f.apply_shot_variant();
        f
    }

    /// `--menu-shot main:quit`, `pause:options`, ... (screenshots only).
    fn apply_shot_variant(&mut self) {
        let v = std::mem::take(&mut *SHOT_VARIANT.lock().unwrap_or_else(|e| e.into_inner()));
        if v.is_empty() {
            return;
        }
        match v.as_str() {
            "quit" => self.dialog = Some(Dialog::confirm(DialogKind::QuitDesktop, QUIT_DEMO_TEXT)),
            "quitgame" => self.dialog = Some(Dialog::confirm(DialogKind::QuitToMain, QUIT_FULL_TEXT)),
            v if v.starts_with("ingame") => { // gfx53: `--menu-shot graphics:ingame12` = options page opened from the pause menu, cursor 12
                self.options_from = Screen::Pause;
                self.in_game = true;
                if let Ok(n) = v["ingame".len()..].parse::<usize>() { self.cursor = n; }
            }
            v if v.starts_with("page") => { // gang176 QA: `--menu-shot graphics:page2.8` = options page 2, cursor 8
                let mut n = v["page".len()..].split('.').filter_map(|x| x.parse::<usize>().ok());
                self.gfx_page = n.next().unwrap_or(0);
                self.cursor = n.next().unwrap_or(0);
            }
            "notice" => self.dialog = Some(Dialog::notice(NOT_AVAILABLE)),
            "save" => {
                self.saves_load = false;
            }
            "sr1" | "sr2" if self.screen == Screen::Mods => self.mods_tab(if v == "sr1" { 1 } else { 2 }), // mods175
            "newgame" => self.game_sel = crate::saves::gamesel_on(), // gamesel56: `--menu-shot main:newgame`
            _ => {
                // menu7: `pause:help.<cat>[.<page>]` / `pause:info.<row>` child pages
                let mut parts = v.split('.');
                let v = parts.next().unwrap_or_default().to_owned();
                let sub: Vec<usize> = parts.filter_map(|x| x.parse().ok()).collect();
                if let Some(&c) = sub.first() {
                    self.pause_sub = Some((c, sub.get(1).copied()));
                    self.cursor = 0;
                }
                if let Some(i) = PAUSE_TABS.iter().position(|t| t.to_ascii_lowercase().replace(['/', ' '], "") == v.replace(['/', ' '], "")) {
                    self.pause_tab = i;
                    if i == TAB_AUDIO && crate::mp3player180::on() { self.pause_sub = None; self.mp3_shot = Some(sub.clone()); } // play180 QA (done in load_textures)
                } else if let Ok(n) = v.parse::<usize>() {
                    self.cursor = n;
                }
            }
        }
        if self.screen == Screen::Pause {
            self.in_game = true;
        }
    }

    /// front14: start the retail boot logos (only from the legal screen).
    pub fn start_boot_logos(&mut self) {
        if self.screen == Screen::Legal {
            self.boot = crate::boot_logos::BootLogos::start();
        }
    }

    /// front14: boot logos are playing (legal screen waits).
    pub fn booting(&self) -> bool {
        self.boot.is_some()
    }

    /// coord148 PRELOAD148: an opaque fullscreen pre-game screen hides the 3D world (boot logos, legal, title with its art).
    pub fn world_hidden148(&self) -> bool {
        self.booting() || self.screen == Screen::Legal || (self.screen == Screen::Title && self.have_title_bg)
    }

    /// front14: while booting, replace the menu quads with black + the logo frame.
    pub fn draw_boot(&mut self, renderer: &mut sr_render::Renderer, quads: &mut Vec<sr_render::sr_ui::UiQuad>, wait: bool) {
        if let Some(b) = self.boot.as_mut() {
            if wait {
                b.wait_first(renderer);
            }
            b.draw(renderer, quads);
        }
    }

    /// Menus are open (gameplay input is ignored).
    /// settings71: SR2 pause - keep the game HUD drawn behind the menu only on pages that preview it (ADVANCED, GRAPHICS, Display).
    pub fn hud_preview71(&self) -> bool { matches!(self.screen, Screen::Tweaks | Screen::Graphics | Screen::Display) }

    pub fn open(&self) -> bool {
        self.screen != Screen::InGame
    }

    /// The live city is the backdrop at the menu camera (title, main, options from main ...).
    /// menu11: screens drawn over the retail backdrop movie (SR_nite_01.bik); legal/title have own art.
    pub fn wants_menu_movie(&self) -> bool {
        self.wants_menu_camera() && !matches!(self.screen, Screen::Legal | Screen::Title)
    }

    pub fn wants_menu_camera(&self) -> bool {
        match self.screen {
            Screen::InGame | Screen::Pause | Screen::Creator => false,
            s if s.is_options() => self.options_from != Screen::Pause,
            Screen::Load => self.saves_from != Screen::Pause,
            _ => true,
        }
    }

    /// Upload the menu textures and font (call once with the renderer).
    pub fn load_textures(&mut self, assets: &crate::assets::Assets, renderer: &mut sr_render::Renderer) {
        let mut up = |tex: &str, peg: &str| match assets.texture(tex, &[peg.to_owned()]) {
            Some(t) => {
                log::info!("frontend: {tex} {}x{}", t.width, t.height);
                renderer.upload_overlay_texture(&t);
                true
            }
            None => {
                log::warn!("frontend: {tex} ({peg}) not found");
                false
            }
        };
        self.have_logo = up(LOGO_TEXTURE, LOGO_PEG);
        self.have_orn = up(ORN_TEXTURE, ORN_PEG); // menu11: fleur dividers
        self.have_legal = up(LEGAL_TEXTURE, LEGAL_PEG);
        self.have_title_bg = up(TITLE_TEXTURE, TITLE_PEG);
        // s10-menu_extras: the credits screen owns its own retail background sheet.
        self.have_credits = up(CREDITS_TEXTURE, CREDITS_PEG);
        let map_loaded = up(sr_ui::MAP_TEXTURE.1, sr_ui::MAP_TEXTURE.0);
        crate::map55::load(assets); // map55: hood geometry + names
        self.have_map = map_loaded;
        crate::creator::load_ui(assets, renderer); // interior10: creator retail UI art (hud_sheet_13/15/10, px_giant* fonts)
        self.font = load_font(assets, renderer, FONT);
        self.credits = load_credits(assets);
        // menu7: HELP tab pages from the retail tables
        if let (Ok(c), Ok(pg), Ok(st)) = (assets.read("help_screen_categories.xtbl"), assets.read("help_screens.xtbl"), assets.read("US_Strings.txt")) {
            self.help = parse_help(&c, &pg, &parse_us_strings(&st));
            log::info!("frontend: {} help categories", self.help.len());
            if crate::mp3player180::on() { self.mp3_load(assets, &parse_us_strings(&st)); if let Some(s) = self.mp3_shot.take() { self.mp3_shot(&s); } } // play180
        }
    }

    /// Build the creator from the character tables.
    pub fn open_creator(&mut self, packs_dir: Option<&std::path::Path>) -> bool {
        let Some(dir) = packs_dir else { return false };
        let packs = match sr_formats::vpp::PackSet::open_dir(dir) {
            Ok(p) => Arc::new(p),
            Err(e) => {
                log::error!("creator: {e}");
                return false;
            }
        };
        match Creator::new(Arc::new(sr_character::Assets::from_packset(packs))) {
            Ok(c) => {
                log::info!("creator: {} presets, {} morphs, {} hair", c.catalog.presets.len(), c.catalog.morphs.len(), c.catalog.hair.len());
                self.creator = Some(c);
                self.go(Screen::Creator);
                true
            }
            Err(e) => {
                log::error!("creator: {e}");
                false
            }
        }
    }

    /// Esc in game.
    pub fn pause(&mut self) {
        self.go(Screen::Pause);
        self.pause_tab = if self.sr2_mode && !crate::sr2_map64::map98() { TAB_SAVELOAD } else { TAB_MAP }; // gamesel56: SR2 has no SR1 map // map98: SR2 pause opens on its MAP tab (retail pause_map)
        self.in_game = true;
    }

    /// gamesel56: the pause tabs of the running game (SR2 mode: SAVE/LOAD + OPTIONS only).
    pub(crate) fn pause_tabs(&self) -> Vec<usize> {
        if self.sr2_mode && crate::sr2_audio180::on() { // play180: + AUDIO (retail order: SAVE/LOAD, OPTIONS, AUDIO)
            if crate::sr2_map64::map98() { vec![TAB_MAP, TAB_SAVELOAD, TAB_OPTIONS, TAB_AUDIO] } else { vec![TAB_SAVELOAD, TAB_OPTIONS, TAB_AUDIO] }
        }
        else if self.sr2_mode && crate::sr2_map64::map98() { vec![TAB_MAP, TAB_SAVELOAD, TAB_OPTIONS] } // map98: + MAP (retail SR2 pause_map)
        else if self.sr2_mode { vec![TAB_SAVELOAD, TAB_OPTIONS] } else { (0..PAUSE_TABS.len()).collect() }
    }

    /// map98: the SR2 pause menu shows its MAP tab (no dialog / sub page over it).
    pub(crate) fn sr2_map_tab98(&self) -> bool {
        self.sr2_mode && crate::sr2_map64::map98() && self.screen == Screen::Pause && self.pause_tab == TAB_MAP && self.dialog.is_none()
    }

    /// play180: the SR2 pause menu shows its AUDIO tab: the strip's labels for the retail screen (true = AUDIO).
    pub(crate) fn sr2_audio_tab180(&self) -> Option<Vec<(String, bool)>> {
        if !(self.sr2_mode && crate::sr2_audio180::on() && self.screen == Screen::Pause && self.pause_tab == TAB_AUDIO && self.dialog.is_none()) { return None; }
        let tag = |t: usize| match t { TAB_SAVELOAD => "PAUSEMENU_CAT_SAVELOAD", TAB_OPTIONS => "PAUSEMENU_CAT_OPTIONS", TAB_AUDIO => "PAUSEMENU_CAT_AUDIO", _ => PAUSE_TABS[t] };
        Some(self.pause_tabs().into_iter().map(|t| (tag(t).to_owned(), t == TAB_AUDIO)).collect())
    }
    /// play180: the retail screen chose tab `n` of the strip.
    pub(crate) fn sr2_pick_tab180(&mut self, n: usize) { if let Some(&t) = self.pause_tabs().get(n) { self.set_tab(t); } }

    /// gamesel56: the save list the Load / Save screen shows: in game = only the running
    /// game's saves; from the main menu = both games, tagged.
    pub fn saves_for_menu(&self, sr1: &crate::saves::Saves) -> Vec<SaveEntry> {
        if !crate::saves::gamesel_on() {
            return list_saves(sr1);
        }
        if self.in_game && self.saves_from == Screen::Pause {
            if self.sr2_mode { list_saves(&crate::saves::Saves::for_game(crate::saves::Game::Sr2)) } else { list_saves(sr1) }
        } else {
            list_saves_all(sr1)
        }
    }

    /// The save list for the Load / Save screen.
    pub fn set_saves(&mut self, saves: Vec<SaveEntry>) {
        self.saves = saves;
        self.cursor = self.cursor.min(self.save_rows().saturating_sub(1));
    }

    /// Message in the pause menu / main menu for a few seconds.
    pub fn say(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), 3.0));
    }

    /// The game started (after the creator or a load).
    pub fn enter_game(&mut self) {
        self.screen = Screen::InGame;
        self.dialog = None;
        self.in_game = true;
    }

    pub fn tick(&mut self, dt: f32) {
        self.t += dt;
        self.screen_t += dt;
        self.map_tick(dt); // pause28: pause map pan / zoom
        self.mods_tick(dt); // mods175
        self.mp3_tick(dt); // play180
        if !self.booting() { self.theme_tick189(dt); } // theme189
        // front14: boot logos precede the legal screen (its timer starts after them).
        if let Some(b) = self.boot.as_mut() {
            if b.tick(dt) {
                self.boot = None;
                // s27: retail goes from the boot movies straight to the main menu (no loading art / PRESS START).
                if self.screen == Screen::Legal && retail_boot() { self.go(Screen::Main); }
            }
            self.screen_t = 0.0;
            return;
        }
        if let Some((_, t)) = self.toast.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                self.toast = None;
            }
        }
        // Legal screen: 5 s, then the title (GUESSED duration).
        if self.screen == Screen::Legal && self.screen_t > 5.0 {
            self.go(if retail_boot() { Screen::Main } else { Screen::Title }); // s27
        }
    }

    pub(crate) fn go(&mut self, s: Screen) { // cine115: pub(crate) for the #13 QA
        self.screen = s;
        self.game_sel = false; // gamesel56
        self.cursor = 0;
        self.screen_t = 0.0;
        self.hits.borrow_mut().clear();
    }

    fn save_rows(&self) -> usize {
        self.saves.len() + usize::from(!self.saves_load)
    }

    /// The selectable rows of a list screen.
    fn rows(&self) -> Vec<Row> {
        let o = &self.options;
        let on = |b: bool| RowKind::Choice(if b { "On" } else { "Off" });
        match self.screen {
            Screen::Main if self.game_sel => GAME_ITEMS.iter().map(|s| Row::link(s)).collect(), // gamesel56
            Screen::Main => mods175_menu::main_items().into_iter().map(Row::link).collect(), // mods175: + MODS
            Screen::Mods => self.mods_rows(), // mods175
            Screen::Options => { let mut r = vec![Row::link("Controls"), Row::link("Display"), Row::link("Audio")]; if crate::options::gfx53_on() { r.push(Row::link("Graphics")); } r.push(Row::link("Advanced")); r } // gfx53 // settings70: + Advanced
            Screen::Tweaks => self.tw_rows(), // settings70
            Screen::Graphics if crate::options::gfxmenu64_on() => self.gfx64_rows(), // gfxmenu64
            Screen::Graphics => self.gfx_rows(), // gfx53
            // s7-options: SR1 PC controls are fixed physical defaults in this
            // executable. The live option rows precede the fixed bindings.
            Screen::Controls => {
                let mut rows = vec![
                    Row { label: "Invert Look".into(), kind: on(o.invert_look) },
                    Row { label: "Mouse Sensitivity".into(), kind: RowKind::Slider(o.sensitivity) },
                    Row { label: "Vibration".into(), kind: on(o.vibration) },
                ];
                rows.extend(crate::options::PC_DEFAULT_BINDINGS
                    .iter()
                    .flat_map(|(action, key)| if *action == "Aim" && crate::gunwhip121::on() { // play121 GUNWHIP121: RMB = melee, aim moved (options.txt key_aim)
                        vec![Row::info(&format!("Aim: {} (options.txt key_aim)", crate::gunwhip121::aim_key_name())), Row::info("Melee / Pistol-whip: Mouse 2")]
                    } else { vec![Row::info(&format!("{action}: {key}"))] })
                    .collect::<Vec<_>>());
                rows.push(Row::link("Restore Defaults"));
                rows
            }
            Screen::Display => vec![
                Row { label: "Brightness".into(), kind: RowKind::Slider(o.brightness) },
                Row { label: "Gamma".into(), kind: RowKind::Slider(o.gamma) },
                Row { label: "Subtitles".into(), kind: on(o.subtitles) },
                Row { label: "Mini Map View".into(), kind: RowKind::Choice(if o.minimap_rotate { "Rotating" } else { "Static" }) },
                Row { label: "Resolution".into(), kind: RowKind::Choice(RESOLUTION_LABELS[(o.resolution as usize).min(RESOLUTION_LABELS.len() - 1)]) }, // gfx53
                Row { label: "HUD".into(), kind: on(o.show_hud) },
                Row::link("Restore Defaults"),
            ],
            Screen::Audio => vec![
                Row { label: "Sound Effects".into(), kind: RowKind::Slider(o.sfx) },
                Row { label: "Music".into(), kind: RowKind::Slider(o.music) },
                Row { label: "Voice".into(), kind: RowKind::Slider(o.voice) },
                Row { label: "Ambience".into(), kind: RowKind::Slider(o.ambience) },
                Row { label: "Vehicle Radio On Entry".into(), kind: on(o.radio_on_entry) },
                Row::link("Restore Defaults"),
            ],
            // s10-menu_extras: MAINMENU_OUTFIT/WIRELESS/CREDITS, in the
            // order used by the retail strings table.  The old two-row list
            // omitted Wireless and put Credits at the wrong index.
            Screen::Extras => vec![Row::link("Outfit Trailer"), Row::link("Wireless"), Row::link("Credits")],
            Screen::Load => {
                let mut r = Vec::new();
                if !self.saves_load {
                    r.push(Row::link("NEW SAVE GAME"));
                }
                r.extend(self.saves.iter().map(|e| Row::link(&e.name)));
                r
            }
            Screen::Pause => match self.pause_tab {
                TAB_SAVELOAD => vec![Row::link("Save Game"), Row::link("Load Game")],
                TAB_OPTIONS => { let mut r = vec![Row::link("Controls"), Row::link("Display"), Row::link("Audio")]; if crate::options::gfx53_on() { r.push(Row::link("Graphics")); } r.push(Row::link("Advanced")); r.push(Row::link("Quit Game")); r } // gfx53 // settings70: + Advanced
                // menu7: INFO / HELP lists, then their child pages
                TAB_INFO if self.pause_sub.is_none() => INFO_ROWS.iter().map(|s| Row::link(s)).collect(),
                TAB_HELP => match self.pause_sub {
                    None => self.help.iter().map(|c| Row::link(&c.label)).collect(),
                    Some((c, None)) => self.help.get(c).map(|c| c.pages.iter().map(|p| Row::link(&p.0)).collect()).unwrap_or_default(),
                    _ => Vec::new(),
                },
                TAB_AUDIO if crate::mp3player180::on() && pause_menu::retail_on() => Vec::new(), // play180: mp3menu180.rs draws it
                3 | 4 => vec![Row::info("No Options Available")],
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// fxmenu64: which game's look the VISUALS menu edits (the running game; main menu = "Look For" row).
    pub(crate) fn gfx_sr2(&self) -> bool {
        if self.options_from == Screen::Pause { self.sr2_mode } else { self.gfx_look_sr2 }
    }

    /// fxmenu64: the app applies SR2's look while the main-menu VISUALS page edits it (live preview).
    pub fn gfx_edit_sr2(&self) -> bool {
        crate::options::gfxmenu64_on() && self.screen == Screen::Graphics && self.options_from != Screen::Pause && self.gfx_look_sr2
    }

    /// gfxmenu64: rows of the current VISUALS page (+ Reset to Defaults).
    fn gfx64_rows(&self) -> Vec<Row> {
        let o = &self.options;
        let sr2 = self.gfx_sr2(); // fxmenu64
        let mut rows: Vec<Row> = crate::options::page_rows64(self.gfx_page.min(crate::options::PAGES64.len() - 1), sr2, self.options_from != Screen::Pause).into_iter().map(|l| {
            let kind = match l {
                "Brightness" => RowKind::Slider(o.brightness),
                "Gamma" => RowKind::Slider(o.gamma),
                _ => match crate::options::gfx64_slider(o, l, sr2) { // fxmenu64: PostSettings sliders
                    Some(v) => RowKind::Slider(v),
                    None => RowKind::Choice(crate::options::gfx64_value(o, l, sr2).unwrap_or("")),
                },
            };
            let label = if crate::options::gfx_restart_pending(l, &o.gfx) { format!("{l} (restart)") } else { l.to_string() };
            Row { label, kind }
        }).collect();
        rows.push(Row::link("Reset to Defaults"));
        rows
    }

    /// gfxmenu64: switch VISUALS page (keeps the cursor on the same label when the new page has it).
    fn gfx64_page(&mut self, page: usize) {
        let n = self.menu_pages70().len().max(1); // settings70: GRAPHICS or ADVANCED pages
        let label = self.rows().get(self.cursor).map(|r| r.label.clone());
        if self.screen == Screen::Tweaks { self.tw_page = page % n; } else { self.gfx_page = page % n; } // settings70
        self.cursor = label.and_then(|l| self.rows().iter().position(|r| r.label == l)).unwrap_or(0);
        self.hits.borrow_mut().clear();
    }

    /// settings70: pages of the paged menu shown now (GRAPHICS = PAGES64, ADVANCED = tweak70 pages).
    pub(crate) fn menu_pages70(&self) -> Vec<&'static str> {
        if self.screen == Screen::Tweaks { crate::tweak70::pages() } else { crate::options::PAGES64.to_vec() }
    }

    /// settings70: current page index of the paged menu.
    pub(crate) fn menu_page70(&self) -> usize {
        let n = self.menu_pages70().len().max(1);
        if self.screen == Screen::Tweaks { self.tw_page.min(n - 1) } else { self.gfx_page.min(n - 1) }
    }

    /// settings70: tweak70 row index of menu row `row` (ADVANCED screen).
    pub(crate) fn tw_row70(&self, row: usize) -> Option<usize> {
        if self.screen != Screen::Tweaks { return None; }
        let pages = crate::tweak70::pages();
        let page = pages.get(self.menu_page70())?;
        crate::tweak70::page_rows(page, self.sr2_mode, self.options_from != Screen::Pause).get(row).copied()
    }

    /// settings70: ADVANCED page rows (tweak70 table) + Reset Page to Defaults.
    fn tw_rows(&self) -> Vec<Row> {
        let pages = crate::tweak70::pages();
        let Some(page) = pages.get(self.menu_page70()) else { return vec![Row::info("No settings yet")] };
        let mut rows: Vec<Row> = crate::tweak70::page_rows(page, self.sr2_mode, self.options_from != Screen::Pause).into_iter().map(|i| {
            let kind = match crate::tweak70::slider(i) {
                Some(v) => RowKind::Slider(v),
                None => RowKind::Choice(crate::tweak70::value_text(i).unwrap_or("")),
            };
            Row { label: crate::tweak70::ROWS[i].label.to_string(), kind }
        }).collect();
        rows.push(Row::link("Reset Page to Defaults"));
        rows
    }

    /// gfx53: Graphics page rows (labels from options::GFX_ROWS).
    fn gfx_rows(&self) -> Vec<Row> {
        let o = &self.options;
        let mut rows: Vec<Row> = crate::options::GFX_ROWS.iter().map(|&l| {
            let kind = match l {
                "Brightness" => RowKind::Slider(o.brightness),
                "Gamma" => RowKind::Slider(o.gamma),
                _ => RowKind::Choice(crate::options::gfx_value(o, l).unwrap_or("")),
            };
            let label = if crate::options::gfx_restart_pending(l, &o.gfx) { format!("{l} (restart)") } else { l.to_string() };
            Row { label, kind }
        }).collect();
        rows.push(Row::link("Restore Defaults"));
        rows
    }

    fn step_cursor(&mut self, d: i32) {
        let rows = self.rows();
        let n = rows.len();
        if n == 0 {
            return;
        }
        for _ in 0..n {
            self.cursor = (self.cursor as i32 + d).rem_euclid(n as i32) as usize;
            if rows[self.cursor].kind != RowKind::Info {
                break;
            }
        }
    }

    /// Left / right on an option row.
    fn adjust(&mut self, row: usize, d: i32) {
        let label64 = if self.screen == Screen::Graphics && crate::options::gfxmenu64_on() { // gfxmenu64: rows by label
            self.rows().get(row).map(|r| r.label.trim_end_matches(" (restart)").to_string()).unwrap_or_default()
        } else { String::new() };
        if label64 == "Look For" { self.gfx_look_sr2 = !self.gfx_look_sr2; return; } // fxmenu64
        let sr2_64 = self.gfx_sr2(); // fxmenu64
        if self.screen == Screen::Tweaks { // settings70: tweak70 row
            if let Some(i) = self.tw_row70(row) && crate::tweak70::adjust(i, d) { self.options.save(); }
            return;
        }
        let o = &mut self.options;
        let f = d as f32 * 0.1;
        let before = *o;
        match (self.screen, row) {
            (Screen::Controls, 0) => o.invert_look = !o.invert_look,
            (Screen::Controls, 1) => o.sensitivity = (o.sensitivity + f * 2.8).clamp(0.2, 3.0),
            (Screen::Controls, 2) => o.vibration = !o.vibration,
            (Screen::Display, 0) => o.brightness = (o.brightness + f).clamp(0.0, 1.0),
            (Screen::Display, 1) => o.gamma = (o.gamma + f).clamp(0.0, 1.0),
            (Screen::Display, 2) => o.subtitles = !o.subtitles,
            (Screen::Display, 3) => o.minimap_rotate = !o.minimap_rotate,
            (Screen::Display, 4) => o.resolution = resolution_step(o.resolution, d), // gfx53
            (Screen::Display, 5) => o.show_hud = !o.show_hud,
            (Screen::Audio, 0) => o.sfx = (o.sfx + f).clamp(0.0, 1.0),
            (Screen::Audio, 1) => o.music = (o.music + f).clamp(0.0, 1.0),
            (Screen::Audio, 2) => o.voice = (o.voice + f).clamp(0.0, 1.0),
            (Screen::Audio, 3) => o.ambience = (o.ambience + f).clamp(0.0, 1.0),
            (Screen::Audio, 4) => o.radio_on_entry = !o.radio_on_entry,
            (Screen::Graphics, _) if crate::options::gfxmenu64_on() => crate::options::gfx64_adjust(o, &label64, d, sr2_64), // gfxmenu64 // fxmenu64: per-game look
            (Screen::Graphics, _) => crate::options::gfx_adjust(o, row, d), // gfx53
            _ => {}
        }
        if *o != before {
            o.save();
        }
    }

    fn restore_defaults(&mut self, page: Screen) {
        let d = Options::default();
        let o = &mut self.options;
        match page {
            Screen::Controls => {
                o.invert_look = d.invert_look;
                o.sensitivity = d.sensitivity;
                o.vibration = d.vibration;
            }
            Screen::Display => {
                o.brightness = d.brightness;
                o.gamma = d.gamma;
                o.subtitles = d.subtitles;
                o.minimap_rotate = d.minimap_rotate;
                o.resolution = d.resolution;
                o.show_hud = d.show_hud;
            }
            Screen::Audio => {
                o.sfx = d.sfx;
                o.music = d.music;
                o.voice = d.voice;
                o.ambience = d.ambience;
                o.radio_on_entry = d.radio_on_entry;
            }
            Screen::Tweaks => { // settings70: current ADVANCED page only
                if let Some(p) = crate::tweak70::pages().get(self.tw_page) { crate::tweak70::reset_page(p); }
            }
            Screen::Graphics => { // gfx53
                o.gfx = d.gfx;
                o.resolution = d.resolution;
                o.brightness = d.brightness;
                o.gamma = d.gamma;
            }
            _ => {}
        }
        o.save();
    }

    fn open_saves(&mut self, load: bool) -> Action {
        self.saves_from = self.screen;
        self.saves_load = load;
        self.go(Screen::Load);
        Action::OpenSaves
    }

    fn back_from_options(&mut self) {
        let from = self.options_from;
        match self.screen {
            Screen::Options => {
                self.go(from);
                if from == Screen::Main {
                    self.cursor = mods175_menu::main_row("OPTIONS"); // mods175: was 4
                }
            }
            _ if from == Screen::Pause => {
                self.go(Screen::Pause);
                self.pause_tab = TAB_OPTIONS;
            }
            _ => self.go(Screen::Options),
        }
    }

    fn dialog_key(&mut self, k: MenuKey) -> Action {
        let Some(d) = self.dialog.as_mut() else { return Action::None };
        let n = d.buttons.len();
        match k {
            MenuKey::Up | MenuKey::Left => d.cursor = (d.cursor + n - 1) % n,
            MenuKey::Down | MenuKey::Right => d.cursor = (d.cursor + 1) % n,
            MenuKey::Back => self.dialog = None,
            MenuKey::Accept => {
                let yes = d.buttons[d.cursor] == "YES";
                let kind = d.kind;
                self.dialog = None;
                if yes {
                    return self.dialog_yes(kind);
                }
            }
            _ => {}
        }
        Action::None
    }

    fn dialog_yes(&mut self, kind: DialogKind) -> Action {
        match kind {
            DialogKind::QuitDesktop => Action::Quit,
            DialogKind::Mp3Del => { crate::mp3player180::with(|p| p.delete_list()); Action::None } // play180
            DialogKind::Mp3Note => Action::None,
            DialogKind::QuitToMain => {
                self.in_game = false;
                self.go(Screen::Main);
                Action::ToMainMenu
            }
            DialogKind::Restore(page) => {
                self.restore_defaults(page);
                Action::None
            }
            DialogKind::Load(r) if self.sr2_mode => Action::LoadSr2(r), // gamesel56: in game = only the running game's saves are listed
            DialogKind::Overwrite(s) if self.sr2_mode => Action::SaveSr2(s),
            DialogKind::Load(r) => Action::LoadGame(r),
            DialogKind::Overwrite(s) => Action::SaveGame(s),
            DialogKind::Notice => Action::None,
        }
    }

    pub fn key(&mut self, k: MenuKey) -> Action {
        // front14: Enter / Esc / A / Start skip the current boot logo.
        if let Some(b) = self.boot.as_mut() {
            if matches!(k, MenuKey::Accept | MenuKey::Back | MenuKey::Start) && b.skip() {
                self.boot = None;
                self.screen_t = 0.0;
                if self.screen == Screen::Legal && retail_boot() { self.go(Screen::Main); } // s27
            }
            return Action::None;
        }
        if self.dialog.is_some() {
            return self.dialog_key(if k == MenuKey::Start { MenuKey::Accept } else { k });
        }
        if self.mp3_tab() && let Some(a) = self.mp3_key(k) { return a; } // play180
        match self.screen {
            Screen::InGame => Action::None,
            Screen::Legal => {
                if matches!(k, MenuKey::Accept | MenuKey::Start) { self.go(if retail_boot() { Screen::Main } else { Screen::Title }); } // s27
                Action::None
            }
            Screen::Title => match k {
                MenuKey::Start | MenuKey::Accept => { self.go(Screen::Main); Action::None }
                MenuKey::Back => {
                    self.dialog = Some(Dialog::confirm(DialogKind::QuitDesktop, QUIT_DEMO_TEXT));
                    Action::None
                }
                _ => {
                    self.go(Screen::Main);
                    Action::None
                }
            },
            Screen::Creator => self.creator_key(k),
            Screen::Credits => {
                if matches!(k, MenuKey::Back | MenuKey::Accept) {
                    self.go(Screen::Extras);
                }
                Action::None
            }
            // pause28: A / Enter on the map = SET / REMOVE WAYPOINT at the crosshair (retail PAUSE_MAP_WAYPOINT_SET)
            Screen::Pause if self.pause_tab == TAB_MAP && pause_menu::retail_on() && k == MenuKey::Accept => {
                self.map_accept(None);
                Action::None
            }
            // front27: on the map tab left/right change the filter (retail CHANGE FILTERS)
            Screen::Pause if self.pause_tab == TAB_MAP && pause_menu::retail_on() && matches!(k, MenuKey::Left | MenuKey::Right) => {
                let d = if k == MenuKey::Left { 8 } else { 1 };
                if crate::map55::on() { self.map_filter_step55(k == MenuKey::Right); } else { self.pause_filter = (self.pause_filter + d) % 9; } // map55: retail strip order
                Action::None
            }
            Screen::Pause if matches!(k, MenuKey::PageLeft | MenuKey::PageRight | MenuKey::Left | MenuKey::Right) => {
                let d = if matches!(k, MenuKey::PageLeft | MenuKey::Left) { -1 } else { 1 };
                let tabs = self.pause_tabs(); // gamesel56: SR2 mode cycles SAVE/LOAD <-> OPTIONS
                let i = tabs.iter().position(|&t| t == self.pause_tab).unwrap_or(0);
                self.set_tab(tabs[(i as i32 + d).rem_euclid(tabs.len() as i32) as usize]);
                Action::None
            }
            Screen::Pause if k == MenuKey::Start => self.back(),
            // gfxmenu64: Q/E, PgUp/PgDn, Tab, LB/RB/LT/RT switch the VISUALS page
            Screen::Graphics | Screen::Tweaks if (self.screen == Screen::Tweaks || crate::options::gfxmenu64_on()) && matches!(k, MenuKey::PageLeft | MenuKey::PageRight) => { // settings70: + ADVANCED
                let n = self.menu_pages70().len().max(1);
                let cur = self.menu_page70();
                let p = if k == MenuKey::PageLeft { cur + n - 1 } else { cur + 1 };
                self.gfx64_page(p);
                Action::None
            }
            Screen::Mods if matches!(k, MenuKey::PageLeft | MenuKey::PageRight | MenuKey::Left | MenuKey::Right) => { // mods175: game tab
                self.mods_tab_step(if matches!(k, MenuKey::PageLeft | MenuKey::Left) { -1 } else { 1 });
                Action::None
            }
            _ => match k {
                MenuKey::Alt | MenuKey::StickUp | MenuKey::StickDown => Action::None, // play180
                MenuKey::Up => {
                    self.step_cursor(-1);
                    Action::None
                }
                MenuKey::Down => {
                    self.step_cursor(1);
                    Action::None
                }
                MenuKey::Left | MenuKey::Right | MenuKey::PageLeft | MenuKey::PageRight => { // gfx53: pad d-pad left/right arrive as PageLeft/PageRight -> change the option value too
                    let d = if matches!(k, MenuKey::Left | MenuKey::PageLeft) { -1 } else { 1 };
                    if self.screen.is_options() {
                        self.adjust(self.cursor, d);
                    } else if self.screen == Screen::Main && !self.game_sel && self.rows().get(self.cursor).is_some_and(|r| r.label.starts_with("THEME: ")) {
                        self.theme_switch189(); // theme189
                    }
                    Action::None
                }
                MenuKey::Accept => self.accept(self.cursor),
                MenuKey::Back => self.back(),
                MenuKey::Start => Action::None,
                _ => Action::None,
            },
        }
    }

    fn set_tab(&mut self, t: usize) {
        self.mp3_close(); // play180: the editor saves
        self.pause_tab = t;
        self.pause_sub = None; // menu7
        self.cursor = 0;
        if self.rows().first().is_some_and(|r| r.kind == RowKind::Info) {
            self.cursor = usize::MAX;
        }
        self.hits.borrow_mut().clear();
    }

    fn back(&mut self) -> Action {
        match self.screen {
            Screen::Main if self.game_sel => {
                self.game_sel = false; // gamesel56: back to the main items, NEW GAME selected
                self.cursor = 0;
                Action::None
            }
            Screen::Main => {
                self.dialog = Some(Dialog::confirm(DialogKind::QuitDesktop, QUIT_DEMO_TEXT));
                Action::None
            }
            Screen::Pause => {
                // menu7: back out of an INFO / HELP child page first
                match self.pause_sub.take() {
                    Some((c, Some(p))) => {
                        self.pause_sub = Some((c, None));
                        self.cursor = p;
                        Action::None
                    }
                    Some((c, None)) => {
                        self.cursor = c;
                        Action::None
                    }
                    None => {
                        self.screen = Screen::InGame;
                        Action::Resume
                    }
                }
            }
            Screen::Load => {
                let from = self.saves_from;
                self.go(from);
                if from == Screen::Main {
                    self.cursor = 1;
                } else {
                    self.pause_tab = TAB_SAVELOAD;
                    self.cursor = if self.saves_load { 1 } else { 0 };
                }
                Action::None
            }
            Screen::Extras => {
                self.go(Screen::Main);
                self.cursor = mods175_menu::main_row("EXTRAS"); // mods175: was 6
                Action::None
            }
            Screen::Mods => { // mods175
                self.go(Screen::Main);
                self.cursor = mods175_menu::main_row("MODS");
                Action::None
            }
            s if s.is_options() => {
                self.back_from_options();
                Action::None
            }
            _ => Action::None,
        }
    }

    fn accept(&mut self, row: usize) -> Action {
        let rows = self.rows();
        let Some(r) = rows.get(row).cloned() else { return Action::None };
        if r.kind == RowKind::Info {
            return Action::None;
        }
        match self.screen {
            Screen::Main if self.game_sel => match row {
                // gamesel56: SAINTS ROW = the old new game; SAINTS ROW 2 = SR2 mode (needs the SR2 install)
                0 => { self.game_sel = false; Action::OpenCreator }
                _ if crate::saves::sr2_install().is_none() => {
                    let mut d = Dialog::notice(SR2_MISSING_TEXT);
                    d.title = "SAINTS ROW 2";
                    self.dialog = Some(d);
                    Action::None
                }
                _ => { self.game_sel = false; Action::StartSr2 }
            },
            Screen::Mods => { // mods175
                self.mods_accept(row);
                Action::None
            }
            Screen::Main if r.label == "MODS" => { // mods175
                self.mods_open();
                Action::None
            }
            Screen::Main if r.label == crate::menu_theme189::ROW_SR1 || r.label == crate::menu_theme189::ROW_SR2 => { // theme189
                self.theme_switch189();
                Action::None
            }
            Screen::Main if r.label == crate::menu_theme189::ROW_QUIT => { // theme189
                self.dialog = Some(Dialog::confirm(DialogKind::QuitDesktop, QUIT_DEMO_TEXT));
                Action::None
            }
            Screen::Main => match MAIN_ITEMS.iter().position(|l| *l == r.label).unwrap_or(row) { // mods175: retail index of the row
                0 if crate::saves::gamesel_on() => { self.game_sel = true; self.cursor = 0; Action::None } // gamesel56
                0 => Action::OpenCreator,
                1 => self.open_saves(true),
                4 => {
                    self.options_from = Screen::Main;
                    self.go(Screen::Options);
                    Action::None
                }
                6 => {
                    self.go(Screen::Extras);
                    Action::None
                }
                _ => {
                    self.dialog = Some(Dialog::notice(NOT_AVAILABLE));
                    Action::None
                }
            },
            Screen::Options => {
                self.go(options_screen70(&r.label)); // gfx53 // settings70: by label (+ Advanced)
                Action::None
            }
            Screen::Controls | Screen::Display | Screen::Audio | Screen::Graphics | Screen::Tweaks => { // gfx53 // settings70
                if r.label == "Restore Defaults" || r.label == "Reset to Defaults" || r.label == "Reset Page to Defaults" { // gfxmenu64: Reset to Defaults
                    // OPTIONS_MENU_DEFAULTS_TITLE / _DESC
                    let mut d = Dialog::confirm(DialogKind::Restore(self.screen), "Are you sure you would like to reset to the default options?");
                    d.title = "RESTORE DEFAULTS?";
                    self.dialog = Some(d);
                } else {
                    self.adjust(row, 1);
                }
                Action::None
            }
            Screen::Extras => {
                if row == 2 {
                    self.go(Screen::Credits);
                } else {
                    self.dialog = Some(Dialog::notice(NOT_AVAILABLE));
                }
                Action::None
            }
            Screen::Load => {
                if !self.saves_load {
                    if row == 0 {
                        // s10-menu_extras: the current SaveStore has slots 0..=2.
                        let used: Vec<u8> = self.saves.iter().filter_map(|e| if let SaveRef::Slot(s) = e.r { Some(s) } else { None }).collect();
                        // s10-menu_extras: all slots full -> ask before overwriting slot 2.
                        match (0..3u8).find(|s| !used.contains(s)) {
                            Some(slot) if self.sr2_mode => return Action::SaveSr2(slot), // gamesel56
                            Some(slot) => return Action::SaveGame(slot),
                            None => {
                                // s10-menu_extras: SaveStore exposes slots 0..=2;
                                // the previous fallback targeted nonexistent slot 9.
                                self.dialog = Some(Dialog::confirm(DialogKind::Overwrite(2), SAVE_SLOTS_FULL_TEXT));
                                return Action::None;
                            }
                        }
                    }
                    match self.saves.get(row - 1).map(|e| e.r) {
                        Some(SaveRef::Slot(s)) => {
                            self.dialog = Some(Dialog::confirm(DialogKind::Overwrite(s), "Are you sure you want to overwrite this save?\nAll previous save game progress will be overwritten."));
                        }
                        _ => self.dialog = Some(Dialog::notice("The quicksave is written with F5.")),
                    }
                    return Action::None;
                }
                let Some(e) = self.saves.get(row) else { return Action::None };
                if self.in_game {
                    self.dialog = Some(Dialog::confirm(DialogKind::Load(e.r), "You will lose all unsaved progress if you load a saved game."));
                    Action::None
                } else if e.game == crate::saves::Game::Sr2 && crate::saves::gamesel_on() {
                    // gamesel56: an SR2 save loads into SR2 mode
                    if crate::saves::sr2_install().is_none() {
                        self.dialog = Some(Dialog::notice(SR2_MISSING_TEXT));
                        return Action::None;
                    }
                    Action::LoadSr2(e.r)
                } else {
                    Action::LoadGame(e.r)
                }
            }
            Screen::Pause => match (self.pause_tab, row) {
                // menu7: INFO / HELP child pages
                (TAB_INFO, r) => {
                    self.pause_sub = Some((r, None));
                    self.cursor = usize::MAX;
                    Action::None
                }
                (TAB_HELP, r) => {
                    self.pause_sub = match self.pause_sub {
                        None => Some((r, None)),
                        Some((c, _)) => Some((c, Some(r))),
                    };
                    self.cursor = if matches!(self.pause_sub, Some((_, None))) { 0 } else { usize::MAX };
                    Action::None
                }
                (TAB_SAVELOAD, 0) => self.open_saves(false),
                (TAB_SAVELOAD, 1) => self.open_saves(true),
                (TAB_OPTIONS, _) if r.label == "Quit Game" => { // gfx53: Quit moves to row 4 when Graphics is listed
                    self.dialog = Some(Dialog::confirm(DialogKind::QuitToMain, QUIT_FULL_TEXT));
                    Action::None
                }
                (TAB_OPTIONS, _) => {
                    self.options_from = Screen::Pause;
                    self.go(options_screen70(&r.label)); // gfx53 // settings70: by label (+ Advanced)
                    Action::None
                }
                _ => Action::None,
            },
            _ => Action::None,
        }
    }

    fn creator_key(&mut self, k: MenuKey) -> Action {
        let Some(c) = self.creator.as_mut() else {
            self.go(Screen::Main);
            return Action::None;
        };
        let a = match k {
            MenuKey::Up => CreatorAction::Up,
            MenuKey::Down => CreatorAction::Down,
            MenuKey::Left => CreatorAction::Left,
            MenuKey::Right => CreatorAction::Right,
            MenuKey::Accept => CreatorAction::Accept,
            MenuKey::Back => CreatorAction::Back,
            MenuKey::PageLeft => CreatorAction::PageLeft,
            MenuKey::PageRight => CreatorAction::PageRight,
            MenuKey::Start => CreatorAction::Accept,
            MenuKey::Alt | MenuKey::StickUp | MenuKey::StickDown => return Action::None, // play180
        };
        // One key press = 1/8 s of slider travel.
        let done = c.update(CreatorInput { actions: &[a], dt: 0.125, mouse_dx: 0.0, mouse_dy: 0.0 });
        if let Some(look) = done {
            self.enter_game();
            return Action::StartGame(Some(look));
        }
        // front15 (s14-creator_retail): B on PRESETS opens the retail quit confirmation
        // (PLAYER_CREATION_QUIT_TO_MAIN_MENU_FULL); only a confirmed YES returns to Main.
        if c.finished() == crate::creator::CreatorExit::Quit {
            self.go(Screen::Main);
        }
        Action::None
    }

    /// Mouse moved (window pixels): hovering a row selects it.
    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.mouse = [x, y];
        if self.map_mouse_move(x, y) { return; } // pause28: map drag pan
        if crate::sr2_map64::drag_move98(x, y) { return; } // map98c: SR2 pause MAP tab drag pan
        let hit = self.hit(x, y);
        match hit {
            Some(Hit::Row(i)) => {
                if self.rows().get(i).is_some_and(|r| r.kind != RowKind::Info) {
                    if self.cursor != i && self.dialog.is_none() { crate::sfx::menu_key(MenuKey::Down); } // settings71: hover = scroll sound
                    self.cursor = i;
                }
            }
            Some(Hit::Button(i)) => {
                if let Some(d) = self.dialog.as_mut() {
                    if d.cursor != i { crate::sfx::menu_key(MenuKey::Down); } // settings71
                    d.cursor = i;
                }
            }
            Some(Hit::Mp3(i)) => self.mp3_hover(i), // play180
            _ => {}
        }
    }

    /// Left click: accept what is under the mouse (or anywhere on title/legal).
    pub fn click(&mut self) -> Action {
        let [x, y] = self.mouse;
        if matches!(self.screen, Screen::Legal | Screen::Title | Screen::Credits) && self.dialog.is_none() {
            return self.key(MenuKey::Accept);
        }
        if self.screen == Screen::Creator {
            return Action::None;
        }
        if self.sr2_map_tab98() && self.hit(x, y).is_none() { crate::sr2_map64::drag98(Some([x, y])); return Action::None; } // map98c: SR2 pause MAP tab drag pan
        if self.map_open() && self.hit(x, y).is_none()
            && self.map_view.get().is_some_and(|view| view.contains([x, y], 0.0))
        {
            self.map_drag = Some(([x, y], false));
            return Action::None;
        }
        let hit71 = self.hit(x, y); // settings71: mouse clicks get the same menu sounds as keys
        match hit71 {
            Some(Hit::Button(_)) | Some(Hit::Row(_)) | Some(Hit::Mp3(_)) => crate::sfx::menu_key(MenuKey::Accept),
            Some(Hit::Tab(_)) | Some(Hit::Page(_)) | Some(Hit::Filter(_)) | Some(Hit::Step(..)) => crate::sfx::menu_key(MenuKey::Right),
            _ => {}
        }
        match hit71 {
            Some(Hit::Button(i)) => {
                if let Some(d) = self.dialog.as_mut() {
                    d.cursor = i;
                }
                self.key(MenuKey::Accept)
            }
            Some(Hit::Mp3(i)) if self.dialog.is_none() => { self.mp3_click(i); Action::None } // play180
            Some(Hit::Tab(i)) if self.dialog.is_none() => {
                self.set_tab(i);
                Action::None
            }
            Some(Hit::Page(i)) if self.dialog.is_none() && self.screen == Screen::Mods => { // mods175
                self.mods_tab(i);
                Action::None
            }
            Some(Hit::Page(i)) if self.dialog.is_none() => {
                self.gfx64_page(i); // gfxmenu64
                Action::None
            }
            Some(Hit::Filter(i)) if self.dialog.is_none() => {
                self.pause_filter = i; // front27
                Action::None
            }
            Some(Hit::Step(row, d)) if self.dialog.is_none() => {
                self.cursor = row;
                self.adjust(row, d);
                Action::None
            }
            Some(Hit::Row(i)) if self.dialog.is_none() => {
                self.cursor = i;
                self.accept(i)
            }
            _ => Action::None,
        }
    }

    /// Right click = back.
    pub fn right_click(&mut self) -> Action {
        if self.screen == Screen::Creator {
            // s10-menu_input: PC B/right-click is creator Back; the old path
            // swallowed it, making the creator's QUIT page unreachable by B.
            return self.creator_key(MenuKey::Back);
        }
        if self.open() { crate::sfx::menu_key(MenuKey::Back); } // settings71
        self.key(MenuKey::Back)
    }

    /// Wheel: one step per notch.
    pub fn wheel(&mut self, steps: f32) {
        if self.screen == Screen::Creator || self.dialog.is_some() {
            return;
        }
        if self.screen == Screen::Pause && self.pause_tab == TAB_MAP {
            if self.sr2_mode && crate::sr2_map64::wheel98(steps) { return; } // map98: SR2 pause map zoom
            if crate::map55::on() { self.map_wheel55(steps); return; } // map55: retail scale
            self.pause_zoom = (self.pause_zoom * 1.2f32.powf(-steps)).clamp(pause_menu::ZOOM_MIN, pause_menu::ZOOM_MAX); // pause28: limits // front27: wheel zooms the map
            return;
        }
        if steps != 0.0 && self.open() { crate::sfx::menu_key(MenuKey::Down); } // settings71
        if self.mp3_tab() { if steps != 0.0 && !self.mp3_typing() { self.mp3_key(if steps > 0.0 { MenuKey::Up } else { MenuKey::Down }); } return; } // play180
        if steps > 0.0 {
            self.step_cursor(-1);
        } else if steps < 0.0 {
            self.step_cursor(1);
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // Last drawn on top: search backwards; dialog buttons win.
        let hits = self.hits.borrow();
        let inside = |r: &[f32; 4]| x >= r[0] && y >= r[1] && x <= r[0] + r[2] && y <= r[1] + r[3];
        if self.dialog.is_some() {
            return hits.iter().rev().find(|(r, h)| matches!(h, Hit::Button(_)) && inside(r)).map(|(_, h)| *h);
        }
        hits.iter().rev().find(|(r, _)| inside(r)).map(|(_, h)| *h)
    }
}

const QUIT_DEMO_TEXT: &str = "Are you sure you want to quit Saints Row?";
const QUIT_FULL_TEXT: &str = "Do you really want to quit?\n(Any unsaved progress will be lost.)";
const SAVE_SLOTS_FULL_TEXT: &str = "There are no more saved game slots available on this storage device.";
const NOT_AVAILABLE: &str = "No Options Available";
// s10-menu_extras: current frontend fit only; no retail scroll constant was
// recovered from generated code or the available tables.
const CREDITS_SCROLL_PX_PER_SEC: f32 = 60.0;

fn load_font(assets: &crate::assets::Assets, renderer: &mut sr_render::Renderer, name: &str) -> Option<MenuFont> {
    let data = assets.read(name).map_err(|e| log::warn!("frontend: font {name}: {e}")).ok()?;
    let font = sr_font::Font::parse(&data).map_err(|e| log::warn!("frontend: font {name}: {e}")).ok()?;
    let peg_name = font.peg_entry_name();
    let tex = assets.texture(&font.bitmap_name, &[peg_name.clone()])?;
    renderer.upload_overlay_texture(&tex);
    // Cap metrics from the decoded atlas ('E' / 'H' rows with alpha).
    let (mut cap_top, mut cap_h) = (font.height() as f32 * 0.2, font.height() as f32 * 0.7);
    if let Some(pegdata) = assets.peg(&peg_name)
        && let Ok(entries) = sr_formats::peg::entries(&pegdata)
        && let Some(e) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(&font.bitmap_name)).or(entries.first())
        && let Ok(rgba) = sr_render::texture::from_peg(&pegdata, e, false)
        && matches!(rgba.format, sr_render::texture::TexFormat::Rgba8)
    {
        let w = rgba.width as i32;
        let px = &rgba.levels[0];
        let mut rows: Vec<i32> = Vec::new();
        for code in [b'E' as u32, b'H' as u32] {
            let Some(g) = font.glyph(code) else { continue };
            for y in 0..font.height() as i32 {
                let lit = (0..g.width).any(|x| {
                    let (ax, ay) = (g.u + x, g.v + y);
                    let i = ((ay * w + ax) * 4 + 3) as usize;
                    ax < w && px.get(i).is_some_and(|a| *a > 128)
                });
                if lit {
                    rows.push(y);
                }
            }
        }
        if let (Some(a), Some(b)) = (rows.iter().min(), rows.iter().max()) {
            cap_top = *a as f32;
            cap_h = (*b - *a + 1) as f32;
        }
    }
    log::info!("frontend: font {name} cell {} cap top {cap_top} cap {cap_h}", font.height());
    Some(MenuFont { atlas: FontAtlas::new(font, tex.width, tex.height), cap_top, cap_h })
}

/// credits_full.xtbl: sections, headings, `Role - Name` entries.
fn load_credits(assets: &crate::assets::Assets) -> Vec<CreditLine> {
    let Ok(data) = assets.read("credits_full.xtbl") else {
        log::warn!("frontend: credits_full.xtbl not found");
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&data);
    let tag = |s: &str, t: &str| -> Option<String> {
        let a = s.find(&format!("<{t}>"))? + t.len() + 2;
        let b = s[a..].find(&format!("</{t}>"))? + a;
        Some(s[a..b].trim().replace("&amp;", "&"))
    };
    let mut out = Vec::new();
    for sec in text.split("<Section>").skip(1) {
        let head_end = sec.find("<Headings>").unwrap_or(sec.len());
        if let Some(n) = tag(&sec[..head_end], "Name") {
            out.push(CreditLine { text: n, style: 0 });
        }
        for h in sec.split("<Heading>").skip(1) {
            if let Some(t) = tag(h, "HeadingTitle1").filter(|t| !t.is_empty()) {
                out.push(CreditLine { text: t, style: 1 });
            }
            if let Some(t) = tag(h, "HeadingTitle2").filter(|t| !t.is_empty()) {
                out.push(CreditLine { text: t, style: 2 });
            }
            for el in h.split("<Element>").skip(1) {
                let name = tag(el, "Name").unwrap_or_default();
                let line = match tag(el, "Desc").filter(|d| !d.is_empty()) {
                    Some(d) => format!("{d} - {name}"),
                    None => name,
                };
                if !line.is_empty() {
                    out.push(CreditLine { text: line, style: 3 });
                }
            }
            out.push(CreditLine { text: String::new(), style: 4 });
        }
        out.push(CreditLine { text: String::new(), style: 4 });
    }
    log::info!("frontend: credits {} lines", out.len());
    out
}

/// Draws in 1920x1080 reference coordinates, scaled by the output height and
/// centred horizontally.
struct Painter<'a> {
    q: Vec<UiQuad>,
    hits: Vec<([f32; 4], Hit)>,
    s: f32,
    ox: f32,
    w: f32,
    h: f32,
    font: Option<&'a MenuFont>,
    /// theme189: SR2 theme: glow pictures (middle, side) in place of the gold bar, yellow instead of black on it.
    glow: Option<&'a [(String, [f32; 4]); 2]>,
}

impl<'a> Painter<'a> {
    fn new(width: u32, height: u32, font: Option<&'a MenuFont>) -> Self {
        let (w, h) = (width as f32, height as f32);
        let s = (h / 1080.0).min(w / 1920.0 * 1.0e9).max(1.0e-3);
        Self { q: Vec::new(), hits: Vec::new(), s, ox: (w - 1920.0 * s) * 0.5, w, h, font, glow: None }
    }
    fn x(&self, x: f32) -> f32 {
        self.ox + x * self.s
    }
    fn y(&self, y: f32) -> f32 {
        y * self.s
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let q = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        self.q.push(q);
    }
    fn full(&mut self, c: [f32; 4]) {
        self.q.push(UiQuad::solid(0.0, 0.0, self.w, self.h, c));
    }
    fn hit(&mut self, x: f32, y: f32, w: f32, h: f32, hit: Hit) {
        self.hits.push(([self.x(x), self.y(y), w * self.s, h * self.s], hit));
    }
    /// Textured quad; `uv` = [u0, v0, u1, v1]; flips mirror the image.
    fn tex(&mut self, tex: &str, x: f32, y: f32, w: f32, h: f32, uv: [f32; 4], flip_x: bool, flip_y: bool, c: [f32; 4]) {
        let mut q = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        let [mut u0, mut v0, mut u1, mut v1] = uv;
        if flip_x {
            std::mem::swap(&mut u0, &mut u1);
        }
        if flip_y {
            std::mem::swap(&mut v0, &mut v1);
        }
        q.texture = Some(tex.to_owned());
        q.uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        self.q.push(q);
    }
    /// Full-screen image cropped to the window aspect ("cover").
    fn cover(&mut self, tex: &str, tw: f32, th: f32, used_h: f32) {
        let (sw, sh) = (self.w, self.h);
        let ta = tw / used_h;
        let sa = sw / sh.max(1.0);
        let (mut u0, mut u1, mut v0, mut v1) = (0.0, 1.0, 0.0, used_h / th);
        if sa > ta {
            let k = ta / sa;
            let vm = (v0 + v1) * 0.5;
            let half = (v1 - v0) * k * 0.5;
            v0 = vm - half;
            v1 = vm + half;
        } else {
            let k = sa / ta;
            u0 = 0.5 - k * 0.5;
            u1 = 0.5 + k * 0.5;
        }
        let mut q = UiQuad::solid(0.0, 0.0, sw, sh, WHITE);
        q.texture = Some(tex.to_owned());
        q.uv = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
        self.q.push(q);
    }
    fn scale(&self, cap: f32) -> f32 {
        match self.font {
            Some(f) => cap * self.s / f.cap_h.max(1.0),
            None => 0.0,
        }
    }
    /// Text width in reference pixels.
    fn text_w(&self, t: &str, cap: f32) -> f32 {
        match self.font {
            Some(f) => f.atlas.font.measure(t) * self.scale(cap) / self.s,
            None => 0.0,
        }
    }
    /// Text with its capitals centred on `cy`; align -1 left, 0 centre, 1 right.
    fn text(&mut self, t: &str, x: f32, cy: f32, cap: f32, c: [f32; 4], align: i32) {
        let Some(f) = self.font else { return };
        let c = match self.glow { // theme189: the SR2 menu's colours
            Some(_) if c[..3] == [0.0; 3] => { let y = crate::menu_theme189::YELLOW; [y[0], y[1], y[2], c[3]] }
            Some(_) if c == ITEM_GREY => [0.6314, 0.6314, 0.634, 1.0],
            _ => c,
        };
        let k = self.scale(cap);
        let wpx = f.atlas.font.measure(t) * k;
        let x0 = self.x(x) - wpx * (align + 1) as f32 * 0.5;
        let y0 = self.y(cy) - (f.cap_top + f.cap_h * 0.5) * k;
        let px = k * f.atlas.font.height() as f32;
        sr_ui::text(&mut self.q, &f.atlas, t, x0, y0, px, c, Align::Left);
    }
    /// The retail selection bar: horizontal gold gradient.
    fn gold_bar(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if let Some([mid, side]) = self.glow { // theme189: main_menu.vint_doc item_glow
            let c = [0.898, 0.749, 0.051, 0.35];
            let e = (h * 1.1).min(w * 0.3);
            let (y, h) = (y - h * 0.25, h * 1.5);
            self.tex(&side.0, x, y, e, h, side.1, false, false, c);
            self.tex(&mid.0, x + e, y, w - 2.0 * e, h, mid.1, false, false, c);
            self.tex(&side.0, x + w - e, y, e, h, side.1, true, false, c);
            return;
        }
        const N: usize = 24;
        for i in 0..N {
            let t = (i as f32 + 0.5) / N as f32;
            let (a, b, k) = if t < 0.5 { (GOLD_L, GOLD_M, t * 2.0) } else { (GOLD_M, GOLD_R, t * 2.0 - 1.0) };
            let c = [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k, 1.0];
            // Overlap by a hair to avoid seams.
            self.rect(x + w * i as f32 / N as f32, y, w / N as f32 + 0.6, h, c);
        }
    }
}

impl Frontend {
    /// Overlay quads for the current screen (empty in game).
    pub fn quads(&self, font: Option<&FontAtlas>, width: u32, height: u32) -> Vec<UiQuad> {
        let mut th = self.theme189.borrow_mut(); // theme189
        let th = &mut *th;
        let sr2 = self.themed189() && th.menu.is_some();
        let font189 = th.font.clone().filter(|_| sr2);
        let mut p = Painter::new(width, height, font189.as_deref().or(self.font.as_ref()));
        let mut rows189 = Vec::new();
        if sr2 && let Some(m) = th.menu.as_mut() {
            let main = self.screen == Screen::Main;
            let rows = main.then(|| (self.rows().into_iter().map(|r| r.label).collect(), self.cursor));
            rows189 = m.draw(rows, &mut p.q, p.w, p.h);
            p.glow = th.glow.as_ref();
        }
        match self.screen {
            Screen::Main if sr2 => { // theme189: the rows are in the retail document
                for (i, r) in rows189.into_iter().enumerate() { p.hits.push((r, Hit::Row(i))); }
                if let Some((m, _)) = &self.toast { p.text(m, 960.0, 960.0, 19.0, LIGHT, 0); }
            }
            Screen::InGame => {}
            Screen::Legal => {
                if self.have_legal {
                    p.cover(LEGAL_TEXTURE, 1280.0, 720.0, 720.0);
                } else {
                    p.full(BLACK);
                    p.text("SAINTS ROW", 960.0, 540.0, 60.0, WHITE, 0);
                }
            }
            Screen::Title => {
                if self.have_title_bg {
                    p.cover(TITLE_TEXTURE, 1280.0, 768.0, 768.0);
                }
                self.logo(&mut p);
                let a = 0.35 + 0.65 * (0.5 + 0.5 * (self.t * 3.5).cos());
                p.text("PRESS ENTER", 960.0, 840.0, 26.0, [1.0, 1.0, 1.0, a], 0);
            }
            Screen::Main => {
                self.logo(&mut p);
                let rows = self.rows();
                let last = MAIN_FIRST_ROW + (rows.len().max(1) - 1) as f32 * ROW_PITCH + 57.5; // gamesel56: 7 rows = the old 6 * pitch
                self.ornaments(&mut p, MAIN_FIRST_ROW - 53.5, last);
                self.centred_list(&mut p, &rows, MAIN_FIRST_ROW, true);
                self.ornaments_over(&mut p, MAIN_FIRST_ROW - 53.5, last); // missions10
                if let Some((m, _)) = &self.toast {
                    p.text(m, 960.0, 900.0, 19.0, LIGHT, 0);
                }
            }
            Screen::Graphics if crate::options::gfxmenu64_on() && p.font.is_some() => self.draw_gfx64(&mut p), // gfxmenu64: VISUALS menu
            Screen::Tweaks if p.font.is_some() => self.draw_gfx64(&mut p), // settings70: ADVANCED pages (same paged panel)
            Screen::Options | Screen::Controls | Screen::Display | Screen::Audio | Screen::Graphics | Screen::Tweaks => { // gfx53 // settings70
                let over_game = self.options_from == Screen::Pause;
                let title = match self.screen {
                    Screen::Options => "OPTIONS",
                    Screen::Controls => "CONTROLS",
                    Screen::Display => "DISPLAY",
                    Screen::Graphics => "GRAPHICS", // gfx53
                    Screen::Tweaks => "ADVANCED", // settings70
                    _ => "AUDIO",
                };
                self.titled_list(&mut p, title, over_game);
            }
            Screen::Extras => self.titled_list(&mut p, "EXTRAS", false),
            Screen::Mods => self.draw_mods(&mut p), // mods175
            Screen::Load => {
                let title = if self.saves_load { "LOAD GAME" } else { "SAVE GAME" };
                self.titled_list(&mut p, title, self.saves_from == Screen::Pause);
            }
            Screen::Credits => self.draw_credits(&mut p),
            Screen::Pause if pause_menu::retail_on() => self.draw_pause_retail(&mut p), // front27
            Screen::Pause => self.draw_pause(&mut p),
            Screen::Creator => {
                let f = self.font.as_ref().map(|f| &f.atlas).or(font);
                self.creator_quads(&mut p.q, f, p.w, p.h);
            }
        }
        if let Some(d) = &self.dialog {
            if pause_menu::retail_on() { self.draw_dialog_retail(&mut p, d); } else { self.draw_dialog(&mut p, d); } // front27
        }
        *self.hits.borrow_mut() = std::mem::take(&mut p.hits);
        let mut q = p.q;
        q.retain(UiQuad::is_valid);
        q
    }

    /// theme189: this screen shows the SR2 theme.
    fn themed189(&self) -> bool { crate::menu_theme189::on() && self.wants_menu_movie() && !self.booting() }

    /// theme189: THEME row.
    fn theme_switch189(&mut self) {
        if !crate::menu_theme189::have_sr2() {
            let mut d = Dialog::notice(SR2_MISSING_TEXT);
            d.title = "SAINTS ROW 2";
            self.dialog = Some(d);
            return;
        }
        crate::menu_theme189::toggle();
        *self.theme189.borrow_mut() = Theme189::default(); // the SR2 menu comes in with its animation every time
        self.options.save();
    }

    fn theme_tick189(&mut self, dt: f32) {
        if !self.themed189() { return; }
        let sub = self.screen != Screen::Main;
        let th = self.theme189.get_mut();
        if th.menu.is_none() && !th.failed {
            th.menu = crate::menu_theme189::Menu::open();
            th.failed = th.menu.is_none();
            if let Some(m) = th.menu.as_mut() {
                th.font = m.font().map(|(atlas, cap_top, cap_h)| std::rc::Rc::new(MenuFont { atlas, cap_top, cap_h }));
                th.glow = m.picture(crate::menu_theme189::GLOW_MID).zip(m.picture(crate::menu_theme189::GLOW_SIDE)).map(|(a, b)| [a, b]);
            }
        }
        if let Some(m) = th.menu.as_mut() { m.tick(dt.min(0.1), sub); }
    }

    /// theme189: new pictures of the SR2 menu to the GPU (after `quads`, every frame: it also picks the SR2 blending).
    pub fn theme_upload189(&mut self, renderer: &mut sr_render::Renderer) {
        if self.themed189() && let Some(m) = self.theme189.get_mut().menu.as_mut() { m.upload(renderer); }
    }

    /// theme189: screenshots: the menu after its opening animation.
    pub fn theme_settle189(&mut self, renderer: &mut sr_render::Renderer) {
        let (w, h) = renderer.size();
        for _ in 0..60 { self.theme_tick189(0.05); if self.themed189() { self.quads(None, w, h); } }
    }

    fn logo(&self, p: &mut Painter) {
        if p.glow.is_some() { return; } // theme189: in the SR2 document
        if self.have_logo {
            // Capture: white letters x 692..1238, y 230..372 (logo rect fitted to them).
            p.tex(LOGO_TEXTURE, 395.0, 198.0, 1130.0, 219.0, atlas(5.0, 2.0, 631.0, 122.0), false, false, WHITE);
        } else {
            p.text("SAINTS ROW", 960.0, 280.0, 90.0, WHITE, 0);
        }
    }

    /// Grey filigree behind the menu panel: the hud_sheet_15 C-curl swirl on
    /// the left, mirrored on the right. missions10: pieces and placement found
    /// by template matching against real_main_menu_1080.png (scale 1.5 of the
    /// 640-wide atlas dump, same as the fleur dividers below).
    fn ornaments(&self, p: &mut Painter, top: f32, bottom: f32) {
        if !self.have_logo || p.glow.is_some() { // theme189
            return;
        }
        let _ = bottom;
        let c = [1.0, 1.0, 1.0, 1.0];
        let uv = atlas(0.0, 190.0, 175.0, 128.0);
        let y = top - 43.0;
        p.tex(LOGO_TEXTURE, 575.0, y, 262.0, 192.0, uv, false, false, c);
        p.tex(LOGO_TEXTURE, 1920.0 - 575.0 - 262.0, y, 262.0, 192.0, uv, true, false, c);
    }

    /// missions10: the fleur-de-lis dividers over the panel's top and bottom
    /// edges (hud_sheet_16 piece 3,24 256x34; bottom one flipped vertically).
    /// Matched to the capture: x 768..1150, y top-33 and bottom-16.
    fn ornaments_over(&self, p: &mut Painter, top: f32, bottom: f32) {
        if !self.have_orn || p.glow.is_some() { // theme189
            return;
        }
        let c = [1.0, 1.0, 1.0, 1.0];
        let uv = [3.0 / 512.0, 24.0 / 512.0, 259.0 / 512.0, 58.0 / 512.0];
        p.tex(ORN_TEXTURE, 768.0, top - 33.0, 382.0, 50.0, uv, false, false, c);
        p.tex(ORN_TEXTURE, 768.0, bottom - 16.0, 382.0, 50.0, uv, false, true, c);
    }

    /// Main-menu style list: centred labels, gold bar on the selection.
    fn centred_list(&self, p: &mut Painter, rows: &[Row], first: f32, panel: bool) {
        if panel {
            let top = first - 53.5;
            let bottom = first + (rows.len().max(1) - 1) as f32 * ROW_PITCH + 57.5;
            p.rect(PANEL_X, top, PANEL_W, bottom - top, PANEL);
        }
        for (i, r) in rows.iter().enumerate() {
            let c = first + i as f32 * ROW_PITCH;
            let bar_x = PANEL_X + 12.0;
            let bar_w = PANEL_W - 25.0;
            if r.kind != RowKind::Info {
                p.hit(bar_x, c - ROW_PITCH * 0.5, bar_w, ROW_PITCH, Hit::Row(i));
            }
            if i == self.cursor && r.kind != RowKind::Info {
                p.gold_bar(bar_x, c - 17.5, bar_w, 42.0);
                p.text(&r.label, 960.0, c + 0.5, CAP_SELECTED, BLACK, 0);
            } else {
                p.text(&r.label, 960.0, c + 1.5, CAP_ITEM, if r.kind == RowKind::Info { DIM_GREY } else { ITEM_GREY }, 0);
            }
        }
    }

    /// Title + rows (labels left, values right) in a wider panel.
    fn titled_list(&self, p: &mut Painter, title: &str, over_game: bool) {
        let rows = self.rows();
        let wide = !matches!(self.screen, Screen::Options | Screen::Extras);
        let (px, pw) = if wide { (560.0, 800.0) } else { (PANEL_X, PANEL_W) };
        if over_game {
            p.full(black(0.73));
        } else {
            self.logo(p);
        }
        let title_c = if over_game { 300.0 } else { 470.0 };
        let first = title_c + 62.0;
        // gfx53: the Graphics page scrolls (window of rows around the cursor, panel ends above the help line).
        let (start, vis) = if self.screen == Screen::Graphics {
            let vis = (((960.0 - first) / ROW_PITCH).floor() as usize).clamp(4, rows.len().max(1));
            let cur = self.cursor.min(rows.len().saturating_sub(1));
            (cur.saturating_sub(vis / 2).min(rows.len().saturating_sub(vis)), vis)
        } else {
            (0, rows.len())
        };
        let n = vis.max(1);
        let top = title_c - 40.0;
        let bottom = first + (n - 1) as f32 * ROW_PITCH + 57.5;
        if !over_game && !wide {
            self.ornaments(p, top, bottom);
        }
        p.rect(px, top, pw, bottom - top, PANEL);
        if !over_game && !wide {
            self.ornaments_over(p, top, bottom); // missions10
        }
        p.text(title, px + pw * 0.5, title_c, 26.0, WHITE, 0);
        p.rect(px + 20.0, title_c + 26.0, pw - 40.0, 2.0, [GOLD[0], GOLD[1], GOLD[2], 0.8]);
        if rows.is_empty() {
            let msg = if self.screen == Screen::Load { "There are no saved games on this device." } else { NOT_AVAILABLE };
            p.text(msg, px + pw * 0.5, first + 1.5, CAP_ITEM, LIGHT, 0);
        }
        for (i, r) in rows.iter().enumerate().skip(start).take(vis) { // gfx53: start/vis
            let c = first + (i - start) as f32 * ROW_PITCH;
            let (bx, bw) = (px + 12.0, pw - 25.0);
            let sel = i == self.cursor && r.kind != RowKind::Info;
            p.hit(bx, c - ROW_PITCH * 0.5, bw, ROW_PITCH, Hit::Row(i));
            if sel {
                p.gold_bar(bx, c - 17.5, bw, 42.0);
            }
            let (cap, col) = if sel { (CAP_SELECTED, BLACK) } else { (CAP_ITEM, ITEM_GREY) };
            let ty = c + if sel { 0.5 } else { 1.5 };
            if !wide {
                p.text(&r.label, px + pw * 0.5, ty, cap, col, 0);
                continue;
            }
            let link_row = r.kind == RowKind::Link && self.screen != Screen::Load;
            if link_row {
                p.text(&r.label, px + pw * 0.5, ty, cap, col, 0);
                continue;
            }
            p.text(&r.label, px + 40.0, ty, cap, col, -1);
            let right = px + pw - 40.0;
            match r.kind {
                RowKind::Slider(v) => {
                    let (tx, tw) = (right - 240.0, 240.0);
                    let track = if sel { [0.0, 0.0, 0.0, 0.35] } else { [0.18, 0.18, 0.18, 1.0] };
                    let fill = if sel && p.glow.is_some() { crate::menu_theme189::YELLOW } else if sel { BLACK } else { ITEM_GREY }; // theme189
                    p.rect(tx, c - 4.0, tw, 10.0, track);
                    p.rect(tx, c - 4.0, tw * v.clamp(0.0, 1.0), 10.0, fill);
                    p.hit(tx - 20.0, c - 20.0, tw * 0.5 + 20.0, 40.0, Hit::Step(i, -1));
                    p.hit(tx + tw * 0.5, c - 20.0, tw * 0.5 + 20.0, 40.0, Hit::Step(i, 1));
                }
                RowKind::Choice(_) | RowKind::Toggle(_) => {
                    let v: &str = match r.kind {
                        RowKind::Toggle(b) => if b { "On" } else { "Off" },
                        RowKind::Choice(v) => v,
                        _ => "",
                    };
                    let vw = p.text_w(v, cap);
                    let vx = right - 30.0 - vw * 0.5;
                    p.text(v, vx, ty, cap, col, 0);
                    if sel {
                        p.text("<", vx - vw * 0.5 - 30.0, ty, cap, col, 0);
                        p.text(">", right - 4.0, ty, cap, col, 0);
                    }
                    p.hit(vx - vw * 0.5 - 50.0, c - 20.0, vw * 0.5 + 50.0, 40.0, Hit::Step(i, -1));
                    p.hit(vx, c - 20.0, vw * 0.5 + 50.0, 40.0, Hit::Step(i, 1));
                }
                RowKind::Link => {
                    // Save rows: date + time on the right.
                    let e = if self.saves_load { self.saves.get(i) } else { i.checked_sub(1).and_then(|k| self.saves.get(k)) };
                    if let Some(e) = e {
                        p.text(&format!("{}   {}", e.date, e.time), right, ty, cap * 0.85, col, 1);
                    }
                }
                _ => {}
            }
        }
        if self.screen == Screen::Graphics { // gfx53: scroll marks + help line for the selected row
            if start > 0 { p.text("...", px + pw * 0.5, first - 30.0, CAP_ITEM, GOLD, 0); }
            if start + vis < rows.len() { p.text("...", px + pw * 0.5, bottom - 14.0, CAP_ITEM, GOLD, 0); }
            if let Some(r) = rows.get(self.cursor) {
                let base = r.label.trim_end_matches(" (restart)");
                let help = if self.sr2_mode && let Some(h) = crate::sr2_density101::help(base) { h } else { crate::options::gfx_help91(base, &self.options.gfx) }; // grade91 // dens101: SR2 help
                let restart = r.label.ends_with(" (restart)");
                p.rect(px, bottom + 6.0, pw, if restart { 66.0 } else { 40.0 }, PANEL); // readable over the backdrop
                p.text(help, px + pw * 0.5, bottom + 26.0, 17.0, LIGHT, 0);
                if restart {
                    p.text("Restart the game to apply this setting.", px + pw * 0.5, bottom + 52.0, 17.0, GOLD, 0);
                }
            }
        }
        if let Some((m, _)) = &self.toast {
            p.text(m, px + pw * 0.5, bottom + 40.0, 19.0, LIGHT, 0);
        }
        hint_glyphs(p, &[(Act::Accept, "Select"), (Act::Back, "Back")]); // pad27
    }

    fn draw_pause(&self, p: &mut Painter) {
        p.full(black(0.73));
        let (px, py, pw, ph) = (260.0, 140.0, 1400.0, 800.0);
        p.text("PAUSED", 960.0, 100.0, 34.0, WHITE, 0);
        p.rect(px, py, pw, ph, PANEL);
        let n = PAUSE_TABS.len();
        let tw = pw / n as f32;
        for (i, t) in PAUSE_TABS.iter().enumerate() {
            let x = px + i as f32 * tw;
            p.hit(x, py, tw, 70.0, Hit::Tab(i));
            if i == self.pause_tab {
                p.gold_bar(x + 6.0, py + 14.0, tw - 12.0, 42.0);
                p.text(t, x + tw * 0.5, py + 32.0, 22.0, BLACK, 0);
            } else {
                p.text(t, x + tw * 0.5, py + 33.0, CAP_ITEM, ITEM_GREY, 0);
            }
        }
        p.rect(px + 20.0, py + 70.0, pw - 40.0, 2.0, [GOLD[0], GOLD[1], GOLD[2], 0.8]);
        if self.pause_tab == TAB_MAP {
            let (mx, my, mw, mh) = (px + 30.0, py + 90.0, pw - 60.0, ph - 120.0);
            if self.have_map {
                let proj = sr_ui::MapProjection::default();
                let [u, v] = proj.uv(self.player_xz[0], self.player_xz[1]);
                let view_m = 1600.0;
                let du = view_m * proj.u_per_x * 0.5;
                let dv = view_m * mh / mw * proj.v_per_z * 0.5;
                p.tex(sr_ui::MAP_TEXTURE.1, mx, my, mw, mh, [u - du, v - dv, u + du, v + dv], false, false, WHITE);
                // The player: gold marker with a black rim at the centre.
                let (cx, cy) = (mx + mw * 0.5, my + mh * 0.5);
                p.rect(cx - 11.0, cy - 11.0, 22.0, 22.0, BLACK);
                p.rect(cx - 8.0, cy - 8.0, 16.0, 16.0, GOLD);
            } else {
                p.text("MAP", 960.0, 540.0, 30.0, ITEM_GREY, 0);
            }
        } else if let Some((title, body)) = self.pause_page() {
            // menu7: INFO / HELP child page: title + wrapped text (layout GUESSED)
            p.text(&title, 960.0, py + 120.0, 26.0, WHITE, 0);
            let mut y = py + 175.0;
            for para in body.split('\n') {
                for line in wrap(p, para.trim(), pw - 160.0, 19.0) {
                    if y < py + ph - 30.0 {
                        p.text(&line, px + 80.0, y, 19.0, LIGHT, -1);
                    }
                    y += 30.0;
                }
            }
        } else {
            let rows = self.rows();
            self.centred_list(p, &rows, py + 150.0, false);
        }
        if let Some((m, _)) = &self.toast {
            p.text(m, 960.0, py + ph - 40.0, 19.0, LIGHT, 0);
        }
        hint_glyphs(p, &[(Act::PageLeft, ""), (Act::PageRight, "Change Tab"), (Act::Accept, "Select"), (Act::Back, "Resume")]); // pad27
    }

    /// menu7: the open INFO / HELP child page (title, text), if any.
    fn pause_page(&self) -> Option<(String, String)> {
        match (self.pause_tab, self.pause_sub?) {
            (TAB_INFO, (r, _)) => Some((INFO_TITLES.get(r)?.to_string(), String::new())),
            (TAB_HELP, (c, Some(pg))) => self.help.get(c)?.pages.get(pg).cloned(),
            _ => None,
        }
    }

    fn draw_dialog(&self, p: &mut Painter, d: &Dialog) {
        p.full(black(0.83));
        let lines: Vec<&str> = d.text.split('\n').collect();
        let (bw, line_h) = (800.0, 32.0);
        let h = 100.0 + lines.len() as f32 * line_h + 30.0 + d.buttons.len() as f32 * ROW_PITCH + 30.0;
        let (bx, by) = (960.0 - bw * 0.5, 540.0 - h * 0.5);
        p.rect(bx, by, bw, h, black(0.994));
        p.text(d.title, 960.0, by + 40.0, 26.0, WHITE, 0);
        p.rect(bx + 20.0, by + 66.0, bw - 40.0, 2.0, [GOLD[0], GOLD[1], GOLD[2], 0.8]);
        for (i, l) in lines.iter().enumerate() {
            p.text(l, 960.0, by + 100.0 + i as f32 * line_h, 19.0, LIGHT, 0);
        }
        let first = by + 100.0 + lines.len() as f32 * line_h + 40.0;
        for (i, b) in d.buttons.iter().enumerate() {
            let c = first + i as f32 * ROW_PITCH;
            let (rx, rw) = (960.0 - 150.0, 300.0);
            p.hit(rx, c - ROW_PITCH * 0.5, rw, ROW_PITCH, Hit::Button(i));
            if i == d.cursor {
                p.gold_bar(rx, c - 17.5, rw, 42.0);
                p.text(b, 960.0, c + 0.5, CAP_SELECTED, BLACK, 0);
            } else {
                p.text(b, 960.0, c + 1.5, CAP_ITEM, ITEM_GREY, 0);
            }
        }
    }

    fn draw_credits(&self, p: &mut Painter) {
        p.full(black(0.985));
        // s10-menu_extras: use the retail credits sheet when present.  Its
        // exact crop/UV is not recovered from the current renderer API, so
        // this is the safe full-sheet fallback.
        if self.have_credits {
            p.cover(CREDITS_TEXTURE, 1280.0, 768.0, 768.0);
        }
        if self.credits.is_empty() {
            p.text("Credits", 960.0, 540.0, 26.0, WHITE, 0);
            return;
        }
        let pitch = |s: u8| match s {
            0 => 80.0,
            1 => 46.0,
            2 => 40.0,
            4 => 30.0,
            _ => 34.0,
        };
        let total: f32 = self.credits.iter().map(|l| pitch(l.style)).sum::<f32>() + 1080.0;
        // s10-menu_extras: 60 px/s remains a fit, not a recovered retail
        // constant; see README.md.
        let scroll = (self.screen_t * CREDITS_SCROLL_PX_PER_SEC) % total;
        let mut y = 1080.0 - scroll;
        for l in &self.credits {
            let dy = pitch(l.style);
            if y > -60.0 && y < 1140.0 {
                match l.style {
                    0 => p.text(&l.text, 960.0, y, 30.0, GOLD, 0),
                    1 => p.text(&l.text, 960.0, y, 22.0, WHITE, 0),
                    2 => p.text(&l.text, 960.0, y, 16.0, LIGHT, 0),
                    3 => p.text(&l.text, 960.0, y, 18.0, [0.7, 0.7, 0.7, 1.0], 0),
                    _ => {}
                }
            }
            y += dy;
            if y > 1200.0 {
                break;
            }
        }
        hint_glyphs(p, &[(Act::Back, "Back")]); // pad27
    }
}

/// Key hints, bottom right (placement GUESSED).
#[allow(dead_code)] // pad27: replaced by hint_glyphs
fn hints(p: &mut Painter, t: &str) {
    let right = (p.w - p.ox) / p.s - 90.0;
    p.text(t, right.min(1830.0), 1010.0, 16.0, LIGHT, 1);
}

use crate::input_device::Act; // pad27

/// pad27: key hints with the button glyph of the current input device (retail pad sprite or the
/// bound keyboard key cap), bottom right. An empty label groups the glyph with the next item
/// ("[Q][E] Change Tab").
fn hint_glyphs(p: &mut Painter, items: &[(Act, &str)]) {
    use crate::input_device as idv;
    let Some(f) = p.font else { return };
    let (cap, gh, gap) = (17.0, 32.0, 36.0);
    let gw = |p: &Painter, a: Act| idv::glyph_w(&f.atlas, idv::glyph(a), gh * p.s) / p.s;
    let mut total = 0.0;
    for (i, (a, t)) in items.iter().enumerate() {
        if i > 0 {
            total += if items[i - 1].1.is_empty() { 6.0 } else { gap };
        }
        total += gw(p, *a);
        if !t.is_empty() {
            total += 10.0 + p.text_w(t, cap);
        }
    }
    let right = ((p.w - p.ox) / p.s - 90.0).min(1830.0);
    let mut x = right - total;
    let y = 1010.0;
    for (i, (a, t)) in items.iter().enumerate() {
        if i > 0 {
            x += if items[i - 1].1.is_empty() { 6.0 } else { gap };
        }
        let (sx, sy) = (p.x(x), p.y(y));
        x += idv::draw_act(&mut p.q, &f.atlas, *a, sx, sy, gh * p.s, true) / p.s;
        if !t.is_empty() {
            x += 10.0;
            p.text(t, x, y, cap, LIGHT, -1);
            x += p.text_w(t, cap);
        }
    }
}

// adopt1's creator panel (creator6 may replace this drawing; it only uses creator.rs's public API).
const GREY: [f32; 4] = [0.72, 0.72, 0.72, 1.0];

impl Frontend {
    fn creator_quads(&self, q: &mut Vec<UiQuad>, font: Option<&FontAtlas>, _w: f32, h: f32) {
        let Some(c) = &self.creator else { return };
        // creator6: the creator draws its whole screen
        if font.is_some() {
            q.extend(c.quads(font, _w as u32, h as u32));
            return;
        }
        let Some(f) = font else { return };
        let s = h / 1080.0;
        let frame = c.draw(1920, 1080);
        let (x0, y0, pw) = (80.0 * s, 120.0 * s, 640.0 * s);
        let row = 38.0 * s;
        const SHOWN: usize = 16;
        q.push(UiQuad::solid(x0, y0, pw, row * (SHOWN as f32 + 3.5), PANEL));
        let page = format!("{:?}", frame.page).to_uppercase();
        sr_ui::text(q, f, &frame.title, x0 + 20.0 * s, y0 + 12.0 * s, 34.0 * s, WHITE, Align::Left);
        sr_ui::text(q, f, &format!("< {page} >"), x0 + 20.0 * s, y0 + 58.0 * s, 28.0 * s, GOLD, Align::Left);
        let first = frame.selected.saturating_sub(SHOWN / 2).min(frame.rows.len().saturating_sub(SHOWN));
        for (i, r) in frame.rows.iter().enumerate().skip(first).take(SHOWN) {
            let y = y0 + 110.0 * s + (i - first) as f32 * row;
            if r.selected {
                q.push(UiQuad::solid(x0 + 10.0 * s, y - 4.0 * s, pw - 20.0 * s, row - 2.0 * s, GOLD));
            }
            let colour = if r.selected { WHITE } else { GREY };
            sr_ui::text(q, f, &r.label.to_uppercase(), x0 + 24.0 * s, y, 24.0 * s, colour, Align::Left);
            match r.ratio {
                Some(t) => {
                    let (bx, bw) = (x0 + pw - 200.0 * s, 170.0 * s);
                    q.push(UiQuad::solid(bx, y + 8.0 * s, bw, 10.0 * s, [0.2, 0.2, 0.2, 0.9]));
                    q.push(UiQuad::solid(bx, y + 8.0 * s, bw * t.clamp(0.0, 1.0), 10.0 * s, WHITE));
                }
                None => sr_ui::text(q, f, &r.value.to_uppercase(), x0 + pw - 24.0 * s, y, 22.0 * s, colour, Align::Right),
            }
        }
        let hint = "UP/DOWN SELECT   LEFT/RIGHT CHANGE   Q/E PAGE   ENTER NEXT   ESC BACK";
        sr_ui::text(q, f, hint, x0, h - 70.0 * s, 22.0 * s, GREY, Align::Left);
    }
}

/// Camera (pos, yaw deg, pitch deg) framing the creator body at `feet`
/// facing `facing` (0 = -Z): in front of the body, slightly to its side so
/// the body stands right of the menu panel.
pub fn creator_camera(feet: glam::Vec3, facing: f32) -> (glam::Vec3, f32, f32) {
    let fwd = glam::Vec3::new(-facing.sin(), 0.0, -facing.cos());
    let right = glam::Vec3::new(-fwd.z, 0.0, fwd.x);
    let target = feet + glam::Vec3::Y * 1.0 - right * 0.55;
    let eye = feet + fwd * 3.0 + glam::Vec3::Y * 1.25 - right * 0.55;
    let d = (target - eye).normalize_or_zero();
    (eye, (-d.x).atan2(-d.z).to_degrees(), d.y.asin().to_degrees())
}

/// menu7: greedy word wrap to `max_w` reference pixels.
fn wrap(p: &Painter, text: &str, max_w: f32, cap: f32) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for w in text.split_whitespace() {
        let cand = if line.is_empty() { w.to_owned() } else { format!("{line} {w}") };
        if !line.is_empty() && p.text_w(&cand, cap) > max_w {
            out.push(std::mem::replace(&mut line, w.to_owned()));
        } else {
            line = cand;
        }
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

/// `--menu-shot <screen>` (headless): the frontend in that screen; for the
/// creator also the body (default look) standing in front of the camera.
pub fn shot_prepare(
    screen: Screen,
    assets: &crate::assets::Assets,
    renderer: &mut sr_render::Renderer,
    cam: &mut sr_render::FlyCamera,
    player: &mut crate::player::Player,
    ents: &mut crate::entities::Entities,
    world: &crate::world::World,
) -> Frontend {
    let mut f = Frontend::new(screen);
    f.load_textures(assets, renderer);
    if screen == Screen::Mods { f.mods_shot175(renderer); } // mods175
    if let Ok(l) = std::env::var("STILWATER_MENU_SHOT_ROW") { if let Some(i) = f.rows().iter().position(|r| r.label == l) { f.cursor = i; } } // water118: QA - select a row in --menu-shot
    // menu6: menu camera (or `--menu-shot main@x,y,z,yaw,pitch` for tuning)
    let pose = SHOT_CAMERA.lock().unwrap_or_else(|e| e.into_inner()).take();
    if f.wants_menu_camera() || pose.is_some() {
        let (p, yaw, pitch) = pose.unwrap_or(MENU_CAMERA);
        cam.pos = glam::Vec3::from(p);
        cam.yaw_deg = yaw;
        cam.pitch_deg = pitch;
        // menu7: the menu projection, not a creator / gameplay one
        cam.fov_y_deg = SHOT_FOV_HOUR.lock().unwrap_or_else(|e| e.into_inner()).0.unwrap_or(MENU_CAMERA_FOV);
    }
    f.player_xz = [cam.pos.x, cam.pos.z];
    if screen == Screen::Load {
        f.set_saves(if crate::saves::gamesel_on() { list_saves_all(&crate::saves::Saves::new()) } else { list_saves(&crate::saves::Saves::new()) }); // gamesel56: both games, tagged
    }
    if screen != Screen::Creator {
        return f;
    }
    if !f.open_creator(assets.packs_dir.as_deref()) {
        return f;
    }
    let fwd = cam.forward();
    let fwd = glam::Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    let mut feet = crate::creator::showcase_spot(cam.pos, fwd); // creator6: was cam.pos + fwd * 4.0
    let (spot, spot_facing) = crate::creator::creation_spot(); // creator7: retail creation spot
    feet = spot;
    let _ = fwd;
    let t0 = std::time::Instant::now();
    let mut ground = None;
    while ground.is_none() && t0.elapsed().as_secs() < 60 {
        player.plan_at(feet, world.collision_boxes());
        ground = player.ground_at(feet);
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    feet.y = ground.unwrap_or(feet.y - 1.8);
    let facing = spot_facing; // creator7: navpoint heading (was: towards the camera)
    ents.set_showcase(Some((feet, facing)));
    crate::creator::scene_enter(renderer); // creator11: retail black creator backdrop
    renderer.lighting.local_lights = crate::creator::creator_lights(feet, facing); // front14
    if let Some(c) = f.creator.as_mut() {
        ents.set_player_look(c.look());
        c.mark_preview_uploaded();
    }
    let (mut pos, mut yaw, mut pitch) = creator_camera(feet, facing);
    // creator6: the page's own camera (face close-up, body ...)
    if let Some(c) = f.creator.as_mut() {
        c.anchor = Some((feet, facing));
        let (w, h) = renderer.size();
        if let Some((p, y, pi, fov)) = c.camera(w as f32 / h.max(1) as f32, 10.0) {
            (pos, yaw, pitch) = (p, y, pi);
            cam.fov_y_deg = fov;
        }
    }
    cam.pos = pos;
    cam.yaw_deg = yaw;
    cam.pitch_deg = pitch;
    let t0 = std::time::Instant::now();
    while (ents.look_pending() || !ents.has_player_body() || ents.wear50.pending()) && t0.elapsed().as_secs() < 120 {
        ents.update(1.0 / 30.0, player, renderer);
        ents.wear50_frame(renderer);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    for _ in 0..10 {
        ents.update(1.0 / 30.0, player, renderer);
        ents.wear50_frame(renderer);
    }
    log::info!("menu-shot creator: body {} at {feet:?} after {:.1}s", ents.has_player_body(), t0.elapsed().as_secs_f32());
    f
}

#[cfg(test)]
mod menu_input_tests {
    use super::{MenuKey, MenuRepeat};

    #[test]
    fn verified_pad_masks_map_to_menu_actions() {
        assert_eq!(MenuKey::from_pad_buttons(0x1000), Some(MenuKey::Accept));
        assert_eq!(MenuKey::from_pad_buttons(0x2000), Some(MenuKey::Back));
        assert_eq!(MenuKey::from_pad_buttons(0x0010), Some(MenuKey::Start));
        assert_eq!(MenuKey::from_pad_buttons(0x0001), Some(MenuKey::Up));
        assert_eq!(MenuKey::from_pad_buttons(0x0200), Some(MenuKey::PageRight));
    }

    #[test]
    fn repeat_is_edge_then_delayed() {
        let mut r = MenuRepeat::default();
        assert_eq!(r.poll(Some(MenuKey::Down), 0.0), Some(MenuKey::Down));
        assert_eq!(r.poll(Some(MenuKey::Down), 0.34), None);
        assert_eq!(r.poll(Some(MenuKey::Down), 0.01), Some(MenuKey::Down));
        assert_eq!(r.poll(Some(MenuKey::Accept), 0.0), Some(MenuKey::Accept));
        assert_eq!(r.poll(Some(MenuKey::Accept), 1.0), None);
    }
}

mod s10_menu_extras_tests {
    use super::{Frontend, Screen, CREDITS_SCROLL_PX_PER_SEC};

    #[test]
    fn retail_extras_item_order() {
        let f = Frontend::new(Screen::Extras);
        let labels: Vec<_> = f.rows().into_iter().map(|r| r.label).collect();
        assert_eq!(labels, vec!["Outfit Trailer", "Wireless", "Credits"]);
    }

    #[test]
    fn credits_scroll_fit_is_finite_and_positive() {
        assert!(CREDITS_SCROLL_PX_PER_SEC.is_finite());
        assert!(CREDITS_SCROLL_PX_PER_SEC > 0.0);
    }
}

mod s10_menu_options_apply_tests {
    use super::*;

    #[test]
    fn controls_rows_are_actionable_before_bindings() {
        let f = Frontend::new(Screen::Controls);
        let rows = f.rows();
        assert_eq!(rows[0].label, "Invert Look");
        assert_eq!(rows[1].label, "Mouse Sensitivity");
        assert_eq!(rows[2].label, "Vibration");
        assert!(!matches!(rows[0].kind, RowKind::Info));
    }

    #[test]
    fn resolution_presets_have_safe_fallback() {
        assert_eq!(resolution_size(0, (1111, 777)), (1111, 777));
        assert_eq!(resolution_size(2, (1111, 777)), (2560, 1440));
        assert_eq!(resolution_size(255, (1111, 777)), (1111, 777));
    }
}

#[cfg(test)]
mod menu11_tests {
    /// menu11: dump the decoded menu atlases to out\menu11_peg\ to fit atlas rects.
    /// `test -p stilwater --bin stilwater menu11_dump_menu_atlas -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn menu11_dump_menu_atlas() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
        let out = std::path::Path::new("out").join("menu11_peg");
        let _ = std::fs::create_dir_all(&out);
        for (a, e) in packs.by_extension("peg_xbox2") {
            let n = e.name.to_ascii_lowercase();
            if !(n.starts_with("interface-help") || n.starts_with("interface-backend")) {
                continue;
            }
            let Ok(data) = a.read(e) else { continue };
            let Ok(list) = sr_formats::peg::entries(&data) else { continue };
            for t in &list {
                eprintln!("M11PEG {} {} {}x{} fmt {}", n, t.name, t.width, t.height, t.format);
                if let Ok(rgba) = sr_render::texture::from_peg(&data, t, false)
                    && matches!(rgba.format, sr_render::texture::TexFormat::Rgba8)
                {
                    let f = out.join(format!("{}.png", t.name.replace(['/', '\\'], "_")));
                    let _ = sr_render::save_png(&f, rgba.width, rgba.height, &rgba.levels[0]);
                }
            }
        }
    }
}

/// settings70: Options / pause OPTIONS link label -> screen.
fn options_screen70(label: &str) -> Screen {
    match label {
        "Controls" => Screen::Controls,
        "Display" => Screen::Display,
        "Audio" => Screen::Audio,
        "Advanced" => Screen::Tweaks,
        _ => Screen::Graphics,
    }
}
