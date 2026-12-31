// SPDX-License-Identifier: Apache-2.0
//! Xbox 360 XACT sound banks (`KBDS`, big-endian).
//!
//! Saints Row's tool-version-39 header is verified at these offsets: tool
//! version `0x04:u16`, simple/complex cue counts `0x09/0x0b:u16`, simple and
//! complex cue tables `0x1a/0x1e:u32`, cue strings `0x22:u32`, wave-bank names
//! `0x32:u32`, cue-name hash and name-entry tables `0x36/0x3a:u32`, sounds
//! `0x3e:u32`, and the 64-byte bank name at `0x4a`. A cue table record is
//! `flags:u8, sound-or-variation-offset:u32`; a cue-name entry is
//! `name_offset:u32, hash_chain:u16`.
//!
//! The common sound prefix is verified as `flags:u8, category:u16,
//! unknown:u8, volume:u16, unknown:u8, entry_length:u16` at `+0..+8`.
//! Simple sounds store a track/wave index at `+0x09` and bank index at `+0x0b`.
//! Complex sounds store clip references after `+0x09`; each reference is the
//! observed 9-byte `{unknown:u8, clip_offset:u32, unknown:u32}`. A clip starts
//! with an event count and its Play Wave event carries the track at event
//! `+0x08:u16`, bank at `+0x0a:u8`. The event details and non-Play events remain
//! preserved as raw sound bytes; these facts are verified on the retail
//! version-39 banks. Later XSB variants are accepted where their tables match
//! this layout, but their undocumented flags are intentionally not invented.

use crate::xwb::{WaveBank, WaveFormat};
use crate::{Error, be_u16, be_u32, c_string, fixed_string, invalid, range};

#[derive(Clone, Debug)]
pub struct WaveRef {
    pub wave_index: u16,
    pub wave_bank_index: u8,
}

#[derive(Clone, Debug)]
pub struct Track {
    pub wave: WaveRef,
    pub event_id: Option<u8>,
}

#[derive(Clone, Debug)]
pub struct Variation {
    pub table_type: u16,
    pub wave: Option<WaveRef>,
    pub sound_index: Option<usize>,
    pub weight_min: u8,
    pub weight_max: u8,
}

#[derive(Clone, Debug)]
pub struct Sound {
    pub offset: u32,
    pub flags: u8,
    pub category: u16,
    pub unknown_3: u8,
    pub volume: u16,
    pub unknown_6: u8,
    pub entry_length: u16,
    pub tracks: Vec<Track>,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Cue {
    pub name: String,
    pub flags: u8,
    pub sound_offset: u32,
    pub sound_indices: Vec<usize>,
    pub variations: Vec<Variation>,
    pub waves: Vec<WaveRef>,
}

#[derive(Clone, Debug)]
pub struct CueWave {
    pub cue_name: String,
    pub wave_bank: String,
    pub wave_index: u16,
    pub format: WaveFormat,
}

#[derive(Clone, Debug)]
pub struct SoundBank {
    pub version: u16,
    pub bank_name: String,
    pub wave_bank_names: Vec<String>,
    pub sounds: Vec<Sound>,
    pub cues: Vec<Cue>,
}

impl SoundBank {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.get(..4) != Some(b"KBDS".as_slice()) {
            return Err(invalid("XSB magic is not KBDS"));
        }
        let version = be_u16(data, 4)?;
        let simple_count = usize::from(be_u16(data, 9)?);
        let complex_count = usize::from(be_u16(data, 11)?);
        let total_count = simple_count
            .checked_add(complex_count)
            .ok_or_else(|| invalid("XSB cue count overflow"))?;
        let simple_offset =
            usize::try_from(be_u32(data, 0x1a)?).map_err(|_| invalid("simple cue offset"))?;
        let complex_raw = be_u32(data, 0x1e)?;
        let complex_offset = if complex_raw == u32::MAX {
            None
        } else {
            Some(usize::try_from(complex_raw).map_err(|_| invalid("complex cue offset"))?)
        };
        let cue_names_offset =
            usize::try_from(be_u32(data, 0x22)?).map_err(|_| invalid("cue names offset"))?;
        let wave_names_offset =
            usize::try_from(be_u32(data, 0x32)?).map_err(|_| invalid("wave bank names offset"))?;
        let cue_name_entries_offset =
            usize::try_from(be_u32(data, 0x3a)?).map_err(|_| invalid("cue name entries offset"))?;
        let sounds_offset =
            usize::try_from(be_u32(data, 0x3e)?).map_err(|_| invalid("sounds offset"))?;
        let bank_name = fixed_string(data, 0x4a, 64)?;

