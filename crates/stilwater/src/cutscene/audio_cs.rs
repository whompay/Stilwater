// SPDX-License-Identifier: Apache-2.0
//! cutscene10: cutscene soundtrack playback. The scene cue (cutscene.xtbl
//! `<Soundtrack><Audio>`, e.g. `TSS_INTRO`) lives in the `CUTSCENES` XACT
//! bank (real_foley_streaming.vpp_xbox2, s9-csaudio). Decoded on a worker
//! thread with stilwater-audio's SoundStore, started at the cutscene clock,
//! stopped on skip / end. On by default; STILWATER_CS_AUDIO=0 disables.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use stilwater_audio::{AudioOutput, AudioOutputConfig, SoundClip, VoiceId, VoiceSpec};

pub const BANK: &str = "CUTSCENES";

pub fn enabled() -> bool {
    // cutscene10: ON by default (decode VERIFIED by logs); STILWATER_CS_AUDIO=0 or STILWATER_AUDIO=0 turns it off.
    // motion12: STILWATER_CS_AUDIO=1 forces it on in --flow-test too (audio-sync check of a full intro).
    let forced = std::env::var("STILWATER_CS_AUDIO").is_ok_and(|v| v == "1");
    !std::env::var("STILWATER_CS_AUDIO").is_ok_and(|v| v == "0") && (forced || !std::env::args().any(|a| a == "--flow-test")) && !crate::audio::disabled()
}

pub struct CsAudio {
    pub cue: String,
    rx: Option<Receiver<Result<(Vec<(String, SoundClip)>, Vec<f32>), String>>>, // front26: + gunshot onsets
    clips: Vec<(String, SoundClip)>,
    /// front26 (user s25 item 5): gunshot times (cutscene s) found in the soundtrack (`gun_onsets`), ascending.
    pub onsets: Vec<f32>,
    out: Option<AudioOutput>,
    voices: Vec<VoiceId>,
    done: bool,
    /// motion12: audio clock anchor (start t, device frames at play, device rate, last stem end t).
    sync: Option<(f32, u64, u32, f32)>, // (t0 + lead, fw0, rate, end_t)
}

/// motion12: output latency of the shared-mode device buffer (stilwater-audio wasapi.rs asks for 100 ms and the
/// mixer keeps it full). GUESSED = the requested buffer length; the real GetBufferSize is not exported.
pub const OUTPUT_LATENCY: f32 = 0.10;

/// csaud130 (SR1_ISSUES #169 + USER s130 'missing audio in most cutscenes'): 41 of 99 cutscenes had NO soundtrack
/// because their cue name does not follow `CUT_<cue>[_V<n>]_<k>` (VERIFIED census of cutscene.xtbl vs CUTSCENES.xsb):
/// TSS_MAINSTORYINTRO = CUT_TSS_MAINSTORY_INTRO, TSS_FINALPT1 = CUT_TSS_FINAL01_V4, VK03A_SCENE01 = CUT_VK03A_SCENE1,
/// 'LC04 TRUCK LOAD' = CUT_LC04_TRUCKLOAD_V3, all activity intros 'CS Chop Shop Chinatown' = CUT_CHOPSHOP_CHINATOWN_V3.
/// When the old rule finds nothing: loose match (case, spaces/underscores, zero padding, 'CS ' prefix, 'PT' ignored;
/// VERIFIED no two bank soundtracks share a key) + 7 retail misspellings. Old results are never changed.
/// STILWATER_CSAUD130=0 = old.
pub fn csaud130_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(csaud130_on_raw146); } csaud130_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn csaud130_on_raw146() -> bool {
    !std::env::var("STILWATER_CSAUD130").is_ok_and(|v| v == "0")
}

