// SPDX-License-Identifier: Apache-2.0
//! Xbox 360 XACT wave banks (`DNBW`, big-endian).
//!
//! Verified Saints Row 1 version-39 layout:
//! `0x00` magic, `0x04` tool version, then five `u32` offset/length segment
//! pairs beginning at `0x08` (there is no separate header-version word).
//! Segment 0 is bank data, segment 1 is 24-byte entry metadata, segment 2 is
//! the optional seek table, segment 3 is optional 64-byte entry names, and
//! segment 4 is wave data.  Bank data is `flags:u32, count:u32, name[64],
//! entry_size:u32, name_size:u32, alignment:u32, compact_format:u32,
//! build_time[8]`; in the retail banks it is at `0x30`, entry metadata at
//! `0x90`, and entry names are absent.  If segment 4 has offset zero, the
//! retail loader derives wave-data start as `metadata_offset + count *
//! entry_size`.
//!
//! A standard later XACT header has a header-version `u32` at `0x08` and the
//! five segment pairs at `0x0c`; this parser accepts that form too.  A normal
//! entry is 24 bytes: `flags_duration`, packed format, play offset/length,
//! loop start/length.  The packed format bit fields are verified by the XACT
//! SDK layout: codec bits 0..1, channels 2..4, sample rate 5..22, block
//! alignment 23..30, and 16-bit flag bit 31.

use crate::{Error, be_u32, checked_offset, fixed_string, invalid, range};

