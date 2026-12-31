// SPDX-License-Identifier: Apache-2.0
//! Mission overlay: objective line, help message, minimap blips (waypoint,
//! kill icons, mission start), the cutscene placeholder (black card, title,
//! subtitle), fades and the mission complete / failed screen. Texts come
//! resolved from the game's string table; the layout is ours.

use glam::Vec3;
use sr_ui::{Align, FontAtlas, Hud, HudState, UiQuad};

/// What the mission shows this frame (filled by `Mission::hud`).
#[derive(Clone, Debug, Default)]
pub struct MissionHud {
    pub objective: Option<String>,
    pub help: Option<String>,
    /// Engine positions.
    pub waypoint: Option<Vec3>,
    pub personal_waypoint: Option<Vec3>,
    pub gps_dots: std::sync::Arc<[Vec3]>,
    pub kill_icons: Vec<Vec3>,
    /// play130 MAPICON130: other script minimap icons (position, retail hud_sheet_03 bitmap e.g. map_act_location).
    pub map_icons130: Vec<(Vec3, String)>,
    pub start_icons: Vec<Vec3>,
    /// Black-screen alpha.
    pub fade: f32,
    /// Cutscene placeholder: (title, subtitle, fraction done).
    pub cutscene: Option<(String, String, f32)>,
    /// End screen: (title, subtitle, detail lines, alpha).
    pub end: Option<(String, String, Vec<String>, f32)>,
    /// Small prompt near the bottom (e.g. "Press E to start Crack Down").
    pub prompt: Option<String>,
    /// Distance to the waypoint (metres) shown under the objective.
    pub waypoint_dist: Option<f32>,
    /// front25: objective / help with the retail markup kept (`<purple>..</purple>`, `<img icon>`).
    pub objective_rich: Option<String>,
    pub help_rich: Option<String>,
    /// hud33: alpha of the objective / help line (retail help fades out at the end of its 7 s).
    /// None = fully shown (old behaviour).
    pub help_alpha: Option<f32>,
    /// mission34: hud_timer seconds left (drawn top centre, GUESSED placement).
    pub timer34: Option<f32>,
    /// mission35: retail hud bars that are on: (label, fraction). Drawn top centre under the timer (GUESSED look).
    pub bars35: Vec<(String, f32)>,
    /// dmg118: retail damage indicator (damage_indicator_on): (label text, bar fill 0..1).
    pub dmg118: Option<(String, f32)>,
    /// comp110: retail mission complete / UNLOCKED screen (replaces `end` when set).
    pub comp110: Option<super::comp110::View>,
    /// vk154 TAIL154 (#284): retail distance_display_on = two radar rings round the target: (position, close, far metres).
    pub tail154: Option<(Vec3, f32, f32)>,
    /// bowl162 (USER s162 "hud more in the top left corner"): bowling scorecard + POWER / AIM / HOOK meters, top-left.
    pub bowl162: Option<Bowl162>,
    /// hoop171 (USER s171 #310): basketball scorebug + shot meter.
    pub hoop171: Option<Hoop171View>,
    /// look174 (USER s174 #310 "make it sexy"): broadcast basketball HUD (replaces hoop171's when set).
    pub look174: Option<LookHud174>,
}

#[path = "../hoop171_hud.rs"]
mod hoop171_hud; // hoop171
pub use hoop171_hud::Hoop171View; // hoop171
#[path = "../hoop174_look_hud.rs"]
mod hoop174_look_hud; // look174
pub use hoop174_look_hud::{EvHud174, LookHud174, PlayerHud174, TeamHud174}; // look174

/// bowl162: what the bowling panel shows.
#[derive(Clone, Debug, Default)]
pub struct Bowl162 {
    /// e.g. "LANE 3"
    pub lane: String,
    /// marks per frame ("X", "/", "-", "7"), 10th frame up to 3
    pub marks: Vec<Vec<String>>,
    /// cumulative score per frame (None = waiting for bonus balls)
    pub scores: Vec<Option<u32>>,
    pub total: u32,
    /// frame being bowled (0..9), None = game over
    pub cur: Option<usize>,
    /// POWER 0..1, AIM -1..1, HOOK -1..1 (None = meters hidden, e.g. while the ball rolls)
    pub meters: Option<[f32; 3]>,
    pub best: u32,
}

/// vk154 TAIL154: retail 822EDC50 draws `map_other_radius` (bitmap_sheets.xtbl: hud_sheet_03 336,384 96x96) at
/// 2 x radius on the radar, RGBA 255,0,0,200 (exe VERIFIED). No scissor here: the sprite is cut in rows and each row is
/// clipped to the map disc.
fn tail_rings154(hud: &Hud, g: &sr_ui::MapGeom, (p, close, far): (Vec3, f32, f32), out: &mut Vec<UiQuad>) {
    const N: usize = 64;
    if !hud.has_texture("hud_sheet_03.tga") { return; }
    let [ox, oy] = g.offset(p.x, p.z);
    for (i, r) in [close, far].into_iter().enumerate() {
        if r <= 0.0 || (i == 1 && far == close) { continue; }
        let rp = r / g.m_per_px;
        let h = 2.0 * rp / N as f32;
        for row in 0..N {
            let y = oy - rp + row as f32 * h;
            let my = y + h * 0.5;
            if my.abs() >= g.r { continue; }
            let half = (g.r * g.r - my * my).sqrt(); // half width of the map disc on this row
            let (x0, x1) = ((ox - rp).max(-half), (ox + rp).min(half));
            if x1 <= x0 { continue; }
            let u = |x: f32| (336.0 + (x - ox + rp) / (2.0 * rp) * 96.0) / 512.0;
            let v = |k: usize| (384.0 + k as f32 / N as f32 * 96.0) / 512.0;
            let mut quad = UiQuad::solid(g.cx + x0, g.cy + y, x1 - x0, h, [1.0, 0.0, 0.0, 200.0 / 255.0]);
            quad.texture = Some("hud_sheet_03.tga".to_owned());
            quad.uv = [[u(x0), v(row)], [u(x1), v(row)], [u(x1), v(row + 1)], [u(x0), v(row + 1)]];
            out.push(quad);
        }
    }
}

/// hud33 (user s33 items 7 + 8): retail objective/help lifecycle + retail-style interaction prompt.
/// STILWATER_HUD33=0 = old (objective stuck on screen, debug-looking prompt).
pub fn hud33_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HUD33").as_deref() != Ok("0"))
}

