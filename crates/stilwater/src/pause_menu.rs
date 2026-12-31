// SPDX-License-Identifier: Apache-2.0
//! front27: retail-style pause menu + confirm dialog (child module of frontend).
//!
//! Evidence (VERIFIED): retail bitmap_sheets.xtbl names the final menu art:
//! hud_sheet_15 `control_ltlb`/`control_rtrb` (tab arrows), `ui_menubase_*`;
//! hud_sheet_13 `ui_menu_ornate_0` (fleur),
//! `ui_menu_text_selected` (gold bar); hud_sheet_10 `ui_dialog_box_*` (9-slice
//! dialog frame with ornate corners). Strings PAUSEMENU_TITLE = "PAUSED",
//! PAUSEMENU_CAT_*, MENU_TITLE_CONFIRM, CONTROL_SELECT/BACK/RESUME/YES/NO.
//! px_pause_menu_base.peg holds EARLY (unused) pause art (TCRF), so it is not used.
//! Layout (GUESSED): the pause screen uses the same menu framework as the retail
//! player-creation screen (title band, "<LT prev CURRENT next RT>" tab bar,
//! fleur panel, two legend rows), whose positions were measured on retail frames.
//! All coordinates below are in the 1280x720 reference space.
//! STILWATER_OLD_PAUSE=1 = the previous pause / dialog drawing.

use super::*;
use crate::input_device::{self as idv, Act};
#[path = "mp3menu180.rs"]
pub(crate) mod mp3menu180; // play180: AUDIO PLAYER tab
#[path = "gfxmenu64.rs"]
mod gfxmenu64; // gfxmenu64: VISUALS menu drawing (uses this module's retail painter)

/// coord29 (pause28 item C): pause map zoom limits (1 = 1500 m across).
pub(crate) const ZOOM_MIN: f32 = 0.15;
pub(crate) const ZOOM_MAX: f32 = 6.0;

pub(crate) fn retail_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_OLD_PAUSE").map(|v| v != "1").unwrap_or(true))
}

const S13: (&str, f32, f32) = ("hud_sheet_13.tga", 512.0, 512.0);
const S15: (&str, f32, f32) = ("hud_sheet_15.tga", 768.0, 512.0);
const S10: (&str, f32, f32) = ("hud_sheet_10.tga", 512.0, 512.0);
// hud_sheet_13 (retail rects; creator10 trims)
const R_FLEUR: [f32; 4] = [2.0, 20.0, 257.0, 40.0];
const R_SELECT: [f32; 4] = [1.0, 108.0, 138.0, 21.0];
const R_ARROW_L: [f32; 4] = [261.0, 19.0, 16.0, 21.0];
const R_ARROW_R: [f32; 4] = [279.0, 19.0, 16.0, 21.0];
const R_BAR_GOLD: [f32; 4] = [1.0, 84.0, 254.0, 9.0];
const R_BAR_GREY: [f32; 4] = [1.0, 96.0, 254.0, 8.0];
const R_KNOB: [f32; 4] = [351.0, 19.0, 11.0, 21.0];
// hud_sheet_15
const R_SWIRL_WIDE: [f32; 4] = [231.0, 148.0, 283.0, 87.0];
const R_SWIRL_SMALL: [f32; 4] = [516.0, 153.0, 184.0, 62.0];
const R_LT: [f32; 4] = [2.0, 437.0, 60.0, 28.0];
const R_RT: [f32; 4] = [2.0, 476.0, 60.0, 28.0];
/// Map filters in PAUSE_MAP_FILTER_* order of the
/// filter icon set (bitmap_sheets.xtbl px_map_filt_ico_*_0 / _1).
const FILTERS: [&str; 9] = [
    "ALL", "MISSIONS", "ACTIVITIES", "STRONGHOLDS", "STORES", "CRIBS",
    "SAVE POINTS", "OBJECTIVES", "NONE",
];
/// hud_sheet_10 ui_dialog_box_* 9-slice [x, y] of the 22x22 tiles (tl t tr / l c r / bl b br).
const DLG: [[f32; 2]; 9] = [[433.0, 230.0], [456.0, 230.0], [479.0, 230.0], [433.0, 252.0], [456.0, 252.0], [479.0, 252.0], [433.0, 276.0], [456.0, 276.0], [479.0, 276.0]];

const WHITE_: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const TEXT: [f32; 4] = [0.95, 0.95, 0.95, 1.0];
const ROW_GREY: [f32; 4] = [0.36, 0.36, 0.36, 1.0];
const ROW_DIM: [f32; 4] = [0.24, 0.24, 0.24, 1.0];

/// 720p reference painter over screen pixels.
pub(crate) struct R<'a> {
    pub q: &'a mut Vec<UiQuad>,
    pub f: &'a FontAtlas,
    pub s: f32,
    pub ox: f32,
    oy: f32,
    pub w: f32,
    pub h: f32,
    pub hits: Vec<([f32; 4], usize)>,
}

