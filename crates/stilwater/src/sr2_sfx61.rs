// SPDX-License-Identifier: Apache-2.0
//! sound61: Saints Row 2 mission audio in SR2 mode (USER s61: "there's no sound" in tss01).
//!
//! Retail data (VERIFIED, docs/agent_notes/sound61.md): SR2 PC sfx + voice = XACT `WBND` banks (audio.vpp_pc
//! Movement / Animation / Other InMemory / Other Streaming / Weapons / Ambients, music3/4 SR2_VOC_*), waves mostly
//! XACT ADPCM (tag 2, sr_xact::msadpcm) or xWMA (tag 3); names = meshes.vpp_pc audio_boot.idx_map /
//! audio_level.idx_map CUE indices -> `<bank>.xsb` (sr_xact::sr2xsb) -> wave variations + loop flag.
//! What plays: script voice lines (audio_play_for_character_do: real wave, real duration -> subtitle time, lips,
//! blocking waits), foley cues (audio_play_do / _for_navpoint / _for_character / emitters: alarms, prisoners,
//! bullhorn; looping when the xsb PlayWave loop count is set), player footsteps / landing, melee swing / hit /
//! pain / death barks (sr2_combat hooks), doors (door61 API), UI clicks (vint audio_play).
//! GUESSED (marked): distance curves per kind, footstep stride, surface (CO concrete), persona of NPCs.
//! STILWATER_SR2SFX61=1 = on (default OFF until a game run is verified; off = old silent subtitle-only stubs).

use glam::Vec3;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use stilwater_audio::{AudioOutput, AudioOutputConfig, Bus, Listener, SoundClip, VoiceId, VoiceOpts, VoiceSpec};

use crate::sr2_audio::Sr2Voice;

pub(crate) fn on() -> bool {
    // coord61: default ON (game job 6912: Carlos tss01 lines decoded + played on the mixer, log 'play #1..3'); =0 off
    !std::env::var("STILWATER_SR2SFX61").is_ok_and(|v| v.trim() == "0") && !crate::audio::disabled()
}

/// sound62: STILWATER_SFX62 = sound62 additions (combat hooks, doors, UI, player voice, ambience bed, barks); =0 off. Needs SR2SFX61.
pub(crate) fn on62() -> bool { on() && !std::env::var("STILWATER_SFX62").is_ok_and(|v| v.trim() == "0") }

/// sfx banks searched for a cue name (order = priority).
const SFX_BANKS: [&str; 7] = ["Other InMemory", "Other Streaming", "Animation", "Movement", "Weapons", "Ambients", "Vehicle Sfx Streaming"]; // esc67: + Vehicle Sfx Streaming (POLICE_SIREN_LOOP)
/// voice banks searched for a line.
const VOICE_BANKS: [&str; 9] = ["SR2_VOC_SP", "SR2_VOC_WM", "SR2_VOC_BM", "SR2_VOC_HM", "SR2_VOC_WF", "SR2_VOC_BF", "SR2_VOC_HF", "SR2_VOC_AM", "SR2_VOC_AF"];
/// player persona prefixes by player voice 0..5 (sr2_audio::player_voice order WM BM HM WF BF HF, race GUESSED).
const PLAYER_PREFIX: [&str; 6] = ["WM", "BM", "HM", "WF", "BF", "HF"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind { Voice, Foley, Emitter, Foot, Combat, Ui, Amb, Veh /* carfx73: vehicle engine layers / impacts */ }

impl Kind {
    /// (bus, min, max distance m) GUESSED (retail RPC curves not decoded).
    fn opts(self) -> VoiceOpts {
        match self {
            Kind::Voice => VoiceOpts { bus: Bus::Voice, min_dist: 4.0, max_dist: 50.0 },
            Kind::Foley => VoiceOpts { bus: Bus::Sfx, min_dist: 3.0, max_dist: 60.0 },
            Kind::Emitter => VoiceOpts { bus: Bus::Ambient, min_dist: 6.0, max_dist: 70.0 },
            Kind::Foot => VoiceOpts { bus: Bus::Sfx, min_dist: 1.5, max_dist: 25.0 },
            Kind::Combat => VoiceOpts { bus: Bus::Sfx, min_dist: 2.0, max_dist: 40.0 },
            Kind::Ui => VoiceOpts { bus: Bus::Ui, min_dist: 0.0, max_dist: 0.0 },
            // sound62: world ambience - gain = amb19 shape weight (ours), the mixer only pans
            Kind::Amb => VoiceOpts { bus: Bus::Ambient, min_dist: 1.0e6, max_dist: 2.0e6 },
            Kind::Veh => VoiceOpts { bus: Bus::Sfx, min_dist: 4.0, max_dist: 70.0 }, // carfx73: GUESSED (retail engine RPC curve not decoded)
        }
    }
}

type Key = (String, usize);
type Job = (Key, PathBuf, u64, sr_xact::sr2pc::PcWave);
type Done = (Key, Result<SoundClip, String>, f32);

struct Play {
    key: Key,
    id: Option<VoiceId>,
    pos: Option<Vec3>,
    kind: Kind,
    looped: bool,
    vol: f32,
    t0: Instant,
    dur: f32,
    what: String,
    pitch: f32, // carfx73: engine layers follow the rpm
    dist85: Option<(f32, f32)>, // boatsnd85: retail foley MinDist/MaxDist override
}

struct State {
    out: AudioOutput,
    store: Option<Sr2Voice>,
    loading: Option<Receiver<Result<Sr2Voice, String>>>,
    failed: bool,
    jobs: Sender<Job>,
    done: Receiver<Done>,
    asked: HashMap<Key, ()>,
    cache: HashMap<Key, Arc<SoundClip>>,
    plays: HashMap<i64, Play>,
    next: i64,
    ids: Vec<String>,
    rng: u64,
    // footsteps
    step_acc: f32,
    left: bool,
    last_feet: Option<Vec3>,
    air_t: f32,
    last_frame: Option<Instant>,
    stats: [u32; 8], // carfx73: + Veh
    // sound62: world ambience
    amb: Option<Amb62>,
    amb_rx: Option<Receiver<crate::sfx::sfx_amb::AmbWorld>>,
    bad: HashMap<Key, ()>,
    ear70: Vec3, // audio70: listener (engine space) for nearest-N loop priority
    veh70: f32, // audio70: vehicle gain last applied
    dist85: Option<(f32, f32)>, // boatsnd85: distance override for the next play()
}

/// sound62: SR2 world ambience runtime (retail amb_<district>.cts emitters, same rules as SR1 amb19).
struct Amb62 { world: crate::sfx::sfx_amb::AmbWorld, cull: Vec<(Vec3, f32)>, rt: Vec<Vec<AmbEm>>, t: f64, plays: u64, log_t: f64 }
#[derive(Default)]
struct AmbEm { h: i64, until: f64, next_at: f64, idx: usize, armed: bool, looping: bool, last: f32, cue: String }
/// sound62: max simultaneous ambience voices (GUESSED, = amb19).
const AMB_MAX: usize = 20;
/// sound62: SR2 hour for the ambience ToD windows (sr2_map set_hour57; default noon GUESSED until the mission sets it).
static HOUR62: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4140_0000); // 12.0
pub(crate) fn hour62(h: f32) { HOUR62.store(h.rem_euclid(24.0).to_bits(), std::sync::atomic::Ordering::Relaxed); }
fn hour() -> f32 { f32::from_bits(HOUR62.load(std::sync::atomic::Ordering::Relaxed)) }