/// hud33 (user s33 item 7): interaction prompt ("Press E to purchase weapons.") in the retail
/// help-message style: the same thin retail font (px_thin.vf3), white, dark drop shadow and size as
/// the objective/help line, one line under it (bottom centre). `{Interact}` tokens become the key /
/// button label. Font + style VERIFIED retail assets; exact slot below the objective GUESSED.
pub fn prompt33(out: &mut Vec<UiQuad>, hud: &Hud, text: &str, w: f32, h: f32) {
    let Some(f) = objective_font(hud) else { return };
    let s = h / 720.0;
    let px = OBJECTIVE_PX * s;
    let cy = h * OBJECTIVE_Y + px * 1.45;
    // `{Interact}` -> the device's key cap / pad button glyph (retail draws the button art inline).
    if let Some(i) = text.find('{')
        && let Some(j) = text[i..].find('}')
        && let Some(a) = crate::input_device::act_named(&text[i + 1..i + j])
    {
        let (pre, post) = (&text[..i], &text[i + j + 1..]);
        let g = crate::input_device::glyph(a);
        let gh = px * 1.1;
        let gw = crate::input_device::glyph_w(f, g, gh);
        let gap = px * 0.15;
        let total = width(f, pre, px) + gap + gw + gap + width(f, post, px);
        let mut x = w * 0.5 - total * 0.5;
        x = shadow_text33(out, f, pre, x, cy, px);
        x += gap;
        crate::input_device::draw_glyph(out, f, g, x, cy, gh, true);
        x += gw + gap;
        shadow_text33(out, f, post, x, cy, px);
        return;
    }
    let t = crate::input_device::plain(text);
    rich_line(out, hud, f, &t, w * 0.5, cy, px, 1.0);
}

/// hud33: one white text run with the objective-line drop shadow; returns the right edge.
fn shadow_text33(out: &mut Vec<UiQuad>, f: &FontAtlas, t: &str, x: f32, cy: f32, px: f32) -> f32 {
    let top = cy - px * 0.5;
    let o = (px * 0.07).max(1.0);
    for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (o, o)] {
        sr_ui::text(out, f, t, x + dx, top + dy, px, [0.0, 0.0, 0.0, 0.55], Align::Left);
    }
    sr_ui::text(out, f, t, x, top, px, [1.0; 4], Align::Left);
    x + width(f, t, px)
}

/// dmg118: draw the retail misc bar (see quads); `s` = height / 720.
fn dmg118_bar(out: &mut Vec<UiQuad>, hud: &Hud, label: &str, frac: f32, s: f32) {
    const T3: &str = "hud_sheet_03.tga";
    const FILL: sr_ui::Sprite = sr_ui::Sprite { texture: T3, px: [12, 482, 262, 9], atlas: [512, 512] };
    const HL: sr_ui::Sprite = sr_ui::Sprite { texture: T3, px: [0, 496, 288, 16], atlas: [512, 512] };
    let (cx, cy) = (55.0 * s, 50.0 * s);
    let (fx, fy, fw, fh) = (cx + 48.0 * s, cy + 53.0 * s, 262.0 * s, 9.0 * s);
    let frac = frac.clamp(0.0, 1.0);
    out.push(UiQuad::solid(fx - 2.0 * s, fy - 2.0 * s, fw + 4.0 * s, fh + 4.0 * s, [0.0, 0.0, 0.0, 0.6]));
    if hud.has_texture(T3) {
        if frac > 0.0 {
            let mut q = UiQuad::sprite(&FILL, fx, fy, fw * frac, fh, [1.0; 4]);
            let r = FILL.uv(); // crop the texture with the fill (not squashed)
            q.uv = sr_ui::rect_uv([r[0], r[1], r[0] + (r[2] - r[0]) * frac, r[3]]);
            out.push(q);
        }
        out.push(UiQuad::sprite(&HL, cx + 36.0 * s, cy + 51.0 * s, 288.0 * s, 16.0 * s, [1.0; 4]));
    } else if frac > 0.0 {
        out.push(UiQuad::solid(fx, fy, fw * frac, fh, [1.0; 4]));
    }
    if !label.is_empty() && let Some(f) = objective_font(hud) {
        let px = f.font.height().max(1) as f32 * 0.75 * s;
        shadow_text33(out, f, label, cx + 53.0 * s, cy + 29.0 * s + px * 0.5, px);
    }
}

fn frame162(out: &mut Vec<UiQuad>, x: f32, y: f32, w: f32, h: f32, t: f32, c: [f32; 4]) {
    out.push(UiQuad::solid(x, y, w, t, c));
    out.push(UiQuad::solid(x, y + h - t, w, t, c));
    out.push(UiQuad::solid(x, y, t, h, c));
    out.push(UiQuad::solid(x + w - t, y, t, h, c));
}

fn centred162(out: &mut Vec<UiQuad>, f: &FontAtlas, t: &str, cx: f32, cy: f32, px: f32, c: [f32; 4]) {
    let x = cx - width(f, t, px) * 0.5;
    let top = cy - px * 0.5;
    let o = (px * 0.07).max(1.0);
    sr_ui::text(out, f, t, x + o, top + o, px, [0.0, 0.0, 0.0, 0.6 * c[3]], Align::Left);
    sr_ui::text(out, f, t, x, top, px, c, Align::Left);
}

