// SPDX-License-Identifier: Apache-2.0
//! settings70: TWEAK REGISTRY - one table row per tinkerable option. The ADVANCED menu pages
//! (pause OPTIONS > ADVANCED and main menu Options > Advanced, SR1 and SR2) are built from ROWS.
//! Values persist in options.txt as `tw_<key>=<value>` (only values that differ from the default).
//!
//! ADD A ROW (one line in ROWS, mark it // <agent>), then read it anywhere, every frame if you like:
//!   range("CAMERA", "Camera Distance", "sr2_cam_dist", 0.5, 2.0, 0.05, "x", 1.0, "How far the camera sits behind the player.").sr2(), // world70
//!   let d = crate::tweak70::f("sr2_cam_dist");   // f32 (Range value / Choice index / 0|1)
//!   if crate::tweak70::b("my_onoff") { .. }      // bool;  crate::tweak70::i("my_choice") -> usize index
//! Kinds: onoff(page,label,key,default 0|1,help), choice(page,label,key,&LABELS,default index,help),
//!        range(page,label,key,min,max,step,unit,default,help). unit "%" = value is a fraction shown x100 ("1.0" = 100%).
//! .sr1() / .sr2() = only shown in that game's pause menu (main menu shows every row, tagged in the help line).
//! Default = the retail value. A row must DO something (no dead rows). QA override: STILWATER_TW70_SET="key=v;key=v".

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

/// world70 rows (labels; defined by coord70 after the disk-full stall). Retail SR2 difficulty names.
pub const DIFF_LABELS70: &[&str] = &["Casual", "Normal", "Hardcore"]; // coord70
pub const SPRINT_LABELS70: &[&str] = &["Hold", "Toggle"]; // coord70

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    OnOff,
    Choice(&'static [&'static str]),
    /// min, max, step, unit ("%" = fraction shown x100)
    Range(f32, f32, f32, &'static str),
}

#[derive(Clone, Copy, Debug)]
pub struct Tw {
    pub page: &'static str,
    pub label: &'static str,
    pub key: &'static str,
    pub kind: Kind,
    pub def: f32,
    pub help: &'static str,
    /// 0 = both games, 1 = Saints Row only, 2 = Saints Row 2 only
    pub game: u8,
}

impl Tw {
    pub const fn sr1(mut self) -> Self { self.game = 1; self }
    pub const fn sr2(mut self) -> Self { self.game = 2; self }
}

pub const fn onoff(page: &'static str, label: &'static str, key: &'static str, def: u8, help: &'static str) -> Tw {
    Tw { page, label, key, kind: Kind::OnOff, def: def as f32, help, game: 0 }
}
pub const fn choice(page: &'static str, label: &'static str, key: &'static str, labels: &'static [&'static str], def: usize, help: &'static str) -> Tw {
    Tw { page, label, key, kind: Kind::Choice(labels), def: def as f32, help, game: 0 }
}
#[allow(clippy::too_many_arguments)]
pub const fn range(page: &'static str, label: &'static str, key: &'static str, min: f32, max: f32, step: f32, unit: &'static str, def: f32, help: &'static str) -> Tw {
    Tw { page, label, key, kind: Kind::Range(min, max, step, unit), def, help, game: 0 }
}

/// Page order of the ADVANCED menu tabs (pages not listed here follow in table order).
pub const PAGE_ORDER: &[&str] = &["INTERFACE", "GAMEPLAY", "CAMERA", "CONTROLS", "COMBAT", "WORLD", "AUDIO", "PERFORMANCE", "GRAPHICS"];
/// One-line description under the tab bar.
pub fn page_help(page: &str) -> &'static str {
    match page {
        "INTERFACE" => "HUD, on-screen info and the frame rate overlay (F1).",
        "GAMEPLAY" => "How the game plays: difficulty knobs and helpers.",
        "CAMERA" => "Camera distance, field of view and feel.",
        "CONTROLS" => "Mouse, keyboard and gamepad feel.",
        "COMBAT" => "Damage, aiming and fighting.",
        "WORLD" => "Traffic, crowds, time of day and the city.",
        "AUDIO" => "Volumes and sound limits.",
        "PERFORMANCE" => "Trade looks for frame rate.",
        "GRAPHICS" => "Extra rendering knobs (the main look is under GRAPHICS).",
        _ => "Advanced settings.",
    }
}

