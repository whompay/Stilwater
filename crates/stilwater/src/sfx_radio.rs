// SPDX-License-Identifier: Apache-2.0
//! audio14: the car radio runtime (nested in sfx.rs). Retail tables
//! (radio.xtbl stations -> radio_groups.xtbl -> music.xtbl sets) drive a
//! `radio::RadioDirector`; the tracks are decoded one at a time on a
//! separate `radio-loader` thread (the Music_* XWBs are 50-470 MB, so a bank
//! is dropped again right after its one cue is decoded) and played 2D on
//! Bus::Radio. Entering a car starts the station mid-song like a live radio
//! (Options "Vehicle Radio On Entry"); `.` / `,` switch station.
//! All timing is real time.

use super::radio::{RadioDirector, RadioTables, Segment, StationId};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Instant;
use stilwater_audio::{AudioOutput, Bus, SoundClip, VoiceId, VoiceOpts, VoiceSpec, VoiceUpdate};

pub(super) enum Msg { Tables(Arc<RadioTables>), Clip(String, Option<Arc<SoundClip>>, f32) }

pub struct RadioRt {
    tx: Option<Sender<String>>,
    rx: Option<Receiver<Msg>>,
    director: Option<RadioDirector>,
    clips: HashMap<String, Arc<SoundClip>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    voice: Option<VoiceId>,
    playing: Option<String>,
    in_car: bool,
    /// User station choice survives getting out (retail: per player, GUESSED).
    station: Option<StationId>,
    seek_next: bool,
    rng: u64,
    pub status: String,
    next_req: bool,
    prev_req: bool,
    /// stations already tuned once (the first tune-in lands at a random playlist entry)
    tuned: HashSet<usize>,
    /// DJ intro over the song: (cue, start at song time s), its voice, song time, song gain + ducking
    intro: Option<(String, f32)>,
    intro_voice: Option<VoiceId>,
    song_t: f32,
    song_gain: (f32, f32),
    duck141: f32, // play141: radio duck gain (1 = none)
    qa141: f32, // play141: STILWATER_DUCK141_QA clock (s in a car with a song playing)
    pub a33: A33, // audio33
    /// play150 #236: the CUSTOM station (bought songs): on it, index of the current song, next free song, entered with 'next'.
    custom150: Option<(usize, bool)>,
}

/// audio33: retail-order station cycle, per-car dial/on-off foley, commercials, DJ outros, station-name HUD.
#[derive(Default)]
pub struct A33 {
    /// (RadioSwitch, RadioOnOff) foley of the car the player is in (vehicles.xtbl Foley).
    pub car_foley: (String, String),
    hud: Option<(String, Instant)>,
    outro: Option<(String, f32, f32)>,
    outro_voice: Option<VoiceId>,
    song_len: f32,
    com_played: HashMap<String, u32>,
}

/// audio33: the stations Q/E cycle through: retail radio.xtbl category "Radio Stations" (OFF, police dispatch,
/// the 12 music stations, authored order); "Event Testing" and the two `_DEATH` copies are category "Other".
/// play141: radio gain under a voice line (GUESSED -8 dB).
const DUCK141: f32 = 0.40;
/// fix169 DUCK169 (#213, default ON, STILWATER_DUCK169=0 = c168_1 x0.40): retail focused_audio.xtbl 'ScriptingFocus' Music 0.25
/// (VERIFIED table; the exe looks it up by name into 0x8370CF98 (sub_821FDD88) and the voice/conversation play fn
/// sub_8221B4E8 stamps that focus on the playing sound when its 3rd arg is 1 (2 of its 3 callers pass 1, VERIFIED code; which
/// caller is the script voice line = GUESSED). Music = the radio. Fade times stay GUESSED (0.25 s down / 0.8 s up).
fn duck169() -> f32 {
    static V: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *V.get_or_init(|| if std::env::var("STILWATER_DUCK169").as_deref() == Ok("0") { DUCK141 } else { 0.25 })
}