const MAGIC: &[u8; 4] = b"DNBW";
const SEGMENT_COUNT: usize = 5;
const FLAG_COMPACT: u32 = 0x0002_0000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Codec {
    Pcm,
    Xma,
    Adpcm,
    Wma,
    Unknown(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub struct WaveFormat {
    pub raw: u32,
    pub codec: Codec,
    pub channels: u8,
    pub sample_rate: u32,
    pub block_align: u8,
    pub bits_per_sample: u8,
}

impl WaveFormat {
    pub fn from_packed(raw: u32) -> Self {
        let codec = match (raw & 3) as u8 {
            0 => Codec::Pcm,
            1 => Codec::Xma,
            2 => Codec::Adpcm,
            3 => Codec::Wma,
            value => Codec::Unknown(value),
        };
        Self {
            raw,
            codec,
            channels: ((raw >> 2) & 7) as u8,
            sample_rate: (raw >> 5) & 0x3ffff,
            block_align: ((raw >> 23) & 0xff) as u8,
            bits_per_sample: if raw & 0x8000_0000 != 0 { 16 } else { 8 },
        }
    }
}

#[derive(Clone, Debug)]
pub struct WaveEntry {
    pub index: usize,
    pub flags: u8,
    pub duration_samples: u32,
    pub format: WaveFormat,
    pub play_offset: u32,
    pub play_length: u32,
    pub loop_start: u32,
    pub loop_length: u32,
    pub data_offset: usize,
    pub name: Option<String>,
    pub seek_offset: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct WaveBank {
    pub version: u32,
    pub header_version: Option<u32>,
    pub flags: u32,
    pub name: String,
    pub entry_size: u32,
    pub entry_name_size: u32,
    pub alignment: u32,
    pub compact_format: Option<WaveFormat>,
    pub segments: [(u32, u32); SEGMENT_COUNT],
    pub entries: Vec<WaveEntry>,
}

impl WaveBank {
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.get(..4) != Some(MAGIC.as_slice()) {
            return Err(invalid("XWB magic is not DNBW"));
        }
        let version = be_u32(data, 4)?;
        let (header_version, segment_pos) = if version >= 42 {
            (Some(be_u32(data, 8)?), 12usize)
        } else {
            (None, 8usize)
        };
        let mut segments = [(0u32, 0u32); SEGMENT_COUNT];
        for (index, segment) in segments.iter_mut().enumerate() {
            let at = segment_pos + index * 8;
            *segment = (be_u32(data, at)?, be_u32(data, at + 4)?);
        }

        let bank_offset = checked_offset(segments[0].0, data, "bank-data offset")?;
        let bank = range(data, bank_offset, 0x60)?;
        let flags = be_u32(bank, 0)?;
        let count = usize::try_from(be_u32(bank, 4)?)
            .map_err(|_| invalid("XWB entry count is too large"))?;
        let name = fixed_string(bank, 8, 64)?;
        let entry_size = be_u32(bank, 0x48)?;
        let entry_name_size = be_u32(bank, 0x4c)?;
        let alignment = be_u32(bank, 0x50)?;
        let compact_raw = be_u32(bank, 0x54)?;
        if entry_size == 0 {
            return Err(invalid("XWB entry size is zero"));
        }
        let entry_size_usize =
            usize::try_from(entry_size).map_err(|_| invalid("XWB entry size"))?;
        let metadata_offset = checked_offset(segments[1].0, data, "metadata offset")?;
        let metadata_bytes = count
            .checked_mul(entry_size_usize)
            .ok_or_else(|| invalid("XWB metadata size overflow"))?;
        range(data, metadata_offset, metadata_bytes)?;
        let data_base = if segments[4].0 != 0 {
            checked_offset(segments[4].0, data, "wave-data offset")?
        } else {
            metadata_offset
                .checked_add(metadata_bytes)
                .ok_or_else(|| invalid("XWB wave-data offset overflow"))?
        };

        let names = if segments[3].0 != 0 && segments[3].1 != 0 {
            Some(range(
                data,
                checked_offset(segments[3].0, data, "entry-name offset")?,
                usize::try_from(segments[3].1).map_err(|_| invalid("entry-name length"))?,
            )?)
        } else {
            None
        };
        let seek = if segments[2].0 != 0 && segments[2].1 >= 4 {
            Some(range(
                data,
                checked_offset(segments[2].0, data, "seek-table offset")?,
                usize::try_from(segments[2].1).map_err(|_| invalid("seek-table length"))?,
            )?)
        } else {
            None
        };
        let compact_format = if flags & FLAG_COMPACT != 0 {
            Some(WaveFormat::from_packed(compact_raw))
        } else {
            None
        };

        let mut entries = Vec::with_capacity(count);
        for index in 0..count {
            let at = metadata_offset + index * entry_size_usize;
            let (flags_duration, format, play_offset, play_length, loop_start, loop_length) =
                if flags & FLAG_COMPACT != 0 {
                    let packed = be_u32(data, at)?;
                    let offset_units = packed & 0x1f_ffff;
                    let start = offset_units
                        .checked_mul(alignment)
                        .ok_or_else(|| invalid("compact XWB offset overflow"))?;
                    let end = if index + 1 < count {
                        (be_u32(data, at + entry_size_usize)? & 0x1f_ffff)
                            .checked_mul(alignment)
                            .ok_or_else(|| invalid("compact XWB next offset overflow"))?
                    } else {
                        segments[4].1
                    };
                    (packed, compact_raw, start, end.saturating_sub(start), 0, 0)
                } else {
                    let flags_duration = be_u32(data, at)?;
                    let format = if entry_size_usize >= 8 {
                        be_u32(data, at + 4)?
                    } else {
                        0
                    };
                    let play_offset = if entry_size_usize >= 12 {
                        be_u32(data, at + 8)?
                    } else {
                        0
                    };
                    let play_length = if entry_size_usize >= 16 {
                        be_u32(data, at + 12)?
                    } else {
                        0
                    };
                    let loop_start = if entry_size_usize >= 20 {
                        be_u32(data, at + 16)?
                    } else {
                        0
                    };
                    let loop_length = if entry_size_usize >= 24 {
                        be_u32(data, at + 20)?
                    } else {
                        0
                    };
                    (
                        flags_duration,
                        format,
                        play_offset,
                        play_length,
                        loop_start,
                        loop_length,
                    )
                };
            let data_offset = data_base
                .checked_add(usize::try_from(play_offset).map_err(|_| invalid("wave offset"))?)
                .ok_or_else(|| invalid("wave data offset overflow"))?;
            let end = data_offset
                .checked_add(usize::try_from(play_length).map_err(|_| invalid("wave length"))?)
                .ok_or_else(|| invalid("wave data length overflow"))?;
            if end > data.len() {
                return Err(invalid(format!("wave {index} extends past the XWB")));
            }
            let name = names.and_then(|table| {
                let width = usize::try_from(entry_name_size).ok()?;
                let start = index.checked_mul(width)?;
                if width == 0 || start.checked_add(width)? > table.len() {
                    return None;
                }
                fixed_string(table, start, width).ok()
            });
            let seek_offset = seek.and_then(|table| {
                let at = index.checked_mul(4)?;
                if at + 4 > table.len() {
                    return None;
                }
                be_u32(table, at).ok().filter(|&value| value != u32::MAX)
            });
            entries.push(WaveEntry {
                index,
                flags: (flags_duration & 0x0f) as u8,
                duration_samples: flags_duration >> 4,
                format: WaveFormat::from_packed(format),
                play_offset,
                play_length,
                loop_start,
                loop_length,
                data_offset,
                name,
                seek_offset,
            });
        }

        Ok(Self {
            version,
            header_version,
            flags,
            name,
            entry_size,
            entry_name_size,
            alignment,
            compact_format,
            segments,
            entries,
        })
    }

    pub fn entry(&self, index: usize) -> Option<&WaveEntry> {
        self.entries.get(index)
    }
}
