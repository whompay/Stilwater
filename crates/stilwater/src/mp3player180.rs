// SPDX-License-Identifier: Apache-2.0
//! play180: the SR1 pause-menu audio player - playlists, shuffle, repeat, play state (no drawing, no audio device).
//! Drawing + input: mp3menu180.rs; voices: sfx_mp3_180.rs.
//!
//! VERIFIED (retail SR1 exe, player object 0x827e69b8 + menus 27 / 28): states stopped / playing / paused / editor preview;
//! next / previous do nothing when stopped and stay paused when paused; the list always loops (a shuffled list is redrawn when
//! it wraps); repeat = repeat the current track, only for the automatic advance; shuffle on = new order with the current track
//! first, off = go on from the track's real place; another playlist while playing starts it, while paused stops; at most
//! 32 lists of 64 tracks, names of 15 characters; "My Playlist" (MP3_PLAYLIST_TITLE) exists from the start; cutscenes and the
//! car radio raise a pause counter of the player.
//! GUESSED: a bought song goes to the end of the first list (string MP3_SONG_ADDED), saves of older builds start with all
//! owned songs on the first list, a track that is removed while it plays is followed by the start of the list.
//! STILWATER_MP3180=0 = old ("No Options Available").

use std::sync::Mutex;

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::music150::on() && std::env::var("STILWATER_MP3180").map_or(true, |v| v.trim() != "0"))
}

pub const MAX_LISTS: usize = 32;
pub const MAX_TRACKS: usize = 64;
pub const MAX_NAME: usize = 15;
pub(crate) const PREFIX: &str = "mp3_180:";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum St { Stopped, Playing, Paused }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct List { pub name: String, pub tracks: Vec<String> }

#[derive(Debug)]
pub struct Player {
    pub lists: Vec<List>,
    pub list: usize,
    /// Play order (indices into the list) and the place in it.
    order: Vec<usize>,
    pos: usize,
    pub shuffle: bool,
    pub repeat: bool,
    pub st: St,
    /// Goes up whenever a track has to start from its beginning.
    pub serial: u32,
    /// Editor: the highlighted track (played instead of the current one).
    pub preview: Option<String>,
    /// Tracks that failed in a row (missing cue): a whole list of them stops the player.
    fails: usize,
    rng: u64,
}

/// MP3_PLAYLIST_TITLE, set from the game's strings.
static DEFAULT_NAME: Mutex<String> = Mutex::new(String::new());
pub fn default_name() -> String { let n = DEFAULT_NAME.lock().unwrap_or_else(|e| e.into_inner()).clone(); if n.is_empty() { "Playlist".into() } else { n } }
pub fn set_default_name(n: &str) {
    *DEFAULT_NAME.lock().unwrap_or_else(|e| e.into_inner()) = n.to_owned();
    with(|p| for l in &mut p.lists { if l.name.is_empty() { l.name = n.to_owned(); } });
}

static PLAYER: Mutex<Option<Player>> = Mutex::new(None);
pub fn with<R>(f: impl FnOnce(&mut Player) -> R) -> R { f(PLAYER.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Player::new)) }