        let wave_name_bytes = sounds_offset
            .checked_sub(wave_names_offset)
            .ok_or_else(|| invalid("XSB wave-name table is backwards"))?;
        if wave_name_bytes % 64 != 0 {
            return Err(invalid("XSB wave-name table is not 64-byte aligned"));
        }
        let wave_bank_count = wave_name_bytes / 64;
        let mut wave_bank_names = Vec::with_capacity(wave_bank_count);
        for index in 0..wave_bank_count {
            wave_bank_names.push(fixed_string(data, wave_names_offset + index * 64, 64)?);
        }

        let mut cue_names = Vec::with_capacity(total_count);
        for index in 0..total_count {
            let at = cue_name_entries_offset
                .checked_add(
                    index
                        .checked_mul(6)
                        .ok_or_else(|| invalid("cue name table overflow"))?,
                )
                .ok_or_else(|| invalid("cue name table overflow"))?;
            let name_offset =
                usize::try_from(be_u32(data, at)?).map_err(|_| invalid("cue name offset"))?;
            if name_offset < cue_names_offset {
                return Err(invalid("XSB cue name points before the cue-name region"));
            }
            cue_names.push(c_string(data, name_offset)?);
        }

        let mut sounds = Vec::new();
        let mut cues = Vec::with_capacity(total_count);
        for index in 0..simple_count {
            let at = simple_offset
                .checked_add(
                    index
                        .checked_mul(5)
                        .ok_or_else(|| invalid("simple cue table overflow"))?,
                )
                .ok_or_else(|| invalid("simple cue table overflow"))?;
            let flags = *range(data, at, 1)?
                .first()
                .ok_or_else(|| invalid("simple cue flags"))?;
            let sound_offset = be_u32(data, at + 1)?;
            let sound = parse_sound(data, sound_offset)?;
            let sound_index = push_sound(&mut sounds, sound);
            cues.push(Cue {
                name: cue_names[index].clone(),
                flags,
                sound_offset,
                sound_indices: vec![sound_index],
                variations: Vec::new(),
                waves: sounds[sound_index]
                    .tracks
                    .iter()
                    .map(|track| track.wave.clone())
                    .collect(),
            });
        }

        if complex_count > 0 {
            let complex_offset =
                complex_offset.ok_or_else(|| invalid("complex XSB cues have no table"))?;
            for index in 0..complex_count {
                let at = complex_offset
                    .checked_add(
                        index
                            .checked_mul(15)
                            .ok_or_else(|| invalid("complex cue table overflow"))?,
                    )
                    .ok_or_else(|| invalid("complex cue table overflow"))?;
                let flags = *range(data, at, 1)?
                    .first()
                    .ok_or_else(|| invalid("complex cue flags"))?;
                let variation_offset = be_u32(data, at + 1)?;
                let mut sound_indices = Vec::new();
                let mut variations = Vec::new();
                let mut waves = Vec::new();
                if flags & 4 != 0 {
                    let sound_offset = variation_offset;
                    let sound = parse_sound(data, sound_offset)?;
                    let sound_index = push_sound(&mut sounds, sound);
                    waves.extend(
                        sounds[sound_index]
                            .tracks
                            .iter()
                            .map(|track| track.wave.clone()),
                    );
                    sound_indices.push(sound_index);
                } else if variation_offset != u32::MAX {
                    parse_variations(
                        data,
                        variation_offset,
                        &mut sounds,
                        &mut sound_indices,
                        &mut variations,
                        &mut waves,
                    )?;
                }
                cues.push(Cue {
                    name: cue_names[simple_count + index].clone(),
                    flags,
                    sound_offset: variation_offset,
                    sound_indices,
                    variations,
                    waves,
                });
            }
        }

        Ok(Self {
            version,
            bank_name,
            wave_bank_names,
            sounds,
            cues,
        })
    }

    pub fn cue(&self, name: &str) -> Option<&Cue> {
        self.cues.iter().find(|cue| cue.name == name)
    }

    pub fn list_cues(&self) -> impl Iterator<Item = &Cue> {
        self.cues.iter()
    }

