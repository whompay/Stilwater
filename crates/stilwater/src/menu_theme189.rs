// SPDX-License-Identifier: Apache-2.0
//! theme189 (STILWATER_THEME189, default ON, =0 = old): the main menu can look and sound like Saints Row 1 or Saints Row 2.
//! The rows stay the same; THEME switches, QUIT GAME under it closes the game (after a question). Kept in options.txt (`menu_theme`).
//!
//! The Saints Row 2 look is the player's own retail files: main_menu.vint_doc (logo, borders, ornaments, item, glow, animations),
//! the vista_final_1..5.bik backdrops and the SYS_FE_MUSIC playlist of music.xtbl.
//! VERIFIED (main_menu.lua): item distance 30, scales 1 / 0.8, tints, glow width, which animation runs when, 0.8 black over the
//! menu behind a sub screen, two sparkles at a time.
//! GUESSED: the movies play in order from a random one; more than 8 rows move closer together so that they end above the lower
//! border; sub screens keep this engine's layout and take the SR2 font and highlight; the music level.

use crate::sr2_vint::{Kind, PV, Ui};
use sr_formats::sr2_tables::Sr2Install;
use sr_ui::{FontAtlas, UiQuad};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use stilwater_audio::SoundClip;

pub(crate) const ROW_SR1: &str = "THEME: SAINTS ROW";
pub(crate) const ROW_SR2: &str = "THEME: SAINTS ROW 2";
pub(crate) const ROW_QUIT: &str = "QUIT GAME";
/// Main_menu_styles.highlight_tint.
pub(crate) const YELLOW: [f32; 4] = [0.898, 0.749, 0.054, 1.0];
pub(crate) const GLOW_MID: &str = "ui_mainmenu_item_glow_mid";
pub(crate) const GLOW_SIDE: &str = "ui_mainmenu_item_glow_side";

static SR2: AtomicBool = AtomicBool::new(false);

pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_THEME189").map_or(true, |v| v.trim() != "0"))
}
/// The player's Saints Row 2 is there.
pub(crate) fn have_sr2() -> bool {
    static HAVE: OnceLock<bool> = OnceLock::new();
    *HAVE.get_or_init(|| crate::saves::sr2_install().is_some())
}
/// The main menu wears the Saints Row 2 theme.
pub(crate) fn on() -> bool { enabled() && SR2.load(Ordering::Relaxed) && have_sr2() }
pub(crate) fn set(sr2: bool) {
    if SR2.swap(sr2, Ordering::Relaxed) != sr2 { log::info!("theme189: menu theme {}", if sr2 { "Saints Row 2" } else { "Saints Row" }); }
}
pub(crate) fn toggle() { set(!SR2.load(Ordering::Relaxed)); }
/// options.txt.
pub(crate) fn parse(v: &str) { set(v == "sr2"); }
pub(crate) fn save_line() -> String { format!("menu_theme={}\n", if SR2.load(Ordering::Relaxed) { "sr2" } else { "sr1" }) }
pub(crate) fn row() -> &'static str { if on() { ROW_SR2 } else { ROW_SR1 } }

// ---------------------------------------------------------------- the menu

/// Distance of the rows (1280x720 frame): retail 30, closer when they would run into the lower border.
fn pitch(rows: usize) -> f32 { 30f32.min(216.0 / rows.saturating_sub(1).max(1) as f32) }

struct Item { item: u32, text: u32, glow: u32 }

pub(crate) struct Menu {
    ui: Ui,
    doc: u32,
    items_grp: u32,
    template: u32,
    select: u32,
    deselect: u32,
    /// Corner ornaments with their place in the document.
    corners: Vec<(u32, [f32; 2])>,
    labels: Vec<String>,
    items: Vec<Item>,
    cursor: usize,
    /// Black over the menu while a sub screen is open.
    dark: f32,
    /// Sparkles: animation, its alpha tween; running ones.
    bling: Vec<(u32, u32)>,
    running: Vec<usize>,
    seed: u32,
}

