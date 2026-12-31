// SPDX-License-Identifier: Apache-2.0
//! sr2audio57: Saints Row 2 voice audio in SR2 mode (cutscene dialogue, NPC barks) + the Voice-slider bus
//! for every cutscene voice (SR1 too).
//!
//! Retail data (VERIFIED, notes docs/agent_notes/sr2audio57.md): voice waves are xWMA in little-endian XACT
//! `WBND` banks (music3/music4/audio.vpp_pc, raw members); banks carry no names, the name -> wave index map
//! is meshes.vpp_pc `audio_boot.idx_map`; decode = FFmpeg wmav2 (stilwater_audio::xwma_ff).
//! Cutscene soundtrack `<X>` (cutscene xtbl `<Soundtrack>`) = cutscene_voice.xtbl stems
//! `CUT_<X>_0..8` in SR2_CUTSCENES, all as long as the scene: 0/1 stereo music+effects, 2 mono (silent in
//! TSSP01), 3..8 mono full dialogue mixes that differ only in the player's lines = the six player voices
//! (3/4/5 male F0 124/124/131 Hz, 6/7/8 female 204/222/212 Hz, measured). Which stem = which race is
//! GUESSED (order WM, BM, HM, WF, BF, HF); the gender split is measured.
//! STILWATER_SR2VOX57=0 = old (silent SR2 cutscenes, no SR2 barks); STILWATER_CSVOX57=0 = old SR1 cutscene bus.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, channel};
use stilwater_audio::{AudioOutput, AudioOutputConfig, Bus, SoundClip, VoiceId, VoiceSpec};

pub(crate) fn on() -> bool {
    !std::env::var("STILWATER_SR2VOX57").is_ok_and(|v| v.trim() == "0") && !crate::audio::disabled()
}

/// SR1 fix: cutscene stems follow the Options Voice slider even when the ped voice runtime is not running.
pub(crate) fn csvox_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(csvox_on_raw146); } csvox_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn csvox_on_raw146() -> bool {
    !std::env::var("STILWATER_CSVOX57").is_ok_and(|v| v.trim() == "0")
}

static BUS_SENT: AtomicU32 = AtomicU32::new(u32::MAX);

/// Push the Options Voice slider (ped_audio VOX55 value) onto the shared mixer's Voice bus when it changed.
/// audio71: the fail screen set the voice bus to 0 -> re-send the cutscene/voice level on the next voice_bus57.
pub(crate) fn voice_bus_dirty71() { BUS_SENT.store(u32::MAX, Ordering::Relaxed); }

pub(crate) fn voice_bus57(out: &AudioOutput) {
    let v = crate::ped_audio::voice_volume55();
    let bits = v.to_bits();
    if BUS_SENT.swap(bits, Ordering::Relaxed) != bits {
        log::info!("sr2audio57: voice bus volume -> {v:.2} (cutscene)");
        out.set_bus_volume(Bus::Voice, v);
    }
}

/// One SR2 wave bank inside a vpp (raw member): file, member offset, parsed header.
struct Bank {
    file: PathBuf,
    base: u64,
    bank: sr_xact::sr2pc::PcWaveBank,
}

/// SR2 voice store: idx map + opened banks (blocking; use from worker threads).
pub(crate) struct Sr2Voice {
    dir: PathBuf,
    pub idx: sr_xact::sr2pc::IdxMap,
    banks: HashMap<String, Option<Bank>>,
    /// sound61: parsed `<bank>.xsb` (cue index -> wave indices)
    xsb: HashMap<String, Option<sr_xact::sr2xsb::PcSoundBank>>,
}

