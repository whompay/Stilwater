// SPDX-License-Identifier: Apache-2.0
//! radio181: Saints Row 2's vehicle radio, run from the user's own files (radio / radio_groups / music / radio_events /
//! audio_constants .xtbl, sr2_city.cts, <vehicle>_veh.xtbl, MUS *.xwb). STILWATER_SR2RADIO181=0 = old (no radio in SR2).
//!
//! VERIFIED (retail tables, HUD / mission Lua, strings in SR2_pc.exe):
//! - stations, their playlists, `Slot` = dial order ("Where in the radio station list does this radio station appear") and =
//!   the number the mission natives use (bh06.lua: 7 = Klassic, 10 = The World; rn05.lua: 3 = KRhyme; ss07.lua: 44);
//! - mission / percent locks, the 'BH06 Completion' playlist swaps, the Is Police / Is FBI / Is Pirate / Is Customizable flags;
//! - a playlist entry = one group: a single, a DJ intro over a song (Song Offset -1 = both start together, else seconds before
//!   the intro's end), a song with a DJ outro (seconds before its end), a commercial / news slot;
//! - music sets: wave variations, In Order / Random, volume; 2D radio volume 0.35 -> 0.475 (audio_constants);
//! - pirate radio: transmitter navpoint, interference from 1200 m, at 2000 m "the station can no longer be tuned to";
//! - which vehicles have a radio (RadioTuner) and their dial / on-off sounds; d-pad left / right = previous / next station;
//! - HUD: `radio_station` element of sr2_local_player_status_infrequent; hud.lua shows it when it changes;
//! - scripts: radio_post_event with the events' MaxTimesPlayed and Post_Time, radio_set / get / reset_station, radio_on / off,
//!   radio_block, vehicle_set_radio_controls_locked.
//! GUESSED (the exe's code is encrypted): stations keep running while nobody listens (the exe has a RadioTrackErrorAllowed of
//! 2 s) and start at a random place; Ducking = the song's level under the DJ (its description says "Volume Level"); MY RADIO is
//! on the dial while the saved playlist is not empty, plays it in order and starts with its first song; police / FBI dispatch
//! only in police / FBI vehicles; OFF is one stop on the dial; the last station is kept from car to car, the first is random;
//! "Vehicle Radio On Entry" off = the radio starts switched off; news / commercial slots are skipped while nothing is posted;
//! Post_Time = game hours; the pause menu holds the radio; music level 0.25 (focused_audio ScriptingFocus) under script
//! voice lines; all fade times. Keyboard: `.` / `,` as in this engine's SR1.
//! NOT there: other cars' radios (3D), an Intro Offset into the previous song (5 of 996 groups), sing-along.

use crate::sr2_audio180::{lock, reached, rows, tag, unxml};
use glam::Vec3;
use mlua::{MultiValue, Value};
use sr_formats::sr2_tables::Sr2Install;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use stilwater_audio::{Bus, SoundClip, VoiceId, VoiceOpts, VoiceSpec, VoiceUpdate};

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SR2RADIO181").map_or(true, |v| v.trim() != "0")) && crate::sr2_sfx61::on()
}

// ---------------------------------------------------------------- tables

type Key = (String, String); // bank, wave file name
#[derive(Debug)]
struct Wave { key: Key, secs: f32, vol: f32 }
#[derive(Default)]
struct Set { waves: Vec<Arc<Wave>>, random: bool }
#[derive(Debug)]
enum Group {
    Single(String),
    Intro { intro: String, song: String, offset: f32, level: f32 },
    Outro { song: String, outro: String, offset: f32, level: f32 },
    /// a commercial slot ("Any - Not News")
    Com,
    /// news toss, then a posted news story
    News(String),
    Empty,
}
struct Station {
    name: String,
    /// text tag the HUD shows (display_name; the name itself when there is none)
    shown: String,
    slot: i64,
    /// group, group after 'BH06 Completion'
    list: Vec<(String, Option<String>)>,
    selectable: bool, police: bool, fbi: bool, pirate: bool, custom: bool, hidden: bool,
    before: Option<String>, after: Option<String>,
}
#[derive(Clone)]
struct Event { name: String, news: bool, hours: f32, max: u32 }
struct Tables {
    stations: Vec<Station>,
    groups: HashMap<String, Group>,
    sets: HashMap<String, Set>,
    events: Vec<Event>,
    /// transmitter (game coordinates), interference start / max distance
    pirate: (Option<Vec3>, f32, f32),
    /// RadioInitialVolumeScale, RadioDesiredVolumeScale
    scale: (f32, f32),
}

fn num(s: Option<&str>, d: f32) -> f32 { s.and_then(|v| v.trim().parse().ok()).unwrap_or(d) }
/// XACT sound volume byte -> gain (0xB4 = 0 dB; the formula of sr2_sfx61 xvol70).
fn xact_gain(v: u8) -> f32 { if v == 0 { 0.0 } else { 10f32.powf((3969.0 * (v as f32 / 28240.0).log10() + 8715.0) / 2000.0).clamp(0.0, 2.0) } }
fn text(s: &str, t: &str) -> String { tag(s, t).map(unxml).unwrap_or_default() }