impl Menu {
    pub(crate) fn open() -> Option<Self> {
        let inst = Arc::new(Sr2Install::find_default()?);
        let mut ui = Ui::new(inst);
        let Some(doc) = ui.load_doc_objects("main_menu") else { log::warn!("theme189: main_menu.vint_doc missing"); return None };
        let find = |ui: &Ui, n: &str| ui.find(n, 0, doc);
        for h in 1..ui.objs.len() as u32 {
            if ui.obj(h).is_some_and(|o| o.kind == Kind::Anim) { ui.set_prop(h, "is_paused", PV::B(true)); }
        }
        // main_menu_visual_set("init") + main_menu_init
        for n in ["loading_grp", "press_start_grp", "main_menu_grp", "logo_bling", "logo", "ornate_left", "ornate_right", "main_menu_screen"] {
            let h = find(&ui, n);
            ui.set_prop(h, "alpha", PV::F(0.0));
        }
        let (items_grp, template, select, deselect) = (find(&ui, "menu_items"), find(&ui, "menu_item"), find(&ui, "text_item_select"), find(&ui, "text_item_deselect"));
        if [items_grp, template, select, deselect].contains(&0) { log::warn!("theme189: unknown main_menu.vint_doc"); return None; }
        ui.set_prop(template, "visible", PV::B(false));
        let mut m = Self { ui, doc, items_grp, template, select, deselect, corners: Vec::new(), labels: Vec::new(), items: Vec::new(), cursor: 0, dark: 0.0, bling: Vec::new(), running: Vec::new(), seed: 0x9e37_79b9 ^ now_seed() };
        for n in ["ornate_top_left", "ornate_top_right", "ornate_bottom_left", "ornate_bottom_right"] {
            let h = m.ui.find(n, 0, doc);
            if let Some(PV::V2(a)) = m.ui.obj(h).and_then(|o| o.props.get(&crate::sr2_vint::p::ANCHOR).cloned()) { m.corners.push((h, a)); }
        }
        // retail starts the lower black bar exactly where the brush edge ends: a hairline of the movie showed between them
        let h = m.ui.find("grit_bottom_black", 0, doc);
        m.ui.set_prop(h, "anchor", PV::V2([0.0, 666.0]));
        m.bling_init();
        m.play_by_name("intro_ornate_anim", 0.0);
        m.play_by_name("intro_logo_anim", 0.2);
        m.play_by_name("intro_menu_anim", 0.5);
        Some(m)
    }

    fn play(&mut self, anim: u32, after: f32) {
        let t = self.ui.time as f32 + after;
        self.ui.set_prop(anim, "start_time", PV::F(t));
        self.ui.set_prop(anim, "is_paused", PV::B(false));
    }
    fn play_by_name(&mut self, n: &str, after: f32) { let h = self.ui.find(n, 0, self.doc); if h != 0 { self.play(h, after); } }

