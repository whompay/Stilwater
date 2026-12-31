// SPDX-License-Identifier: Apache-2.0
//! shop30: retail store screen (Friendly Fire, Freckle Bitch's, ...).
//!
//! Evidence (VERIFIED): the retail strings name the pieces of the store screen:
//! title WPNSTOR_TITLE_FRIENDLY_FIRE "FRIENDLY FIRE", category tabs WPNCAT_*
//! (PISTOL, SMG, SHOTGUN, ...) / FB_SUBTITLE_FOOD, OWNED, Cost (STORE_PRICE),
//! Current Ammo / MAX, legend CONTROL_PURCHASE "PURCHASE" + CONTROL_BACK "BACK",
//! dialogs PURCHASING + STORE_TEXT_CONFIRM_PURCHASE_FULL, INSUFFICIENT FUNDS,
//! CONFIRM + WPNSTOR_LEAVE_FULL_FRIENDLY_FIRE; weapon names = US_Strings by weapon
//! name (beretta = "VICE 9"). The store art is the retail menu framework of
//! interface-backend.peg (hud_sheet_13 fleur `ui_menu_ornate_0`, gold selection bar
//! `ui_menu_text_selected`, hud_sheet_15 swirl plaques, LT/RT caps) with the
//! px_giantvar gold caps, the same framework as the player-creation screen whose
//! geometry was measured on retail frames (creator10/11).
//! Layout (GUESSED): the creator geometry (title band, tab bar, left panel centred
//! on x 360 with fleur dividers, gold bar rows, two legend rows), matching the
//! user's retail-style reference (s30_ref u4: menu panel left, player right).
//! All coordinates are in the 1280x720 reference space.

use crate::input_device::{self as idv, Act};
use crate::shops::StoreScreen;
use sr_ui::{Align, FontAtlas, Hud, UiQuad};