impl Tables {
    /// `secs` = length + XACT volume byte of a wave (None = not in the banks).
    fn load(inst: &Sr2Install, mut secs: impl FnMut(&Key) -> Option<(f32, u8)>) -> Option<Tables> {
        let read = |n: &str| { let d = inst.read(n); if d.is_none() { log::warn!("radio181: {n} missing"); } d.map(|d| d.iter().map(|&b| b as char).collect::<String>()) };
        let (radio, groups, music) = (read("radio.xtbl")?, read("radio_groups.xtbl")?, read("music.xtbl")?);
        let stations: Vec<Station> = rows(&radio, "Station").iter().filter_map(|s| {
            let name = unxml(tag(s, "Name")?);
            let flags = tag(s, "Flags").unwrap_or("");
            let has = |f: &str| flags.contains(f);
            Some(Station {
                shown: match name.as_str() { "OFF" => "RADIO_OFF".into(), _ if has("Is Police") => "RADIO_POLICE".into(), _ if has("Is FBI") => "RADIO_FBI".into(), _ => tag(s, "display_name").map_or_else(|| name.clone(), unxml) },
                slot: num(tag(s, "Slot"), 99.0) as i64,
                list: rows(tag(s, "Playlist").unwrap_or(""), "Entry").iter().map(|e| (text(e, "Group").to_ascii_lowercase(), tag(e, "SwapEvent").filter(|w| text(w, "Event") == "BH06 Completion").map(|w| text(w, "Group").to_ascii_lowercase()))).collect(),
                selectable: !has("Not Selectable"), police: has("Is Police"), fbi: has("Is FBI"), pirate: has("Is Pirate"), custom: has("Is Customizable"), hidden: has("Don't Display Station"),
                before: ["Locked_Before_Mission", "Locked_Before_Percent_Complete"].iter().find_map(|t| tag(s, t)).map(lock), after: ["Locked_After_Mission", "Locked_After_Percent_Complete"].iter().find_map(|t| tag(s, t)).map(lock),
                name,
            })
        }).collect();
        let groups: HashMap<String, Group> = rows(&groups, "RadioGroups").iter().filter_map(|g| {
            let track = |s: &str, t: &str| tag(s, t).map(|x| text(x, "Track").to_ascii_lowercase()).unwrap_or_default();
            let song = |s: &str| { let x = tag(s, "Song").unwrap_or(""); (text(x, "Track").to_ascii_lowercase(), num(tag(x, "Offset"), 10.0), num(tag(x, "Ducking"), 0.25)) };
            let k = if let Some(s) = tag(g, "Single") { Group::Single(text(s, "Track").to_ascii_lowercase()) }
                else if let Some(s) = tag(g, "IntroSong") { let (n, offset, level) = song(s); Group::Intro { intro: track(s, "IntroSet"), song: n, offset, level } }
                else if let Some(s) = tag(g, "SongOutro") { let (n, _, level) = song(s); Group::Outro { song: n, outro: track(s, "Outro"), offset: num(tag(s, "Outro").and_then(|o| tag(o, "Offset")), 10.0), level } }
                else if tag(g, "ComEvent").is_some() { Group::Com }
                else if let Some(s) = tag(g, "NewsEvent") { Group::News(unxml(s).to_ascii_lowercase()) }
                else { Group::Empty };
            Some((unxml(tag(g, "Name")?).to_ascii_lowercase(), k))
        }).collect();
        // Music_Set is nested in itself: one set = its <Name> up to the next one
        let end = music.find("<TableTemplates>").or_else(|| music.find("<TableDescription>")).unwrap_or(music.len());
        let sets = music[..end].split("<Name>").skip(1).filter_map(|b| {
            let name = unxml(&b[..b.find("</Name>")?]).to_ascii_lowercase();
            let (bank, vol) = (text(b, "AudioBanks"), num(tag(b, "Volume"), 0.8));
            let waves = b.split("<Filename>").skip(1).filter_map(|f| { let key = (bank.clone(), unxml(&f[..f.find("</Filename>")?])); let (secs, x) = secs(&key)?; Some(Arc::new(Wave { secs, key, vol: vol * xact_gain(x) })) }).collect();
            Some((name, Set { waves, random: text(b, "Play_Order") == "Random" }))
        }).collect();
        let events = read("radio_events.xtbl").map(|e| rows(&e, "Event").iter().map(|r| Event { name: text(r, "Name").to_ascii_lowercase(), news: text(r, "EventType") == "News", hours: num(tag(r, "Post_Time"), 24.0), max: num(tag(r, "MaxTimesPlayed"), 1.0) as u32 }).collect()).unwrap_or_default();
        let c = read("audio_constants.xtbl").unwrap_or_default();
        let nav = text(&c, "TransmitLocation");
        let at = inst.read("sr2_city.cts").and_then(|d| navpoint(&String::from_utf8_lossy(&d), &nav));
        if at.is_none() { log::warn!("radio181: pirate transmitter {nav:?} not found"); }
        Some(Tables { stations, groups, sets, events, pirate: (at, num(tag(&c, "SignalInterferenceStart"), 1200.0), num(tag(&c, "SignalInterferenceMax"), 2000.0)), scale: (num(tag(&c, "RadioInitialVolumeScale"), 0.35), num(tag(&c, "RadioDesiredVolumeScale"), 0.475)) })
    }
    fn slot(&self, slot: i64) -> Option<&Station> { self.stations.iter().find(|s| s.slot == slot) }
    fn off(&self) -> i64 { self.stations.iter().find(|s| s.name == "OFF").map_or(15, |s| s.slot) }
    /// Interference at `d` metres from the pirate transmitter: 0 = clear, 1 = lost.
    fn noise(&self, d: f32) -> f32 { ((d - self.pirate.1) / (self.pirate.2 - self.pirate.1).max(1.0)).clamp(0.0, 1.0) }
    /// Slots the dial stops at, in order.
    fn dial(&self, c: &Dial) -> Vec<i64> {
        let mut v: Vec<i64> = self.stations.iter().filter(|s| {
            if s.name == "OFF" { return true; }
            if s.custom { return c.my_radio; }
            if s.police || s.fbi { return (s.police && c.police) || (s.fbi && c.fbi); }
            let open = !s.before.as_deref().is_some_and(|l| !reached(l)) && !s.after.as_deref().is_some_and(reached);
            s.selectable && open && !c.off.contains(&s.name) && !(s.pirate && c.pirate_lost)
        }).map(|s| s.slot).collect();
        v.sort_unstable();
        v
    }
}
#[derive(Default)]
struct Dial { off: std::collections::BTreeSet<String>, my_radio: bool, police: bool, fbi: bool, pirate_lost: bool }