    fn rand(&mut self, n: u32) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed % n.max(1)
    }

    fn bling_init(&mut self) {
        let bmp = self.ui.find("bling_0", 0, self.doc);
        if bmp == 0 { return; }
        self.ui.set_prop(bmp, "alpha", PV::F(0.0));
        for i in 0..15 {
            let anim = self.ui.find(&format!("bling_{i}_anim"), 0, self.doc);
            let twn = self.ui.find("bling_0_alpha_twn_2", anim, 0);
            if anim == 0 || twn == 0 { continue; }
            let copy = self.ui.clone_obj(bmp, None);
            self.ui.set_prop(anim, "target_handle", PV::I(i64::from(copy)));
            self.ui.set_prop(twn, "end_event", PV::S("theme189_bling".into()));
            self.bling.push((anim, twn));
        }
        for _ in 0..2 { self.bling_start(); }
    }
    fn bling_start(&mut self) {
        let free: Vec<usize> = (0..self.bling.len()).filter(|i| !self.running.contains(i)).collect();
        if free.is_empty() { return; }
        let i = free[self.rand(free.len() as u32) as usize];
        let wait = 1 + self.rand(3);
        self.running.push(i);
        self.play(self.bling[i].0, wait as f32);
    }

    /// main_menu_build.
    fn build(&mut self, labels: Vec<String>, cursor: usize) {
        for i in std::mem::take(&mut self.items) { self.ui.destroy(i.item); }
        let step = pitch(labels.len());
        for (i, l) in labels.iter().enumerate() {
            let item = self.ui.clone_obj(self.template, Some(self.items_grp));
            let (text, glow) = (self.ui.find("item_text", item, 0), self.ui.find("item_glow", item, 0));
            self.ui.set_prop(text, "text_tag", PV::S(l.clone()));
            let w = (self.ui.unscaled_size(text)[0] - 20.0).max(10.0);
            let (mid, left, right) = (self.ui.find("glow_mid", glow, 0), self.ui.find("glow_left", glow, 0), self.ui.find("glow_right", glow, 0));
            let src = self.ui.unscaled_size(mid)[0].max(1.0);
            let high = self.ui.obj(mid).and_then(|o| o.props.get(&crate::sr2_vint::p::SCALE).cloned());
            let high = if let Some(PV::V2(s)) = high { s[1] } else { 1.0 };
            self.ui.set_prop(mid, "scale", PV::V2([w / src, high]));
            self.ui.set_prop(left, "anchor", PV::V2([-w * 0.5, 0.0]));
            self.ui.set_prop(right, "anchor", PV::V2([w * 0.5, 0.0]));
            self.ui.set_prop(text, "tint", PV::V3([0.6314, 0.6314, 0.634]));
            self.ui.set_prop(item, "scale", PV::V2([0.8, 0.8]));
            self.ui.set_prop(glow, "alpha", PV::F(0.0));
            self.ui.set_prop(item, "anchor", PV::V2([0.0, -2.0 + step * i as f32]));
            self.ui.set_prop(item, "visible", PV::B(true));
            self.items.push(Item { item, text, glow });
        }
        self.labels = labels;
        self.cursor = cursor.min(self.items.len().saturating_sub(1));
        self.highlight(-2.0);
    }
    fn highlight(&mut self, after: f32) {
        let Some(i) = self.items.get(self.cursor) else { return };
        let h = i.item;
        self.ui.set_prop(self.select, "target_handle", PV::I(i64::from(h)));
        self.ui.set_prop(h, "depth", PV::F(-50.0));
        self.play(self.select, after);
    }
    /// main_menu_update_nav_bar.
    fn go(&mut self, to: usize) {
        if let Some(Item { item, text, glow }) = self.items.get(self.cursor) {
            let (item, text, glow) = (*item, *text, *glow);
            let anim = self.ui.clone_obj(self.deselect, None);
            self.ui.set_prop(anim, "target_handle", PV::I(i64::from(item)));
            self.ui.set_prop(item, "depth", PV::F(0.0));
            use crate::sr2_vint::p;
            let get = |ui: &Ui, h: u32, k: u32| ui.obj(h).and_then(|o| o.props.get(&k).cloned());
            let twn = self.ui.find("menu_item_select", anim, 0);
            if let Some(v) = get(&self.ui, text, p::TINT) { self.ui.set_prop(twn, "start_value", v); }
            let twn = self.ui.find("item_glow_alpha_twn_1", anim, 0);
            if let Some(v) = get(&self.ui, glow, p::ALPHA) { self.ui.set_prop(twn, "start_value", v); }
            self.ui.set_prop(twn, "end_event", PV::S("theme189_done".into()));
            self.play(anim, 0.0);
        }
        self.cursor = to;
        self.highlight(0.0);
    }

    pub(crate) fn tick(&mut self, dt: f32, sub_screen: bool) {
        let to = if sub_screen { 0.8 } else { 0.0 };
        let d = dt * 0.8 / 0.5; // menu_screen_fade_anim: half a second
        self.dark += (to - self.dark).clamp(-d, d);
        let h = self.ui.find("main_menu_screen", 0, self.doc);
        self.ui.set_prop(h, "alpha", PV::F(self.dark));
        let h = self.ui.find("main_menu_grp", 0, self.doc);
        self.ui.set_prop(h, "visible", PV::B(!sub_screen)); // sub screens are drawn where the rows are
        let h = self.ui.find("logo_sr2", 0, self.doc);
        self.ui.set_prop(h, "visible", PV::B(!sub_screen));
        self.ui.tick(dt);
        for (e, twn) in self.ui.take_events() {
            match e.as_str() {
                "theme189_done" => if let Some(a) = self.ui.obj(twn).map(|o| o.parent) { self.ui.destroy(a); },
                "theme189_bling" => {
                    self.running.retain(|&i| self.bling[i].1 != twn);
                    self.bling_start();
                }
                _ => {}
            }
        }
    }

    /// The menu's pictures; with `rows` also its rows. Returns their screen rects.
    pub(crate) fn draw(&mut self, rows: Option<(Vec<String>, usize)>, out: &mut Vec<UiQuad>, w: f32, h: f32) -> Vec<[f32; 4]> {
        let n = rows.as_ref().map_or(0, |r| r.0.len());
        if let Some((labels, cursor)) = rows {
            // THEME changes its own label: same rows, other text
            if labels != self.labels { self.build(labels, cursor); } else if cursor != self.cursor && cursor < self.items.len() { self.go(cursor); }
        }
        let (s, ox, oy) = frame(w, h);
        // a window that is not 16:9: the borders go on to its edges, the ornaments stay in its corners
        let m = ox / s;
        let b = self.ui.find("borders", 0, self.doc);
        self.ui.set_prop(b, "anchor", PV::V2([-m, 0.0]));
        self.ui.set_prop(b, "scale", PV::V2([1.0 + m / 640.0, 1.0]));
        for (h, a) in self.corners.clone() { self.ui.set_prop(h, "anchor", PV::V2([if a[0] < 640.0 { a[0] - m } else { a[0] + m }, a[1]])); }
        let black = |r: [f32; 4]| UiQuad::solid(r[0], r[1], r[2], r[3], [0.0, 0.0, 0.0, 1.0]);
        if oy > 0.5 { out.extend([black([0.0, 0.0, w, oy]), black([0.0, h - oy, w, oy])]); }
        self.ui.render(out, w, h);
        let step = pitch(n);
        (0..n).map(|i| [ox + 440.0 * s, oy + (375.0 + step * (i as f32 - 0.5)) * s, 400.0 * s, step * s]).collect()
    }

    pub(crate) fn upload(&mut self, renderer: &mut sr_render::Renderer) { self.ui.upload(renderer); }

    /// The menu font for this engine's own screens: atlas, top and height of its capitals.
    pub(crate) fn font(&mut self) -> Option<(FontAtlas, f32, f32)> {
        let f = self.ui.font("header_n")?;
        let (mut font, tex, size) = (f.font.clone(), f.tex.clone(), f.size);
        let (mut top, mut cap) = (font.height() as f32 * 0.2, font.height() as f32 * 0.7);
        if let Some(t) = self.ui.tex.get(tex.trim_start_matches(crate::sr2_vint::TEX_PREFIX)) {
            let lit = |y: i32| [b'E', b'H'].iter().filter_map(|&c| font.glyph(u32::from(c))).any(|g| (0..g.width).any(|x| t.rgba.get((((g.v + y) as usize * t.w as usize) + (g.u + x) as usize) * 4 + 3).is_some_and(|a| *a > 128)));
            let rows: Vec<i32> = (0..font.height() as i32).filter(|&y| lit(y)).collect();
            if let (Some(a), Some(b)) = (rows.first(), rows.last()) { (top, cap) = (*a as f32, (b - a + 1) as f32); }
        }
        font.small_as_capitals(); // it has no small letters
        let mut atlas = FontAtlas::new(font, size[0] as u32, size[1] as u32);
        atlas.texture = tex;
        Some((atlas, top, cap))
    }

    /// Overlay texture and uv of a menu picture.
    pub(crate) fn picture(&mut self, name: &str) -> Option<(String, [f32; 4])> {
        let i = self.ui.image(name)?;
        let size = self.ui.ensure_tex(i.tex.trim_start_matches(crate::sr2_vint::TEX_PREFIX))?;
        let r = i.rect;
        Some((i.tex.clone(), [(r[0] + 1.0) / size[0], (r[1] + 1.0) / size[1], (r[0] + r[2] - 1.0) / size[0], (r[1] + r[3] - 1.0) / size[1]])) // 1 px in: no neighbours at the seams
    }
}

