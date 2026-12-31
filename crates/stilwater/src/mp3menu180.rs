// SPDX-License-Identifier: Apache-2.0
//! play180: the SR1 pause menu's AUDIO PLAYER tab (child of pause_menu.rs). Rules + play state: mp3player180.rs.
//!
//! VERIFIED (retail exe, pause menu 27 PAUSEMENU_CAT_MP3 and editor menu 28; hud_sheet_13 rects from bitmap_sheets.xtbl): the
//! handheld player art 493x248, content box 65..360, title 80..360 at y 37, rows from y 67 one text line high, 40 % label
//! column, six buttons (previous, stop, play / pause, next, shuffle, repeat), all colours, the selection sprite pulsing
//! 0.6..1 at 0.5/s, the press "pop" 1 -> 0.85 -> 1, the title marquee 20 units/s, row / button wrap, what A / X / left / right do
//! per row, the footer strings, name length 15, the dialogs. Editor: library left / playlist right, genre header, row scales
//! 0.92 / 0.736, colours, details lines, keys, 1 s preview.
//! GUESSED: where the art stands on the screen and its size, the editor's screen rectangle, scroll bar look, the two buttons
//! that move a track (here LB / RB = Q / E, and the right stick), typing a name with a pad (retail opens the console keyboard).

use super::*;
use crate::input_device::Act;
use crate::mp3player180::{self as mp3, St};
use std::collections::HashMap;

const BASE: [f32; 4] = [0.0, 264.0, 493.0, 248.0];
const ARROW_L: [f32; 4] = [364.0, 18.0, 9.0, 17.0];
const ARROW_R: [f32; 4] = [373.0, 18.0, 9.0, 17.0];
const SELECT: [f32; 4] = [384.0, 20.0, 6.0, 6.0];
/// ui_audioplayer_ctrl_* 34x28.
const C_LOOP: [f32; 2] = [382.0, 132.0];
const C_NEXT: [f32; 2] = [416.0, 132.0];
const C_PAUSE: [f32; 2] = [450.0, 132.0];
const C_PLAY: [f32; 2] = [382.0, 160.0];
const C_PREV: [f32; 2] = [416.0, 160.0];
const C_SHUFFLE: [f32; 2] = [450.0, 160.0];
const C_STOP: [f32; 2] = [382.0, 188.0];
const C_LOOP_OFF: [f32; 2] = [416.0, 188.0];
const C_SHUFFLE_OFF: [f32; 2] = [450.0, 188.0];

const fn rgb(c: u32) -> [f32; 4] { [((c >> 16) & 255) as f32 / 255.0, ((c >> 8) & 255) as f32 / 255.0, (c & 255) as f32 / 255.0, 1.0] }
const T_SEL: [f32; 4] = rgb(0x52ADE1);
const T_UNSEL: [f32; 4] = rgb(0x0C4070);
const B_SEL: [f32; 4] = rgb(0xA3CBE1);
const B_UNSEL: [f32; 4] = rgb(0x1E658E);
const ON_SEL: [f32; 4] = rgb(0x1E658E);
const ON_UNSEL: [f32; 4] = rgb(0x0B3F70);
const E_GREY: [f32; 4] = rgb(0x5F5F5F);
const E_GOLD: [f32; 4] = rgb(0xEDB92D);
/// Scale and centre of the player art (GUESSED).
const S: f32 = 1.4;
const X0: f32 = 640.0 - 493.0 * S * 0.5;
const Y0: f32 = 176.0;
/// Retail text line height, art units.
const LH: f32 = 16.0;
/// Editor rectangle (GUESSED): left, top, width, height.
const ED: [f32; 4] = [260.0, 140.0, 760.0, 420.0];

const ROW_BTN: usize = 0;
const ROW_LIST: usize = 1;
const ROW_NEW: usize = 2;
const ROW_DEL: usize = 3;
const ROW_EDIT: usize = 4;
const ROW_TITLE: usize = 5;

// Hit::Mp3 ids
const H_ROW: usize = 0;
const H_BTN: usize = 10;
const H_LIST: usize = 20; // +0 left, +1 right
const H_TITLE: usize = 22;
const H_GENRE: usize = 24; // +0 left, +1 right, +2 the header
const H_ALT: usize = 30;
const H_NAME: usize = 40; // +0 ok, +1 cancel
const H_LIB: usize = 1000;
const H_PL: usize = 2000;

#[derive(Default)]
pub(crate) struct Mp3Ui {
    row: usize,
    btn: usize,
    /// Pulse / marquee clock, "pop" clock of the last press.
    t: f32,
    pop: Option<f32>,
    title: (String, f32),
    name: Option<NameBox>,
    ed: Option<Editor>,
    txt: HashMap<String, String>,
}
struct NameBox { text: String, new: bool, cursor: usize }
#[derive(Default)]
struct Editor {
    /// 0 playlist, 1 library, 2 genre header.
    focus: u8,
    genres: Vec<String>,
    genre: usize,
    list: Vec<String>,
    /// Cursor in the playlist / the library.
    cur: [usize; 2],
    /// What the right stick / arrows were last used for: the pane to go back to from the header.
    back: u8,
}

