// SPDX-License-Identifier: Apache-2.0
//! comp110 (SR1_ISSUES #11, s109 research + s110 build): the retail mission complete splash and the
//! UNLOCKED screens that follow it, each waiting for "Press (A) to continue.".
//!
//! VERIFIED retail data:
//! - Layout: user_interface.xtbl clusters 'SG Success' (cluster y-160 + 'Cash Cluster' y+75 from the
//!   720p centre; parts Team 0,-60 / Main Text 0,-20 / Sub Text 0,18 / Main Center BG 0,-80 /
//!   Main Left BG -185,-20 / Main Bottom BG 0,14 / Cash Only Text 0,78 / Value 0,108 / Left BG -55,95 /
//!   Award Center BG 0,120 / Continue Text 0,165 / BG 0,180 ...) and 'Unlockables' (cluster y-220;
//!   Title 0,0 / Title Left BG -135,-5 / Image 0,35 / Display 0,40 / Desc 0,20 / Award Left BG -150,60 /
//!   Continue 0,105 / BG 0,100).
//! - Animation: mission_success_script.xtbl ('Cash Only', 'Cash / Respect') and
//!   unlockable_interface_script.xtbl ('Normal'): start/duration ms, alpha, scale, jitter, scissor wipes.
//! - Art: hud_sheet_09/10 ui_comp_gang_* banners, hud_sheet_15 ui_comp_ornate_1/3/4/5/6 +
//!   ui_comp_starburst_1, unlock pictures lock-<name>.peg_xbox2 (pegfiles.vpp), gold px_giantvar2 /
//!   silver px_giantvar / px_giantout outline (creator10 art), px_thin body text.
//! - Strings: MISSION_SUCCESS_SUB_TEXT 'MISSION COMPLETED', SUCCESS_CASH_TEXT / SUCCESS_RESPECT_TEXT,
//!   UNLOCKABLE_TITLE_CAPS 'UNLOCKED', HUD_CONTINUE_TEXT 'Press %s to continue.', UNL_* (unlockables.xtbl).
//! - Unlock order: tss01_success() calls unlockable_unlock("00_city") then ("tss01").
//!
//! Matched by eye on the user's retail frames (SR1_ISSUES/retail_complete_*.png), GUESSED:
//! which ornament fills which BG slot, text sizes (cap heights measured off the frames), the
//! background darkness (retail script ramps 'bg' to 0.6 over an already dark frame; we use BG_ALPHA),
//! no grunge texture (not found in the retail sheets), cash count-up = linear.
//! STILWATER_COMP110=0 = the old plain-text end band (fixed 6 s).

use sr_ui::{Align, FontAtlas, Hud, UiQuad};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COMP110").as_deref() != Ok("0"))
}

/// cine122 (SR1 #94): back-to-back end screens keep the black backdrop (no fade to the world between them).
/// STILWATER_COMPBLACK122=0 = old (every screen fades its backdrop in from 0 over 350 ms).
pub fn compblack122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COMPBLACK122").as_deref() != Ok("0"))
}

/// fail113: the retail MISSION FAILED screen ('SG Failure') instead of the plain band. STILWATER_FAIL113=0 = old.
/// VERIFIED retail: user_interface.xtbl cluster 'SG Failure' (cluster y-100; Team 0,0 / Main Text 0,40 /
/// Sub Text 0,78 / Main Center BG 0,-20 / Main Left BG -200,35 / Main Bottom BG 0,69 / Help Text 0,135 /
/// Continue Text Solo 0,180) and mission_failure_script.xtbl 'Initial' (team 0-250 x3->1.1 + jitter 250,
/// centre bg wipe 250-1000, main text 500 x3->1.1 + jitter 750, side bg 1000-1500, sub text 1000 + jitter 1250,
/// bottom bg 1250-1750, help text 1750, continue text 2000). GUESSED: ornament per slot (as the success screen),
/// text sizes (as the success screen). Restart / Retry slots not used (no mission retry in the engine).
pub fn fail113_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_FAIL113").as_deref() != Ok("0"))
}

/// cine115 (USER #15): the splash freezes the world + the player's controls (app.rs freeze115), the backdrop is pitch
/// black (USER: retail = black, not dimmed; shot incoming_user_s115/03 showed the world through BG_ALPHA 0.99), and the
/// retail script's audio events play (see `audio115`). STILWATER_COMPFREEZE115=0 = old (world runs, dimmed, silent).
pub fn freeze115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_COMPFREEZE115").as_deref() != Ok("0"))
}