/// csaud130: retail cue -> bank soundtrack base where the names differ by more than spelling rules (VERIFIED bank names;
/// the scene for DRUGDEAL_SUBURBS is GUESSED from the name: the only suburbs drug soundtrack in the bank).
const CSAUD130_ALIAS: &[(&str, &str)] = &[
    ("CS Drugtraffic Factory", "DRUGTRAFF_FACTORY"),
    ("CS Drugtraffic Museum", "DRUGTRAFF_MUSEUM"),
    ("CS Drugtraffic Suburbs", "DRUGDEAL_SUBURBS"),
    ("CS Escort Suburbs", "ESCORT_WRSUBURBS"),
    ("CS Hijacking Truckyard", "HIGHJACKING_TRUCKYARD"),
    ("CS Insurance Barrio", "INSURANCE_BARRIO_2"),
    ("CS Vandalism Trainyard", "VANDALISM_TRAINYRD"),
];

/// csaud130: comparison key: upper case, 'CS ' prefix dropped, only letters/digits, 'PT' dropped, digit runs unpadded.
fn csaud130_key(s: &str) -> String {
    let u = s.trim().to_ascii_uppercase();
    let u = u.strip_prefix("CS ").unwrap_or(&u);
    let a: String = u.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    let a = a.replace("PT", "");
    let mut out = String::new();
    let mut digits = String::new();
    for c in a.chars().chain(std::iter::once('\0')) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            let t = digits.trim_start_matches('0');
            out.push_str(if t.is_empty() { "0" } else { t });
            digits.clear();
        }
        if c != '\0' {
            out.push(c);
        }
    }
    out
}

/// csaud130: stems of `cue` by the loose key (highest V wins, sorted), after the alias table.
fn csaud130_stems(names: &[&str], cue: &str) -> Vec<String> {
    let want = CSAUD130_ALIAS.iter().find(|(a, _)| a.eq_ignore_ascii_case(cue.trim())).map_or(cue, |(_, b)| b);
    let want = csaud130_key(want);
    let mut best: Option<(u32, Vec<String>)> = None;
    for n in names {
        let u = n.to_ascii_uppercase();
        let Some(rest) = u.strip_prefix("CUT_") else { continue };
        let Some((rest, k)) = rest.rsplit_once('_') else { continue };
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let (base, ver) = match rest.rsplit_once('_') {
            Some((b, v)) if v.len() > 1 && v.starts_with('V') && v[1..].bytes().all(|c| c.is_ascii_digit()) => (b, v[1..].parse::<u32>().unwrap_or(0)),
            _ => (rest, 0),
        };
        if csaud130_key(base) != want {
            continue;
        }
        match &mut best {
            Some((bv, list)) if *bv == ver => list.push(n.to_string()),
            Some((bv, _)) if *bv > ver => {}
            _ => best = Some((ver, vec![n.to_string()])),
        }
    }
    let mut v = best.map(|b| b.1).unwrap_or_default();
    v.sort();
    if !v.is_empty() {
        log::info!("csaud130: cue {cue:?} -> {} stems by loose match ({} ..)", v.len(), v[0]);
    }
    v
}

/// The bank cues of a soundtrack: `CUT_<cue>[_V<n>]_<k>` (VERIFIED names in
/// CUTSCENES.xsb, e.g. CUT_TSS_INTRO_V3_0..3; highest V wins). Exact match first.
/// csaud130: then the loose match when that finds nothing.
pub fn stems(names: &[&str], cue: &str) -> Vec<String> {
    let v = stems_exact(names, cue);
    if !v.is_empty() || !csaud130_on() {
        return v;
    }
    csaud130_stems(names, cue)
}

/// The old (pre-csaud130) rule.
pub fn stems_exact(names: &[&str], cue: &str) -> Vec<String> {
    if let Some(n) = names.iter().find(|n| n.eq_ignore_ascii_case(cue)) {
        return vec![n.to_string()];
    }
    let pre = format!("cut_{}_", cue.to_ascii_lowercase());
    let mut best: Option<(u32, Vec<String>)> = None;
    for n in names {
        let l = n.to_ascii_lowercase();
        let Some(rest) = l.strip_prefix(&pre) else { continue };
        let (ver, k) = match rest.split_once('_') {
            Some((v, k)) if v.starts_with('v') => (v[1..].parse::<u32>().unwrap_or(0), k),
            Some(_) => continue,
            None => (0, rest),
        };
        if k.parse::<u32>().is_err() {
            continue;
        }
        match &mut best {
            Some((bv, list)) if *bv == ver => list.push(n.to_string()),
            Some((bv, _)) if *bv > ver => {}
            _ => best = Some((ver, vec![n.to_string()])),
        }
    }
    let mut v = best.map(|b| b.1).unwrap_or_default();
    v.sort();
    v
}

