// SPDX-License-Identifier: Apache-2.0
//! Software mixer on its own thread, writing to the WASAPI sink.
//! audio12: live per-voice control (volume / pitch / position / fades), buses
//! (sfx, music, radio, ambient, ui, voice), listener orientation for 3D pan,
//! retail-style min/max distance attenuation, smoothed gains, a soft limiter,
//! and global counters for logging.
use glam::Vec3;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const MIX_RATE: u32 = 48_000;
const BLOCK: usize = 480;

/// audio12: voices accepted by any mixer, voice-blocks mixed, blocks written.
pub static VOICES_STARTED: AtomicU64 = AtomicU64::new(0);
pub static VOICE_BLOCKS: AtomicU64 = AtomicU64::new(0);
pub static ACTIVE_VOICES: AtomicU64 = AtomicU64::new(0);
/// audio13: loudest output sample (0..32767, before the limiter) since the last `take_peak`.
pub static MIX_PEAK: AtomicU64 = AtomicU64::new(0);
/// audio13: read-and-reset the output peak (linear 0..1, pre-limiter; >1 = limited).
pub fn take_peak() -> f32 { MIX_PEAK.swap(0, Ordering::Relaxed) as f32 / 32767.0 }
/// audio14: loudest per-bus contribution (0..32767, sum of that bus's voices) since the last `take_bus_peaks`.
pub static BUS_PEAK: [AtomicU64; BUS_COUNT] = [const { AtomicU64::new(0) }; BUS_COUNT];
/// audio14: read-and-reset the per-bus peaks [sfx, music, radio, ambient, ui, voice] (linear 0..1).
pub fn take_bus_peaks() -> [f32; BUS_COUNT] { std::array::from_fn(|i| BUS_PEAK[i].swap(0, Ordering::Relaxed) as f32 / 32767.0) }
/// audio70: lowest limiter gain (x1000) since the last `take_limiter_min` (1000 = no gain reduction).
pub static LIMITER_MIN: AtomicU64 = AtomicU64::new(1000);
/// audio70: read-and-reset the lowest limiter gain (0..1; 1 = the limiter never engaged).
pub fn take_limiter_min() -> f32 { LIMITER_MIN.swap(1000, Ordering::Relaxed) as f32 / 1000.0 }