/// cine115: retail script audio events (VERIFIED start ms, mission_success_script.xtbl 'Cash / Respect' / 'Cash Only',
/// unlockable_interface_script.xtbl 'Normal', mission_failure_script.xtbl 'Initial': '<x> audio' actions). The cue each
/// event plays is chosen in the exe (not in any table): see cue115.
fn audio_events115(s: &Screen) -> &'static [(f32, &'static str)] {
    match s {
        Screen::Complete { respect, .. } if *respect != 0 => &[(0.0, "team"), (500.0, "main"), (1000.0, "sub"), (1800.0, "cash"), (3200.0, "respect"), (4300.0, "continue")],
        Screen::Complete { .. } => &[(0.0, "team"), (500.0, "main"), (1000.0, "sub"), (1700.0, "cash"), (2800.0, "continue")],
        Screen::Unlock { .. } => &[(0.0, "title"), (800.0, "item"), (1400.0, "continue")],
        Screen::Failed { .. } => &[(0.0, "team"), (500.0, "main"), (1000.0, "sub"), (1500.0, "continue")],
    }
}

/// cine115: the cue for a script audio event. VERIFIED cue names (retail SR1 'Other InMemory.xsb', job scene12 11502 cue
/// list): SYS_MISSION_SUCCESS_SWEEP_1/2/3, _CASH, _RESPECT, _CONTINUE, _UNLOCK; SYS_MISSION_FAIL_SWEEP_1/2/3, _CONTINUE;
/// SYS_UNLOCK_GENERAL. The event -> cue pairing is by name (cash audio -> _CASH, continue audio -> _CONTINUE, the three
/// sweeps -> team / main / sub in order; unlock title -> _UNLOCK, item -> SYS_UNLOCK_GENERAL) = GUESSED (exe-side).
fn cue115(s: &Screen, ev: &str) -> Option<&'static str> {
    let fail = matches!(s, Screen::Failed { .. });
    Some(match (fail, ev) {
        (true, "team") => "SYS_MISSION_FAIL_SWEEP_1",
        (true, "main") => "SYS_MISSION_FAIL_SWEEP_2",
        (true, "sub") => "SYS_MISSION_FAIL_SWEEP_3",
        (true, "continue") => "SYS_MISSION_FAIL_CONTINUE",
        (false, "team") => "SYS_MISSION_SUCCESS_SWEEP_1",
        (false, "main") => "SYS_MISSION_SUCCESS_SWEEP_2",
        (false, "sub") => "SYS_MISSION_SUCCESS_SWEEP_3",
        (false, "cash") => "SYS_MISSION_SUCCESS_CASH",
        (false, "respect") => "SYS_MISSION_SUCCESS_RESPECT",
        (false, "continue") => "SYS_MISSION_SUCCESS_CONTINUE",
        (false, "title") => "SYS_MISSION_SUCCESS_UNLOCK",
        (false, "item") => "SYS_UNLOCK_GENERAL",
        _ => return None,
    })
}

/// cine115: play the script audio events whose start lies in (prev, now] seconds of this screen.
pub fn audio115(s: &Screen, prev: f32, now: f32) {
    if !freeze115_on() { return; }
    for (ms, ev) in audio_events115(s) {
        let t = ms / 1000.0;
        if (prev < t || (t == 0.0 && prev <= 0.0)) && now >= t && !(t == 0.0 && prev > 0.0) {
            if let Some(c) = cue115(s, ev) { if !c.is_empty() { crate::sfx::play_ui(c); log::info!("comp115: {ev} audio at {:.2} s -> {c}", now); } }
        }
    }
}

/// cine115: A / Enter pressed on a screen (retail menu accept).
pub fn audio115_continue() {
    if freeze115_on() && !CUE115_ACCEPT.is_empty() { crate::sfx::play_ui(CUE115_ACCEPT); log::info!("comp115: continue -> {CUE115_ACCEPT}"); }
}

/// GUESSED: final darkness of the full-screen backdrop (retail 'bg' alpha 0.6 in gamma space over an
/// already dark frame reads near black; our overlay blends in linear space, so 0.88 still showed the world).
// cine115: A / Enter on the splash = the retail menu accept cue (GUESSED: no dedicated cue in the SR1 banks).
const CUE115_ACCEPT: &str = "SYS_MENU_SELECT";

const BG_ALPHA: f32 = 0.99; // s110 shots: 0.97 still showed the radar + lit world

