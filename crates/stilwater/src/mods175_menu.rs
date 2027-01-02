// SPDX-License-Identifier: Apache-2.0
//! mods175 (USER s175): the MODS screen of the main menu (child module of frontend.rs). List: name, author, game, ON / OFF; tabs ALL /
//! SAINTS ROW / SAINTS ROW 2; details pane with picture, version, description, contents and the reason when a mod can not run.
//! Retail SR1 menu look (black panel, gold bar, fleur dividers); the two-pane layout is ours (GUESSED, retail has no such screen).
//! Everything it knows comes from mods175.rs; a toggle is saved at once and takes effect at NEW GAME / LOAD GAME.

use super::*;
use crate::mods175::{self, Entry, GameTag, Status};

/// What the MODS screen remembers.
#[derive(Default)]
pub(crate) struct ModsUi {
    list: Vec<Entry>,
    /// 0 = all, 1 = SR1, 2 = SR2
    tab: usize,
    msg: Option<(String, f32)>,
    /// ids whose picture is on the GPU (true) or can not be shown (false)
    pics: std::collections::HashMap<String, bool>,
}

const TABS: [&str; 3] = ["ALL", "SAINTS ROW", "SAINTS ROW 2"];
const PX: f32 = 230.0;
const PW: f32 = 1460.0;
const TOP: f32 = 118.0;
const BOTTOM: f32 = 968.0;
/// Right edge of the list / left edge of the details pane.
const LIST_R: f32 = 1010.0;
const DET_L: f32 = 1040.0;
const DET_R: f32 = PX + PW - 30.0;
const ROW0: f32 = 338.0;
const PITCH: f32 = 64.0;
const VIS: usize = 8;
const RED: [f32; 4] = [0.86, 0.25, 0.18, 1.0];
const MID: [f32; 4] = [0.48, 0.48, 0.48, 1.0];

/// The main menu with MODS after LOAD GAME (the other rows keep the retail order).
pub(super) fn main_items() -> Vec<&'static str> {
    let mut v = MAIN_ITEMS.to_vec();
    if mods175::on() {
        v.insert(2, "MODS");
    }
    if crate::menu_theme189::enabled() { v.extend([crate::menu_theme189::row(), crate::menu_theme189::ROW_QUIT]); } // theme189
    v
}
/// Cursor position of a main menu row.
pub(super) fn main_row(label: &str) -> usize {
    main_items().iter().position(|l| *l == label).unwrap_or(0)
}

fn pic_name(id: &str) -> String {
    format!("mods175_preview_{id}")
}

impl Frontend {
    pub(super) fn mods_open(&mut self) {
        self.go(Screen::Mods);
        self.mods.list = mods175::entries(true);
        self.mods.msg = None;
        self.mods.pics.retain(|_, ok| *ok);
    }

    fn mods_shown(&self) -> Vec<usize> {
        self.mods
            .list
            .iter()
            .enumerate()
            .filter(|(_, e)| match self.mods.tab {
                1 => e.m.game.runs_in(GameTag::Sr1),
                2 => e.m.game.runs_in(GameTag::Sr2),
                _ => true,
            })
            .map(|(i, _)| i)
            .collect()
    }
    fn mods_at(&self, row: usize) -> Option<&Entry> {
        self.mods.list.get(*self.mods_shown().get(row)?)
    }

    pub(super) fn mods_rows(&self) -> Vec<Row> {
        self.mods_shown().iter().map(|&i| Row { label: self.mods.list[i].m.name.clone(), kind: RowKind::Toggle(self.mods.list[i].chosen) }).collect()
    }

    pub(super) fn mods_tab(&mut self, tab: usize) {
        self.mods.tab = tab % TABS.len();
        self.cursor = 0;
        self.hits.borrow_mut().clear();
    }
    pub(super) fn mods_tab_step(&mut self, d: i32) {
        self.mods_tab((self.mods.tab as i32 + d).rem_euclid(TABS.len() as i32) as usize);
    }