// main171 REPLAY171 (#309 replay v2): tap of the FINAL mix for the replay recorder, split in 3 stems
// (0 = sfx: Sfx + Ambient + Ui buses, 1 = voice: Voice bus, 2 = radio: Radio + Music buses), plus one cue event per
// voice started (bus, 3D position, volume, length). Off = one relaxed atomic load per 10 ms block.
pub const TAP_STEMS: usize = 3;
/// main171: one sound start seen by the mixer while the tap runs. `frame` = absolute mixer frame (see [`tap171_pos`]).
#[derive(Clone, Copy, Debug)]
pub struct TapCue { pub frame: u64, pub bus: u8, pub pos: Option<Vec3>, pub vol: f32, pub secs: f32, pub looped: bool }
struct TapBuf { max_frames: usize, base: Option<u64>, stems: [std::collections::VecDeque<i16>; TAP_STEMS], cues: std::collections::VecDeque<TapCue> }
static TAP_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static TAP: Mutex<Option<TapBuf>> = Mutex::new(None);
static MIXED: AtomicU64 = AtomicU64::new(0);
static TAP_RATE: AtomicU32 = AtomicU32::new(MIX_RATE);
/// main171: start (or restart, cleared) the tap; keeps the last `max_secs` seconds.
pub fn tap171_start(max_secs: f32) {
    let r = TAP_RATE.load(Ordering::Relaxed).max(8000) as f32;
    let max_frames = (max_secs.clamp(1.0, 900.0) * r) as usize;
    *TAP.lock().unwrap_or_else(|e| e.into_inner()) = Some(TapBuf { max_frames, base: None, stems: Default::default(), cues: Default::default() });
    TAP_ON.store(true, Ordering::Relaxed);
}
/// main171: stop the tap and free its buffers.
pub fn tap171_stop() { TAP_ON.store(false, Ordering::Relaxed); *TAP.lock().unwrap_or_else(|e| e.into_inner()) = None; }
/// main171: absolute mixer clock (frames mixed so far at the mix rate).
pub fn tap171_pos() -> u64 { MIXED.load(Ordering::Relaxed) }
/// main171: mix rate of the tap (Hz).
pub fn tap171_rate() -> u32 { TAP_RATE.load(Ordering::Relaxed).max(8000) }
/// main171: copy of the tapped stems between absolute frames [from, to) (missing parts = silence) and the cues in it.
pub fn tap171_take(from: u64, to: u64) -> Option<([Vec<i16>; TAP_STEMS], Vec<TapCue>)> {
    let g = TAP.lock().unwrap_or_else(|e| e.into_inner());
    let t = g.as_ref()?;
    let n = to.saturating_sub(from) as usize;
    let mut out: [Vec<i16>; TAP_STEMS] = std::array::from_fn(|_| vec![0i16; n * 2]);
    if let Some(base) = t.base {
        let have = t.stems[0].len() / 2;
        let a = from.max(base);
        let b = to.min(base + have as u64);
        if b > a {
            for (o, st) in out.iter_mut().zip(&t.stems) {
                let (s0, d0, len) = ((a - base) as usize * 2, (a - from) as usize * 2, (b - a) as usize * 2);
                for (k, v) in st.range(s0..s0 + len).enumerate() { o[d0 + k] = *v; }
            }
        }
    }
    let cues = t.cues.iter().filter(|c| c.frame >= from && c.frame < to).copied().collect();
    Some((out, cues))
}
/// audio70: distance curve. 0 = audio14 linear MinDist..MaxDist (old), 1 = X3DAudio default inverse-distance law
/// (amplitude MinDist/d past MinDist; docs: "default curve conforms to the inverse square law") with a fade to 0
/// over the last 25% before MaxDist (GUESSED taper so retail MaxDist still culls). Set by the SR2 mix (sr2_sfx61).
static CURVE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
pub fn set_distance_curve(mode: u8) { CURVE.store(mode, Ordering::Relaxed); }
pub fn distance_curve() -> u8 { CURVE.load(Ordering::Relaxed) }

#[derive(Clone, Copy, Debug)]
pub struct Listener {
    pub position: Vec3,
    /// audio12: listener right vector (pan axis). Zero = no panning by position.
    pub right: Vec3,
}
impl Default for Listener {
    fn default() -> Self { Self { position: Vec3::ZERO, right: Vec3::ZERO } }
}

#[derive(Clone, Debug)]
pub struct VoiceSpec {
    pub pcm: Vec<i16>, pub sample_rate: u32, pub volume: f32, pub pan: f32,
    pub position: Option<Vec3>, pub loop_start: usize, pub loop_end: Option<usize>, pub pitch: f32,
}

/// audio12: mixer buses (each has its own volume).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Bus { Sfx = 0, Music = 1, Radio = 2, Ambient = 3, Ui = 4, Voice = 5 }
pub const BUS_COUNT: usize = 6;

/// audio12: how a voice is placed. `min_dist`/`max_dist` in metres (retail foley
/// MinDist/MaxDist): full volume inside min, fading to silence at max.
#[derive(Clone, Copy, Debug)]
pub struct VoiceOpts { pub bus: Bus, pub min_dist: f32, pub max_dist: f32 }
impl Default for VoiceOpts { fn default() -> Self { Self { bus: Bus::Sfx, min_dist: 0.0, max_dist: 0.0 } } }

/// audio12: live update; `None` fields keep their value.
#[derive(Clone, Copy, Debug, Default)]
pub struct VoiceUpdate { pub volume: Option<f32>, pub pitch: Option<f32>, pub position: Option<Vec3> }

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)] pub struct VoiceId(u64);
#[derive(Clone, Copy, Debug)] pub struct AudioOutputConfig { pub voices: usize, pub master_volume: f32 }
impl Default for AudioOutputConfig { fn default() -> Self { Self { voices: 64, master_volume: 1.0 } } }