impl Editor {
    fn library(&self) -> Vec<crate::music150::Track> {
        let Some(g) = self.genres.get(self.genre) else { return Vec::new() };
        let mut v: Vec<_> = crate::music150::owned().iter().filter(|c| !self.list.contains(c)).filter_map(|c| crate::music150::track(c)).filter(|t| t.genre == *g).collect();
        v.sort_by_key(|t| crate::music150::stock_index(&t.cue));
        v
    }
    fn clamp(&mut self) {
        let n = [self.list.len(), self.library().len()];
        for i in 0..2 { self.cur[i] = self.cur[i].min(n[i].saturating_sub(1)); }
        if self.focus < 2 && n[self.focus as usize] == 0 { self.focus = if n[1 - self.focus as usize] > 0 { 1 - self.focus } else { 2 }; }
    }
    fn highlighted(&self) -> Option<String> {
        match self.focus { 0 => self.list.get(self.cur[0]).cloned(), 1 => self.library().get(self.cur[1]).map(|t| t.cue.clone()), _ => None }
    }
}

fn names(cue: &str) -> (String, String) { crate::music150::track(cue).map_or((cue.to_owned(), String::new()), |t| (t.name, t.artist)) }

/// Words of a retail message on lines of at most `n` characters.
fn wrap(t: &str, n: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    for p in t.split('\n') {
        let mut l = String::new();
        for w in p.split_whitespace() { if !l.is_empty() && l.len() + w.len() >= n { out.push(std::mem::take(&mut l)); } if !l.is_empty() { l.push(' '); } l.push_str(w); }
        out.push(l);
    }
    out.join("\n")
}

/// Text clipped to `w`: cut with "..." (lists); the title uses the marquee.
fn fit(r: &R, t: &str, w: f32, cap: f32) -> String {
    if r.measure(t, cap) <= w { return t.to_owned(); }
    let mut s = t.to_owned();
    while !s.is_empty() && r.measure(&format!("{s}..."), cap) > w { s.pop(); }
    format!("{}...", s.trim_end())
}

impl Frontend {
    /// The retail player is what the AUDIO PLAYER tab shows.
    pub(crate) fn mp3_tab(&self) -> bool { mp3::on() && retail_on() && !self.sr2_mode && self.screen == Screen::Pause && self.pause_tab == TAB_AUDIO }
    /// The playlist editor or the name box covers the tab bar's keys.
    fn mp3_modal(&self) -> bool { self.mp3.ed.is_some() || self.mp3.name.is_some() }
    fn mt(&self, k: &str) -> String { self.mp3.txt.get(k).cloned().unwrap_or_else(|| k.to_owned()) }

    /// Strings + track names from the game's files.
    pub(crate) fn mp3_load(&mut self, assets: &crate::assets::Assets, strings: &HashMap<String, String>) {
        self.mp3.txt = strings.iter().filter(|(k, _)| ["MP3_", "MUSIC_", "CONTROL_", "MENU_TITLE_"].iter().any(|p| k.starts_with(p))).map(|(k, v)| (k.clone(), v.clone())).collect();
        if let Some(n) = strings.get("MP3_PLAYLIST_TITLE") { mp3::set_default_name(n); }
        if !crate::music150::have_stock() && let Ok(b) = assets.read("music_store.xtbl") { crate::music150::parse(&String::from_utf8_lossy(&b)); }
    }

    /// QA (`--menu-shot "pause:audioplayer.<row>[.<button>]"`, row 6 = editor, 7 = name box, 8 = delete dialog): sample songs + state.
    pub(crate) fn mp3_shot(&mut self, sub: &[usize]) {
        let mut seen: HashMap<String, usize> = HashMap::new();
        for i in 0..400 { let Some(t) = crate::music150::stock_at(i) else { break }; let n = seen.entry(t.genre.clone()).or_default(); if *n < 9 { *n += 1; crate::music150::add(&t.cue); } }
        mp3::with(|p| { if p.lists.len() < 2 { p.new_list("Night drive"); p.step_list(1); } p.stop(); p.play_pause(); p.next(false); p.toggle_shuffle(); });
        let row = sub.first().copied().unwrap_or(0);
        (self.mp3.row, self.mp3.btn) = (row.min(5), sub.get(1).copied().unwrap_or(2));
        match row { 6 => { self.mp3_edit(); if let Some(e) = self.mp3.ed.as_mut() { e.list.truncate(12); e.focus = sub.get(1).copied().unwrap_or(1) as u8; e.cur = [3, 2]; } } 7 => { self.mp3.row = ROW_NEW; self.mp3_press(); } 8 => { self.mp3.row = ROW_DEL; self.mp3_press(); } _ => {} }
    }

    pub(crate) fn mp3_tick(&mut self, dt: f32) {
        if !self.mp3_tab() { if self.mp3_modal() { self.mp3_close(); } return; }
        self.mp3.t += dt;
        if let Some(p) = self.mp3.pop.as_mut() { *p += dt; if *p > 0.23 { self.mp3.pop = None; } }
        let title = self.mp3_title();
        if self.mp3.title.0 != title { self.mp3.title = (title, 0.0); } else { self.mp3.title.1 += dt; }
        let pv = self.mp3.ed.as_ref().and_then(|e| e.highlighted());
        mp3::with(|p| p.preview = pv);
    }
    fn mp3_title(&self) -> String {
        mp3::with(|p| if p.st == St::Stopped { None } else { p.track().map(str::to_owned) }).map_or_else(|| ["-"; 15].join(" "), |c| names(&c).0)
    }
    /// Leave the editor (it saves, no question) and the name box.
    pub(crate) fn mp3_close(&mut self) {
        self.mp3.name = None;
        if let Some(e) = self.mp3.ed.take() { mp3::with(|p| { p.preview = None; p.set_tracks(e.list); }); }
    }