/// sound62: parse every SR2 amb_*.cts of common.vpp_pc (VERIFIED: 46 files, 1743 ambients, amb_prison.cts 60 incl. tss01 dogs/chains).
fn load_amb62() -> Result<crate::sfx::sfx_amb::AmbWorld, String> {
    let dir = crate::saves::sr2_install().ok_or("no SR2 install")?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).map_err(|e| e.to_string())?;
    let mut w = crate::sfx::sfx_amb::AmbWorld::default();
    for e in vpp.entries.iter().filter(|e| { let l = e.name.to_ascii_lowercase(); l.starts_with("amb_") && l.ends_with(".cts") }) {
        if let Ok(t) = vpp.read(e) { crate::sfx::sfx_amb::parse_into(&mut w, &e.name, &String::from_utf8_lossy(&t)); }
    }
    Ok(w)
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    if !on() { return None; }
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if g.is_none() {
        let (tx, rx) = channel();
        let (jtx, jrx) = channel::<Job>();
        let (dtx, drx) = channel::<Done>();
        let _ = std::thread::Builder::new().name("sr2-sfx61-load".into()).spawn(move || {
            let t0 = Instant::now();
            let r = Sr2Voice::open().map(|mut v| {
                for b in SFX_BANKS.iter().chain(VOICE_BANKS[..2].iter()) { let _ = v.sound_bank(b); let _ = v.wave(b, 0); }
                v
            });
            log::info!("sound61: SR2 audio store {} in {:.2} s", if r.is_ok() { "ready" } else { "FAILED" }, t0.elapsed().as_secs_f32());
            let _ = tx.send(r);
        });
        let _ = std::thread::Builder::new().name("sr2-sfx61-decode".into()).spawn(move || {
            while let Ok((key, file, at, w)) = jrx.recv() {
                let t0 = Instant::now();
                let r = crate::sr2_audio::decode_wave(&key.0, key.1, &file, at, &w);
                if dtx.send((key, r, t0.elapsed().as_secs_f32())).is_err() { break; }
            }
        });
        *g = Some(State {
            out: AudioOutput::start(AudioOutputConfig::default()), store: None, loading: Some(rx), failed: false, jobs: jtx, done: drx,
            asked: HashMap::new(), cache: HashMap::new(), plays: HashMap::new(), next: 1, ids: Vec::new(), rng: 0x5361_3631_9e37_79b9,
            step_acc: 0.0, left: false, last_feet: None, air_t: 0.0, last_frame: None, stats: [0; 8],
            amb: None, ear70: Vec3::ZERO, veh70: 1.0, dist85: None, amb_rx: on62().then(|| { let (atx, arx) = channel(); let _ = std::thread::Builder::new().name("sr2-amb62-load".into()).spawn(move || {
                let t0 = Instant::now();
                match load_amb62() { Ok(w) => { log::info!("sound62: SR2 ambience {} ambients from amb_*.cts in {:.2} s", w.ambients.len(), t0.elapsed().as_secs_f32()); let _ = atx.send(w); } Err(e) => log::warn!("sound62: SR2 ambience: {e}") }
            }); arx }), bad: HashMap::new(),
        });
        log::info!("sound61: SR2 mission audio on (STILWATER_SR2SFX61=0 = off)");
    }
    g.as_mut().map(f)
}

fn g2e(p: Vec3) -> Vec3 { Vec3::new(-p.x, p.y, p.z) }

impl State {
    fn rand(&mut self, n: usize) -> usize {
        self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
        (self.rng % n.max(1) as u64) as usize
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.loading && let Ok(r) = rx.try_recv() {
            self.loading = None;
            match r { Ok(v) => self.store = Some(v), Err(e) => { log::warn!("sound61: SR2 audio store: {e}"); self.failed = true; } }
        }
        while let Ok((key, r, secs)) = self.done.try_recv() {
            match r {
                Ok(c) => {
                    log::info!("sound61: decoded {}/{} {:.2} s audio in {:.3} s", key.0, key.1, c.pcm.len() as f32 / 2.0 / c.sample_rate.max(1) as f32, secs);
                    self.cache.insert(key.clone(), Arc::new(c));
                }
                Err(e) => { log::warn!("sound61: decode {}/{}: {e}", key.0, key.1); self.bad.insert(key.clone(), ()); } // sound62: remember failures
            }
            // start the plays that waited for it
            let waiting: Vec<i64> = self.plays.iter().filter(|(_, p)| p.key == key && p.id.is_none()).map(|(h, _)| *h).collect();
            for h in waiting { self.start(h); }
        }
    }

    /// Resolve a cue / line name in `banks` -> (bank, chosen wave index, looped).
    fn resolve(&mut self, banks: &[&str], name: &str) -> Option<(String, usize, bool)> {
        let store = self.store.as_mut()?;
        for b in banks {
            if store.idx.index(b, name).is_none() { continue; }
            let Some(cue) = store.cue(b, name) else { continue };
            if cue.waves.is_empty() { continue; }
            let n = cue.waves.len();
            let k = { self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17; (self.rng % n as u64) as usize };
            return Some((b.to_string(), cue.waves[k] as usize, cue.looped));
        }
        None
    }

    /// Queue a play of wave key; returns (handle, duration s).
    fn play(&mut self, key: Key, pos: Option<Vec3>, kind: Kind, looped: bool, vol: f32, what: &str) -> Option<(i64, f32)> {
        let store = self.store.as_mut()?;
        let (file, at, w) = store.wave_src(&key.0, key.1)?;
        let dur = w.seconds();
        if !self.cache.contains_key(&key) && !self.asked.contains_key(&key) {
            self.asked.insert(key.clone(), ());
            let _ = self.jobs.send((key.clone(), file, at, w));
        }
        let h = self.next;
        self.next += 1;
        self.plays.insert(h, Play { key, id: None, pos, kind, looped, vol, t0: Instant::now(), dur, what: what.to_string(), pitch: 1.0, dist85: self.dist85 });
        self.stats[kind as usize] += 1;
        self.start(h);
        Some((h, dur))
    }

    fn start(&mut self, h: i64) {
        let Some(p) = self.plays.get(&h) else { return };
        if p.id.is_some() { return; }
        let Some(c) = self.cache.get(&p.key).cloned() else { return };
        // a one-shot whose decode came > 1 s late is dropped (still 'playing' until its time ran out)
        if !p.looped && p.kind != Kind::Voice && p.t0.elapsed().as_secs_f32() > 1.0 { return; }
        let frames = c.pcm.len() / 2;
        let spec = VoiceSpec { pcm: c.pcm.clone(), sample_rate: c.sample_rate, volume: p.vol * crate::sr2_audio67::cat_gain70(&p.what) /* audio70: vehicles row */, pan: 0.0, position: p.pos, loop_start: 0, loop_end: p.looped.then_some(frames), pitch: p.pitch /* carfx73 */ };
        let mut opts = if p.pos.is_some() { p.kind.opts() } else { VoiceOpts { min_dist: 0.0, max_dist: 0.0, ..p.kind.opts() } };
        if p.pos.is_some() && matches!(p.kind, Kind::Foley | Kind::Combat | Kind::Foot | Kind::Emitter) && let Some((_, a, b)) = crate::sr2_audio67::foley69(&p.what) { opts.min_dist = a; opts.max_dist = b; } // audio69: retail foley.xtbl MinDist/MaxDist
        if p.pos.is_some() && let Some((a, b)) = p.dist85 { opts.min_dist = a; opts.max_dist = b; } // boatsnd85
        let what = p.what.clone();
        let (kind, looped, pos) = (p.kind, p.looped, p.pos);
        match self.out.play_ex(spec, opts) {
            Ok(id) => {
                if let Some(p) = self.plays.get_mut(&h) { p.id = Some(id); }
                log::info!("sound61: play #{h} {what} ({kind:?}{}) at {pos:?}", if looped { ", loop" } else { "" });
            }
            Err(e) => log::warn!("sound61: {what}: {e}"),
        }
    }

    fn playing(&self, h: i64) -> bool {
        let Some(p) = self.plays.get(&h) else { return false };
        if p.looped { return true; }
        match p.id { Some(id) => self.out.is_active(id), None => p.t0.elapsed().as_secs_f32() < p.dur + 0.1 }
    }

    fn stop(&mut self, h: i64) {
        if let Some(p) = self.plays.remove(&h) && let Some(id) = p.id {
            self.out.fade_out(id, 0.15);
            log::info!("sound61: stop #{h} {}", p.what);
        }
    }