enum Command {
    Play(VoiceId, VoiceSpec, VoiceOpts, u32 /* audio70: group */), Stop(VoiceId), Update(VoiceId, VoiceUpdate), Fade(VoiceId, f32),
    Listener(Listener), Volume(f32), BusVolume(Bus, f32),
    Seek(VoiceId, usize), // audio14
    Pause(VoiceId, bool), // play180
    GroupGain(u32, f32), // audio70
}
struct Voice { spec: VoiceSpec, opts: VoiceOpts, cursor: f64, gains: Option<(f32, f32)>, fade: Option<f32>, fade_gain: f32, group: u32, paused: bool /* play180 */ }
/// audio13: a handle to the ONE shared mixer + WASAPI stream of the process. Every
/// `AudioOutput::start` returns a new handle onto it (cutscene stems, game sfx, music,
/// radio, tests): voices of all handles mix into one device stream. Dropping a handle
/// stops (with a short fade) only the voices it started.
pub struct AudioOutput { tx: Sender<Command>, active: Arc<Mutex<HashSet<u64>>>, frames: Arc<AtomicU64>, rate: Arc<AtomicU32>, owned: Vec<VoiceId>, group: u32 }
/// audio70: every handle is its own voice group (for `set_world_gain`).
static NEXT_GROUP: AtomicU32 = AtomicU32::new(1);

/// audio13: the shared mixer (started on first use, lives for the process).
struct Shared { tx: Sender<Command>, active: Arc<Mutex<HashSet<u64>>>, frames: Arc<AtomicU64>, rate: Arc<AtomicU32>, _join: Option<JoinHandle<()>> }
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static NEXT_VOICE: AtomicU64 = AtomicU64::new(1);

/// Retail-like distance gain: 1 inside `min`, then (min/d) rolloff shaped to
/// reach 0 at `max` (GUESSED curve; MinDist/MaxDist values are retail).
pub fn distance_gain(d: f32, min: f32, max: f32) -> f32 {
    if max <= 0.0 { return 1.0 / (1.0 + d * 0.04); }
    let min = min.max(0.5).min(max * 0.95);
    if d <= min { return 1.0; }
    if d >= max { return 0.0; }
    if CURVE.load(Ordering::Relaxed) == 1 { // audio70: inverse distance + taper
        let taper = ((max - d) / (max * 0.25)).clamp(0.0, 1.0);
        return (min / d) * taper;
    }
    // audio14: linear amplitude from MinDist to 0 at MaxDist (s14-audio_mix: retail RPC points not decoded,
    // linear is XACT's default distance curve shape; GUESSED). Old: sqrt(min/d) * (1 - t^2).
    let t = (d - min) / (max - min);
    (1.0 - t).clamp(0.0, 1.0)
}

fn gains(spec: &VoiceSpec, opts: &VoiceOpts, listener: &Listener, master: f32, bus: f32) -> (f32, f32) {
    let mut gain = spec.volume.clamp(0.0, 4.0) * master.clamp(0.0, 2.0) * bus;
    let mut pan = spec.pan;
    if let Some(p) = spec.position {
        let d = p - listener.position;
        let dist = d.length();
        gain *= distance_gain(dist, opts.min_dist, opts.max_dist);
        if listener.right != Vec3::ZERO && dist > 0.3 {
            // partial pan (retail 3D sounds never go fully one-sided; GUESSED 0.8)
            pan = (pan + d.dot(listener.right) / dist * 0.8).clamp(-1.0, 1.0);
        }
    }
    let pan = pan.clamp(-1.0, 1.0);
    (gain * (1.0 - pan).sqrt() * 0.70710677, gain * (1.0 + pan).sqrt() * 0.70710677)
}

pub fn mix_offline(voices: &[VoiceSpec], frames: usize, listener: Listener, master: f32) -> Vec<i16> {
    let mut acc = vec![0f32; frames.saturating_mul(2)];
    for v in voices {
        if v.sample_rate == 0 || v.pcm.len() < 2 || v.pcm.len() % 2 != 0 { continue; }
        let g = gains(v, &VoiceOpts::default(), &listener, master, 1.0);
        let mut at = 0.0;
        mix_into(&mut acc, v, &mut at, g, g, MIX_RATE);
    }
    acc.iter().map(|s| (s.clamp(-32768.0, 32767.0)) as i16).collect()
}