    fn mp3_note(&mut self, title: &str, body: &str) {
        let mut d = Dialog::notice(&wrap(&self.mt(body), 52));
        (d.kind, d.title) = (DialogKind::Mp3Note, self.mp3_static(title));
        self.dialog = Some(d);
    }
    /// Dialog titles are `&'static str`: each of the few titles is kept once.
    fn mp3_static(&self, key: &str) -> &'static str {
        static KEPT: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
        let t = self.mt(key);
        let mut k = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = k.iter().find(|s| **s == t) { return s; }
        let s: &'static str = Box::leak(t.into_boxed_str());
        k.push(s);
        s
    }

    fn mp3_edit(&mut self) {
        let list = mp3::with(|p| p.cur_list().tracks.clone());
        let mut genres: Vec<(usize, String)> = Vec::new();
        for t in crate::music150::owned().iter().filter_map(|c| crate::music150::track(c)) { let i = crate::music150::stock_index(&t.cue); match genres.iter_mut().find(|g| g.1 == t.genre) { Some(g) => g.0 = g.0.min(i), None => genres.push((i, t.genre)) } }
        if genres.is_empty() { return self.mp3_note("MENU_TITLE_NOTICE", "MP3_PURCHACE_FIRST_TEXT"); }
        genres.sort();
        let mut e = Editor { focus: 1, back: 1, genres: genres.into_iter().map(|g| g.1).collect(), list, ..Default::default() };
        // open on a genre that still has something to add
        if let Some(g) = (0..e.genres.len()).find(|g| { e.genre = *g; !e.library().is_empty() }) { e.genre = g; } else { e.genre = 0; }
        e.clamp();
        self.mp3.ed = Some(e);
    }

    /// A on the current row.
    fn mp3_press(&mut self) {
        self.mp3.pop = Some(0.0);
        match self.mp3.row {
            ROW_BTN => { let b = self.mp3.btn; mp3::with(|p| match b { 0 => p.prev(), 1 => p.stop(), 2 => p.play_pause(), 3 => p.next(false), 4 => p.toggle_shuffle(), _ => p.toggle_repeat() }) }
            ROW_LIST | ROW_EDIT => self.mp3_edit(),
            ROW_NEW if mp3::with(|p| p.lists.len()) >= mp3::MAX_LISTS => self.mp3_note("MP3_TOO_MANY_LISTS_TITLE", "MP3_TOO_MANY_LISTS_BODY"),
            ROW_NEW => self.mp3.name = Some(NameBox { text: mp3::default_name(), new: true, cursor: 0 }),
            ROW_DEL if mp3::with(|p| p.lists.len()) < 2 => self.mp3_note("MP3_DONT_DELETE_LAST_LIST_TITLE", "MP3_DONT_DELETE_LAST_LIST_BODY"),
            ROW_DEL => {
                let mut d = Dialog::confirm(DialogKind::Mp3Del, &wrap(&self.mt("MP3_CONFIRM_DELETE_LIST_BODY"), 52));
                d.title = self.mp3_static("MP3_CONFIRM_DELETE_LIST_TITLE");
                self.dialog = Some(d);
            }
            _ => {}
        }
    }

    /// Keys on the tab. None = not used here (tab switch, resume).
    pub(crate) fn mp3_key(&mut self, k: MenuKey) -> Option<Action> {
        if self.mp3.name.is_some() { self.mp3_name_key(k); return Some(Action::None); }
        if self.mp3.ed.is_some() { self.mp3_ed_key(k); return Some(Action::None); }
        let d = if k == MenuKey::Left { -1 } else { 1 };
        match k {
            MenuKey::Up => self.mp3.row = (self.mp3.row + 5) % 6,
            MenuKey::Down => self.mp3.row = (self.mp3.row + 1) % 6,
            MenuKey::Left | MenuKey::Right => match self.mp3.row {
                ROW_BTN => self.mp3.btn = (self.mp3.btn as i32 + d).rem_euclid(6) as usize,
                ROW_LIST => { self.mp3.pop = Some(0.0); mp3::with(|p| p.step_list(d)); }
                ROW_TITLE => { self.mp3.pop = Some(0.0); mp3::with(|p| if d < 0 { p.prev() } else { p.next(false) }); }
                _ => {}
            },
            MenuKey::Accept => self.mp3_press(),
            MenuKey::Alt if self.mp3.row == ROW_LIST => self.mp3.name = Some(NameBox { text: mp3::with(|p| p.cur_list().name.clone()), new: false, cursor: 0 }),
            MenuKey::Alt | MenuKey::StickUp | MenuKey::StickDown => {}
            MenuKey::PageLeft | MenuKey::PageRight | MenuKey::Back | MenuKey::Start => return None,
        }
        Some(Action::None)
    }

    // ---- name box ----
    /// The name box takes the keyboard (app.rs sends the typed text here).
    pub fn mp3_typing(&self) -> bool { self.mp3.name.is_some() && self.dialog.is_none() && self.mp3_tab() }
    pub fn mp3_type(&mut self, text: &str) {
        if let Some(n) = self.mp3.name.as_mut() { for c in text.chars().filter(|c| !c.is_control() && *c != '|') { if n.text.chars().count() < mp3::MAX_NAME { n.text.push(c); } } }
    }
    pub fn mp3_erase(&mut self) { if let Some(n) = self.mp3.name.as_mut() { n.text.pop(); } }
    fn mp3_name_key(&mut self, k: MenuKey) {
        let Some(n) = self.mp3.name.as_mut() else { return };
        // pad: up / down change the last letter, right adds one, left removes one
        const L: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ abcdefghijklmnopqrstuvwxyz0123456789";
        match k {
            MenuKey::Up | MenuKey::Down => {
                let c = n.text.pop().unwrap_or(' ');
                let i = L.chars().position(|x| x == c).unwrap_or(0) as i32 + if k == MenuKey::Up { -1 } else { 1 };
                n.text.push(L.chars().nth(i.rem_euclid(L.len() as i32) as usize).unwrap_or('A'));
            }
            MenuKey::Right => if n.text.chars().count() < mp3::MAX_NAME { n.text.push('A') },
            MenuKey::Left => { n.text.pop(); }
            MenuKey::PageLeft | MenuKey::PageRight => n.cursor ^= 1,
            MenuKey::Accept | MenuKey::Start => { let ok = n.cursor == 0; self.mp3_name_done(ok); }
            MenuKey::Back => self.mp3_name_done(false),
            _ => {}
        }
    }
    fn mp3_name_done(&mut self, ok: bool) {
        let Some(n) = self.mp3.name.take() else { return };
        if !ok || n.text.trim().is_empty() { return; } // VERIFIED: cancelled / empty = no list
        mp3::with(|p| if n.new { p.new_list(&n.text); } else { p.rename(&n.text); });
    }

    // ---- editor ----
    fn mp3_ed_key(&mut self, k: MenuKey) {
        let mut full = false;
        let Some(e) = self.mp3.ed.as_mut() else { return };
        let n = [e.list.len(), e.library().len()];
        let f = e.focus as usize;
        match k {
            MenuKey::Back | MenuKey::Start => return self.mp3_close(),
            MenuKey::Alt if f == 2 => { e.focus = if n[e.back as usize] > 0 { e.back } else { 1 - e.back }; }
            MenuKey::Alt => { e.back = e.focus; e.focus = 2; }
            MenuKey::Left | MenuKey::Right if f == 2 => {
                let d = if k == MenuKey::Left { -1 } else { 1 };
                e.genre = (e.genre as i32 + d).rem_euclid(e.genres.len().max(1) as i32) as usize;
                e.cur[1] = 0;
                return;
            }
            MenuKey::Accept if f == 2 => { e.focus = if n[1] > 0 { 1 } else { 0 }; }
            MenuKey::Down if f == 2 => { e.focus = if n[1] > 0 { 1 } else { 0 }; }
            MenuKey::Left if f == 0 && n[1] > 0 => e.focus = 1,
            MenuKey::Right if f == 1 && n[0] > 0 => e.focus = 0,
            MenuKey::Up if f < 2 => e.cur[f] = e.cur[f].saturating_sub(1),
            MenuKey::Down if f < 2 => e.cur[f] = (e.cur[f] + 1).min(n[f].saturating_sub(1)),
            MenuKey::Accept if f == 1 => {
                if e.list.len() >= mp3::MAX_TRACKS { full = true; }
                else if let Some(c) = e.highlighted() { e.list.push(c); }
            }
            MenuKey::Accept if f == 0 && n[0] > 0 => { e.list.remove(e.cur[0]); }
            MenuKey::PageLeft | MenuKey::StickUp if f == 0 && n[0] > 1 && e.cur[0] > 0 => { e.list.swap(e.cur[0], e.cur[0] - 1); e.cur[0] -= 1; }
            MenuKey::PageRight | MenuKey::StickDown if f == 0 && e.cur[0] + 1 < n[0] => { e.list.swap(e.cur[0], e.cur[0] + 1); e.cur[0] += 1; }
            _ => {}
        }
        e.clamp();
        if full { self.mp3_note("MP3_PLAYLIST_ERROR_TITLE", "MP3_PLAYLIST_TOO_MANY_TRACKS"); }
    }

    // ---- mouse ----
    pub(crate) fn mp3_hover(&mut self, id: usize) {
        match id {
            H_BTN..=15 => { (self.mp3.row, self.mp3.btn) = (ROW_BTN, id - H_BTN); }
            1..=5 => self.mp3.row = id - H_ROW,
            H_NAME | 41 => if let Some(n) = self.mp3.name.as_mut() { n.cursor = id - H_NAME; },
            _ => {}
        }
    }
    pub(crate) fn mp3_click(&mut self, id: usize) {
        self.mp3_hover(id);
        match id {
            H_BTN..=15 | 2..=4 => self.mp3_press(),
            ROW_LIST => self.mp3_press(),
            H_LIST | 21 => { self.mp3.row = ROW_LIST; self.mp3_key(if id == H_LIST { MenuKey::Left } else { MenuKey::Right }); }
            H_TITLE | 23 => { self.mp3.row = ROW_TITLE; self.mp3_key(if id == H_TITLE { MenuKey::Left } else { MenuKey::Right }); }
            H_GENRE | 25 => { if let Some(e) = self.mp3.ed.as_mut() { if e.focus < 2 { e.back = e.focus; } e.focus = 2; } self.mp3_ed_key(if id == H_GENRE { MenuKey::Left } else { MenuKey::Right }); }
            26 | H_ALT => { self.mp3_key(MenuKey::Alt); }
            H_NAME | 41 => self.mp3_name_done(id == H_NAME),
            _ if id >= H_LIB => if let Some(e) = self.mp3.ed.as_mut() {
                // first click highlights (and previews), a click on the highlighted track adds / removes it
                let (f, i) = if id >= H_PL { (0u8, id - H_PL) } else { (1u8, id - H_LIB) };
                let again = e.focus == f && e.cur[f as usize] == i;
                (e.focus, e.cur[f as usize]) = (f, i);
                if again { self.mp3_ed_key(MenuKey::Accept); }
            },
            _ => {}
        }
    }

    // ---- drawing ----
    /// The whole tab below the tab bar + footer. Hit ids are offset by 1000 in `r.hits` (pause_menu.rs maps them to Hit::Mp3).
    pub(super) fn mp3_draw(&self, r: &mut R) {
        if let Some(e) = &self.mp3.ed { self.mp3_draw_editor(r, e); } else { self.mp3_draw_player(r); }
        if let Some(n) = &self.mp3.name {
            r.hits.clear();
            let shown = format!("{}{}", n.text, if (self.t * 2.0) as i32 % 2 == 0 { "_" } else { " " });
            let title = if n.new { self.mt("MP3_LIST_NAME_TITLE") } else { self.mt("MP3_LIST_RENAME") };
            let hits = super::dialog(r.q, r.f, r.w, r.h, &title.to_uppercase(), &[&shown], &["OK", "CANCEL"], n.cursor);
            r.hits.extend(hits.into_iter().map(|(rc, i)| (rc, 1000 + H_NAME + i)));
        }
    }

    /// Footer items left to right, then BACK / RESUME on the second line.
    fn mp3_footer(&self, r: &mut R, items: &[(&[Act], String)], back: &str) {
        let mut x = 140.0;
        for (acts, label) in items {
            for a in *acts { x += r.glyph(*a, x, 596.0, 23.0) + 3.0; }
            r.text(label, x + 3.0, 596.0, 17.5, TEXT, -1, true);
            x += 3.0 + r.measure(label, 17.5) + 30.0;
        }
        r.legend(Act::Back, back, 140.0, 641.0, false);
    }

    fn mp3_draw_player(&self, r: &mut R) {
        let (list, nlists, st, shuffle, repeat) = mp3::with(|p| (p.cur_list().name.clone(), p.lists.len(), p.st, p.shuffle, p.repeat));
        let ui = &self.mp3;
        let px = |x: f32| X0 + x * S;
        let py = |y: f32| Y0 + y * S;
        let cap = LH * S * 0.68;
        r.spr(S13, BASE, X0, Y0, 493.0 * S, 248.0 * S, WHITE_);
        // pulse 0.6 <-> 1.0 at 0.5/s; pop: down 1/s to 0.85, up 1.875/s
        let ph = (ui.t * 0.5) % 0.8;
        let pulse = [1.0, 1.0, 1.0, if ph < 0.4 { 1.0 - ph } else { 0.2 + ph }];
        let pop = ui.pop.map_or(1.0, |p| if p < 0.15 { 1.0 - p } else { (0.85 + (p - 0.15) * 1.875).min(1.0) });
        // title (row 5) above the buttons
        let (tx, tw, tc) = (80.0, 280.0, 37.0 + LH * 0.5);
        let sel = ui.row == ROW_TITLE;
        if sel { r.spr(S13, SELECT, px(tx), py(37.0), tw * S, LH * S, pulse); }
        let col = if sel { T_SEL } else { T_UNSEL };
        let aw = 9.0;
        if sel {
            for (a, x, id) in [(ARROW_L, tx, H_TITLE), (ARROW_R, tx + tw - aw, H_TITLE + 1)] { r.spr(S13, a, px(x), py(37.0) + 1.0, aw * S, (LH - 1.5) * S, WHITE_); let _ = id; }
        }
        r.hit(px(tx), py(37.0), tw * S, LH * S, 1000 + ROW_TITLE);
        r.hit(px(tx), py(37.0), aw * 2.0 * S, LH * S, 1000 + H_TITLE);
        r.hit(px(tx + tw - aw * 2.0), py(37.0), aw * 2.0 * S, LH * S, 1000 + H_TITLE + 1);
        let (cx0, cw) = (px(tx + aw + 3.0), (tw - 2.0 * aw - 6.0) * S);
        let w = r.measure(&ui.title.0, cap);
        let title = if ui.title.0.is_empty() { self.mp3_title() } else { ui.title.0.clone() };
        if w <= cw { r.text(&title, cx0 + cw * 0.5, py(tc), cap, col, 0, false); } else {
            // marquee: runs 20 units/s until its end shows, fades out 1 s, jumps back, fades in 1 s
            let run = (w - cw) / (20.0 * S);
            let t = ui.title.1 % (run + 2.0);
            let (off, a) = if t < 1.0 && ui.title.1 > run + 2.0 { (0.0, t) } else if t < run { (t * 20.0 * S, 1.0) } else { (w - cw, (1.0 - (t - run)).clamp(0.0, 1.0)) };
            clip_text(r, &title, cx0 - off, py(tc), cap, [col[0], col[1], col[2], a], cx0, cx0 + cw);
        }
        // row 0: the six buttons
        let (rx, rw) = (65.0, 295.0);
        let ry = |i: usize| 67.0 + LH * i as f32;
        let slot = rw / 6.0;
        for i in 0..6 {
            let s = ui.row == ROW_BTN && ui.btn == i;
            let x = rx + slot * i as f32;
            if s { r.spr(S13, SELECT, px(x), py(ry(0) - 6.0), slot * S, 28.0 * S, pulse); }
            let (art, on) = match i {
                0 => (C_PREV, None), 1 => (C_STOP, None), 2 => (if st == St::Playing { C_PAUSE } else { C_PLAY }, None), 3 => (C_NEXT, None),
                4 => (if shuffle { C_SHUFFLE } else { C_SHUFFLE_OFF }, Some(shuffle)), _ => (if repeat { C_LOOP } else { C_LOOP_OFF }, Some(repeat)),
            };
            let c = match (on, s) { (Some(true), true) => ON_SEL, (Some(true), false) => ON_UNSEL, (_, true) => B_SEL, (_, false) => B_UNSEL };
            let k = if s { pop } else { 1.0 };
            let (w, h) = (34.0 * k * S, 28.0 * k * S);
            r.spr(S13, [art[0], art[1], 34.0, 28.0], px(x + slot * 0.5) - w * 0.5, py(ry(0) + 8.0) - h * 0.5, w, h, c);
            r.hit(px(x), py(ry(0) - 6.0), slot * S, 28.0 * S, 1000 + H_BTN + i);
        }
        // rows 1..4 (the buttons are taller than a text line: the text rows start below them)
        let ty = |i: usize| 67.0 + 24.0 + LH * (i - 1) as f32;
        let mid = rx + rw * 0.4;
        r.text(&self.mt("MP3_OPTIONS_PLAY_LIST"), px(rx + 2.0), py(ty(1) + LH * 0.5), cap, T_UNSEL, -1, false);
        let s = ui.row == ROW_LIST;
        let lw = rx + rw - mid;
        if s { r.spr(S13, SELECT, px(mid), py(ty(1)), lw * S, LH * S, pulse); }
        r.hit(px(mid), py(ty(1)), lw * S, LH * S, 1000 + ROW_LIST);
        let c = if s { T_SEL } else { T_UNSEL };
        for (i, (a, x)) in [(ARROW_L, mid + 2.0), (ARROW_R, rx + rw - aw - 2.0)].into_iter().enumerate() {
            r.spr(S13, a, px(x), py(ty(1)) + 1.0, aw * S, (LH - 1.5) * S, if s { WHITE_ } else { T_UNSEL });
            r.hit(px(x - 3.0), py(ty(1)), (aw + 6.0) * S, LH * S, 1000 + H_LIST + i);
        }
        let k = cap * if s { pop } else { 1.0 };
        let t = fit(r, &list, (lw - 2.0 * aw - 10.0) * S, k);
        r.text(&t, px(mid + lw * 0.5), py(ty(1) + LH * 0.5), k, c, 0, false);
        for (i, key) in [(ROW_NEW, "MP3_OPTIONS_NEW_LIST"), (ROW_DEL, "MP3_OPTIONS_DELETE_LIST"), (ROW_EDIT, "MP3_OPTIONS_EDIT_LIST")] {
            let s = ui.row == i;
            if s { r.spr(S13, SELECT, px(rx), py(ty(i)), rw * S, LH * S, pulse); }
            r.text(&self.mt(key), px(rx + 2.0), py(ty(i) + LH * 0.5), cap * if s { pop } else { 1.0 }, if s { T_SEL } else { T_UNSEL }, -1, false);
            r.hit(px(rx), py(ty(i)), rw * S, LH * S, 1000 + i);
        }
        let m = |k: &str| self.mt(k);
        let a: &[Act] = &[Act::Accept];
        let lr: &[Act] = &[Act::LeftRight];
        let items: Vec<(&[Act], String)> = match ui.row {
            ROW_BTN => vec![(a, m(match ui.btn { 0 => "MP3_LASTTRACK", 1 => "MP3_STOP", 2 if st == St::Playing => "MP3_PAUSE", 2 => "MP3_PLAY", 3 => "MP3_NXTTRACK", 4 => "MP3_SHUFFLE_TOG", _ => "MP3_REPEAT_TOG" })), (lr, m("CONTROL_CHANGE_OPTION"))],
            ROW_LIST => {
                let mut v: Vec<(&[Act], String)> = Vec::new();
                if nlists > 1 { v.push((lr, m("MP3_LIST_CHANGE"))); }
                v.push((a, m("MP3_LIST_EDIT")));
                v.push((&[Act::Randomize], m("MP3_LIST_RENAME")));
                v
            }
            ROW_TITLE => vec![(lr, m("CONTROL_CHANGE_TRACK"))],
            _ => vec![(a, m("CONTROL_SELECT"))],
        };
        self.mp3_footer(r, &items, &m("CONTROL_RESUME"));
    }

    fn mp3_draw_editor(&self, r: &mut R, e: &Editor) {
        let [x, y, w, h] = ED;
        let lh = LH * S;
        let cap = lh * 0.68;
        let mid = x + w * 0.5;
        r.solid(x, y, w, h, [0.0, 0.0, 0.0, 0.72]);
        let (top, det) = (y + lh + 8.0, y + h - 2.0 * lh - 10.0);
        // header: genre left, playlist name right
        let g = e.genres.get(e.genre).map(|g| self.mt(g)).unwrap_or_default();
        let gx = x + w * 0.25;
        let hy = y + 4.0 + lh * 0.5;
        if e.focus == 2 {
            let gw = r.measure(&g, cap);
            r.spr(S13, R_SELECT, gx - w * 0.2, hy - lh * 0.5, w * 0.4, lh, self.mp3_pulse());
            r.text(&g, gx, hy, cap, [0.0, 0.0, 0.0, 1.0], 0, false);
            for (i, (a, ax)) in [(R_ARROW_L, gx - gw.max(120.0) * 0.5 - 26.0), (R_ARROW_R, gx + gw.max(120.0) * 0.5 + 10.0)].into_iter().enumerate() {
                r.spr(S13, a, ax, hy - 9.0, 14.0, 18.0, [0.0, 0.0, 0.0, 1.0]);
                r.hit(ax - 5.0, hy - lh * 0.5, 24.0, lh, 1000 + H_GENRE + i);
            }
        } else {
            r.text(&g, gx, hy, cap, WHITE_, 0, false);
            r.hit(gx - w * 0.2, hy - lh * 0.5, w * 0.4, lh, 1000 + 26);
        }
        r.text(&mp3::with(|p| p.cur_list().name.clone()), x + w * 0.75, hy, cap, WHITE_, 0, false);
        // rules: under the header, above the details, bottom, left + right (none in the middle)
        for ly in [top - 2.0, det - 2.0, y + h] { r.solid(x, ly, w, 1.5, E_GREY); }
        for lx in [x, x + w] { r.solid(lx, top - 2.0, 1.5, y + h - top + 2.0, E_GREY); }
        let lib: Vec<String> = e.library().into_iter().map(|t| t.cue).collect();
        self.mp3_pane(r, &lib, e.cur[1], e.focus == 1, [x + 5.0, top + 2.0, w * 0.5 - 10.0, det - top - 6.0], H_LIB);
        self.mp3_pane(r, &e.list, e.cur[0], e.focus == 0, [mid + 5.0, top + 2.0, w * 0.5 - 10.0, det - top - 6.0], H_PL);
        // details of the highlighted track
        let (lt, la) = (self.mt("MP3_PLAYLIST_DETAILS_TITLE"), self.mt("MP3_PLAYLIST_DETAILS_ARTIST"));
        let lw = r.measure(&lt, cap).max(r.measure(&la, cap)) + 10.0;
        let (tn, ta) = e.highlighted().map(|c| names(&c)).unwrap_or_default();
        for (i, (l, v)) in [(lt, tn), (la, ta)].into_iter().enumerate() {
            let yc = det + 3.0 + lh * (i as f32 + 0.5);
            r.text(&l, x + 10.0, yc, cap, E_GREY, -1, false);
            let v = fit(r, &v, w - lw - 24.0, cap);
            r.text(&v, x + 10.0 + lw, yc, cap, WHITE_, -1, false);
        }
        let m = |k: &str| self.mt(k);
        let (a, xb): (&[Act], &[Act]) = (&[Act::Accept], &[Act::Randomize]);
        let items: Vec<(&[Act], String)> = match e.focus {
            1 => vec![(a, m("MP3_CTRL_ADD_TRK")), (xb, m("MP3_CTRL_SWITCH_GENRE"))],
            0 => { let mut v: Vec<(&[Act], String)> = vec![(a, m("MP3_CTRL_REMOVE_TRK")), (xb, m("MP3_CTRL_SWITCH_GENRE"))]; if e.list.len() > 1 { v.push((&[Act::PageLeft, Act::PageRight], m("MP3_FOOTER_MOVE_TRACK"))); } v }
            _ => vec![(&[Act::LeftRight], m("MP3_CTRL_CHANGE_GENRE")), (xb, m("MP3_CTRL_RETURN_LIST"))],
        };
        self.mp3_footer(r, &items, &m("CONTROL_BACK"));
    }
    fn mp3_pulse(&self) -> [f32; 4] { let ph = (self.mp3.t * 0.5) % 0.8; [1.0, 1.0, 1.0, if ph < 0.4 { 1.0 - ph } else { 0.2 + ph }] }

    fn mp3_pane(&self, r: &mut R, cues: &[String], cur: usize, focus: bool, [x, y, w, h]: [f32; 4], id: usize) {
        let lh = LH * S;
        if cues.is_empty() { let t = self.mt("MP3_PLAYLIST_EMPTY"); return r.text(&t, x + w * 0.5, y + h * 0.5, lh * 0.68, WHITE_, 0, false); }
        let rh = lh * 0.92;
        let vis = ((h / rh) as usize).max(1);
        let first = cur.saturating_sub(vis / 2).min(cues.len().saturating_sub(vis)); // the cursor stays in the middle
        let bar = if cues.len() > vis { 23.0 } else { 0.0 };
        for (i, c) in cues.iter().enumerate().skip(first).take(vis) {
            let yc = y + (i - first) as f32 * rh + rh * 0.5;
            let s = i == cur;
            let cap = lh * 0.68 * if s { 0.92 } else { 0.736 };
            if s && focus { r.spr(S13, R_SELECT, x, yc - rh * 0.5, w - bar, rh, self.mp3_pulse()); }
            let col = match (s, focus) { (true, true) => [0.0, 0.0, 0.0, 1.0], (true, false) => E_GOLD, _ => E_GREY };
            let t = fit(r, &names(c).0, w - bar - 6.0, cap);
            r.text(&t, x + 3.0, yc, cap, col, -1, false);
            r.hit(x, yc - rh * 0.5, w - bar, rh, 1000 + id + i);
        }
        if bar > 0.0 {
            let k = vis as f32 / cues.len() as f32;
            r.solid(x + w - 15.0, y, 8.0, h, [0.12, 0.12, 0.12, 1.0]);
            r.solid(x + w - 15.0, y + h * first as f32 / cues.len() as f32, 8.0, h * k, E_GREY);
        }
    }
}