/// bowl162: the bowling scorecard + meters, top-left (GUESSED layout; the bar art = retail ui_bar_misc_fill / _hl of hud_sheet_03,
/// the same sprites as the retail 'Misc Bar' mission meter that SR1 draws in this corner).
fn bowl162_panel(out: &mut Vec<UiQuad>, hud: &Hud, b: &Bowl162, s: f32, margin: f32) {
    const T3: &str = "hud_sheet_03.tga";
    const FILL: sr_ui::Sprite = sr_ui::Sprite { texture: T3, px: [12, 482, 262, 9], atlas: [512, 512] };
    const HL: sr_ui::Sprite = sr_ui::Sprite { texture: T3, px: [0, 496, 288, 16], atlas: [512, 512] };
    let Some(f) = objective_font(hud) else { return };
    let gold = [1.0, 0.78, 0.15, 1.0];
    let white = [1.0; 4];
    let line = [1.0, 1.0, 1.0, 0.55];
    let (fw, fw10, tw) = (40.0 * s, 58.0 * s, 62.0 * s);
    let card_w = 9.0 * fw + fw10 + tw;
    let pad = 10.0 * s;
    let x0 = margin;
    let y0 = margin + 26.0 * s; // under the FPS counter
    let head = 24.0 * s;
    let card_h = 50.0 * s;
    let meters_h = if b.meters.is_some() { 3.0 * 24.0 * s + 6.0 * s } else { 0.0 };
    let pw = card_w + 2.0 * pad;
    let ph = pad + head + card_h + meters_h + pad;
    out.push(UiQuad::solid(x0, y0, pw, ph, [0.02, 0.02, 0.05, 0.62]));
    out.push(UiQuad::solid(x0, y0, pw, 3.0 * s, [0.75, 0.25, 0.85, 0.9])); // 80s purple trim
    // title row
    let ty = y0 + pad + head * 0.45;
    shadow_text33(out, f, "GUTTER BALL LANES", x0 + pad, ty, 17.0 * s);
    let right = format!("{}   BEST {}", b.lane, b.best);
    let rw = width(f, &right, 15.0 * s);
    sr_ui::text(out, f, &right, x0 + pw - pad - rw, ty - 7.5 * s, 15.0 * s, [0.85, 0.85, 0.9, 1.0], Align::Left);
    // scorecard
    let cy0 = y0 + pad + head;
    let half = card_h * 0.42;
    for k in 0..10 {
        let x = x0 + pad + k as f32 * fw;
        let w = if k == 9 { fw10 } else { fw };
        if b.cur == Some(k) {
            out.push(UiQuad::solid(x, cy0, w, card_h, [1.0, 0.78, 0.15, 0.22]));
        }
        frame162(out, x, cy0, w, card_h, (1.0 * s).max(1.0), line);
        let n = if k == 9 { 3 } else { 2 };
        let bw = fw * 0.34; // small ball boxes top-right, frame number top-left
        // ball boxes in the top right corner (classic sheet)
        for j in 0..n {
            let bx = x + w - (n - j) as f32 * bw;
            frame162(out, bx, cy0, bw, half, (1.0 * s).max(1.0), line);
            if let Some(mk) = b.marks.get(k).and_then(|m| m.get(j)) {
                let c = if mk == "X" || mk == "/" { gold } else { white };
                centred162(out, f, mk, bx + bw * 0.5, cy0 + half * 0.52, 13.0 * s, c);
            }
        }
        sr_ui::text(out, f, &format!("{}", k + 1), x + 3.0 * s, cy0 + 2.0 * s, 11.0 * s, [0.8, 0.8, 0.85, 0.8], Align::Left);
        if let Some(Some(sc)) = b.scores.get(k) {
            centred162(out, f, &sc.to_string(), x + w * 0.5, cy0 + half + (card_h - half) * 0.5, 17.0 * s, white);
        }
    }
    let tx = x0 + pad + 9.0 * fw + fw10;
    frame162(out, tx, cy0, tw, card_h, (1.5 * s).max(1.0), [1.0, 0.78, 0.15, 0.9]);
    sr_ui::text(out, f, "TOTAL", tx + 4.0 * s, cy0 + 2.0 * s, 11.0 * s, [1.0, 0.85, 0.4, 0.9], Align::Left);
    centred162(out, f, &b.total.to_string(), tx + tw * 0.5, cy0 + card_h * 0.62, 22.0 * s, gold);
    // meters
    if let Some([power, aim, hook]) = b.meters {
        let lx = x0 + pad;
        let bx = lx + 70.0 * s;
        let (bw, bh) = (card_w - 70.0 * s - 6.0 * s, 9.0 * s);
        let tex = hud.has_texture(T3);
        for (i, (label, v, centred)) in [("POWER", power, false), ("AIM", aim, true), ("HOOK", hook, true)].into_iter().enumerate() {
            let cy = cy0 + card_h + 6.0 * s + (i as f32 + 0.5) * 24.0 * s;
            shadow_text33(out, f, label, lx, cy, 15.0 * s);
            let by = cy - bh * 0.5;
            out.push(UiQuad::solid(bx - 2.0 * s, by - 2.0 * s, bw + 4.0 * s, bh + 4.0 * s, [0.0, 0.0, 0.0, 0.7]));
            out.push(UiQuad::solid(bx, by, bw, bh, [0.22, 0.2, 0.12, 0.85]));
            if !centred {
                let frac = v.clamp(0.0, 1.0);
                if tex && frac > 0.0 {
                    let mut q = UiQuad::sprite(&FILL, bx, by, bw * frac, bh, [1.0, 0.85, 0.35, 1.0]);
                    let r = FILL.uv();
                    q.uv = sr_ui::rect_uv([r[0], r[1], r[0] + (r[2] - r[0]) * frac, r[3]]);
                    out.push(q);
                } else if frac > 0.0 {
                    out.push(UiQuad::solid(bx, by, bw * frac, bh, gold));
                }
            } else {
                // centre tick + marker (left = left on screen)
                out.push(UiQuad::solid(bx + bw * 0.5 - 1.0 * s, by - 3.0 * s, 2.0 * s, bh + 6.0 * s, [1.0, 1.0, 1.0, 0.5]));
                let mx = bx + bw * (0.5 + 0.5 * v.clamp(-1.0, 1.0));
                out.push(UiQuad::solid(mx - 4.0 * s, by - 4.0 * s, 8.0 * s, bh + 8.0 * s, [0.0, 0.0, 0.0, 0.8]));
                out.push(UiQuad::solid(mx - 2.5 * s, by - 2.5 * s, 5.0 * s, bh + 5.0 * s, gold));
            }
            if tex {
                out.push(UiQuad::sprite(&HL, bx - 12.0 * s * (bw / (262.0 * s)), by - 2.0 * s, bw * 288.0 / 262.0, 16.0 * s, [1.0, 1.0, 1.0, 0.8]));
            }
        }
    }
}

/// hud33: retail mission_help_table duration (recomp sub_824D2E88: 7.0 s, VERIFIED mission30).
pub const HELP_SECONDS33: f32 = 7.0;
/// hud33: fade-out at the end of a help message. GUESSED (retail fade value not read yet).
pub const HELP_FADE33: f32 = 0.5;