impl Sr2Voice {
    pub(crate) fn open() -> Result<Self, String> {
        let dir = crate::saves::sr2_install().ok_or("no SR2 install")?;
        let meshes = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("meshes.vpp_pc")).map_err(|e| format!("meshes.vpp_pc: {e}"))?;
        let e = meshes.find("audio_boot.idx_map").ok_or("audio_boot.idx_map missing")?;
        let t = meshes.read(e).map_err(|e| format!("idx_map: {e}"))?;
        let mut idx = sr_xact::sr2pc::IdxMap::parse(&String::from_utf8_lossy(&t));
        // sound61: level banks (Ambients) are named in audio_level.idx_map
        if let Some(e) = meshes.find("audio_level.idx_map") && let Ok(t) = meshes.read(e) {
            for (k, v) in sr_xact::sr2pc::IdxMap::parse(&String::from_utf8_lossy(&t)).banks { idx.banks.entry(k).or_insert(v); }
        }
        Ok(Self { dir, idx, banks: HashMap::new(), xsb: HashMap::new() })
    }

    fn bank(&mut self, name: &str) -> Option<&Bank> {
        let key = name.to_ascii_lowercase();
        if !self.banks.contains_key(&key) {
            let b = Self::find_bank(&self.dir, name);
            match &b {
                Some(b) => log::info!("sr2audio57: bank {name}: {} waves in {}", b.bank.waves.len(), b.file.display()),
                None => log::warn!("sr2audio57: bank {name} not found"),
            }
            self.banks.insert(key.clone(), b);
        }
        self.banks.get(&key).and_then(|b| b.as_ref())
    }

    fn find_bank(dir: &Path, name: &str) -> Option<Bank> {
        let member = format!("{name}.xwb");
        for v in ["music4.vpp_pc", "music3.vpp_pc", "music2.vpp_pc", "music1.vpp_pc", "audio.vpp_pc"] {
            let file = dir.join(v);
            let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(&file) else { continue };
            let Some(e) = vpp.find(&member) else { continue };
            if e.is_compressed() {
                // small zlib banks: none of the voice banks are (VERIFIED raw), skip
                continue;
            }
            let mut f = std::fs::File::open(&file).ok()?;
            let mut first = [0u8; 0x34];
            f.seek(SeekFrom::Start(e.offset)).ok()?;
            f.read_exact(&mut first).ok()?;
            let hl = sr_xact::sr2pc::PcWaveBank::header_len(&first)?;
            let mut head = vec![0u8; hl];
            f.seek(SeekFrom::Start(e.offset)).ok()?;
            f.read_exact(&mut head).ok()?;
            let bank = sr_xact::sr2pc::PcWaveBank::parse(&head).ok()?;
            return Some(Bank { file, base: e.offset, bank });
        }
        None
    }

    /// Decode wave `name` (e.g. CUT_TSSP01_SCENE01_3.wav) of `bank` to a stereo clip (mono duplicated).
    pub(crate) fn decode(&mut self, bank: &str, name: &str) -> Result<SoundClip, String> {
        let wi = self.idx.index(bank, name).ok_or_else(|| format!("{bank}/{name}: not in idx map"))?;
        self.decode_index(bank, wi)
    }

    pub(crate) fn decode_index(&mut self, bank: &str, wi: usize) -> Result<SoundClip, String> {
        let (file, at, w) = self.wave_src(bank, wi).ok_or_else(|| format!("{bank}: bank / wave {wi} not found"))?;
        decode_wave(bank, wi, &file, at, &w)
    }

    /// radio181: the wave behind a song's file name in a MUS bank. idx_map numbers are CUE indices; the bank's .xsb leads to the
    /// wave (VERIFIED: only that way the wave lengths agree with music.xtbl Play_Time; `decode` takes the number as a wave index).
    pub(crate) fn song181(&mut self, bank: &str, name: &str) -> Option<usize> { self.cue(bank, name)?.waves.first().map(|&w| w as usize) }
    /// radio181: length (None = not in the banks) and XACT sound volume byte of a song.
    pub(crate) fn seconds181(&mut self, bank: &str, name: &str) -> Option<(f32, u8)> { let v = self.cue(bank, name)?.volume; let i = self.song181(bank, name)?; self.wave(bank, i).map(|w| (w.seconds(), v)) }

    /// radio181 test control: length when the idx_map number is (wrongly) taken as a wave index; None where both agree.
    #[cfg(test)]
    pub(crate) fn cue_as_wave181(&mut self, bank: &str, name: &str) -> Option<f32> { let i = self.idx.index(bank, name)?; if self.song181(bank, name)? == i { return None; } self.wave(bank, i).map(|w| w.seconds()) }
    /// play180 (tests): the wave is in the idx map and its bank.
    #[cfg(test)]
    pub(crate) fn wave_index180(&mut self, bank: &str, name: &str) -> Option<usize> { let i = self.song181(bank, name)?; self.wave_src(bank, i).map(|_| i) }

    /// sound61: where wave `wi` of `bank` lives (vpp file, absolute data offset, header) - for worker decodes.
    pub(crate) fn wave_src(&mut self, bank: &str, wi: usize) -> Option<(PathBuf, u64, sr_xact::sr2pc::PcWave)> {
        let b = self.bank(bank)?;
        let w = b.bank.waves.get(wi)?.clone();
        Some((b.file.clone(), b.base + b.bank.data_offset + w.play_offset as u64, w))
    }
}