impl<'a> R<'a> {
    pub fn new(q: &'a mut Vec<UiQuad>, f: &'a FontAtlas, w: f32, h: f32) -> Self {
        // hud88: fit the 1280x720 frame inside the window (was height-only: on 4:3 / 5:4 windows the sides ran off screen)
        let s = if crate::sr2_vint::hud88_on() { (h / 720.0).min(w / 1280.0) } else { h / 720.0 };
        let oy = if crate::sr2_vint::hud88_on() { (h - 720.0 * s) * 0.5 } else { 0.0 };
        Self { q, f, s, ox: (w - 1280.0 * s) * 0.5, oy, w, h, hits: Vec::new() }
    }
    fn x(&self, x: f32) -> f32 {
        self.ox + x * self.s
    }
    fn y(&self, y: f32) -> f32 {
        self.oy + y * self.s
    }
    fn solid(&mut self, x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let q = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        self.q.push(q);
    }
    fn full(&mut self, c: [f32; 4]) {
        self.q.push(UiQuad::solid(0.0, 0.0, self.w, self.h, c));
    }
    fn hit(&mut self, x: f32, y: f32, w: f32, h: f32, id: usize) {
        self.hits.push(([self.x(x), self.y(y), w * self.s, h * self.s], id));
    }
    fn spr(&mut self, sheet: (&str, f32, f32), r: [f32; 4], x: f32, y: f32, w: f32, h: f32, c: [f32; 4]) {
        let mut u = UiQuad::solid(self.x(x), self.y(y), w * self.s, h * self.s, c);
        u.texture = Some(sheet.0.to_owned());
        u.uv = sr_ui::rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
        self.q.push(u);
    }
    fn px(&self, cap: f32) -> f32 {
        cap * self.s / 0.68
    }
    pub fn measure(&self, t: &str, cap: f32) -> f32 {
        self.f.font.measure(t) * self.px(cap) / self.f.font.height().max(1) as f32 / self.s
    }
    /// Text centred vertically on `yc`; align -1 left, 0 centre, 1 right.
    pub fn text(&mut self, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], align: i32, shadow: bool) {
        let px = self.px(cap);
        let x0 = self.x(x) - self.measure(t, cap) * self.s * (align + 1) as f32 * 0.5;
        let y0 = self.y(yc) - px * 0.56;
        if shadow {
            sr_ui::text(self.q, self.f, t, x0 + 1.5 * self.s, y0 + 1.5 * self.s, px, [0.0, 0.0, 0.0, c[3] * 0.85], Align::Left);
        }
        sr_ui::text(self.q, self.f, t, x0, y0, px, c, Align::Left);
    }
    /// Gold (current) / silver bevel caps of the retail giant fonts.
    fn big_w(&self, t: &str, cap: f32) -> f32 {
        match crate::creator::ui_art().and_then(|a| a.gold.as_ref()) {
            Some(g) => g.font.measure(t) * (cap * self.s / 0.62) / g.font.height().max(1) as f32 / self.s,
            None => self.measure(t, cap),
        }
    }
    fn big(&mut self, t: &str, xc: f32, yc: f32, cap: f32, gold: bool) {
        let art = crate::creator::ui_art();
        let face = art.and_then(|a| if gold { a.gold.as_ref() } else { a.silver.as_ref() });
        match face {
            Some(g) => {
                let px = cap * self.s / 0.62;
                let tw = g.font.measure(t) * px / g.font.height().max(1) as f32;
                let (x, y) = (self.x(xc) - tw * 0.5, self.y(yc) - px * 0.52);
                if let Some(o) = art.and_then(|a| a.outline.as_ref()) {
                    sr_ui::text(self.q, o, t, x, y, px, [1.0, 1.0, 1.0, 0.9], Align::Left);
                }
                sr_ui::text(self.q, g, t, x, y, px, WHITE_, Align::Left);
            }
            None => {
                let c = if gold { [0.98, 0.78, 0.22, 1.0] } else { [0.62, 0.62, 0.62, 1.0] };
                self.text(t, xc, yc, cap, c, 0, true);
            }
        }
    }
    /// Button glyph (pad sprite or keyboard key cap, by the last input device), left edge x.
    fn glyph(&mut self, a: Act, x: f32, yc: f32, h: f32) -> f32 {
        let (sx, sy, sh) = (self.x(x), self.y(yc), h * self.s);
        idv::draw_act(self.q, self.f, a, sx, sy, sh, true) / self.s
    }
    fn glyph_w(&self, a: Act, h: f32) -> f32 {
        idv::glyph_w(self.f, idv::glyph(a), h * self.s) / self.s
    }
    fn fleur(&mut self, xc: f32, yc: f32) {
        self.spr(S13, R_FLEUR, xc - 126.0, yc - 19.5, 252.0, 39.0, WHITE_);
    }
    /// Retail menu frame: dark title band + rules, bottom legend band.
    fn frame(&mut self, title: &str) {
        let oy88 = self.oy; // hud88: 0 unless the window is narrower than 16:9 (letterboxed frame)
        if crate::sr2_vint::hud88_on() { let yb = (oy88 + 90.0 * self.s).round(); self.q.push(UiQuad::solid(0.0, 0.0, self.w, yb, [0.0, 0.0, 0.0, 0.55])); } // hud88: title band spans the whole width
        else { self.solid(0.0, 0.0, 1280.0, 90.0, [0.0, 0.0, 0.0, 0.55]); }
        const N: usize = 12;
        for i in 0..N {
            let t = (i as f32 + 0.5) / N as f32;
            let ya = oy88 + (520.0 + 98.0 * i as f32 / N as f32) * self.s;
            let yb = oy88 + (520.0 + 98.0 * (i + 1) as f32 / N as f32) * self.s;
            let (ya, yb) = (ya.round(), yb.round());
            self.q.push(UiQuad::solid(0.0, ya, self.w, (yb - ya).max(0.0), [0.0, 0.0, 0.0, 0.6 * t]));
        }
        let y618 = (oy88 + 618.0 * self.s).round();
        self.q.push(UiQuad::solid(0.0, y618, self.w, self.h - y618, [0.0, 0.0, 0.0, 0.7]));
        let (w, s) = (self.w, self.s);
        self.q.push(UiQuad::solid(0.0, oy88 + 89.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        self.q.push(UiQuad::solid(0.0, oy88 + 617.0 * s, w, 2.0 * s, [0.55, 0.55, 0.55, 0.9]));
        self.spr(S15, R_SWIRL_WIDE, 405.0, 44.0, 470.0, 46.0, [0.25, 0.25, 0.25, 0.9]);
        self.big(title, 640.0, 66.0, 22.0, true);
    }
    /// "<LT  prev  CURRENT  next  RT>" tab bar; hit ids 100+tab.
    fn tabs(&mut self, labels: &[&str], cur: usize) { self.tabs_at(labels, cur, 0.0) }
    /// map98: tab strip moved by dy (SR2 pause MAP tab: above the retail pause_map cellphone frame).
    fn tabs_at(&mut self, labels: &[&str], cur: usize, dy: f32) {
        let n = labels.len();
        let (prev, next) = ((cur + n - 1) % n, (cur + 1) % n);
        let (cw, pw, nw) = (self.big_w(labels[cur], 19.0), self.big_w(labels[prev], 13.5), self.big_w(labels[next], 13.5));
        let gap = 24.0;
        let px = 640.0 - cw * 0.5 - gap - pw * 0.5;
        let nx = 640.0 + cw * 0.5 + gap + nw * 0.5;
        let one57 = n == 2 && crate::sr2fix57::on("STILWATER_TABS57"); // sr2fix57: 2 tabs = the other tab only on the right (was on both sides)
        if !one57 { self.big(labels[prev], px, 112.0 + dy, 13.5, false); }
        self.big(labels[cur], 640.0, 112.0 + dy, 19.0, true);
        self.big(labels[next], nx, 112.0 + dy, 13.5, false);
        if !one57 { self.hit(px - pw * 0.5 - 6.0, 98.0 + dy, pw + 12.0, 28.0, 100 + prev); } // sr2fix57
        self.hit(nx - nw * 0.5 - 6.0, 98.0 + dy, nw + 12.0, 28.0, 100 + next);
        let lx = if one57 { 640.0 - cw * 0.5 - gap } else { px - pw * 0.5 - 16.0 }; // right edge of the left glyph // sr2fix57: 2 tabs = next to the current label
        let rx = nx + nw * 0.5 + 16.0;
        if idv::using_pad() && !idv::using_ps() { // pspad179: PlayStation = the generic arrow + glyph below
            // retail control_ltlb / control_rtrb (arrow + trigger cap)
            self.spr(S15, R_LT, lx - 60.0, 98.0 + dy, 60.0, 28.0, WHITE_);
            self.spr(S15, R_RT, rx, 98.0 + dy, 60.0, 28.0, WHITE_);
        } else {
            let gw = self.glyph_w(Act::PageLeft, 24.0);
            self.glyph(Act::PageLeft, lx - gw, 112.0 + dy, 24.0);
            self.spr(S13, R_ARROW_L, lx - gw - 14.0, 105.0 + dy, 10.0, 14.0, [0.9, 0.9, 0.9, 1.0]);
            self.glyph(Act::PageRight, rx, 112.0 + dy, 24.0);
            let gw = self.glyph_w(Act::PageRight, 24.0);
            self.spr(S13, R_ARROW_R, rx + gw + 4.0, 105.0 + dy, 10.0, 14.0, [0.9, 0.9, 0.9, 1.0]);
        }
        self.hit(lx - 64.0, 98.0 + dy, 64.0, 28.0, 200);
        self.hit(rx, 98.0 + dy, 64.0, 28.0, 201);
    }
    /// Legend item: glyph + label; returns the next x. right=true: ends at x.
    fn legend(&mut self, a: Act, label: &str, x: f32, yc: f32, right: bool) {
        let gh = 23.0;
        if right {
            let tw = self.measure(label, 17.5);
            let gw = self.glyph_w(a, gh);
            self.text(label, x - gw - 6.0, yc, 17.5, TEXT, 1, true);
            self.glyph(a, x - gw, yc, gh);
            let _ = tw;
        } else {
            let gw = self.glyph(a, x, yc, gh);
            self.text(label, x + gw + 6.0, yc, 17.5, TEXT, -1, true);
        }
    }
}

/// One menu row for the retail panel.
pub(crate) struct PRow<'s> {
    pub label: &'s str,
    pub value: Option<String>,
    pub slider: Option<f32>,
    pub selectable: bool,
}

/// Centred fleur panel (creator style). Returns hit rects (row ids).
fn panel(r: &mut R, header: &str, rows: &[PRow], cursor: usize, xc: f32) {
    let pitch = 27.67;
    let nr = rows.len().max(1) as f32;
    let wide = rows.iter().any(|r| r.value.is_some() || r.slider.is_some());
    let half = if wide { 190.0 } else { 135.0 };
    let (pl, pr) = (xc - half, xc + half);
    let first = 352.5 - ((nr - 1.0) * pitch + 135.0) * 0.5 + 87.0;
    // dark backing behind the list so it reads over the game (GUESSED alpha)
    r.solid(pl - 30.0, first - 100.0, pr - pl + 60.0, (nr - 1.0) * pitch + 170.0, [0.0, 0.0, 0.0, 0.45]);
    r.fleur(xc, first - 87.0);
    r.spr(S15, R_SWIRL_SMALL, xc - 123.0, first - 64.0, 246.0, 44.0, [0.5, 0.5, 0.5, 0.9]);
    r.big(&header.to_uppercase(), xc, first - 42.0, 17.0, true);
    r.solid(pl, first - 16.5, pr - pl, 1.5, [0.80, 0.80, 0.80, 0.9]);
    for (i, row) in rows.iter().enumerate() {
        let yc = first + i as f32 * pitch;
        let sel = i == cursor && row.selectable;
        if row.selectable {
            r.hit(pl, yc - 13.5, pr - pl, 27.0, i);
        }
        let tc = if sel {
            r.spr(S13, R_SELECT, pl, yc - 13.5, pr - pl, 27.0, WHITE_);
            [0.0, 0.0, 0.0, 1.0]
        } else if row.selectable {
            ROW_GREY
        } else {
            ROW_DIM
        };
        r.text(row.label, pl + 4.0, yc, if sel { 18.0 } else { 15.0 }, tc, -1, false);
        if let Some(t) = row.slider {
            let (bx, bw) = (pr - 150.0, 130.0);
            let t = t.clamp(0.0, 1.0);
            r.spr(S13, if sel { R_BAR_GOLD } else { R_BAR_GREY }, bx, yc - 3.5, bw, 7.0, WHITE_);
            r.spr(S13, R_KNOB, bx + bw * t - 4.0, yc - 8.0, 8.0, 16.0, WHITE_);
            let ac = if sel { [0.0, 0.0, 0.0, 1.0] } else { [0.35, 0.35, 0.35, 1.0] };
            r.spr(S13, R_ARROW_L, bx - 16.0, yc - 6.0, 9.0, 12.0, ac);
            r.spr(S13, R_ARROW_R, bx + bw + 7.0, yc - 6.0, 9.0, 12.0, ac);
        } else if let Some(v) = &row.value {
            r.text(&format!("<  {v}  >"), pr - 6.0, yc, 13.0, tc, 1, false);
        }
    }
    r.fleur(xc, first + (nr - 1.0) * pitch + 48.0);
}