/// The 1280x720 frame in the window: scale, left, top (as sr2_vint draws it).
fn frame(w: f32, h: f32) -> (f32, f32, f32) {
    let s = (w / 1280.0).min(h / 720.0);
    (s, (w - 1280.0 * s) * 0.5, (h - 720.0 * s) * 0.5)
}

fn now_seed() -> u32 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() | 1) }

// ---------------------------------------------------------------- the backdrop

/// The retail menu movies, starting with a random one.
pub(crate) fn movies() -> Vec<PathBuf> {
    let Some(dir) = crate::saves::sr2_install() else { return Vec::new() };
    let mut v: Vec<PathBuf> = (1..=5).map(|i| dir.join("videos").join(format!("vista_final_{i}.bik"))).filter(|p| p.is_file()).collect();
    if !v.is_empty() { let n = now_seed() as usize / 7 % v.len(); v.rotate_left(n); }
    v
}

// ---------------------------------------------------------------- the songs

type Decoded = (usize, Result<SoundClip, String>);

/// SYS_FE_MUSIC of Saints Row 2, decoded one at a time in the background.
pub(crate) struct Songs { names: Vec<String>, ask: Sender<usize>, got: Receiver<Decoded>, waiting: Option<usize>, last: Option<usize>, bad: usize, pub(crate) volume: f32 }