const S13: (&str, f32, f32) = ("hud_sheet_13.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const R_FLEUR: [f32; 4] = [2.0, 20.0, 257.0, 40.0];
const R_SELECT: [f32; 4] = [1.0, 108.0, 138.0, 21.0];
const R_SWIRL_WIDE: [f32; 4] = [231.0, 148.0, 283.0, 87.0];
const R_SWIRL_SMALL: [f32; 4] = [516.0, 153.0, 184.0, 62.0];
const R_LT: [f32; 4] = [2.0, 437.0, 60.0, 28.0];
const R_RT: [f32; 4] = [2.0, 476.0, 60.0, 28.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const TEXT: [f32; 4] = [0.95, 0.95, 0.95, 1.0];
const ROW_GREY: [f32; 4] = [0.36, 0.36, 0.36, 1.0];
const GOLD: [f32; 4] = [0.98, 0.78, 0.22, 1.0];

struct P<'a> {
    q: &'a mut Vec<UiQuad>,
    f: &'a FontAtlas,
    s: f32,
    ox: f32,
    w: f32,
    h: f32,
    art: bool,
}

impl P<'_> {
    fn x(&self, x: f32) -> f32 {
        self.ox + x * self.s
    }
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let q = UiQuad::solid(self.x(x), y * self.s, w * self.s, h * self.s, c);
        self.q.push(q);
    }
    fn spr(&mut self, sheet: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let mut u = UiQuad::solid(self.x(x), y * self.s, w * self.s, h * self.s, c);
        u.texture = Some(sheet.0.to_owned());
        u.uv = sr_ui::rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
        self.q.push(u);
    }
    fn px(&self, cap: f32) -> f32 {
        cap * self.s / 0.68
    }
    fn measure(&self, t: &str, cap: f32) -> f32 {
        self.f.font.measure(t) * self.px(cap) / self.f.font.height().max(1) as f32 / self.s
    }
    /// Text centred vertically on `yc`; align -1 left, 0 centre, 1 right.
    fn text(&mut self, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], align: i32, shadow: bool) {
        let px = self.px(cap);
        let x0 = self.x(x) - self.measure(t, cap) * self.s * (align + 1) as f32 * 0.5;
        let y0 = yc * self.s - px * 0.56;
        if shadow {
            sr_ui::text(self.q, self.f, t, x0 + 1.5 * self.s, y0 + 1.5 * self.s, px, [0.0, 0.0, 0.0, c[3] * 0.85], Align::Left);
        }
        sr_ui::text(self.q, self.f, t, x0, y0, px, c, Align::Left);
    }
    fn big_w(&self, t: &str, cap: f32) -> f32 {
        match crate::creator::ui_art().and_then(|a| a.gold.as_ref()) {
            Some(g) => g.font.measure(t) * (cap * self.s / 0.62) / g.font.height().max(1) as f32 / self.s,
            None => self.measure(t, cap),
        }
    }
    /// Gold (current) / silver bevel caps of the retail giant fonts.
    fn big(&mut self, t: &str, xc: f32, yc: f32, cap: f32, gold: bool) {
        let art = crate::creator::ui_art();
        match art.and_then(|a| if gold { a.gold.as_ref() } else { a.silver.as_ref() }) {
            Some(g) => {
                let px = cap * self.s / 0.62;
                let tw = g.font.measure(t) * px / g.font.height().max(1) as f32;
                let (x, y) = (self.x(xc) - tw * 0.5, yc * self.s - px * 0.52);
                if let Some(o) = art.and_then(|a| a.outline.as_ref()) {
                    sr_ui::text(self.q, o, t, x, y, px, [1.0, 1.0, 1.0, 0.9], Align::Left);
                }
                sr_ui::text(self.q, g, t, x, y, px, WHITE, Align::Left);
            }
            None => {
                let c = if gold { GOLD } else { [0.62, 0.62, 0.62, 1.0] };
                self.text(t, xc, yc, cap, c, 0, true);
            }
        }
    }
    fn fleur(&mut self, xc: f32, yc: f32) {
        if self.art {
            self.spr(S13, R_FLEUR, xc - 126.0, yc - 19.5, 252.0, 39.0, WHITE);
        } else {
            self.solid(xc - 126.0, yc - 0.75, 252.0, 1.5, [0.8, 0.8, 0.8, 0.9]);
        }
    }
    fn gold_bar(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if self.art {
            self.spr(S13, R_SELECT, x, y, w, h, WHITE);
        } else {
            self.solid(x, y, w, h, [0.96, 0.70, 0.18, 1.0]);
        }
    }
    /// Legend: glyph of the current device + label, left edge x; returns the right edge.
    fn hint(&mut self, a: Act, label: &str, x: f32, yc: f32, right: bool) -> f32 {
        let gw = idv::glyph_w(self.f, idv::glyph(a), 23.0 * self.s) / self.s;
        let lw = self.measure(label, 17.5);
        let x0 = if right { x - gw - 5.5 - lw } else { x };
        let (sx, sy) = (self.x(x0), yc * self.s);
        idv::draw_act(self.q, self.f, a, sx, sy, 23.0 * self.s, true);
        self.text(label, x0 + gw + 5.5, yc, 17.5, TEXT, -1, true);
        x0 + gw + 5.5 + lw
    }
}

