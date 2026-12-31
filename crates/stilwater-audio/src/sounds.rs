// SPDX-License-Identifier: Apache-2.0
use sr_xact::{Codec, SoundBank, WaveBank};
use sr_xma2::{XmaDecoder, XmaVersion};
use std::collections::HashMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SoundError { #[error("XACT: {0}")] Xact(#[from] sr_xact::Error), #[error("XMA: {0}")] Xma(#[from] sr_xma2::XmaError), #[error("invalid audio: {0}")] Invalid(String) }
pub struct BankInput<'a> { pub bank_name: &'a str, pub xsb: &'a [u8], pub wave_banks: Vec<(&'a str, &'a [u8])> }
struct Bank { name: String, xsb: SoundBank, waves: HashMap<String, (WaveBank, Vec<u8>)> }
#[derive(Clone, Debug)] pub struct SoundClip { pub pcm: Vec<i16>, pub sample_rate: u32, pub channels: u8, pub loop_start: usize, pub loop_end: Option<usize> }
pub struct SoundStore { banks: Vec<Bank>, cache: HashMap<(String, String), SoundClip> }

impl SoundStore {
    pub fn new(inputs: Vec<BankInput<'_>>) -> Result<Self, SoundError> {
        let mut banks = Vec::with_capacity(inputs.len());
        for input in inputs { let xsb = SoundBank::parse(input.xsb)?; let mut waves = HashMap::new(); for (name, bytes) in input.wave_banks { waves.insert(name.to_ascii_lowercase(), (WaveBank::parse(bytes)?, bytes.to_vec())); } banks.push(Bank { name: input.bank_name.into(), xsb, waves }); }
        Ok(Self { banks, cache: HashMap::new() })
    }
    pub fn load(&mut self, bank_name: &str, cue_name: &str) -> Result<SoundClip, SoundError> { self.load_variant(bank_name, cue_name, 0) }

    fn bank(&self, bank_name: &str) -> Result<&Bank, SoundError> {
        self.banks.iter().find(|b| b.name.eq_ignore_ascii_case(bank_name)).ok_or_else(|| SoundError::Invalid(format!("bank not found: {bank_name}")))
    }
    /// audio12: cue names of a loaded bank.
    pub fn cue_names(&self, bank_name: &str) -> Vec<String> { self.bank(bank_name).map(|b| b.xsb.list_cues().map(|c| c.name.clone()).collect()).unwrap_or_default() }
    /// audio12: number of wave variations of a cue (0 = no such cue).
    pub fn variant_count(&self, bank_name: &str, cue_name: &str) -> usize {
        self.bank(bank_name).ok().and_then(|b| find_cue(&b.xsb, cue_name)).map_or(0, |c| c.waves.len())
    }
    /// audio12: the XSB sound volume of a cue as linear gain (byte 0xB4 = 0 dB; GUESSED dB scale).
    pub fn cue_gain(&self, bank_name: &str, cue_name: &str) -> f32 {
        let Ok(b) = self.bank(bank_name) else { return 1.0 };
        let Some(c) = find_cue(&b.xsb, cue_name) else { return 1.0 };
        let Some(s) = c.sound_indices.first().and_then(|&i| b.xsb.sounds.get(i)) else { return 1.0 };
        let v = s.volume as f32;
        let db = if v <= 180.0 { (v - 180.0) * 96.0 / 180.0 } else { (v - 180.0) * 6.0 / 75.0 };
        10f32.powf(db / 20.0)
    }
    /// audio12: decode wave variation `variant` of a cue (cached), with the XWB loop region.
    pub fn load_variant(&mut self, bank_name: &str, cue_name: &str, variant: usize) -> Result<SoundClip, SoundError> {
        let key = (bank_name.to_ascii_lowercase(), format!("{}#{variant}", cue_name.to_ascii_lowercase())); if let Some(c) = self.cache.get(&key) { return Ok(c.clone()); }
        let bank = self.bank(bank_name)?;
        let cue = find_cue(&bank.xsb, cue_name).ok_or_else(|| SoundError::Invalid(format!("cue not found: {cue_name}")))?;
        if cue.waves.is_empty() { return Err(SoundError::Invalid("cue has no wave".into())); }
        let r = &cue.waves[variant % cue.waves.len()];
        // verify9: single-bank XSBs carry a non-zero byte here (v39 layout); fall back to the only bank.
        let bi = if bank.xsb.wave_bank_names.len() == 1 { 0 } else { usize::from(r.wave_bank_index) };
        let name = bank.xsb.wave_bank_names.get(bi).ok_or_else(|| SoundError::Invalid("wave bank index".into()))?;
        let (wave, bytes) = bank.waves.get(&name.to_ascii_lowercase()).ok_or_else(|| SoundError::Invalid(format!("wave bank not provided: {name}")))?;
        let e = wave.entry(usize::from(r.wave_index)).ok_or_else(|| SoundError::Invalid(format!("wave index {} of {}", r.wave_index, wave.entries.len())))?;
        let end = e.data_offset.checked_add(e.play_length as usize).ok_or_else(|| SoundError::Invalid("wave range overflow".into()))?;
        let encoded = bytes.get(e.data_offset..end).ok_or_else(|| SoundError::Invalid("wave outside bank".into()))?;
        let channels = e.format.channels.max(1); // verify9: XWB mini-format channel field is the count
        let pcm = match e.format.codec { Codec::Pcm => pcm_be(encoded, channels)?, Codec::Xma => decode_xma(encoded, channels, e.format.sample_rate)?, other => return Err(SoundError::Invalid(format!("unsupported codec: {other:?}"))) };
        let rate = e.format.sample_rate.max(1);
        let pcm = resample_stereo(&pcm, channels as usize, rate, 48_000);
        let frames = pcm.len() / 2;
        let sc = |s: u32| (s as u64 * 48_000 / rate as u64) as usize;
        let (loop_start, loop_end) = if e.loop_length > 0 { (sc(e.loop_start).min(frames), Some(sc(e.loop_start + e.loop_length).min(frames))) } else { (0, None) };
        let clip = SoundClip { pcm, sample_rate: 48_000, channels: 2, loop_start, loop_end };
        DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.cache.insert(key, clip.clone()); Ok(clip)
    }
    /// audio12: drop cached PCM (big music/radio tracks).
    pub fn clear_cache(&mut self) { self.cache.clear(); }
}
/// audio12: successful uncached decodes (all stores).
pub static DECODED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn find_cue<'a>(xsb: &'a SoundBank, name: &str) -> Option<&'a sr_xact::Cue> { xsb.cue(name).or_else(|| xsb.list_cues().find(|c| c.name.eq_ignore_ascii_case(name))) }
// verify9: FFmpeg's xma2 decoder when built with `ffmpeg`, else the (incomplete) sr-xma2 decoder.
fn decode_xma(data: &[u8], channels: u8, rate: u32) -> Result<Vec<i16>, SoundError> {
    #[cfg(all(windows, feature = "ffmpeg"))]
    {
        return crate::xma_ff::decode_xma2(data, channels, rate).map_err(SoundError::Invalid);
    }
    #[allow(unreachable_code)]
    {
        let mut d = XmaDecoder::new(channels, rate)?;
        Ok(d.decode_stream_version(data, XmaVersion::Xma2)?)
    }
}
fn pcm_be(data: &[u8], channels: u8) -> Result<Vec<i16>, SoundError> { if channels == 0 || data.len() % 2 != 0 { return Err(SoundError::Invalid("PCM alignment".into())); } let out: Vec<i16> = data.chunks_exact(2).map(|b| i16::from_be_bytes([b[0], b[1]])).collect(); if out.len() % channels as usize != 0 { return Err(SoundError::Invalid("PCM frame".into())); } Ok(out) }
fn resample_stereo(pcm: &[i16], channels: usize, from: u32, to: u32) -> Vec<i16> { if channels == 0 || pcm.is_empty() { return Vec::new(); } let frames = pcm.len() / channels; let n = (frames as u64 * to as u64 / from.max(1) as u64) as usize; let mut out = Vec::with_capacity(n * 2); for k in 0..n { let at = k as f64 * from as f64 / to as f64; let i = (at as usize).min(frames - 1); let j = (i + 1).min(frames - 1); let q = (at - i as f64) as f32; for c in 0..2 { let a = if channels == 1 { pcm[i] } else { pcm[i * channels + c.min(channels - 1)] }; let b = if channels == 1 { pcm[j] } else { pcm[j * channels + c.min(channels - 1)] }; out.push((a as f32 + (b as f32 - a as f32) * q).round().clamp(-32768.0, 32767.0) as i16); } } out }

#[cfg(test)]
mod tests { use super::*; #[test] fn resample_is_stereo() { assert_eq!(resample_stereo(&[1, 2, 3, 4], 2, 24_000, 48_000).len(), 8); } }