    /// Resolve every wave selected by a named cue against parsed wave banks.
    pub fn resolve_cue(&self, name: &str, wave_banks: &[WaveBank]) -> Result<Vec<CueWave>, Error> {
        let cue = self
            .cue(name)
            .ok_or_else(|| Error::NotFound(name.to_owned()))?;
        let mut result = Vec::new();
        for wave in &cue.waves {
            let bank_name = self
                .wave_bank_names
                .get(usize::from(wave.wave_bank_index))
                .ok_or_else(|| {
                    invalid(format!(
                        "cue {name} references wave bank {}",
                        wave.wave_bank_index
                    ))
                })?;
            let bank = wave_banks
                .iter()
                .find(|bank| bank.name.eq_ignore_ascii_case(bank_name))
                .ok_or_else(|| Error::NotFound(bank_name.clone()))?;
            let entry = bank.entry(usize::from(wave.wave_index)).ok_or_else(|| {
                invalid(format!(
                    "cue {name} references missing wave {}",
                    wave.wave_index
                ))
            })?;
            result.push(CueWave {
                cue_name: cue.name.clone(),
                wave_bank: bank_name.clone(),
                wave_index: wave.wave_index,
                format: entry.format.clone(),
            });
        }
        Ok(result)
    }
}

fn push_sound(sounds: &mut Vec<Sound>, sound: Sound) -> usize {
    if let Some(index) = sounds.iter().position(|old| old.offset == sound.offset) {
        index
    } else {
        let index = sounds.len();
        sounds.push(sound);
        index
    }
}

fn parse_sound(data: &[u8], offset: u32) -> Result<Sound, Error> {
    let start = usize::try_from(offset).map_err(|_| invalid("sound offset"))?;
    let prefix = range(data, start, 9)?;
    let flags = prefix[0];
    let category = u16::from_be_bytes([prefix[1], prefix[2]]);
    let volume = u16::from(prefix[3]); // audio12: v39 volume is the byte @3 (0xB4 = 0 dB)
    let entry_length = be_u16(data, start + 7)?;
    let length = usize::from(entry_length);
    if length < 9 {
        return Err(invalid(format!(
            "sound {offset:#x} has short entry length {length}"
        )));
    }
    let raw = range(data, start, length)?.to_vec();
    let mut tracks = Vec::new();
    if flags & 1 == 0 {
        tracks.push(Track {
            wave: WaveRef {
                wave_index: be_u16(data, start + 9)?,
                wave_bank_index: raw.get(0x0b).copied().unwrap_or(0),
            },
            event_id: None,
        });
    } else {
        // audio12: v39 complex sound = track count (u8 @9), optional RPC/DSP blob
        // (u16 size incl. itself, present when flags & 0x0E), then 5-byte clip
        // entries (volume u8, absolute clip offset u32). VERIFIED on Weapons/Movement.xsb.
        let clip_count = raw.get(9).copied().unwrap_or(0);
        let mut clip_at = 10usize;
        if flags & 0x0e != 0 {
            clip_at += usize::from(be_u16(&raw, 10).unwrap_or(0));
        }
        for _ in 0..usize::from(clip_count) {
            if clip_at + 5 > raw.len() {
                break;
            }
            let clip_offset = u32::from_be_bytes(
                raw[clip_at + 1..clip_at + 5]
                    .try_into()
                    .map_err(|_| invalid("clip offset"))?,
            );
            if let Ok(mut clip_tracks) = parse_clip(data, clip_offset) {
                tracks.append(&mut clip_tracks);
            }
            clip_at += 5;
        }
        if tracks.is_empty() && raw.len() >= 13 {
            tracks.push(Track {
                wave: WaveRef {
                    wave_index: be_u16(&raw, 10)?,
                    wave_bank_index: raw[12],
                },
                event_id: None,
            });
        }
    }
    Ok(Sound {
        offset,
        flags,
        category,
        unknown_3: prefix[3],
        volume,
        unknown_6: raw[6],
        entry_length,
        tracks,
        raw,
    })
}