/// shop30: quads of the retail store screen (drawn instead of the HUD while a store is open).
pub fn quads(hud: &Hud, st: &StoreScreen, w: f32, h: f32, out: &mut Vec<UiQuad>) {
    let Some(f) = hud.font_subtitle.as_ref().or(hud.font_big.as_ref()) else { return };
    let s = h / 720.0;
    let art = crate::creator::ui_art().is_some();
    let mut p = P { q: out, f, s, ox: (w - 1280.0 * s) * 0.5, w, h, art };
    use crate::store_mouse178::{self as mouse, Hit}; // ui178: click areas of what is drawn, window pixels
    mouse::begin(st.dialog.is_some());
    let ox = p.ox;
    let hit = |x: f32, y: f32, rw: f32, rh: f32, h: Hit| mouse::area([ox + x * s, y * s, rw * s, rh * s], h);

    // Bands: title band + rule, bottom fade + legend band (creator geometry, measured).
    p.q.push(UiQuad::solid(0.0, 0.0, w, 90.0 * s, [0.0, 0.0, 0.0, 0.55]));
    const N: usize = 12;
    for i in 0..N {
        let t = (i as f32 + 0.5) / N as f32;
        let ya = ((520.0 + 98.0 * i as f32 / N as f32) * s).round();
        let yb = ((520.0 + 98.0 * (i + 1) as f32 / N as f32) * s).round();
        p.q.push(UiQuad::solid(0.0, ya, w, (yb - ya).max(0.0), [0.0, 0.0, 0.0, 0.6 * t]));
    }
    let y618 = (618.0 * s).round();
    p.q.push(UiQuad::solid(0.0, y618, w, h - y618, [0.0, 0.0, 0.0, 0.7]));
    p.q.push(UiQuad::solid(0.0, 89.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
    p.q.push(UiQuad::solid(0.0, 617.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
    if art {
        p.spr(S15, R_SWIRL_WIDE, 405.0, 44.0, 470.0, 46.0, [0.25, 0.25, 0.25, 0.9]);
    }
    p.big(&st.title, 640.0, 66.0, 22.0, true);

    // Tab bar "<LT prev CURRENT next RT>" (only with more than one category).
    let n = st.tabs.len();
    if n > 1 {
        let cur = st.tab.min(n - 1);
        let (prev, next) = ((cur + n - 1) % n, (cur + 1) % n);
        let (cw, pw, nw) = (p.big_w(&st.tabs[cur], 19.0), p.big_w(&st.tabs[prev], 13.5), p.big_w(&st.tabs[next], 13.5));
        let gap = 24.0;
        let px_ = 640.0 - cw * 0.5 - gap - pw * 0.5;
        let nx = 640.0 + cw * 0.5 + gap + nw * 0.5;
        if n > 2 {
            p.big(&st.tabs[prev], px_, 112.0, 13.5, false);
            p.big(&st.tabs[next], nx, 112.0, 13.5, false);
        }
        p.big(&st.tabs[cur], 640.0, 112.0, 19.0, true);
        let (lx, rx) = if n > 2 { (px_ - pw * 0.5 - 16.0, nx + nw * 0.5 + 16.0) } else { (640.0 - cw * 0.5 - 16.0, 640.0 + cw * 0.5 + 16.0) };
        { // ui178: the caps and the neighbour names
            let (pl, nl) = if n > 2 { (px_ - pw * 0.5, nx - nw * 0.5) } else { (lx, rx) };
            hit(lx - 64.0, 94.0, (pl + if n > 2 { pw } else { 0.0 }) - lx + 64.0, 36.0, Hit::TabLeft);
            hit(nl, 94.0, rx + 64.0 - nl, 36.0, Hit::TabRight);
        }
        if idv::using_pad() && !idv::using_ps() && art { // pspad179
            p.spr(S15, R_LT, lx - 60.0, 98.0, 60.0, 28.0, WHITE);
            p.spr(S15, R_RT, rx, 98.0, 60.0, 28.0, WHITE);
        } else {
            let gw = idv::glyph_w(p.f, idv::glyph(Act::PageLeft), 24.0 * s) / s;
            let (sy, gh) = (112.0 * s, 24.0 * s);
            let (a, b) = (p.x(lx - gw), p.x(rx));
            idv::draw_act(p.q, p.f, Act::PageLeft, a, sy, gh, true);
            idv::draw_act(p.q, p.f, Act::PageRight, b, sy, gh, true);
        }
    }

    // Panel (left, centred on x 360 like the creator list): fleur, plaque title, rows, fleur.
    let (pl, pr) = (216.0, 504.0);
    let pitch = 27.67;
    const VISIBLE: usize = 10;
    let sel = st.rows.iter().position(|r| r.2).unwrap_or(0);
    let first_i = sel.saturating_sub(VISIBLE / 2).min(st.rows.len().saturating_sub(VISIBLE));
    let first_i = mouse::first_row(first_i, sel, st.rows.len(), VISIBLE); // ui178
    mouse::shown(first_i);
    let rows: Vec<&(String, String, bool)> = st.rows.iter().skip(first_i).take(VISIBLE).collect();
    let nr = rows.len().max(1) as f32;
    let info_h = if st.info.is_empty() { 0.0 } else { 14.0 + 22.0 * st.info.len() as f32 };
    let first = 352.5 - ((nr - 1.0) * pitch + 135.0 + info_h) * 0.5 + 87.0;
    // dark backing so the list reads over the store interior (GUESSED, retail creator has the black room)
    let top = first - 87.0;
    let bottom = first + (nr - 1.0) * pitch + 48.0 + info_h;
    if !st.rows.is_empty() { // cam143: a screen that only asks a question (surgeon entry) has no list
    p.solid(pl - 8.0, top, pr - pl + 16.0, bottom - top, [0.0, 0.0, 0.0, 0.62]);
    p.fleur(360.0, top);
    mouse::panel([ox + (pl - 8.0) * s, top * s, (pr - pl + 16.0) * s, (bottom - top) * s]); // ui178
    if art {
        p.spr(S15, R_SWIRL_SMALL, 237.0, first - 64.0, 246.0, 44.0, [0.5, 0.5, 0.5, 0.9]);
    }
    let header = st.tabs.get(st.tab).cloned().unwrap_or_else(|| st.title.clone());
    p.big(&header, 360.0, first - 42.0, 17.0, true);
    p.solid(pl, first - 16.5, pr - pl, 1.5, [0.80, 0.80, 0.80, 0.9]);
    for (i, (name, price, selected)) in rows.iter().enumerate() {
        let yc = first + i as f32 * pitch;
        hit(pl, yc - pitch * 0.5, pr - pl, pitch, Hit::Row((first_i + i) as i32 - sel as i32)); // ui178
        let tc = if *selected {
            p.gold_bar(pl, yc - 13.5, pr - pl, 27.0);
            [0.0, 0.0, 0.0, 1.0]
        } else {
            ROW_GREY
        };
        let cap = if *selected { 18.0 } else { 15.0 };
        p.text(name, pl + 4.0, yc, cap, tc, -1, false);
        if !price.is_empty() {
            p.text(price, pr - 6.0, yc, cap, tc, 1, false);
        }
    }
    let mut yb = first + (nr - 1.0) * pitch + 22.0;
    if !st.info.is_empty() {
        yb += 8.0;
        for (k, v) in &st.info {
            yb += 22.0;
            p.text(k, pl + 4.0, yb - 11.0, 14.0, TEXT, -1, true);
            p.text(v, pr - 6.0, yb - 11.0, 14.0, GOLD, 1, true);
        }
    }
    p.fleur(360.0, bottom);
    }

    // Legend: A PURCHASE (row 1 left), B BACK (row 2 left); cash right (GUESSED place).
    let e = p.hint(Act::Accept, &st.accept, 143.5, 596.0, false);
    hit(143.5, 583.0, e - 143.5, 26.0, Hit::Accept); // ui178
    let e = p.hint(Act::Back, &st.back, 163.5, 641.0, false);
    hit(163.5, 628.0, e - 163.5, 26.0, Hit::Back); // ui178
    if crate::shops::store_cam143::zoomable() { p.hint(Act::ZoomRotate, "ZOOM/ROTATE", 553.5, 641.0, false); } // cam143: retail CONTROL_ZOOM_AND_ROTATE (0x82309AD8 slot 5)
    let cash = format!("${}", st.cash);
    p.text(&cash, 1136.5, 596.0, 19.0, [0.55, 0.85, 0.35, 1.0], 1, true);

    // Dialog: retail-style box with fleur rules (creator confirm geometry, GUESSED).
    if let Some((title, text, yes, yes_no)) = &st.dialog {
        let lines: Vec<&str> = text.lines().collect();
        let bh = 150.0 + 26.0 * lines.len() as f32;
        let top = 352.5 - bh * 0.5;
        p.q.push(UiQuad::solid(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.35]));
        p.solid(340.0, top, 600.0, bh, [0.0, 0.0, 0.0, 0.88]);
        p.fleur(640.0, top);
        p.fleur(640.0, top + bh);
        p.big(title, 640.0, top + 36.0, 17.0, true);
        for (i, l) in lines.iter().enumerate() {
            p.text(l, 640.0, top + 72.0 + 26.0 * i as f32, 14.0, TEXT, 0, true);
        }
        let oy = top + bh - 34.0;
        if *yes_no {
            for (i, (label, on)) in [("YES", *yes), ("NO", !*yes)].iter().enumerate() {
                let xc = 560.0 + 160.0 * i as f32;
                let lw = p.measure(label, 15.0);
                let tc = if *on {
                    p.gold_bar(xc - lw * 0.5 - 24.0, oy - 13.5, lw + 48.0, 27.0);
                    [0.0, 0.0, 0.0, 1.0]
                } else {
                    ROW_GREY
                };
                p.text(label, xc, oy, 15.0, tc, 0, false);
                hit(xc - lw * 0.5 - 24.0, oy - 15.0, lw + 48.0, 30.0, Hit::Answer(*on)); // ui178
            }
        } else {
            let lw = p.measure("OK", 15.0);
            p.gold_bar(640.0 - lw * 0.5 - 24.0, oy - 13.5, lw + 48.0, 27.0);
            p.text("OK", 640.0, oy, 15.0, [0.0, 0.0, 0.0, 1.0], 0, false);
            hit(640.0 - lw * 0.5 - 24.0, oy - 15.0, lw + 48.0, 30.0, Hit::Answer(true)); // ui178
        }
    }
    p.q.retain(UiQuad::is_valid);
}