impl Frontend {
    /// front27: retail-framework pause screen. Hits go to `p.hits`.
    pub(super) fn draw_pause_retail(&self, p: &mut Painter) {
        let Some(mf) = p.font else { return self.draw_pause(p) };
        let (w, h) = (p.w, p.h);
        let mut q = std::mem::take(&mut p.q);
        let mut r = R::new(&mut q, &mf.atlas, w, h);
        let map = self.pause_tab == TAB_MAP;
        if map && self.sr2_map_tab98() {
            // map98: SR2 pause MAP tab - the retail pause_map screen is drawn under this by sr2_map64 (gamesel56_ui);
            // only the pause tab strip here, above the cellphone frame (position GUESSED: retail swaps screens instead)
            let vis = self.pause_tabs();
            let labels: Vec<&str> = vis.iter().map(|&t| PAUSE_TABS[t]).collect();
            r.tabs_at(&labels, vis.iter().position(|&t| t == self.pause_tab).unwrap_or(0), -92.0);
        } else if map && crate::map55::on() {
            self.draw_map55(&mut r); // map55: retail SR1 pause map
        } else if map {
            self.draw_map(&mut r);
        } else {
            r.full([0.0, 0.0, 0.0, 0.62]);
            r.frame("PAUSED");
            // gamesel56: only the running game's tabs (SR2 mode: SAVE/LOAD + OPTIONS)
            let vis = self.pause_tabs();
            let labels: Vec<&str> = vis.iter().map(|&t| PAUSE_TABS[t]).collect();
            r.tabs(&labels, vis.iter().position(|&t| t == self.pause_tab).unwrap_or(0));
        }
        if let Some((title, body)) = self.pause_page().filter(|_| !map) {
            // INFO / HELP child page: fleur header + wrapped text (layout GUESSED)
            r.solid(300.0, 140.0, 680.0, 400.0, [0.0, 0.0, 0.0, 0.5]);
            r.fleur(640.0, 160.0);
            r.big(&title.to_uppercase(), 640.0, 188.0, 17.0, true);
            r.solid(340.0, 206.0, 600.0, 1.5, [0.80, 0.80, 0.80, 0.9]);
            let mut y = 228.0;
            let text = if body.trim().is_empty() { "No information available.".to_string() } else { body };
            for para in text.split('\n') {
                for line in wrap_r(&r, para.trim(), 580.0, 13.5) {
                    if y < 520.0 {
                        r.text(&line, 350.0, y, 13.5, [0.85, 0.85, 0.85, 1.0], -1, false);
                    }
                    y += 21.0;
                }
            }
            r.fleur(640.0, 535.0);
        } else if self.mp3_tab() {
            self.mp3_draw(&mut r); // play180: player / playlist editor + its own footer
        } else if !map {
            let rows = self.rows();
            let prs: Vec<PRow> = rows
                .iter()
                .map(|row| PRow {
                    label: &row.label,
                    value: match row.kind {
                        RowKind::Choice(c) => Some(c.to_owned()),
                        RowKind::Toggle(b) => Some(if b { "On".into() } else { "Off".into() }),
                        _ => None,
                    },
                    slider: if let RowKind::Slider(v) = row.kind { Some(v) } else { None },
                    selectable: row.kind != RowKind::Info,
                })
                .collect();
            let header = match (self.pause_tab, self.pause_sub) {
                (TAB_HELP, Some((c, None))) => self.help.get(c).map(|c| c.label.clone()).unwrap_or_default(),
                _ => PAUSE_TABS[self.pause_tab].to_owned(),
            };
            panel(&mut r, &header, &prs, self.cursor, 640.0);
        }
        if !map {
            if let Some((m, _)) = &self.toast {
                r.text(m, 640.0, 585.0, 13.0, TEXT, 0, true);
            }
            if !self.mp3_tab() { // play180
            r.legend(Act::Accept, "SELECT", 140.0, 596.0, false);
            r.legend(Act::Back, if self.pause_sub.is_some() { "BACK" } else { "RESUME" }, 160.0, 641.0, false);
            }
        }
        let hits = std::mem::take(&mut r.hits);
        drop(r);
        p.q = q;
        for (rect, id) in hits {
            let hit = match id {
                0..=99 => Hit::Row(id),
                // gamesel56: tab hits are indices into the visible tabs
                100..=199 => { let v = self.pause_tabs(); Hit::Tab(v[(id - 100).min(v.len() - 1)]) }
                200 | 201 => {
                    let v = self.pause_tabs();
                    let i = v.iter().position(|&t| t == self.pause_tab).unwrap_or(0);
                    Hit::Tab(v[if id == 200 { (i + v.len() - 1) % v.len() } else { (i + 1) % v.len() }])
                }
                300..=308 => Hit::Filter(id - 300),
                1000.. => Hit::Mp3(id - 1000), // play180
                _ => continue,
            };
            p.hits.push((rect, hit));
        }
    }

    /// front27: retail confirm dialog (frontend dialogs).
    pub(super) fn draw_dialog_retail(&self, p: &mut Painter, d: &Dialog) {
        let Some(mf) = p.font else { return self.draw_dialog(p, d) };
        let (w, h) = (p.w, p.h);
        let mut q = std::mem::take(&mut p.q);
        let title = if d.title == "NOTICE" || matches!(d.kind, DialogKind::Mp3Del | DialogKind::Mp3Note) /* play180 */ || d.title == "BROKEN MOD" /* mods176 */ { d.title } else { "CONFIRM" };
        let lines: Vec<&str> = d.text.split('\n').collect();
        let hits = dialog(&mut q, &mf.atlas, w, h, title, &lines, &d.buttons, d.cursor);
        p.q = q;
        for (rect, i) in hits {
            p.hits.push((rect, Hit::Button(i)));
        }
    }
}

fn wrap_r(r: &R, text: &str, max_w: f32, cap: f32) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        let cand = if line.is_empty() { word.to_owned() } else { format!("{line} {word}") };
        if r.measure(&cand, cap) > max_w && !line.is_empty() {
            out.push(std::mem::take(&mut line));
            line = word.to_owned();
        } else {
            line = cand;
        }
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

/// front27: the retail confirm box (hud_sheet_10 ui_dialog_box 9-slice, title,
/// centred message, vertical YES / NO list with the gold selection bar, A/B
/// legend). Sizes GUESSED (no retail capture). Returns (screen rect, button).
/// Shared by frontend dialogs and the player-creation confirm.
pub(crate) fn dialog(q: &mut Vec<UiQuad>, f: &FontAtlas, w: f32, h: f32, title: &str, lines: &[&str], buttons: &[&str], cursor: usize) -> Vec<([f32; 4], usize)> {
    let mut r = R::new(q, f, w, h);
    r.full([0.0, 0.0, 0.0, 0.45]);
    let bw = lines.iter().map(|l| r.measure(l, 14.0)).fold(300.0f32, f32::max) + 90.0;
    let bw = bw.max(title.len() as f32 * 16.0 + 60.0).clamp(380.0, 760.0); // play180: a long title (new playlist name) stays inside the frame
    let pitch = 27.67;
    let bh = 70.0 + lines.len() as f32 * 22.0 + 18.0 + buttons.len() as f32 * pitch + 56.0;
    let (bx, by) = (640.0 - bw * 0.5, 352.5 - bh * 0.5);
    // 9-slice: 22 px source tiles drawn at 22 ref px (corners), edges stretched.
    let t = 22.0;
    let sp = |r: &mut R, i: usize, x: f32, y: f32, ww: f32, hh: f32| {
        let [sx, sy] = DLG[i];
        // inset the stretched middles by half a texel (no bleeding from neighbours)
        let rr = if i == 0 || i == 2 || i == 6 || i == 8 { [sx, sy, 22.0, 22.0] } else { [sx + 0.5, sy + 0.5, 21.0, 21.0] };
        r.spr(S10, rr, x, y, ww, hh, WHITE_);
    };
    sp(&mut r, 4, bx + t, by + t, bw - 2.0 * t, bh - 2.0 * t);
    sp(&mut r, 1, bx + t, by, bw - 2.0 * t, t);
    sp(&mut r, 7, bx + t, by + bh - t, bw - 2.0 * t, t);
    sp(&mut r, 3, bx, by + t, t, bh - 2.0 * t);
    sp(&mut r, 5, bx + bw - t, by + t, t, bh - 2.0 * t);
    sp(&mut r, 0, bx, by, t, t);
    sp(&mut r, 2, bx + bw - t, by, t, t);
    sp(&mut r, 6, bx, by + bh - t, t, t);
    sp(&mut r, 8, bx + bw - t, by + bh - t, t, t);
    r.big(title, 640.0, by + 34.0, 16.0, true);
    r.solid(bx + 30.0, by + 52.0, bw - 60.0, 1.5, [0.80, 0.80, 0.80, 0.9]);
    let mut y = by + 76.0;
    for l in lines {
        r.text(l, 640.0, y, 14.0, TEXT, 0, true);
        y += 22.0;
    }
    y += 14.0;
    let (pl, pw) = (640.0 - 110.0, 220.0);
    for (i, b) in buttons.iter().enumerate() {
        let yc = y + i as f32 * pitch;
        r.hit(pl, yc - 13.5, pw, 27.0, i);
        if i == cursor {
            r.spr(S13, R_SELECT, pl, yc - 13.5, pw, 27.0, WHITE_);
            r.text(b, 640.0, yc, 18.0, [0.0, 0.0, 0.0, 1.0], 0, false);
        } else {
            r.text(b, 640.0, yc, 15.0, ROW_GREY, 0, false);
        }
    }
    let ly = by + bh - 30.0;
    r.legend(Act::Accept, "SELECT", bx + 34.0, ly, false);
    r.legend(Act::Back, "BACK", bx + bw - 34.0, ly, true);
    std::mem::take(&mut r.hits)
}