    fn cue(&mut self, name: &str, pos: Option<Vec3>, kind: Kind, vol: f32) -> Option<(i64, f32)> {
        let (b, wi, looped) = self.resolve(&SFX_BANKS, name)?;
        let vol = vol * crate::sr2_audio67::foley_gain69(name, kind == Kind::Foot) * self.xvol70(&b, name); // audio70: + XACT sound volume // audio69: retail foley.xtbl Vol / audio_constants OnFootSettings
        if crate::sr2_audio67::mix69_on() && !self.limit69(&b, name, looped, pos) { return None; }
        if crate::sr2_audio67::mix70_on() && !looped && !self.voices70(kind) { crate::sr2_audio67::limited69("(max voices)", 0, crate::sr2_audio67::cfg70().max_voices, 0); return None; } // audio70: voice budget // audio69: retail XACT instance limit / stack guard
        let kind = if looped && kind == Kind::Foley && pos.is_some() { Kind::Emitter } else { kind };
        self.play((b, wi), pos, kind, looped, vol, name)
    }

    /// audio69 (user: "NPC and sirens just stack on top of each other"): max live instances of one cue.
    /// Retail XACT complex-cue instance limit + behaviour (0/1 fail, else replace oldest) when the bank has one; else
    /// GUESSED engine caps: looping cue 2, one-shot 4, both refuse the new one (replacing a loop made callers that
    /// re-start a dead handle every frame - esc67 sirens - churn 2000 plays/s, job 8181). Returns false = do not start this one.
    fn limit69(&mut self, bank: &str, name: &str, looped: bool, pos: Option<Vec3>) -> bool {
        let (rl, rf) = self.store.as_mut().and_then(|st| st.cue(bank, name)).map_or((0, 0), |c| (c.instance_limit, c.instance_flags));
        let (limit, replace) = if rl > 0 && rl < 255 { (rl as usize, rf & 7 >= 2) } else { (if looped { 2 } else { 4 }, false) };
        let mut live: Vec<(Instant, i64)> = self.plays.iter().filter(|(_, p)| p.what == name).map(|(h, p)| (p.t0, *h)).collect();
        live.retain(|(_, h)| self.playing(*h));
        if live.len() < limit { return true; }
        crate::sr2_audio67::limited69(name, live.len(), limit, rl);
        // audio70: looping 3D cue over its cap (sirens of 4 cars + heli): keep the NEAREST ones audible - the new one replaces
        // the farthest live one when it is > 5 m closer (hysteresis; the replaced caller's retry is then refused as farther).
        if !replace && looped && crate::sr2_audio67::mix70_on() && let Some(np) = pos {
            let ear = self.ear70;
            let far = live.iter().filter_map(|(_, h)| self.plays.get(h).and_then(|p| p.pos).map(|q| ((q - ear).length(), *h))).max_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((fd, fh)) = far && (np - ear).length() + 5.0 < fd { self.stop(fh); return true; }
        }
        if !replace { return false; }
        live.sort();
        let drop = live.len() + 1 - limit;
        for (_, h) in live.into_iter().take(drop) { self.stop(h); }
        true
    }

    /// audio70: retail XACT sound volume byte of the cue as amplitude (FAudio read_volbyte regression: centi-dB =
    /// 3969 log10(v / 28240) + 8715; 0xB4 = 0 dB, voice lines 0xA0 = -2 dB; amplitude 10^(cdB / 2000)). 1.0 when off.
    fn xvol70(&mut self, bank: &str, name: &str) -> f32 {
        if !crate::sr2_audio67::mix70_on() { return 1.0; }
        let Some(v) = self.store.as_mut().and_then(|st| st.cue(bank, name)).map(|c| c.volume) else { return 1.0 };
        if v == 0 { return 0.0; }
        let cdb = 3969.0 * (v as f32 / 28240.0).log10() + 8715.0;
        10f32.powf(cdb / 2000.0).clamp(0.0, 2.0)
    }

    /// audio70: room for one more one-shot? (max simultaneous voices row; voice lines / ambience / UI not counted, GUESSED
    /// default 48 - retail XACT voice count not decoded).
    fn voices70(&self, kind: Kind) -> bool {
        if matches!(kind, Kind::Voice | Kind::Ui | Kind::Amb) { return true; }
        let max = crate::sr2_audio67::cfg70().max_voices;
        let n = self.plays.iter().filter(|(_, p)| !matches!(p.kind, Kind::Voice | Kind::Ui | Kind::Amb)).filter(|(h, _)| self.playing(**h)).count();
        n < max
    }

    /// sound62: set a play's volume (live voice updated).
    fn set_vol(&mut self, h: i64, v: f32) {
        if let Some(p) = self.plays.get_mut(&h) { p.vol = v; if let Some(id) = p.id { self.out.update(id, stilwater_audio::VoiceUpdate { volume: Some(v * crate::sr2_audio67::cat_gain70(&p.what)), pitch: None, position: None }); } }
    }

    /// sound62: run the retail ambient emitters for the listener at `ear` (engine space). `live` = gameplay.
    fn amb_frame(&mut self, ear: Vec3, dt: f32, live: bool) {
        use crate::sfx::sfx_amb::{reach, tod_active, weight, AMB_GAIN};
        if let Some(rx) = &self.amb_rx && let Ok(w) = rx.try_recv() {
            self.amb_rx = None;
            let cull = w.ambients.iter().map(|a| (a.pos, reach(&a.shape, a.offset))).collect();
            let rt = w.ambients.iter().map(|a| a.emitters.iter().map(|_| AmbEm::default()).collect()).collect();
            self.amb = Some(Amb62 { world: w, cull, rt, t: 0.0, plays: 0, log_t: 0.0 });
        }
        let Some(mut a) = self.amb.take() else { return };
        a.t += dt.clamp(0.0, 0.25) as f64;
        let now = a.t;
        let hour = hour();
        let pg = g2e(ear);
        let mut voices = a.rt.iter().flatten().filter(|e| e.h > 0).count();
        let mut live_names: Vec<String> = Vec::new();
        for ai in 0..a.world.ambients.len() {
            let (c, r) = a.cull[ai];
            let near = live && (c - pg).length() <= r + 2.0;
            let w = if near { let d = &a.world.ambients[ai]; weight(&d.shape, d.pos, d.yaw, d.offset, pg) } else { 0.0 };
            if w <= 0.0 && !a.rt[ai].iter().any(|e| e.h > 0 || e.armed) { continue; }
            for ei in 0..a.rt[ai].len() {
                let (vol, min_d, max_d, on, nfiles, random) = { let e = &a.world.ambients[ai].emitters[ei]; (e.volume, e.min_delay, e.max_delay, tod_active(e.min_tod, e.max_tod, hour), e.files.len(), e.random) };
                if nfiles == 0 { continue; }
                let g = vol * w * AMB_GAIN; // GUESSED level = amb19 (SR1 tuned)
                let continuous = min_d <= 0.0 && max_d <= 0.0;
                if w <= 0.0 || !on {
                    let st = &mut a.rt[ai][ei];
                    if st.h > 0 && st.looping { let h = st.h; st.h = 0; if let Some(p) = self.plays.remove(&h) && let Some(id) = p.id { self.out.fade_out(id, 1.0); } }
                    else if st.h > 0 && now >= st.until { st.h = 0; }
                    st.armed = false;
                    continue;
                }
                if !a.rt[ai][ei].armed {
                    let k = self.rand(10_000) as f64 / 10_000.0;
                    let st = &mut a.rt[ai][ei];
                    st.armed = true;
                    st.next_at = now + if continuous { 0.0 } else { k * min_d.max(1.0) as f64 };
                }
                if a.rt[ai][ei].h > 0 {
                    let (h, looping, until) = { let st = &a.rt[ai][ei]; (st.h, st.looping, st.until) };
                    if looping {
                        // a loop whose decode failed / never started -> next file
                        let dead = self.plays.get(&h).is_none_or(|p| p.id.is_none() && (self.bad.contains_key(&p.key) || p.t0.elapsed().as_secs_f32() > 4.0));
                        let st = &mut a.rt[ai][ei];
                        if dead { self.plays.remove(&h); st.h = 0; st.idx += 1; st.next_at = now + 2.0; voices = voices.saturating_sub(1); continue; }
                        live_names.push(st.cue.clone());
                        if (g - st.last).abs() > 0.004 { st.last = g; self.set_vol(h, g); }
                        continue;
                    }
                    if now < until { live_names.push(a.rt[ai][ei].cue.clone()); continue; }
                    a.rt[ai][ei].h = 0; voices = voices.saturating_sub(1);
                }
                if now < a.rt[ai][ei].next_at || voices >= AMB_MAX { continue; }
                let idx = if random && nfiles > 1 { self.rand(nfiles) } else { a.rt[ai][ei].idx % nfiles };
                let cue = a.world.ambients[ai].emitters[ei].files[idx].clone();
                let looping = continuous && nfiles == 1;
                let pos = if looping { None } else {
                    let d = &a.world.ambients[ai];
                    if w < 1.0 { Some(g2e(d.pos)) } else {
                        let ang = self.rand(65536) as f32 / 65536.0 * std::f32::consts::TAU;
                        let dist = 8.0 + self.rand(1200) as f32 / 100.0;
                        Some(ear + Vec3::new(ang.cos() * dist, 2.0, ang.sin() * dist))
                    }
                };
                let res = self.resolve(&["Ambients", "Other Streaming", "Other InMemory"], &cue).filter(|(b, wi, _)| !self.bad.contains_key(&(b.clone(), *wi)));
                let Some((b, wi, _)) = res else { let st = &mut a.rt[ai][ei]; st.idx = idx + 1; st.next_at = now + 2.0; continue };
                match self.play((b, wi), pos, Kind::Amb, looping, g, &cue) {
                    Some((h, dur)) => {
                        voices += 1; a.plays += 1;
                        let gap = if continuous { 0.0 } else { min_d + self.rand(10_000) as f32 / 10_000.0 * (max_d - min_d).max(0.0) };
                        let st = &mut a.rt[ai][ei];
                        st.h = h; st.looping = looping; st.last = g; st.cue = cue.clone();
                        st.until = now + dur as f64; st.next_at = st.until + gap as f64; st.idx = idx + 1;
                        live_names.push(cue);
                    }
                    None => { let st = &mut a.rt[ai][ei]; st.idx = idx + 1; st.next_at = now + 2.0; }
                }
            }
        }
        if now - a.log_t > 10.0 && live {
            a.log_t = now;
            live_names.sort(); live_names.dedup();
            log::info!("sound62: ambience hour {hour:.1} plays {} live [{}] at game {:.0?}", a.plays, live_names.join(","), pg);
        }
        self.amb = Some(a);
    }