/// Decode the soundtrack `cue` from the CUTSCENES bank (blocking; worker thread or tools):
/// every stem, all starting at cutscene time 0.
pub fn decode(dir: &std::path::Path, cue: &str) -> Result<Vec<(String, SoundClip)>, String> {
    let t0 = std::time::Instant::now();
    let packs = sr_formats::vpp::PackSet::open_dir(dir).map_err(|e| format!("packfiles: {e}"))?;
    let xsb = packs.read(&format!("{BANK}.xsb")).map_err(|e| format!("{BANK}.xsb: {e}"))?;
    let bank = sr_xact::SoundBank::parse(&xsb).map_err(|e| format!("{BANK}.xsb: {e}"))?;
    let names: Vec<&str> = bank.list_cues().map(|c| c.name.as_str()).collect();
    let list = stems(&names, cue);
    if list.is_empty() {
        return Err(format!("{BANK}: no cue for {cue} ({} cues, first {:?})", names.len(), &names[..names.len().min(12)]));
    }
    let mut store = crate::audio::load_bank(&packs, BANK).map_err(|e| format!("{BANK}: {e:#}"))?;
    let mut out = Vec::new();
    for real in list {
        let wv = bank.cue(&real).map(|c| c.waves.len()).unwrap_or(0);
        match store.load(BANK, &real) {
            Ok(clip) => {
                let frames = clip.pcm.len() / clip.channels.max(1) as usize;
                let peak = clip.pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
                let rms = (clip.pcm.iter().map(|&s| (s as f64).powi(2)).sum::<f64>() / clip.pcm.len().max(1) as f64).sqrt();
                log::info!(
                    "cutscene audio: cue {cue} stem {real} ({wv} wave refs) -> {frames} frames @{} Hz {} ch ({:.2} s), peak {peak}, rms {rms:.0}",
                    clip.sample_rate,
                    clip.channels,
                    frames as f32 / clip.sample_rate.max(1) as f32
                );
                out.push((real, clip));
            }
            Err(e) => log::warn!("cutscene audio: {BANK}/{real}: {e}"),
        }
    }
    log::info!("cutscene audio: {cue}: {} stems decoded in {:.1} s", out.len(), t0.elapsed().as_secs_f32());
    if out.is_empty() {
        return Err(format!("{cue}: no stem decoded"));
    }
    Ok(out)
}

impl CsAudio {
    pub fn new(packs_dir: Option<PathBuf>, cue: &str) -> Self {
        let mut a = Self { cue: cue.to_owned(), rx: None, clips: Vec::new(), onsets: Vec::new(), out: None, voices: Vec::new(), done: false, sync: None }; // motion12: sync
        let Some(dir) = packs_dir else { return a };
        let (tx, rx) = channel();
        let c = cue.to_owned();
        if std::thread::Builder::new().name("cs-audio".into()).spawn(move || { let _ = tx.send(decode(&dir, &c).map(|v| { let o = super::boom118::drop_blast(&c, super::intro113::loud(&v, gun_onsets(&v))); /* boom118 */ let v = if super::cs140::csmix_on() { super::cs140::premix(&c, &v).map(|m| vec![(format!("{c} premix140"), m)]).unwrap_or(v) } else { v }; /* cs140 CSMIX140 */ (v, o) })); }).is_ok() {
            a.rx = Some(rx);
        }
        a
    }