const MAP_ACCENT: [f32; 4] = [0.76, 0.64, 1.0, 1.0];
const MAP_PANEL: [f32; 4] = [0.10, 0.10, 0.15, 1.0];
const MAP_INK: [f32; 4] = [0.047, 0.048, 0.075, 1.0];
const MAP_RULE: [f32; 4] = [0.28, 0.26, 0.36, 1.0];

#[derive(Clone, Copy)]
pub(super) struct MapView {
    viewport: [f32; 4],
    painted: [f32; 4],
    centre: [f32; 2],
    metres_per_pixel: f32,
    scale: f32,
}

impl MapView {
    fn new(rect: [f32; 4], scale: f32, centre: [f32; 2], zoom: f32) -> Self {
        let [_, _, w, h] = rect;
        let proj = sr_ui::MapProjection::default();
        let fit = (1.0 / (w * proj.u_per_x)).max(1.0 / (h * proj.v_per_z));
        let metres_per_pixel = (1500.0 * zoom / w).min(fit);
        let [u, v] = proj.uv(centre[0], centre[1]);
        let du = (w * metres_per_pixel * proj.u_per_x * 0.5).min(0.5);
        let dv = (h * metres_per_pixel * proj.v_per_z * 0.5).min(0.5);
        let centre = [
            centre[0] + (u.clamp(du, 1.0 - du) - u) / proj.u_per_x,
            centre[1] + (v.clamp(dv, 1.0 - dv) - v) / proj.v_per_z,
        ];
        let [u, v] = proj.uv(centre[0], centre[1]);
        let cx = rect[0] + w * 0.5;
        let cy = rect[1] + h * 0.5;
        let left = (cx - u / (metres_per_pixel * proj.u_per_x)).max(rect[0]);
        let right = (cx + (1.0 - u) / (metres_per_pixel * proj.u_per_x)).min(rect[0] + w);
        let top = (cy - v / (metres_per_pixel * proj.v_per_z)).max(rect[1]);
        let bottom = (cy + (1.0 - v) / (metres_per_pixel * proj.v_per_z)).min(rect[1] + h);
        Self { viewport: rect, painted: [left, top, right - left, bottom - top], centre, metres_per_pixel, scale }
    }

    fn midpoint(self) -> [f32; 2] {
        let [x, y, w, h] = self.viewport;
        [x + w * 0.5, y + h * 0.5]
    }

    pub(super) fn contains(self, [px, py]: [f32; 2], inset: f32) -> bool {
        let [x, y, w, h] = self.painted;
        px >= x + inset && px <= x + w - inset && py >= y + inset && py <= y + h - inset
    }

    fn to_screen(self, [x, z]: [f32; 2]) -> [f32; 2] {
        let [cx, cy] = self.midpoint();
        [cx + (x - self.centre[0]) / self.metres_per_pixel,
         cy + (z - self.centre[1]) / self.metres_per_pixel]
    }

    fn to_world(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [cx, cy] = self.midpoint();
        [self.centre[0] + (x - cx) * self.metres_per_pixel,
         self.centre[1] + (y - cy) * self.metres_per_pixel]
    }
}

impl Frontend {
    fn map_centre(&self) -> [f32; 2] {
        [self.player_xz[0] + self.pause_pan[0], self.player_xz[1] + self.pause_pan[1]]
    }

    fn map_on_waypoint(&self, view: MapView, [x, y]: [f32; 2]) -> bool {
        self.user_waypoint.is_some_and(|point| {
            let [px, py] = view.to_screen(point);
            (x - px).hypot(y - py) <= 18.0 * view.scale
        })
    }

    fn draw_map(&self, r: &mut R) {
        use crate::mission::hud::{PERSONAL_TINT, WAYPOINT_TINT};
        r.s = (r.h / 720.0).min(r.w / 1280.0);
        r.ox = (r.w - 1280.0 * r.s) * 0.5;
        r.oy = (r.h - 720.0 * r.s) * 0.5;
        r.full(MAP_INK);
        r.solid(32.0, 29.0, 34.0, 3.0, MAP_ACCENT);
        r.text("STILWATER", 32.0, 65.0, 33.0, TEXT, -1, false);
        r.tabs(&PAUSE_TABS, self.pause_tab);
        r.solid(32.0, 137.0, 1216.0, 1.0, MAP_RULE);

        const X: f32 = 32.0;
        const Y: f32 = 151.0;
        const W: f32 = 948.0;
        const H: f32 = 473.0;
        let view = MapView::new([r.x(X), r.y(Y), W * r.s, H * r.s], r.s, self.map_centre(), self.pause_zoom);
        self.map_view.set(self.have_map.then_some(view));
        r.solid(X - 1.0, Y - 1.0, W + 2.0, H + 2.0, MAP_RULE);

        let mut hover = None;
        let objectives = self.pause_filter == 0 || self.pause_filter == crate::radar_pois::MAP_FILTER_OBJECTIVES as usize;
        let active_tint = if self.map_objective.is_some() { WAYPOINT_TINT } else { PERSONAL_TINT };
        if self.have_map {
            let proj = sr_ui::MapProjection::default();
            r.solid(X, Y, W, H, MAP_PANEL);
            let [x, y, w, h] = view.painted;
            let [xa, za] = view.to_world([x, y]);
            let [xb, zb] = view.to_world([x + w, y + h]);
            let [u0, v0] = proj.uv(xa, za);
            let [u1, v1] = proj.uv(xb, zb);
            let mut map = UiQuad::solid(x, y, w, h, [0.86, 0.86, 0.92, 1.0]);
            map.texture = Some(sr_ui::MAP_TEXTURE.1.to_owned());
            map.uv = sr_ui::rect_uv([u0, v0, u1, v1]);
            r.q.push(map);
            if objectives {
                let mut prev: Option<[f32; 2]> = None;
                for p in self.map_gps.iter() {
                    let point = view.to_screen([p.x, p.z]);
                    let size = 4.0 * r.s;
                    if view.contains(point, size)
                        && prev.is_none_or(|[x, y]| (point[0] - x).hypot(point[1] - y) > 8.0 * r.s)
                    {
                        r.q.push(UiQuad::solid(point[0] - size * 0.5, point[1] - size * 0.5, size, size, active_tint));
                        prev = Some(point);
                    }
                }
            }

            let [cx, cy] = view.midpoint();
            let mut nearest = 18.0 * r.s;
            let mut marker = |point, sprite: &sr_ui::Sprite, tint, label| {
                let [px, py] = view.to_screen(point);
                let size = 25.0 * r.s;
                if view.contains([px, py], size * 0.5) {
                    r.q.push(UiQuad::sprite_centered(sprite, px, py, size, size, tint));
                    let d = (px - cx).hypot(py - cy);
                    if d < nearest {
                        if let Some(label) = label { hover = Some(label); nearest = d; }
                    }
                }
            };
            for &(x, z, sprite, category) in &self.map_pois {
                if self.pause_filter == 0 || self.pause_filter == usize::from(category) {
                    let label = if sprite == sr_ui::sprites::BLIP_KILL { Some("MISSION TARGET") } else { crate::radar_pois::map_icon_label(&sprite) };
                    marker([x, z], &sprite, WHITE_, label);
                }
            }
            if objectives {
                if let Some(point) = self.map_objective {
                    marker(point, &sr_ui::sprites::BLIP_LOCATION, WAYPOINT_TINT, Some("MISSION OBJECTIVE"));
                }
                if let Some(point) = self.user_waypoint {
                    marker(point, &sr_ui::sprites::BLIP_WAYPOINT, PERSONAL_TINT, Some("PERSONAL WAYPOINT"));
                }
            }
            let [px, py] = view.to_screen(self.player_xz);
            if view.contains([px, py], 14.0 * r.s) {
                let [dx, dz] = self.player_dir;
                r.q.push(UiQuad::sprite_centered(&sr_ui::sprites::ARROW, px, py, 17.0 * r.s, 24.0 * r.s, MAP_ACCENT).rotated(dx.atan2(-dz)));
            }

            let cursor = if self.map_in_mission { [0.70, 0.70, 0.77, 1.0] } else { WHITE_ };
            for (dx, dy, w, h) in [(-15.0, -1.0, 9.0, 2.0), (6.0, -1.0, 9.0, 2.0), (-1.0, -15.0, 2.0, 9.0), (-1.0, 6.0, 2.0, 9.0)] {
                r.solid(X + W * 0.5 + dx - 1.0, Y + H * 0.5 + dy - 1.0, w + 2.0, h + 2.0, MAP_INK);
                r.solid(X + W * 0.5 + dx, Y + H * 0.5 + dy, w, h, cursor);
            }
        } else {
            r.solid(X, Y, W, H, MAP_PANEL);
            r.text("MAP UNAVAILABLE", X + W * 0.5, Y + H * 0.5, 17.0, TEXT, 0, false);
        }

        r.solid(996.0, Y, 252.0, H, MAP_PANEL);
        r.text("MAP FILTER", 1016.0, 177.0, 15.0, TEXT, -1, false);
        r.solid(1016.0, 196.0, 212.0, 1.0, MAP_RULE);
        for (i, label) in FILTERS.iter().enumerate() {
            let y = 204.0 + i as f32 * 34.0;
            let selected = self.pause_filter == i;
            if selected {
                r.solid(1008.0, y, 228.0, 31.0, [0.19, 0.16, 0.28, 1.0]);
                r.solid(1008.0, y, 3.0, 31.0, MAP_ACCENT);
            }
            r.text(label, 1021.0, y + 15.0, 14.0, if selected { MAP_ACCENT } else { TEXT }, -1, false);
            r.hit(1008.0, y, 228.0, 31.0, 300 + i);
        }
        r.solid(1016.0, 520.0, 212.0, 1.0, MAP_RULE);
        r.solid(1016.0, 542.0, 7.0, 7.0, WAYPOINT_TINT);
        r.text("MISSION OBJECTIVE", 1036.0, 545.0, 12.0, TEXT, -1, false);
        r.solid(1016.0, 570.0, 7.0, 7.0, PERSONAL_TINT);
        r.text("PERSONAL WAYPOINT", 1036.0, 573.0, 12.0, TEXT, -1, false);

        if let Some(label) = hover {
            r.text(label, X, 645.0, 15.0, MAP_ACCENT, -1, false);
        } else if self.map_in_mission {
            r.text("YOU CANNOT PLACE A WAYPOINT DURING A MISSION OR ACTIVITY!" /* fix176 #248: retail PAUSE_MAP_CANT_WAYPOINT_FULL */, X, 645.0, 13.0, TEXT, -1, false);
        }
        if self.have_map && !self.map_in_mission {
            let label = if self.map_on_waypoint(view, view.midpoint()) { "REMOVE WAYPOINT" } else { "SET WAYPOINT" };
            r.legend(Act::Accept, label, 32.0, 683.0, false);
        }
        let controls = if idv::using_ps() { "L STICK PAN   /   R STICK ZOOM   /   D-PAD FILTER" } else if idv::using_pad() { "LS PAN   /   RS ZOOM   /   D-PAD FILTER" } else { "WASD / DRAG PAN   /   WHEEL ZOOM   /   [ ] FILTER" };
        r.text(controls, 640.0, 683.0, 13.0, TEXT, 0, false);
        r.legend(Act::Back, "RESUME", 1248.0, 683.0, true);
    }