pub const POS_LABELS: &[&str] = &["Top Left", "Top Right", "Bottom Left", "Bottom Right"];
pub const TOD_LABELS: &[&str] = &["Game", "Dawn 06:00", "Morning 09:00", "Noon 12:00", "Afternoon 15:00", "Sunset 19:00", "Night 22:00", "Midnight 00:00", "Late Night 03:00"];
const TOD_HOURS: [f32; 9] = [0.0, 6.0, 9.0, 12.0, 15.0, 19.0, 22.0, 0.0, 3.0];
pub const RETICLE_STYLES71: &[&str] = &["Cross", "Cross + Dot", "Dot", "Circle"]; // settings71
pub const RETICLE_COLS71: &[&str] = &["White", "Green", "Red", "Yellow", "Cyan"]; // settings71
const RETICLE_RGB71: [[f32; 3]; 5] = [[1.0, 1.0, 1.0], [0.35, 1.0, 0.35], [1.0, 0.3, 0.25], [1.0, 0.9, 0.2], [0.3, 0.95, 1.0]];
pub const CLOCK_LABELS: &[&str] = &["Stopped", "1 min / s", "2 min / s", "10 min / s", "60 min / s"];
const CLOCK_MIN_PER_S: [f32; 5] = [0.0, 1.0, 2.0, 10.0, 60.0];