/// hud33: alpha of a help line with `left` seconds remaining (fade in 0.25 s GUESSED, fade out HELP_FADE33).
pub fn help_alpha33(left: f32) -> f32 {
    let shown = HELP_SECONDS33 - left;
    (left / HELP_FADE33).clamp(0.0, 1.0) * (shown / 0.25).clamp(0.0, 1.0)
}

// ---- front25: retail rich objective line (user s25 item 8, retail ref u07: bottom centre, white text,
// keyword in the tag colour, inline map icon). Position/size/colours measured on the user's retail
// frame u07 (GUESSED to ~2% until Codex cx5_front25_objective_hud finds the xtbl values).
/// Vertical centre of the objective line as a fraction of the screen height (u07: ~0.75).
pub const OBJECTIVE_Y: f32 = 0.735; // front25: 0.26 radar diameters above the radar centre (u07)
/// Font pixel height at 720p.
pub const OBJECTIVE_PX: f32 = 23.0;
/// front25: radar waypoint dot tint (retail cyan, sampled from u07 ~ sRGB 20,200,230).
pub const WAYPOINT_TINT: [f32; 4] = [0.08, 0.78, 0.9, 1.0];
pub const PERSONAL_TINT: [f32; 4] = [1.0, 0.61, 0.22, 1.0];
const GPS_DOT: sr_ui::Sprite = sr_ui::Sprite {
    texture: sr_ui::SHEET03_TEXTURE.1,
    px: [288, 480, 32, 32],
    atlas: [512, 512],
};

/// front25: retail colour tags (sRGB 0..1). purple/teal sampled from u07 / radar icons; rest GUESSED.
pub fn tag_colour(tag: &str) -> Option<[f32; 4]> {
    Some(match tag.to_ascii_lowercase().as_str() {
        "purple" => [0.70, 0.05, 0.70, 1.0], // u07 brightest (139,5,137) rescaled by white 200->255
        "teal" => [0.10, 0.78, 0.78, 1.0],
        "red" => [0.95, 0.15, 0.12, 1.0],
        "green" => [0.25, 0.85, 0.25, 1.0],
        "blue" => [0.25, 0.55, 1.0, 1.0],
        "yellow" => [1.0, 0.88, 0.2, 1.0],
        "orange" => [1.0, 0.55, 0.1, 1.0],
        "white" => [1.0; 4],
        _ => return None,
    })
}

/// front25: a piece of a rich string.
#[derive(Clone, Debug, PartialEq)]
pub enum Run {
    Text(String, [f32; 4]),
    Icon(String),
    Btn(crate::input_device::Glyph), // play119 #61: retail `<btn action>` inline button
}

/// play119 #61 (STILWATER_BTN119, default ON, =0 old = tag dropped -> "Press    to"): retail US_Strings
/// `<btn NAME>` markup (VERIFIED: MSN_TSS01A_GET_CAR "Press <btn action> to get into a <green>car</green>.")
/// -> the bound key / pad button. SR1 360 'action' = Y = enter vehicle + use; on KBM this engine enters cars
/// with F and uses with E, so 'action' in a car/vehicle line -> EnterVehicle, else Interact (mapping GUESSED).
pub fn btn119_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BTN119").as_deref() != Ok("0"))
}

fn btn119_glyph(name: &str, line: &str) -> crate::input_device::Glyph {
    use crate::input_device::{glyph, using_pad, Act, Glyph, PadBtn};
    let l = line.to_ascii_lowercase();
    match name {
        "action" if l.contains("car") || l.contains("vehicle") => glyph(Act::EnterVehicle),
        "action" => glyph(Act::Interact),
        "recruit" => if using_pad() { Glyph::Pad(PadBtn::DPad) } else { Glyph::Key("Y") },
        "a" => glyph(Act::Accept),
        "jump" | "x" => glyph(Act::Jump),
        "crouch" => glyph(Act::Crouch),
        "sprint" => glyph(Act::Sprint),
        "reload" => glyph(Act::Reload),
        "firearm" | "rtrig" => glyph(Act::Fire),
        "ltrig" => glyph(Act::Aim),
        "y" => glyph(Act::Interact),
        _ => glyph(Act::Accept),
    }
}

/// front25: split `Go meet the <purple>Saints</purple><img map_start_mission_3ss>` into runs.
pub fn parse_rich(s: &str, base: [f32; 4]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut stack: Vec<[f32; 4]> = Vec::new();
    let mut cur = String::new();
    let mut it = s.chars();
    let flush = |out: &mut Vec<Run>, cur: &mut String, c: [f32; 4]| {
        if !cur.is_empty() {
            out.push(Run::Text(std::mem::take(cur), c));
        }
    };
    while let Some(ch) = it.next() {
        if ch != '<' {
            if ch.is_whitespace() {
                if !cur.ends_with(' ') && !(cur.is_empty() && out.is_empty()) {
                    cur.push(' ');
                }
            } else {
                cur.push(ch);
            }
            continue;
        }
        let tag: String = it.by_ref().take_while(|c| *c != '>').collect();
        let tag = tag.trim();
        let colour = *stack.last().unwrap_or(&base);
        flush(&mut out, &mut cur, colour);
        if let Some(name) = tag.strip_prefix("img") {
            out.push(Run::Icon(name.trim().to_owned()));
        } else if btn119_on() && let Some(name) = tag.strip_prefix("btn ") {
            out.push(Run::Btn(btn119_glyph(name.trim(), s))); // play119 #61
        } else if tag.starts_with('/') {
            stack.pop();
        } else {
            stack.push(tag_colour(tag).unwrap_or(base));
        }
    }
    let colour = *stack.last().unwrap_or(&base);
    let t = cur.trim_end().to_owned();
    cur = t;
    flush(&mut out, &mut cur, colour);
    out
}