/// Mixes `frames = acc.len()/2` frames of `v` from `at`, ramping gains g0 -> g1. Returns false at the end.
fn mix_into(acc: &mut [f32], v: &VoiceSpec, at: &mut f64, g0: (f32, f32), g1: (f32, f32), out_rate: u32) -> bool {
    let frames = acc.len() / 2;
    let total = v.pcm.len() / 2;
    if total == 0 { return false; }
    let step = v.sample_rate as f64 / out_rate as f64 * v.pitch.max(0.001) as f64;
    let inv = 1.0 / frames.max(1) as f32;
    for f in 0..frames {
        if let Some(end) = v.loop_end {
            let end = end.min(total);
            if end > v.loop_start + 1 && *at >= end as f64 { *at = v.loop_start as f64 + (*at - end as f64) % (end - v.loop_start) as f64; }
        }
        let i = *at as usize;
        if i >= total { return false; }
        let j = if i + 1 < total { i + 1 } else if v.loop_end.is_some() { v.loop_start.min(total - 1) } else { i };
        let q = (*at - i as f64) as f32;
        let l = v.pcm[i * 2] as f32 * (1.0 - q) + v.pcm[j * 2] as f32 * q;
        let r = v.pcm[i * 2 + 1] as f32 * (1.0 - q) + v.pcm[j * 2 + 1] as f32 * q;
        let k = f as f32 * inv;
        acc[f * 2] += l * (g0.0 + (g1.0 - g0.0) * k);
        acc[f * 2 + 1] += r * (g0.1 + (g1.1 - g0.1) * k);
        *at += step;
    }
    true
}