    pub(super) fn mods_accept(&mut self, row: usize) {
        let Some(e) = self.mods_at(row) else { return };
        let (id, name) = (e.m.id.clone(), e.m.name.clone());
        if let Some(why) = &e.m.error {
            let mut d = Dialog::notice(&format!("{name} can not be used:\n{}", fit(why, 60)));
            d.title = "BROKEN MOD";
            self.dialog = Some(d);
            return;
        }
        self.mods.msg = mods175::toggle(&id).map(|m| (m, 5.0));
        self.mods.list = mods175::entries(false);
    }

    pub(super) fn mods_tick(&mut self, dt: f32) {
        if let Some((_, t)) = self.mods.msg.as_mut() {
            *t -= dt;
            if *t <= 0.0 {
                self.mods.msg = None;
            }
        }
    }

    /// Pictures of the listed mods go to the GPU, one per frame, only while the screen is open.
    pub fn mods_upload175(&mut self, renderer: &mut sr_render::Renderer) {
        if self.screen != Screen::Mods {
            return;
        }
        let Some(e) = self.mods.list.iter().find(|e| e.m.preview.is_some() && !self.mods.pics.contains_key(&e.m.id)) else { return };
        let (id, p) = (e.m.id.clone(), e.m.preview.clone().unwrap_or_default());
        let ok = match mods175::load_texture(&p, &pic_name(&id), 2048) {
            Ok(t) => {
                renderer.upload_overlay_texture(&t);
                true
            }
            Err(why) => {
                log::warn!("mods175: {id}: preview: {why}");
                false
            }
        };
        self.mods.pics.insert(id, ok);
    }

    /// `--menu-shot mods[:row|sr1|sr2]`: list and pictures ready for the one frame.
    pub(super) fn mods_shot175(&mut self, renderer: &mut sr_render::Renderer) {
        self.mods.list = mods175::entries(true);
        for _ in 0..self.mods.list.len() {
            self.mods_upload175(renderer);
        }
    }