/// One screen of the end sequence, ready to draw (strings resolved by the mission).
#[derive(Clone, Debug)]
pub enum Screen {
    Complete {
        /// hud_sheet cell of the gang banner.
        gang: &'static str,
        /// Mission name (drawn in caps, gold).
        name: String,
        /// 'MISSION COMPLETED'.
        title: String,
        cash_label: String,
        respect_label: String,
        cash: i64,
        respect: i64,
    },
    /// fail113: retail 'SG Failure'.
    Failed {
        gang: &'static str,
        /// Mission name (gold).
        name: String,
        /// 'MISSION FAILED' (silver).
        title: String,
        /// The failure reason (retail help text, e.g. "You died."); empty = none.
        help: String,
    },
    Unlock {
        title: String,
        name: String,
        desc: String,
        /// Overlay texture key of the picture (see `prepare`), e.g. `comp110_lock-misc_homies1`.
        image: String,
    },
}

/// What the HUD draws this frame.
#[derive(Clone, Debug)]
pub struct View {
    pub screen: Screen,
    /// Seconds since this screen appeared.
    pub t: f32,
    /// 'Press %s to continue.'
    pub continue_text: String,
}

/// Seconds after which the continue prompt is up and A / Enter moves on (script 'continue text' start).
pub fn continue_at(s: &Screen) -> f32 {
    match s {
        Screen::Complete { respect, .. } if *respect != 0 => 4.5,
        Screen::Complete { .. } => 2.8,
        Screen::Unlock { .. } => 1.6,
        Screen::Failed { .. } => 2.0, // fail113: mission_failure_script 'continue text' at 2000 ms
    }
}

/// The gang banner cell for a mission name (tss -> Saints, lc / vk / wr by prefix).
pub fn gang_of(mission: &str) -> &'static str {
    let m = mission.to_ascii_lowercase();
    if m.starts_with("lc") {
        "ui_comp_gang_lc"
    } else if m.starts_with("vk") {
        "ui_comp_gang_vk"
    } else if m.starts_with("wr") {
        "ui_comp_gang_wr"
    } else {
        "ui_comp_gang_3ss"
    }
}

/// (DisplayName key, Description key, picture) of a retail unlockable name.
pub fn unlockable(name: &str) -> Option<(&'static str, &'static str, &'static str)> {
    UNLOCKABLES.iter().find(|u| u.0.eq_ignore_ascii_case(name)).map(|u| (u.1, u.2, u.3))
}

pub fn image_key(img: &str) -> String {
    format!("comp110_{}", img.to_ascii_lowercase())
}

thread_local! {
    static ASSETS: std::cell::RefCell<Option<std::sync::Arc<crate::assets::Assets>>> = const { std::cell::RefCell::new(None) };
}

/// Keep the asset set for lazy unlock-picture loads (called once at startup, next to the HUD load).
pub fn set_assets(a: std::sync::Arc<crate::assets::Assets>) {
    ASSETS.with(|x| *x.borrow_mut() = Some(a));
}

/// Upload the unlock pictures the current view needs (once each). Call before drawing the HUD.
pub fn prepare(renderer: &mut sr_render::Renderer, view: Option<&View>) {
    use std::sync::Mutex;
    static DONE: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let Some(View { screen: Screen::Unlock { image, .. }, .. }) = view else { return };
    let Some(assets) = ASSETS.with(|x| x.borrow().clone()) else { return };
    let Ok(mut done) = DONE.lock() else { return };
    if done.iter().any(|d| d == image) {
        return;
    }
    done.push(image.clone());
    let img = image.trim_start_matches("comp110_");
    let peg = format!("{img}.peg_xbox2");
    let tex = assets.texture(&format!("{img}.tga"), std::slice::from_ref(&peg)).or_else(|| assets.texture(img, std::slice::from_ref(&peg)));
    match tex {
        Some(mut t) => {
            log::info!("comp110: unlock picture {img} {}x{}", t.width, t.height);
            t.name = image.clone();
            renderer.upload_overlay_texture(&t);
        }
        None => log::warn!("comp110: unlock picture {img} ({peg}) not found"),
    }
}

// ---------------------------------------------------------------- art cells [x, y, w, h] (bitmap_sheets.xtbl)