impl AudioOutput {
    /// audio13: handle onto the shared mixer (the first call starts it with
    /// max(config.voices, 128) voices and config.master_volume).
    pub fn start(config: AudioOutputConfig) -> Self {
        let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
        let sh = g.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let active = Arc::new(Mutex::new(HashSet::new()));
            let frames = Arc::new(AtomicU64::new(0));
            let rate = Arc::new(AtomicU32::new(0));
            let (a2, f2, r2) = (active.clone(), frames.clone(), rate.clone());
            let cfg = AudioOutputConfig { voices: config.voices.max(128), ..config };
            let join = thread::Builder::new().name("stilwater-audio".into()).spawn(move || run(rx, cfg, a2, f2, r2)).ok();
            Shared { tx, active, frames, rate, _join: join }
        });
        Self { tx: sh.tx.clone(), active: sh.active.clone(), frames: sh.frames.clone(), rate: sh.rate.clone(), owned: Vec::new(), group: NEXT_GROUP.fetch_add(1, Ordering::Relaxed) }
    }
    /// audio13: frames this output's device stream has consumed (per output, NOT the
    /// process-global wasapi counter; counts the silent sink too). With `device_rate`
    /// it is a device clock.
    pub fn frames_written(&self) -> u64 { self.frames.load(Ordering::Relaxed) }
    /// audio13: mix/device rate in Hz (0 until the device is open).
    pub fn device_rate(&self) -> u32 { self.rate.load(Ordering::Relaxed) }
    /// audio13: 2D voice on Bus::Voice (cutscene stems / tests; never stolen, not scaled by the sfx volume).
    pub fn play(&mut self, spec: VoiceSpec) -> Result<VoiceId, &'static str> { self.play_ex(spec, VoiceOpts { bus: Bus::Voice, ..VoiceOpts::default() }) }
    /// audio12: play on a bus with a distance curve.
    pub fn play_ex(&mut self, spec: VoiceSpec, opts: VoiceOpts) -> Result<VoiceId, &'static str> {
        if spec.sample_rate == 0 || spec.pcm.is_empty() || spec.pcm.len() % 2 != 0 { return Err("PCM must be non-empty stereo"); }
        if !spec.volume.is_finite() || !spec.pan.is_finite() || !spec.pitch.is_finite() || spec.pitch <= 0.0 { return Err("invalid voice controls"); }
        let id = VoiceId(NEXT_VOICE.fetch_add(1, Ordering::Relaxed)); // audio13: ids unique across handles
        if let Ok(mut a) = self.active.lock() {
            a.insert(id.0);
            if self.owned.len() > 256 { self.owned.retain(|v| a.contains(&v.0)); }
        }
        self.owned.push(id);
        self.tx.send(Command::Play(id, spec, opts, self.group)).map_err(|_| "audio thread stopped")?; Ok(id)
    }
    pub fn stop(&self, id: VoiceId) { let _ = self.tx.send(Command::Stop(id)); }
    /// audio12: change a playing voice (smoothed over one block).
    pub fn update(&self, id: VoiceId, u: VoiceUpdate) { let _ = self.tx.send(Command::Update(id, u)); }
    /// audio12: fade a voice to silence over `secs`, then stop it.
    pub fn fade_out(&self, id: VoiceId, secs: f32) { let _ = self.tx.send(Command::Fade(id, secs.max(0.01))); }
    /// audio14: jump a playing voice to source frame `frame` (e.g. tune into a radio song mid-way).
    pub fn seek(&self, id: VoiceId, frame: usize) { let _ = self.tx.send(Command::Seek(id, frame)); }
    /// audio12: still playing (not ended / stopped)?
    pub fn is_active(&self, id: VoiceId) -> bool { self.active.lock().map(|a| a.contains(&id.0)).unwrap_or(false) }
    /// play180: hold / release a voice (it keeps its place; `is_active` stays true).
    pub fn pause(&self, id: VoiceId, paused: bool) { let _ = self.tx.send(Command::Pause(id, paused)); }
    pub fn set_listener(&self, listener: Listener) { let _ = self.tx.send(Command::Listener(listener)); }
    pub fn set_master_volume(&self, volume: f32) { let _ = self.tx.send(Command::Volume(volume.max(0.0))); }
    pub fn set_bus_volume(&self, bus: Bus, volume: f32) { let _ = self.tx.send(Command::BusVolume(bus, volume.clamp(0.0, 2.0))); }
    /// audio70: gain of THIS handle's world voices (every bus except Ui / Music), live and future ones. Mutes one
    /// module (e.g. the frozen SR1 menu world under SR2) without touching the process-wide bus volumes.
    pub fn set_world_gain(&self, gain: f32) { let _ = self.tx.send(Command::GroupGain(self.group, gain.clamp(0.0, 2.0))); }
}
// audio13: dropping a handle only stops its own voices; the shared mixer keeps running.
impl Drop for AudioOutput {
    fn drop(&mut self) {
        let live: Vec<VoiceId> = self.active.lock().map(|a| self.owned.iter().copied().filter(|v| a.contains(&v.0)).collect()).unwrap_or_default();
        for v in live { let _ = self.tx.send(Command::Fade(v, 0.02)); }
    }
}