    fn gc(&mut self) {
        let dead: Vec<i64> = self.plays.iter().filter(|(_, p)| !p.looped && p.t0.elapsed().as_secs_f32() > p.dur + 2.0 && p.id.is_none_or(|id| !self.out.is_active(id))).map(|(h, _)| *h).collect();
        for h in dead { self.plays.remove(&h); }
    }
}

/// Player persona prefix for voice lines (ug_lib persona_trigger_get_player_prefix .. "PLAYER_...").
pub(crate) fn player_prefix() -> &'static str { PLAYER_PREFIX[crate::sr2_audio::player_voice().min(5)] }

/// Script voice line `tag` spoken at `speaker` (game coords; None = 2D). Tries the exact name, then the
/// retail variants `<tag>_1..9` / `_01..09` (random pick). Returns (handle, real duration s, chosen line).
pub(crate) fn voice61(tag: &str, speaker: Option<Vec3>, player: bool) -> Option<(i64, f32, String)> {
    with(|s| {
        s.poll();
        s.store.as_ref()?;
        let mut t = tag.trim().to_ascii_uppercase();
        // sound62: retail lines 'PLAYER_<..>' (tss01 Tss01_carlos_exchange_*) are spoken as '<WM|BM|..>PLAYER_<..>' (VERIFIED names in SR2_VOC_SP: WMPLAYER_TSSP1_CHATTER_01..05 etc.)
        if on62() && t.starts_with("PLAYER_") { t = format!("{}{t}", player_prefix()); }
        let player = player || (on62() && t.contains("PLAYER_"));
        let cands: Vec<String> = std::iter::once(t.clone()).chain((1..=9).map(|k| format!("{t}_{k}"))).chain((1..=9).map(|k| format!("{t}_0{k}"))).collect();
        let found: Vec<String> = { let st = s.store.as_ref()?; cands.into_iter().filter(|c| VOICE_BANKS.iter().any(|b| st.idx.index(b, c).is_some())).collect() };
        if found.is_empty() { log::warn!("sound61: voice line {tag}: not in any SR2_VOC bank"); return None; }
        let pick = found[s.rand(found.len())].clone();
        let (b, wi, _) = s.resolve(&VOICE_BANKS, &pick)?;
        let pos = if player { None } else { speaker.map(g2e) };
        let xv = s.xvol70(&b, &pick); // audio70
        let (h, d) = s.play((b, wi), pos, Kind::Voice, false, xv, &pick)?;
        Some((h, d, pick))
    }).flatten()
}

/// Foley / sfx cue by name at `pos` (game coords; None = 2D). Looping cues (xsb loop count) loop until stopped.
pub(crate) fn cue61(name: &str, pos: Option<Vec3>) -> Option<(i64, f32)> {
    with(|s| { s.poll(); s.cue(&name.trim().to_ascii_uppercase(), pos.map(g2e), Kind::Foley, 1.0) }).flatten()
}

/// audio_get_id: a stable id for a cue name (>= 1).
pub(crate) fn get_id61(name: &str) -> i64 {
    with(|s| {
        let n = name.trim().to_ascii_uppercase();
        if let Some(i) = s.ids.iter().position(|x| *x == n) { return i as i64 + 1; }
        s.ids.push(n);
        s.ids.len() as i64
    }).unwrap_or(-1)
}

/// Play a cue by audio_get_id id.
pub(crate) fn play_id61(id: i64, pos: Option<Vec3>) -> Option<(i64, f32)> {
    let name = with(|s| s.ids.get((id - 1).max(0) as usize).cloned()).flatten()?;
    if id < 1 { return None; }
    cue61(&name, pos)
}

/// esc67: move a playing (looped emitter) cue to `pos_game` (police siren following its car).
pub(crate) fn move61(h: i64, pos_game: Vec3) {
    with(|s| { let e = g2e(pos_game); if let Some(p) = s.plays.get_mut(&h) { p.pos = Some(e); if let Some(id) = p.id { s.out.update(id, stilwater_audio::VoiceUpdate { volume: None, pitch: None, position: Some(e) }); } } });
}
pub(crate) fn is_playing61(h: i64) -> bool { h > 0 && with(|s| s.playing(h)).unwrap_or(false) }
pub(crate) fn is_loop79(h: i64) -> bool { h > 0 && with(|s| s.plays.get(&h).is_some_and(|p| p.looped)).unwrap_or(false) } // gun79: fire loop cue (stop on trigger release)

pub(crate) fn stop61(h: i64) { if h > 0 { with(|s| s.stop(h)); } }

/// Stop everything this module plays (SR2 mode left / mission over).
pub(crate) fn stop_all61(why: &str) {
    if !on() { return; }
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = g.as_mut() && !s.plays.is_empty() {
        log::info!("sound61: stop all {} ({why})", s.plays.len());
        let hs: Vec<i64> = s.plays.keys().copied().collect();
        for h in hs { s.stop(h); }
    }
}

/// audio69: a cue at `pos_game` as footstep (Kind::Foot) or combat foley, with a volume (NPC footsteps, impacts).
pub(crate) fn cue69(name: &str, pos_game: Vec3, foot: bool, vol: f32) -> Option<(i64, f32)> {
    with(|s| { s.poll(); s.cue(&name.trim().to_ascii_uppercase(), Some(g2e(pos_game)), if foot { Kind::Foot } else { Kind::Combat }, vol) }).flatten()
}