    /// Per frame: `t` = cutscene clock, `playing` = clock running.
    pub fn update(&mut self, t: f32, playing: bool) {
        if let Some(rx) = &self.rx
            && let Ok(r) = rx.try_recv()
        {
            self.rx = None;
            match r {
                Ok((c, o)) => {
                    log::info!("front26: cutscene {} gunshot onsets ({}): {:?}", self.cue, o.len(), o.iter().map(|t| (t * 100.0).round() / 100.0).collect::<Vec<_>>());
                    self.clips = c;
                    self.onsets = o;
                }
                Err(e) => log::warn!("cutscene audio: {e}"),
            }
        }
        if crate::sr2_audio::csvox_on() && let Some(o) = &self.out { crate::sr2_audio::voice_bus57(o); } // sr2audio57: CSVOX57 Voice slider
        if self.done || !self.voices.is_empty() || !playing || self.clips.is_empty() {
            return;
        }
        let out = self.out.get_or_insert_with(|| AudioOutput::start(AudioOutputConfig::default()));
        if crate::sr2_audio::csvox_on() { crate::sr2_audio::voice_bus57(out); } // sr2audio57: CSVOX57 bus before the stems start
        // motion12: the device buffer delays what is heard by OUTPUT_LATENCY; start the stems that far ahead so the
        // sound heard at frame time t is the sound of t, and anchor the audio clock on the device frame counter.
        let lead = if std::env::var_os("STILWATER_CS_NO_LEAD").is_none() { OUTPUT_LATENCY } else { 0.0 };
        let fw0 = stilwater_audio::frames_written();
        let mut end_t = 0.0f32;
        for (name, clip) in &self.clips {
            let ch = clip.channels.max(1) as usize;
            end_t = end_t.max(clip.pcm.len() as f32 / ch as f32 / clip.sample_rate.max(1) as f32); // motion12
            let start = (((t.max(0.0) + lead) * clip.sample_rate as f32) as usize * ch).min(clip.pcm.len()); // motion12: + lead
            let pcm = clip.pcm[start - start % ch..].to_vec();
            if pcm.len() < 2 {
                continue;
            }
            let spec = VoiceSpec { pcm, sample_rate: clip.sample_rate, volume: 1.0, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 };
            match out.play(spec) {
                Ok(id) => self.voices.push(id),
                Err(e) => log::warn!("cutscene audio: {name}: {e}"),
            }
        }
        log::info!("cutscene audio: {} playing {} stems from {t:.2} s (device frames so far {})", self.cue, self.voices.len(), stilwater_audio::frames_written());
        // motion12: audio-master clock anchor (only with a real device: the silent sink does not count frames).
        self.sync = match stilwater_audio::status() {
            Some(Ok((rate, ..))) if rate > 0 && !self.voices.is_empty() => Some((t.max(0.0) + lead, fw0, rate, end_t)),
            _ => None,
        };
        if self.voices.is_empty() {
            self.done = true;
        }
    }

    /// motion12: the cutscene time of the sound being heard now (audio-master clock), from the device frame
    /// counter since the stems started. None when no stems play (not started, paused, stopped, no device, or
    /// past the end of the longest stem).
    #[allow(dead_code)] // coord13: no longer the cutscene master (global frames_written counter, see runtime.rs update)
    pub fn clock(&self) -> Option<f32> {
        let (t0, fw0, rate, end_t) = self.sync?;
        if self.voices.is_empty() {
            return None;
        }
        let played = (stilwater_audio::frames_written().saturating_sub(fw0) as f64 / rate as f64) as f32;
        // Nothing of the stems is heard until the buffer ahead of them drained (free-run until then).
        if played < OUTPUT_LATENCY {
            return None;
        }
        let heard = t0 + (played - OUTPUT_LATENCY);
        (heard < end_t - 0.05).then_some(heard)
    }

    /// motion12 (for scene12): consume the decode result like update() does; true once the soundtrack is
    /// decoded, or decoding failed / never started (nothing to wait for).
    pub fn poll_ready(&mut self) -> bool {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok((c, o))) => {
                    self.rx = None;
                    log::info!("front26: cutscene {} gunshot onsets ({}): {:?}", self.cue, o.len(), o.iter().map(|t| (t * 100.0).round() / 100.0).collect::<Vec<_>>());
                    self.clips = c;
                    self.onsets = o;
                }
                Ok(Err(e)) => {
                    self.rx = None;
                    log::warn!("cutscene audio: {e}");
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.rx = None,
            }
        }
        true
    }

    /// Pause (menu over the cutscene): voices stop, the next update(t) restarts at t.
    pub fn pause(&mut self) {
        if let Some(o) = &self.out
            && !self.voices.is_empty()
        {
            for v in self.voices.drain(..) {
                o.stop(v);
            }
            self.sync = None; // motion12
            log::info!("cutscene audio: {} paused", self.cue);
        }
    }

    pub fn stop(&mut self) {
        self.sync = None; // motion12
        if let Some(o) = &self.out
            && !self.voices.is_empty()
        {
            for v in self.voices.drain(..) {
                o.stop(v);
            }
            log::info!("cutscene audio: {} stopped (device frames written {})", self.cue, stilwater_audio::frames_written());
        }
        self.done = true;
    }
}