/// (bank, song files, volume) of SYS_FE_MUSIC.
fn playlist(music: &str) -> Option<(String, Vec<String>, f32)> {
    use crate::sr2_audio180::{tag, unxml};
    let a = music.find("<Name>SYS_FE_MUSIC</Name>")?;
    let s = &music[a + 6..];
    let s = &s[..s.find("<Name>").unwrap_or(s.len())];
    let files: Vec<String> = s.split("<Filename>").skip(1).filter_map(|f| f.split("</Filename>").next()).map(unxml).filter(|f| !f.is_empty()).collect();
    (!files.is_empty()).then_some((unxml(tag(s, "AudioBanks")?), files, tag(s, "Volume").and_then(|v| v.trim().parse().ok()).unwrap_or(1.0)))
}

impl Songs {
    pub(crate) fn open() -> Option<Self> {
        let d = Sr2Install::find_default()?.read("music.xtbl")?;
        let (bank, names, volume) = playlist(&d.iter().map(|&b| b as char).collect::<String>())?;
        log::info!("theme189: SR2 menu music: {} songs in {bank}, volume {volume}", names.len());
        let ((ask, jobs), (tx, got)) = (channel::<usize>(), channel::<Decoded>());
        let files = names.clone();
        std::thread::Builder::new().name("menu-songs189".into()).spawn(move || {
            let mut store = None;
            while let Ok(mut n) = jobs.recv() {
                while let Ok(m) = jobs.try_recv() { n = m; }
                let r = (|| {
                    if store.is_none() { store = Some(crate::sr2_audio::Sr2Voice::open()?); }
                    let (st, f) = (store.as_mut().ok_or("no banks")?, files.get(n).ok_or("no song")?);
                    let w = st.song181(&bank, f).ok_or_else(|| format!("{bank}/{f}: not in the banks"))?;
                    st.decode_index(&bank, w)
                })();
                if tx.send((n, r)).is_err() { return; }
            }
        }).ok()?;
        Some(Self { names, ask, got, waiting: None, last: None, bad: 0, volume })
    }

