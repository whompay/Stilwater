// SPDX-License-Identifier: Apache-2.0
//! gfxmenu64: the VISUALS (Graphics) menu drawing - child module of pause_menu (reaches its retail
//! painter `R` and sprite rects). Pages PRESETS / POST FX / LIGHTING / DISPLAY (options::PAGES64),
//! a left-anchored panel so the paused game stays visible on the right (live preview), help box,
//! legend. Two skins: SR1 = the retail SR1 pause framework (hud_sheet_13 gold select bar, fleur,
//! gold/silver giant font, as pause_menu.rs); SR2 mode = SR2 menu colours (menu_base.lua tints:
//! highlighted slider arrows 0.8941,0.8489,0.051, footer yellow 0.88,0.749,0.05 - VERIFIED retail lua;
//! panel / bar geometry and the light highlight bar GUESSED, SR1 menu font - the SR2 vint fonts are not
//! reachable from the frontend yet). STILWATER_GFXMENU64=0 = old gfx53 page.

use super::*;

const SR2_YELLOW: [f32; 4] = [0.8941, 0.8489, 0.051, 1.0];
const SR2_FOOT: [f32; 4] = [0.88, 0.749, 0.05, 1.0];
const SR2_TEXT: [f32; 4] = [0.86, 0.86, 0.87, 1.0];
const SR2_DIM: [f32; 4] = [0.3647, 0.3686, 0.3765, 1.0];
const HELP_C: [f32; 4] = [0.82, 0.82, 0.82, 1.0];
const GOLD_T: [f32; 4] = [0.98, 0.78, 0.22, 1.0];

/// Panel geometry in the 720p reference space (x relative to the screen's left edge).
const PANEL_W: f32 = 540.0;
const TOP: f32 = 28.0;
const ROWS_Y: f32 = 176.0;
const ROWS_END: f32 = 586.0;
const PITCH: f32 = 27.67;