impl Drop for CsAudio {
    fn drop(&mut self) {
        self.stop();
    }
}

/// `--cs-audio-test <cue> [start s]`: decode, play 6 s from `start` on the
/// default device through CsAudio, log device frames (headless check).
pub fn play_test(cue: &str, start: f32) -> Result<(), String> {
    let dir: PathBuf = std::env::var_os("SR1_PACKFILES").map(Into::into).or_else(|| crate::find_packfiles(None)).ok_or("SR1_PACKFILES not set")?; // front26
    let clips = decode(&dir, cue)?;
    // front26: STILWATER_CS_WAV=<dir> writes every decoded stem as a 16-bit wav (offline gunshot-onset analysis), no playback.
    if let Some(out) = std::env::var_os("STILWATER_CS_WAV") {
        let out = PathBuf::from(out);
        let _ = std::fs::create_dir_all(&out);
        for (name, c) in &clips {
            let mut b: Vec<u8> = Vec::with_capacity(44 + c.pcm.len() * 2);
            let ch = c.channels.max(1) as u32;
            let data = (c.pcm.len() * 2) as u32;
            b.extend_from_slice(b"RIFF"); b.extend_from_slice(&(36 + data).to_le_bytes()); b.extend_from_slice(b"WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes()); b.extend_from_slice(&1u16.to_le_bytes()); b.extend_from_slice(&(ch as u16).to_le_bytes());
            b.extend_from_slice(&c.sample_rate.to_le_bytes()); b.extend_from_slice(&(c.sample_rate * ch * 2).to_le_bytes());
            b.extend_from_slice(&((ch * 2) as u16).to_le_bytes()); b.extend_from_slice(&16u16.to_le_bytes());
            b.extend_from_slice(b"data"); b.extend_from_slice(&data.to_le_bytes());
            for s in &c.pcm { b.extend_from_slice(&s.to_le_bytes()); }
            let f = out.join(format!("{name}.wav"));
            log::info!("front26: wrote {} ({} bytes): {:?}", f.display(), b.len(), std::fs::write(&f, &b).is_ok());
        }
        return Ok(());
    }
    let mut a = CsAudio { cue: cue.to_owned(), rx: None, onsets: gun_onsets(&clips), clips, out: None, voices: Vec::new(), done: false, sync: None }; // motion12: sync
    let f0 = stilwater_audio::frames_written();
    a.update(start, true);
    let t = std::time::Instant::now();
    while t.elapsed().as_secs_f32() < 6.0 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    log::info!("cutscene audio test: {cue} from {start:.1} s: device {:?}, {} frames written in 6 s", stilwater_audio::status(), stilwater_audio::frames_written() - f0);
    a.stop();
    Ok(())
}

/// front26 (user s25 item 5: cutscene gunfire invisible): retail authors NO effect events in the cutscene data
/// (.cts #Effects empty, *_5_fx.lua empty, s25-cs_fx / s25-cs_timeline answers), but every shot is in the
/// soundtrack. Gunshots = sharp broadband transients: the 2nd difference (high-frequency emphasis) of the mono mix
/// of all stems, RMS in 2.5 ms windows, a window 5x above the median of the preceding ~90 ms and above an absolute
/// level. Measured on TSS_INTRO: 51.6-68 s drive-by + 81-84 s and 91.6 s shootouts found, dialogue-only
/// TSS01_SCENE01 gives none (threshold 3000; dialogue consonants peak ~2400). Times are cutscene seconds.
pub fn gun_onsets(clips: &[(String, SoundClip)]) -> Vec<f32> {
    const THRESHOLD: f32 = 3000.0;
    let Some(sr) = clips.first().map(|(_, c)| c.sample_rate).filter(|&r| r > 0) else { return Vec::new() };
    let len = clips.iter().filter(|(_, c)| c.sample_rate == sr).map(|(_, c)| c.pcm.len() / c.channels.max(1) as usize).max().unwrap_or(0);
    let mut mix = vec![0.0f32; len];
    for (_, c) in clips.iter().filter(|(_, c)| c.sample_rate == sr) {
        let ch = c.channels.max(1) as usize;
        for (i, f) in c.pcm.chunks_exact(ch).enumerate() {
            mix[i] += f.iter().map(|&v| v as f32).sum::<f32>() / ch as f32;
        }
    }
    let win = (sr / 400).max(1) as usize;
    let m = len / win;
    let mut e = Vec::with_capacity(m);
    let (mut p1, mut p2) = (0.0f32, 0.0f32);
    for w in 0..m {
        let mut acc = 0.0f64;
        for &x in &mix[w * win..(w + 1) * win] {
            let h = x - 2.0 * p1 + p2;
            p2 = p1;
            p1 = x;
            acc += (h as f64) * (h as f64);
        }
        e.push((acc / win as f64).sqrt() as f32);
    }
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    let mut buf = Vec::with_capacity(40);
    for i in 40..m {
        if e[i] <= THRESHOLD || last.is_some_and(|l| i - l <= 24) {
            continue;
        }
        buf.clear();
        buf.extend_from_slice(&e[i - 40..i - 4]);
        buf.sort_by(|a, b| a.total_cmp(b));
        let base = buf[buf.len() / 2] + 20.0;
        if e[i] > 5.0 * base {
            out.push((i * win) as f32 / sr as f32);
            last = Some(i);
        }
    }
    out
}

/// csaud130: every cutscene in cutscene.xtbl with a soundtrack must find bank stems (real data; skips without packfiles).
/// `test -p stilwater --bin stilwater csaud130 -- --nocapture`
#[cfg(test)]
mod csaud130_tests {
    #[test]
    fn csaud130_all_cutscenes() {
        let Some(dir) = crate::find_packfiles(None) else {
            eprintln!("csaud130: no packfiles, skipped");
            return;
        };
        let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("packfiles");
        let xsb = packs.read(&format!("{}.xsb", super::BANK)).expect("xsb");
        let bank = sr_xact::SoundBank::parse(&xsb).expect("xsb parse");
        let names: Vec<&str> = bank.list_cues().map(|c| c.name.as_str()).collect();
        let x = String::from_utf8_lossy(&packs.read("cutscene.xtbl").expect("xtbl")).to_ascii_lowercase();
        let (mut ok, mut old_ok, mut bad) = (0, 0, Vec::new());
        for seg in x.split("<cutscene>").skip(1) {
            let Some(n) = seg.split("<name>").nth(1).and_then(|s| s.split("</name>").next()) else { continue };
            if !seg.contains("<audio>") || n.ends_with("_camera") {
                continue; /* *_camera = camera-only test entries (barrio/chinatown/projects), not playable cutscenes */
            }
            let cue = match super::super::def::load(&packs, n) {
                Ok(d) => d.audio,
                Err(e) => {
                    eprintln!("csaud130: {n}: def load failed ({e}), xtbl cue used");
                    super::super::subs::soundtracks(&x, n).into_iter().next()
                }
            };
            let Some(cue) = cue else {
                eprintln!("csaud130: {n}: no cue");
                bad.push(n.to_string());
                continue;
            };
            let old = super::stems_exact(&names, &cue);
            let new = super::stems(&names, &cue);
            eprintln!("csaud130: {n:<24} cue {cue:<28} old {} new {:?}", old.len(), new);
            if !old.is_empty() {
                old_ok += 1;
                assert_eq!(old, new, "{n}: old result changed");
            }
            if new.is_empty() { bad.push(n.to_string()) } else { ok += 1 }
        }
        eprintln!("csaud130: {ok} cutscenes resolve (old rule {old_ok}), missing {bad:?}");
        assert!(bad.is_empty(), "missing {bad:?}");
    }
}
