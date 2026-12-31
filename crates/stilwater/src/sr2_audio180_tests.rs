// SPDX-License-Identifier: Apache-2.0
//! play180: the SR2 AUDIO tab run headless on the user's SR2 files (skipped without them).
use super::*;

static ONE: Mutex<()> = Mutex::new(());
fn tabs() -> Vec<(String, bool)> { [("MAP", false), ("PAUSEMENU_CAT_SAVELOAD", false), ("PAUSEMENU_CAT_OPTIONS", false), ("PAUSEMENU_CAT_AUDIO", true)].iter().map(|(n, a)| (n.to_string(), *a)).collect() }
fn have() -> bool { let ok = crate::saves::sr2_install().is_some(); if !ok { eprintln!("play180: no SR2 install - SKIPPED"); } ok }

struct Run { a: Audio180, last: Out, bg: Vec<u8> }
impl Run {
    fn new() -> Self {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let (w, h) = (1280, 720);
        let mut bg = vec![0u8; w * h * 4];
        for (i, p) in bg.chunks_exact_mut(4).enumerate() { let v = 40 + ((i % w / 40 + i / w / 40) % 2) as u8 * 20; p.copy_from_slice(&[v, v + 10, v, 255]); }
        let mut a = Audio180::open(&tabs()).unwrap();
        a.gain = 0.01; // tests are nearly silent
        let mut r = Run { a, last: Out::Stay, bg };
        r.step(90);
        r
    }
    fn step(&mut self, n: usize) { for _ in 0..n { if self.last == Out::Stay { self.last = self.a.frame(1.0 / 60.0); } } }
    fn ev(&mut self, e: &str) { self.a.input(e); self.step(45); }
    fn lua(&self, x: &str) -> String { self.a.vint.host.lua().load(format!("return tostring({x})")).eval::<String>().unwrap_or_else(|e| format!("ERR {e}")) }
    fn errors(&self) { let e = self.a.vint.host.errors(); assert!(e.is_empty(), "{e:?}"); }
    fn shot(&mut self, name: &str) {
        let mut q = Vec::new();
        self.a.draw(&mut q, 1280.0, 720.0);
        let Ok(dir) = std::env::var("PLAY180_SHOTS") else { return };
        let img = crate::sr2_pcr59::raster(&self.a.vint.ui.borrow(), &q, 1280, 720, &self.bg);
        sr_render::save_png(&std::path::Path::new(&dir).join(format!("{name}.png")), 1280, 720, &img).unwrap();
    }
    /// Waits (real time) until `f`.
    fn wait(&mut self, secs: f32, f: impl Fn(&Song) -> bool) -> bool {
        let t = std::time::Instant::now();
        while t.elapsed().as_secs_f32() < secs { self.last = self.a.frame(0.02); if f(&self.a.song.borrow()) { return true; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        false
    }
}

#[test]
fn play180_sr2_tables() {
    if !have() { return; }
    let d = data().unwrap();
    let all: Vec<&Track> = d.genres.iter().flat_map(|g| &g.tracks).collect();
    let owned = all.iter().filter(|t| t.owned).count();
    let bad: Vec<_> = all.iter().filter(|t| d.wave(&t.group).is_none()).map(|t| &t.group).collect();
    let shown: Vec<_> = d.stations.iter().filter(|s| s.open()).map(|s| s.name.as_str()).collect();
    println!("genres {:?}\n{} tracks, {owned} owned, no wave {bad:?}\nstations {shown:?}", d.genres.iter().map(|g| (&g.name, g.tracks.len(), g.tracks.iter().filter(|t| t.owned).count())).collect::<Vec<_>>(), all.len());
    assert_eq!(all.len(), 172);
    assert!(bad.is_empty() && owned > 0 && shown.len() == 10);
    let mut v = crate::sr2_audio::Sr2Voice::open().unwrap();
    let lost: Vec<_> = all.iter().filter_map(|t| { let (b, w, _) = d.wave(&t.group)?; v.wave_index180(&b, &w).is_none().then_some((b, w)) }).collect();
    println!("not in the banks: {lost:?}");
    assert!(lost.is_empty());
}

#[test]
fn play180_sr2_screens() {
    if !have() { return; }
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    load_text("");
    let mut r = Run::new();
    r.shot("00_audio_menu");
    assert_eq!(r.lua("Menu_active == Pause_menu_radio"), "true");
    // station selection
    r.ev("select");
    r.shot("01_stations");
    assert_eq!(r.lua("Pause_menu_station_selection[0].swatches.num_swatches"), "10");
    r.ev("nav_right"); r.ev("nav_down"); r.ev("select");
    r.shot("02_station_off");
    let off = picks(|p| p.off.clone());
    assert_eq!(off.len(), 1, "{off:?}");
    assert!(r.a.song.borrow().playing(), "station preview");
    r.ev("back");
    assert!(!r.a.song.borrow().playing(), "preview stops with the screen");
    // playlist editor: first genre that has owned tracks
    r.ev("nav_down"); r.ev("select");
    r.shot("03_genres");
    assert_eq!(r.lua("Menu_active == Pause_menu_playlist_editor"), "true");
    let g = data().unwrap().genres.iter().position(|g| g.tracks.iter().filter(|t| t.owned).count() >= 2).unwrap();
    for _ in 0..g { r.ev("nav_down"); }
    r.ev("select");
    r.shot("04_tracks");
    r.ev("playlist_up"); // sort by artist
    r.shot("05_sorted");
    r.ev("select"); r.ev("select");
    assert_eq!(r.lua("Pause_menu_playlist_editor[0].playlist.num_items"), "2");
    r.ev("nav_right");
    r.shot("06_playlist_pane");
    let first = r.lua("Pause_menu_playlist_editor[0].playlist[0].label");
    r.ev("playlist_down");
    assert_eq!(r.lua("Pause_menu_playlist_editor[0].playlist[1].label"), first, "track moved down");
    r.ev("alt_select");
    assert!(r.a.song.borrow().playing());
    r.shot("07_playing");
    r.ev("alt_select");
    assert!(!r.a.song.borrow().playing());
    // back: genre list, then the save question
    r.ev("back"); r.ev("back");
    r.shot("08_save_question");
    assert_eq!(r.a.vint.ui.borrow().dialogs.len(), 1);
    r.ev("select"); r.step(60);
    let list = picks(|p| p.list.clone());
    println!("saved {list:?} off {off:?}\n{}", save_text());
    assert_eq!(list.len(), 2);
    assert_eq!(r.lua("Menu_active == Pause_menu_radio"), "true");
    // the save keeps both
    let (t, was) = (save_text(), picks(|p| p.clone()));
    load_text("cash89=5\n");
    assert_eq!(picks(|p| p.clone()), Picks::default());
    load_text(&t);
    assert_eq!(picks(|p| p.clone()), was);
    // the saved list is back in the editor; unchanged = no question
    r.ev("select"); r.shot("09_reopened");
    assert_eq!(r.lua("Pause_menu_playlist_editor[0].playlist.num_items"), "2");
    r.ev("back"); r.step(60);
    assert_eq!(r.lua("Menu_active == Pause_menu_radio"), "true");
    r.errors();
    println!("stubs {:?}", r.a.vint.host.stubbed());
    r.ev("back"); r.step(120);
    assert_eq!(r.last, Out::Closed);
    // tabs: right = wraps to the first engine tab, left = the one before
    for (e, t) in [("scroll_right", 0), ("scroll_left", 2)] { let mut r = Run::new(); r.ev(e); r.step(60); assert_eq!(r.last, Out::Tab(t)); }
    load_text("");
}

#[test]
fn play180_sr2_mouse() {
    if !have() { return; }
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    load_text("");
    let mut r = Run::new();
    let mid = |r: &mut Run, k: &str, i: i64| { let mut q = Vec::new(); r.a.draw(&mut q, 1280.0, 720.0); let t = r.a.hits.iter().find(|t| t.kind == k && t.i == i).unwrap_or_else(|| panic!("{k} {i} not drawn: {:?}", r.a.hits.iter().map(|t| (&t.kind, t.i, t.r)).collect::<Vec<_>>())); [(t.r[0] + t.r[2]) * 0.5, (t.r[1] + t.r[3]) * 0.5] };
    let [x, y] = mid(&mut r, "row", 0);
    r.a.click(x, y); r.step(60);
    assert_eq!(r.lua("Menu_active == Pause_menu_station_selection"), "true");
    let [x, y] = mid(&mut r, "sw", 7);
    r.a.mouse_move(x, y); r.step(20);
    assert_eq!(r.lua("Pause_menu_station_selection[0].cur_row * 5 + Pause_menu_station_selection[0].cur_col"), "7");
    r.a.click(x, y); r.step(20);
    assert_eq!(picks(|p| p.off.len()), 1);
    r.ev("back");
    let [x, y] = mid(&mut r, "row", 1);
    r.a.click(x, y); r.step(60);
    let g = data().unwrap().genres.iter().position(|g| g.tracks.iter().any(|t| t.owned)).unwrap() as i64;
    let [x, y] = mid(&mut r, "edit", g);
    if g != 0 { r.a.click(x, y); r.step(10); }
    r.a.click(x, y); r.step(20);
    let [x, y] = mid(&mut r, "edit", 0);
    r.a.click(x, y); r.step(20); // the first row is highlighted already: adds it
    assert_eq!(r.lua("Pause_menu_playlist_editor[0].playlist.num_items"), "1");
    // leaving through a tab asks to save; answer no with the mouse
    let [x, y] = mid(&mut r, "tab", 1);
    r.a.click(x, y); r.step(60);
    let [x, y] = mid(&mut r, "dlg", 1);
    r.a.mouse_move(x, y); r.step(10); r.shot("10_dialog_mouse");
    r.a.click(x, y); r.step(120);
    assert_eq!(r.last, Out::Tab(1));
    assert!(picks(|p| p.list.is_empty()));
    r.errors();
    load_text("");
}

/// Real song decode + mixer voice (1 % volume): plays, stops, ends by itself.
#[test]
fn play180_sr2_plays_songs() {
    if !have() { return; }
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = Run::new();
    let d = data().unwrap();
    let t = d.genres.iter().flat_map(|g| &g.tracks).find(|t| t.owned).unwrap();
    r.a.song.borrow_mut().play(&t.group, 0.0);
    assert!(r.wait(60.0, |s| s.voice.is_some()), "{} has no voice", t.group);
    let v = r.a.song.borrow().voice.unwrap();
    assert!(r.wait(3.0, |_| crate::sr2_sfx61::out180(|o| o.is_active(v)).unwrap_or(false)), "voice is mixed");
    crate::sr2_sfx61::out180(|o| o.seek(v, usize::MAX));
    assert!(r.wait(5.0, |s| !s.playing()), "song end is noticed");
    r.a.song.borrow_mut().play("Bogus_group", 0.0);
    assert!(r.wait(5.0, |s| !s.playing()), "a missing song does not hang");
    r.errors();
}