/// Decode one wave (xWMA / sound61: XACT ADPCM, PCM16) read from `file` at `at` to a stereo clip.
pub(crate) fn decode_wave(bank: &str, wi: usize, file: &Path, at: u64, w: &sr_xact::sr2pc::PcWave) -> Result<SoundClip, String> {
    {
        let w = w.clone();
        if !w.is_xwma() && w.tag != 2 && w.tag != 0 {
            return Err(format!("{bank}/{wi}: codec tag {} not xWMA", w.tag));
        }
        let mut f = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let mut data = vec![0u8; w.play_length as usize];
        f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        f.read_exact(&mut data).map_err(|e| e.to_string())?;
        let pcm = match w.tag {
            // sound61: XACT ADPCM (tag 2) / PCM16 (tag 0)
            2 => sr_xact::msadpcm::decode(&data, w.channels, sr_xact::msadpcm::xact_block_align(w.align_field, w.channels), Some(w.duration_samples as usize)),
            0 => data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect(),
            _ => decode_xwma(&data, w.channels, w.sample_rate, w.block_align(), w.avg_bytes(), Some(w.duration_samples as usize))?,
        };
        let pcm = if w.channels == 1 { pcm.iter().flat_map(|&s| [s, s]).collect() } else { pcm };
        Ok(SoundClip { pcm, sample_rate: w.sample_rate, channels: 2, loop_start: 0, loop_end: None })
    }
}

impl Sr2Voice {
    /// sound61: the parsed `<bank>.xsb` (audio.vpp_pc member), cached.
    pub(crate) fn sound_bank(&mut self, bank: &str) -> Option<&sr_xact::sr2xsb::PcSoundBank> {
        let key = bank.to_ascii_lowercase();
        if !self.xsb.contains_key(&key) {
            let member = format!("{bank}.xsb");
            let mut got = None;
            for v in ["audio.vpp_pc", "music4.vpp_pc", "music3.vpp_pc"] {
                let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(self.dir.join(v)) else { continue };
                let Some(e) = vpp.find(&member) else { continue };
                match vpp.read(e).map_err(|e| e.to_string()).and_then(|d| sr_xact::sr2xsb::PcSoundBank::parse(&d)) {
                    Ok(b) => { log::info!("sound61: sound bank {bank}: {} cues ({v})", b.cues.len()); got = Some(b); }
                    Err(e) => log::warn!("sound61: sound bank {bank}: {e}"),
                }
                break;
            }
            self.xsb.insert(key.clone(), got);
        }
        self.xsb.get(&key).and_then(|b| b.as_ref())
    }

    /// sound61: cue `name` of `bank` (idx map cue index -> xsb cue: wave variations, loop flag).
    pub(crate) fn cue(&mut self, bank: &str, name: &str) -> Option<sr_xact::sr2xsb::PcCue> {
        let ci = self.idx.index(bank, name)?;
        self.sound_bank(bank)?.cues.get(ci).cloned()
    }

    /// sound61: wave header (duration without decoding).
    pub(crate) fn wave(&mut self, bank: &str, wi: usize) -> Option<sr_xact::sr2pc::PcWave> {
        self.bank(bank)?.bank.waves.get(wi).cloned()
    }
}

fn decode_xwma(data: &[u8], ch: u8, rate: u32, align: u32, avg: u32, max: Option<usize>) -> Result<Vec<i16>, String> {
    #[cfg(windows)]
    { stilwater_audio::xwma_ff::decode_xwma(data, ch, rate, align, avg, max) }
    #[cfg(not(windows))]
    { let _ = (data, ch, rate, align, avg, max); Err("xWMA decode needs the Windows FFmpeg build".into()) }
}

/// Player voice variant 0..5 (stem 3 + n): STILWATER_SR2_PVOICE, else from the SR2 look preset
/// (GUESSED race order white, black, hispanic; gender VERIFIED by F0).
pub(crate) fn player_voice() -> usize {
    if let Some(v) = std::env::var("STILWATER_SR2_PVOICE").ok().and_then(|v| v.trim().parse::<usize>().ok()) {
        return v.min(5);
    }
    let look = crate::sr2_player::load_look();
    if crate::sr2_morph60::on() && let Some(v) = look.voice { return v.clamp(0, 5) as usize; } // sr2morph60: creator voice pick
    let p = look.preset.to_ascii_lowercase();
    let race = if p.contains("black") { 1 } else if p.contains("hispanic") || p.contains("latin") { 2 } else { 0 };
    if p.starts_with("female") { 3 + race } else { race }
}