    pub(super) fn draw_mods(&self, p: &mut Painter) {
        p.rect(PX, TOP, PW, BOTTOM - TOP, PANEL);
        self.ornaments_over(p, TOP, BOTTOM);
        p.text("MODS", 960.0, TOP + 52.0, 32.0, WHITE, 0);
        // tabs, laid out by their text width
        let ty = TOP + 104.0;
        let n = |t: usize| {
            self.mods.list.iter().filter(|e| t == 0 || e.m.game.runs_in(if t == 1 { GameTag::Sr1 } else { GameTag::Sr2 })).count()
        };
        let labels: Vec<String> = TABS.iter().enumerate().map(|(i, t)| format!("{t} ({})", n(i))).collect();
        let w: Vec<f32> = labels.iter().map(|l| p.text_w(l, 19.0) + 56.0).collect();
        let mut x = 960.0 - w.iter().sum::<f32>() * 0.5;
        for (i, l) in labels.iter().enumerate() {
            p.hit(x, ty - 22.0, w[i], 44.0, Hit::Page(i));
            if i == self.mods.tab {
                p.gold_bar(x + 4.0, ty - 18.0, w[i] - 8.0, 38.0);
            }
            p.text(l, x + w[i] * 0.5, ty + 1.0, 19.0, if i == self.mods.tab { BLACK } else { LIGHT }, 0);
            x += w[i];
        }
        p.rect(PX + 20.0, ty + 32.0, PW - 40.0, 2.0, [GOLD[0], GOLD[1], GOLD[2], 0.8]);
        p.rect(LIST_R + 14.0, ty + 48.0, 2.0, BOTTOM - ty - 130.0, DIM_GREY);
        // list
        let (gx, sx) = (LIST_R - 230.0, LIST_R - 58.0);
        let hy = ty + 58.0;
        p.text("MOD", PX + 44.0, hy, 14.0, MID, -1);
        p.text("GAME", gx, hy, 14.0, MID, 0);
        p.text("STATUS", sx, hy, 14.0, MID, 0);
        let shown = self.mods_shown();
        if shown.is_empty() {
            let (a, b) = if self.mods.list.is_empty() || self.mods.tab == 0 {
                ("No mods installed.", "Put a mod's folder into the \"mods\" folder next to stilwater.exe.")
            } else {
                ("No mods for this game yet.", "Put a mod's folder into the \"mods\" folder next to stilwater.exe.")
            };
            let cx = (PX + LIST_R) * 0.5;
            p.text(a, cx, ROW0 + 70.0, 22.0, LIGHT, 0);
            for (k, l) in wrap(p, b, LIST_R - PX - 80.0, 17.0).iter().enumerate() {
                p.text(l, cx, ROW0 + 112.0 + k as f32 * 28.0, 17.0, MID, 0);
            }
        }
        let cur = self.cursor.min(shown.len().saturating_sub(1));
        let start = cur.saturating_sub(VIS / 2).min(shown.len().saturating_sub(VIS));
        for (row, &k) in shown.iter().enumerate().skip(start).take(VIS) {
            let e = &self.mods.list[k];
            let c = ROW0 + (row - start) as f32 * PITCH;
            let (bx, bw) = (PX + 14.0, LIST_R - PX - 14.0);
            let sel = row == self.cursor;
            p.hit(bx, c - PITCH * 0.5, bw, PITCH, Hit::Row(row));
            if sel {
                p.gold_bar(bx, c - PITCH * 0.5 + 2.0, bw, PITCH - 4.0);
            }
            let broken = matches!(e.status, Status::Broken(_));
            let (tc, sub) = if sel { (BLACK, [0.0, 0.0, 0.0, 0.8]) } else if broken { (MID, MID) } else { (LIGHT, MID) };
            let name = fit_w(p, &e.m.name, gx - PX - 150.0, 22.0);
            p.text(&name, PX + 44.0, c - 11.0, 22.0, tc, -1);
            let by = if e.m.author.is_empty() { "author not given".to_owned() } else { format!("by {}", e.m.author) };
            p.text(&fit_w(p, &by, gx - PX - 150.0, 15.0), PX + 44.0, c + 16.0, 15.0, sub, -1);
            let game = if broken && e.m.name == e.m.id { "-" } else { e.m.game.label() }; // mods176: an unreadable manifest names no game
            p.text(game, gx, c + 1.0, 16.0, sub, 0);
            let (t, col) = match &e.status {
                Status::Broken(_) => ("ERROR", RED),
                Status::Blocked(_) if e.chosen => ("WAITING", [0.9, 0.6, 0.2, 1.0]),
                _ if e.chosen => ("ON", GOLD),
                _ => ("OFF", MID),
            };
            let lit = e.chosen && !broken;
            let cap = if t.len() > 4 { 17.0 } else if lit || sel { 21.0 } else { 18.0 }; // mods176: WAITING / ERROR stuck out of the gold bar
            if sel {
                p.text(t, sx, c + 1.0, cap, BLACK, 0);
            } else {
                p.text(t, sx, c + 1.0, cap, col, 0);
            }
        }
        if start > 0 {
            p.text("...", (PX + LIST_R) * 0.5, ROW0 - 40.0, 18.0, GOLD, 0);
        }
        if start + VIS < shown.len() {
            p.text("...", (PX + LIST_R) * 0.5, ROW0 + VIS as f32 * PITCH - 26.0, 18.0, GOLD, 0);
        }
        if let Some(e) = self.mods_at(self.cursor) {
            self.draw_mod_details(p, e, ty + 52.0);
        }
        // foot line: what the last toggle also changed, else how it works
        let fy = BOTTOM - 48.0;
        p.rect(PX + 20.0, fy - 26.0, PW - 40.0, 1.5, DIM_GREY);
        match &self.mods.msg {
            Some((m, _)) => p.text(&fit_w(p, m, PW - 80.0, 18.0), 960.0, fy, 18.0, GOLD, 0),
            None => p.text("Your choice is used when you start a new game or load a save.", 960.0, fy, 17.0, MID, 0),
        }
        hint_glyphs(p, &[(Act::PageLeft, ""), (Act::PageRight, "Game"), (Act::Accept, "On / Off"), (Act::Back, "Back")]);
    }

