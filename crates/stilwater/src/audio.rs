// SPDX-License-Identifier: Apache-2.0
//! verify9: sound output for the exe (crates/stilwater-audio: WASAPI + mixer,
//! XACT banks decoded with sr-xact / sr-xma2). `--audio-test` plays a tone,
//! then real SR1 cues, and logs the device + frame counts (headless check).
//! STILWATER_AUDIO=0 disables everything.

use sr_formats::vpp::PackSet;
use std::path::Path;
use std::time::{Duration, Instant};
use stilwater_audio::{AudioOutput, AudioOutputConfig, BankInput, SoundClip, SoundStore, VoiceSpec};

pub fn disabled() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(disabled_raw146); } disabled_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn disabled_raw146() -> bool {
    std::env::var("STILWATER_AUDIO").is_ok_and(|v| v == "0")
}

/// Reads `<bank>.xsb` and every wave bank it names from the packs.
pub fn load_bank(packs: &PackSet, bank: &str) -> anyhow::Result<SoundStore> {
    let xsb_name = format!("{bank}.xsb");
    let xsb = packs.read(&xsb_name)?;
    let parsed = sr_xact::SoundBank::parse(&xsb).map_err(|e| anyhow::anyhow!("{xsb_name}: {e}"))?;
    let mut waves: Vec<(String, Vec<u8>)> = Vec::new();
    for w in &parsed.wave_bank_names {
        let cands = [w.clone(), format!("{w}.xwb")];
        match cands.iter().find_map(|c| packs.read(c).ok().map(|b| (c.clone(), b))) {
            Some((_, b)) => waves.push((w.clone(), b)),
            None => log::warn!("audio: wave bank {w} (from {xsb_name}) not in packs"),
        }
    }
    let input = BankInput { bank_name: bank, xsb: &xsb, wave_banks: waves.iter().map(|(n, b)| (n.as_str(), b.as_slice())).collect() };
    Ok(SoundStore::new(vec![input]).map_err(|e| anyhow::anyhow!("{bank}: {e}"))?)
}

pub fn voice(clip: &SoundClip, volume: f32) -> VoiceSpec {
    VoiceSpec { pcm: clip.pcm.clone(), sample_rate: clip.sample_rate, volume, pan: 0.0, position: None, loop_start: 0, loop_end: None, pitch: 1.0 }
}

fn wait_out(start_frames: u64, secs: f32) -> u64 {
    let t = Instant::now();
    while t.elapsed().as_secs_f32() < secs {
        std::thread::sleep(Duration::from_millis(20));
    }
    stilwater_audio::frames_written() - start_frames
}

/// `--audio-test`: tone 0.5 s, then AK47_FIRE_PLAYER (Weapons bank), then a list of candidate UI cues.
pub fn audio_test(packs_dir: Option<&Path>) -> anyhow::Result<()> {
    let mut out = AudioOutput::start(AudioOutputConfig::default());
    let t = Instant::now();
    while stilwater_audio::status().is_none() && t.elapsed().as_secs() < 5 {
        std::thread::sleep(Duration::from_millis(10));
    }
    let st = stilwater_audio::status();
    let (rate, ch) = match &st {
        Some(Ok((r, c, bits, float))) => {
            log::info!("audio: device default {r} Hz {c} ch {bits} bit float={float}");
            (*r, *c)
        }
        Some(Err(e)) => {
            log::error!("audio: no device ({e}), silent sink");
            (48_000, 2)
        }
        None => {
            log::error!("audio: device status timeout");
            (48_000, 2)
        }
    };
    let f0 = stilwater_audio::frames_written();
    let tone = stilwater_audio::audio_test_tone(48_000);
    let _ = out.play(voice(&tone, 1.0));
    let n = wait_out(f0, 0.7);
    log::info!("audio: device default {rate} Hz {ch} ch, played {n} frames (tone)");
    let dir = packs_dir.map(Path::to_path_buf).or_else(default_packs_dir); // audio12
    let Some(dir) = dir else {
        log::warn!("audio: no packfiles dir");
        return Ok(());
    };
    let packs = PackSet::open_dir(&dir)?;
    let xsbs: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    log::info!("audio: {} sound banks: {}", xsbs.len(), xsbs.join(", "));
    match load_bank(&packs, "Weapons") {
        Ok(mut store) => match store.load("Weapons", "AK47_FIRE_PLAYER") {
            Ok(clip) => {
                let f1 = stilwater_audio::frames_written();
                log::info!("audio: AK47_FIRE_PLAYER decoded {} frames @{} Hz", clip.pcm.len() / 2, clip.sample_rate);
                for _ in 0..3 {
                    let _ = out.play(voice(&clip, 1.0));
                    std::thread::sleep(Duration::from_millis(250));
                }
                let n = wait_out(f1, 0.6);
                log::info!("audio: device default {rate} Hz {ch} ch, played {n} frames (ak47 x3)");
            }
            Err(e) => log::error!("audio: AK47_FIRE_PLAYER: {e}"),
        },
        Err(e) => log::error!("audio: Weapons bank: {e:#}"),
    }
    // Candidate frontend cues (names unresolved): list cues that look like UI sounds.
    for x in &xsbs {
        let Ok(b) = packs.read(x) else { continue };
        let Ok(p) = sr_xact::SoundBank::parse(&b) else {
            log::warn!("audio: {x}: parse failed");
            continue;
        };
        let names: Vec<&str> = p.list_cues().map(|c| c.name.as_str()).collect();
        let ui: Vec<&&str> = names.iter().filter(|n| {
            let l = n.to_ascii_lowercase();
            l.contains("menu") || l.contains("ui_") || l.contains("front") || l.contains("select") || l.contains("hud") || l.contains("pause")
        }).take(40).collect();
        log::info!("audio: {x}: {} cues; ui-like: {:?}", names.len(), ui);
    }
    drop(out);
    Ok(())
}