fn run(rx: Receiver<Command>, config: AudioOutputConfig, active: Arc<Mutex<HashSet<u64>>>, frames: Arc<AtomicU64>, rate_out: Arc<AtomicU32>) {
    let mut voices: HashMap<VoiceId, Voice> = HashMap::new();
    let mut listener = Listener::default();
    let mut master = config.master_volume.clamp(0.0, 2.0);
    let mut bus = [1.0f32; BUS_COUNT];
    let mut groups: HashMap<u32, f32> = HashMap::new(); // audio70: per-handle world gain
    let mut sink = crate::wasapi::WasapiSink::open(MIX_RATE);
    let out_rate = sink.rate.max(8000); // verify9: mix at the device rate
    rate_out.store(out_rate, Ordering::Relaxed); // audio13
    TAP_RATE.store(out_rate, Ordering::Relaxed); // main171
    let mut limiter = 1.0f32;
    let mut acc = vec![0f32; BLOCK * 2];
    let mut bus_acc = vec![vec![0f32; BLOCK * 2]; BUS_COUNT]; // audio14: per-bus sums for BUS_PEAK
    // amb19: STILWATER_AUDIO_WAV=<file.wav>[,start_s[,secs]] = record the final mix once (diag; default 15 s in, 10 s long)
    let mut rec: Option<(String, u64, u64, Vec<i16>)> = std::env::var("STILWATER_AUDIO_WAV").ok().filter(|v| !v.is_empty()).map(|v| {
        let mut it = v.split(',');
        let path = it.next().unwrap_or("mix.wav").to_owned();
        let start: f64 = it.next().and_then(|x| x.trim().parse().ok()).unwrap_or(15.0);
        let secs: f64 = it.next().and_then(|x| x.trim().parse().ok()).unwrap_or(10.0);
        (path, (start * out_rate as f64) as u64, (secs * out_rate as f64) as u64, Vec::new())
    });
    let mut mixed: u64 = 0;
    let mut rec_flushed: usize = 0; // sound62
    loop {
        loop {
            match rx.try_recv() {
                Ok(Command::Play(id, spec, opts, group)) => {
                    if voices.len() >= config.voices {
                        // audio12: steal the quietest non-looping voice
                        let victim = voices.iter().filter(|(_, v)| v.spec.loop_end.is_none() && v.opts.bus != Bus::Voice && v.opts.bus != Bus::Music).min_by(|a, b| a.1.spec.volume.total_cmp(&b.1.spec.volume)).map(|(k, _)| *k);
                        match victim { Some(k) => { voices.remove(&k); if let Ok(mut a) = active.lock() { a.remove(&k.0); } } None => { if let Ok(mut a) = active.lock() { a.remove(&id.0); } continue; } }
                    }
                    VOICES_STARTED.fetch_add(1, Ordering::Relaxed);
                    if TAP_ON.load(Ordering::Relaxed) && let Some(t) = TAP.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { // main171 REPLAY171: cue event
                        let secs = (spec.pcm.len() / 2) as f32 / spec.sample_rate.max(1) as f32 / spec.pitch.max(0.01);
                        t.cues.push_back(TapCue { frame: mixed, bus: opts.bus as u8, pos: spec.position, vol: spec.volume, secs, looped: spec.loop_end.is_some() });
                    }
                    voices.insert(id, Voice { spec, opts, cursor: 0.0, gains: None, fade: None, fade_gain: 1.0, group, paused: false });
                }
                // audio13: stop = one-block (10 ms) ramp to silence, no click
                Ok(Command::Stop(id)) => if let Some(v) = voices.get_mut(&id) { v.fade = Some(1.0); },
                Ok(Command::Update(id, u)) => if let Some(v) = voices.get_mut(&id) {
                    if let Some(x) = u.volume.filter(|x| x.is_finite()) { v.spec.volume = x.max(0.0); }
                    if let Some(x) = u.pitch.filter(|x| x.is_finite() && *x > 0.0) { v.spec.pitch = x; }
                    if let Some(p) = u.position.filter(|p| p.is_finite()) { v.spec.position = Some(p); }
                },
                Ok(Command::Fade(id, secs)) => if let Some(v) = voices.get_mut(&id) { v.fade = Some(BLOCK as f32 / out_rate as f32 / secs); },
                Ok(Command::Seek(id, f)) => if let Some(v) = voices.get_mut(&id) { v.cursor = f.min(v.spec.pcm.len() / 2) as f64; }, // audio14
                Ok(Command::Pause(id, p)) => if let Some(v) = voices.get_mut(&id) { v.paused = p; }, // play180
                Ok(Command::Listener(v)) => listener = v,
                Ok(Command::Volume(v)) => master = v.clamp(0.0, 2.0),
                Ok(Command::BusVolume(b, v)) => bus[b as usize] = v,
                Ok(Command::GroupGain(g, v)) => { if (v - 1.0).abs() < 1e-4 { groups.remove(&g); } else { groups.insert(g, v); } } // audio70
                Err(TryRecvError::Disconnected) => { sink.close(); return; }
                Err(TryRecvError::Empty) => break,
            }
        }
        acc.iter_mut().for_each(|s| *s = 0.0);
        for b in &mut bus_acc { b.iter_mut().for_each(|s| *s = 0.0); }
        let mut ended = Vec::new();
        for (id, v) in &mut voices {
            // audio13: the last fade block ramps to 0 instead of cutting (no pop)
            let mut last = false;
            if let Some(rate) = v.fade { v.fade_gain -= rate; if v.fade_gain <= 0.0 { v.fade_gain = 0.0; last = true; } }
            let wg = if matches!(v.opts.bus, Bus::Ui | Bus::Music) { 1.0 } else { groups.get(&v.group).copied().unwrap_or(1.0) }; // audio70
            let g = gains(&v.spec, &v.opts, &listener, master, bus[v.opts.bus as usize] * wg);
            // play180: a paused voice ramps to silence over one block, then its cursor stands still
            if v.paused && !last && v.gains == Some((0.0, 0.0)) { continue; }
            let g1 = if v.paused { (0.0, 0.0) } else { (g.0 * v.fade_gain, g.1 * v.fade_gain) };
            let g0 = v.gains.unwrap_or(g1);
            v.gains = Some(g1);
            if !mix_into(&mut bus_acc[v.opts.bus as usize], &v.spec, &mut v.cursor, g0, g1, out_rate) || last { ended.push(*id); } // audio14: per bus
            VOICE_BLOCKS.fetch_add(1, Ordering::Relaxed);
        }
        if !ended.is_empty() {
            if let Ok(mut a) = active.lock() { for id in &ended { a.remove(&id.0); } }
            for id in ended { voices.remove(&id); }
        }
        ACTIVE_VOICES.store(voices.len() as u64, Ordering::Relaxed);
        for (b, ba) in bus_acc.iter().enumerate() { // audio14: bus peaks + final sum
            let mut pk = 0f32;
            for (a, s) in acc.iter_mut().zip(ba) { *a += *s; pk = pk.max(s.abs()); }
            BUS_PEAK[b].fetch_max(pk as u64, Ordering::Relaxed);
        }
        // audio12: block soft limiter (fast attack, slow release)
        let peak = acc.iter().fold(0f32, |m, s| m.max(s.abs())) / 32767.0;
        MIX_PEAK.fetch_max((peak * 32767.0) as u64, Ordering::Relaxed); // audio13
        let want = if peak * limiter > 0.95 { 0.95 / peak.max(1e-6) } else { (limiter * 1.002).min(1.0) };
        let mut lim0 = limiter; limiter = want.min(1.0);
        if limiter < lim0 { lim0 = limiter; } // audio70: instant attack (the old ramp let the block's first samples hard-clip)
        LIMITER_MIN.fetch_min((limiter * 1000.0) as u64, Ordering::Relaxed);
        let mut block = vec![0i16; BLOCK * 2];
        let inv = 1.0 / BLOCK as f32;
        for f in 0..BLOCK {
            let g = lim0 + (limiter - lim0) * f as f32 * inv;
            block[f * 2] = (acc[f * 2] * g).clamp(-32768.0, 32767.0) as i16;
            block[f * 2 + 1] = (acc[f * 2 + 1] * g).clamp(-32768.0, 32767.0) as i16;
        }
        if TAP_ON.load(Ordering::Relaxed) && let Some(t) = TAP.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { // main171 REPLAY171: stems of this block
            if t.base.is_none() { t.base = Some(mixed); }
            const MAP: [usize; BUS_COUNT] = [0, 2, 2, 0, 0, 1]; // bus -> stem (Sfx, Music, Radio, Ambient, Ui, Voice)
            let mut st = [[0f32; BLOCK * 2]; TAP_STEMS];
            for (b, ba) in bus_acc.iter().enumerate() { for (o, v) in st[MAP[b]].iter_mut().zip(ba) { *o += *v; } }
            for (q, buf) in st.iter().zip(t.stems.iter_mut()) { buf.extend(q.iter().map(|v| (v * limiter).clamp(-32768.0, 32767.0) as i16)); }
            let over = (t.stems[0].len() / 2).saturating_sub(t.max_frames);
            if over > 0 {
                for buf in t.stems.iter_mut() { buf.drain(..over * 2); }
                if let Some(b) = t.base.as_mut() { *b += over as u64; }
                let b0 = t.base.unwrap_or(0);
                while t.cues.front().is_some_and(|c| c.frame < b0) { t.cues.pop_front(); }
            }
        }
        sink.write(&block); // verify9: write blocks until the device has room (paces the loop)
        mixed += BLOCK as u64; // amb19: WAV capture
        MIXED.store(mixed, Ordering::Relaxed); // main171
        if let Some((path, start, len, buf)) = rec.as_mut() {
            if mixed > *start { buf.extend_from_slice(&block); }
            // sound62: flush every ~1 s (header patched each time) so the WAV exists even if the game exits before the window ends
            let done = buf.len() as u64 >= *len * 2;
            if done || buf.len() - rec_flushed >= out_rate as usize * 2 {
                let r = append_wav(path, &buf[rec_flushed..], rec_flushed == 0, buf.len(), out_rate); rec_flushed = buf.len();
                if done || r.is_err() { eprintln!("amb19: mix WAV {path} ({} frames @ {out_rate}) {r:?}", buf.len() / 2); rec = None; }
            }
        }
        frames.fetch_add(BLOCK as u64, Ordering::Relaxed); // audio13: per-output device clock
    }
}

