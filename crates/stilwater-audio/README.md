// SPDX-License-Identifier: Apache-2.0
# stilwater-audio

This is a new crate for adoption into `stilwater`. It owns a bounded mixer
thread and a best-effort Windows shared-mode WASAPI sink. A failed COM call,
unsupported device sample format, disconnected endpoint, or malformed bank
leaves a silent sink; it never panics. The mixer accepts stereo PCM16, applies
volume, constant-power pan, listener-relative attenuation, looping and pitch,
and resamples the 48 kHz mix to the endpoint's reported mix rate. The endpoint
format is taken from `IAudioClient::GetMixFormat`; both PCM16 and IEEE float32
stereo/multichannel output are handled.

## Public API

`AudioOutput::start`, `play`, `stop`, `set_listener`, and
`set_master_volume` are the runtime surface. `VoiceSpec` carries PCM16,
volume, pan, optional 3-D position, loop range and pitch. `mix_offline` is the
deterministic unit-test surface. `SoundStore::new` accepts XSB/XWB bytes in
`BankInput`; `SoundStore::load(bank, cue)` resolves the first XSB wave and
decodes XMA2 through `sr-xma2` or big-endian PCM.

## Exact adoption hooks

These are intentionally hook lines for Claude to apply; this deliverable does
not edit the exe. In `crates/stilwater/Cargo.toml`, add a path dependency on
`../stilwater-audio`. In `src/main.rs`, add `mod audio;` or import the crate,
recognize `--audio-test`, and pass the boolean into app startup (`// verify9`).
In `src/app.rs`, construct one `AudioOutput::start(AudioOutputConfig::default())`
at startup (`// verify9`), unless `STILWATER_AUDIO=0`; retain it in `App` and
call `set_listener` once per frame after the camera/player pose is known.
On the `--audio-test` branch, call `audio_test_tone(48_000)` then `play`, wait
for 0.5 s, resolve and play the menu-select cue, then resolve and play the
AK47 cue. Log exactly:

`audio: device <name> <rate> Hz <ch> ch, played N frames`

The sink currently reports the default endpoint as `<name>=default`; Claude
may replace that fallback with the endpoint property-store friendly name.
Frontend move/select edges should submit the verified cue names once known;
combat fire should submit the weapon cue at the existing fire transition, not
every render frame. The environment switch must disable startup and all
submissions when `STILWATER_AUDIO=0` (`// verify9`).

## Retail bank evidence

Verified from the repository's audio inventory and direct XSB string inspection:
`real_foley_memory.vpp_xbox2`
contains `Weapons.xsb` + `Weapons.xwb` (the weapon/SFX bank);
`real_foley_streaming.vpp_xbox2` contains `Ambients.xsb` + `Ambients.xwb`;
the same streaming archive contains `Other Streaming.xsb/.xwb`; and
`Music_Other1.vpp_xbox2` contains `Music Shared.xsb/.xwb`. The verified
weapon cue is `AK47_FIRE_PLAYER` (with related `AK47_FIRE_NPC`,
`AK47_DRY`, and `AK47_RELOAD`). XACT files are
version-39 big-endian `KBDS`/`DNBW`, and version 39 format tag 1 is XMA2.

The exact retail frontend move/select cue strings were not found in the
checked-in evidence or the readable strings of `Other Streaming.xsb` and
`Music Shared.xsb`; `incoming/s7-frontaudio/inventory.md` explicitly marks
those cue names unresolved. Do not wire guessed aliases such as `menu_move`.
The AK47 cue above is verified; frontend cue identification remains a known
verification blocker.

## Verification

Verified by source inspection: all public parsers consume byte slices and
return `Result`; XMA2 uses the existing `sr-xma2` API; the WASAPI path uses
`IMMDeviceEnumerator`, `IAudioClient`, and `IAudioRenderClient` in shared mode;
offline mixing and resampling tests are included. Not verified here: a Windows
compile, device playback, exact XMA2 PCM against a reference decoder, or the
retail cue names. No build, game launch, or benchmark was run.

Run after adoption: `cargo test -p stilwater-audio`; with extracted retail
data, set `SR1_PACKFILES` and run the real-data test. The benchmark air-spot
rule is not applicable to this audio-only deliverable.