impl Player {
    pub fn new() -> Self {
        Self { lists: vec![List::default()], list: 0, order: Vec::new(), pos: 0, shuffle: false, repeat: false, st: St::Stopped, serial: 0, preview: None, fails: 0, rng: 0x9E37_79B9_7F4A_7C15 ^ std::process::id() as u64 }
    }
    fn rand(&mut self, n: usize) -> usize { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; (self.rng % n.max(1) as u64) as usize }
    pub fn cur_list(&self) -> &List { &self.lists[self.list] }
    fn len(&self) -> usize { self.lists[self.list].tracks.len() }
    fn at(&self) -> usize { self.order.get(self.pos).copied().unwrap_or(0) }
    /// The current track's cue (None = empty list).
    pub fn track(&self) -> Option<&str> { self.lists[self.list].tracks.get(self.at()).map(String::as_str) }
    /// The track the automatic advance would start, when it is already known (prefetch).
    pub fn upcoming(&self) -> Option<&str> {
        if self.repeat || self.len() < 2 { return None; }
        let p = if self.pos + 1 < self.order.len() { self.pos + 1 } else if self.shuffle { return None } else { 0 };
        self.order.get(p).and_then(|i| self.lists[self.list].tracks.get(*i)).map(String::as_str)
    }
    /// New play order; `keep` = this track (list index) is the current one.
    fn reorder(&mut self, keep: Option<usize>) {
        let n = self.len();
        self.order = (0..n).collect();
        if self.shuffle {
            for i in 0..n { let j = self.rand(n); self.order.swap(i, j); }
            if let Some(k) = keep && let Some(i) = self.order.iter().position(|x| *x == k) { self.order.swap(0, i); }
            self.pos = 0;
        } else { self.pos = keep.filter(|k| *k < n).unwrap_or(0); }
    }
    fn start(&mut self) {
        self.serial = self.serial.wrapping_add(1);
        log::info!("play180: {:?} {:?} ({}/{} of '{}')", self.st, self.track(), self.at() + 1, self.len(), self.cur_list().name);
    }
    pub fn play_pause(&mut self) {
        match self.st {
            St::Playing => { self.st = St::Paused; log::info!("play180: paused"); }
            St::Paused => { self.st = St::Playing; log::info!("play180: resumed"); }
            St::Stopped if self.len() > 0 => {
                if self.order.len() != self.len() { self.reorder(None); }
                self.fails = 0;
                self.st = St::Playing;
                self.start();
            }
            St::Stopped => {}
        }
    }
    pub fn stop(&mut self) { if self.st != St::Stopped { self.st = St::Stopped; log::info!("play180: stopped"); } }
    pub fn next(&mut self, auto: bool) {
        if self.st == St::Stopped { return; }
        if self.len() == 0 { return self.stop(); }
        if !(auto && self.repeat) {
            self.pos += 1;
            if self.pos >= self.order.len() { self.reorder(None); self.pos = 0; }
        }
        self.start();
    }
    pub fn prev(&mut self) {
        if self.st == St::Stopped { return; }
        if self.len() == 0 { return self.stop(); }
        self.pos = if self.pos == 0 { self.order.len().max(1) - 1 } else { self.pos - 1 };
        self.start();
    }
    /// The device could not play the current track.
    pub fn failed(&mut self) {
        self.fails += 1;
        if self.fails >= self.len() || self.repeat { self.fails = 0; self.stop(); } else { self.next(true); }
    }
    pub fn started(&mut self) { self.fails = 0; }
    pub fn toggle_shuffle(&mut self) { let k = self.at(); self.shuffle = !self.shuffle; self.reorder(Some(k)); }
    pub fn toggle_repeat(&mut self) { self.repeat = !self.repeat; }
    pub fn select_list(&mut self, i: usize) {
        if i >= self.lists.len() || i == self.list { return; }
        self.list = i;
        self.reorder(None);
        match self.st {
            St::Playing if self.len() > 0 => self.start(),
            St::Stopped => {}
            _ => self.stop(),
        }
    }
    pub fn step_list(&mut self, d: i32) { let n = self.lists.len() as i32; self.select_list((self.list as i32 + d).rem_euclid(n) as usize); }
    /// A new empty list, selected. False = 32 lists already.
    pub fn new_list(&mut self, name: &str) -> bool {
        if self.lists.len() >= MAX_LISTS { return false; }
        self.lists.push(List { name: clean(name), tracks: Vec::new() });
        self.select_list(self.lists.len() - 1);
        true
    }
    pub fn rename(&mut self, name: &str) { let n = clean(name); if !n.is_empty() { let i = self.list; self.lists[i].name = n; } }
    /// False = the last list stays.
    pub fn delete_list(&mut self) -> bool {
        if self.lists.len() < 2 { return false; }
        self.stop();
        self.lists.remove(self.list);
        self.list = self.list.min(self.lists.len() - 1);
        self.reorder(None);
        true
    }
    /// The editor's result for the current list; the current track goes on if it is still there.
    pub fn set_tracks(&mut self, tracks: Vec<String>) {
        if tracks == self.cur_list().tracks { return; }
        let cur = self.track().map(str::to_owned);
        let i = self.list;
        self.lists[i].tracks = tracks;
        self.lists[i].tracks.truncate(MAX_TRACKS);
        let keep = cur.and_then(|c| self.lists[i].tracks.iter().position(|t| *t == c));
        self.reorder(keep);
        if keep.is_none() && self.st != St::Stopped { if self.len() > 0 && self.st == St::Playing { self.start(); } else { self.stop(); } }
    }
}

fn clean(n: &str) -> String { n.trim().chars().filter(|c| !c.is_control() && *c != '|').take(MAX_NAME).collect() }

/// A song was bought / unlocked.
pub fn song_added(cue: &str) {
    if !on() { return; }
    with(|p| {
        if p.lists.iter().any(|l| l.tracks.iter().any(|t| t == cue)) || p.lists[0].tracks.len() >= MAX_TRACKS { return; }
        p.lists[0].tracks.push(cue.to_owned());
        if p.list == 0 { let n = p.len() - 1; if p.order.len() == n { p.order.push(n); } }
    });
}

/// The songs of the CUSTOM car radio station: the selected playlist, all owned songs while it is empty.
pub fn custom_list() -> Vec<String> {
    let l = if on() { with(|p| p.cur_list().tracks.clone()) } else { Vec::new() };
    if l.is_empty() { crate::music150::owned() } else { l }
}