/// The stems of soundtrack `st` to play together: CUT_<st>_k for every k in the idx map; with the 9-stem
/// layout, 0..2 + the player voice stem (3 + player_voice()).
pub(crate) fn cs_stems(idx: &sr_xact::sr2pc::IdxMap, st: &str, pv: usize) -> Vec<String> {
    cs_stems_x(idx, st, pv, None)
}

/// isnd86f: retail common.vpp_pc cutscene_voice.xtbl `<Voice><Name>st</Name>` -> its `<Filename>` list (upper case, no .wav).
/// VERIFIED: TSSP_INTRO_SCENE02 -> cut_tssp_intro02_0..3.wav (the TSSP-INTRO2 soundtrack; name != CUT_<st>_k), SOS11_COLLISION ->
/// CUT_SOS_COLLISION_k; the other 86 SR2_CUTSCENES voices follow CUT_<st>_k.
pub(crate) fn isnd86_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(isnd86_on_raw146); } isnd86_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn isnd86_on_raw146() -> bool { !std::env::var("STILWATER_ISND86").is_ok_and(|v| v.trim() == "0") }

pub(crate) fn voice_xtbl_stems(xtbl: &str, st: &str) -> Option<Vec<String>> {
    let up = xtbl.to_ascii_uppercase();
    let key = format!("<NAME>{}</NAME>", st.trim().to_ascii_uppercase());
    let mut at = 0;
    while let Some(i) = up[at..].find(&key) {
        let i = at + i;
        at = i + key.len();
        // must be the Voice's own name (followed by AudioBanks), not a nested name
        let end = up[i..].find("</VOICE>").map(|e| i + e).unwrap_or(up.len());
        let body = &xtbl[i..end];
        if !body.to_ascii_uppercase().contains("<AUDIOBANKS>SR2_CUTSCENES</AUDIOBANKS>") { continue; }
        let v: Vec<String> = body.split("<Filename>").skip(1).filter_map(|f| f.split("</Filename>").next())
            .map(|f| { let f = f.trim().to_ascii_uppercase(); f.strip_suffix(".WAV").map(str::to_string).unwrap_or(f) }).collect();
        if !v.is_empty() { return Some(v); }
    }
    None
}

/// isnd86f: read cutscene_voice.xtbl from the SR2 install (common.vpp_pc).
pub(crate) fn read_cutscene_voice_xtbl() -> Option<String> {
    let dir = crate::saves::sr2_install()?;
    let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("common.vpp_pc")).ok()?;
    let e = vpp.find("cutscene_voice.xtbl")?;
    vpp.read(e).ok().map(|d| String::from_utf8_lossy(&d).into_owned())
}

/// cs_stems with the retail cutscene_voice.xtbl text (isnd86f): its Filename list wins when every name is in the idx map.
pub(crate) fn cs_stems_x(idx: &sr_xact::sr2pc::IdxMap, st: &str, pv: usize, xtbl: Option<&str>) -> Vec<String> {
    if isnd86_on() && let Some(x) = xtbl && let Some(v) = voice_xtbl_stems(x, st) {
        let ok: Vec<String> = v.iter().filter(|n| idx.index("SR2_CUTSCENES", n).is_some()).cloned().collect();
        if ok.len() == v.len() {
            log::info!("isnd86f: soundtrack {st} -> retail cutscene_voice.xtbl stems {ok:?}");
            return if ok.len() == 9 { ok.into_iter().enumerate().filter(|(k, _)| *k < 3 || *k == 3 + pv).map(|(_, n)| n).collect() } else { ok };
        }
        log::warn!("isnd86f: soundtrack {st}: xtbl stems {v:?} not all in the idx map ({} ok) -> name pattern", ok.len());
    }
    let mut all: Vec<String> = (0..16).map(|k| format!("CUT_{}_{k}", st.to_ascii_uppercase())).take_while(|n| idx.index("SR2_CUTSCENES", n).is_some()).collect();
    // intro86e: TSSP-INTRO2 soundtrack 'TSSP_INTRO_SCENE02' lives in SR2_CUTSCENES as CUT_TSSP_INTRO02_0..3 (VERIFIED idx_map)
    if all.is_empty() && crate::sr2_cutscene::intro86_on() && st.to_ascii_uppercase().contains("_SCENE") {
        let alt = st.to_ascii_uppercase().replace("_SCENE", "");
        all = (0..16).map(|k| format!("CUT_{alt}_{k}")).take_while(|n| idx.index("SR2_CUTSCENES", n).is_some()).collect();
    }
    if all.len() == 9 { all.into_iter().enumerate().filter(|(k, _)| *k < 3 || *k == 3 + pv).map(|(_, n)| n).collect() } else { all }
}