/// The dial's next / previous stop after `cur` (which may have left the dial).
fn step(dial: &[i64], cur: i64, next: bool) -> Option<i64> {
    if next { dial.iter().find(|&&s| s > cur).or(dial.first()).copied() } else { dial.iter().rev().find(|&&s| s < cur).or(dial.last()).copied() }
}
/// `$Navpoint: "name"` ... `$Pos: <x y z>` of a .cts file.
fn navpoint(cts: &str, name: &str) -> Option<Vec3> {
    if name.is_empty() { return None; }
    let r = &cts[cts.find(&format!("\"{name}\""))?..];
    let r = &r[r.find("$Pos:")?..];
    let v: Vec<f32> = r[r.find('<')? + 1..r.find('>')?].split_whitespace().filter_map(|x| x.parse().ok()).collect();
    (v.len() == 3).then(|| Vec3::new(v[0], v[1], v[2]))
}

// ---------------------------------------------------------------- what a station is playing

struct Part { wave: Arc<Wave>, at: f32, /// (from, to, level): quieter under the DJ
    duck: Option<(f32, f32, f32)> }
struct Plan { parts: Vec<Part>, len: f32, what: String }
impl Plan { fn new(parts: Vec<Part>, what: String) -> Option<Plan> { let len = parts.iter().map(|p| p.at + p.wave.secs).fold(0.0, f32::max); (len > 0.05).then_some(Plan { parts, len, what }) } }
impl Part {
    fn gain(&self, t: f32) -> f32 {
        const F: f32 = 0.4; // fade, GUESSED
        let Some((a, b, l)) = self.duck else { return 1.0 };
        let k = if t < a { 1.0 - (a - t) / F } else if t > b { 1.0 - (t - b) / F } else { 1.0 };
        1.0 + (l - 1.0) * k.clamp(0.0, 1.0)
    }
}
#[derive(Default)]
struct Run { idx: usize, t: f32, plan: Option<Plan>, next: Option<Plan>, at: f64 }
struct Posted { ev: Event, left: f32, plays: u32 }

/// Chance + memory behind the playlists.
struct Director { rng: u64, order: HashMap<String, usize>, posted: Vec<Posted>, swap: bool }
impl Director {
    fn rand(&mut self) -> f32 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; (self.rng >> 40) as f32 / (1u64 << 24) as f32 }
    fn pick(&mut self, t: &Tables, set: &str) -> Option<Arc<Wave>> {
        let s = t.sets.get(set).filter(|s| !s.waves.is_empty())?;
        let i = if s.random { (self.rand() * s.waves.len() as f32) as usize } else { let n = self.order.entry(set.to_owned()).or_default(); *n += 1; *n - 1 };
        Some(s.waves[i % s.waves.len()].clone())
    }
    /// A posted story / commercial that may still be played (newest first); counts the play.
    fn event(&mut self, news: bool) -> Option<String> {
        let p = self.posted.iter_mut().rev().find(|p| p.ev.news == news && p.left > 0.0 && p.plays < p.ev.max)?;
        p.plays += 1;
        Some(p.ev.name.clone())
    }
    fn plan(&mut self, t: &Tables, group: &str) -> Option<Plan> {
        let part = |wave: Arc<Wave>, at: f32| Part { wave, at, duck: None };
        let parts = match t.groups.get(group)? {
            Group::Single(s) => vec![part(self.pick(t, s)?, 0.0)],
            Group::Intro { intro, song, offset, level } => match (self.pick(t, intro), self.pick(t, song)) {
                (Some(i), Some(s)) => { let (end, at) = (i.secs, if *offset < 0.0 { 0.0 } else { (i.secs - offset).max(0.0) }); vec![part(i, 0.0), Part { wave: s, at, duck: Some((0.0, end, *level)) }] }
                (a, b) => vec![part(a.or(b)?, 0.0)],
            },
            Group::Outro { song, outro, offset, level } => match (self.pick(t, song), self.pick(t, outro)) {
                (Some(s), Some(o)) => { let at = (s.secs - offset).max(0.0); let end = at + o.secs; vec![Part { wave: s, at: 0.0, duck: Some((at, end, *level)) }, part(o, at)] }
                (a, b) => vec![part(a.or(b)?, 0.0)],
            },
            Group::Com => { let e = self.event(false)?; vec![part(self.pick(t, &e)?, 0.0)] }
            Group::News(toss) => {
                let e = self.event(true)?;
                let story = self.pick(t, &e)?;
                match self.pick(t, toss) { Some(x) => { let at = x.secs; vec![part(x, 0.0), part(story, at)] } None => vec![part(story, 0.0)] }
            }
            Group::Empty => return None,
        };
        Plan::new(parts, group.to_owned())
    }
    /// The playlist's next entry that has something to play.
    fn advance(&mut self, t: &Tables, list: &[(String, Option<String>)], idx: &mut usize) -> Option<Plan> {
        for _ in 0..list.len() {
            let (g, swap) = &list[*idx % list.len()];
            *idx = (*idx + 1) % list.len();
            if let Some(p) = self.plan(t, swap.as_deref().filter(|_| self.swap).unwrap_or(g)) { return Some(p); }
        }
        None
    }
}
impl Run {
    /// The station went on by itself since it was last heard.
    fn catch_up(&mut self, d: &mut Director, t: &Tables, list: &[(String, Option<String>)], now: f64, my_radio: bool) {
        if self.plan.is_none() {
            if !my_radio && !list.is_empty() { self.idx = (d.rand() * list.len() as f32) as usize % list.len(); }
            self.plan = d.advance(t, list, &mut self.idx);
            self.t = if my_radio { 0.0 } else { self.plan.as_ref().map_or(0.0, |p| p.len) * d.rand() };
        } else { self.t += (now - self.at) as f32; }
        self.at = now;
        while let Some(p) = &self.plan && self.t >= p.len {
            self.t -= p.len;
            self.plan = self.next.take().or_else(|| d.advance(t, list, &mut self.idx));
        }
    }
}