/// front25: draw a rich line centred on (cx, cy) with a soft dark outline (retail look).
#[allow(clippy::too_many_arguments)]
pub fn rich_line(out: &mut Vec<UiQuad>, hud: &Hud, f: &FontAtlas, s: &str, cx: f32, cy: f32, px: f32, alpha: f32) {
    let runs = parse_rich(s, [1.0; 4]);
    let icon = px * 1.2;
    let gap = px * 0.25;
    let total: f32 = runs
        .iter()
        .map(|r| match r {
            Run::Text(t, _) => width(f, t, px),
            Run::Icon(_) => icon + gap,
            Run::Btn(g) => crate::input_device::glyph_w(f, *g, px * 1.1) + gap * 2.0, // play119 #61
        })
        .sum();
    let top = cy - px * 0.5;
    let mut x = cx - total * 0.5;
    for r in &runs {
        match r {
            Run::Text(t, c) => {
                let o = (px * 0.07).max(1.0);
                for (dx, dy) in [(-o, 0.0), (o, 0.0), (0.0, -o), (0.0, o), (o, o)] {
                    sr_ui::text(out, f, t, x + dx, top + dy, px, [0.0, 0.0, 0.0, 0.55 * alpha], Align::Left);
                }
                sr_ui::text(out, f, t, x, top, px, [c[0], c[1], c[2], c[3] * alpha], Align::Left);
                x += width(f, t, px);
            }
            Run::Icon(name) => {
                x += gap;
                if let Some(sp) = sr_ui::map_icon(name)
                    && let Some(q) = hud.sprite_at(&sp, x + icon * 0.5, cy, icon / sp.px[3].max(1) as f32, [1.0, 1.0, 1.0, alpha])
                {
                    out.push(q);
                }
                x += icon;
            }
            Run::Btn(g) => {
                // play119 #61: key cap / pad button inline, like prompt33
                x += gap;
                x += crate::input_device::draw_glyph(out, f, *g, x, cy, px * 1.1, true);
                x += gap;
            }
        }
    }
}

/// front25: body font of the retail objective line: the thin font (px_thin), else the body font.
pub(super) fn objective_font(hud: &Hud) -> Option<&FontAtlas> {
    hud.font_subtitle.as_ref().filter(|f| has_lowercase(f)).or_else(|| body_font(hud))
}