    fn draw_mod_details(&self, p: &mut Painter, e: &Entry, top: f32) {
        let w = DET_R - DET_L;
        let ph = w * 9.0 / 16.0 * 0.86;
        let pw = ph * 16.0 / 9.0;
        let px = DET_L + (w - pw) * 0.5;
        p.rect(px - 3.0, top - 3.0, pw + 6.0, ph + 6.0, DIM_GREY);
        p.rect(px, top, pw, ph, [0.02, 0.02, 0.02, 1.0]);
        if self.mods.pics.get(&e.m.id) == Some(&true) {
            p.tex(&pic_name(&e.m.id), px, top, pw, ph, [0.0, 0.0, 1.0, 1.0], false, false, WHITE);
        } else {
            p.text(&fit_w(p, &e.m.name.to_uppercase(), pw - 40.0, 26.0), px + pw * 0.5, top + ph * 0.5 - 12.0, 26.0, MID, 0);
            p.text("no picture", px + pw * 0.5, top + ph * 0.5 + 26.0, 14.0, DIM_GREY, 0);
        }
        let mut y = top + ph + 34.0;
        p.text(&fit_w(p, &e.m.name, w, 25.0), DET_L, y, 25.0, WHITE, -1);
        y += 33.0;
        let mut by = if e.m.author.is_empty() { "Author not given".to_owned() } else { format!("By {}", e.m.author) };
        if !e.m.version.is_empty() {
            by += &format!("     Version {}", e.m.version);
        }
        p.text(&fit_w(p, &by, w, 17.0), DET_L, y, 17.0, GOLD, -1);
        y += 27.0;
        let what = e.m.content.summary(&e.m.features);
        let game = format!("For {}", if e.m.game == GameTag::Both { "Saints Row and Saints Row 2" } else if e.m.game == GameTag::Sr1 { "Saints Row" } else { "Saints Row 2" });
        p.text(&game, DET_L, y, 16.0, LIGHT, -1);
        y += 26.0;
        if !what.is_empty() {
            p.text(&fit_w(p, &format!("Contains: {what}"), w, 15.0), DET_L, y, 15.0, MID, -1);
            y += 26.0;
        }
        // problems first, then the description, as far as it fits
        let mut lines: Vec<(String, [f32; 4])> = Vec::new();
        let mut add = |p: &Painter, t: &str, c: [f32; 4]| {
            for para in t.split('\n').filter(|l| !l.trim().is_empty()) {
                lines.extend(wrap(p, para, w, 16.0).into_iter().map(|l| (l, c)));
            }
        };
        match &e.status {
            Status::Broken(why) => add(p, why, RED),
            Status::Blocked(why) => add(p, why, [0.9, 0.6, 0.2, 1.0]),
            _ => {}
        }
        for r in e.problems.iter().take(3) {
            add(p, r, RED);
        }
        if e.restart {
            add(p, "Restart Stilwater to use this change (it replaces game files).", [0.9, 0.6, 0.2, 1.0]);
        }
        add(p, &e.m.description, LIGHT);
        let max = (((BOTTOM - 96.0) - y) / 23.0).floor().max(0.0) as usize;
        let cut = lines.len() > max;
        for (k, (l, c)) in lines.into_iter().take(max).enumerate() {
            let l = if cut && k + 1 == max { format!("{l} ...") } else { l };
            p.text(&l, DET_L, y + 6.0 + k as f32 * 23.0, 16.0, c, -1);
        }
    }
}

/// `t` cut with "..." to at most `max` reference pixels.
fn fit_w(p: &Painter, t: &str, max: f32, cap: f32) -> String {
    if p.text_w(t, cap) <= max {
        return t.to_owned();
    }
    let mut c: Vec<char> = t.chars().collect();
    while !c.is_empty() && p.text_w(&(c.iter().collect::<String>() + "..."), cap) > max {
        c.pop();
    }
    c.into_iter().collect::<String>() + "..."
}
/// Break a long text into lines of about `n` letters (dialogs do not wrap).
fn fit(t: &str, n: usize) -> String {
    let mut out = String::new();
    let mut len = 0;
    for w in t.split_whitespace() {
        if len > 0 && len + w.chars().count() > n {
            out.push('\n');
            len = 0;
        } else if len > 0 {
            out.push(' ');
        }
        out += w;
        len += w.chars().count() + 1;
    }
    out
}