/// audio69: stop every looping play except world ambience (mission end = retail cleanup audio_stop_emitting_id of
/// alarms / riot / speakers). Returns how many stopped.
pub(crate) fn stop_loops69(why: &str) -> usize {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return 0 };
    let hs: Vec<i64> = s.plays.iter().filter(|(_, p)| p.looped && p.kind != Kind::Amb).map(|(h, _)| *h).collect();
    for &h in &hs { s.stop(h); }
    if !hs.is_empty() { log::info!("mix69: stopped {} loops ({why})", hs.len()); }
    hs.len()
}

// ---- audio71 (user s71: "No sound when navigating in the creator", "Sound from the game keeps playing on the failed screen").
/// audio71: a retail vint UI sound (audio_play from the vint Lua: menus, creator, dialogs, completion screen) on the UI bus.
/// Returns the play handle (retail audio_play returns an id the Lua hands to audio_fade_out / audio_stop), 0 = nothing played.
pub(crate) fn ui71(name: &str) -> i64 {
    let n = name.trim().to_ascii_uppercase();
    if n.is_empty() || n.parse::<f64>().is_ok() { return 0; }
    with(|s| {
        s.poll();
        let r = s.cue(&n, None, Kind::Ui, 1.0);
        if r.is_none() && s.store.is_some() && s.resolve(&SFX_BANKS, &n).is_none() {
            static MISS: Mutex<Vec<String>> = Mutex::new(Vec::new());
            let mut m = MISS.lock().unwrap_or_else(|e| e.into_inner());
            if !m.contains(&n) { log::info!("audio71: UI cue {n} not in the SR2 banks"); m.push(n.clone()); }
        }
        r.map_or(0, |x| x.0)
    }).unwrap_or(0)
}

/// play180: the SR2 mixer (songs of the pause AUDIO tab, Bus::Music).
pub(crate) fn out180<R>(f: impl FnOnce(&mut AudioOutput) -> R) -> Option<R> { with(|s| f(&mut s.out)) }

/// audio71: vint audio_stop / audio_fade_out of a handle from ui71.
pub(crate) fn stop71(h: i64) { if h > 0 { with(|s| s.stop(h)); } }

/// audio71: completion (fail) screen up: stop every live world play (loops, emitters, voices, sirens, foley) - UI sounds
/// (the retail stinger) and the ambience bed (ducked by the bus, resumes after the retry) stay. Returns how many stopped.
pub(crate) fn stop_world71() -> usize {
    let mut g = STATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(s) = g.as_mut() else { return 0 };
    let hs: Vec<i64> = s.plays.iter().filter(|(_, p)| p.kind != Kind::Ui && p.kind != Kind::Amb).map(|(h, _)| *h).collect();
    for &h in &hs { s.stop(h); }
    hs.len()
}

/// Door sound (door61): open / close at an engine position.
pub(crate) fn door61(pos_engine: Vec3, open: bool) {
    with(|s| { s.poll(); s.cue(if open { "SFX_DOOR_OPEN" } else { "SFX_DOOR_CLOSE" }, Some(pos_engine), Kind::Foley, 1.0) });
}

/// door63: locked door rattle/clunk when the player pushes or uses it (SFX_DOOR_END_1 GUESSED, retail lock cue unknown).
pub(crate) fn door_locked63(pos_engine: Vec3) {
    with(|s| { s.poll(); s.cue("SFX_DOOR_END_1", Some(pos_engine), Kind::Foley, 1.0) });
}

/// Door kick (DOOR_KICK_ME, metal door GUESSED for the prison).
pub(crate) fn door_kick61(pos_engine: Vec3) {
    with(|s| { s.poll(); s.cue("DOOR_KICK_ME", Some(pos_engine), Kind::Foley, 1.0) });
}

/// UI sound (vint audio_play / menu keys), 2D on the UI bus.
pub(crate) fn ui61(name: &str) {
    with(|s| { s.poll(); s.cue(&name.trim().to_ascii_uppercase(), None, Kind::Ui, 1.0) });
}

/// sr2_combat: attack swing (whoosh) at engine pos.
pub(crate) fn swing61(pos_engine: Vec3) {
    with(|s| {
        s.poll();
        const W: [&str; 3] = ["ANI_WHOOSH_50", "ANI_WHOOSH_85", "ANI_WHOOSH_DOUBLE_04"];
        let k = s.rand(W.len());
        s.cue(W[k], Some(pos_engine + Vec3::Y), Kind::Combat, 0.8)
    });
}

/// sr2_combat: a hit landed on `victim` at engine pos (punch + flesh impact + pain / death bark).
pub(crate) fn hit61(pos_engine: Vec3, victim: &str, blocked: bool, dead: bool) {
    with(|s| {
        s.poll();
        let p = Some(pos_engine + Vec3::Y * 1.2);
        const P: [&str; 6] = ["ANI_PUNCH_01", "ANI_PUNCH_11", "ANI_PUNCH_17", "ANI_PUNCH_QUICK_7", "ANI_PUNCH_QUICK_12", "ANI_PUNCH_QUICK_13"];
        let k = s.rand(P.len());
        s.cue(P[k], p, Kind::Combat, 1.0);
        if blocked { s.cue("IMP_BODY_SM", p, Kind::Combat, 0.8); return; }
        s.cue("IMP_FLESH_HIT_FLESH", p, Kind::Combat, 1.0);
        bark(s, victim, if dead { "VOC_DEATH" } else { "VOC_PAIN" }, p);
    });
}

/// Persona bark: line `<PERSONA>_<line>_0n` (n random). Persona from the character name (GUESSED:
/// carlos -> CARLOS, player -> <prefix>PLAYER, guards/cops -> WMCOP, doctor -> WMDR, else WMPRI prisoner).
fn bark(s: &mut State, who: &str, line: &str, pos: Option<Vec3>) {
    let l = who.to_ascii_lowercase();
    let persona = if l.contains("carlos") { "CARLOS".to_string() } else if l.starts_with('#') || l.contains("player") { format!("{}PLAYER", player_prefix()) }
        else if l.contains("guard") || l.contains("cop") || l.contains("sec") { "WMCOP".into() } else if l.contains("doc") || l.contains("dr") { "WMDR".into() } else { "WMPRI".into() };
    let persona = crate::sr2_audio67::persona67(who).unwrap_or(persona); // audio67: tss01 guards ($cyNN/$spot) are cops
    if !crate::sr2_audio67::allow_bark67(who, line) { return; } // audio67: bark throttle
    let Some(st) = s.store.as_ref() else { return };
    let c: Vec<String> = (1..=15).map(|k| format!("{persona}_{line}_{k:02}")) /* sound62: VERIFIED names _01.._13 (WMPLAYER_VOC_PAIN_13) */.filter(|n| VOICE_BANKS.iter().any(|b| st.idx.index(b, n).is_some())).collect();
    if c.is_empty() { log::info!("sound61: no {persona}_{line}_* lines"); return; }
    let pick = c[s.rand(c.len())].clone();
    if crate::sr2_audio67::mix69_on() && !persona.ends_with("PLAYER") { // audio69: at most 2 NPC barks at once (GUESSED; retail speaker limits not decoded)
        let live = s.plays.iter().filter(|(_, p)| p.kind == Kind::Voice && (p.what.contains("_VOC_") || p.what.contains("_THR_") || p.what.contains("_TSSP1_ATTACK") || p.what.contains("_FLE_"))).map(|(h, _)| *h).collect::<Vec<_>>();
        let n = live.into_iter().filter(|h| s.playing(*h)).count();
        let mx = if crate::sr2_audio67::mix70_on() { crate::sr2_audio67::cfg70().max_barks } else { 2 }; // audio70: NPC barks row
        if n >= mx && !line.starts_with("VOC_DEATH") { crate::sr2_audio67::limited69(&pick, n, mx, 0); return; }
    }
    if let Some((b, wi, _)) = s.resolve(&VOICE_BANKS, &pick) {
        let pos = if persona.ends_with("PLAYER") { None } else { pos };
        let xv = s.xvol70(&b, &pick); // audio70
        s.play((b, wi), pos, Kind::Voice, false, xv, &pick);
    }
}