/// THE TABLE. One row per option; other agents append rows here (one line each, // <agent>).
pub static ROWS: &[Tw] = &[
    // --- INTERFACE (settings70) ---
    choice("INTERFACE", "FPS Overlay Position", "fps_pos", POS_LABELS, 0, "Where the frame rate overlay (F1 / Graphics > FPS Counter) sits on screen."), // settings70
    range("INTERFACE", "FPS Overlay Size", "fps_size", 0.75, 2.0, 0.25, "%", 1.0, "Text size of the frame rate overlay."), // settings70
    onoff("INTERFACE", "FPS Frame Graph", "fps_graph", 1, "Detailed overlay: draw a graph of the last 2 seconds of frame times."), // settings70
    onoff("INTERFACE", "FPS Colour Coding", "fps_colour", 1, "Frame rate shown green (60+), yellow (30-60) or red (under 30)."), // settings70
    onoff("INTERFACE", "Show HUD", "hud_show", 1, "Hide every HUD element (radar, health, help text, subtitles stay off too).").sr2(), // settings70
    range("INTERFACE", "HUD Opacity", "hud_alpha", 0.2, 1.0, 0.05, "%", 1.0, "Fade the HUD to see more of the game.").sr2(), // settings70
    range("INTERFACE", "HUD Scale", "hud_scale", 0.6, 1.4, 0.05, "%", 1.0, "Shrink or grow the HUD towards its screen corner.").sr2(), // settings70
    range("INTERFACE", "Menu Panel Opacity", "menu_alpha", 0.3, 1.0, 0.05, "%", 0.92, "How dark the GRAPHICS / ADVANCED panel is (lower = see more of the game behind it)."), // settings70
    onoff("INTERFACE", "Show Reticle", "reticle_show", 1, "Gun crosshair in the middle of the screen while you hold a gun.").sr2(), // settings71
    choice("INTERFACE", "Reticle Style", "reticle_style", RETICLE_STYLES71, 0, "Shape of the gun crosshair (Cross = the spread-sized retail cross).").sr2(), // settings71
    range("INTERFACE", "Reticle Size", "reticle_size", 0.5, 2.5, 0.1, "%", 1.0, "Size of the gun crosshair.").sr2(), // settings71
    choice("INTERFACE", "Reticle Colour", "reticle_col", RETICLE_COLS71, 0, "Colour of the gun crosshair.").sr2(), // settings71
    range("INTERFACE", "Minimap Zoom", "minimap_zoom", 0.5, 2.5, 0.1, "x", 1.0, "Radar range: higher = zoomed in on the streets around you (1.0 = 110 m radius).").sr2(), // settings71
    onoff("INTERFACE", "Pause When Unfocused", "pause_focus", 0, "Open the pause menu when you alt-tab out of the game."), // settings70
    // --- WORLD (settings70) ---
    choice("WORLD", "Time of Day", "tod_fixed", TOD_LABELS, 0, "Jump the clock to this time when you pick it (Game = the save / mission time). Missions can still change it.").sr2(), // settings70
    choice("WORLD", "Clock Speed", "tod_speed", CLOCK_LABELS, 0, "Let time pass: game minutes per real second (Stopped = the engine's fixed time of day).").sr2(), // settings70
    range("PERFORMANCE", "Render Scale", "gfx_render_scale", 0.5, 1.5, 0.05, "%", 1.0, "3D resolution vs the window, upscaled to fit (lower = faster, above 100% = supersampling). HUD stays sharp."), // perfgpu70
    range("PERFORMANCE", "Object Detail", "gfx_detail", 0.25, 4.0, 0.25, "x", 1.0, "How far small objects stay visible (higher = more detail far away, lower = faster)."), // perfgpu70
    choice("PERFORMANCE", "Shadow Cascades", "gfx_cascades", crate::gfx70::CASCADE_LABELS, 2, "Sun shadow map slices over the shadow distance (fewer = faster, blurrier shadows near you)."), // perfgpu70
    range("PERFORMANCE", "Max Dynamic Lights", "gfx_max_lights", 0.0, 48.0, 1.0, "", 48.0, "Street lamps / interior lights shaded at once (the nearest are kept)."), // perfgpu70
    choice("PERFORMANCE", "Light Draw Distance", "gfx_light_dist", crate::gfx70::LIGHT_DIST_LABELS, 0, "Local lights further away fade out (shorter = faster at night)."), // perfgpu70
    range("GRAPHICS", "Shadow Softness", "gfx_shadow_soft", 0.0, 4.0, 0.25, "x", 1.0, "Blur of the sun shadow edges (0 = hardest, 1 = crisp retail-like edge)."), // perfgpu70
    choice("GRAPHICS", "Anisotropic Filtering", "gfx_aniso", crate::gfx70::ANISO_LABELS, 4, "Texture sharpness on roads and walls at grazing angles. Applies after a restart."), // perfgpu70
    choice("GRAPHICS", "Texture Detail", "gfx_tex", crate::gfx70::TEX_LABELS, 0, "Sharpest texture level used (lower saves GPU memory bandwidth). Applies after a restart."), // perfgpu70
    // --- world70: GAMEPLAY / CONTROLS / CAMERA / COMBAT (SR2 on-foot; defaults = retail) ---
    choice("GAMEPLAY", "Difficulty", "difficulty", DIFF_LABELS70, 1, "Retail Saints Row 2 difficulty (difficulty_levels.xtbl): damage you take x0.45 / x0.75 / x1.1.").sr2(), // world70
    range("CONTROLS", "Mouse Sensitivity X", "mouse_x", 0.25, 3.0, 0.05, "%", 1.0, "Left / right camera turn speed, on top of the main Sensitivity.").sr2(), // world70
    range("CONTROLS", "Mouse Sensitivity Y", "mouse_y", 0.25, 3.0, 0.05, "%", 1.0, "Up / down camera turn speed, on top of the main Sensitivity (Invert Look is on the main Controls page).").sr2(), // world70
    range("CONTROLS", "Mouse Smoothing", "mouse_smooth", 0.0, 1.0, 0.1, "%", 0.0, "0% = raw mouse like the retail PC port. Higher = softer, laggier camera turns.").sr2(), // world70
    choice("CONTROLS", "Sprint", "sprint_mode", SPRINT_LABELS70, 0, "Hold Shift to sprint (retail) or tap Shift to start / stop sprinting.").sr2(), // world70
    onoff("CONTROLS", "Unlimited Sprint", "sprint_inf", 0, "The sprint meter never runs out (retail: 10 s, then you pant).").sr2(), // world70
    range("CONTROLS", "Movement Speed", "move_speed", 0.5, 2.0, 0.05, "%", 1.0, "On-foot walk / run / sprint speed (100% = retail).").sr2(), // world70
    range("CAMERA", "Camera Height", "cam_height", -0.5, 0.8, 0.05, "m", 0.0, "Raise or lower the on-foot camera (0 = retail).").sr2(), // world70
    range("CAMERA", "Shoulder Offset", "cam_shoulder", -1.0, 1.0, 0.05, "m", 0.0, "Shift the on-foot camera sideways (+ = over the right shoulder, 0 = retail).").sr2(), // world70
    onoff("CAMERA", "Auto-Recenter", "cam_recenter", 1, "While you run, the camera swings back behind you after a few seconds without mouse input (retail).").sr2(), // world70
    range("CAMERA", "Recenter Delay", "cam_recenter_t", 1.0, 10.0, 0.5, "s", 3.0, "Seconds without mouse input before Auto-Recenter starts (retail 3 s).").sr2(), // world70
    onoff("CAMERA", "Sprint Camera", "cam_sprint_fov", 1, "Narrow the view slightly while sprinting (retail sprint camera).").sr2(), // world70
    range("COMBAT", "Police Accuracy", "cop_aim", 0.25, 2.0, 0.05, "%", 1.0, "How well cops shoot at you (100% = retail weapon spread).").sr2(), // world70
    range("COMBAT", "Damage Dealt", "dmg_dealt_mult", 0.25, 4.0, 0.05, "%", 1.0, "Damage you deal with fists, melee weapons and guns (100% = retail melee.xtbl / weapons.xtbl).").sr2(), // combat70
    range("COMBAT", "Damage Taken", "dmg_recv_mult", 0.0, 3.0, 0.05, "%", 1.0, "Damage you take from punches, nightsticks and bullets, on top of Difficulty (0% = you cannot be hurt).").sr2(), // combat70
    range("COMBAT", "Gun Aim Assist", "aim_assist", 0.0, 3.0, 0.1, "%", 1.0, "Shots bend toward an enemy within 3 degrees (x this) of the reticle. 0% = pure mouse aim.").sr2(), // combat70
    range("COMBAT", "Gun Spread", "gun_spread_mult", 0.0, 2.0, 0.05, "%", 1.0, "Bullet spread of your guns (100% = retail weapons.xtbl, 0% = every shot dead centre).").sr2(), // combat70
    onoff("COMBAT", "Melee Soft Lock", "melee_soft_lock", 1, "Punches turn and step you toward the enemy you aim at and stay on him (off = you hit straight ahead).").sr2(), // combat70
    range("COMBAT", "Melee Lock Range", "melee_lock_range", 1.5, 6.0, 0.1, "m", 3.2, "How far away an enemy can be and still get picked as your punch target.").sr2(), // combat70
    range("COMBAT", "Melee Target Cone", "melee_cone", 40.0, 180.0, 5.0, "deg", 100.0, "How wide the cone in front of you is in which punches pick a target.").sr2(), // combat70
    range("COMBAT", "Melee Knockback", "melee_knockback", 0.0, 3.0, 0.1, "%", 1.0, "How far enemies slide back when you hit them (100% = retail ImpactForce).").sr2(), // combat70
    range("AUDIO", "Master Volume", "au_master", 0.0, 1.0, 0.05, "%", 1.0, "Everything you hear, on top of the Sound Effects / Music / Voice sliders."), // audio71
    range("AUDIO", "Vehicle Volume", "au_vehicle", 0.0, 1.0, 0.05, "%", 1.0, "Sirens, engines, horns and tyres (100% = retail mix).").sr2(), // audio71
    range("AUDIO", "Max Sound Voices", "au_voices", 8.0, 120.0, 4.0, "", 48.0, "How many sound effects may play at once (fewer = calmer, less stacking in big fights).").sr2(), // audio71
    range("AUDIO", "Max NPC Barks", "au_barks", 1.0, 8.0, 1.0, "", 2.0, "How many NPC shouts / lines may overlap (cops yelling over each other).").sr2(), // audio71
    onoff("AUDIO", "Mute When Unfocused", "au_mute_unfocused", 1, "Silence the game while you alt-tab to another window."), // audio71
];