    fn map_live(&self) -> bool {
        self.screen == Screen::Pause && self.pause_tab == TAB_MAP && retail_on() && self.dialog.is_none()
    }

    /// pause29: map tab live (pad wiring, QA).
    pub fn map_open(&self) -> bool { self.map_live() }
    /// pause29: QA hook for map_accept (waypoint at a screen point / the crosshair).
    pub fn map_accept_pub(&mut self, at: Option<[f32; 2]>) { self.map_accept(at) }

    /// Per frame: open/close bookkeeping, held-key / stick pan, trigger zoom.
    pub(super) fn map_tick(&mut self, dt: f32) {
        if !self.map_live() {
            self.map_was_open = false;
            self.map_held = [false; 4];
            self.map_drag = None;
            self.map_view.set(None);
            return;
        }
        if !self.map_was_open {
            self.map_was_open = true;
            self.pause_pan = [0.0, 0.0]; // retail: the map opens centred on the player
            // map55 QA: STILWATER_MAP55_WP="x z" puts a personal waypoint there on the first open
            if let Some([x, z]) = std::env::var("STILWATER_MAP55_WP").ok().and_then(|v| {
                let f: Vec<f32> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
                (f.len() == 2).then(|| [f[0], f[1]])
            }) {
                if self.user_waypoint.is_none() && crate::map55::on() { self.user_waypoint = Some([x, z]); }
            }
            // map55 QA: STILWATER_MAP55_FILTER=<retail strip index 0..7>, STILWATER_MAP55_ZOOM=<s 0.2..1> on open
            if crate::map55::on() {
                if let Some(i) = std::env::var("STILWATER_MAP55_FILTER").ok().and_then(|v| v.trim().parse::<usize>().ok()) { self.pause_filter = STRIP55[i % 8]; }
                if let Some(z) = std::env::var("STILWATER_MAP55_ZOOM").ok().and_then(|v| v.trim().parse::<f32>().ok()) { self.pause_zoom = z.clamp(S55_MIN, S55_MAX); }
            }
        }
        if crate::map55::on() {
            // map55: retail pan = axis^3 * 320 / s m/s (keys = full deflection), zoom s *= 1.2^(axis^3) per 1/30 s
            let [u, d, l, rr] = self.map_held;
            let cube = |v: f32| v * v * v;
            let px = ((rr as i32 - l as i32) as f32 + cube(self.map_pad[0])).clamp(-1.0, 1.0);
            let py = ((d as i32 - u as i32) as f32 + cube(self.map_pad[1])).clamp(-1.0, 1.0);
            let s = self.pause_zoom.clamp(S55_MIN, S55_MAX);
            self.pause_pan[0] += px * 320.0 / s * dt;
            self.pause_pan[1] += py * 320.0 / s * dt;
            if self.map_pad[2].abs() > 0.05 {
                self.pause_zoom = (s * 1.2f32.powf(-cube(self.map_pad[2]) * 30.0 * dt)).clamp(S55_MIN, S55_MAX);
            } else {
                self.pause_zoom = s;
            }
            if let Some(view) = self.map_view.get() {
                let [x, z] = MapView::retail(view.viewport, view.scale, self.map_centre(), self.pause_zoom).centre;
                self.pause_pan = [x - self.player_xz[0], z - self.player_xz[1]];
            }
            return;
        }
        let [u, d, l, rr] = self.map_held;
        let mut px = (rr as i32 - l as i32) as f32 + self.map_pad[0];
        let mut py = (d as i32 - u as i32) as f32 + self.map_pad[1];
        let n = (px * px + py * py).sqrt();
        if n > 1.0 { px /= n; py /= n; }
        let rate = 0.6 * 1500.0 * self.pause_zoom;
        self.pause_pan[0] += px * rate * dt;
        self.pause_pan[1] += py * rate * dt;
        if self.map_pad[2].abs() > 0.05 {
            self.pause_zoom = (self.pause_zoom * (1.0 + self.map_pad[2] * 1.5 * dt)).clamp(ZOOM_MIN, ZOOM_MAX);
        }
        if let Some(view) = self.map_view.get() {
            let [x, z] = MapView::new(view.viewport, view.scale, self.map_centre(), self.pause_zoom).centre;
            self.pause_pan = [x - self.player_xz[0], z - self.player_xz[1]];
        }
    }