/// civ67: a persona line by its retail line id (e.g. "VOC_STARTLED", "FLE_DANGER"); same persona pick as persona61.
pub(crate) fn bark67(who: &str, line: &str, pos_game: Option<Vec3>) { with(|s| { s.poll(); bark(s, who, line, pos_game.map(g2e)); }); } // civ67

/// Script persona line (audio_play_persona_line): situation text -> line suffix (persona_situations names).
pub(crate) fn persona61(who: &str, situation: &str, pos_game: Option<Vec3>) {
    let sit = situation.to_ascii_lowercase();
    let line = if sit.contains("alert") && sit.contains("solo") { "THR_ALERT_SOLO" } else if sit.contains("alert") { "THR_ALERT_GROUP" } else if sit.contains("pain") { "VOC_PAIN" } else if sit.contains("death") { "VOC_DEATH" } else if sit.contains("flee") { "THR_FLEE" } else { return };
    with(|s| { s.poll(); bark(s, who, line, pos_game.map(g2e)); });
}

/// Per SR2 frame (sr2_map update): listener = camera, footsteps / landing from the player walker, decode results.
pub(crate) fn frame61(cam: Vec3, cam_right: Vec3, feet: Vec3, speed: f32, grounded: bool, moving_player: bool, dt: f32) {
    with(|s| {
        s.poll();
        s.out.set_listener(Listener { position: cam, right: cam_right });
        s.ear70 = cam; // audio70
        s.last_frame = Some(Instant::now());
        if on62() { s.amb_frame(cam, dt, moving_player); } // sound62: world ambience (gameplay only)
        // footsteps: one step per stride (GUESSED walk 0.75 m / jog 1.2 m / sprint 1.6 m; retail = anim foot events)
        let moved = s.last_feet.map_or(0.0, |l| Vec3::new(feet.x - l.x, 0.0, feet.z - l.z).length());
        let vy = s.last_feet.map_or(0.0, |l| feet.y - l.y) / dt.max(1e-3); // audio67
        if crate::sr2_audio67::on() && !grounded && s.air_t == 0.0 && vy > 1.5 && moving_player { let n = crate::sr2_audio67::foot_cue69("PC_JUMP", feet); s.cue(&n, Some(feet), Kind::Foot, 1.0); } // audio69: surface // audio67: retail Movement PC_JUMP_<surface> on take-off
        s.last_feet = Some(feet);
        if !grounded { s.air_t += dt; return; }
        if s.air_t > 0.45 && moving_player { let n = crate::sr2_audio67::foot_cue69("PC_LAND", feet); s.cue(&n, Some(feet), Kind::Foot, 1.0); } // audio69: surface
        s.air_t = 0.0;
        if !moving_player || speed < 0.4 || moved > 2.0 { s.step_acc = 0.0; return; }
        s.step_acc += moved;
        let run = speed > 2.2;
        let stride = if speed > 5.0 { 1.6 } else if run { 1.2 } else { 0.75 };
        if s.step_acc >= stride {
            s.step_acc -= stride;
            s.left = !s.left;
            let n = crate::sr2_audio67::foot_cue69(&format!("PC_{}_{}", if run { "RUN" } else { "WALK" }, if s.left { "LEFT" } else { "RIGHT" }), feet); // audio69: retail surface suffix (was _CO)
            s.cue(&n, Some(feet), Kind::Foot, 0.9);
        }
        s.gc();
    });
}

/// app.rs (every frame): bus volumes from the Options sliders while SR2 runs; stop everything when SR2 mode ends.
pub(crate) fn app61(sr2: bool, sfx: f32, ambience: f32, voice: f32, paused: bool) {
    crate::sr2_audio67::frame70(sr2); // audio70: master / unfocused mute / SR2 distance curve / mix log
    if !on() { return; }
    if !sr2 {
        let any = STATE.lock().map(|g| g.as_ref().is_some_and(|s| !s.plays.is_empty())).unwrap_or(false);
        if any { stop_all61("SR2 mode left"); }
        return;
    }
    crate::sr2_audio67::tick67(); // audio67: delayed impacts + evidence log
    crate::ped_audio::set_voice_volume(voice);
    let duck71 = crate::sr2_audio67::duck71(paused); // audio71: completion (fail) screen -> world buses silent, UI stinger stays
    with(|s| {
        let k = if paused || duck71 { 0.0 } else { 1.0 };
        s.out.set_bus_volume(Bus::Sfx, sfx * k);
        s.out.set_bus_volume(Bus::Ambient, ambience * k);
        s.out.set_bus_volume(Bus::Ui, sfx);
        crate::sr2_audio::voice_bus57(&s.out);
        if duck71 { s.out.set_bus_volume(Bus::Voice, 0.0); } // audio71
        // audio70: vehicles row changed -> re-level the live vehicle loops (sirens)
        let vg = crate::sr2_audio67::cat_gain70("POLICE_SIREN_LOOP");
        if (vg - s.veh70).abs() > 1e-3 {
            s.veh70 = vg;
            for p in s.plays.values() { if let Some(id) = p.id && crate::sr2_audio67::is_vehicle70(&p.what) { s.out.update(id, stilwater_audio::VoiceUpdate { volume: Some(p.vol * vg), pitch: None, position: None }); } }
        }
    });
}

