// SPDX-License-Identifier: Apache-2.0
//! look174 (USER s174 #310 "make it a bit more sexy ... feel like a native basketball videogame"): the broadcast HUD package of the
//! basketball mode, child module of mission/hud.rs (font + text helpers). Replaces the hoop171 debug-style scorebug / vertical meter /
//! call-out text while STILWATER_LOOK174 is on (default ON, =0 = the s173 HUD exactly).
//!  - scorebug: slim bottom-centre broadcast bar, per team: secondary-colour edge, retail SR1 gang icon (hud_sheet_03 stronghold
//!    icons, VERIFIED names), team tag, score (flashes on a basket), possession pip; game clock + target; shot clock box.
//!  - shot meter: slim curved arc beside the shooter (white fill, green window, green / amber / red flash on release) + a small
//!    release grade word (2K-style) above it.
//!  - pass icons over teammates (key glyph in a team-colour ring), event toasts (THREE / SLAM DUNK / AND ONE / BLOCKED / STOLEN ...)
//!    sliding in above the bug and fading, matchup intro card (TEAM vs TEAM with gang icons) and the final box score
//!    (PTS REB AST STL BLK per player).
//! Layout / colours / timings = ours (GUESSED, broadcast style); no retail basketball HUD exists in SR1.
use super::{objective_font, width};
use glam::Vec3;
use sr_ui::{Align, FontAtlas, Hud, UiQuad};

/// One side of the game (team 0 = the USER's side).
#[derive(Clone, Debug, Default)]
pub struct TeamHud174 {
    /// full name, e.g. "3RD STREET SAINTS"
    pub name: String,
    /// short tag on the bug, e.g. "SAINTS"
    pub tag: String,
    /// 0 Saints, 1 Vice Kings, 2 Los Carnales, 3 Westside Rollerz, 4 neutral
    pub gang: u8,
    /// primary / secondary colour (sRGB 0..1)
    pub prim: [f32; 3],
    pub sec: [f32; 3],
}

#[derive(Clone, Debug, Default)]
pub struct PlayerHud174 {
    pub team: u8,
    pub name: String,
    pub feet: Vec3,
    pub facing: f32,
    pub has_ball: bool,
    pub user: bool,
    /// which pass key targets him (shown over his head), None = no icon
    pub pass_slot: Option<u8>,
    /// PTS REB AST STL BLK
    pub stats: [u32; 5],
    /// filled by look174 (camera projection): head point [x / tan, y / tan] in camera space (aspect applied in draw)
    pub head: Option<[f32; 2]>,
}

#[derive(Clone, Debug, Default)]
pub struct EvHud174 {
    /// 1 make2 2 make3 3 dunk 4 and-one 5 block 6 steal 7 miss 8 turnover 9 shot clock 10 game over 11 check 12 layup
    pub kind: u8,
    pub team: u8,
    pub player: u8,
    /// bumped by the producer for every new event
    pub frame: u32,
}

/// What the look174 HUD draws this frame (team174 fills it in 3v3, look174 from hoop172 in 1v1).
#[derive(Clone, Debug, Default)]
pub struct LookHud174 {
    pub mode: u8,
    pub teams: [TeamHud174; 2],
    pub score: [u32; 2],
    pub target: u32,
    /// game clock left (s), < 0 = no clock
    pub clock: f32,
    pub shot_clock: Option<f32>,
    /// 0 team 0 has the ball, 1 team 1, 2 loose
    pub poss: u8,
    pub players: Vec<PlayerHud174>,
    pub event: Option<EvHud174>,
    pub over: bool,
    pub winner: u8,
    /// user shot meter: (fill 0..1, green lo, green hi, released flash colour)
    pub meter: Option<(f32, f32, f32, Option<[f32; 4]>)>,
    /// pre-tip intro running (matchup card)
    pub intro: bool,
    /// look174: intro time (s since the intro started) for the card animation
    pub intro_t: f32,
    /// look174: meter anchor (beside the shooter, camera space like PlayerHud174::head)
    pub anchor: Option<[f32; 2]>,
    /// look174: release grade word (PERFECT RELEASE / SLIGHTLY EARLY ...) + alpha
    pub grade: Option<(String, f32)>,
    /// look174: small bottom-left court caption under the bug ("PROJECTS COURT")
    pub venue: String,
    /// look174: time since game over (s) for the box score animation
    pub over_t: f32,
    /// look174: short centre message (CHECK BALL / CLEAR IT) + alpha, quiet broadcast style
    pub info: Option<(String, f32)>,
    /// look174: team174's mode menu (title, items, selected) - drawn alone when set
    pub menu: Option<(String, Vec<String>, usize)>,
    /// fix176: the menu is the train station's (own sub title + key hints, no gang badges)
    pub train176: bool,
    /// look174: control chips (key, action) + alpha, shown for a few seconds after the tip
    pub controls: Option<(Vec<(String, String)>, f32)>,
}