// audio12: default packfiles dir ($SR1_PACKFILES, else extracted/packfiles above the exe or cwd).
pub fn default_packs_dir() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("SR1_PACKFILES") {
        return Some(p.into());
    }
    let mut starts = Vec::new();
    if let Ok(e) = std::env::current_exe() { starts.push(e); }
    if let Ok(c) = std::env::current_dir() { starts.push(c); }
    for s in starts {
        for anc in s.ancestors() {
            let c = anc.join("extracted").join("packfiles");
            if c.is_dir() { return Some(c); }
        }
    }
    None
}

/// audio12: `--audio-dump <file>`: every XSB (cues, wave counts, sound volume/category) and XWB (entries, names, loops) to a text file.
pub fn audio_dump(out_path: &Path) -> anyhow::Result<()> {
    use std::fmt::Write as _;
    let dir = default_packs_dir().ok_or_else(|| anyhow::anyhow!("no packfiles dir"))?;
    let packs = PackSet::open_dir(&dir)?;
    let mut s = String::new();
    let xsbs: Vec<String> = packs.by_extension("xsb").map(|(_, e)| e.name.clone()).collect();
    let xwbs: Vec<String> = packs.by_extension("xwb").map(|(_, e)| e.name.clone()).collect();
    let others: Vec<String> = packs.by_extension("xgs").map(|(_, e)| e.name.clone()).collect();
    writeln!(s, "# packs {}; {} xsb, {} xwb, xgs {:?}", dir.display(), xsbs.len(), xwbs.len(), others)?;
    for x in &xsbs {
        let Ok(b) = packs.read(x) else { continue };
        match sr_xact::SoundBank::parse(&b) {
            Ok(p) => {
                writeln!(s, "XSB {x} bank={} waves={:?} cues={} sounds={}", p.bank_name, p.wave_bank_names, p.cues.len(), p.sounds.len())?;
                for c in p.list_cues() {
                    let snd: Vec<String> = c.sound_indices.iter().filter_map(|&i| p.sounds.get(i)).map(|so| format!("cat{} vol{} tr{}", so.category, so.volume, so.tracks.len())).collect();
                    let wv: Vec<String> = c.waves.iter().map(|w| format!("{}:{}", w.wave_bank_index, w.wave_index)).collect();
                    writeln!(s, "  CUE {} | flags {} var {} waves [{}] snd [{}]", c.name, c.flags, c.variations.len(), wv.join(" "), snd.join(", "))?;
                }
            }
            Err(e) => writeln!(s, "XSB {x} PARSE FAIL {e}")?,
        }
    }
    for x in &xwbs {
        let Ok(b) = packs.read(x) else { continue };
        match sr_xact::WaveBank::parse(&b) {
            Ok(w) => {
                writeln!(s, "XWB {x} name={} flags={:#x} entries={}", w.name, w.flags, w.entries.len())?;
                for e in &w.entries {
                    writeln!(s, "  W {} {:?} {:?}ch{} {}Hz len{} loop{}+{}", e.index, e.name, e.format.codec, e.format.channels, e.format.sample_rate, e.duration_samples, e.loop_start, e.loop_length)?;
                }
            }
            Err(e) => writeln!(s, "XWB {x} PARSE FAIL {e}")?,
        }
    }
    // audio12: raw copies of the small banks for offline format work
    let raw_dir = out_path.with_extension("banks");
    let _ = std::fs::create_dir_all(&raw_dir);
    for n in ["Movement", "Weapons", "Other InMemory", "Vehicle Loops InMemory", "Vehicle Sfx InMemory", "Animation", "Ambients", "Music Other", "Vehicle Sfx Streaming", "Vehicle Loops Streaming", "Other Streaming"] {
        for ext in ["xsb", "xwb"] {
            let f = format!("{n}.{ext}");
            if ext == "xwb" && !["Movement", "Weapons", "Other InMemory", "Vehicle Loops InMemory"].contains(&n) { continue; }
            if let Ok(b) = packs.read(&f) { let _ = std::fs::write(raw_dir.join(&f), b); }
        }
    }
    if let Ok(b) = packs.read("saintsrow.xgs") { let _ = std::fs::write(raw_dir.join("saintsrow.xgs"), b); }
    std::fs::write(out_path, s)?;
    log::info!("audio-dump: wrote {}", out_path.display());
    Ok(())
}