    /// Keys on the map: WASD / arrows pan (held), +/- / PageUp/PageDown zoom, [ ] filter. True = consumed.
    pub fn map_key(&mut self, code: winit::keyboard::KeyCode, pressed: bool) -> bool {
        use winit::keyboard::KeyCode as K;
        if !self.map_live() { return false; }
        let i = match code {
            K::KeyW | K::ArrowUp => 0,
            K::KeyS | K::ArrowDown => 1,
            K::KeyA | K::ArrowLeft => 2,
            K::KeyD | K::ArrowRight => 3,
            K::Equal | K::NumpadAdd | K::PageUp | K::NumpadSubtract | K::Minus | K::PageDown => {
                if pressed {
                    let zin = matches!(code, K::Equal | K::NumpadAdd | K::PageUp);
                    if crate::map55::on() {
                        self.pause_zoom = (self.pause_zoom * if zin { 1.25 } else { 0.8 }).clamp(S55_MIN, S55_MAX);
                        return true;
                    }
                    self.pause_zoom = (self.pause_zoom * if zin { 1.0 / 1.25 } else { 1.25 }).clamp(ZOOM_MIN, ZOOM_MAX);
                }
                return true;
            }
            K::BracketLeft | K::BracketRight => {
                if pressed && crate::map55::on() { self.map_filter_step55(code == K::BracketRight); }
                else if pressed { self.pause_filter = (self.pause_filter + if code == K::BracketLeft { 8 } else { 1 }) % 9; }
                return true;
            }
            _ => return false,
        };
        self.map_held[i] = pressed;
        true
    }

    /// Mouse move while dragging the map: pan. True = consumed.
    pub(super) fn map_mouse_move(&mut self, x: f32, y: f32) -> bool {
        let Some((last, moved)) = self.map_drag else { return false };
        let Some(view) = self.map_view.get().filter(|_| self.map_live()) else {
            self.map_drag = None;
            return false;
        };
        let (dx, dy) = (x - last[0], y - last[1]);
        if moved || dx.hypot(dy) >= 6.0 * view.scale {
            self.pause_pan[0] -= dx * view.metres_per_pixel;
            self.pause_pan[1] -= dy * view.metres_per_pixel;
            self.map_drag = Some(([x, y], true));
        }
        true
    }

    /// Left button released: end a drag; a click without movement sets / removes the waypoint there.
    pub fn mouse_up(&mut self) {
        crate::sr2_map64::drag98(None); // map98c: SR2 pause MAP tab drag end
        if let Some((_, false)) = self.map_drag.take() {
            self.map_accept(Some(self.mouse));
        }
    }

    /// Set or remove a waypoint at the visible cursor or at the mouse position.
    pub(super) fn map_accept(&mut self, at: Option<[f32; 2]>) {
        let Some(view) = self.map_view.get().filter(|_| self.map_live() && !self.map_in_mission)
        else { return };
        let point = at.unwrap_or_else(|| view.midpoint());
        if view.contains(point, 0.0) {
            // map55: retail uses the hovered POI's position when the crosshair is over one
            let snap = if crate::map55::on() && at.is_none() { HOVER55.with(|h| h.get()) } else { None };
            self.user_waypoint = if self.map_on_waypoint(view, point) { None } else { Some(snap.unwrap_or_else(|| view.to_world(point))) };
            log::debug!("map waypoint {:?}", self.user_waypoint);
        }
    }
}

#[cfg(test)]
mod map_tests {
    use super::*;

    #[test]
    fn map_clicks_round_trip_and_stay_inside_the_painted_map() {
        let view = MapView::new([32.0, 151.0, 948.0, 473.0], 1.0, [1000.0, -1500.0], 0.7);
        let point = [600.0, 300.0];
        let round_trip = view.to_screen(view.to_world(point));
        assert!((round_trip[0] - point[0]).abs() < 0.001);
        assert!((round_trip[1] - point[1]).abs() < 0.001);

        let overview = MapView::new(view.viewport, 1.0, [1000.0, -1500.0], ZOOM_MAX);
        assert!(!overview.contains([40.0, 300.0], 0.0));
        let [x, y, w, h] = overview.painted;
        let proj = sr_ui::MapProjection::default();
        let [left, top] = overview.to_world([x, y]);
        let [right, bottom] = overview.to_world([x + w, y + h]);
        for (actual, expected) in proj.uv(left, top).into_iter().zip([0.0, 0.0])
            .chain(proj.uv(right, bottom).into_iter().zip([1.0, 1.0]))
        {
            assert!((actual - expected).abs() < 0.001);
        }
    }

    #[test]
    fn personal_waypoint_toggles_at_the_pin_and_locks_during_missions() {
        if !retail_on() {
            return;
        }
        let mut front = Frontend::new(Screen::InGame);
        front.pause();
        let view = MapView::new([32.0, 151.0, 948.0, 473.0], 1.0, [100.0, 100.0], 1.0);
        front.map_view.set(Some(view));
        front.map_accept(Some([600.0, 320.0]));
        assert_eq!(front.user_waypoint, Some(view.to_world([600.0, 320.0])));
        front.map_accept(Some([600.0, 320.0]));
        assert!(front.user_waypoint.is_none());
        front.map_in_mission = true;
        front.map_accept(None);
        assert!(front.user_waypoint.is_none());
    }
}

// ---------------------------------------------------------------------------------------------
// map55 (session 55, user item 5): the retail SR1 pause map, measured on real retail captures
// (_release_test/SaintsRowPC/bench_results/map55r_*.png, docs/agent_notes/map55.md). 720p reference units.
// Centred map window over the (undimmed) paused game, fleur ornaments, hood / district names top-left, cash
// top-right, filter label + icon strip at the bottom of the window, two legend rows. STILWATER_MAP55=0 = old.

const S01: (&str, f32, f32) = ("hud_sheet_01.tga", 768.0, 512.0);
const S03: (&str, f32, f32) = ("hud_sheet_03.tga", 512.0, 512.0);
/// Retail strip order -> FILTERS index (radar_pois MAP_FILTER_*): ALL CRIBS SAVE STORES ACTIVITIES STRONGHOLDS MISSIONS NONE.
const STRIP55: [usize; 8] = [0, 5, 6, 4, 2, 3, 1, 8];
const STRIP55_LABEL: [&str; 8] = ["ALL", "CRIBS", "SAVE POINTS", "STORES", "ACTIVITIES", "STRONGHOLDS", "MISSIONS", "NONE"];
/// hud_sheet_15 px_map_filt_ico_*_0 / _1 top-left (48x48), bitmap_sheets.xtbl (VERIFIED).
const STRIP55_ART: [[f32; 4]; 8] = [
    [346.0, 388.0, 394.0, 388.0],
    [272.0, 436.0, 320.0, 436.0],
    [656.0, 444.0, 675.0, 396.0],
    [675.0, 348.0, 675.0, 300.0],
    [250.0, 388.0, 298.0, 388.0],
    [675.0, 252.0, 675.0, 205.0],
    [368.0, 436.0, 416.0, 444.0],
    [464.0, 444.0, 512.0, 444.0],
];
/// Map viewport (measured: 1080p x 493..1428, y 268..795).
const VIEW55: [f32; 4] = [328.7, 178.7, 623.3, 351.3];
pub(crate) const S55_MIN: f32 = 0.2;
pub(crate) const S55_MAX: f32 = 1.0;
/// Metres per 720p pixel at scale s = 1 (retail s = UI units per metre, 620-unit aperture). Calibrated: map55.md.
const K55: f32 = 1.0;

thread_local! {
    static HOVER55: std::cell::Cell<Option<[f32; 2]>> = const { std::cell::Cell::new(None) };
}

fn bscale55(s: f32) -> f32 {
    // retail sub_822B3F70 billboard scale
    0.667 + 0.333 * ((s - S55_MIN) / (S55_MAX - S55_MIN)).clamp(0.0, 1.0)
}

/// Push an unrotated quad clipped to `clip` (screen px); uv is cut linearly.
fn push_clipped(q: &mut Vec<UiQuad>, mut u: UiQuad, clip: [f32; 4]) {
    let [x, y] = u.pos;
    let [w, h] = u.size;
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let (x0, y0) = (x.max(clip[0]), y.max(clip[1]));
    let (x1, y1) = ((x + w).min(clip[0] + clip[2]), (y + h).min(clip[1] + clip[3]));
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let [a, _, c, _] = u.uv;
    let lu = |t: f32| a[0] + (c[0] - a[0]) * t;
    let lv = |t: f32| a[1] + (c[1] - a[1]) * t;
    let (ua, ub) = (lu((x0 - x) / w), lu((x1 - x) / w));
    let (va, vb) = (lv((y0 - y) / h), lv((y1 - y) / h));
    u.pos = [x0, y0];
    u.size = [x1 - x0, y1 - y0];
    u.uv = sr_ui::rect_uv([ua, va, ub, vb]);
    q.push(u);
}

fn sprite_quad(sheet: (&str, f32, f32), r: [f32; 4], cx: f32, cy: f32, w: f32, h: f32, c: [f32; 4]) -> UiQuad {
    let mut u = UiQuad::solid(cx - w * 0.5, cy - h * 0.5, w, h, c);
    u.texture = Some(sheet.0.to_owned());
    u.uv = sr_ui::rect_uv([r[0] / sheet.1, r[1] / sheet.2, (r[0] + r[2]) / sheet.1, (r[1] + r[3]) / sheet.2]);
    u
}