pub fn gang_icon(g: u8) -> Option<sr_ui::Sprite> {
    let n = match g {
        0 => "map_start_stronghold_3ss",
        1 => "map_start_stronghold_vk",
        2 => "map_start_stronghold_lc",
        3 => "map_start_stronghold_wr",
        _ => return None,
    };
    sr_ui::map_icon(n)
}

fn rgba(c: [f32; 3], a: f32) -> [f32; 4] {
    [c[0], c[1], c[2], a]
}
fn mul(c: [f32; 3], k: f32) -> [f32; 3] {
    [(c[0] * k).min(1.0), (c[1] * k).min(1.0), (c[2] * k).min(1.0)]
}
fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}
fn lum(c: [f32; 3]) -> f32 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}
/// readable text colour on a team colour
fn ink(bg: [f32; 3]) -> [f32; 4] {
    if lum(bg) > 0.62 { [0.06, 0.06, 0.08, 1.0] } else { [1.0, 1.0, 1.0, 1.0] }
}
fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

fn big(hud: &Hud) -> Option<&FontAtlas> {
    hud.font_big.as_ref().or(hud.font_debug.as_ref())
}

fn txt(out: &mut Vec<UiQuad>, f: &FontAtlas, t: &str, x: f32, cy: f32, px: f32, c: [f32; 4], al: Align, sh: bool) {
    let top = cy - px * 0.5;
    if sh {
        let o = (px * 0.06).max(1.0);
        sr_ui::text(out, f, t, x + o, top + o, px, [0.0, 0.0, 0.0, 0.55 * c[3]], al);
    }
    sr_ui::text(out, f, t, x, top, px, c, al);
}

/// A panel with a soft vertical shade (two stacked quads) + a 1 px top highlight.
fn panel(out: &mut Vec<UiQuad>, x: f32, y: f32, w: f32, h: f32, c: [f32; 3], a: f32, s: f32) {
    out.push(UiQuad::solid(x, y, w, h * 0.5, rgba(mul(c, 1.12), a)));
    out.push(UiQuad::solid(x, y + h * 0.5, w, h * 0.5, rgba(mul(c, 0.86), a)));
    out.push(UiQuad::solid(x, y, w, (1.0 * s).max(1.0), [1.0, 1.0, 1.0, 0.18 * a]));
}