struct Store {
    idx: HashMap<&'static str, usize>,
    vals: Vec<AtomicU32>,
    reads: Vec<AtomicU32>, // settings71: QA evidence - how often game code read each row
}

fn store() -> &'static Store {
    static S: OnceLock<Store> = OnceLock::new();
    S.get_or_init(|| {
        let mut idx = HashMap::new();
        for (i, r) in ROWS.iter().enumerate() {
            if idx.insert(r.key, i).is_some() { log::warn!("tweak70: duplicate key {}", r.key); }
        }
        let vals = ROWS.iter().map(|r| AtomicU32::new(r.def.to_bits())).collect();
        let reads = ROWS.iter().map(|_| AtomicU32::new(0)).collect(); // settings71
        let s = Store { idx, vals, reads };
        if let Ok(set) = std::env::var("STILWATER_TW70_SET") {
            for kv in set.split([';', ',']) {
                if let Some((k, v)) = kv.split_once('=') && let (Some(&i), Ok(v)) = (s.idx.get(k.trim()), v.trim().parse::<f32>()) {
                    s.vals[i].store(clamp(&ROWS[i], v).to_bits(), Relaxed);
                }
            }
            log::info!("tweak70 QA set {set:?}");
        }
        s
    })
}

/// Bumped on every change (consumers can cache derived state on it).
static GEN: AtomicU64 = AtomicU64::new(0);
pub fn generation() -> u64 { GEN.load(Relaxed) }

fn clamp(r: &Tw, v: f32) -> f32 {
    if !v.is_finite() { return r.def; }
    match r.kind {
        Kind::OnOff => if v >= 0.5 { 1.0 } else { 0.0 },
        Kind::Choice(l) => (v.round().max(0.0) as usize).min(l.len().saturating_sub(1)) as f32,
        Kind::Range(lo, hi, _, _) => v.clamp(lo, hi),
    }
}