/// Log line with counters (QA).
pub(crate) fn stats61() -> String {
    with(|s| format!("plays voice {} foley {} emitter {} foot {} combat {} ui {} amb {}, live {}, cached {}", s.stats[0], s.stats[1], s.stats[2], s.stats[3], s.stats[4], s.stats[5], s.stats[6], s.plays.len(), s.cache.len())).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    /// sound61: resolve + decode the tss01 sounds through the store (no mixer).
    #[test]
    fn sound61_decode() {
        if crate::saves::sr2_install().is_none() { eprintln!("sound61: no SR2 install - SKIPPED"); return; }
        let t0 = std::time::Instant::now();
        let mut v = super::Sr2Voice::open().unwrap();
        eprintln!("sound61 test: store open {:.2} s", t0.elapsed().as_secs_f32());
        let names = [("SR2_VOC_SP", "CARLOS_TSSP1_TUTORIAL_1"), ("SR2_VOC_SP", "CARLOS_TSSP1_ESCAPE_1"), ("SR2_VOC_SP", "CARLOS_VOC_PAIN_01"), ("SR2_VOC_WM", "WMPLAYER_TSSP1_CHATTER_01"),
            ("Other InMemory", "SFX_DOOR_OPEN"), ("Other InMemory", "IMP_FLESH_HIT_FLESH"), ("Other InMemory", "SYS_MENU_SELECT"), ("Movement", "PC_RUN_LEFT_CO"), ("Movement", "PC_WALK_RIGHT_CO"),
            ("Animation", "ANI_PUNCH_01"), ("Animation", "ANI_WHOOSH_50"), ("Other Streaming", "DOOR_KICK_ME"), ("Other Streaming", "SFX_TSS01_PRISONERS_INDOOR"), ("Other Streaming", "SFX_ALARM_3"),
            ("Other Streaming", "SFX_ALARM_5"), ("Other Streaming", "SFX_TSS01_BULLHORN_01"), ("Ambients", "AMB_EXT_PRISON_NIGHT")];
        let mut ok = 0;
        for (b, n) in names {
            let t = std::time::Instant::now();
            let Some(cue) = v.cue(b, n) else { eprintln!("sound61 test: {b}/{n}: NO CUE (idx {:?})", v.idx.index(b, n)); continue };
            let wi = cue.waves[0] as usize;
            let w = v.wave(b, wi);
            match v.decode_index(b, wi) {
                Ok(c) => {
                    let rms = (c.pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / c.pcm.len().max(1) as f64).sqrt();
                    let peak = c.pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                    eprintln!("sound61 test: {b}/{n}: cue {:?} waves {:?} loop {} vol {:#x} -> wave {wi} tag {:?} ch {:?} rate {} {:.2} s rms {rms:.0} peak {peak} ({:.3} s)", v.idx.index(b, n), cue.waves, cue.looped, cue.volume, w.as_ref().map(|w| w.tag), w.as_ref().map(|w| w.channels), c.sample_rate, c.pcm.len() as f32 / 2.0 / c.sample_rate as f32, t.elapsed().as_secs_f32());
                    if rms > 10.0 { ok += 1; }
                    if let Ok(dir) = std::env::var("SOUND61_WAV") {
                        let mut out: Vec<u8> = Vec::new();
                        let data = (c.pcm.len() * 2) as u32;
                        out.extend_from_slice(b"RIFF"); out.extend_from_slice(&(36 + data).to_le_bytes()); out.extend_from_slice(b"WAVEfmt ");
                        out.extend_from_slice(&16u32.to_le_bytes()); out.extend_from_slice(&1u16.to_le_bytes()); out.extend_from_slice(&2u16.to_le_bytes());
                        out.extend_from_slice(&c.sample_rate.to_le_bytes()); out.extend_from_slice(&(c.sample_rate * 4).to_le_bytes());
                        out.extend_from_slice(&4u16.to_le_bytes()); out.extend_from_slice(&16u16.to_le_bytes());
                        out.extend_from_slice(b"data"); out.extend_from_slice(&data.to_le_bytes());
                        for s in &c.pcm { out.extend_from_slice(&s.to_le_bytes()); }
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = std::fs::write(std::path::Path::new(&dir).join(format!("{n}.wav")), &out);
                    }
                }
                Err(e) => eprintln!("sound61 test: {b}/{n}: decode ERR {e}"),
            }
        }
        eprintln!("sound61 test: {ok}/{} decoded with signal", names.len());
        assert!(ok >= names.len() - 3);
    }
    /// sound62: dump every idx_map name per bank + vpp members that look audio-related (probe, writes _engine_scratch/s62).
    #[test]
    fn sound62_probe() {
        let Some(dir) = crate::saves::sr2_install() else { eprintln!("sound62: no SR2 install - SKIPPED"); return };
        let v = super::Sr2Voice::open().unwrap();
        let mut log = String::new();
        let mut banks: Vec<_> = v.idx.banks.iter().collect();
        banks.sort_by(|a, b| a.0.cmp(b.0));
        for (b, m) in banks {
            let mut n: Vec<_> = m.iter().collect();
            n.sort_by_key(|x| *x.1);
            log += &format!("BANK {b} {}\n", n.len());
            for (k, i) in n { log += &format!("{b}\t{i}\t{k}\n"); }
        }
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "vpp_pc") && let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(&p) {
                    for m in &vpp.entries {
                        let l = m.name.to_ascii_lowercase();
                        if l.contains("amb") || l.contains("audio") || l.contains("emitter") || l.contains("sound") || l.ends_with(".xsb") || l.ends_with(".xgs") || l.contains("foley") || l.contains("persona") {
                            log += &format!("VPP {}\t{}\t{}\n", p.file_name().unwrap().to_string_lossy(), m.name, m.size);
                        }
                    }
                }
            }
        }
        let _ = std::fs::create_dir_all("../../_engine_scratch/s62");
        let _ = std::fs::write("../../_engine_scratch/s62/sound62_names.txt", &log);
        eprintln!("sound62 probe: {} lines", log.lines().count());
    }

    /// sound62: SR2 amb_*.cts (common.vpp_pc) -> parse with the SR1 amb19 parser, list ambients near the tss01 ward, decode their files.
    #[test]
    fn sound62_amb() {
        let Some(dir) = crate::saves::sr2_install() else { eprintln!("sound62: no SR2 install - SKIPPED"); return };
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).unwrap();
        let mut w = crate::sfx::sfx_amb::AmbWorld::default();
        for e in vpp.entries.iter().filter(|e| e.name.to_ascii_lowercase().starts_with("amb_") && e.name.to_ascii_lowercase().ends_with(".cts")) {
            let t = vpp.read(e).unwrap();
            let text = String::from_utf8_lossy(&t);
            if e.name.eq_ignore_ascii_case("amb_prison.cts") { let _ = std::fs::write("../../_engine_scratch/s62/amb_prison.cts", &t); }
            let n0 = w.ambients.len();
            crate::sfx::sfx_amb::parse_into(&mut w, &e.name, &text);
            eprintln!("sound62 amb: {} -> {} ambients", e.name, w.ambients.len() - n0);
        }
        eprintln!("sound62 amb: total {} ambients {} negatives", w.ambients.len(), w.negatives.len());
        let ward = glam::Vec3::new(1638.1, 32.0, -1070.3); // game space (tss01 local_player_start)
        let mut v = super::Sr2Voice::open().unwrap();
        let mut names = std::collections::BTreeSet::new();
        for a in &w.ambients {
            let d = (a.pos - ward).length();
            let r = crate::sfx::sfx_amb::reach(&a.shape, a.offset);
            if d > r + 150.0 { continue; }
            let wt = crate::sfx::sfx_amb::weight(&a.shape, a.pos, a.yaw, a.offset, ward);
            eprintln!("sound62 amb near: {} {} d {d:.0} reach {r:.0} w {wt:.2} {:?} emitters {:?}", a.file, a.name, a.shape, a.emitters.iter().map(|e| (e.volume, e.min_delay, e.max_delay, e.min_tod, e.max_tod, e.files.clone())).collect::<Vec<_>>());
            for e in &a.emitters { for f in &e.files { names.insert(f.clone()); } }
        }
        let mut ok = 0;
        for n in &names {
            let mut res = None;
            for b in super::SFX_BANKS { if let Some(c) = v.cue(b, n) { res = Some((b, c)); break; } }
            let Some((b, cue)) = res else { eprintln!("sound62 amb file {n}: NO CUE"); continue };
            let wi = cue.waves[0] as usize;
            let wv = v.wave(b, wi);
            match v.decode_index(b, wi) {
                Ok(c) => { let rms = (c.pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / c.pcm.len().max(1) as f64).sqrt(); if rms > 5.0 { ok += 1; }
                    eprintln!("sound62 amb file {n}: {b}/{wi} loop {} tag {:?} {:.2} s rms {rms:.0}", cue.looped, wv.as_ref().map(|w| w.tag), c.pcm.len() as f32 / 2.0 / c.sample_rate as f32); }
                Err(e) => eprintln!("sound62 amb file {n}: {b}/{wi} tag {:?} ERR {e}", wv.as_ref().map(|w| w.tag)),
            }
        }
        eprintln!("sound62 amb: {ok}/{} files decoded with signal", names.len());
    }

    /// sound62: why do some Ambients xWMA waves fail? Try every block-align x avg-bytes pair on failing waves.
    #[test]
    fn sound62_xwma() {
        if crate::saves::sr2_install().is_none() { return; }
        let mut v = super::Sr2Voice::open().unwrap();
        let mut bad = 0;
        for wi in [439usize, 810] {
            let Some((file, at, w)) = v.wave_src("Ambients", wi) else { continue };
            let mut f = std::fs::File::open(&file).unwrap();
            let mut data = vec![0u8; w.play_length as usize];
            use std::io::{Read, Seek, SeekFrom};
            f.seek(SeekFrom::Start(at)).unwrap(); f.read_exact(&mut data).unwrap();
            eprintln!("sound62 xwma {wi}: {w:?} align {} avg {} len/align {:.2} head {:02x?}", w.block_align(), w.avg_bytes(), w.play_length as f32 / w.block_align() as f32, &data[..16.min(data.len())]);
            let mut hits = Vec::new();
            let ba = w.block_align();
            for fl in 0u8..32 { for br in [12000u32, 16000, 20000, 22000, 24000, 32000, 48000] {
                if let Ok(p) = stilwater_audio::xwma_ff::decode_xwma_flags(&data, 1, w.sample_rate, ba, 0, None, fl, Some(br)) {
                    if p.len() * 3 > w.duration_samples as usize { hits.push((fl, br, p.len())); }
                }
            } }
            if hits.is_empty() { bad += 1; }
            eprintln!("sound62 xwma {wi}: dur {} hits {:?}", w.duration_samples, hits);
        }
        for wi in 0..900usize { if let Some((_, _, w)) = v.wave_src("Ambients", wi) && w.tag == 3 && (wi % 40 == 0 || w.align_field != 34) { eprintln!("sound62 xwma ref Ambients/{wi}: ch {} rate {} align_field {}", w.channels, w.sample_rate, w.align_field); } }
        if let Some(c) = v.cue("Other Streaming", "SFX_TSS01_PRISONERS_INDOOR") && let Some((_, _, w)) = v.wave_src("Other Streaming", c.waves[0] as usize) { eprintln!("sound62 xwma ref PRISONERS_INDOOR {w:?}"); }
        eprintln!("sound62 xwma: {bad} unresolved");
    }

}