impl MapView {
    /// map55: retail scale (s = 0.2..1, metres per 720p px = K55 / s); centre clamped to the painted map.
    fn retail(rect: [f32; 4], scale: f32, centre: [f32; 2], s: f32) -> Self {
        let proj = sr_ui::MapProjection::default();
        let mpp = K55 / (s.clamp(S55_MIN, S55_MAX) * scale);
        let xr = [-proj.u_off / proj.u_per_x, (1.0 - proj.u_off) / proj.u_per_x];
        let zr = [-proj.v_off / proj.v_per_z, (1.0 - proj.v_off) / proj.v_per_z];
        let c = [centre[0].clamp(xr[0].min(xr[1]), xr[0].max(xr[1])), centre[1].clamp(zr[0].min(zr[1]), zr[0].max(zr[1]))];
        let mut v = Self { viewport: rect, painted: rect, centre: c, metres_per_pixel: mpp, scale };
        let (a, b) = (v.to_screen([xr[0], zr[0]]), v.to_screen([xr[1], zr[1]]));
        let l = a[0].min(b[0]).max(rect[0]);
        let r = a[0].max(b[0]).min(rect[0] + rect[2]);
        let t = a[1].min(b[1]).max(rect[1]);
        let bt = a[1].max(b[1]).min(rect[1] + rect[3]);
        v.painted = [l, t, (r - l).max(0.0), (bt - t).max(0.0)];
        v
    }
}

impl R<'_> {
    /// map55: width of a legend group (glyphs then label), 720p units.
    fn group_w(&self, gs: &[idv::Glyph], label: &str) -> f32 {
        gs.iter().map(|g| idv::glyph_w(self.f, *g, 23.0 * self.s) / self.s + 2.0).sum::<f32>() + 4.0 + self.measure(label, 17.5)
    }
    /// map55: glyph pictures + label from x (left edge); returns the end x.
    fn group(&mut self, gs: &[idv::Glyph], label: &str, x: f32, yc: f32) -> f32 {
        let mut x = x;
        for g in gs {
            let (sx, sy, sh) = (self.x(x), self.y(yc), 23.0 * self.s);
            x += idv::draw_glyph(self.q, self.f, *g, sx, sy, sh, true) / self.s + 2.0;
        }
        self.text(label, x + 4.0, yc, 17.5, TEXT, -1, true);
        x + 4.0 + self.measure(label, 17.5)
    }
    /// White text with the retail dark outline (px_thinoutline under px_thin).
    fn otext(&mut self, t: &str, x: f32, yc: f32, cap: f32, align: i32) {
        for (dx, dy) in [(-1.2, 0.0), (1.2, 0.0), (0.0, -1.2), (0.0, 1.2), (1.0, 1.0)] {
            self.text(t, x + dx, yc + dy, cap, [0.0, 0.0, 0.0, 0.85], align, false);
        }
        self.text(t, x, yc, cap, WHITE_, align, false);
    }
}

impl Frontend {
    /// map55: d-pad / [ ] cycle in the retail strip order.
    pub(super) fn map_filter_step55(&mut self, right: bool) {
        let i = STRIP55.iter().position(|&f| f == self.pause_filter).unwrap_or(0);
        let j = if right { (i + 1) % 8 } else { (i + 7) % 8 };
        self.pause_filter = STRIP55[j];
    }

    /// map55: mouse wheel zoom (up = in), retail scale range.
    pub(super) fn map_wheel55(&mut self, steps: f32) {
        self.pause_zoom = (self.pause_zoom * 1.25f32.powf(steps)).clamp(S55_MIN, S55_MAX);
    }