/// play150: MP3_CUSTOM_PLAYLIST_TITLE (VERIFIED string).
const CUSTOM150: &str = "CUSTOM";

fn in_cycle(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    !n.ends_with("_DEATH") && n != "EVENT TESTING"
}

impl RadioRt {
    pub fn new(dir: Option<PathBuf>) -> Self {
        let (mut tx, mut rx) = (None, None);
        if let Some(dir) = dir {
            let (req_tx, req_rx) = channel::<String>();
            let (res_tx, res_rx) = channel::<Msg>();
            if std::thread::Builder::new().name("radio-loader".into()).spawn(move || loader(dir, req_rx, res_tx)).is_ok() { tx = Some(req_tx); rx = Some(res_rx); }
        }
        Self { tx, rx, director: None, clips: HashMap::new(), pending: HashSet::new(), failed: HashSet::new(), voice: None, playing: None, in_car: false, station: None, seek_next: false, custom150: None,
            rng: 0x2545_F491_4F6C_DD1D ^ std::process::id() as u64, status: String::new(), next_req: false, prev_req: false, tuned: HashSet::new(), intro: None, intro_voice: None, song_t: 0.0, song_gain: (1.0, 0.0), a33: A33::default(), duck141: 1.0, qa141: 0.0 }
    }
    /// first tune-in of a station: start at a random playlist entry (a live radio, GUESSED)
    fn tune_in(&mut self) {
        let Some(st) = self.station else { return };
        if !self.tuned.insert(st.0) { return; }
        let n = self.director.as_ref().and_then(|d| d.tables().station_playlist(st).map(|p| p.len())).unwrap_or(0);
        if n > 1 { let g = (self.rand() % n as u64) as usize; if let Some(d) = self.director.as_mut() { d.set_group(g); } }
    }
    fn rand(&mut self) -> u64 { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; self.rng }
    /// audio33: station-name HUD line (text, alpha): shown on entering a car and on every station change,
    /// 3 s then a 0.5 s fade (GUESSED: retail HUD timing not recovered).
    pub fn hud_line(&self) -> Option<(String, f32)> {
        if !self.in_car { return None; }
        let (t, at) = self.a33.hud.as_ref()?;
        let e = at.elapsed().as_secs_f32();
        let a = if e < 3.0 { 1.0 } else { 1.0 - (e - 3.0) / 0.5 };
        (a > 0.0).then(|| (t.clone(), a))
    }
    fn show33(&mut self) {
        if !super::audio33_on() { return; }
        if let Some(n) = self.station_name() {
            let t = if n.eq_ignore_ascii_case("OFF") { "RADIO OFF".to_owned() } else { n }; // GUESSED label
            log::info!("audio33: radio HUD '{t}'");
            self.a33.hud = Some((t, Instant::now()));
        }
    }
    /// audio33: ComEvent "Any - Not News": one retail commercial (radio_events.xtbl EventType Commercial, MaxTimesPlayed).
    /// GUESSED: every commercial counts as posted (no retail event posting for ads found).
    fn pick_commercial(&mut self) -> Option<(String, f32)> {
        let (r1, r2) = (self.rand() as usize, self.rand() as usize);
        let d = self.director.as_ref()?;
        let t = d.tables();
        let ok: Vec<&super::radio::RadioEvent> = t.events.iter().filter(|e| e.kind.eq_ignore_ascii_case("Commercial") && (e.max_times_played == 0 || self.a33.com_played.get(&e.name).copied().unwrap_or(0) < e.max_times_played) && t.music_named(&e.name).is_some_and(|m| !m.tracks.is_empty())).collect();
        if ok.is_empty() { return None; }
        let e = ok[r1 % ok.len()];
        let set = t.music_named(&e.name)?;
        let cue = set.tracks[r2 % set.tracks.len()].cue().to_ascii_uppercase();
        let (name, vol) = (e.name.clone(), set.volume);
        *self.a33.com_played.entry(name.clone()).or_insert(0) += 1;
        log::info!("audio33: radio commercial {name} -> {cue}");
        Some((cue, vol))
    }
    pub fn key(&mut self, next: bool) { if next { self.next_req = true; } else { self.prev_req = true; } }
    pub fn station_name(&self) -> Option<String> {
        let d = self.director.as_ref()?;
        if !self.in_car { return None; }
        if self.custom150.is_some() { return Some(CUSTOM150.to_owned()); } // play150
        d.tables().stations.get(d.station().0).map(|s| s.name.clone())
    }
    fn request(&mut self, cue: &str) {
        let k = cue.to_ascii_uppercase();
        if self.clips.contains_key(&k) || self.pending.contains(&k) || self.failed.contains(&k) { return; }
        if let Some(tx) = &self.tx { if tx.send(k.clone()).is_ok() { self.pending.insert(k); } }
    }
    fn stop(&mut self, out: &AudioOutput, secs: f32) {
        if let Some(v) = self.voice.take() { out.fade_out(v, secs); }
        if let Some(v) = self.intro_voice.take() { out.fade_out(v, secs); }
        if let Some(v) = self.a33.outro_voice.take() { out.fade_out(v, secs); } // audio33
        self.a33.outro = None;
        self.intro = None;
        self.playing = None;
    }
    /// One frame. `car` = in a car with control (live); `audible` = no menu/pause/cutscene.
    /// Returns a switch/onoff foley cue to play (2D) when the dial is turned.
    pub fn frame(&mut self, out: &mut AudioOutput, dt: f32, car: bool, audible: bool, on_entry: bool, music_vol: f32) -> Option<String> {
        if let Some(rx) = &self.rx {
            while let Ok(m) = rx.try_recv() {
                match m {
                    Msg::Tables(t) => { log::info!("audio14: radio: {} stations", t.stations.len()); self.director = RadioDirector::new(t).ok(); }
                    Msg::Clip(k, c, secs) => { self.pending.remove(&k); match c { Some(c) => { log::info!("audio14: radio: {k} decoded in {secs:.2} s ({:.0} s)", c.pcm.len() as f32 / 2.0 / 48_000.0); self.clips.insert(k, c); } None => { self.failed.insert(k); } } }
                }
            }
        }
        // play141 #213: duck the radio under mission / homie voice lines (mvoice119). Amount + times GUESSED (no retail
        // duck table found): -8 dB (x0.40), 0.25 s down, 0.8 s back up.
        // play141 QA: STILWATER_DUCK141_QA=<voice cue> - in a car with a song playing, the cue plays at 8 s and 20 s (no mission needed)
        if let Ok(cue) = std::env::var("STILWATER_DUCK141_QA") && car && self.voice.is_some() {
            let t0 = self.qa141; self.qa141 += dt;
            for at in [8.0f32, 20.0] { if t0 < at && self.qa141 >= at { log::info!("duck141 qa: voice line {cue} at {at} s in the car"); crate::mvoice119::play(&cue, "duck141_qa"); } }
            crate::mvoice119::frame();
        }
        let speak = crate::mvoice119::duck141() && crate::mvoice119::speaking();
        let duck = duck169(); // fix169 DUCK169: retail ScriptingFocus music 0.25 (was DUCK141 0.40)
        let target = if speak { duck } else { 1.0 };
        let k = if target < self.duck141 { dt / 0.25 } else { dt / 0.8 };
        let prev = self.duck141;
        self.duck141 = if (target - self.duck141).abs() <= k * (1.0 - duck) { target } else { self.duck141 + (target - self.duck141).signum() * k * (1.0 - duck) };
        if (prev - self.duck141).abs() > 1e-4 && (self.duck141 == target) { log::info!("duck141: radio bus gain {:.2} ({}) music_vol {music_vol:.2} -> bus {:.2}", self.duck141, if speak { "voice line playing" } else { "released" }, if audible { music_vol * self.duck141 } else { 0.0 }); }
        out.set_bus_volume(Bus::Radio, if audible { music_vol * self.duck141 } else { 0.0 });
        let mut foley = None;
        if car && std::env::var("STILWATER_MUSIC150_QA").is_ok() { // play150 QA: own two songs, dial back until CUSTOM, dial on at 30 s
            static T: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let ms = T.fetch_add((dt * 1000.0) as u32, std::sync::atomic::Ordering::Relaxed);
            let sec = |s: u32| ms / 1000 < s && (ms + (dt * 1000.0) as u32) / 1000 >= s;
            if sec(2) { for c in ["THEALCHEMIST_BANGERS", "RATT_BACKFORMORE"] { crate::music150::add(c); } }
            if self.custom150.is_none() && ms < 25_000 && (ms / 400 != (ms + (dt * 1000.0) as u32) / 400) && ms > 3000 { self.prev_req = true; }
            if sec(34) { self.next_req = true; }
        }
        let entered = car && !self.in_car;
        if !car && self.in_car { self.stop(out, 0.3); self.clips.clear(); }
        self.in_car = car;
        let (next, prev) = (std::mem::take(&mut self.next_req), std::mem::take(&mut self.prev_req));
        if !car { self.status.clear(); return None; }
        let Some(n) = self.director.as_ref().map(|d| d.tables().stations.len()) else { return None };
        if entered {
            if self.station.is_none() {
                // first car: a random music station (not OFF / police dispatch) when the option is on
                let names: Vec<String> = self.director.as_ref().map(|d| d.tables().stations.iter().map(|s| s.name.to_ascii_uppercase()).collect()).unwrap_or_default();
                let music: Vec<usize> = (0..n).filter(|&i| names[i] != "OFF" && !names[i].contains("POLICE")).collect();
                let pick = if on_entry && !music.is_empty() { music[(self.rand() % music.len() as u64) as usize] } else { 0 };
                self.station = Some(StationId(pick));
            }
            if let (Some(d), Some(s)) = (self.director.as_mut(), self.station) { d.switch_to(s); }
            self.tune_in();
            self.seek_next = true;
            self.show33(); // audio33: station name on entering
        }
        if next || prev {
            let was_off = self.station_name().is_some_and(|s| s.eq_ignore_ascii_case("OFF"));
            // play150 #236: the CUSTOM station sits between the last and the first retail station once a song is owned
            let songs150 = crate::mp3player180::custom_list().len(); // play180: the selected playlist
            let at150 = self.director.as_ref().map_or(0, |d| d.station().0);
            let was150 = self.custom150.take();
            if let Some(d) = self.director.as_mut().filter(|_| was150.is_none_or(|(_, fwd)| fwd != next)) {
                if next { d.next() } else { d.previous() }
                if super::audio33_on() { // audio33: skip the category-"Other" stations
                    for _ in 0..n { if d.tables().stations.get(d.station().0).is_some_and(|s| in_cycle(&s.name)) { break; } if next { d.next() } else { d.previous() } }
                }
                self.station = Some(d.station());
                let now = d.station().0;
                if was150.is_none() && songs150 > 0 && (if next { now <= at150 } else { now >= at150 }) { self.custom150 = Some((self.rng as usize % songs150, next)); }
            }
            self.stop(out, 0.08);
            self.tune_in();
            self.seek_next = true;
            let now_off = self.station_name().is_some_and(|s| s.eq_ignore_ascii_case("OFF"));
            foley = Some(if super::audio33_on() { // audio33: the car's own vehicles.xtbl RadioSwitch / RadioOnOff (to/from OFF)
                let (dial, onoff) = &self.a33.car_foley;
                let c = if was_off != now_off { onoff } else { dial };
                if c.is_empty() { if was_off != now_off { "SFX_RADIO_ONOFF_A".to_owned() } else { "SFX_RADIO_DIAL_A".to_owned() } } else { c.clone() }
            } else { "SFX_RADIO_DIAL_A".to_owned() });
            log::info!("audio14: radio: station -> {:?}", self.station_name());
            self.show33();
        }
        let off = self.station_name().is_some_and(|s| s.eq_ignore_ascii_case("OFF"));
        if off { self.stop(out, 0.08); self.status = "OFF".into(); return foley; }
        // current voice finished -> next playlist entry
        if let Some(v) = self.voice { if !out.is_active(v) { self.voice = None; self.playing = None; if let Some(c) = self.custom150.as_mut() { c.0 += 1; } else if let Some(d) = self.director.as_mut() { d.finish(); } } } // play150: custom list: next song
        // what the station is on now; skip events (commercials/news: GUESSED, not yet played) and missing cues
        let mut want: Option<(String, f32, f32, Option<(String, f32)>)> = None;
        let mut outro33: Option<(String, f32, f32)> = None; // audio33
        let a33 = super::audio33_on();
        if let Some((k, _)) = self.custom150 { // play150
            let list = crate::mp3player180::custom_list(); // play180
            if let Some(c) = (0..list.len()).map(|o| &list[(k + o) % list.len()]).find(|c| !self.failed.contains(*c)) {
                let vol = self.director.as_ref().and_then(|d| d.tables().music.iter().find(|m| m.tracks.iter().any(|t| t.cue().eq_ignore_ascii_case(c))).map(|m| m.volume)).unwrap_or(1.0);
                if self.playing.as_deref() != Some(c.as_str()) && !self.pending.contains(c) {
                    log::info!("music150: CUSTOM plays {c}");
                    self.a33.hud = Some((crate::music150::title(c).map_or(CUSTOM150.to_owned(), |t| format!("{CUSTOM150}: {t}")), Instant::now()));
                }
                want = Some((c.clone(), vol, 0.0, None));
            }
        } else { for _ in 0..8 {
            let Some(item) = self.director.as_mut().and_then(|d| d.update(dt)) else { break };
            if a33 { // audio33: news tosses need a posted news story (mission radio_post_event; none posted yet) -> skipped; DJ outro of SongOutro groups
                let kind = self.director.as_ref().and_then(|d| d.tables().groups.get(item.group.0).map(|g| g.kind.clone()));
                if matches!(kind, Some(super::radio::GroupKind::News { .. })) { if let Some(d) = self.director.as_mut() { d.finish(); } continue; }
                outro33 = None;
                if let Some(super::radio::GroupKind::SongOutro { outro, outro_offset, .. }) = kind {
                    let r = self.rand() as usize;
                    outro33 = self.director.as_ref().and_then(|d| d.tables().music_named(&outro)).filter(|s| !s.tracks.is_empty()).map(|s| (s.tracks[r % s.tracks.len()].cue().to_ascii_uppercase(), outro_offset.max(0.5), 0.5)); // ducking 0.5 = the SongOutro trailing Ducking in radio_groups.xtbl
                }
                if let Segment::Event { .. } = &item.segment {
                    match self.pick_commercial() {
                        Some((cue, vol)) if !self.failed.contains(&cue) => { want = Some((cue, vol, 0.0, None)); break; }
                        _ => { if let Some(d) = self.director.as_mut() { d.finish(); } continue; }
                    }
                }
            }
            match item.segment {
                Segment::Track { music, variation, ducking, intro, .. } => {
                    let r = self.director.as_ref().and_then(|d| d.tables().music_named(&music)).and_then(|set| set.tracks.get(variation).map(|t| (t.cue().to_ascii_uppercase(), set.volume)));
                    // the DJ intro: one of the intro set's variations, picked per song
                    let intro = intro.and_then(|(m, off)| { let r = self.rand() as usize; self.director.as_ref().and_then(|d| d.tables().music_named(&m)).and_then(|set| (!set.tracks.is_empty()).then(|| (set.tracks[r % set.tracks.len()].cue().to_ascii_uppercase(), off))) });
                    match r {
                        Some((cue, vol)) if !self.failed.contains(&cue) => { want = Some((cue, vol, ducking, intro)); break; }
                        _ => { if let Some(d) = self.director.as_mut() { d.finish(); } }
                    }
                }
                _ => { if let Some(d) = self.director.as_mut() { d.finish(); } }
            }
        } }
        let Some((cue, vol, ducking, intro)) = want else { self.status = "no track".into(); return foley; };
        if self.playing.as_deref() != Some(cue.as_str()) {
            self.stop(out, 0.08);
            self.request(&cue);
            if let Some((i, _)) = &intro { let i = i.clone(); self.request(&i); }
            if let Some((o, _, _)) = &outro33 { let o = o.clone(); self.request(&o); } // audio33
            // audio15: move the decoded song into the voice (was 2 full copies of a ~40 MB track on the main thread)
            if let Some(clip) = self.clips.remove(&cue) {
                let frames = clip.pcm.len() / 2;
                let rate = clip.sample_rate;
                let pcm = std::sync::Arc::try_unwrap(clip).map(|c| c.pcm).unwrap_or_else(|a| a.pcm.clone());
                let spec = VoiceSpec { pcm, sample_rate: rate, volume: vol.clamp(0.0, 2.0), pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
                if let Ok(id) = out.play_ex(spec, VoiceOpts { bus: Bus::Radio, min_dist: 0.0, max_dist: 0.0 }) {
                    // live radio: tuning in lands somewhere in the song (GUESSED 5..70 %), DJ/sweepers from the start
                    let seek = std::mem::take(&mut self.seek_next) && frames > 48_000 * 60;
                    let mut at_s = 0.0; // audio33
                    if seek {
                        let at = frames as u64 * (5 + self.rand() % 65) / 100;
                        out.seek(id, at as usize);
                        at_s = at as f32 / rate.max(1) as f32;
                    }
                    // DJ intro only when the song starts from its beginning
                    self.intro = if seek { None } else { intro.clone() };
                    self.song_t = if a33 { at_s } else { 0.0 };
                    self.a33.song_len = frames as f32 / rate.max(1) as f32;
                    self.a33.outro = if a33 { outro33.clone() } else { None };
                    self.song_gain = (vol.clamp(0.0, 2.0), ducking.clamp(0.0, 0.9));
                    self.voice = Some(id);
                    self.playing = Some(cue.clone());
                    log::info!("audio14: radio: {:?} plays {cue} vol {vol:.2}", self.station_name());
                    // the decoded track is in the voice now; keep only it (+ its DJ intro)
                    let keep = self.intro.as_ref().map(|i| i.0.clone());
                    let keep_o = self.a33.outro.as_ref().map(|o| o.0.clone()); // audio33
                    self.clips.retain(|k, _| *k == cue || Some(k) == keep.as_ref() || Some(k) == keep_o.as_ref());
                }
            }
        }
        // DJ intro: starts `offset` s into the song (GUESSED meaning of IntroSet/Offset), the song ducks under it
        if self.voice.is_some() {
            self.song_t += dt;
            if let Some((icue, off)) = self.intro.clone() {
                if self.song_t >= off {
                    if let Some(clip) = self.clips.remove(&icue) { // audio15: move, no copy
                        let rate = clip.sample_rate;
                        let pcm = std::sync::Arc::try_unwrap(clip).map(|c| c.pcm).unwrap_or_else(|a| a.pcm.clone());
                        let spec = VoiceSpec { pcm, sample_rate: rate, volume: self.song_gain.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
                        self.intro_voice = out.play_ex(spec, VoiceOpts { bus: Bus::Radio, min_dist: 0.0, max_dist: 0.0 }).ok();
                        if let Some(v) = self.voice { out.update(v, VoiceUpdate { volume: Some(self.song_gain.0 * (1.0 - self.song_gain.1)), ..Default::default() }); }
                        log::info!("audio14: radio: DJ intro {icue} at {:.1} s (song ducked {:.0} %)", self.song_t, self.song_gain.1 * 100.0);
                        self.intro = None;
                    } else if self.failed.contains(&icue) || self.song_t > off + 4.0 { self.intro = None; }
                }
            }
            // audio33: DJ outro `Offset` s before the song ends, song ducked by the group's trailing Ducking
            if let Some((ocue, off, duck)) = self.a33.outro.clone() {
                if self.a33.song_len - self.song_t <= off && self.intro_voice.is_none() {
                    if let Some(clip) = self.clips.remove(&ocue) {
                        let rate = clip.sample_rate;
                        let pcm = std::sync::Arc::try_unwrap(clip).map(|c| c.pcm).unwrap_or_else(|a| a.pcm.clone());
                        let spec = VoiceSpec { pcm, sample_rate: rate, volume: self.song_gain.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
                        self.a33.outro_voice = out.play_ex(spec, VoiceOpts { bus: Bus::Radio, min_dist: 0.0, max_dist: 0.0 }).ok();
                        if let Some(v) = self.voice { out.update(v, VoiceUpdate { volume: Some(self.song_gain.0 * (1.0 - duck)), ..Default::default() }); }
                        log::info!("audio33: radio: DJ outro {ocue} at {:.1}/{:.1} s (song ducked {:.0} %)", self.song_t, self.a33.song_len, duck * 100.0);
                        self.a33.outro = None;
                    } else if self.failed.contains(&ocue) || self.a33.song_len - self.song_t < 0.5 { self.a33.outro = None; }
                }
            }
            if let Some(iv) = self.intro_voice { if !out.is_active(iv) { self.intro_voice = None; if let Some(v) = self.voice { out.update(v, VoiceUpdate { volume: Some(self.song_gain.0), ..Default::default() }); } } }
        }
        self.status = format!("{} {}{}", self.station_name().unwrap_or_default(), self.playing.as_deref().unwrap_or("(loading)"), if self.intro_voice.is_some() || self.a33.outro_voice.is_some() { " +DJ" } else { "" });
        foley
    }
}

/// radio-loader thread: tables once, then one decoded cue per request. The
/// Music_* bank store is dropped after each cue (no 100s of MB kept around).
pub(super) fn loader(dir: PathBuf, rx: Receiver<String>, tx: Sender<Msg>) {
    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { return };
    match RadioTables::from_packs(&packs) {
        Ok(t) => { let _ = tx.send(Msg::Tables(Arc::new(t))); }
        Err(e) => { log::warn!("audio14: radio tables: {e}"); return; }
    }
    let mut index: HashMap<String, String> = HashMap::new();
    let names: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    for n in &names {
        let bank = n.trim_end_matches(".xsb").to_owned();
        if !bank.starts_with("Music") { continue; }
        let Ok(b) = packs.read(n) else { continue };
        let Ok(x) = sr_xact::SoundBank::parse(&b) else { continue };
        for c in x.list_cues() { index.entry(c.name.to_ascii_uppercase()).or_insert_with(|| bank.clone()); }
    }
    log::info!("audio14: radio-loader: {} music cues indexed", index.len());
    while let Ok(cue) = rx.recv() {
        let t = Instant::now();
        let clip = (|| {
            let bank = index.get(&cue)?.clone();
            let mut store = match crate::audio::load_bank(&packs, &bank) { Ok(s) => s, Err(e) => { log::warn!("audio14: radio bank {bank}: {e:#}"); return None; } };
            let real = store.cue_names(&bank).into_iter().find(|n| n.eq_ignore_ascii_case(&cue))?;
            match store.load_variant(&bank, &real, 0) { Ok(c) => Some(Arc::new(c)), Err(e) => { log::warn!("audio14: radio {bank}/{real}: {e}"); None } }
        })();
        if clip.is_none() { log::warn!("audio14: radio cue {cue} unavailable (bank {:?})", index.get(&cue)); }
        if tx.send(Msg::Clip(cue, clip, t.elapsed().as_secs_f32())).is_err() { return; }
    }
}