type Decoded = Result<Vec<(String, SoundClip)>, String>;

/// SR2 cutscene soundtrack player (driven by the cutscene clock).
pub(crate) struct Sr2CsVoice {
    pub soundtrack: String,
    rx: Option<Receiver<Decoded>>,
    clips: Vec<(String, SoundClip)>,
    out: Option<AudioOutput>,
    voices: Vec<VoiceId>,
    /// (cutscene t at start, wall clock at start) of the playing stems.
    anchor: Option<(f32, std::time::Instant)>,
    done: bool,
    resync86: Option<std::time::Instant>, // fix86g: last resync (rate limit)
}

impl Sr2CsVoice {
    pub(crate) fn new(soundtrack: &str) -> Self {
        let mut s = Self { soundtrack: soundtrack.to_string(), rx: None, clips: Vec::new(), out: None, voices: Vec::new(), anchor: None, done: false, resync86: None };
        if soundtrack.is_empty() { s.done = true; return s; }
        let (tx, rx) = channel();
        let st = soundtrack.to_string();
        if std::thread::Builder::new().name("sr2-cs-voice".into()).spawn(move || { let _ = tx.send(decode_soundtrack(&st)); }).is_ok() {
            s.rx = Some(rx);
        }
        s
    }

    /// Per frame: `t` = cutscene clock, `playing` = running, `done` = ended / skipped.
    pub(crate) fn update(&mut self, t: f32, playing: bool, done: bool) {
        if let Some(rx) = &self.rx && let Ok(r) = rx.try_recv() {
            self.rx = None;
            match r { Ok(c) => self.clips = c, Err(e) => { log::warn!("sr2audio57: cutscene {}: {e}", self.soundtrack); self.done = true; } }
        }
        if done { self.stop(); return; }
        if self.done || self.clips.is_empty() { return; }
        let out = self.out.get_or_insert_with(|| AudioOutput::start(AudioOutputConfig::default()));
        voice_bus57(out);
        // expected stem time now vs cutscene clock: (re)start on first play, after a pause / seek (> 0.25 s drift)
        let heard = self.anchor.map(|(t0, w)| t0 + w.elapsed().as_secs_f32());
        let drift = heard.map(|h| (h - t).abs());
        if !playing {
            if !self.voices.is_empty() { self.halt(); log::info!("sr2audio57: cutscene {} paused at {t:.2}", self.soundtrack); }
            return;
        }
        if !self.voices.is_empty() && drift.is_some_and(|d| d < 0.25) { return; }
        // fix86g: never restart the stems more than once per 2 s for a small drift (a slow cutscene clock used to restart them every ~1 s = stutter)
        if crate::sr2_cutscene::fix86g_on() && !self.voices.is_empty() && drift.is_some_and(|d| d < 1.0) && self.resync86.is_some_and(|r| r.elapsed().as_secs_f32() < 2.0) { return; }
        if !self.voices.is_empty() { self.resync86 = Some(std::time::Instant::now()); } // fix86g
        if !self.voices.is_empty() { log::info!("sr2audio57: cutscene {} resync (drift {:.2} s) at {t:.2}", self.soundtrack, drift.unwrap_or(0.0)); self.halt(); }
        if self.anchor.is_some() && self.voices.is_empty() && heard.is_some() && t >= self.end_t() { return; }
        let lead = crate::cutscene::audio_cs::OUTPUT_LATENCY; // same device-buffer lead as SR1 (motion12)
        let out = self.out.as_mut().unwrap();
        for (name, c) in &self.clips {
            let start = (((t.max(0.0) + lead) * c.sample_rate as f32) as usize * 2).min(c.pcm.len());
            let pcm = c.pcm[start - start % 2..].to_vec();
            if pcm.len() < 2 { continue; }
            match out.play(VoiceSpec { pcm, sample_rate: c.sample_rate, volume: 1.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 }) {
                Ok(id) => self.voices.push(id),
                Err(e) => log::warn!("sr2audio57: {name}: {e}"),
            }
        }
        self.anchor = Some((t.max(0.0), std::time::Instant::now()));
        log::info!("sr2audio57: cutscene {} playing {} stems from {t:.2} s", self.soundtrack, self.voices.len());
    }