/// Segment from a to b (screen px), thickness th.
fn seg(out: &mut Vec<UiQuad>, a: [f32; 2], b: [f32; 2], th: f32, c: [f32; 4]) {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let l = (dx * dx + dy * dy).sqrt();
    if l < 0.01 {
        return;
    }
    let (cx, cy) = ((a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5);
    let ang = dy.atan2(dx);
    out.push(UiQuad::solid(cx - l * 0.5 - 0.3, cy - th * 0.5, l + 0.6, th, c).rotated(ang));
}

/// Arc on screen: centre, radius, angles (radians clockwise from up), from a0 to a1.
fn arc(out: &mut Vec<UiQuad>, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, th: f32, c: [f32; 4]) {
    let n = (((a1 - a0).abs() * r / 5.0).ceil() as usize).clamp(1, 64);
    let p = |a: f32| [cx + r * a.sin(), cy - r * a.cos()];
    for i in 0..n {
        let t0 = a0 + (a1 - a0) * i as f32 / n as f32;
        let t1 = a0 + (a1 - a0) * (i + 1) as f32 / n as f32;
        seg(out, p(t0), p(t1), th, c);
    }
}

fn diamond(out: &mut Vec<UiQuad>, cx: f32, cy: f32, r: f32, c: [f32; 4]) {
    out.push(UiQuad::solid(cx - r, cy - r, 2.0 * r, 2.0 * r, c).rotated(std::f32::consts::FRAC_PI_4));
}

fn icon(out: &mut Vec<UiQuad>, hud: &Hud, g: u8, cx: f32, cy: f32, size: f32, a: f32) -> bool {
    match gang_icon(g) {
        Some(sp) if hud.has_texture(sp.texture) => {
            out.push(UiQuad::sprite_centered(&sp, cx, cy, size, size, [1.0, 1.0, 1.0, a]));
            true
        }
        _ => false,
    }
}

fn to_screen(p: [f32; 2], w: f32, h: f32) -> [f32; 2] {
    let aspect = w / h.max(1.0);
    [w * 0.5 * (1.0 + p[0] / aspect), h * 0.5 * (1.0 - p[1])]
}

#[derive(Default)]
struct Anim {
    last: Option<std::time::Instant>,
    now: f32,
    score: [u32; 2],
    flash: [f32; 2],
    ev_frame: u32,
    toast: Option<(String, String, u8, f32)>,
}
thread_local! { static AN: std::cell::RefCell<Anim> = std::cell::RefCell::new(Anim::default()); }

fn toast_text(v: &LookHud174, e: &EvHud174) -> Option<(String, String)> {
    let who = v.players.get(e.player as usize).map(|p| p.name.clone()).unwrap_or_default();
    let tag = v.teams.get(e.team as usize).map(|t| t.tag.clone()).unwrap_or_default();
    let head = match e.kind {
        2 => "THREE",
        3 => "SLAM DUNK",
        4 => "AND ONE",
        5 => "BLOCKED",
        6 => "STOLEN",
        8 => "TURNOVER",
        9 => "SHOT CLOCK",
        _ => return None,
    };
    let sub = if who.is_empty() { tag } else { who };
    Some((head.to_string(), sub))
}

/// Draw the look174 HUD (`s` = height / 720).
pub(super) fn draw(out: &mut Vec<UiQuad>, hud: &Hud, v: &LookHud174, w: f32, h: f32, s: f32, margin: f32) {
    let Some(fb) = big(hud) else { return };
    let fs = objective_font(hud).unwrap_or(fb);
    // ---- animation clock + score flashes + toasts
    let (now, flash, toast) = AN.with(|a| {
        let mut a = a.borrow_mut();
        let t = std::time::Instant::now();
        let dt = a.last.map_or(0.0, |l| (t - l).as_secs_f32()).min(0.1);
        a.last = Some(t);
        a.now += dt;
        for i in 0..2 {
            if v.score[i] > a.score[i] {
                a.flash[i] = 1.0;
            }
            a.score[i] = v.score[i];
            a.flash[i] = (a.flash[i] - dt / 1.1).max(0.0);
        }
        if let Some(e) = v.event.as_ref() {
            if e.frame != a.ev_frame {
                a.ev_frame = e.frame;
                if let Some((hd, sub)) = toast_text(v, e) {
                    a.toast = Some((hd, sub, e.team, 0.0));
                }
            }
        }
        if let Some(t) = a.toast.as_mut() {
            t.3 += dt;
            if t.3 > 2.6 {
                a.toast = None;
            }
        }
        (a.now, a.flash, a.toast.clone())
    });
    let _ = now;
    let white = [1.0, 1.0, 1.0, 1.0];
    let dark = [0.055, 0.058, 0.07];
    // ================= mode menu (alone)
    if let Some((title, items, sel)) = v.menu.as_ref() {
        menu(out, hud, fb, fs, title, items, *sel, w, h, s, v.train176);
        return;
    }
    // ================= intro card (hides the bug)
    if v.intro {
        intro(out, hud, fb, fs, v, w, h, s);
        return;
    }
    // ================= scorebug (bottom centre)
    let bh = 40.0 * s;
    let tw = 200.0 * s;
    let cw = 96.0 * s;
    let sw = if v.shot_clock.is_some() { 46.0 * s } else { 0.0 };
    let total = tw * 2.0 + cw + sw;
    let x0 = (w - total) * 0.5;
    let y0 = h - margin - bh - 14.0 * s;
    // drop shadow
    out.push(UiQuad::solid(x0 - 3.0 * s, y0 - 3.0 * s, total + 6.0 * s, bh + 6.0 * s, [0.0, 0.0, 0.0, 0.35]));
    for i in 0..2 {
        let t = &v.teams[i];
        let x = x0 + tw * i as f32;
        panel(out, x, y0, tw, bh, mul(t.prim, 0.92), 0.96, s);
        // secondary edge
        out.push(UiQuad::solid(x, y0, 4.0 * s, bh, rgba(t.sec, 1.0)));
        // logo well (gang teams only)
        let lw = if gang_icon(t.gang).is_some() { bh } else { 4.0 * s };
        if lw > 5.0 * s {
            out.push(UiQuad::solid(x + 4.0 * s, y0, lw, bh, rgba(mul(t.prim, 0.55), 0.95)));
            icon(out, hud, t.gang, x + 4.0 * s + lw * 0.5, y0 + bh * 0.5, bh * 0.82, 1.0);
        }
        // tag
        txt(out, fb, &t.tag, x + 4.0 * s + lw + 9.0 * s, y0 + bh * 0.52, 17.0 * s, ink(t.prim), Align::Left, false);
        // score cell
        let scw = 54.0 * s;
        let sx = x + tw - scw;
        let fl = flash[i];
        out.push(UiQuad::solid(sx, y0, scw, bh, rgba(mix(dark, [1.0, 1.0, 1.0], fl * 0.85), 0.97)));
        let sc = if fl > 0.4 { [0.05, 0.05, 0.06, 1.0] } else { white };
        txt(out, fb, &v.score[i].to_string(), sx + scw * 0.5, y0 + bh * 0.53, 28.0 * s, sc, Align::Center, false);
        // possession pip
        if v.poss as usize == i {
            diamond(out, sx - 8.0 * s, y0 + bh * 0.5, 3.2 * s, [1.0, 1.0, 1.0, 0.95]);
        }
    }
    // clock cell
    let cx = x0 + tw * 2.0;
    panel(out, cx, y0, cw, bh, dark, 0.97, s);
    if v.clock >= 0.0 {
        let c = v.clock.max(0.0);
        let t = if c < 60.0 { format!("{:.1}", c) } else { format!("{}:{:02}", c as u32 / 60, c.ceil() as u32 % 60) };
        let col = if c < 10.0 { [1.0, 0.42, 0.36, 1.0] } else { white };
        txt(out, fb, &t, cx + cw * 0.5, y0 + bh * 0.40, 20.0 * s, col, Align::Center, false);
    }
    txt(out, fs, &format!("FIRST TO {}", v.target), cx + cw * 0.5, y0 + bh * 0.80, 9.0 * s, [0.75, 0.75, 0.8, 1.0], Align::Center, false);
    if let Some(sc) = v.shot_clock {
        let x = cx + cw;
        out.push(UiQuad::solid(x, y0, sw, bh, [0.0, 0.0, 0.0, 0.97]));
        let col = if sc <= 5.0 { [1.0, 0.25, 0.2, 1.0] } else { [1.0, 0.72, 0.18, 1.0] };
        txt(out, fb, &format!("{}", sc.max(0.0).ceil() as u32), x + sw * 0.5, y0 + bh * 0.53, 24.0 * s, col, Align::Center, false);
    }
    // thin underline in the user's team colour + venue caption
    out.push(UiQuad::solid(x0, y0 + bh, total, 2.0 * s, rgba(v.teams[0].sec, 0.9)));
    if !v.venue.is_empty() {
        txt(out, fs, &v.venue, x0, y0 + bh + 10.0 * s, 9.5 * s, [1.0, 1.0, 1.0, 0.7], Align::Left, true);
    }
    // ================= toast (slides in above the bug, left aligned)
    if let Some((hd, sub, team, t)) = toast {
        let tm = &v.teams[(team as usize).min(1)];
        let a = if t > 2.2 { 1.0 - (t - 2.2) / 0.4 } else { 1.0 };
        let slide = ease(t / 0.28);
        let px = 22.0 * s;
        let ww = width(fb, &hd, px) + 30.0 * s;
        let sww = width(fs, &sub, 11.0 * s) + 24.0 * s;
        let pw = ww.max(sww).max(120.0 * s);
        let ph = 44.0 * s;
        let x = x0 - (1.0 - slide) * 40.0 * s;
        let y = y0 - ph - 12.0 * s;
        let clip = pw * slide;
        out.push(UiQuad::solid(x, y, 5.0 * s, ph, rgba(tm.sec, a)));
        out.push(UiQuad::solid(x + 5.0 * s, y, clip, ph * 0.64, rgba(mul(tm.prim, 0.95), 0.95 * a)));
        out.push(UiQuad::solid(x + 5.0 * s, y + ph * 0.64, clip, ph * 0.36, rgba(dark, 0.92 * a)));
        if slide > 0.7 {
            let k = ((slide - 0.7) / 0.3).min(1.0) * a;
            let ic = ink(tm.prim);
            txt(out, fb, &hd, x + 16.0 * s, y + ph * 0.33, px, [ic[0], ic[1], ic[2], k], Align::Left, false);
            txt(out, fs, &sub, x + 16.0 * s, y + ph * 0.82, 11.0 * s, [0.9, 0.9, 0.92, k], Align::Left, false);
        }
    }
    // ================= control chips (first seconds after the tip)
    if let Some((chips, a)) = v.controls.as_ref() {
        let a = a.clamp(0.0, 1.0);
        let px = 13.0 * s;
        let pad = 7.0 * s;
        let gap = 16.0 * s;
        let ws: Vec<(f32, f32)> = chips.iter().map(|(k, l)| (width(fb, k, px) + 2.0 * pad, width(fs, l, px) + pad)).collect();
        let tot: f32 = ws.iter().map(|(a, b)| a + b + gap).sum::<f32>() - gap;
        let mut x = (w - tot) * 0.5;
        let y = margin + 26.0 * s;
        out.push(UiQuad::solid(x - 12.0 * s, y - 14.0 * s, tot + 24.0 * s, 28.0 * s, [0.0, 0.0, 0.0, 0.45 * a]));
        for ((k, lab), (kw, lw)) in chips.iter().zip(ws) {
            out.push(UiQuad::solid(x, y - 10.0 * s, kw, 20.0 * s, [0.92, 0.92, 0.95, 0.95 * a]));
            txt(out, fb, k, x + kw * 0.5, y + 0.5 * s, px, [0.05, 0.05, 0.07, a], Align::Center, false);
            txt(out, fs, lab, x + kw + pad * 0.6, y + 0.5 * s, px, [1.0, 1.0, 1.0, 0.92 * a], Align::Left, false);
            x += kw + lw + gap;
        }
    }
    // ================= quiet info line (CHECK BALL / CLEAR IT)
    if let Some((t, a)) = v.info.as_ref() {
        let a = a.clamp(0.0, 1.0);
        let px = 12.0 * s;
        let tw2 = width(fs, t, px) + 28.0 * s;
        let y = y0 - 78.0 * s;
        out.push(UiQuad::solid(w * 0.5 - tw2 * 0.5, y - 10.0 * s, tw2, 20.0 * s, [0.0, 0.0, 0.0, 0.55 * a]));
        txt(out, fs, t, w * 0.5, y, px, [1.0, 1.0, 1.0, 0.92 * a], Align::Center, false);
    }
    // ================= pass icons over teammates
    for p in v.players.iter() {
        let (Some(slot), Some(hd)) = (p.pass_slot, p.head) else { continue };
        let [sx, sy] = to_screen(hd, w, h);
        let t = &v.teams[(p.team as usize).min(1)];
        let r = 11.0 * s;
        out.push(UiQuad::solid(sx - r, sy - r - 14.0 * s, 2.0 * r, 2.0 * r, [0.03, 0.03, 0.04, 0.82]).masked(sr_ui::UiMask::Circle));
        arc(out, sx, sy - 14.0 * s, r, 0.0, std::f32::consts::TAU, 2.2 * s, rgba(t.sec, 0.95));
        let key = match slot { 1 => "R", 2 => "2", 3 => "3", _ => "?" }; // team174: pass = kbm R / RMB, pad A
        txt(out, fb, key, sx, sy - 13.0 * s, 13.0 * s, white, Align::Center, false);
    }
    // ================= shot meter (slim arc beside the shooter)
    if let (Some((fill, lo, hi, flashc)), Some(an)) = (v.meter, v.anchor) {
        let [ax, ay] = to_screen(an, w, h);
        let r = 52.0 * s;
        let (cxm, cym) = ((ax + 26.0 * s).clamp(r + 8.0, w - r - 8.0), ay.clamp(r + 8.0, h - r - 8.0));
        // arc on the right side: bottom (150 deg) -> top (30 deg)
        let (a_lo, a_hi) = (150f32.to_radians(), 30f32.to_radians());
        let at = |m: f32| a_lo + (a_hi - a_lo) * m.clamp(0.0, 1.0);
        let th = 7.5 * s;
        arc(out, cxm - r, cym, r, a_lo, a_hi, th + 3.0 * s, [0.0, 0.0, 0.0, 0.55]);
        arc(out, cxm - r, cym, r, a_lo, a_hi, th, [0.22, 0.22, 0.25, 0.85]);
        arc(out, cxm - r, cym, r, at(lo), at(hi), th, [0.20, 0.86, 0.38, 0.95]);
        let col = match flashc {
            Some(c) => [c[0], c[1], c[2], 1.0],
            None if fill > hi => [1.0, 0.4, 0.3, 1.0],
            None => [1.0, 1.0, 1.0, 0.95],
        };
        arc(out, cxm - r, cym, r, a_lo, at(fill), th - 2.0 * s, col);
        // tick at the fill head
        let a = at(fill);
        let (ix, iy) = (cxm - r + (r - 6.0 * s) * a.sin(), cym - (r - 6.0 * s) * a.cos());
        let (ox, oy) = (cxm - r + (r + 6.0 * s) * a.sin(), cym - (r + 6.0 * s) * a.cos());
        seg(out, [ix, iy], [ox, oy], 2.2 * s, col);
    }
    if let (Some((g, a)), Some(an)) = (v.grade.as_ref(), v.anchor) {
        let [ax, ay] = to_screen(an, w, h);
        let a = a.clamp(0.0, 1.0);
        let c = if g.starts_with("PERFECT") || g.starts_with("EXCELLENT") { [0.45, 1.0, 0.55, a] } else { [1.0, 1.0, 1.0, 0.9 * a] };
        txt(out, fs, g, ax, ay - 92.0 * s, 12.0 * s, c, Align::Center, true);
    }
    // ================= box score
    if v.over {
        box_score(out, hud, fb, fs, v, w, h, s);
    }
}

fn intro(out: &mut Vec<UiQuad>, hud: &Hud, fb: &FontAtlas, fs: &FontAtlas, v: &LookHud174, w: f32, h: f32, s: f32) {
    let t = v.intro_t;
    let fade = if t > 3.6 { (1.0 - (t - 3.6) / 0.5).max(0.0) } else { 1.0 };
    let cy = h * 0.62;
    let ph = 84.0 * s;
    let pw = 300.0 * s;
    let gap = 52.0 * s;
    // letterbox bars (broadcast open)
    let bar = 54.0 * s * ease(t / 0.5) * fade;
    out.push(UiQuad::solid(0.0, 0.0, w, bar, [0.0, 0.0, 0.0, 1.0]));
    out.push(UiQuad::solid(0.0, h - bar, w, bar, [0.0, 0.0, 0.0, 1.0]));
    for i in 0..2 {
        let tm = &v.teams[i];
        let k = ease((t - 0.25 - i as f32 * 0.12) / 0.45);
        let dir = if i == 0 { -1.0 } else { 1.0 };
        let x = if i == 0 { w * 0.5 - gap * 0.5 - pw } else { w * 0.5 + gap * 0.5 } + dir * (1.0 - k) * w * 0.5;
        let a = fade * k.min(1.0);
        out.push(UiQuad::solid(x - 3.0 * s, cy - ph * 0.5 - 3.0 * s, pw + 6.0 * s, ph + 6.0 * s, [0.0, 0.0, 0.0, 0.45 * a]));
        panel(out, x, cy - ph * 0.5, pw, ph, tm.prim, 0.97 * a, s);
        let ex = if i == 0 { x } else { x + pw - 6.0 * s };
        out.push(UiQuad::solid(ex, cy - ph * 0.5, 6.0 * s, ph, rgba(tm.sec, a)));
        let ix = if i == 0 { x + 14.0 * s + ph * 0.42 } else { x + pw - 14.0 * s - ph * 0.42 };
        if gang_icon(tm.gang).is_some() {
            out.push(UiQuad::solid(ix - ph * 0.42, cy - ph * 0.42, ph * 0.84, ph * 0.84, rgba(mul(tm.prim, 0.5), 0.9 * a)));
            icon(out, hud, tm.gang, ix, cy, ph * 0.74, a);
        }
        let ic = ink(tm.prim);
        let (tx, al) = if i == 0 { (x + pw - 16.0 * s, Align::Right) } else { (x + 16.0 * s, Align::Left) };
        txt(out, fb, &tm.tag, tx, cy - 8.0 * s, 30.0 * s, [ic[0], ic[1], ic[2], a], al, false);
        txt(out, fs, &tm.name, tx, cy + 24.0 * s, 11.0 * s, [ic[0], ic[1], ic[2], 0.8 * a], al, false);
    }
    let kv = ease((t - 0.7) / 0.3) * fade;
    out.push(UiQuad::solid(w * 0.5 - 20.0 * s, cy - 20.0 * s, 40.0 * s, 40.0 * s, [0.04, 0.04, 0.05, 0.95 * kv]).rotated(std::f32::consts::FRAC_PI_4));
    txt(out, fb, "VS", w * 0.5, cy + 1.0 * s, 18.0 * s, [1.0, 1.0, 1.0, kv], Align::Center, false);
    let ks = ease((t - 1.0) / 0.4) * fade;
    let mode = if v.mode == 3 { "3 ON 3" } else { "1 ON 1" };
    let line = format!("{mode}   PROJECTS COURT   FIRST TO {}", v.target);
    let lw = width(fs, &line, 12.0 * s) + 36.0 * s;
    let ly = cy + ph * 0.5 + 26.0 * s;
    out.push(UiQuad::solid(w * 0.5 - lw * 0.5, ly - 13.0 * s, lw, 26.0 * s, [0.03, 0.03, 0.04, 0.9 * ks]));
    txt(out, fs, &line, w * 0.5, ly, 12.0 * s, [1.0, 1.0, 1.0, ks], Align::Center, false);
}

fn box_score(out: &mut Vec<UiQuad>, hud: &Hud, fb: &FontAtlas, fs: &FontAtlas, v: &LookHud174, w: f32, h: f32, s: f32) {
    // first 2.6 s: the hero shot with a 'FINAL' lower third, then the box score
    if v.over_t < 2.6 {
        let tm = &v.teams[(v.winner as usize).min(1)];
        let a = ease(v.over_t / 0.35) * (1.0 - ((v.over_t - 2.3) / 0.3).clamp(0.0, 1.0));
        let pw = 340.0 * s;
        let ph = 58.0 * s;
        let x = (w - pw) * 0.5;
        let y = h * 0.70;
        out.push(UiQuad::solid(x - 3.0 * s, y - 3.0 * s, pw + 6.0 * s, ph + 6.0 * s, [0.0, 0.0, 0.0, 0.4 * a]));
        panel(out, x, y, pw, ph * 0.66, tm.prim, 0.97 * a, s);
        out.push(UiQuad::solid(x, y + ph * 0.66, pw, ph * 0.34, [0.04, 0.04, 0.05, 0.95 * a]));
        out.push(UiQuad::solid(x, y, 6.0 * s, ph, rgba(tm.sec, a)));
        let ic = ink(tm.prim);
        icon(out, hud, tm.gang, x + 32.0 * s, y + ph * 0.33, 30.0 * s, a);
        txt(out, fb, &format!("{} WIN", tm.tag), x + 56.0 * s, y + ph * 0.34, 22.0 * s, [ic[0], ic[1], ic[2], a], Align::Left, false);
        let line = format!("FINAL   {} {}  -  {} {}", v.teams[0].tag, v.score[0], v.score[1], v.teams[1].tag);
        txt(out, fs, &line, x + pw * 0.5, y + ph * 0.83, 10.5 * s, [1.0, 1.0, 1.0, 0.9 * a], Align::Center, false);
        return;
    }
    let k = ease((v.over_t - 2.6) / 0.5);
    if k <= 0.0 {
        return;
    }
    out.push(UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.45 * k]));
    let pw = 560.0 * s;
    let rows = v.players.len().max(2);
    let rh = 26.0 * s;
    let head = 92.0 * s;
    let ph = head + 30.0 * s + rh * (rows as f32 + 1.0) + 16.0 * s;
    let x = (w - pw) * 0.5;
    let y = (h - ph) * 0.5 + (1.0 - k) * 30.0 * s;
    let a = k;
    out.push(UiQuad::solid(x - 3.0 * s, y - 3.0 * s, pw + 6.0 * s, ph + 6.0 * s, [0.0, 0.0, 0.0, 0.5 * a]));
    out.push(UiQuad::solid(x, y, pw, ph, [0.06, 0.065, 0.08, 0.96 * a]));
    // header: two team halves with the score
    for i in 0..2 {
        let tm = &v.teams[i];
        let hx = x + pw * 0.5 * i as f32;
        panel(out, hx, y, pw * 0.5, head, tm.prim, 0.97 * a, s);
        let ic = ink(tm.prim);
        let lx = if i == 0 { hx + 40.0 * s } else { hx + pw * 0.5 - 40.0 * s };
        icon(out, hud, tm.gang, lx, y + head * 0.5, 50.0 * s, a);
        let (tx, al) = if i == 0 { (hx + 74.0 * s, Align::Left) } else { (hx + pw * 0.5 - 74.0 * s, Align::Right) };
        txt(out, fb, &tm.tag, tx, y + head * 0.36, 20.0 * s, [ic[0], ic[1], ic[2], a], al, false);
        let won = v.winner as usize == i;
        txt(out, fs, if won { "WIN" } else { "LOSS" }, tx, y + head * 0.66, 10.0 * s, [ic[0], ic[1], ic[2], 0.8 * a], al, false);
        let (sx, sal) = if i == 0 { (hx + pw * 0.5 - 22.0 * s, Align::Right) } else { (hx + 22.0 * s, Align::Left) };
        txt(out, fb, &v.score[i].to_string(), sx, y + head * 0.52, 40.0 * s, [ic[0], ic[1], ic[2], a], sal, false);
    }
    out.push(UiQuad::solid(x + pw * 0.5 - 1.0 * s, y, 2.0 * s, head, [0.0, 0.0, 0.0, 0.5 * a]));
    txt(out, fs, "FINAL", x + pw * 0.5, y + head + 15.0 * s, 11.0 * s, [1.0, 0.8, 0.3, a], Align::Center, false);
    // table
    let cols = ["PTS", "REB", "AST", "STL", "BLK"];
    let ty = y + head + 30.0 * s;
    let cx0 = x + 250.0 * s;
    let cstep = 56.0 * s;
    out.push(UiQuad::solid(x + 12.0 * s, ty, pw - 24.0 * s, rh, [1.0, 1.0, 1.0, 0.06 * a]));
    txt(out, fs, "PLAYER", x + 26.0 * s, ty + rh * 0.5, 10.0 * s, [0.7, 0.7, 0.75, a], Align::Left, false);
    for (j, c) in cols.iter().enumerate() {
        txt(out, fs, c, cx0 + cstep * j as f32, ty + rh * 0.5, 10.0 * s, [0.7, 0.7, 0.75, a], Align::Center, false);
    }
    let mut order: Vec<&PlayerHud174> = v.players.iter().collect();
    order.sort_by_key(|p| p.team);
    for (r, p) in order.iter().enumerate() {
        let ry = ty + rh * (r as f32 + 1.0);
        let tm = &v.teams[(p.team as usize).min(1)];
        if r % 2 == 1 {
            out.push(UiQuad::solid(x + 12.0 * s, ry, pw - 24.0 * s, rh, [1.0, 1.0, 1.0, 0.03 * a]));
        }
        out.push(UiQuad::solid(x + 12.0 * s, ry + 4.0 * s, 4.0 * s, rh - 8.0 * s, rgba(tm.sec, a)));
        let nc = if p.user { [1.0, 0.86, 0.35, a] } else { [1.0, 1.0, 1.0, 0.95 * a] };
        txt(out, fs, &p.name, x + 26.0 * s, ry + rh * 0.5, 12.0 * s, nc, Align::Left, false);
        for j in 0..5 {
            let best = order.iter().map(|q| q.stats[j]).max().unwrap_or(0);
            let c = if p.stats[j] > 0 && p.stats[j] == best { [1.0, 1.0, 1.0, a] } else { [0.78, 0.78, 0.82, 0.9 * a] };
            txt(out, fb, &p.stats[j].to_string(), cx0 + cstep * j as f32, ry + rh * 0.54, 15.0 * s, c, Align::Center, false);
        }
    }
}