/// Row index of `key` (None = unknown key).
pub fn index(key: &str) -> Option<usize> { store().idx.get(key).copied() }

/// Value of row `i`.
pub fn get(i: usize) -> f32 {
    let s = store();
    if let Some(r) = s.reads.get(i) { r.fetch_add(1, Relaxed); } // settings71
    s.vals.get(i).map_or(0.0, |v| f32::from_bits(v.load(Relaxed)))
}
/// settings71: value without counting a game read (menu drawing / save).
fn peek(i: usize) -> f32 { store().vals.get(i).map_or(0.0, |v| f32::from_bits(v.load(Relaxed))) }

/// Value of `key` (Range value, Choice index, 0/1). Unknown key = 0 (warned once).
pub fn f(key: &str) -> f32 {
    match index(key) {
        Some(i) => get(i),
        None => {
            static WARNED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
            let mut w = WARNED.lock().unwrap_or_else(|e| e.into_inner());
            if !w.iter().any(|k| k == key) { log::warn!("tweak70: unknown key {key:?} (add a row to tweak70::ROWS)"); w.push(key.to_owned()); }
            0.0
        }
    }
}
pub fn b(key: &str) -> bool { f(key) >= 0.5 }
pub fn i(key: &str) -> usize { f(key).max(0.0).round() as usize }

/// Set row `i` (clamped). Returns true if it changed.
pub fn set(i: usize, v: f32) -> bool {
    let Some(r) = ROWS.get(i) else { return false };
    let nv = clamp(r, v);
    let old = store().vals[i].swap(nv.to_bits(), Relaxed);
    let changed = f32::from_bits(old) != nv;
    if changed { GEN.fetch_add(1, Relaxed); }
    changed
}
pub fn set_key(key: &str, v: f32) -> bool { index(key).is_some_and(|i| set(i, v)) }

/// Left / right on row `i`. True = changed.
pub fn adjust(i: usize, d: i32) -> bool {
    let Some(r) = ROWS.get(i) else { return false };
    let v = peek(i);
    let nv = match r.kind {
        Kind::OnOff => if v >= 0.5 { 0.0 } else { 1.0 },
        Kind::Choice(l) => (v.round() as i32 + d).rem_euclid(l.len().max(1) as i32) as f32,
        Kind::Range(lo, hi, st, _) => { let st = if st > 0.0 { st } else { (hi - lo) / 20.0 }; (((v + d as f32 * st) / st).round() * st).clamp(lo, hi) }
    };
    set(i, nv)
}

/// Is row `i` shown? `sr2` = running game (pause menu), `main_menu` = shows every row.
pub fn visible(i: usize, sr2: bool, main_menu: bool) -> bool {
    ROWS.get(i).is_some_and(|r| main_menu || r.game == 0 || (r.game == 2) == sr2)
}

/// Pages in menu order.
pub fn pages() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = PAGE_ORDER.iter().copied().filter(|p| ROWS.iter().any(|r| r.page == *p)).collect();
    for r in ROWS { if !v.contains(&r.page) { v.push(r.page); } }
    v
}

/// Row indices of `page` shown now.
pub fn page_rows(page: &str, sr2: bool, main_menu: bool) -> Vec<usize> {
    (0..ROWS.len()).filter(|&i| ROWS[i].page == page && visible(i, sr2, main_menu)).collect()
}

/// Row index by page + label (menu rows are labels).
pub fn row_by_label(page: &str, label: &str) -> Option<usize> {
    ROWS.iter().position(|r| r.page == page && r.label == label)
}

/// Reset every row of `page` to its default.
pub fn reset_page(page: &str) {
    for (i, r) in ROWS.iter().enumerate() { if r.page == page { set(i, r.def); } }
}

/// Text value of a Choice / OnOff row (None = Range row).
pub fn value_text(i: usize) -> Option<&'static str> {
    let r = ROWS.get(i)?;
    let v = peek(i);
    match r.kind {
        Kind::OnOff => Some(if v >= 0.5 { "On" } else { "Off" }),
        Kind::Choice(l) => l.get(v.max(0.0).round() as usize).copied().or(l.last().copied()),
        Kind::Range(..) => None,
    }
}