    fn end_t(&self) -> f32 {
        self.clips.iter().map(|(_, c)| c.pcm.len() as f32 / 2.0 / c.sample_rate.max(1) as f32).fold(0.0, f32::max)
    }

    fn halt(&mut self) {
        if let Some(o) = &self.out { for v in self.voices.drain(..) { o.stop(v); } }
        self.voices.clear();
        self.anchor = None;
    }

    pub(crate) fn stop(&mut self) {
        if !self.voices.is_empty() { log::info!("sr2audio57: cutscene {} stopped", self.soundtrack); }
        self.halt();
        self.done = true;
    }

    /// Decoded and ready (or failed / nothing to play).
    #[allow(dead_code)]
    pub(crate) fn ready(&self) -> bool { self.rx.is_none() }
}

impl Drop for Sr2CsVoice {
    fn drop(&mut self) { self.stop(); }
}

/// Worker: decode the soundtrack stems with stats.
pub(crate) fn decode_soundtrack(st: &str) -> Decoded {
    let t0 = std::time::Instant::now();
    let mut v = Sr2Voice::open()?;
    let pv = player_voice();
    let xt = if isnd86_on() { read_cutscene_voice_xtbl() } else { None }; // isnd86f
    if isnd86_on() && xt.is_none() { log::warn!("isnd86f: cutscene_voice.xtbl not readable -> CUT_<soundtrack>_k names"); }
    let stems = cs_stems_x(&v.idx, st, pv, xt.as_deref());
    if stems.is_empty() { return Err(format!("no CUT_{st}_* stems in SR2_CUTSCENES")); }
    let mut out = Vec::new();
    for n in stems {
        match v.decode("SR2_CUTSCENES", &n) {
            Ok(c) => {
                let frames = c.pcm.len() / 2;
                let peak = c.pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                let rms = (c.pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / c.pcm.len().max(1) as f64).sqrt();
                log::info!("sr2audio57: {st} stem {n} wave {:?} -> {frames} frames ({:.2} s) peak {peak} rms {rms:.0}", v.idx.index("SR2_CUTSCENES", &n), frames as f32 / c.sample_rate as f32);
                out.push((n, c));
            }
            Err(e) => log::warn!("sr2audio57: {e}"),
        }
    }
    log::info!("sr2audio57: {st}: {} stems (player voice {pv}) decoded in {:.2} s", out.len(), t0.elapsed().as_secs_f32());
    if out.is_empty() { Err(format!("{st}: nothing decoded")) } else { Ok(out) }
}

/// The one-line hook for sr2_cutscene.rs (owned by sr2mission57): creates the player on the first frame
/// that knows the soundtrack, then follows the clock.
pub(crate) fn cs_hook(slot: &mut Option<Sr2CsVoice>, soundtrack: Option<&str>, t: f32, playing: bool, done: bool) {
    if !on() { return; }
    if slot.is_none() && let Some(st) = soundtrack { *slot = Some(Sr2CsVoice::new(st)); }
    if let Some(v) = slot.as_mut() { v.update(t, playing, done); }
}