/// sound62: incremental WAV capture - create (with header) or append samples, then patch RIFF/data sizes for `total` samples.
fn append_wav(path: &str, pcm: &[i16], create: bool, total: usize, rate: u32) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    if create { write_wav(path, pcm, rate)?; return Ok(()); }
    let mut f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    f.seek(SeekFrom::End(0))?;
    let mut b = Vec::with_capacity(pcm.len() * 2);
    for s in pcm { b.extend_from_slice(&s.to_le_bytes()); }
    f.write_all(&b)?;
    let data = (total * 2) as u32;
    f.seek(SeekFrom::Start(4))?; f.write_all(&(36 + data).to_le_bytes())?;
    f.seek(SeekFrom::Start(40))?; f.write_all(&data.to_le_bytes())?;
    Ok(())
}

/// amb19: 16-bit stereo PCM WAV writer for the mix capture.
fn write_wav(path: &str, pcm: &[i16], rate: u32) -> std::io::Result<()> {
    let data = (pcm.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data as usize);
    b.extend_from_slice(b"RIFF"); b.extend_from_slice(&(36 + data).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes()); b.extend_from_slice(&(rate * 4).to_le_bytes()); b.extend_from_slice(&4u16.to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data"); b.extend_from_slice(&data.to_le_bytes());
    for s in pcm { b.extend_from_slice(&s.to_le_bytes()); }
    std::fs::write(path, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn offline_mix_and_pan() { let v = VoiceSpec { pcm: vec![1000, 1000, 1000, 1000], sample_rate: MIX_RATE, volume: 1.0, pan: -1.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 }; let out = mix_offline(&[v], 1, Listener::default(), 1.0); assert!(out[0] > 0 && out[1] == 0); }
    #[test] fn resampling_changes_frame_count() { let v = VoiceSpec { pcm: vec![1; 20], sample_rate: 24_000, volume: 1.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 }; assert_eq!(mix_offline(&[v], 20, Listener::default(), 1.0).len(), 40); }
    #[test] fn main171_tap_take_silence_outside() { tap171_start(2.0); if let Some(t) = TAP.lock().unwrap().as_mut() { t.base = Some(100); for st in t.stems.iter_mut() { st.extend([5i16, 5, 6, 6]); } } let (o, _) = tap171_take(99, 103).unwrap(); assert_eq!(o[0], vec![0, 0, 5, 5, 6, 6, 0, 0]); tap171_stop(); }
    #[test] fn distance_curve() { assert_eq!(distance_gain(0.5, 1.0, 20.0), 1.0); assert_eq!(distance_gain(25.0, 1.0, 20.0), 0.0); let m = distance_gain(10.0, 1.0, 20.0); assert!(m > 0.0 && m < 1.0); }
}
