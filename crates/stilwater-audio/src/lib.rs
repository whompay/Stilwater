// SPDX-License-Identifier: Apache-2.0
//! XACT/XMA2 audio output for the Stilwater executable.

mod mixer;
mod sounds;
mod wasapi;
#[cfg(all(windows, feature = "ffmpeg"))]
pub mod bink_ff; // theme189: SR2 menu movies
#[cfg(all(windows, feature = "ffmpeg"))]
pub mod xma_ff; // verify9
#[cfg(all(windows, feature = "ffmpeg"))]
pub mod xwma_ff; // sr2audio57: SR2 PC xWMA voice

pub use mixer::{distance_gain, mix_offline, AudioOutput, AudioOutputConfig, Bus, Listener, VoiceId, VoiceOpts, VoiceSpec, VoiceUpdate, ACTIVE_VOICES, VOICES_STARTED, VOICE_BLOCKS, MIX_PEAK, take_peak, BUS_PEAK, take_bus_peaks, take_limiter_min, set_distance_curve, distance_curve, TapCue, TAP_STEMS, tap171_start, tap171_stop, tap171_pos, tap171_rate, tap171_take}; // audio12, audio13: shared output + peak // main171: replay tap
pub use sounds::{BankInput, SoundClip, SoundError, SoundStore, DECODED}; // audio12
pub use wasapi::{frames_written, status}; // verify9

/// The argument-free diagnostic sequence used by `--audio-test`.
pub const AUDIO_TEST_TONE_HZ: f32 = 440.0;
pub const AUDIO_TEST_TONE_SECONDS: f32 = 0.5;

pub fn audio_test_tone(rate: u32) -> SoundClip {
    let frames = (rate as f32 * AUDIO_TEST_TONE_SECONDS) as usize;
    let mut pcm = Vec::with_capacity(frames * 2);
    for n in 0..frames {
        let s = (f32::sin(2.0 * std::f32::consts::PI * AUDIO_TEST_TONE_HZ * n as f32 / rate as f32) * 0.2 * i16::MAX as f32) as i16;
        pcm.extend([s, s]);
    }
    SoundClip { pcm, sample_rate: rate, channels: 2, loop_start: 0, loop_end: None }
}