    /// Nothing is playing: the next song (random, never the same twice in a row) once it is decoded.
    pub(crate) fn next(&mut self, random: u64) -> Option<(String, SoundClip)> {
        while let Ok((n, r)) = self.got.try_recv() {
            if self.waiting != Some(n) { continue; }
            self.waiting = None;
            self.last = Some(n);
            match r {
                Ok(c) => { self.bad = 0; return Some((self.names[n].clone(), c)); }
                Err(e) => { self.bad += 1; log::warn!("theme189: {e}"); }
            }
        }
        if self.waiting.is_none() && self.bad < self.names.len() {
            let n = pick(self.names.len(), self.last, random);
            if self.ask.send(n).is_ok() { self.waiting = Some(n); } else { self.bad = self.names.len(); }
        }
        None
    }
    /// No song can be played.
    pub(crate) fn broken(&self) -> bool { self.bad >= self.names.len() }
}

fn pick(n: usize, last: Option<usize>, random: u64) -> usize {
    match last { Some(l) if n > 1 => (l + 1 + (random % (n as u64 - 1)) as usize) % n, _ => (random % n.max(1) as u64) as usize }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_reads_only_its_own_block() {
        let x = "<Music><Name>A</Name><Filename>no.wav</Filename></Music><Music><Name>SYS_FE_MUSIC</Name><AudioBanks>MUS X</AudioBanks><Tracks><Filename>a.wav</Filename><Filename>b &amp; c.wav</Filename></Tracks><Volume>0.25</Volume></Music><Music><Name>B</Name><Filename>no2.wav</Filename></Music>";
        assert_eq!(playlist(x), Some(("MUS X".into(), vec!["a.wav".into(), "b & c.wav".into()], 0.25)));
        assert_eq!(playlist("<Name>A</Name>"), None);
    }

    #[test]
    fn a_song_never_repeats() {
        for l in 0..6 { for r in 0..50 { let n = pick(6, Some(l), r); assert!(n < 6 && n != l); } }
        assert_eq!(pick(1, Some(0), 7), 0);
    }

    #[test]
    fn rows_end_above_the_lower_border() {
        for n in 1..14 { assert!(375.0 + pitch(n) * (n as f32 - 1.0) <= 591.1, "{n} rows"); }
        assert_eq!(pitch(8), 30.0);
    }

    /// Needs the player's Saints Row 2.
    #[test]
    #[ignore = "needs Saints Row 2"]
    fn retail_files() {
        let mut s = Songs::open().expect("playlist");
        assert_eq!(s.names.len(), 6);
        let t = std::time::Instant::now();
        let (n, c) = loop { if let Some(x) = s.next(3) { break x; } assert!(!s.broken() && t.elapsed().as_secs() < 30); std::thread::sleep(std::time::Duration::from_millis(10)); };
        let rms = (c.pcm.iter().map(|&v| (f64::from(v) / 32768.0).powi(2)).sum::<f64>() / c.pcm.len() as f64).sqrt();
        println!("{n}: {:.0} s, rms {rms:.3}, {:?}", c.pcm.len() as f32 / 2.0 / c.sample_rate as f32, t.elapsed());
        assert_eq!(movies().len(), 5);
        for m in movies() {
            let mut v = stilwater_audio::bink_ff::BinkVideo::open(&m).expect("movie");
            let (mut yuv, t) = (Vec::new(), std::time::Instant::now());
            for _ in 0..60 { assert!(v.next_frame(&mut yuv).expect("frame")); assert_eq!(yuv.len(), 1280 * 720 * 3 / 2); }
            println!("{}: {:.1} ms per frame", m.display(), t.elapsed().as_secs_f32() * 1000.0 / 60.0);
        }
        let mut m = Menu::open().expect("menu");
        assert!(m.font().is_some() && m.picture(GLOW_MID).is_some() && m.picture(GLOW_SIDE).is_some());
        let rows: Vec<String> = ["NEW GAME", "LOAD GAME", ROW_SR2].map(String::from).to_vec();
        for c in [0, 1, 2, 0] { for _ in 0..60 { m.tick(1.0 / 30.0, false); m.draw(Some((rows.clone(), c)), &mut Vec::new(), 1920.0, 1080.0); } }
        assert_eq!(m.cursor, 0);
        assert!(m.ui.objs.iter().filter(|o| o.alive && o.name == "text_item_deselect").count() == 1, "finished animations stay");
    }
}