fn menu(out: &mut Vec<UiQuad>, hud: &Hud, fb: &FontAtlas, fs: &FontAtlas, title: &str, items: &[String], sel: usize, w: f32, h: f32, s: f32, train: bool) {
    let pw = 420.0 * s;
    let rh = 40.0 * s;
    let head = 62.0 * s;
    let ph = head + rh * items.len() as f32 + 46.0 * s;
    let x = (w - pw) * 0.5;
    let y = (h - ph) * 0.5;
    out.push(UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.35]));
    out.push(UiQuad::solid(x - 3.0 * s, y - 3.0 * s, pw + 6.0 * s, ph + 6.0 * s, [0.0, 0.0, 0.0, 0.5]));
    out.push(UiQuad::solid(x, y, pw, ph, [0.06, 0.065, 0.08, 0.96]));
    panel(out, x, y, pw, head, [0.40, 0.17, 0.58], 0.98, s);
    out.push(UiQuad::solid(x, y + head - 3.0 * s, pw, 3.0 * s, [0.98, 0.78, 0.22, 1.0]));
    icon(out, hud, 0, x + 34.0 * s, y + head * 0.5, 44.0 * s, 1.0);
    txt(out, fb, if title.is_empty() { "PROJECTS COURT" } else { title }, x + 66.0 * s, y + head * 0.40, 20.0 * s, [1.0; 4], Align::Left, false);
    txt(out, fs, if train { "PURCHASE RIDE" } else { "PICK YOUR GAME" }, x + 66.0 * s, y + head * 0.76, 10.0 * s, [1.0, 1.0, 1.0, 0.75], Align::Left, false);
    for (i, it) in items.iter().enumerate() {
        let ry = y + head + 8.0 * s + rh * i as f32;
        let up = it.to_ascii_uppercase();
        let g = if up.contains("VICE") { 1 } else if up.contains("CARNALES") { 2 } else if up.contains("ROLLERZ") { 3 } else { 4 };
        let col = match g { 1 => [0.97, 0.76, 0.12], 2 => [0.80, 0.10, 0.12], 3 => [0.16, 0.38, 0.88], _ => [0.45, 0.47, 0.52] };
        let on = i == sel;
        if on {
            out.push(UiQuad::solid(x + 10.0 * s, ry, pw - 20.0 * s, rh - 4.0 * s, rgba(mul(col, 0.85), 0.95)));
            out.push(UiQuad::solid(x + 10.0 * s, ry, 4.0 * s, rh - 4.0 * s, [1.0; 4]));
        } else {
            out.push(UiQuad::solid(x + 10.0 * s, ry, pw - 20.0 * s, rh - 4.0 * s, [1.0, 1.0, 1.0, 0.04]));
            out.push(UiQuad::solid(x + 10.0 * s, ry, 4.0 * s, rh - 4.0 * s, rgba(col, 0.9)));
        }
        if !train && !icon(out, hud, g, x + 36.0 * s, ry + (rh - 4.0 * s) * 0.5, 30.0 * s, 1.0) {
            txt(out, fb, "1v1", x + 36.0 * s, ry + (rh - 4.0 * s) * 0.52, 11.0 * s, [1.0, 1.0, 1.0, 0.8], Align::Center, false);
        }
        let (mode, opp) = match up.split_once(" - ") { Some((a, b)) => (a.trim().to_string(), b.trim().to_string()), None => (String::new(), up.clone()) };
        let tx = if train { 26.0 } else { 62.0 }; // fix176
        let ic = if on { ink(mul(col, 0.85)) } else { [1.0, 1.0, 1.0, 0.92] };
        txt(out, fb, &opp, x + tx * s, ry + (rh - 4.0 * s) * 0.52, 15.0 * s, ic, Align::Left, false);
        txt(out, fs, &mode, x + pw - 22.0 * s, ry + (rh - 4.0 * s) * 0.52, 10.0 * s, [ic[0], ic[1], ic[2], 0.8], Align::Right, false);
    }
    txt(out, fs, if train { "W / S  PICK        E / SPACE  RIDE        BACKSPACE  BACK" } else { "W / S  PICK        E / SPACE  PLAY        BACKSPACE  BACK" }, x + pw * 0.5, y + ph - 18.0 * s, 9.5 * s, [0.75, 0.75, 0.8, 1.0], Align::Center, false);
}