fn plain(s: &str) -> String {
    parse_rich(s, [1.0; 4]).iter().filter_map(|r| if let Run::Text(t, _) = r { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join("").split_whitespace().collect::<Vec<_>>().join(" ")
}

fn has_lowercase(f: &FontAtlas) -> bool {
    sr_font::code_for_char('e').is_some_and(|c| f.font.glyph(c).is_some())
}

/// Body text font: the heading font when it has lower case, else the debug font.
fn body_font(hud: &Hud) -> Option<&FontAtlas> {
    hud.font_big.as_ref().filter(|f| has_lowercase(f)).or(hud.font_debug.as_ref()).or(hud.font_big.as_ref())
}

fn width(f: &FontAtlas, s: &str, px: f32) -> f32 {
    f.font.measure(s) * px / f.font.height().max(1) as f32
}

/// Greedy word wrap to `max_w` pixels.
fn wrap(f: &FontAtlas, s: &str, px: f32, max_w: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for w in s.split_whitespace() {
        let cand = if cur.is_empty() { w.to_owned() } else { format!("{cur} {w}") };
        if !cur.is_empty() && width(f, &cand, px) > max_w {
            lines.push(std::mem::replace(&mut cur, w.to_owned()));
        } else {
            cur = cand;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Centred text with a dark shadow.
#[allow(clippy::too_many_arguments)]
fn centred(out: &mut Vec<UiQuad>, f: &FontAtlas, outline: Option<&FontAtlas>, s: &str, cx: f32, y: f32, px: f32, colour: [f32; 4]) {
    let x = cx - width(f, s, px) * 0.5;
    match outline {
        Some(o) => sr_ui::text(out, o, s, x, y, px, [0.0, 0.0, 0.0, colour[3] * 0.9], Align::Left),
        None => sr_ui::text(out, f, s, x + px * 0.06, y + px * 0.06, px, [0.0, 0.0, 0.0, colour[3] * 0.8], Align::Left),
    }
    sr_ui::text(out, f, s, x, y, px, colour, Align::Left);
}

fn left(out: &mut Vec<UiQuad>, f: &FontAtlas, s: &str, x: f32, y: f32, px: f32, colour: [f32; 4]) {
    sr_ui::text(out, f, s, x + px * 0.06, y + px * 0.06, px, [0.0, 0.0, 0.0, colour[3] * 0.8], Align::Left);
    sr_ui::text(out, f, s, x, y, px, colour, Align::Left);
}

/// Append the mission overlay to `out` (after the regular HUD).
pub fn quads(hud: &Hud, state: &HudState, m: &MissionHud, w: u32, h: u32, out: &mut Vec<UiQuad>) {
    if w == 0 || h == 0 {
        return;
    }
    let (w, h) = (w as f32, h as f32);
    let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
    let margin = hud.config.margin * s;
    let body = body_font(hud);
    let title_font = hud.font_big.as_ref().or(body);
    let outline = hud.font_big_outline.as_ref();

    // hud16: minimap blips with the retail sprites on sr_ui's radar geometry (clamped to the ring).
    if m.cutscene.is_none() {
        let g = hud.map_geom(state, w as u32, h as u32);
        let lim = g.r + 4.0 * g.s;
        if let Some(t) = m.tail154 { tail_rings154(hud, &g, t, out); } // vk154 (#284)
        let map55 = crate::map55::on(); // map55: retail route = green (personal) / cyan (mission) dots, alternating big / small
        let tint = match (map55, m.waypoint.is_some()) {
            (true, true) => crate::map55::ROUTE_MISSION,
            (true, false) => crate::map55::ROUTE_PERSONAL,
            (false, true) => WAYPOINT_TINT,
            (false, false) => PERSONAL_TINT,
        };
        // map55 RADARDOT55: retail radar dots measured on map55r_g_radar (720p): big 10.3 px / small 9 px, pitch 12-13 px,
        // off-radar waypoint = a 15 px dot on the ring. STILWATER_RADARDOT55=0 = first map55 look (8 / 5 px, 7.5 px pitch, chevron).
        let dot55 = map55 && std::env::var("STILWATER_RADARDOT55").as_deref() != Ok("0");
        let (pitch55, big55, small55) = if dot55 { (12.5, 0.90, 0.79) } else { (7.5, 0.70, 0.45) };
        let (mut k, mut last) = (0usize, None::<[f32; 2]>);
        // car125 GPSLINE125 (#128 USER s125 'GPS route updates at ~5 FPS'): the route is re-planned every 6 m (gps.rs
        // RECALC_DISTANCE) = 5x a second at 30 m/s, and the dots were resampled from the route START (the re-plan origin) with
        // the flow index k counted from there -> every re-plan all dots jumped by up to a pitch and the flow phase reset; the
        // flow phase also stepped in 4 discrete states 6x a second. Now the resample + k run from the DESTINATION end (stable
        // across re-plans: same target, same road) and the flow size/brightness is interpolated between the retail states.
        // STILWATER_GPSLINE125=0 = old.
        let line125 = dot55 && gpsline125_on();
        if line125 {
            let pts: Vec<Option<[f32; 2]>> = m.gps_dots.iter().rev().map(|p| g.screen(p.x, p.z, g.r - 3.0 * g.s, false)).collect();
            let (mut prev, mut carry) = (None::<[f32; 2]>, pitch55 * g.s);
            let ft = flow64_t() * 6.0;
            for b in pts {
                let Some(b) = b else { prev = None; continue };
                let Some(a) = prev.replace(b) else { continue };
                let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                let mut t = pitch55 * g.s - carry;
                while t <= len {
                    let f = if len > 0.0 { t / len } else { 0.0 };
                    let (x, y) = (a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f);
                    k += 1;
                    if (x - g.cx).hypot(y - g.cy) > 5.0 * g.s {
                        if crate::gps64::flag("STILWATER_FLOW64") {
                            // k counts from the destination: the flow still runs toward the destination (phase + t)
                            const ST: [(f32, f32); 4] = [(1.0, 1.0), (0.88, 0.82), (0.71, 0.62), (0.53, 0.58)];
                            let ph = (k as f32 + ft).rem_euclid(4.0);
                            let (i0, w) = (ph.floor() as usize % 4, ph.fract());
                            let (s0, s1) = (ST[(4 - i0) % 4], ST[(4 - (i0 + 1) % 4) % 4]);
                            let (fs, fb) = (s0.0 + (s1.0 - s0.0) * w, s0.1 + (s1.1 - s0.1) * w);
                            let c = [tint[0] * fb, tint[1] * fb, tint[2] * fb, tint[3]];
                            if let Some(q) = hud.sprite_at(&GPS_DOT, x, y, big55 * 1.1 * fs * g.s, c) { out.push(q); }
                        } else {
                            let sc = if k % 2 == 0 { big55 } else { small55 };
                            if let Some(q) = hud.sprite_at(&GPS_DOT, x, y, sc * g.s, tint) { out.push(q); }
                        }
                    }
                    t += pitch55 * g.s;
                }
                carry = len - (t - pitch55 * g.s);
            }
        }
        if dot55 && !line125 {
            // map55 RADARDOT55: resample the route polyline at a fixed screen pitch (gps dots are 8 m apart = ~9.4 px)
            let (mut prev, mut carry) = (None::<[f32; 2]>, pitch55 * g.s);
            for p in m.gps_dots.iter() {
                let Some(b) = g.screen(p.x, p.z, g.r - 3.0 * g.s, false) else { prev = None; continue };
                let Some(a) = prev.replace(b) else { continue };
                let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                let mut t = pitch55 * g.s - carry;
                while t <= len {
                    let f = if len > 0.0 { t / len } else { 0.0 };
                    let (x, y) = (a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f);
                    if (x - g.cx).hypot(y - g.cy) > 5.0 * g.s {
                        k += 1;
                        let sc = if k % 2 == 0 { big55 } else { small55 };
                        // map64 FLOW64: retail radar dots are not static big/small: each dot cycles big+bright -> medium ->
                        // small+dim along the route (gps64r_r0_stand/r1_incar/d01..d04 at 1080p, same dot spots: 17 px g235,
                        // 14-15 px g188-205, 12 px g137-170, 9 px; rgb (52,235,0) at full). Flow toward the destination and
                        // speed (6 dots/s) GUESSED (shots are 1.1 s apart).
                        if crate::gps64::flag("STILWATER_FLOW64") {
                            let ph = (k as f32 - flow64_t() * 6.0).rem_euclid(4.0) as usize;
                            let (fs, fb) = [(1.0, 1.0), (0.88, 0.82), (0.71, 0.62), (0.53, 0.58)][ph];
                            let c = [tint[0] * fb, tint[1] * fb, tint[2] * fb, tint[3]];
                            if let Some(q) = hud.sprite_at(&GPS_DOT, x, y, big55 * 1.1 * fs * g.s, c) { out.push(q); }
                        } else if let Some(q) = hud.sprite_at(&GPS_DOT, x, y, sc * g.s, tint) { out.push(q); }
                    }
                    t += pitch55 * g.s;
                }
                carry = len - (t - pitch55 * g.s);
            }
        }
        for p in m.gps_dots.iter().filter(|_| !dot55) {
            if let Some([x, y]) = g.screen(p.x, p.z, g.r - 3.0 * g.s, false)
                && (x - g.cx).hypot(y - g.cy) > 5.0 * g.s
                && !(map55 && last.is_some_and(|[a, b]| (x - a).hypot(y - b) < pitch55 * g.s)) // map55: retail dot pitch
            {
                last = Some([x, y]);
                k += 1;
                let sc = if !map55 { 0.21 } else if k % 2 == 0 { big55 } else { small55 }; // map55: retail big/small (map55r_g_radar)
                let q = hud.sprite_at(&GPS_DOT, x, y, sc * g.s, tint)
                    .unwrap_or_else(|| UiQuad::solid(x - 1.5 * g.s, y - 1.5 * g.s, 3.0 * g.s, 3.0 * g.s, tint));
                out.push(q);
            }
        }
        let blip = |out: &mut Vec<UiQuad>, p: Vec3, sp: sr_ui::Sprite, scale: f32, fallback: [f32; 4], tint: [f32; 4]| {
            let Some([x, y]) = g.screen(p.x, p.z, lim, true) else { return };
            match hud.sprite_at(&sp, x, y, g.s * scale, tint) {
                Some(q) => out.push(q),
                None => {
                    let b = 9.0 * g.s;
                    out.push(UiQuad::solid(x - b * 0.5, y - b * 0.5, b, b, fallback));
                }
            }
        };
        for p in &m.start_icons {
            blip(out, *p, sr_ui::sprites::BLIP_MISSION_3SS, 0.6, [1.0, 0.55, 0.1, 1.0], [1.0; 4]);
        }
        for p in &m.kill_icons {
            blip(out, *p, sr_ui::sprites::BLIP_KILL, 0.8, [0.95, 0.12, 0.1, 1.0], [1.0; 4]);
        }
        for (p, icon) in &m.map_icons130 { // play130 MAPICON130: retail bitmap (map_act_location), same size as the kill blip (GUESSED)
            blip(out, *p, sr_ui::map_icon(icon).unwrap_or(sr_ui::sprites::BLIP_LOCATION), 0.8, [0.2, 0.55, 1.0, 1.0], [1.0; 4]);
        }
        if let Some(p) = m.waypoint.or(m.personal_waypoint) {
            // front25 (user s25 item 9, u10 'weird white dot'): map_other_waypoint is a WHITE disc that retail tints;
            // retail u07 shows a small CYAN dot (~0.45 x the fleur icon) at the destination. Tint + size sampled
            // from u07 (GUESSED to ~10%). STILWATER_OBJ_OLD=1 = old white 0.9 dot.
            if std::env::var("STILWATER_OBJ_OLD").as_deref() == Ok("1") {
                blip(out, p, sr_ui::sprites::BLIP_WAYPOINT, 0.9, [0.75, 0.35, 1.0, 1.0], [1.0; 4]);
            } else if g.screen(p.x, p.z, g.r - 5.0 * g.s, false).is_some() {
                blip(out, p, sr_ui::sprites::BLIP_WAYPOINT, 0.56, tint, tint);
            } else if let Some([x, y]) = g.screen(p.x, p.z, g.r - 5.0 * g.s, true).filter(|_| dot55) {
                // map55 RADARDOT55: retail clamps a big route-coloured dot to the ring (map55r_g_radar 15.3 px)
                if let Some(q) = hud.sprite_at(&GPS_DOT, x, y, 1.34 * g.s, tint) { out.push(q); }
            } else if let Some([x, y]) = g.screen(p.x, p.z, g.r - 5.0 * g.s, true) {
                let [dx, dy] = g.offset(p.x, p.z);
                let angle = dx.atan2(-dy);
                let (sin, cos) = angle.sin_cos();
                for side in [-1.0, 1.0] {
                    let (ox, oy) = (side * 2.2 * g.s, 0.0);
                    out.push(UiQuad::solid(x + ox * cos - oy * sin - 1.2 * g.s,
                        y + ox * sin + oy * cos - 3.8 * g.s, 2.4 * g.s, 7.6 * g.s, tint)
                        .rotated(angle - side * std::f32::consts::FRAC_PI_4));
                }
            }
        }
    }

    // front25: retail objective line, bottom centre (u07), markup colours + inline icon, no distance.
    // STILWATER_OBJ_OLD=1 = old top-left yellow text + metres.
    let old = std::env::var("STILWATER_OBJ_OLD").as_deref() == Ok("1");
    let obj = m.objective_rich.as_ref().or(m.objective.as_ref());
    let help = m.help_rich.as_ref().or(m.help.as_ref());
    // mission34: no objective/help line under the end screen; hud timer M:SS top centre (GUESSED slot/style).
    let end34 = super::script::on34() && m.end.is_some();
    if super::script::on34() && m.end.is_none() && m.cutscene.is_none() && let (Some(t), Some(f)) = (m.timer34, objective_font(hud)) {
        let secs = t.max(0.0).ceil() as u32;
        let txt = format!("{}:{:02}", secs / 60, secs % 60);
        let px = OBJECTIVE_PX * s * 1.4;
        shadow_text33(out, f, &txt, w * 0.5 - width(f, &txt, px) * 0.5, margin + px, px);
    }
    // mission35: hud bars (vk06a Media, vk09 Fear + Health): label + meter, top centre (GUESSED slot/colours).
    if super::script::on35() && m.end.is_none() && m.cutscene.is_none() && let Some(f) = objective_font(hud) {
        let px = OBJECTIVE_PX * s;
        let (bw, bh) = (260.0 * s, 12.0 * s);
        for (i, (label, frac)) in m.bars35.iter().enumerate() {
            let y = margin + OBJECTIVE_PX * s * 2.6 + i as f32 * (px + bh + 10.0 * s);
            let x = w * 0.5 - bw * 0.5;
            shadow_text33(out, f, label, x, y, px);
            let by = y + px * 0.35;
            out.push(UiQuad::solid(x - 2.0 * s, by - 2.0 * s, bw + 4.0 * s, bh + 4.0 * s, [0.0, 0.0, 0.0, 0.7]));
            out.push(UiQuad::solid(x, by, bw, bh, [0.25, 0.22, 0.12, 0.85]));
            out.push(UiQuad::solid(x, by, bw * frac.clamp(0.0, 1.0), bh, [1.0, 0.78, 0.15, 1.0]));
        }
    }
    // bowl162: bowling panel top-left (under the FPS line)
    if m.end.is_none() && m.cutscene.is_none() && let Some(b) = &m.bowl162 {
        bowl162_panel(out, hud, b, s, margin);
    }
    // hoop171: basketball scorebug + shot meter
    if m.cutscene.is_none() && let Some(v) = &m.look174 {
        hoop174_look_hud::draw(out, hud, v, w, h, s, margin); // look174
    } else if m.cutscene.is_none() && let Some(v) = &m.hoop171 {
        hoop171_hud::draw(out, hud, v, w, h, s, margin);
    }
    // dmg118: retail damage indicator = the 'Misc Bar' cluster (user_interface.xtbl XBox2, 720p): cluster (55,50),
    // Full Bar ui_bar_misc_fill (hud_sheet_03 12,482 262x9) at +(48,53), Highlight ui_bar_misc_hl (tick ruler, hud_sheet_03
    // 0,496 288x16) at +(36,51), Description text at +(53,29) scale .75 - all VERIFIED data. GUESSED: cluster anchored at the
    // screen's top-left (top-left = 'mission meters' corner), Base sprite not drawn (its sheet_02 cell holds food icons in the
    // shipped peg) -> a dark backing instead, fill untinted (texture is white), font = objective font.
    if super::script::dmg118_on() && m.end.is_none() && m.cutscene.is_none() && let Some((label, frac)) = &m.dmg118 {
        dmg118_bar(out, hud, label, *frac, s);
    }
    if !old && !end34 {
        if let (Some(o), Some(f), None) = (obj, objective_font(hud), &m.cutscene) {
            rich_line(out, hud, f, o, w * 0.5, h * OBJECTIVE_Y, OBJECTIVE_PX * s, 1.0);
        }
        // Help: same retail style one line above, unless it repeats the objective (front23 mirrors it).
        if let (Some(t), Some(f), None) = (help, objective_font(hud), &m.cutscene)
            && obj.map(|o| plain(o)) != Some(plain(t))
        {
            let px = OBJECTIVE_PX * s;
            let lines = wrap(f, t, px, w * 0.6);
            let n = lines.len() as f32;
            for (i, l) in lines.iter().enumerate() {
                rich_line(out, hud, f, l, w * 0.5, h * OBJECTIVE_Y - px * 1.35 * (n - i as f32), px, m.help_alpha.unwrap_or(1.0)); // hud33 alpha
            }
        }
    }
    if old {
        if let (Some(o), Some(f), None) = (&m.objective, body, &m.cutscene) {
            let px = 24.0 * s;
            let y = margin * 0.5 + 26.0 * s;
            left(out, f, o, margin, y, px, [1.0, 0.92, 0.55, 1.0]);
            if let Some(d) = m.waypoint_dist {
                left(out, f, &format!("{d:.0} m"), margin, y + px * 1.15, px * 0.75, [0.85, 0.85, 0.85, 1.0]);
            }
        }
        // Help message (lower middle, wrapped, on a dark band).
        if let (Some(t), Some(f), None) = (&m.help, body, &m.cutscene) {
            let px = 24.0 * s;
            let lines = wrap(f, t, px, w * 0.55);
            let lh = px * 1.2;
            let top = h * 0.70;
            out.push(UiQuad::solid(w * 0.2, top - lh * 0.3, w * 0.6, lh * (lines.len() as f32 + 0.6), [0.0, 0.0, 0.0, 0.45]));
            for (i, l) in lines.iter().enumerate() {
                centred(out, f, None, l, w * 0.5, top + lh * i as f32, px, [1.0; 4]);
            }
        }
    }
    if hud33_on() && m.prompt.is_some() {
        prompt33(out, hud, m.prompt.as_deref().unwrap_or(""), w, h);
    } else if let (Some(t), Some(f)) = (&m.prompt, body) {
        let px = 22.0 * s;
        centred(out, f, None, t, w * 0.5, h * 0.86, px, [1.0, 0.85, 0.4, 1.0]);
    }

    // Fade / cutscene card.
    let fade = if m.cutscene.is_some() { 1.0 } else { m.fade.clamp(0.0, 1.0) };
    if fade > 0.001 {
        out.push(UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, fade]));
    }
    if let Some((title, sub, frac)) = &m.cutscene {
        // Letterbox bars and a progress line.
        let bar = h * 0.12;
        out.push(UiQuad::solid(0.0, 0.0, w, bar, [0.02, 0.02, 0.02, 1.0]));
        out.push(UiQuad::solid(0.0, h - bar, w, bar, [0.02, 0.02, 0.02, 1.0]));
        out.push(UiQuad::solid(w * 0.3, h - bar * 0.5, w * 0.4 * frac.clamp(0.0, 1.0), 3.0 * s, [0.8, 0.6, 0.2, 0.9]));
        if let Some(f) = title_font {
            centred(out, f, outline, title, w * 0.5, h * 0.30, 44.0 * s, [1.0, 1.0, 1.0, 1.0]);
        }
        if let Some(f) = body {
            let px = 22.0 * s;
            for (i, l) in wrap(f, sub, px, w * 0.6).iter().enumerate() {
                centred(out, f, None, l, w * 0.5, h * 0.45 + px * 1.25 * i as f32, px, [0.9, 0.9, 0.9, 1.0]);
            }
            centred(out, f, None, "[cutscene placeholder - Space / Enter skips]", w * 0.5, h - bar * 0.85, 16.0 * s, [0.6, 0.6, 0.6, 1.0]);
        }
    }

    // comp110: retail mission complete / UNLOCKED screens.
    if let Some(v) = &m.comp110 {
        super::comp110::quads(hud, v, w, h, out);
        return;
    }
    // Mission complete / failed.
    if let Some((title, sub, lines, alpha)) = &m.end {
        let a = alpha.clamp(0.0, 1.0);
        // hud18 (s17-hud_msgs): retail user_interface.xtbl clusters: Mission Success centre (640,200)
        // (Main Text y-20, Sub Text y+18), SG Failure centre (640,260) (Main y+40, Sub y+78), at 720p.
        let success = !title.to_ascii_uppercase().contains("FAIL");
        let cy = if success { 200.0 } else { 260.0 };
        let (title_y, sub_y) = if success { (cy - 20.0, cy + 18.0) } else { (cy + 40.0, cy + 78.0) };
        let top = (title_y - 34.0) * s;
        let lines_h = 26.0 * s * lines.len() as f32;
        out.push(UiQuad::solid(0.0, top, w, (sub_y + 52.0) * s - top + lines_h, [0.0, 0.0, 0.0, 0.55 * a]));
        let sub_y = sub_y * s;
        if let Some(f) = title_font {
            let colour = if success { [1.0, 0.85, 0.3, a] } else { [1.0, 0.3, 0.25, a] };
            centred(out, f, outline, title, w * 0.5, title_y * s - 26.0 * s, 52.0 * s, colour);
        }
        if let Some(f) = body {
            centred(out, f, None, sub, w * 0.5, sub_y - 13.0 * s, 26.0 * s, [1.0, 1.0, 1.0, a]);
            for (i, l) in lines.iter().enumerate() {
                centred(out, f, None, l, w * 0.5, sub_y + 26.0 * s + 26.0 * s * i as f32, 22.0 * s, [0.85, 0.95, 0.8, a]);
            }
        }
    }
}

/// map64 FLOW64: seconds since the first radar frame (GPS dot flow phase).
/// car125 GPSLINE125 (#128): STILWATER_GPSLINE125=0 = old radar route resample (from the re-plan origin, stepped flow).
fn gpsline125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GPSLINE125").map_or(true, |v| v.trim() != "0"))
}

fn flow64_t() -> f32 {
    thread_local! { static T0: std::time::Instant = std::time::Instant::now(); }
    T0.with(|t| t.elapsed().as_secs_f32())
}