/// Slider position 0..1 of a Range row.
pub fn slider(i: usize) -> Option<f32> {
    let r = ROWS.get(i)?;
    let Kind::Range(lo, hi, _, _) = r.kind else { return None };
    Some(if hi > lo { ((peek(i) - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 })
}

/// Number shown next to a slider.
pub fn num_text(i: usize) -> Option<String> {
    let r = ROWS.get(i)?;
    let Kind::Range(_, _, st, unit) = r.kind else { return None };
    let v = peek(i);
    Some(if unit == "%" { format!("{:.0}%", v * 100.0) } else {
        let dec = if st >= 1.0 { 0 } else if st >= 0.1 { 1 } else { 2 };
        format!("{v:.dec$}{unit}")
    })
}

/// Help line (+ game tag).
pub fn help(i: usize) -> String {
    let Some(r) = ROWS.get(i) else { return String::new() };
    let tag = match r.game { 1 => " (Saints Row only)", 2 => " (Saints Row 2 only)", _ => "" };
    let def = match r.kind {
        Kind::OnOff => if r.def >= 0.5 { "On".to_string() } else { "Off".to_string() },
        Kind::Choice(l) => l.get(r.def as usize).copied().unwrap_or("").to_string(),
        Kind::Range(_, _, st, unit) => if unit == "%" { format!("{:.0}%", r.def * 100.0) } else { let dec = if st >= 1.0 { 0 } else if st >= 0.1 { 1 } else { 2 }; format!("{:.dec$}{unit}", r.def) },
    };
    format!("{}{tag}  Default: {def}.", r.help)
}

/// options.txt: `tw_<key>=v` -> value. True = key handled.
pub fn parse_kv(k: &str, v: &str) -> bool {
    let Some(key) = k.strip_prefix("tw_") else { return false };
    if let (Some(i), Ok(x)) = (index(key), v.trim().parse::<f32>()) { set(i, x); }
    true
}

/// options.txt lines of every non-default value.
pub fn save_lines() -> String {
    let mut s = String::new();
    for (i, r) in ROWS.iter().enumerate() {
        let v = peek(i);
        if (v - r.def).abs() > 1e-6 { s += &format!("tw_{}={}\n", r.key, v); }
    }
    s
}

/// settings70: SR2 time of day rows (Time of Day jump on change, Clock Speed). Call once per unpaused SR2 frame.
pub fn sr2_tod70(map: &mut crate::sr2_map::WalkMap, renderer: &mut sr_render::Renderer, dt: f32) {
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    static ACC: AtomicU32 = AtomicU32::new(0);
    qa71_tick(dt); // settings71: STILWATER_TW70_AT timeline
    let fixed = i("tod_fixed").min(TOD_HOURS.len() - 1);
    let g = fixed as u64; // applied when the row changes (and once at start)
    if LAST.swap(g, Relaxed) != g && fixed > 0 {
        map.set_hour57(renderer, TOD_HOURS[fixed]);
        log::info!("settings70: time of day -> {}", TOD_LABELS[fixed]);
    }
    let speed = CLOCK_MIN_PER_S[i("tod_speed").min(CLOCK_MIN_PER_S.len() - 1)];
    if speed <= 0.0 { return; }
    let acc = f32::from_bits(ACC.load(Relaxed)) + dt.max(0.0);
    if acc < 0.2 { ACC.store(acc.to_bits(), Relaxed); return; }
    ACC.store(0f32.to_bits(), Relaxed);
    let h = renderer.lighting.tod.hour + acc * speed / 60.0;
    map.set_hour57(renderer, h.rem_euclid(24.0));
}

// ---------------------------------------------------------------------------
// settings71: QA timeline + mirrors of the main Options pages the SR2 HUD reads.
// ---------------------------------------------------------------------------

static QA_UNFOCUS71: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// settings71: app.rs (fps70_frame) - a QA 'unfocus' item acts like the window losing focus.
pub fn take_qa_unfocus71() -> bool { QA_UNFOCUS71.swap(false, Relaxed) }
static QA_SIZE88: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// hud88: STILWATER_TW70_AT 't:size=WxH' -> app.rs resizes the window (QA stand-in for the user dragging the window edge).
pub fn take_qa_size88() -> Option<(u32, u32)> { let v = QA_SIZE88.swap(0, Relaxed); (v != 0).then_some(((v >> 32) as u32, v as u32)) }

/// settings71: Display page values (Options) the SR2 HUD reads: subtitles, minimap rotating, show HUD.
static OPT71: AtomicU32 = AtomicU32::new(0b111);
pub fn mirror71(subtitles: bool, minimap_rotate: bool, show_hud: bool) {
    OPT71.store(u32::from(subtitles) | (u32::from(minimap_rotate) << 1) | (u32::from(show_hud) << 2), Relaxed);
}
pub fn subtitles71() -> bool { OPT71.load(Relaxed) & 1 != 0 }
pub fn minimap_rotate71() -> bool { OPT71.load(Relaxed) & 2 != 0 }
pub fn show_hud71() -> bool { OPT71.load(Relaxed) & 4 != 0 }

/// settings71: log how often game code read each row (QA evidence that a row is live).
pub fn log_reads71(tag: &str) {
    let s = store();
    let mut line = String::new();
    for (i, r) in ROWS.iter().enumerate() { line += &format!(" {}={}", r.key, s.reads[i].load(Relaxed)); }
    log::info!("settings71 tw reads [{tag}]:{line}");
}

/// settings71: STILWATER_TW70_AT="t:key=v;t:F12;t:unfocus;t:reads;t:subs=0;t:maprot=0;t:showhud=0" on the SR2 game clock
/// (unpaused SR2 seconds since the first walk frame): change rows mid-run for A/B shots in one job.
fn qa71_tick(dt: f32) {
    static SPEC: OnceLock<Vec<(f32, String)>> = OnceLock::new();
    static T: AtomicU32 = AtomicU32::new(0);
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let spec = SPEC.get_or_init(|| {
        let mut v: Vec<(f32, String)> = std::env::var("STILWATER_TW70_AT").unwrap_or_default().split([';', ' '])
            .filter_map(|it| { let (t, w) = it.trim().split_once(':')?; Some((t.trim().parse().ok()?, w.trim().to_string())) }).collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    });
    if spec.is_empty() { return; }
    let t = f32::from_bits(T.load(Relaxed)) + dt.clamp(0.0, 0.25);
    T.store(t.to_bits(), Relaxed);
    let mut n = NEXT.load(Relaxed) as usize;
    while let Some((at, what)) = spec.get(n) && *at <= t {
        n += 1;
        let o = OPT71.load(Relaxed);
        match what.as_str() {
            "F12" => crate::fps70::request_shot(),
            "unfocus" => QA_UNFOCUS71.store(true, Relaxed),
            "reads" => log_reads71(&format!("{t:.1}s")),
            w => match w.split_once('=') {
                Some(("subs", v)) => OPT71.store(if v == "0" { o & !1 } else { o | 1 }, Relaxed),
                Some(("maprot", v)) => OPT71.store(if v == "0" { o & !2 } else { o | 2 }, Relaxed),
                Some(("showhud", v)) => OPT71.store(if v == "0" { o & !4 } else { o | 4 }, Relaxed),
                Some(("hurt88", v)) => { if let (Ok(k), Some(m)) = (v.trim().parse::<f32>(), crate::sr2_combat::max_health(crate::sr2_combat::PLAYER)) { crate::sr2_combat::set_health(crate::sr2_combat::PLAYER, k * m + 0.01); crate::sr2_combat::damage66(crate::sr2_combat::PLAYER, 0.01, "qa88"); log::info!("hud88 QA: player hp -> {:.0} of {m:.0}", k * m); } } // hud88: QA low health (regen wait restarts)
                Some(("size", v)) => { if let Some((a, b)) = v.split_once('x') && let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) { QA_SIZE88.store(((a as u64) << 32) | b as u64, Relaxed); } } // hud88: QA mid-game window resize
                Some((k, v)) => { if index(k.trim()).is_none() { log::warn!("settings71 QA: unknown row {k}"); } else if let Ok(x) = v.trim().parse::<f32>() { set_key(k.trim(), x); } }
                None => log::warn!("settings71 QA: bad item {w}"),
            },
        }
        log::info!("settings71 QA t {t:.1}: {what}");
    }
    NEXT.store(n as u32, Relaxed);
}

/// settings71: reticle rows on the gun crosshair quads `out[from..]` (sr2_gun70::draw70 output: 4 cross bars around the
/// screen centre + the ammo text far right). Show / style / size / colour; Show HUD off and HUD Opacity apply too.
pub fn reticle_post(out: &mut Vec<sr_ui::UiQuad>, from: usize, w: f32, h: f32) {
    if from >= out.len() { return; }
    if !(b("hud_show") && show_hud71()) { out.truncate(from); return; }
    let (cx, cy) = (w * 0.5, h * 0.5);
    let near = |q: &sr_ui::UiQuad| q.texture.is_none() && (q.pos[0] + q.size[0] * 0.5 - cx).abs() < h * 0.1 && (q.pos[1] + q.size[1] * 0.5 - cy).abs() < h * 0.1;
    let a = f("hud_alpha");
    let show = b("reticle_show");
    let (style, size) = (i("reticle_style"), f("reticle_size"));
    let col = RETICLE_RGB71[i("reticle_col").min(RETICLE_RGB71.len() - 1)];
    let mut k = from;
    let mut n_cross = 0;
    let mut gap = 0.0f32;
    while k < out.len() {
        if near(&out[k]) {
            let q = &out[k];
            gap = gap.max((q.pos[0] + q.size[0] * 0.5 - cx).abs().max((q.pos[1] + q.size[1] * 0.5 - cy).abs()));
            n_cross += 1;
            if !show || style >= 2 { out.remove(k); continue; }
            let q = &mut out[k];
            let [qx, qy] = [q.pos[0] + q.size[0] * 0.5 - cx, q.pos[1] + q.size[1] * 0.5 - cy];
            q.size = [q.size[0] * size, q.size[1] * size];
            q.pos = [cx + qx * size - q.size[0] * 0.5, cy + qy * size - q.size[1] * 0.5];
            q.colour = [col[0], col[1], col[2], q.colour[3] * a];
        } else {
            out[k].colour[3] *= a;
        }
        k += 1;
    }
    if !show || n_cross == 0 { return; }
    let k1 = (h / 1080.0).max(0.5) * size;
    let c = [col[0], col[1], col[2], 0.9 * a];
    let dot = |out: &mut Vec<sr_ui::UiQuad>, x: f32, y: f32, d: f32| out.push(sr_ui::UiQuad::solid(x - d * 0.5, y - d * 0.5, d, d, c));
    if style == 1 || style == 2 { dot(out, cx, cy, 3.0 * k1); }
    if style == 3 { // ring of 20 dots at the spread gap (grows with the spread like the cross) + centre dot
        let r = gap.max(10.0 * k1 / size) * size;
        for s in 0..20 { let an = s as f32 / 20.0 * std::f32::consts::TAU; dot(out, cx + an.cos() * r, cy + an.sin() * r, 2.0 * k1); }
        dot(out, cx, cy, 2.0 * k1);
    }
}

/// settings71: Show HUD (Advanced) and Display > Show HUD both on.
pub fn hud_on71() -> bool { b("hud_show") && show_hud71() }

/// settings71: SR2 radar range in metres (Minimap Zoom row).
pub fn radar_range71(base_m: f32) -> f32 { base_m / f("minimap_zoom").clamp(0.25, 4.0) }

// ---------------------------------------------------------------------------
// HUD post (SR2 retail HUD quads): show / opacity / scale towards the screen corner.
// ---------------------------------------------------------------------------

/// settings70: apply Show HUD / HUD Opacity / HUD Scale to the HUD quads `out[from..]`.
pub fn hud_post(out: &mut Vec<sr_ui::UiQuad>, from: usize, w: f32, h: f32) {
    if from >= out.len() { return; }
    if !b("hud_show") || !show_hud71() { out.truncate(from); return; } // settings71: + Display > Show HUD
    let (a, s) = (f("hud_alpha"), f("hud_scale"));
    if (a - 1.0).abs() < 1e-3 && (s - 1.0).abs() < 1e-3 { return; }
    for q in &mut out[from..] {
        q.colour[3] *= a;
        if (s - 1.0).abs() >= 1e-3 {
            // anchor = the screen corner / edge centre of the 3x3 cell the quad's centre is in
            let [cx, cy] = [q.pos[0] + q.size[0] * 0.5, q.pos[1] + q.size[1] * 0.5];
            let ax = if cx < w / 3.0 { 0.0 } else if cx > w * 2.0 / 3.0 { w } else { w * 0.5 };
            let ay = if cy < h / 3.0 { 0.0 } else if cy > h * 2.0 / 3.0 { h } else { h * 0.5 };
            q.pos = [ax + (q.pos[0] - ax) * s, ay + (q.pos[1] - ay) * s];
            q.size = [q.size[0] * s, q.size[1] * s];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tweak70_table_ok() {
        let mut keys = std::collections::HashSet::new();
        for r in ROWS {
            assert!(keys.insert(r.key), "duplicate key {}", r.key);
            assert!(!r.help.is_empty(), "row {} has no help", r.key);
            assert_eq!(clamp(r, r.def), r.def, "default out of range {}", r.key);
            if let Kind::Range(lo, hi, st, _) = r.kind { assert!(lo < hi && st > 0.0, "bad range {}", r.key); }
        }
        let i = index("fps_size").unwrap();
        assert!(adjust(i, 1));
        assert!(save_lines().contains("tw_fps_size=1.25"));
        assert!(parse_kv("tw_fps_size", "1"));
        assert_eq!(f("fps_size"), 1.0);
        assert!(!pages().is_empty());
    }
}