pub fn to_save(items: &mut Vec<String>) {
    items.retain(|s| !s.starts_with(PREFIX));
    if !on() { return; }
    with(|p| {
        items.push(format!("{PREFIX}set|{}|{}|{}", p.list, p.shuffle as u8, p.repeat as u8));
        items.extend(p.lists.iter().map(|l| std::iter::once(format!("{PREFIX}list|{}", l.name)).chain(l.tracks.iter().cloned()).collect::<Vec<_>>().join("|")));
    });
}

pub fn from_save(items: &[String], owned: &[String]) {
    if !on() { return; }
    let (mut lists, mut set) = (Vec::new(), None);
    for s in items.iter().filter_map(|s| s.strip_prefix(PREFIX)) {
        let f: Vec<&str> = s.split('|').collect();
        match f[0] {
            "set" => set = Some((f.get(1).and_then(|x| x.parse().ok()).unwrap_or(0usize), f.get(2) == Some(&"1"), f.get(3) == Some(&"1"))),
            "list" if lists.len() < MAX_LISTS => lists.push(List { name: f.get(1).unwrap_or(&"").to_string(), tracks: f.iter().skip(2).filter(|t| owned.iter().any(|o| o == *t)).take(MAX_TRACKS).map(|t| t.to_string()).collect() }),
            _ => {}
        }
    }
    if lists.is_empty() { lists.push(List { name: default_name(), tracks: owned.iter().take(MAX_TRACKS).cloned().collect() }); }
    let (list, shuffle, repeat) = set.unwrap_or_default();
    with(|p| {
        let serial = p.serial.wrapping_add(1);
        *p = Player { list: list.min(lists.len() - 1), lists, shuffle, repeat, serial, ..Player::new() };
        p.reorder(None);
        log::info!("play180: {} playlist(s), '{}' selected with {} track(s), shuffle {shuffle} repeat {repeat}", p.lists.len(), p.cur_list().name, p.len());
    });
}

/// Tests that use the one global player take this in turn.
#[cfg(test)]
pub(crate) static TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;
    fn pl(n: usize) -> Player { let mut p = Player::new(); p.lists[0].tracks = (0..n).map(|i| format!("T{i}")).collect(); p }

    #[test]
    fn mp3_180_retail_player_rules() {
        let mut p = pl(4);
        p.next(false);
        assert_eq!((p.st, p.track()), (St::Stopped, Some("T0")), "next does nothing when stopped");
        p.play_pause();
        assert_eq!((p.st, p.track()), (St::Playing, Some("T0")));
        p.prev();
        assert_eq!(p.track(), Some("T3"), "previous wraps");
        p.next(true);
        assert_eq!(p.track(), Some("T0"), "the list loops");
        p.play_pause();
        p.next(false);
        assert_eq!((p.st, p.track()), (St::Paused, Some("T1")), "stays paused");
        p.play_pause();
        p.toggle_repeat();
        let s = p.serial;
        p.next(true);
        assert!(p.track() == Some("T1") && p.serial != s, "repeat: the same track again");
        p.next(false);
        assert_eq!(p.track(), Some("T2"), "manual next still moves");
        p.toggle_repeat();
        let s = p.serial;
        p.toggle_shuffle();
        assert!(p.track() == Some("T2") && p.serial == s, "shuffle keeps the track");
        let mut seen: Vec<String> = (0..4).map(|_| { let t = p.track().unwrap().to_owned(); p.next(true); t }).collect();
        seen.sort();
        assert_eq!(seen, ["T0", "T1", "T2", "T3"], "every track once");
        let t = p.track().unwrap().to_owned();
        p.toggle_shuffle();
        assert_eq!(p.track(), Some(t.as_str()));
        assert_eq!(format!("T{}", p.pos), t, "real place after shuffle off");
    }

    #[test]
    fn mp3_180_lists_and_edits() {
        let mut p = pl(3);
        assert!(!p.delete_list(), "last list stays");
        assert!(p.new_list("A very long playlist name"));
        assert_eq!((p.list, p.cur_list().name.as_str()), (1, "A very long pla"));
        p.play_pause();
        assert_eq!(p.st, St::Stopped, "empty list");
        p.set_tracks(vec!["T1".into(), "T2".into()]);
        p.play_pause();
        p.next(false);
        let s = p.serial;
        p.set_tracks(vec!["T2".into(), "T0".into(), "T1".into()]);
        assert!(p.track() == Some("T2") && p.serial == s && p.st == St::Playing, "goes on");
        p.set_tracks(vec!["T0".into()]);
        assert!(p.track() == Some("T0") && p.serial != s);
        p.step_list(1);
        assert_eq!((p.list, p.st, p.track()), (0, St::Playing, Some("T0")));
        p.play_pause();
        p.step_list(-1);
        assert_eq!((p.list, p.st), (1, St::Stopped));
        p.step_list(1);
        p.play_pause();
        for _ in 0..3 { p.failed(); }
        assert_eq!(p.st, St::Stopped, "a list of missing cues stops");
        while p.new_list("x") {}
        assert_eq!(p.lists.len(), MAX_LISTS);
    }
}