// ---------------------------------------------------------------- loader thread

#[derive(Clone, Debug, Default)]
struct CarInfo { radio: bool, switch: String, onoff: String }
enum Ask { Want(Vec<Key>), Car(String) }
enum Got { Tables(Box<Tables>), Clip(Key, Result<SoundClip, String>), Car(String, CarInfo) }

fn car_info(inst: &Sr2Install, kind: &str) -> CarInfo {
    let Some(d) = inst.read(&format!("{kind}_veh.xtbl")) else { log::warn!("radio181: {kind}_veh.xtbl missing: no radio"); return CarInfo::default() };
    let s: String = d.iter().map(|&b| b as char).collect();
    let s = &s[..s.find("<TableDescription>").unwrap_or(s.len())];
    CarInfo { radio: text(s, "RadioTuner").eq_ignore_ascii_case("true"), switch: text(s, "RadioSwitch"), onoff: text(s, "RadioOnOff") }
}

fn worker(rx: Receiver<Ask>, tx: Sender<Got>) {
    let t0 = Instant::now();
    let Some(inst) = Sr2Install::find_default() else { return };
    let mut store = match crate::sr2_audio::Sr2Voice::open() { Ok(s) => s, Err(e) => { log::warn!("radio181: {e}"); return } };
    let Some(t) = Tables::load(&inst, |k| store.seconds181(&k.0, &k.1)) else { return };
    log::info!("radio181: {} stations, {} groups, {} music sets, {} events in {:.2} s", t.stations.len(), t.groups.len(), t.sets.len(), t.events.len(), t0.elapsed().as_secs_f32());
    if tx.send(Got::Tables(Box::new(t))).is_err() { return; }
    let (mut want, mut done): (Vec<Key>, HashSet<Key>) = Default::default();
    loop {
        let first = if want.is_empty() { match rx.recv() { Ok(a) => Some(a), Err(_) => return } } else { None };
        for a in first.into_iter().chain(rx.try_iter()) {
            match a {
                Ask::Want(l) => { done.retain(|k| l.contains(k)); want = l.into_iter().filter(|k| !done.contains(k)).collect(); }
                Ask::Car(k) => { let c = car_info(&inst, &k); if tx.send(Got::Car(k, c)).is_err() { return; } }
            }
        }
        if want.is_empty() { continue; }
        let k = want.remove(0);
        let t0 = Instant::now();
        let r = store.song181(&k.0, &k.1).ok_or_else(|| "not in the banks".to_owned()).and_then(|i| store.decode_index(&k.0, i));
        if let Ok(c) = &r { log::info!("radio181: {}/{} = {:.1} s decoded in {:.2} s", k.0, k.1, c.pcm.len() as f32 / 2.0 / c.sample_rate.max(1) as f32, t0.elapsed().as_secs_f32()); }
        done.insert(k.clone());
        if tx.send(Got::Clip(k, r)).is_err() { return; }
    }
}

// ---------------------------------------------------------------- the player's radio

/// The vehicle the player sits in this frame (sr2_map).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Car { /// mission vehicle name / traffic car id
    pub name: String, /// vehicles.xtbl name
    pub kind: String, /// player, game coordinates
    pub pos: Vec3 }

#[derive(Clone, Copy, PartialEq)]
enum PartState { Wait, Play(VoiceId), Done }

struct Radio {
    tx: Sender<Ask>,
    rx: Receiver<Got>,
    t: Option<Tables>,
    d: Director,
    runs: BTreeMap<i64, Run>,
    my_list: Vec<String>,
    /// seconds the radio world has run (not in the pause menu)
    clock: f64,
    last: Option<Instant>,
    car: Option<Car>,
    hour: f32,
    hour_seen: Option<f32>,
    /// the car whose radio runs, and what is known about its kind
    seat: Option<Car>,
    asked: HashSet<String>,
    kinds: HashMap<String, CarInfo>,
    /// slot on the dial (None = not in a car with a radio), the last one that was not OFF
    tuned: Option<i64>,
    keep: Option<i64>,
    parts: Vec<PartState>,
    ready: HashMap<Key, SoundClip>,
    want: Vec<Key>,
    failed: HashSet<Key>,
    steps: Vec<bool>,
    since: f32,
    duck: f32,
    held: bool,
    noise: Option<i64>,
    log_at: f64,
    // mission scripts
    force: HashMap<String, i64>,
    locked: HashSet<String>,
    blocked: HashSet<String>,
    script_off: bool,
}