impl Frontend {
    /// gfxmenu64: VISUALS menu over the (paused) game or the main-menu city.
    pub(in crate::frontend) fn draw_gfx64(&self, p: &mut Painter) {
        let Some(mf) = p.font else { return };
        let (w, h) = (p.w, p.h);
        let mut q = std::mem::take(&mut p.q);
        let mut r = R::new(&mut q, &mf.atlas, w, h);
        let sr2 = self.sr2_mode;
        let left = -r.ox / r.s; // screen left edge in reference x
        let right = (r.w - r.ox) / r.s;
        let x0 = left + 34.0;
        let xc = x0 + PANEL_W * 0.5;
        let bottom = 692.0;
        let rows = self.rows();
        let pages = self.menu_pages70(); // settings70: GRAPHICS (PAGES64) or ADVANCED (tweak70) pages
        let page = self.menu_page70();
        let adv = self.screen == Screen::Tweaks; // settings70
        let title = if adv { "ADVANCED" } else { "GRAPHICS" };
        let pa = crate::tweak70::f("menu_alpha"); // settings70: Menu Panel Opacity

        // backing: panel + a soft fade towards the game on the right
        if sr2 {
            r.solid(x0, TOP, PANEL_W, bottom - TOP, [0.015, 0.015, 0.02, pa]); // fxmenu64: 0.82 let the radar show through
            r.solid(x0, TOP, PANEL_W, 4.0, SR2_FOOT);
            for (bx, by, bw, bh) in [(x0 - 2.0, TOP, 2.0, bottom - TOP), (x0 + PANEL_W, TOP, 2.0, bottom - TOP), (x0 - 2.0, bottom, PANEL_W + 4.0, 2.0)] {
                r.solid(bx, by, bw, bh, [0.72, 0.72, 0.74, 0.85]);
            }
        } else {
            r.solid(x0, TOP, PANEL_W, bottom - TOP, [0.0, 0.0, 0.0, pa * 0.87]); // fxmenu64: was 0.66
            for i in 0..8 {
                let a = 0.66 * (1.0 - (i as f32 + 0.5) / 8.0);
                r.solid(x0 + PANEL_W + i as f32 * 5.0, TOP, 5.0, bottom - TOP, [0.0, 0.0, 0.0, a]);
            }
        }

        // title
        if sr2 {
            r.text("OPTIONS", x0 + 22.0, TOP + 22.0, 11.0, SR2_FOOT, -1, false);
            r.text(title, x0 + 22.0, TOP + 48.0, 24.0, [1.0; 4], -1, true);
        } else {
            r.spr(S15, R_SWIRL_SMALL, xc - 123.0, TOP + 16.0, 246.0, 44.0, [0.5, 0.5, 0.5, 0.9]);
            r.big(title, xc, TOP + 40.0, 21.0, true);
        }

        // page tabs (hit ids 400 + page) with the page-switch glyphs at both ends
        let ty = TOP + 88.0;
        let n = pages.len().max(1);
        let (tl, tr) = (x0 + 46.0, x0 + PANEL_W - 46.0);
        // fxmenu64: tabs laid out by their text width (equal widths overlapped with "LIGHTING & WORLD")
        let tab_size = |cur: bool| if sr2 { if cur { 15.0 } else { 12.5 } } else if cur { 14.5 } else { 11.0 };
        let tws: Vec<f32> = pages.iter().enumerate().map(|(i, nm)| r.measure(nm, tab_size(i == page)) * if sr2 { 1.0 } else { 1.25 }).collect();
        // settings70: only the tabs that fit, a window around the current page (ADVANCED can have many pages)
        let (mut ta, mut tb) = (page, (page + 1).min(pages.len()));
        let fits = |a: usize, b: usize| tws[a..b].iter().sum::<f32>() + 18.0 * (b - a) as f32 <= tr - tl;
        loop {
            let mut grew = false;
            if tb < pages.len() && fits(ta, tb + 1) { tb += 1; grew = true; }
            if ta > 0 && fits(ta - 1, tb) { ta -= 1; grew = true; }
            if !grew { break; }
        }
        let gap = ((tr - tl) - tws[ta..tb].iter().sum::<f32>()).max(0.0) / (tb - ta).max(1) as f32;
        let mut tx = tl;
        for (i, name) in pages.iter().enumerate().take(tb).skip(ta) {
            let cw = tws[i] + gap;
            let cx = tx + cw * 0.5;
            tx += cw;
            let cur = i == page;
            r.hit(cx - cw * 0.5, ty - 15.0, cw, 30.0, 400 + i);
            if sr2 {
                let c = if cur { [1.0; 4] } else { [0.62, 0.62, 0.64, 1.0] };
                r.text(name, cx, ty, tab_size(cur), c, 0, cur);
                if cur {
                    let tw = r.measure(name, 15.0);
                    r.solid(cx - tw * 0.5 - 4.0, ty + 12.0, tw + 8.0, 3.0, SR2_YELLOW);
                }
            } else {
                r.big(name, cx, ty, tab_size(cur), cur);
            }
        }
        let gh = 22.0;
        let gw = r.glyph_w(Act::PageLeft, gh);
        r.glyph(Act::PageLeft, x0 + 12.0, ty, gh);
        r.hit(x0 + 8.0, ty - 14.0, gw + 8.0, 28.0, 400 + (page + n - 1) % n);
        let gw = r.glyph_w(Act::PageRight, gh);
        r.glyph(Act::PageRight, x0 + PANEL_W - 12.0 - gw, ty, gh);
        r.hit(x0 + PANEL_W - 16.0 - gw, ty - 14.0, gw + 8.0, 28.0, 400 + (page + 1) % n);
        r.solid(x0 + 16.0, ty + 22.0, PANEL_W - 32.0, 1.5, if sr2 { [0.5, 0.5, 0.52, 0.9] } else { [0.8, 0.8, 0.8, 0.9] });
        let ph = if adv { pages.get(page).map_or("", |p| crate::tweak70::page_help(p)) } else { crate::options::PAGE_HELP64[page.min(crate::options::PAGE_HELP64.len() - 1)] }; // settings70
        r.text(ph, xc, ty + 40.0, 11.5, if sr2 { [0.7, 0.7, 0.72, 1.0] } else { [0.7, 0.7, 0.7, 1.0] }, 0, false);

        // rows (scroll window around the cursor)
        let vis = (((ROWS_END - ROWS_Y) / PITCH).floor() as usize + 1).min(rows.len().max(1));
        let cur = self.cursor.min(rows.len().saturating_sub(1));
        let start = cur.saturating_sub(vis / 2).min(rows.len().saturating_sub(vis));
        let (bl, br) = (x0 + 14.0, x0 + PANEL_W - 14.0);
        for (i, row) in rows.iter().enumerate().skip(start).take(vis) {
            let yc = ROWS_Y + (i - start) as f32 * PITCH;
            let sel = i == self.cursor && row.kind != RowKind::Info;
            r.hit(bl, yc - 13.5, br - bl, 27.0, i);
            let tc = if sel {
                if sr2 {
                    for k in 0..4 {
                        let t = k as f32 / 3.0;
                        let v = 0.95 - 0.22 * t;
                        r.solid(bl, yc - 13.0 + k as f32 * 6.5, br - bl, 6.6, [v, v, v + 0.01, 1.0]);
                    }
                    r.solid(bl, yc - 13.0, 4.0, 26.0, SR2_YELLOW);
                    [0.06, 0.06, 0.07, 1.0]
                } else {
                    r.spr(S13, R_SELECT, bl, yc - 13.5, br - bl, 27.0, WHITE_);
                    [0.0, 0.0, 0.0, 1.0]
                }
            } else if sr2 {
                SR2_TEXT
            } else {
                [0.62, 0.62, 0.62, 1.0]
            };
            let cap = if sel { 16.5 } else { 14.5 };
            if row.kind == RowKind::Link {
                r.text(&row.label, xc, yc, cap, tc, 0, false);
                continue;
            }
            r.text(&row.label, bl + 12.0, yc, cap, tc, -1, false);
            match row.kind {
                RowKind::Slider(v) => {
                    let (bx, bw) = (br - 168.0, 140.0);
                    let v = v.clamp(0.0, 1.0);
                    if sr2 {
                        r.solid(bx, yc - 3.0, bw, 6.0, if sel { [0.35, 0.35, 0.37, 1.0] } else { [0.25, 0.25, 0.27, 1.0] });
                        r.solid(bx, yc - 3.0, bw * v, 6.0, SR2_YELLOW);
                        r.solid(bx + bw * v - 3.0, yc - 8.0, 6.0, 16.0, if sel { [0.06, 0.06, 0.07, 1.0] } else { [0.9, 0.9, 0.9, 1.0] });
                    } else {
                        r.spr(S13, if sel { R_BAR_GOLD } else { R_BAR_GREY }, bx, yc - 3.5, bw, 7.0, WHITE_);
                        r.spr(S13, R_KNOB, bx + bw * v - 4.0, yc - 8.0, 8.0, 16.0, WHITE_);
                    }
                    let ac = if sel { if sr2 { SR2_YELLOW } else { [0.0, 0.0, 0.0, 1.0] } } else { [0.35, 0.35, 0.35, 1.0] };
                    r.spr(S13, R_ARROW_L, bx - 16.0, yc - 6.0, 9.0, 12.0, ac);
                    r.spr(S13, R_ARROW_R, bx + bw + 7.0, yc - 6.0, 9.0, 12.0, ac);
                    let num = if adv { self.tw_row70(i).and_then(crate::tweak70::num_text) } else { crate::options::gfx64_num(&self.options, &row.label, self.gfx_sr2()) }; // settings70
                    if let Some(t) = num { // fxmenu64: slider value
                        r.text(&t, bx - 24.0, yc, 13.0, tc, 1, false);
                    }
                    r.hit(bx - 22.0, yc - 13.0, bw * 0.5 + 22.0, 26.0, 500 + i);
                    r.hit(bx + bw * 0.5, yc - 13.0, bw * 0.5 + 22.0, 26.0, 600 + i);
                }
                RowKind::Choice(v) => {
                    let vw = r.measure(v, cap);
                    let vx = br - 34.0 - vw * 0.5; // value centre
                    r.text(v, vx, yc, cap, tc, 0, false);
                    if sel {
                        let ac = if sr2 { SR2_YELLOW } else { [0.0, 0.0, 0.0, 1.0] };
                        if sr2 {
                            // yellow arrows on dark caps so they read on the light bar
                            r.solid(vx - vw * 0.5 - 27.0, yc - 9.0, 15.0, 18.0, [0.08, 0.08, 0.09, 1.0]);
                            r.solid(br - 21.0, yc - 9.0, 15.0, 18.0, [0.08, 0.08, 0.09, 1.0]);
                        }
                        r.spr(S13, R_ARROW_L, vx - vw * 0.5 - 24.0, yc - 6.0, 9.0, 12.0, ac);
                        r.spr(S13, R_ARROW_R, br - 18.0, yc - 6.0, 9.0, 12.0, ac);
                    }
                    r.hit(vx - vw * 0.5 - 30.0, yc - 13.0, vw * 0.5 + 30.0, 26.0, 500 + i);
                    r.hit(vx, yc - 13.0, br - vx, 26.0, 600 + i);
                }
                _ => {}
            }
        }
        let mark = if sr2 { SR2_YELLOW } else { GOLD_T };
        if start > 0 { r.text("...", xc, ROWS_Y - 20.0, 13.0, mark, 0, false); }
        if start + vis < rows.len() { r.text("...", xc, ROWS_Y + vis as f32 * PITCH - 8.0, 13.0, mark, 0, false); }

        // help box for the selected row
        let hy = 606.0;
        r.solid(x0 + 16.0, hy - 12.0, PANEL_W - 32.0, 1.5, if sr2 { [0.5, 0.5, 0.52, 0.9] } else { [0.8, 0.8, 0.8, 0.6] });
        if let Some(row) = rows.get(self.cursor) {
            let base = row.label.trim_end_matches(" (restart)");
            let help = if adv { // settings70: tweak70 help (+ default)
                match self.tw_row70(self.cursor) { Some(i) => crate::tweak70::help(i), None => "Put every setting on this page back to its default.".to_string() }
            } else { crate::options::gfx64_help(base, &self.options.gfx, self.gfx_sr2()).to_string() }; // fxmenu64
            let mut y = hy + 6.0;
            for line in wrap_r(&r, &help, PANEL_W - 48.0, 12.5).into_iter().take(2) {
                r.text(&line, x0 + 24.0, y, 12.5, HELP_C, -1, false);
                y += 18.0;
            }
            if row.label.ends_with(" (restart)") {
                r.text("Restart the game to apply this setting.", x0 + 24.0, y, 12.5, mark, -1, false);
            }
        }
        // legend
        r.legend(Act::Accept, "SELECT", x0 + 18.0, 672.0, false);
        r.legend(Act::Back, "BACK", x0 + 160.0, 672.0, false);
        r.text("Left / Right: change", x0 + PANEL_W - 18.0, 672.0, 12.0, if sr2 { SR2_DIM } else { [0.6, 0.6, 0.6, 1.0] }, 1, false);
        // live preview tag over the game
        if self.options_from == Screen::Pause {
            let t = "LIVE PREVIEW";
            let tw = r.measure(t, 12.0);
            r.solid(right - tw - 46.0, 22.0, tw + 24.0, 26.0, [0.0, 0.0, 0.0, 0.55]);
            r.text(t, right - 34.0, 35.0, 12.0, if sr2 { SR2_YELLOW } else { GOLD_T }, 1, false);
        }
        if let Some((m, _)) = &self.toast {
            r.text(m, xc, 646.0, 13.0, HELP_C, 0, true);
        }

        let hits = std::mem::take(&mut r.hits);
        drop(r);
        p.q = q;
        for (rect, id) in hits {
            let hit = match id {
                0..=99 => Hit::Row(id),
                400..=499 => Hit::Page(id - 400),
                500..=599 => Hit::Step(id - 500, -1),
                600..=699 => Hit::Step(id - 600, 1),
                _ => continue,
            };
            p.hits.push((rect, hit));
        }
    }
}