const S09: (&str, f32, f32) = ("hud_sheet_09.tga", 512.0, 512.0);
const S10: (&str, f32, f32) = ("hud_sheet_10.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const ORNATE_1: [f32; 4] = [0.0, 152.0, 230.0, 81.0];
const ORNATE_3: [f32; 4] = [515.0, 152.0, 180.0, 58.0];
const ORNATE_4: [f32; 4] = [212.0, 232.0, 249.0, 123.0];
const ORNATE_5: [f32; 4] = [0.0, 233.0, 212.0, 150.0];
const ORNATE_6: [f32; 4] = [230.0, 152.0, 285.0, 78.0];
const STARBURST: [f32; 4] = [463.0, 232.0, 208.0, 208.0];

fn gang_cell(gang: &str) -> ((&'static str, f32, f32), [f32; 4]) {
    match gang {
        "ui_comp_gang_lc" => (S09, [0.0, 432.0, 288.0, 48.0]),
        "ui_comp_gang_vk" => (S10, [0.0, 416.0, 221.0, 48.0]),
        "ui_comp_gang_wr" => (S10, [0.0, 464.0, 353.0, 48.0]),
        _ => (S09, [0.0, 384.0, 384.0, 48.0]),
    }
}

// ---------------------------------------------------------------- animation helpers (ms, retail scripts)

fn ramp(t: f32, start: f32, dur: f32) -> f32 {
    if t < start {
        0.0
    } else if dur <= 0.0 {
        1.0
    } else {
        ((t - start) / dur).min(1.0)
    }
}

fn lerp(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

/// Retail 'Jitter' (size px): a shake that dies out over the action (GUESSED shape).
fn jitter(t: f32, start: f32, dur: f32, size: f32, seed: f32) -> (f32, f32) {
    if t < start || t > start + dur {
        return (0.0, 0.0);
    }
    let k = 1.0 - ramp(t, start, dur);
    let n = (t * 0.06).floor() + seed * 17.0;
    let h = |x: f32| ((x * 12.9898).sin() * 43_758.547).fract() * 2.0 - 1.0;
    (h(n) * size * 0.5 * k, h(n + 7.3) * size * 0.5 * k)
}

/// Sprite with a scissor (fractions clipped from the left / right edge of the final rect) and optional
/// horizontal / vertical mirror. `cx`, `cy` centre, `w`, `h` size in screen px.
#[allow(clippy::too_many_arguments)]
fn cell(q: &mut Vec<UiQuad>, sheet: (&str, f32, f32), r: [f32; 4], cx: f32, cy: f32, w: f32, h: f32, clip_l: f32, clip_r: f32, flip_x: bool, flip_y: bool, a: f32) {
    let (l, rr) = (clip_l.clamp(0.0, 1.0), clip_r.clamp(0.0, 1.0));
    if a <= 0.001 || l + rr >= 1.0 {
        return;
    }
    let (u0, v0, u1, v1) = (r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2);
    let (u0, u1) = if flip_x { (u1, u0) } else { (u0, u1) };
    let (v0, v1) = if flip_y { (v1, v0) } else { (v0, v1) };
    let x0 = cx - w * 0.5;
    let mut s = UiQuad::solid(x0 + w * l, cy - h * 0.5, w * (1.0 - l - rr), h, [1.0, 1.0, 1.0, a]);
    s.texture = Some(sheet.0.to_owned());
    s.uv = sr_ui::rect_uv([lerp(u0, u1, l), v0, lerp(u0, u1, 1.0 - rr), v1]);
    q.push(s);
}

/// Mirrored pair round the centre column: the left piece as stored at `cx - dx`, the right piece
/// flipped at `cx + dx`. `reveal` 0..1 wipes each piece open from the centre outwards.
#[allow(clippy::too_many_arguments)]
fn pair(q: &mut Vec<UiQuad>, sheet: (&str, f32, f32), r: [f32; 4], cx: f32, dx: f32, cy: f32, scale: f32, reveal: f32, a: f32) {
    let (w, h) = (r[2] * scale, r[3] * scale);
    let hide = 1.0 - reveal;
    cell(q, sheet, r, cx - dx, cy, w, h, hide, 0.0, false, false, a);
    cell(q, sheet, r, cx + dx, cy, w, h, 0.0, hide, true, false, a);
}

/// Retail giant caps (gold px_giantvar2 / silver px_giantvar over px_giantout), centred.
/// `cap` = capital height in screen px.
fn giant(q: &mut Vec<UiQuad>, t: &str, gold: bool, cx: f32, cy: f32, cap: f32, a: f32, fallback: Option<&FontAtlas>) {
    if a <= 0.001 || cap <= 0.5 {
        return;
    }
    let t = t.to_uppercase();
    let art = crate::creator::ui_art();
    let face = art.and_then(|x| if gold { x.gold.as_ref() } else { x.silver.as_ref() });
    match face {
        Some(g) => {
            let gc = g.font.height().max(1) as f32;
            let px = cap / 0.62; // creator10 cap/cell ratio of the giant fonts (GUESSED there, matches the frames)
            let tw = g.font.measure(&t) * px / gc;
            let (x, y) = (cx - tw * 0.5, cy - px * 0.52);
            if let Some(o) = art.and_then(|x| x.outline.as_ref()) {
                sr_ui::text(q, o, &t, x, y, px, [1.0, 1.0, 1.0, 0.9 * a], Align::Left);
            }
            sr_ui::text(q, g, &t, x, y, px, [1.0, 1.0, 1.0, a], Align::Left);
        }
        None => {
            if let Some(f) = fallback {
                let px = cap / 0.7;
                let c = if gold { [0.98, 0.78, 0.22, a] } else { [0.8, 0.8, 0.8, a] };
                let tw = f.font.measure(&t) * px / f.font.height().max(1) as f32;
                sr_ui::text(q, f, &t, cx - tw * 0.5, cy - px * 0.5, px, c, Align::Left);
            }
        }
    }
}

/// px_thin body text with the objective-line shadow; `%s` / `<btn ...>` become button glyphs.
/// Returns the line centres used (after wrapping to `max_w`).
fn body(q: &mut Vec<UiQuad>, f: &FontAtlas, text: &str, cx: f32, cy: f32, px: f32, max_w: f32, line_h: f32, a: f32) -> Vec<f32> {
    use crate::input_device::{Act, Glyph, PadBtn};
    // Tokenise: words + glyph tokens.
    enum Tok {
        Word(String),
        Glyph(Glyph),
    }
    let mut toks = Vec::new();
    let mut rest = text.replace("\\n", " ");
    // strip <img ...> (retail inline map icons; not drawn here)
    while let Some(i) = rest.find("<img") {
        let j = rest[i..].find('>').map(|j| i + j + 1).unwrap_or(rest.len());
        rest.replace_range(i..j, "");
    }
    let rest = rest.replace("<btn ", "<btn_");
    for w in rest.split_whitespace() {
        let mut w = w.to_owned();
        loop {
            let (pos, len, g) = if let Some(i) = w.find("%s") {
                (i, 2, crate::input_device::glyph(Act::Accept))
            } else if let Some(i) = w.find("<btn") {
                let j = w[i..].find('>').map(|j| j + 1).unwrap_or(w.len() - i);
                let name = w[i + 4..i + j].trim_end_matches('>').trim_start_matches('_').trim().to_ascii_lowercase();
                let g = match name.as_str() {
                    "recruit" => {
                        if crate::input_device::using_pad() { Glyph::Pad(PadBtn::DPad) } else { Glyph::Key("Y") }
                    }
                    "action" => crate::input_device::glyph(Act::Interact),
                    _ => crate::input_device::glyph(Act::Accept),
                };
                (i, j, g)
            } else {
                break;
            };
            if pos > 0 {
                toks.push(Tok::Word(w[..pos].to_owned()));
            }
            toks.push(Tok::Glyph(g));
            w = w[pos + len..].to_owned();
        }
        if !w.is_empty() {
            toks.push(Tok::Word(w));
        }
        toks.push(Tok::Word(" ".into()));
    }
    let gh = px * 1.15;
    let tw = |t: &Tok| match t {
        Tok::Word(s) => f.font.measure(s) * px / f.font.height().max(1) as f32,
        Tok::Glyph(g) => crate::input_device::glyph_w(f, *g, gh) + px * 0.1,
    };
    // Wrap.
    let mut lines: Vec<Vec<&Tok>> = vec![Vec::new()];
    let mut lw = 0.0;
    for t in &toks {
        let w = tw(t);
        let space = matches!(t, Tok::Word(s) if s == " ");
        if !space && lw + w > max_w && !lines.last().unwrap().is_empty() {
            while lines.last().is_some_and(|l| l.last().is_some_and(|x| matches!(x, Tok::Word(s) if s == " "))) {
                lines.last_mut().unwrap().pop();
            }
            lines.push(Vec::new());
            lw = 0.0;
        }
        if space && lines.last().unwrap().is_empty() {
            continue;
        }
        lines.last_mut().unwrap().push(t);
        lw += w;
    }
    let mut ys = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let mut l = l.clone();
        while l.last().is_some_and(|x| matches!(x, Tok::Word(s) if s == " ")) {
            l.pop();
        }
        if l.is_empty() {
            continue;
        }
        let y = cy + line_h * i as f32;
        ys.push(y);
        let total: f32 = l.iter().map(|t| tw(t)).sum();
        let mut x = cx - total * 0.5;
        for t in l {
            match t {
                Tok::Word(s) => {
                    let top = y - px * 0.5;
                    let o = (px * 0.07).max(1.0);
                    for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (o, o)] {
                        sr_ui::text(q, f, s, x + dx, top + dy, px, [0.0, 0.0, 0.0, 0.55 * a], Align::Left);
                    }
                    sr_ui::text(q, f, s, x, top, px, [1.0, 1.0, 1.0, a], Align::Left);
                }
                Tok::Glyph(g) => {
                    if a > 0.05 {
                        crate::input_device::draw_glyph(q, f, *g, x + px * 0.05, y, gh, true);
                    }
                }
            }
            x += tw(t);
        }
    }
    ys
}

fn money(v: i64) -> String {
    let s = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    format!("{}${out}", if v < 0 { "-" } else { "" })
}

// ---------------------------------------------------------------- drawing

/// Draw the current end screen over everything (call last in the mission HUD).
pub fn quads(hud: &Hud, v: &View, w: f32, h: f32, out: &mut Vec<UiQuad>) {
    let s = h / 720.0;
    let cx = w * 0.5;
    let t = v.t * 1000.0;
    let fb = super::hud::objective_font(hud);
    let mut fg: Vec<UiQuad> = Vec::new(); // text, banner, picture: over the ornaments
    // bg
    let bg_a = if freeze115_on() { 1.0 } else { BG_ALPHA }; // cine115 #15: pitch black (USER: retail is black, not dimmed)
    // cine122 #94: an UNLOCKED screen always follows MISSION COMPLETED (or another UNLOCKED) - the black backdrop stays
    // up (retail: one continuous black until the last screen closes), only the first screen fades it in. =0 old.
    let bg_k = if compblack122_on() && matches!(v.screen, Screen::Unlock { .. }) { 1.0 } else { ramp(t, 0.0, 350.0) };
    out.push(UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, bg_a * bg_k]));
    let centre_reveal = |start: f32, dur: f32| ramp(t, start, dur);
    match &v.screen {
        Screen::Complete { gang, name, title, cash_label, respect_label, cash, respect } => {
            let both = *respect != 0;
            let cy = 360.0 - 160.0 + 75.0; // SG Success cluster + Cash (Respect) Cluster
            let y = |dy: f32| (cy + dy) * s;
            let x = |dx: f32| cx + dx * s;
            // main center bg (ornate_1, top flourish), wiped open from the middle
            let k = centre_reveal(250.0, 750.0);
            cell(out, S15, ORNATE_1, x(0.0), y(-80.0), ORNATE_1[2] * s * 1.12, ORNATE_1[3] * s * 1.12, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, if t >= 250.0 { 1.0 } else { 0.0 });
            // main side bg (ornate_5 + mirror)
            if t >= 1000.0 {
                pair(out, S15, ORNATE_5, x(0.0), 185.0 * s, y(-20.0), s, ramp(t, 1000.0, 400.0), 1.0);
            }
            // main bottom bg (ornate_6)
            let k = centre_reveal(1000.0, 300.0);
            if t >= 1000.0 {
                cell(out, S15, ORNATE_6, x(0.0), y(14.0), ORNATE_6[2] * s, ORNATE_6[3] * s, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            // team banner
            let (sheet, r) = gang_cell(gang);
            let ts = lerp(3.0, if both { 1.1 } else { 1.0 }, ramp(t, 0.0, 250.0)) * 0.94;
            let (jx, jy) = jitter(t, 250.0, 250.0, 8.0, 1.0);
            cell(&mut fg, sheet, r, x(0.0) + jx * s, y(-60.0) + jy * s, r[2] * ts * s, r[3] * ts * s, 0.0, 0.0, false, false, ramp(t, 0.0, 250.0));
            // main text = mission name (gold), sub text = MISSION COMPLETED (silver)
            let end = if both { 1.1 } else { 1.25 };
            let ms = lerp(3.0, end, ramp(t, 500.0, 250.0));
            let (jx, jy) = jitter(t, 750.0, 250.0, 8.0, 2.0);
            giant(&mut fg, name, true, x(0.0) + jx * s, y(-20.0) + jy * s, 24.8 * ms * s, ramp(t, 500.0, 250.0), fb);
            let ss = lerp(3.0, end, ramp(t, 1000.0, 250.0));
            let (jx, jy) = jitter(t, 1250.0, 250.0, 8.0, 3.0);
            giant(&mut fg, title, false, x(0.0) + jx * s, y(18.0) + jy * s, 28.8 * ss * s, ramp(t, 1000.0, 250.0), fb);
            // rewards
            let count = |v: i64, start: f32| (v as f32 * ramp(t, start, 1000.0)).round() as i64;
            if both {
                giant(&mut fg, cash_label, false, x(-100.0), y(80.0), 24.0 * 0.75 * s, ramp(t, 1750.0, 250.0), fb);
                if t >= 2000.0 {
                    giant(&mut fg, &money(count(*cash, 2000.0)), false, x(-100.0), y(110.0), 24.0 * s, 1.0, fb);
                }
                giant(&mut fg, respect_label, false, x(85.0), y(80.0), 24.0 * 0.75 * s, ramp(t, 3000.0, 250.0), fb);
                if t >= 3250.0 {
                    giant(&mut fg, &count(*respect, 3250.0).to_string(), false, x(85.0), y(110.0), 24.0 * s, 1.0, fb);
                }
                if t >= 4000.0 {
                    pair(out, S15, ORNATE_5, x(0.0), 150.0 * s, y(93.0), 0.5 * s, ramp(t, 4000.0, 250.0), 1.0);
                }
            } else {
                giant(&mut fg, cash_label, false, x(0.0), y(78.0), 24.0 * 0.75 * s, ramp(t, 1750.0, 250.0), fb);
                if t >= 2000.0 {
                    giant(&mut fg, &money(count(*cash, 2000.0)), false, x(0.0), y(108.0), 24.0 * s, 1.0, fb);
                    let k = ramp(t, 2000.0, 250.0);
                    cell(out, S15, ORNATE_1, x(0.0), y(120.0), ORNATE_1[2] * 0.5 * s, ORNATE_1[3] * 0.5 * s, 0.0, 1.0 - k, false, true, 1.0);
                    pair(out, S15, ORNATE_5, x(0.0), 55.0 * s, y(95.0), 0.5 * s, k, 1.0);
                }
            }
            // continue
            let (c0, extra) = if both { (4500.0, 0.0) } else { (2800.0, 0.0) };
            if let Some(f) = fb {
                body(&mut fg, f, &v.continue_text, x(0.0), y(165.0 + extra + 16.0), 23.0 * s, 600.0 * s, 28.0 * s, ramp(t, c0, 250.0));
            }
            let k = centre_reveal(c0 + 100.0, 250.0);
            if t >= c0 + 100.0 {
                cell(out, S15, ORNATE_3, x(0.0), y(165.0 + extra + 16.0 + 14.0), ORNATE_3[2] * s, ORNATE_3[3] * s, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
        }
        Screen::Failed { gang, name, title, help } => {
            // fail113: 'SG Failure' cluster, timing mission_failure_script.xtbl 'Initial'
            let cy = 360.0 - 100.0;
            let y = |dy: f32| (cy + dy) * s;
            let x = |dx: f32| cx + dx * s;
            // main center bg (ornate_1), wiped open from the middle 250-1000
            let k = centre_reveal(250.0, 750.0);
            if t >= 250.0 {
                cell(out, S15, ORNATE_1, x(0.0), y(-20.0), ORNATE_1[2] * s * 1.12, ORNATE_1[3] * s * 1.12, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            // main side bg (ornate_5 + mirror, Main Left BG -200,35) 1000-1500
            if t >= 1000.0 {
                pair(out, S15, ORNATE_5, x(0.0), 200.0 * s, y(35.0), s, ramp(t, 1000.0, 500.0), 1.0);
            }
            // main bottom bg (ornate_6) 1250-1750
            if t >= 1250.0 {
                let k = centre_reveal(1250.0, 500.0);
                cell(out, S15, ORNATE_6, x(0.0), y(69.0), ORNATE_6[2] * s, ORNATE_6[3] * s, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
            // team banner: scale 3 -> 1.1 over 0-250, jitter 250-500
            let (sheet, r) = gang_cell(gang);
            let ts = lerp(3.0, 1.1, ramp(t, 0.0, 250.0)) * 0.94;
            let (jx, jy) = jitter(t, 250.0, 250.0, 8.0, 6.0);
            cell(&mut fg, sheet, r, x(0.0) + jx * s, y(0.0) + jy * s, r[2] * ts * s, r[3] * ts * s, 0.0, 0.0, false, false, ramp(t, 0.0, 250.0));
            // main text = mission name (gold) 500, sub text = MISSION FAILED (silver) 1000
            let ms = lerp(3.0, 1.1, ramp(t, 500.0, 250.0));
            let (jx, jy) = jitter(t, 750.0, 250.0, 8.0, 7.0);
            giant(&mut fg, name, true, x(0.0) + jx * s, y(40.0) + jy * s, 24.8 * ms * s, ramp(t, 500.0, 250.0), fb);
            let ss = lerp(3.0, 1.1, ramp(t, 1000.0, 250.0));
            let (jx, jy) = jitter(t, 1250.0, 250.0, 8.0, 8.0);
            giant(&mut fg, title, false, x(0.0) + jx * s, y(78.0) + jy * s, 28.8 * ss * s, ramp(t, 1000.0, 250.0), fb);
            if let Some(f) = fb {
                if !help.is_empty() {
                    body(&mut fg, f, help, x(0.0), y(135.0), 25.0 * 0.9 * s, 600.0 * s, 30.0 * s, ramp(t, 1750.0, 250.0));
                }
                body(&mut fg, f, &v.continue_text, x(0.0), y(180.0), 23.0 * s, 600.0 * s, 28.0 * s, ramp(t, 2000.0, 250.0));
            }
            let k = centre_reveal(2100.0, 250.0);
            if t >= 2100.0 {
                cell(out, S15, ORNATE_3, x(0.0), y(180.0 + 14.0), ORNATE_3[2] * s, ORNATE_3[3] * s, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 1.0);
            }
        }
        Screen::Unlock { title, name, desc, image } => {
            let cy = 360.0 - 220.0; // Unlockables cluster
            let y = |dy: f32| (cy + dy) * s;
            let x = |dx: f32| cx + dx * s;
            // title side bg (ornate_4 + mirror)
            if t >= 150.0 {
                pair(out, S15, ORNATE_4, x(0.0), 150.0 * s, y(-5.0), s, ramp(t, 150.0, 350.0), 1.0);
            }
            let ts = lerp(4.5, 1.5, ramp(t, 0.0, 250.0));
            let (jx, jy) = jitter(t, 250.0, 250.0, 8.0, 4.0);
            giant(&mut fg, title, true, x(jx), y(jy), 24.0 * ts * s, ramp(t, 0.0, 250.0), fb);
            // image + starburst (image top at Image y; 256 px picture)
            let img_cy = y(35.0) + 128.0 * s;
            if t >= 500.0 {
                let k = ramp(t, 500.0, 300.0);
                let half = STARBURST[2] * s * 1.25;
                let a = 0.9;
                for (fx, fy) in [(false, false), (true, false), (false, true), (true, true)] {
                    let qx = if fx { x(0.0) + half * 0.5 } else { x(0.0) - half * 0.5 };
                    let qy = if fy { img_cy + half * 0.5 } else { img_cy - half * 0.5 };
                    cell(out, S15, STARBURST, qx, qy, half * k.max(0.01), half * k.max(0.01), 0.0, 0.0, fx, fy, a * k);
                }
                let is = if t < 800.0 { lerp(0.0, 1.3, k) } else { lerp(1.3, 1.0, ramp(t, 800.0, 150.0)) };
                let sz = 256.0 * is * s;
                let mut pic = UiQuad::solid(x(0.0) - sz * 0.5, img_cy - sz * 0.5, sz, sz, [1.0, 1.0, 1.0, ramp(t, 500.0, 100.0)]);
                pic.texture = Some(image.clone());
                fg.push(pic);
            }
            // display text (silver), desc (body), award side bg
            let disp_y = y(35.0) + (256.0 + 32.0) * s;
            let ds = lerp(3.9, 1.3, ramp(t, 850.0, 250.0));
            let (jx, jy) = jitter(t, 1100.0, 250.0, 8.0, 5.0);
            giant(&mut fg, name, false, x(jx), disp_y + jy * s, 23.8 * ds * s, ramp(t, 850.0, 250.0), fb);
            if t >= 1100.0 {
                pair(out, S15, ORNATE_5, x(0.0), 175.0 * s, disp_y + 34.0 * s, s, ramp(t, 1100.0, 250.0), 1.0);
            }
            let mut last = disp_y + 47.0 * s;
            if let Some(f) = fb {
                let ys = body(&mut fg, f, desc, x(0.0), disp_y + 47.0 * s, 25.0 * 0.9 * s, 470.0 * s, 30.0 * s, ramp(t, 1100.0, 250.0));
                if let Some(l) = ys.last() {
                    last = *l;
                }
                body(&mut fg, f, &v.continue_text, x(0.0), last + 52.0 * s, 23.0 * s, 600.0 * s, 28.0 * s, ramp(t, 1600.0, 250.0));
            }
            let k = centre_reveal(1850.0, 250.0);
            if t >= 1850.0 {
                cell(out, S15, ORNATE_3, x(0.0), last + 52.0 * s + 14.0 * s, ORNATE_3[2] * s, ORNATE_3[3] * s, 0.5 * (1.0 - k), 0.5 * (1.0 - k), false, false, 0.85);
            }
        }
    }
    out.extend(fg);
}

include!("comp110_unlockables.rs");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comp110_tables() {
        assert_eq!(unlockable("00_city"), Some(("UNL_00_CITY", "UNL_DESC_00_CITY", "lock-misc_homies1")));
        assert_eq!(unlockable("tss01"), Some(("UNL_TSS01", "UNL_DESC_TSS01", "lock-homie_wheel")));
        assert_eq!(gang_of("tss01"), "ui_comp_gang_3ss");
        assert_eq!(gang_of("vk03"), "ui_comp_gang_vk");
        assert_eq!(money(1000), "$1,000");
        assert_eq!(money(200), "$200");
        assert_eq!(money(1_234_567), "$1,234,567");
    }
}