static RADIO: Mutex<Option<Radio>> = Mutex::new(None);
/// End of the current script voice line (music goes down under it).
static SPOKEN: Mutex<Option<Instant>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Radio) -> R) -> Option<R> {
    if !on() { return None; }
    let mut g = RADIO.lock().unwrap_or_else(|e| e.into_inner());
    Some(f(g.get_or_insert_with(Radio::new)))
}

impl Radio {
    fn new() -> Radio {
        let ((tx, arx), (gtx, rx)) = (channel(), channel());
        let _ = std::thread::Builder::new().name("sr2-radio181".into()).spawn(move || worker(arx, gtx));
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64) | 1;
        Radio { tx, rx, t: None, d: Director { rng: seed, order: HashMap::new(), posted: Vec::new(), swap: false }, runs: BTreeMap::new(), my_list: Vec::new(), clock: 0.0, last: None, car: None, hour: 12.0, hour_seen: None, seat: None,
            asked: HashSet::new(), kinds: HashMap::new(), tuned: None, keep: None, parts: Vec::new(), ready: HashMap::new(), want: Vec::new(), failed: HashSet::new(), steps: Vec::new(), since: 0.0, duck: 1.0, held: false, noise: None, log_at: 0.0,
            force: HashMap::new(), locked: HashSet::new(), blocked: HashSet::new(), script_off: false }
    }

    fn silence(&mut self, secs: f32) {
        for p in self.parts.drain(..) { if let PartState::Play(v) = p { crate::sr2_sfx61::out180(|o| { o.pause(v, false); o.fade_out(v, secs) }); } }
        if let Some(h) = self.noise.take() { crate::sr2_sfx61::stop61(h); }
    }
    fn hold(&mut self, held: bool) {
        if self.held == held { return; }
        self.held = held;
        for p in &self.parts { if let PartState::Play(v) = *p { crate::sr2_sfx61::out180(|o| o.pause(v, held)); } }
        if held && let Some(h) = self.noise.take() { crate::sr2_sfx61::stop61(h); }
    }
    fn info(&self) -> CarInfo { self.seat.as_ref().and_then(|c| self.kinds.get(&c.kind)).cloned().unwrap_or_default() }
    fn pirate_noise(&self) -> f32 { let (Some(t), Some(c)) = (&self.t, &self.seat) else { return 0.0 }; t.pirate.0.map_or(0.0, |p| t.noise(p.distance(c.pos))) }
    fn dial(&self) -> Vec<i64> {
        let Some(t) = &self.t else { return Vec::new() };
        let kind = self.seat.as_ref().map(|c| c.kind.to_ascii_lowercase()).unwrap_or_default();
        let fbi = kind.contains("fbi");
        t.dial(&Dial { off: crate::sr2_audio180::switched_off181(), my_radio: !self.my_list.is_empty(), police: kind.contains("police") || kind.contains("riot"), fbi, pirate_lost: self.pirate_noise() >= 1.0 })
    }
    fn list(&self, slot: i64) -> Vec<(String, Option<String>)> {
        match self.t.as_ref().and_then(|t| t.slot(slot)) { Some(s) if s.custom => self.my_list.iter().map(|g| (g.to_ascii_lowercase(), None)).collect(), Some(s) => s.list.clone(), None => Vec::new() }
    }

    fn tune(&mut self, slot: i64, why: &str) {
        let off = self.t.as_ref().map_or(15, Tables::off);
        let was = self.tuned;
        if let Some(r) = was.and_then(|w| self.runs.get_mut(&w)) { r.at = self.clock; }
        self.silence(0.15);
        self.tuned = Some(slot);
        if slot != off { self.keep = Some(slot); }
        self.start(slot);
        let name = self.t.as_ref().and_then(|t| t.slot(slot)).map_or("?", |s| s.name.as_str()).to_owned();
        let on_air = self.runs.get(&slot).and_then(|r| r.plan.as_ref().map(|p| format!("{} at {:.0} of {:.0} s", p.what, r.t, p.len))).unwrap_or_else(|| "nothing".into());
        log::info!("radio181: {why}: slot {slot} {name}: {on_air}");
        if was.is_some() && was != Some(slot) {
            let i = self.info();
            let cue = if slot == off || was == Some(off) { i.onoff } else { i.switch };
            if !cue.is_empty() && crate::sr2_sfx61::play85(None, &cue, None, crate::sr2_audio67::foley_gain69(&cue, false), 1.0, false, false, None).is_none() { log::info!("radio181: {cue} did not play"); }
        }
    }
    /// Tune the station's own clock in.
    fn start(&mut self, slot: i64) {
        let list = self.list(slot);
        let Some(t) = &self.t else { return };
        if list.is_empty() { return; }
        let my = t.slot(slot).is_some_and(|s| s.custom);
        self.d.swap = crate::sr2fix57::mission_done57("bh06");
        let r = self.runs.entry(slot).or_default();
        r.catch_up(&mut self.d, t, &list, self.clock, my);
        self.parts = vec![PartState::Wait; r.plan.as_ref().map_or(0, |p| p.parts.len())];
    }

    fn poll(&mut self) {
        while let Ok(g) = self.rx.try_recv() {
            match g {
                Got::Tables(t) => self.t = Some(*t),
                Got::Car(k, i) => { log::info!("radio181: {k}: {i:?}"); self.kinds.insert(k, i); }
                Got::Clip(k, Ok(c)) => if self.want.contains(&k) { self.ready.insert(k, c); },
                Got::Clip(k, Err(e)) => { log::warn!("radio181: {}/{}: {e}", k.0, k.1); self.failed.insert(k); }
            }
        }
    }

    /// Get in / out / change car. True = the radio runs.
    fn seats(&mut self, on_entry: bool) -> bool {
        let car = self.car.clone();
        if let Some(c) = &car && self.asked.insert(c.kind.clone()) { let _ = self.tx.send(Ask::Car(c.kind.clone())); }
        let car = car.filter(|c| !self.blocked.contains(&c.name.to_ascii_lowercase()) && self.kinds.get(&c.kind).is_some_and(|i| i.radio) && self.t.is_some());
        let same = self.seat.as_ref().map(|c| &c.name) == car.as_ref().map(|c| &c.name);
        self.seat = car;
        if same { return self.tuned.is_some(); }
        if self.tuned.is_some() { if let Some(r) = self.tuned.and_then(|w| self.runs.get_mut(&w)) { r.at = self.clock; } self.silence(0.3); self.tuned = None; }
        self.steps.clear();
        let Some(name) = self.seat.as_ref().map(|c| c.name.to_ascii_lowercase()) else { log::info!("radio181: out of the car"); return false };
        let off = self.t.as_ref().map_or(15, Tables::off);
        let dial = self.dial();
        let slot = if let Some(&s) = self.force.get(&name) { s } else if !on_entry { off } else {
            match self.keep {
                Some(k) if dial.contains(&k) => k,
                Some(k) => step(&dial, k, true).unwrap_or(off),
                None => { let v: Vec<i64> = dial.iter().copied().filter(|&s| s != off && self.t.as_ref().and_then(|t| t.slot(s)).is_some_and(|s| s.selectable && !s.police && !s.fbi)).collect(); if v.is_empty() { off } else { v[(self.d.rand() * v.len() as f32) as usize % v.len()] } }
            }
        };
        let keep = self.keep;
        self.since = 0.0;
        self.tune(slot, &format!("in {name}"));
        if self.force.contains_key(&name) { self.keep = keep; } // a script's choice is not the player's
        true
    }

    fn frame(&mut self, active: bool, paused: bool, music: f32, on_entry: bool) {
        let dt = self.last.replace(Instant::now()).map_or(0.0, |l| l.elapsed().as_secs_f32());
        self.poll();
        if !active { if self.tuned.is_some() || self.car.is_some() { self.silence(0.1); self.tuned = None; self.seat = None; self.car = None; self.ready.clear(); } return; }
        self.hold(paused);
        if paused { return; }
        self.clock += dt as f64;
        // posted news / commercials run out
        let h = self.hour;
        if let Some(l) = self.hour_seen.replace(h) { let d = (h - l).rem_euclid(24.0); if d < 6.0 { for p in &mut self.d.posted { p.left -= d; } self.d.posted.retain(|p| p.left > 0.0); } }
        // the saved playlist changed: MY RADIO starts over
        let list = crate::sr2_audio180::playlist181();
        if list != self.my_list {
            self.my_list = list;
            if let Some(slot) = self.t.as_ref().and_then(|t| t.stations.iter().find(|s| s.custom)).map(|s| s.slot) { self.runs.remove(&slot); if self.tuned == Some(slot) { self.silence(0.1); if !self.my_list.is_empty() { self.start(slot); } } }
        }
        if !self.seats(on_entry) { self.steps.clear(); self.ask(Vec::new()); return; }
        let name = self.seat.as_ref().map(|c| c.name.to_ascii_lowercase()).unwrap_or_default();
        let off = self.t.as_ref().map_or(15, Tables::off);
        // the dial
        for next in std::mem::take(&mut self.steps) {
            if self.locked.contains(&name) || self.script_off { log::info!("radio181: controls locked"); continue; }
            if let Some(s) = self.tuned.and_then(|cur| step(&self.dial(), cur, next)) { self.force.remove(&name); self.tune(s, if next { "next" } else { "previous" }); }
        }
        // switched off in the pause menu / locked by the story while tuned in
        if let Some(cur) = self.tuned && !self.force.contains_key(&name) {
            let pirate = self.t.as_ref().and_then(|t| t.slot(cur)).is_some_and(|s| s.pirate);
            let dial = self.dial();
            if !dial.contains(&cur) && !(pirate && self.pirate_noise() >= 1.0) && let Some(s) = step(&dial, cur, true) { self.tune(s, "station gone from the dial"); }
        }
        let cur = self.tuned.unwrap_or(off);
        self.since += dt;
        if cur == off || self.script_off { if !self.parts.is_empty() { self.silence(0.15); } self.ask(Vec::new()); return; }
        self.play(cur, dt, music);
    }

    fn play(&mut self, slot: i64, dt: f32, music: f32) {
        let ending = self.runs.get(&slot).is_some_and(|r| r.next.is_none() && r.plan.as_ref().is_some_and(|p| p.len - r.t < 21.0));
        let list = if ending { self.list(slot) } else { Vec::new() };
        let Some(t) = &self.t else { return };
        let Some(r) = self.runs.get_mut(&slot) else { return };
        if self.parts.is_empty() && r.plan.is_some() { r.at = self.clock; self.parts = vec![PartState::Wait; r.plan.as_ref().map_or(0, |p| p.parts.len())]; }
        r.t += dt;
        r.at = self.clock;
        let Some(p) = &r.plan else { return };
        // levels
        let spoken = SPOKEN.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|e| Instant::now() < e);
        let to = if spoken { 0.25 } else { 1.0 }; // focused_audio.xtbl ScriptingFocus Music
        let k = 0.75 * dt / if spoken { 0.25 } else { 0.8 };
        self.duck = if self.duck > to { (self.duck - k).max(to) } else { (self.duck + k).min(to) };
        crate::sr2_sfx61::out180(|o| o.set_bus_volume(Bus::Radio, music * self.duck));
        let pirate = t.slot(slot).is_some_and(|s| s.pirate);
        let noise = if pirate { t.pirate.0.zip(self.seat.as_ref()).map_or(0.0, |(p, c)| t.noise(p.distance(c.pos))) } else { 0.0 };
        let scale = t.scale.0 + (t.scale.1 - t.scale.0) * self.since.min(1.0);
        if noise > 0.0 {
            let v = noise * scale * music;
            match self.noise { Some(h) if crate::sr2_sfx61::is_playing61(h) => crate::sr2_sfx61::set85(h, None, v, 1.0), _ => self.noise = crate::sr2_sfx61::play85(None, "SFX_RADIO_INTERFERENCE", None, v, 1.0, true, false, None) }
        } else if let Some(h) = self.noise.take() { crate::sr2_sfx61::stop61(h); }
        // this entry's waves
        let mut want: Vec<Key> = Vec::new();
        for (st, part) in self.parts.iter_mut().zip(&p.parts) {
            let gain = part.wave.vol * scale * part.gain(r.t) * (1.0 - noise);
            let end = part.at + part.wave.secs;
            match *st {
                PartState::Wait if r.t >= end - 0.1 || self.failed.contains(&part.wave.key) => *st = PartState::Done,
                PartState::Wait if r.t < part.at => if part.at - r.t < 20.0 { want.push(part.wave.key.clone()); },
                PartState::Wait => {
                    want.push(part.wave.key.clone());
                    if let Some(c) = self.ready.remove(&part.wave.key) {
                        let from = ((r.t - part.at) * c.sample_rate as f32) as usize;
                        let spec = VoiceSpec { pcm: c.pcm, sample_rate: c.sample_rate, volume: gain, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
                        let v = crate::sr2_sfx61::out180(|o| { let v = o.play_ex(spec, VoiceOpts { bus: Bus::Radio, min_dist: 0.0, max_dist: 0.0 }).ok()?; if from > 2400 { o.seek(v, from); } Some(v) }).flatten();
                        log::info!("radio181: playing {} from {:.1} of {:.1} s, volume {gain:.3}, {v:?}", part.wave.key.1, r.t - part.at, part.wave.secs);
                        *st = v.map_or(PartState::Done, PartState::Play);
                        want.pop();
                    }
                }
                PartState::Play(v) => {
                    if crate::sr2_sfx61::out180(|o| { o.update(v, VoiceUpdate { volume: Some(gain), pitch: None, position: None }); !o.is_active(v) }).unwrap_or(true) {
                        *st = PartState::Done;
                        r.t = r.t.max(end); // the mixer's clock counts
                    }
                }
                PartState::Done => {}
            }
        }
        let live = self.parts.iter().any(|p| matches!(p, PartState::Play(_)));
        if self.clock - self.log_at > 5.0 { self.log_at = self.clock; log::info!("radio181: on air: {} {:.1} / {:.1} s, voices {}, bus {:.2}, noise {noise:.2}", p.what, r.t, p.len, self.parts.iter().filter(|p| matches!(p, PartState::Play(_))).count(), music * self.duck); }
        // the next entry
        if ending && p.len - r.t < 20.0 { r.next = self.d.advance(t, &list, &mut r.idx); }
        if let Some(n) = &r.next { for x in n.parts.iter().filter(|x| x.at < 5.0) { if !want.contains(&x.wave.key) { want.push(x.wave.key.clone()); } } }
        if r.t >= p.len && (!live || r.t > p.len + 2.0) {
            r.t = 0.0;
            r.plan = r.next.take();
            let n = r.plan.as_ref().map_or(0, |p| p.parts.len());
            log::info!("radio181: next: {}", r.plan.as_ref().map_or("nothing", |p| &p.what));
            self.silence(0.1);
            self.parts = vec![PartState::Wait; n];
        }
        self.ask(want);
    }

    /// Tell the loader what is needed soon; drop what is not.
    fn ask(&mut self, want: Vec<Key>) {
        self.ready.retain(|k, _| want.contains(k));
        if want == self.want { return; }
        let _ = self.tx.send(Ask::Want(want.clone()));
        self.want = want;
    }

    /// The vehicle a script names: itself, or "" (get_char_vehicle_name for a car no script knows) = the player's.
    fn veh(&self, n: &str) -> String { if n.is_empty() { self.seat.as_ref().map(|c| c.name.to_ascii_lowercase()).unwrap_or_default() } else { n.to_ascii_lowercase() } }
    fn seated_in(&self, n: &str) -> bool { self.tuned.is_some() && self.seat.as_ref().is_some_and(|c| c.name.eq_ignore_ascii_case(n)) }
}