/// Text cut at x0 / x1 (reference units), for the title marquee.
fn clip_text(r: &mut R, t: &str, x: f32, yc: f32, cap: f32, c: [f32; 4], x0: f32, x1: f32) {
    let at = r.q.len();
    r.text(t, x, yc, cap, c, -1, false);
    let (a, b) = (r.x(x0), r.x(x1));
    let q = r.q.split_off(at);
    for mut u in q {
        let (l, w) = (u.pos[0], u.size[0]);
        if w <= 0.0 || l >= b || l + w <= a { continue; }
        let (f0, f1) = (((a - l) / w).clamp(0.0, 1.0), ((b - l) / w).clamp(0.0, 1.0));
        let (u0, u1) = (u.uv[0][0], u.uv[1][0]);
        let (n0, n1) = (u0 + (u1 - u0) * f0, u0 + (u1 - u0) * f1);
        (u.uv[0][0], u.uv[3][0], u.uv[1][0], u.uv[2][0]) = (n0, n0, n1, n1);
        u.pos[0] = l + w * f0;
        u.size[0] = w * (f1 - f0);
        r.q.push(u);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tab driven by keys only (the same MenuKeys as keyboard, Xbox and PlayStation pads send).
    #[test]
    fn mp3_180_menu_keys() {
        let _g = mp3::TEST.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).unwrap();
        crate::music150::parse(&String::from_utf8_lossy(&packs.read("music_store.xtbl").unwrap()));
        let songs: Vec<String> = (0..30).filter_map(crate::music150::stock_at).map(|t| t.cue).collect();
        crate::mp3player180::from_save(&[], &songs[..3]);
        for s in &songs { crate::music150::add(s); }
        mp3::with(|p| { p.lists[0].name = "A".into(); p.set_tracks(songs[..3].to_vec()); });
        let mut f = Frontend::new(Screen::Pause);
        f.in_game = true;
        f.pause_tab = TAB_AUDIO;
        use MenuKey as K;
        for _ in 0..2 { f.key(K::Right); }
        f.key(K::Accept);
        assert_eq!(mp3::with(|p| (p.st, p.track().map(str::to_owned))), (St::Playing, Some(songs[0].clone())));
        f.key(K::Up); // wraps to the title row
        f.key(K::Right);
        assert_eq!(mp3::with(|p| p.track().map(str::to_owned)), Some(songs[1].clone()));
        // new playlist by typing
        for _ in 0..3 { f.key(K::Down); }
        f.key(K::Accept);
        assert!(f.mp3_typing());
        for _ in 0..20 { f.mp3_erase(); }
        f.mp3_type("Drive|by\u{8}");
        f.key(K::Accept);
        assert_eq!(mp3::with(|p| (p.list, p.cur_list().name.clone())), (1, "Driveby".into()));
        // editor: add two, move, remove
        f.key(K::Down);
        f.key(K::Down);
        f.key(K::Accept);
        f.mp3_tick(0.1);
        assert!(mp3::with(|p| p.preview.is_some()), "highlight previews");
        f.key(K::Accept);
        f.key(K::Accept);
        f.key(K::Right);
        f.key(K::Down);
        f.key(K::PageLeft);
        f.key(K::Back);
        let l = mp3::with(|p| p.cur_list().tracks.clone());
        assert!(l.len() == 2 && crate::music150::stock_index(&l[0]) > crate::music150::stock_index(&l[1]), "{l:?}");
        assert!(mp3::with(|p| p.preview.is_none()) && f.screen == Screen::Pause);
        // rename with X, delete with a question
        for _ in 0..3 { f.key(K::Up); }
        f.key(K::Alt);
        f.mp3_type("!");
        f.key(K::Accept);
        assert_eq!(mp3::with(|p| p.cur_list().name.clone()), "Driveby!");
        f.key(K::Down);
        f.key(K::Down);
        f.key(K::Accept);
        f.key(K::Up);
        f.key(K::Accept);
        assert_eq!(mp3::with(|p| p.lists.len()), 1);
        f.key(K::Accept);
        f.key(K::Accept); // last list: notice
        assert_eq!(mp3::with(|p| p.lists.len()), 1);
        // save round trip
        mp3::with(|p| p.toggle_repeat());
        let mut items = vec!["music150:X".to_string()];
        mp3::to_save(&mut items);
        mp3::to_save(&mut items);
        let want = mp3::with(|p| p.lists.clone());
        mp3::from_save(&[], &[]);
        mp3::from_save(&items, &songs);
        assert!(mp3::with(|p| p.lists == want && p.repeat && p.st == St::Stopped));
        // tab keys still leave the tab, B resumes
        f.key(K::PageRight);
        assert_eq!(f.pause_tab, TAB_SAVELOAD);
        f.key(K::PageLeft);
        f.key(K::Back);
        assert_eq!(f.screen, Screen::InGame);
        mp3::with(|p| *p = mp3::Player::new());
        crate::music150::from_save(&Default::default());
    }
}