    fn draw_map55(&self, r: &mut R) {
        r.s = (r.h / 720.0).min(r.w / 1280.0);
        r.ox = (r.w - 1280.0 * r.s) * 0.5;
        r.oy = (r.h - 720.0 * r.s) * 0.5;
        let (w, s_) = (r.w, r.s);
        let band = |r: &mut R, y0: f32, y1: f32, a: f32| {
            let (ya, yb) = ((r.oy + y0 * s_).round(), (r.oy + y1 * s_).round());
            r.q.push(UiQuad::solid(0.0, ya, w, (yb - ya).max(0.0), [0.0, 0.0, 0.0, a]));
        };
        // shell bands (retail: game NOT dimmed; alphas sampled paused vs unpaused)
        band(r, -400.0, 88.0, 0.78);
        band(r, 88.0, 134.0, 0.47);
        band(r, 573.0, 619.0, 0.30);
        band(r, 619.0, 1200.0, 0.79);
        r.q.push(UiQuad::solid(0.0, r.oy + 89.0 * s_, w, 2.0 * s_, [0.55, 0.55, 0.55, 0.9]));
        r.q.push(UiQuad::solid(0.0, r.oy + 617.0 * s_, w, 2.0 * s_, [0.55, 0.55, 0.55, 0.9]));
        r.spr(S15, R_SWIRL_WIDE, 405.0, 44.0, 470.0, 46.0, [0.25, 0.25, 0.25, 0.9]);
        r.big("PAUSED", 640.0, 66.0, 22.0, true);
        r.tabs(&PAUSE_TABS, self.pause_tab);

        // map window (measured 1080p x 481..1440, y 239..823)
        r.solid(320.0, 159.0, 640.0, 390.0, [0.0, 0.0, 0.0, 0.92]);
        let [vx, vy, vw, vh] = VIEW55;
        let s = self.pause_zoom.clamp(S55_MIN, S55_MAX);
        let bs = bscale55(s);
        let clip = [r.x(vx), r.y(vy), vw * r.s, vh * r.s];
        let view = MapView::retail(clip, r.s, self.map_centre(), s);
        self.map_view.set(self.have_map.then_some(view));
        r.solid(vx, vy, vw, vh, [0.0, 0.0, 0.0, 1.0]);
        let mut hover: Option<(&'static str, [f32; 2])> = None;
        let [cx, cy] = view.midpoint();
        let hstate = crate::map55::state();
        let hood_explored = |p: [f32; 2]| crate::map55::hood_at(p).map(|i| hstate.explored.get(i).copied().unwrap_or(true)).unwrap_or(true);
        if self.have_map {
            let proj = sr_ui::MapProjection::default();
            let [x, y, pw, ph] = view.painted;
            let [xa, za] = view.to_world([x, y]);
            let [xb, zb] = view.to_world([x + pw, y + ph]);
            let [u0, v0] = proj.uv(xa, za);
            let [u1, v1] = proj.uv(xb, zb);
            let mut map = UiQuad::solid(x, y, pw, ph, WHITE_);
            map.texture = Some(sr_ui::MAP_TEXTURE.1.to_owned());
            map.uv = sr_ui::rect_uv([u0, v0, u1, v1]);
            if crate::map55::overlay_ready() {
                let mut o = map.clone();
                o.texture = Some(crate::map55::OVERLAY_TEX.to_owned());
                r.q.push(map);
                r.q.push(o);
            } else {
                r.q.push(map);
            }
            // GPS route: retail green (personal) / cyan (mission) round dots, alternating big / small
            let tint = if self.map_objective.is_some() { crate::map55::ROUTE_MISSION } else { crate::map55::ROUTE_PERSONAL };
            let mut prev: Option<[f32; 2]> = None;
            let mut k = 0usize;
            if crate::sr1fix57::routedot58_on() {
                // sr1polish58 ROUTEDOT58: retail pause map (map55r_e_zoommax, 720p) dots big ~10.3 / small ~9 px, pitch 11.3-14.2 px
                // at max zoom -> resample the route at 12.5 px like the radar (RADARDOT55); smaller with the billboard scale (GUESSED)
                let pitch = 12.5 * r.s * bs;
                let mut carry = pitch;
                for p in self.map_gps.iter() {
                    let b = view.to_screen([p.x, p.z]);
                    let Some(a) = prev.replace(b) else { continue };
                    let len = (b[0] - a[0]).hypot(b[1] - a[1]);
                    let mut t = pitch - carry;
                    while t <= len {
                        let f = if len > 0.0 { t / len } else { 0.0 };
                        k += 1;
                        let d = if k % 2 == 0 { 11.5 } else { 10.0 } * r.s * bs; // 6801: 10.3/9 measured 9/8 px vs retail ~10/9
                        push_clipped(&mut *r.q, sprite_quad(S03, [288.0, 480.0, 32.0, 32.0], a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, d * 2.4, d * 2.4, tint), clip);
                        t += pitch;
                    }
                    carry = len - (t - pitch);
                }
            }
            for p in self.map_gps.iter().filter(|_| !crate::sr1fix57::routedot58_on()) {
                let pt = view.to_screen([p.x, p.z]);
                if prev.is_some_and(|[a, b]| (pt[0] - a).hypot(pt[1] - b) < 9.5 * r.s) {
                    continue;
                }
                prev = Some(pt);
                k += 1;
                let d = if k % 2 == 0 { 8.0 } else { 5.0 } * r.s * bs.max(0.8);
                push_clipped(&mut *r.q, sprite_quad(S03, [288.0, 480.0, 32.0, 32.0], pt[0], pt[1], d * 2.4, d * 2.4, tint), clip);
            }
            // POIs (retail cells drawn at their own size x billboard scale), unexplored hood -> '?' cells
            let mut nearest = 16.0 * r.s;
            for &(x, z, sprite, category) in &self.map_pois {
                if !(self.pause_filter == 0 || self.pause_filter == usize::from(category)) || self.pause_filter == 8 {
                    continue;
                }
                if category == crate::radar_pois::MAP_FILTER_STRONGHOLDS && crate::map55::saints_hood([x, z]) {
                    continue; // map55: taken strongholds are gone (GUESSED rule)
                }
                if category == crate::radar_pois::MAP_FILTER_SAVE_POINTS && crate::radar_pois::stronghold55_on() && !crate::map55::saints_hood([x, z]) {
                    continue; // map55: retail shows save points only in Saints-owned hoods (map55r_f1: 3 in Mission Beach, none in the explored VK / WR hoods; GUESSED rule)
                }
                let pt = view.to_screen([x, z]);
                let mut sp = sprite;
                let mut label = if sprite == sr_ui::sprites::BLIP_KILL { Some("MISSION TARGET") } else { crate::radar_pois::map_icon_label(&sprite) };
                if (category == crate::radar_pois::MAP_FILTER_STORES || category == crate::radar_pois::MAP_FILTER_ACTIVITIES) && !hood_explored([x, z]) {
                    let py = if category == crate::radar_pois::MAP_FILTER_STORES { 341 } else { 389 };
                    sp = sr_ui::Sprite { texture: "hud_sheet_03.tga", px: [53, py, 38, 38], atlas: [512, 512] };
                    label = None;
                }
                let sz = f32::from(sp.px[2]) * bs * r.s;
                if pt[0] < clip[0] - sz || pt[0] > clip[0] + clip[2] + sz || pt[1] < clip[1] - sz || pt[1] > clip[1] + clip[3] + sz {
                    continue;
                }
                push_clipped(&mut *r.q, UiQuad::sprite_centered(&sp, pt[0], pt[1], sz, sz, WHITE_), clip);
                let d = (pt[0] - cx).hypot(pt[1] - cy);
                if d < nearest {
                    if let Some(l) = label {
                        hover = Some((l, [x, z]));
                        nearest = d;
                    }
                }
            }
            // waypoint / mission target: map_other_waypoint dot + pulsing glow (retail sub_822B2208)
            let pulse = {
                let t = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0) % 1000) as f32 * 0.001;
                if t < 0.5 { t * 2.0 } else { 2.0 - t * 2.0 }
            };
            let mut target = |r: &mut R, p: [f32; 2], tint: [f32; 4], label: &'static str| {
                let pt = view.to_screen(p);
                let g = 34.0 * bs * r.s;
                let mut gt = tint;
                gt[3] = 0.35 + 0.45 * pulse;
                push_clipped(&mut *r.q, sprite_quad(S03, [432.0, 384.0, 48.0, 48.0], pt[0], pt[1], g, g, gt), clip);
                let d = 14.0 * bs * r.s;
                push_clipped(&mut *r.q, sprite_quad(S03, [348.0, 252.0, 24.0, 24.0], pt[0], pt[1], d, d, tint), clip);
                let dd = (pt[0] - cx).hypot(pt[1] - cy);
                if dd < 16.0 * r.s && hover.is_none() {
                    hover = Some((label, p));
                }
            };
            if let Some(p) = self.map_objective {
                target(r, p, crate::map55::ROUTE_MISSION, "Mission Objective");
            }
            if let Some(p) = self.user_waypoint {
                target(r, p, crate::map55::ROUTE_PERSONAL, "Waypoint");
            }
            // player: hud_sheet_01 map_blip, yellow (retail RGB 255,255,0), turned to the heading
            let pt = view.to_screen(self.player_xz);
            if view.contains(pt, 2.0 * r.s) {
                let [dx, dz] = self.player_dir;
                let d = 24.0 * bs * r.s;
                r.q.push(sprite_quad(S01, [32.0, 480.0, 24.0, 24.0], pt[0], pt[1], d, d, [1.0, 1.0, 0.0, 1.0]).rotated(dx.atan2(-dz)));
            }
            // cursor: hud_sheet_15 map_crosshair (white ring) / _disabled during missions
            let cr = if self.map_in_mission { [213.0, 419.0, 32.0, 32.0] } else { [213.0, 355.0, 32.0, 32.0] };
            r.q.push(sprite_quad(S15, cr, cx, cy, 26.0 * r.s, 26.0 * r.s, WHITE_));
        } else {
            r.otext("MAP UNAVAILABLE", 640.0, 354.0, 14.0, 0);
        }
        HOVER55.with(|h| h.set(hover.map(|(_, p)| p)));
        // hover label: right of the cursor, wrapped to two lines (retail 'Vice Kings / Mission')
        if let Some((label, _)) = hover {
            let lines = wrap_r(r, label, 110.0, 15.5);
            for (i, l) in lines.iter().take(3).enumerate() {
                r.otext(l, 640.0 + 11.0, 354.3 - 5.0 + 20.0 * i as f32, 15.5, -1);
            }
        }
        // hood / district under the cursor (else the player's), top-left; cash top-right
        if let Some(hoods) = crate::map55::hoods() {
            let at = self.map_view.get().map(|v| v.to_world(v.midpoint())).unwrap_or(self.player_xz);
            if let Some(i) = crate::map55::hood_at(at).or_else(|| crate::map55::hood_at(self.player_xz)) {
                let h = &hoods[i];
                r.otext(&h.district, 331.0, 195.0, 15.5, -1);
                r.otext(&h.label, 331.0, 218.5, 15.5, -1);
            }
        }
        r.otext(&crate::map55::cash_text(), 948.0, 195.0, 15.5, 1);
        // filter label + strip (hud_sheet_15 px_map_filt_ico_*), selection gold
        let sel = STRIP55.iter().position(|&f| f == self.pause_filter).unwrap_or(0);
        r.otext(STRIP55_LABEL[sel], 640.0, 470.0, 16.0, 0);
        for (i, art) in STRIP55_ART.iter().enumerate() {
            let x = 640.0 + (i as f32 - 3.5) * 48.0;
            let a = if i == sel { [art[2], art[3], 48.0, 48.0] } else { [art[0], art[1], 48.0, 48.0] };
            r.spr(S15, a, x - 30.0, 501.0 - 30.0, 60.0, 60.0, WHITE_); // measured: ALL ring 29 px wide at 720p
            r.hit(x - 24.0, 477.0, 48.0, 48.0, 300 + STRIP55[i]);
        }
        // fleur ornaments above and (flipped) below the window
        r.fleur(640.0, 152.0);
        {
            let mut u = sprite_quad(S13, R_FLEUR, r.x(640.0), r.y(551.0), 252.0 * r.s, 39.0 * r.s, WHITE_);
            let [a, b, c, d] = u.uv;
            u.uv = [d, c, b, a];
            r.q.push(u);
        }
        // legend (retail rows y 597 / 641)
        if self.have_map && !self.map_in_mission {
            let on_wp = self.map_on_waypoint(view, view.midpoint());
            r.legend(Act::Accept, if on_wp { "REMOVE WAYPOINT" } else { "SET WAYPOINT" }, 143.0, 597.0, false);
        }
        // retail legend pictures (port: mouse PAN / mouse ZOOM, arrow keys CHANGE FILTERS; pad LS / RS / d-pad)
        use idv::{Glyph, MouseBtn, PadBtn};
        let pad = idv::using_pad();
        let (pan, zoom, filt): (Vec<Glyph>, Vec<Glyph>, Vec<Glyph>) = if pad {
            (vec![Glyph::Pad(PadBtn::LS)], vec![Glyph::Pad(PadBtn::RS)], vec![Glyph::Pad(PadBtn::DPad)])
        } else {
            (vec![Glyph::Mouse(MouseBtn::Any)], vec![Glyph::Mouse(MouseBtn::Wheel)], vec![Glyph::Key("["), Glyph::Key("]")])
        };
        let w1 = r.group_w(&pan, "PAN") + 16.0 + r.group_w(&zoom, "ZOOM");
        let x = r.group(&pan, "PAN", 640.0 - w1 * 0.5, 597.0);
        r.group(&zoom, "ZOOM", x + 16.0, 597.0);
        r.legend(Act::Back, "RESUME", 163.0, 641.0, false);
        let w2 = r.group_w(&filt, "CHANGE FILTERS");
        r.group(&filt, "CHANGE FILTERS", 640.0 - w2 * 0.5, 641.0);
        r.legend(Act::Pause, "RESUME", 1118.0, 641.0, true);
        if self.map_in_mission {
            r.text("YOU CANNOT PLACE A WAYPOINT DURING A MISSION OR ACTIVITY!" /* fix176 #248: retail PAUSE_MAP_CANT_WAYPOINT_FULL */, 640.0, 573.0 - 10.0, 11.0, TEXT, 0, true);
        }
    }
}