// ---------------------------------------------------------------- hooks

/// sr2_map, every world frame: the player's vehicle (None = on foot / cutscene / creator) and the time of day.
pub(crate) fn car181(car: Option<Car>, hour: f32) { with(|r| { r.car = car; r.hour = hour; }); }
/// app.rs, every frame. `active` = SR2 mode.
pub(crate) fn frame181(active: bool, paused: bool, music: f32, on_entry: bool) {
    if !active && RADIO.lock().unwrap_or_else(|e| e.into_inner()).is_none() { return; }
    with(|r| r.frame(active, paused, music, on_entry));
}
/// Next / previous station. True = used (the player is in a car with a radio).
pub(crate) fn key181(next: bool) -> bool { with(|r| { if r.tuned.is_none() { return false; } r.steps.push(next); true }).unwrap_or(false) }
/// Text tag of the station for the retail HUD (None = no radio).
pub(crate) fn hud181() -> Option<String> {
    with(|r| { let s = r.t.as_ref()?.slot(r.tuned?)?; (!s.hidden).then(|| if r.script_off { "RADIO_OFF".into() } else { s.shown.clone() }) }).flatten()
}
/// A script voice line of `secs` starts: the music goes down.
pub(crate) fn spoke181(secs: f32) { if on() { *SPOKEN.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + std::time::Duration::from_secs_f32(secs.clamp(0.0, 60.0))); } }