// ---- carfx73 (user s72: tss01 gate police car v009 "no engine sound, no effects"): vehicle audio for sr2_carfx73.
/// carfx73: start a vehicle cue of `bank` (engine family bank, e.g. CAR_4DR_STANDARD01, or the sfx banks when None) at an
/// ENGINE-space position. `looped` forces a loop (engine layers). Returns the play handle.
pub(crate) fn veh73(bank: Option<&str>, name: &str, pos_engine: Vec3, vol: f32, pitch: f32, looped: bool) -> Option<i64> {
    with(|s| {
        s.poll();
        s.store.as_ref()?;
        let n = name.trim().to_ascii_uppercase();
        let (b, wi, lp) = match bank { Some(b) => s.resolve(&[b], &n)?, None => s.resolve(&SFX_BANKS, &n)? };
        if s.bad.contains_key(&(b.clone(), wi)) { return None; }
        let v = vol * s.xvol70(&b, &n);
        let (h, _) = s.play((b, wi), Some(pos_engine), Kind::Veh, looped || lp, v, &n)?;
        if let Some(p) = s.plays.get_mut(&h) { p.pitch = pitch.clamp(0.25, 4.0); if let Some(id) = p.id { s.out.update(id, stilwater_audio::VoiceUpdate { volume: None, pitch: Some(p.pitch), position: None }); } }
        Some(h)
    }).flatten()
}

/// carfx73: per-frame update of a vehicle play (position engine space, volume before the XACT/category gains, pitch).
pub(crate) fn veh_set73(h: i64, pos_engine: Vec3, vol: f32, pitch: f32) {
    with(|s| {
        let xv = { let Some(p) = s.plays.get(&h) else { return }; let (b, n) = (p.key.0.clone(), p.what.clone()); s.xvol70(&b, &n) };
        let Some(p) = s.plays.get_mut(&h) else { return };
        p.pos = Some(pos_engine);
        p.vol = vol * xv;
        p.pitch = pitch.clamp(0.25, 4.0);
        if let Some(id) = p.id { s.out.update(id, stilwater_audio::VoiceUpdate { volume: Some(p.vol * crate::sr2_audio67::cat_gain70(&p.what)), pitch: Some(p.pitch), position: Some(pos_engine) }); }
    });
}

/// carfx73: is a vehicle play still alive (looped = until stopped; one-shot = voice active) and started on the mixer?
pub(crate) fn veh_live73(h: i64) -> (bool, bool) {
    if h <= 0 { return (false, false); }
    with(|s| (s.playing(h), s.plays.get(&h).is_some_and(|p| p.id.is_some()))).unwrap_or((false, false))
}

/// carfx73: the decode of this play's wave failed (bank missing / bad wave) -> the caller stops retrying.
pub(crate) fn veh_bad73(h: i64) -> bool { with(|s| s.plays.get(&h).is_some_and(|p| s.bad.contains_key(&p.key))).unwrap_or(false) }

// ---- boatsnd85 (user s85: tss01 boat ride has no engine / water sound): generic loop / one-shot with a distance override.
/// boatsnd85: play `name` of `bank` (None = the sfx banks) at an ENGINE-space position (None = 2D), Veh (Sfx bus) or Amb (Ambient bus) kind,
/// `dist` = (min, max) m (retail foley.xtbl MinDist / MaxDist). Returns the play handle (update with set85, stop with stop61).
pub(crate) fn play85(bank: Option<&str>, name: &str, pos_engine: Option<Vec3>, vol: f32, pitch: f32, looped: bool, amb: bool, dist: Option<(f32, f32)>) -> Option<i64> {
    with(|s| {
        s.poll();
        s.store.as_ref()?;
        let n = name.trim().to_ascii_uppercase();
        let (b, wi, lp) = match bank { Some(b) => s.resolve(&[b], &n)?, None => s.resolve(&SFX_BANKS, &n)? };
        if s.bad.contains_key(&(b.clone(), wi)) { return None; }
        let v = vol * s.xvol70(&b, &n);
        s.dist85 = dist;
        let r = s.play((b, wi), pos_engine, if amb { Kind::Amb } else { Kind::Veh }, looped || lp, v, &n);
        s.dist85 = None;
        let (h, _) = r?;
        if let Some(p) = s.plays.get_mut(&h) { p.pitch = pitch.clamp(0.25, 4.0); if let Some(id) = p.id { s.out.update(id, stilwater_audio::VoiceUpdate { volume: None, pitch: Some(p.pitch), position: None }); } }
        Some(h)
    }).flatten()
}

/// boatsnd85: per-frame update of a play85 handle (position None = keep 2D).
pub(crate) fn set85(h: i64, pos_engine: Option<Vec3>, vol: f32, pitch: f32) {
    with(|s| {
        let xv = { let Some(p) = s.plays.get(&h) else { return }; let (b, n) = (p.key.0.clone(), p.what.clone()); s.xvol70(&b, &n) };
        let Some(p) = s.plays.get_mut(&h) else { return };
        if pos_engine.is_some() { p.pos = pos_engine; }
        p.vol = vol * xv;
        p.pitch = pitch.clamp(0.25, 4.0);
        if let Some(id) = p.id { s.out.update(id, stilwater_audio::VoiceUpdate { volume: Some(p.vol * crate::sr2_audio67::cat_gain70(&p.what)), pitch: Some(p.pitch), position: pos_engine }); }
    });
}

// amb87: accessors for sr2_amb87 (district ambience beds).
pub(crate) fn dur87(h: i64) -> f32 { with(|s| s.plays.get(&h).map_or(0.0, |p| p.dur)).unwrap_or(0.0) } // amb87
pub(crate) fn bad87(h: i64) -> bool { with(|s| s.plays.get(&h).is_some_and(|p| s.bad.contains_key(&p.key))).unwrap_or(false) } // amb87: decode failed (xWMA)

/// lip91: (seconds since the play was queued, RMS 0..1 of the decoded PCM over 50 ms at that time) of a playing handle;
/// None = not playing / not decoded yet (read-only accessor for sr2_lip91 mouth sync). // lip91
pub(crate) fn env91(h: i64) -> Option<(f32, f32)> {
    if h <= 0 { return None; }
    with(|s| {
        if !s.playing(h) { return None; }
        let p = s.plays.get(&h)?;
        p.id.as_ref()?;
        let c = s.cache.get(&p.key)?;
        let t = p.t0.elapsed().as_secs_f32();
        let ch = c.channels.max(1) as usize;
        let i0 = (t * c.sample_rate as f32) as usize * ch;
        let n = (0.05 * c.sample_rate as f32) as usize * ch;
        let w = c.pcm.get(i0.min(c.pcm.len())..(i0 + n).min(c.pcm.len()))?;
        if w.is_empty() { return Some((t, 0.0)); }
        let e = w.iter().map(|&x| { let f = x as f32 / 32768.0; f * f }).sum::<f32>() / w.len() as f32;
        Some((t, e.sqrt()))
    }).flatten()
}