fn parse_clip(data: &[u8], offset: u32) -> Result<Vec<Track>, Error> {
    let start = usize::try_from(offset).map_err(|_| invalid("clip offset"))?;
    let event_count = usize::from(
        *range(data, start, 1)?
            .first()
            .ok_or_else(|| invalid("clip event count"))?,
    );
    let mut cursor = start + 1;
    let mut tracks = Vec::new();
    for _ in 0..event_count {
        let info = be_u32(data, cursor)?;
        let event_id = (info & 0x1f) as u8;
        if event_id == 1 || event_id == 4 {
            // audio12: PlayWave = header u32, 4 bytes, wave u16, bank u8, loop u8 (12 bytes).
            // amb19: id 4 = PlayWave + pitch/volume variation, same wave/bank fields, 7 more
            // bytes (e.g. `ff e2 00 1e b4 b4 40`; VERIFIED Ambients.xsb AMB_EXT_WALLA_QUIET_LOW
            // -> wave 72, AMB_EXT_VEH_DRVBY_CAR_1 -> 251). Was read as a variation table -> wave 0xB400.
            let track_index = be_u16(data, cursor + 8)?;
            let bank = *range(data, cursor + 10, 1)?
                .first()
                .ok_or_else(|| invalid("event bank"))?;
            tracks.push(Track {
                wave: WaveRef {
                    wave_index: track_index,
                    wave_bank_index: bank,
                },
                event_id: Some(event_id),
            });
            cursor += if event_id == 4 { 19 } else { 12 }; // amb19
        } else {
            // audio12: PlayWave with variations (ids 3/6 seen): a table `count u16,
            // 0xFFFFFFFF, count x (wave u16, bank u8, weight min u8, weight max u8)`
            // follows a type-dependent prefix; locate it by its marker.
            let window_end = (cursor + 96).min(data.len());
            let mut found = None;
            let mut at = cursor + 4;
            while at + 4 <= window_end {
                if data[at..at + 4] == [0xff; 4] && at >= cursor + 6 {
                    let n = usize::from(be_u16(data, at - 2)?);
                    if (1..=64).contains(&n) && at + 4 + n * 5 <= data.len() {
                        found = Some((at + 4, n));
                        break;
                    }
                }
                at += 1;
            }
            let Some((table, n)) = found else {
                break;
            };
            for k in 0..n {
                let w = table + k * 5;
                tracks.push(Track {
                    wave: WaveRef {
                        wave_index: be_u16(data, w)?,
                        wave_bank_index: data[w + 2],
                    },
                    event_id: Some(event_id),
                });
            }
            cursor = table + n * 5;
        }
        if cursor > data.len() {
            return Err(invalid("clip event exceeds XSB"));
        }
    }
    Ok(tracks)
}

fn parse_variations(
    data: &[u8],
    offset: u32,
    sounds: &mut Vec<Sound>,
    sound_indices: &mut Vec<usize>,
    variations: &mut Vec<Variation>,
    waves: &mut Vec<WaveRef>,
) -> Result<(), Error> {
    let start = usize::try_from(offset).map_err(|_| invalid("variation offset"))?;
    let count = usize::from(be_u16(data, start)?);
    let flags = be_u16(data, start + 2)?;
    let table_type = (flags >> 3) & 7;
    let mut cursor = start + 8;
    for _ in 0..count {
        match table_type {
            0 => {
                let wave_index = be_u16(data, cursor)?;
                let bank = *range(data, cursor + 2, 1)?
                    .first()
                    .ok_or_else(|| invalid("variation bank"))?;
                let weights = range(data, cursor + 3, 2)?;
                waves.push(WaveRef {
                    wave_index,
                    wave_bank_index: bank,
                });
                variations.push(Variation {
                    table_type,
                    wave: Some(WaveRef {
                        wave_index,
                        wave_bank_index: bank,
                    }),
                    sound_index: None,
                    weight_min: weights[0],
                    weight_max: weights[1],
                });
                cursor += 5;
            }
            4 => {
                let wave_index = be_u16(data, cursor)?;
                let bank = *range(data, cursor + 2, 1)?
                    .first()
                    .ok_or_else(|| invalid("variation bank"))?;
                waves.push(WaveRef {
                    wave_index,
                    wave_bank_index: bank,
                });
                variations.push(Variation {
                    table_type,
                    wave: Some(WaveRef {
                        wave_index,
                        wave_bank_index: bank,
                    }),
                    sound_index: None,
                    weight_min: 0,
                    weight_max: 0,
                });
                cursor += 3;
            }
            1 | 3 => {
                let sound_offset = be_u32(data, cursor)?;
                let sound = parse_sound(data, sound_offset)?;
                let index = push_sound(sounds, sound);
                waves.extend(sounds[index].tracks.iter().map(|track| track.wave.clone()));
                sound_indices.push(index);
                let weights = if table_type == 1 {
                    Some(range(data, cursor + 4, 2)?)
                } else {
                    None
                };
                variations.push(Variation {
                    table_type,
                    wave: None,
                    sound_index: Some(index),
                    weight_min: weights.map_or(0, |weights| weights[0]),
                    weight_max: weights.map_or(0, |weights| weights[1]),
                });
                cursor += if table_type == 1 { 6 } else { 12 };
            }
            _ => break,
        }
    }
    Ok(())
}