/// Mission scripts' radio natives (a new mission forgets the last one's choices; posted news stays).
pub(crate) fn natives181(h: &sr_script::ScriptHost) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    with(|r| { r.force.clear(); r.locked.clear(); r.blocked.clear(); r.script_off = false; });
    fn st(a: &MultiValue, i: usize) -> String { match a.get(i) { Some(Value::String(s)) => s.to_string_lossy().to_string(), _ => String::new() } }
    fn int(a: &MultiValue, i: usize) -> Option<i64> { match a.get(i) { Some(Value::Integer(n)) => Some(*n), Some(Value::Number(n)) => Some(*n as i64), _ => None } }
    let none = || Ok(MultiValue::new());
    h.register("radio_post_event", move |_, a| { post181(&st(&a, 0)); none() })?;
    h.register("radio_off", move |_, _| { with(|r| r.script_off = true); none() })?;
    h.register("radio_on", move |_, _| { with(|r| r.script_off = false); none() })?;
    h.register("radio_block", move |_, a| { with(|r| { let v = r.veh(&st(&a, 0)); log::info!("radio181 lua: radio_block({v})"); r.blocked.insert(v); }); none() })?;
    h.register("vehicle_set_radio_controls_locked", move |_, a| { let on = !matches!(a.get(1), Some(Value::Boolean(false))); with(|r| { let v = r.veh(&st(&a, 0)); if on { r.locked.insert(v); } else { r.locked.remove(&v); } }); none() })?;
    h.register("radio_get_station", move |_, a| { let s = with(|r| { let v = r.veh(&st(&a, 0)); if r.seated_in(&v) { r.tuned } else { r.force.get(&v).copied() } }).flatten(); Ok(MultiValue::from_iter([Value::Integer(s.unwrap_or(15))])) })?;
    h.register("radio_set_station", move |_, a| {
        with(|r| { let (v, Some(s)) = (r.veh(&st(&a, 0)), int(&a, 1)) else { return }; log::info!("radio181 lua: radio_set_station({v}, {s})"); r.force.insert(v.clone(), s); if r.seated_in(&v) && r.tuned != Some(s) { let k = r.keep; r.tune(s, "script"); r.keep = k; } });
        none()
    })?;
    // ss07.lua: right after radio_set_station(44): the station begins at its first entry (GUESSED)
    h.register("radio_reset_station", move |_, a| {
        with(|r| { let v = r.veh(&st(&a, 0)); let Some(s) = (if r.seated_in(&v) { r.tuned } else { r.force.get(&v).copied() }) else { return }; r.reset(s); if r.seated_in(&v) { r.silence(0.1); r.start(s); } });
        none()
    })
}
impl Radio {
    fn reset(&mut self, slot: i64) {
        let list = self.list(slot);
        let Some(t) = &self.t else { return };
        let mut r = Run { at: self.clock, ..Default::default() };
        r.plan = self.d.advance(t, &list, &mut r.idx);
        self.runs.insert(slot, r);
    }
}
/// radio_post_event: the story / commercial may now be played in the stations' news / commercial slots.
fn post181(name: &str) {
    with(|r| {
        r.poll();
        let n = name.to_ascii_lowercase();
        // tables still loading: retail numbers of every news row
        let ev = r.t.as_ref().map_or_else(|| Some(Event { news: n.contains("news"), name: n.clone(), hours: 72.0, max: 2 }), |t| t.events.iter().find(|e| e.name == n).cloned());
        let Some(ev) = ev else { log::info!("radio181 lua: radio_post_event({name}): not in radio_events.xtbl"); return };
        log::info!("radio181 lua: radio_post_event({name}): {} h, {} plays", ev.hours, ev.max);
        r.d.posted.retain(|p| p.ev.name != n);
        r.d.posted.push(Posted { left: ev.hours, ev, plays: 0 });
    });
}

#[cfg(test)]
#[path = "sr2_radio181_tests.rs"]
mod tests;
