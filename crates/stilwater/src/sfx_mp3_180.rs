// SPDX-License-Identifier: Apache-2.0
//! play180: the voices of the SR1 audio player (nested in sfx.rs): the current track + the editor's preview, on Bus::Music.
//! Tracks are decoded by a radio-loader thread of its own (started with the first track). 1 s fade before a preview VERIFIED.

use super::sfx_radio::{Msg, loader};
use crate::mp3player180::{self as mp3, St};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use stilwater_audio::{AudioOutput, Bus, SoundClip, VoiceId, VoiceOpts, VoiceSpec, VoiceUpdate};

#[derive(Default)]
struct Slot { cue: String, voice: Option<VoiceId>, held: bool, vol: f32 }

pub struct Mp3Rt {
    dir: Option<PathBuf>,
    tx: Option<Sender<String>>,
    rx: Option<Receiver<Msg>>,
    vols: HashMap<String, f32>,
    clips: HashMap<String, Arc<SoundClip>>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    main: Slot,
    serial: u32,
    pre: Slot,
    /// Highlighted track + how long it has been highlighted.
    want_pre: (String, f32),
    /// Gain of the main voice (ramped around a preview).
    gain: f32,
}

impl Mp3Rt {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir, tx: None, rx: None, vols: HashMap::new(), clips: HashMap::new(), pending: HashSet::new(), failed: HashSet::new(), main: Slot::default(), serial: 0, pre: Slot::default(), want_pre: Default::default(), gain: 1.0 }
    }
    fn request(&mut self, cue: &str) {
        if self.clips.contains_key(cue) || self.pending.contains(cue) || self.failed.contains(cue) { return; }
        if self.tx.is_none() && let Some(dir) = self.dir.take() {
            let (tx, req) = channel::<String>();
            let (res, rx) = channel::<Msg>();
            if std::thread::Builder::new().name("mp3-loader".into()).spawn(move || loader(dir, req, res)).is_ok() { (self.tx, self.rx) = (Some(tx), Some(rx)); }
        }
        match &self.tx {
            Some(tx) if tx.send(cue.to_owned()).is_ok() => { self.pending.insert(cue.to_owned()); }
            _ => { self.failed.insert(cue.to_owned()); }
        }
    }
    fn begin(&mut self, out: &mut AudioOutput, cue: &str, gain: f32) -> Option<Slot> {
        let clip = self.clips.remove(cue)?;
        let vol = self.vols.get(cue).copied().unwrap_or(1.0).clamp(0.0, 2.0);
        let rate = clip.sample_rate;
        let pcm = Arc::try_unwrap(clip).map(|c| c.pcm).unwrap_or_else(|a| a.pcm.clone());
        let secs = pcm.len() as f32 / 2.0 / rate.max(1) as f32;
        let spec = VoiceSpec { pcm, sample_rate: rate, volume: vol * gain, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
        let id = out.play_ex(spec, VoiceOpts { bus: Bus::Music, min_dist: 0.0, max_dist: 0.0 }).ok()?;
        log::info!("play180: voice {id:?} plays {cue} ({secs:.0} s, volume {vol:.2})");
        Some(Slot { cue: cue.to_owned(), voice: Some(id), held: false, vol })
    }
    /// The main voice exists and is not held (= the player is heard).
    #[cfg(test)]
    pub fn sounding(&self) -> bool { self.main.voice.is_some() && !self.main.held }

    /// One frame. `hold` = the car radio is on / a cutscene runs (retail pause counter); `kill` = no game is running.
    pub fn frame(&mut self, out: &mut AudioOutput, dt: f32, hold: bool, kill: bool) {
        while let Some(m) = self.rx.as_ref().and_then(|r| r.try_recv().ok()) {
            match m {
                Msg::Tables(t) => for s in &t.music { for c in &s.tracks { self.vols.entry(c.cue().to_ascii_uppercase()).or_insert(s.volume); } },
                Msg::Clip(k, c, secs) => { self.pending.remove(&k); match c { Some(c) => { log::info!("play180: {k} decoded in {secs:.2} s"); self.clips.insert(k, c); } None => { self.failed.insert(k); } } }
            }
        }
        if kill { mp3::with(|p| { p.preview = None; if p.st != St::Stopped { p.stop(); } }); }
        let (st, serial, cue, next, preview) = mp3::with(|p| (p.st, p.serial, p.track().unwrap_or("").to_owned(), p.upcoming().unwrap_or("").to_owned(), p.preview.clone()));
        // --- editor preview: the current music fades out for 1 s, then the highlighted track plays
        let pv = preview.unwrap_or_default();
        if pv != self.want_pre.0 {
            if let Some(v) = self.pre.voice.take() { out.fade_out(v, 0.15); }
            if !pv.is_empty() { self.request(&pv); }
            self.want_pre = (pv, 0.0);
        } else { self.want_pre.1 += dt; }
        let previewing = !self.want_pre.0.is_empty();
        if previewing && self.want_pre.1 >= 1.0 && self.pre.voice.is_none() && self.pre.cue != self.want_pre.0 {
            let c = self.want_pre.0.clone();
            if let Some(s) = self.begin(out, &c, 1.0) { self.pre = s; }
        }
        if let Some(v) = self.pre.voice && !out.is_active(v) { self.pre.voice = None; } // played to its end: silence until another track is highlighted
        if self.pre.voice.is_none() && self.pre.cue != self.want_pre.0 { self.pre.cue.clear(); }
        // --- the player
        if st == St::Stopped || serial != self.serial {
            if let Some(v) = self.main.voice.take() { out.fade_out(v, 0.08); }
            self.main = Slot::default();
            self.serial = serial;
        }
        if st != St::Stopped && !cue.is_empty() {
            if let Some(v) = self.main.voice && !out.is_active(v) {
                self.main = Slot::default();
                log::info!("play180: {cue} ended");
                return mp3::with(|p| p.next(true));
            }
            if self.main.voice.is_none() {
                if self.failed.contains(&cue) { log::info!("play180: {cue} cannot be played"); return mp3::with(|p| p.failed()); }
                self.request(&cue);
                self.gain = if previewing { 0.0 } else { 1.0 };
                if let Some(s) = self.begin(out, &cue, self.gain) { self.main = s; mp3::with(|p| p.started()); if !next.is_empty() { self.request(&next); } }
            }
        }
        if let Some(v) = self.main.voice {
            let to = if previewing { 0.0 } else { 1.0 };
            let g = if self.gain < to { (self.gain + dt / 0.3).min(to) } else { (self.gain - dt).max(to) };
            if g != self.gain { self.gain = g; out.update(v, VoiceUpdate { volume: Some(self.main.vol * g), ..Default::default() }); }
            let held = hold || st == St::Paused || (previewing && self.gain <= 0.0);
            if held != self.main.held { self.main.held = held; out.pause(v, held); log::info!("play180: {} {}", self.main.cue, if held { "held" } else { "goes on" }); }
        }
        self.clips.retain(|k, _| *k == cue || *k == next || *k == self.want_pre.0); // a decoded track is ~40 MB
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Real songs through the real mixer: play, pause, next, preview, end of track. The bus is set to 1 % (nearly silent).
    #[test]
    fn mp3_180_plays_real_tracks() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let _g = mp3::TEST.lock().unwrap_or_else(|e| e.into_inner());
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        let mut out = AudioOutput::start(stilwater_audio::AudioOutputConfig { voices: 8, master_volume: 1.0 });
        out.set_bus_volume(Bus::Music, 0.01);
        let mut rt = Mp3Rt::new(Some(dir.into()));
        mp3::with(|p| { *p = mp3::Player::new(); p.lists[0].tracks = vec!["THEALCHEMIST_BANGERS".into(), "RATT_BACKFORMORE".into()]; p.play_pause(); });
        let run = |rt: &mut Mp3Rt, out: &mut AudioOutput, max: f32, done: &dyn Fn(&Mp3Rt) -> bool| {
            let t = Instant::now();
            while t.elapsed().as_secs_f32() < max { rt.frame(out, 0.02, false, false); if done(rt) { return true; } std::thread::sleep(Duration::from_millis(20)); }
            false
        };
        assert!(run(&mut rt, &mut out, 60.0, &|r| r.sounding() && r.main.cue == "THEALCHEMIST_BANGERS"), "first track plays");
        let v = rt.main.voice.unwrap();
        mp3::with(|p| p.play_pause());
        rt.frame(&mut out, 0.02, false, false);
        assert!(!rt.sounding() && out.is_active(v), "paused, voice kept");
        mp3::with(|p| p.play_pause());
        rt.frame(&mut out, 0.02, false, false);
        assert!(rt.sounding() && rt.main.voice == Some(v), "same voice goes on");
        rt.frame(&mut out, 0.02, true, false);
        assert!(!rt.sounding(), "held by the radio / a cutscene");
        // preview of the other track in the editor, then back
        mp3::with(|p| p.preview = Some("RATT_BACKFORMORE".into()));
        assert!(run(&mut rt, &mut out, 60.0, &|r| r.pre.voice.is_some()), "preview plays");
        assert!(!rt.sounding() && rt.gain == 0.0);
        mp3::with(|p| p.preview = None);
        rt.frame(&mut out, 0.02, false, false);
        assert!(rt.pre.voice.is_none() && rt.sounding() && rt.main.voice == Some(v), "music restored");
        // end of the track -> the next one
        out.seek(v, usize::MAX);
        assert!(run(&mut rt, &mut out, 60.0, &|r| r.sounding() && r.main.cue == "RATT_BACKFORMORE"), "automatic next");
        mp3::with(|p| p.stop());
        rt.frame(&mut out, 0.02, false, false);
        assert!(rt.main.voice.is_none());
        mp3::with(|p| *p = mp3::Player::new());
    }
}