/// `--sr2-vox-test <soundtrack> [wav dir]`: decode the stems (stats in the log), optionally write wavs.
pub(crate) fn vox_test(st: &str, wav: Option<&str>) -> Result<(), String> {
    let clips = decode_soundtrack(st)?;
    if let Some(dir) = wav {
        let _ = std::fs::create_dir_all(dir);
        for (n, c) in &clips {
            let mut b: Vec<u8> = Vec::with_capacity(44 + c.pcm.len() * 2);
            let data = (c.pcm.len() * 2) as u32;
            b.extend_from_slice(b"RIFF"); b.extend_from_slice(&(36 + data).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&2u16.to_le_bytes());
            b.extend_from_slice(&c.sample_rate.to_le_bytes()); b.extend_from_slice(&(c.sample_rate * 4).to_le_bytes());
            b.extend_from_slice(&4u16.to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
            b.extend_from_slice(b"data"); b.extend_from_slice(&data.to_le_bytes());
            for s in &c.pcm { b.extend_from_slice(&s.to_le_bytes()); }
            let _ = std::fs::write(Path::new(dir).join(format!("{n}.wav")), &b);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    /// sr2audio57: TSSP01_SCENE01 stems through the game-side store (idx map + bank lookup + decode).
    #[test]
    fn sr2audio57_cs_decode() {
        if crate::saves::sr2_install().is_none() { eprintln!("sr2audio57: no SR2 install - SKIPPED"); return; }
        let c = super::decode_soundtrack("TSSP01_SCENE01").unwrap();
        let names: Vec<&str> = c.iter().map(|(n, _)| n.as_str()).collect();
        eprintln!("sr2audio57 test: stems {names:?}");
        assert_eq!(c.len(), 4);
        for (_, k) in &c { assert_eq!(k.pcm.len() / 2, 4108288); }
    }

    /// isnd86f: TSSP-INTRO2 audio probe: retail xtbl soundtrack mapping (cutscene / voice xtbls mentioning INTRO), SR2_CUTSCENES
    /// INTRO waves, subtitle times + text, stem WAVs to _engine_scratch/s86/isnd86f (offline onset analysis).
    #[test]
    #[ignore]
    fn isnd86_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../../_engine_scratch/s86/isnd86f");
        std::fs::create_dir_all(&out).unwrap();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if !l.ends_with(".xtbl") || !(l.contains("voice") || l.contains("cutscene") || l.contains("intro") || l.contains("audio") || l.contains("music")) { continue; }
                let Ok(d) = v.read(e) else { continue };
                let s = String::from_utf8_lossy(&d).to_string();
                let up = s.to_ascii_uppercase();
                let mut at = 0; let mut n = 0;
                while let Some(i) = up[at..].find("INTRO") { let i = at + i; let a = s[..i].char_indices().rev().nth(200).map(|x| x.0).unwrap_or(0); let b = (i + 300).min(s.len()); let b = (b..s.len()).find(|&k| s.is_char_boundary(k)).unwrap_or(s.len()); println!("isnd86 xtbl {vn} {} @{i}: {}", e.name, s[a..b].split_whitespace().collect::<Vec<_>>().join(" ")); at = i + 5; n += 1; if n >= 12 { break; } }
                if l.contains("cutscene") && l.contains("voice") || l == "cutscene.xtbl" { let _ = std::fs::write(out.join(&e.name), &d); }
            }
        }
        if let Ok(v) = super::Sr2Voice::open() {
            for (b, m) in &v.idx.banks { let mut n: Vec<(&String, &usize)> = m.iter().filter(|(k, _)| { let k = k.to_ascii_uppercase(); k.contains("INTRO") || k.contains("TSSP") }).collect(); n.sort(); for (k, i) in n { println!("isnd86 idx {b} {k} {i}"); } }
        }
        let mut strings = std::collections::HashMap::new();
        if let Some(d) = inst.read("voice_script_US.le_strings") { crate::sr2_cutscene::load_le_strings(&d, &mut strings); }
        if let Some(x) = inst.read("TSSP-INTRO2.xtbl") && let Ok(def) = crate::sr2_cutscene::parse_def(&x) {
            println!("isnd86 def {} soundtrack '{}' shots {}", def.name, def.soundtrack, def.shots.len());
            for sh in &def.shots { for a in &sh.audios { println!("isnd86 sub t {:.2} dur {:.2} {} = {:?}", a.delay / crate::sr2_cutscene::FPS, a.dur / crate::sr2_cutscene::FPS, a.key, strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(&a.key))); } }
            println!("isnd86 stems {:?}", super::Sr2Voice::open().map(|v| super::cs_stems(&v.idx, &def.soundtrack, 0)));
            let xt = super::read_cutscene_voice_xtbl();
            println!("isnd86 xtbl stems {:?} / {:?}", xt.as_deref().and_then(|x| super::voice_xtbl_stems(x, &def.soundtrack)), super::Sr2Voice::open().map(|v| super::cs_stems_x(&v.idx, &def.soundtrack, 0, xt.as_deref())));
            println!("isnd86 xtbl TSSP01_SCENE01 {:?}", xt.as_deref().and_then(|x| super::voice_xtbl_stems(x, "TSSP01_SCENE01")));
            super::vox_test(&def.soundtrack, Some(out.to_str().unwrap())).unwrap();
        }
    }
}
