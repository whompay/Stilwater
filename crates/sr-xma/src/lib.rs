// SPDX-License-Identifier: Apache-2.0
//! Xbox 360 XMA/XMA2 decoding to interleaved signed 16-bit PCM.
//!
//! The public entry point is [`decode_xwb_wave`].  It accepts one complete
//! big-endian XACT `.xwb` bank and a wave index, so callers can keep VPP and
//! filesystem policy outside this crate.  [`decode_xma`] is the lower-level
//! entry point for an XMA byte region.
//!
//! # Verified XWB layout used here
//!
//! * `0x00..0x04`: ASCII `DNBW` (`0x444e4257`), big-endian.
//! * `0x04`: XACT bank version. Saints Row banks observed locally use `0x27`.
//! * `0x08..0x30`: five `(offset:u32, length:u32)` segment records. Segment 0
//!   is bank data, segment 1 is 24-byte entry metadata, segment 2 is the seek
//!   table, segment 3 is optional names, and segment 4 is wave data.
//! * Bank data at segment 0 has `entry_count` at `+0x04`, `entry_size` at
//!   `+0x48`, `alignment` at `+0x50`, and `compact_format` at `+0x54`.
//! * An entry is six big-endian words: `flags_duration`, packed mini-format,
//!   `play_offset`, `play_length`, `loop_start`, and `loop_length`.
//!   `flags_duration >> 4` is the verified sample count per channel.
//! * The mini-format uses bits 0..1 for codec (`0` PCM, `1` XMA, `2` ADPCM,
//!   `3` WMA), bits 2..4 for `channels - 1`, bits 5..22 for the general sample
//!   rate, bits 23..30 for block alignment, and bit 31 for 16-bit samples.
//!
//! # Verified XMA packet layout
//!
//! An XMA packet is exactly 2048 bytes.  XMA2's 32-bit packet header is
//! `frame_count:6`, `first_frame_offset:15`, `metadata:3`, `skip_count:8`
//! (MSB first).  The first frame starts at `32 + first_frame_offset` bits.
//! A frame begins with a 15-bit frame length, followed by its WMA-Pro-style
//! frame payload.  `skip_count + 1` selects the next packet belonging to the
//! same XMA stream.  XMA1 uses a four-bit sequence number in place of the
//! XMA2 frame-count field; the parser accepts both header forms.
//!
//! # No PCM decoder yet
//!
//! XMA frame payloads are WMA Pro bitstreams (tiles, Huffman-coded scale
//! factors and run-level coefficients, inverse MDCT).  An earlier draft of
//! this crate "decoded" frames by reading raw payload bytes as spectral
//! values, which only produces noise; it was removed.  What remains is the
//! verified-by-spec container work: XWB bank parsing, wave extraction, and a
//! packet/frame walk ([`scan_xma`]) that a real decoder (or an external tool
//! such as vgmstream/FFmpeg on the PC) can build on.  Note that XMA frames may
//! straddle packet boundaries; [`scan_xma`] counts per-packet frame totals
//! from the headers and does not reassemble straddling frames.

use std::fmt;

use thiserror::Error;

const PACKET_BYTES: usize = 2048;
const PACKET_HEADER_BITS: usize = 32;
const SAMPLES_PER_FRAME: usize = 512;

/// Errors returned by the XWB/XMA parser and decoder.
#[derive(Debug, Error)]
pub enum XmaError {
    #[error("truncated {what} at offset {offset:#x}: need {needed} bytes, have {available}")]
    Truncated {
        what: &'static str,
        offset: usize,
        needed: usize,
        available: usize,
    },
    #[error("invalid {what}: {detail}")]
    Invalid { what: &'static str, detail: String },
    #[error("unsupported {what}: {detail}")]
    Unsupported { what: &'static str, detail: String },
}

type Result<T> = std::result::Result<T, XmaError>;

/// The two Xbox 360 packet header families.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum XmaVersion {
    /// XMA1 packet sequencing. The WMA-Pro frame payload is shared with XMA2.
    Xma1,
    /// XMA2 frame count and stream skip metadata.
    Xma2,
}

/// Packed XWB mini-wave format, with fields expanded for callers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MiniFormat {
    pub raw: u32,
    pub codec: u8,
    pub channels: u8,
    pub sample_rate: u32,
    pub block_align: u8,
    pub bits_per_sample: u8,
}

impl MiniFormat {
    fn parse(raw: u32) -> Self {
        let codec = (raw & 3) as u8;
        let channels = ((raw >> 2) & 7).saturating_add(1) as u8;
        let general_rate = (raw >> 5) & 0x3ffff;
        let sample_rate = match general_rate {
            0..=24_000 => 24_000,
            24_001..=32_000 => 32_000,
            32_001..=44_100 => 44_100,
            _ => 48_000,
        };
        Self {
            raw,
            codec,
            channels,
            sample_rate,
            block_align: ((raw >> 23) & 0xff) as u8,
            bits_per_sample: if raw & 0x8000_0000 != 0 { 16 } else { 8 },
        }
    }
}

/// One XACT wave-bank entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WaveEntry {
    pub index: usize,
    pub flags: u8,
    pub duration_samples: u32,
    pub format: MiniFormat,
    pub play_offset: u32,
    pub play_length: u32,
    pub loop_start: u32,
    pub loop_length: u32,
}

/// Parsed XWB bank. All offsets remain offsets into the supplied byte slice.
#[derive(Clone, Debug)]
pub struct WaveBank {
    pub version: u32,
    pub alignment: u32,
    pub wave_data_offset: usize,
    pub wave_data_length: usize,
    pub seek_table_offset: usize,
    pub seek_table_length: usize,
    pub waves: Vec<WaveEntry>,
}

impl WaveBank {
    /// Parse an XACT wave bank without copying its wave data.
    pub fn parse(data: &[u8]) -> Result<Self> {
        let magic = read_be_u32(data, 0, "XWB magic")?;
        if magic != 0x444e_4257 {
            return Err(XmaError::Invalid {
                what: "XWB magic",
                detail: format!("{magic:#010x}, expected 0x444e4257"),
            });
        }
        let version = read_be_u32(data, 4, "XWB version")?;
        if version != 0x27 && version != 0x28 {
            return Err(XmaError::Unsupported {
                what: "XWB version",
                detail: format!("{version:#x}"),
            });
        }

        let mut segments = [(0usize, 0usize); 5];
        for (i, segment) in segments.iter_mut().enumerate() {
            let at = 8 + i * 8;
            *segment = (
                read_be_u32(data, at, "XWB segment offset")? as usize,
                read_be_u32(data, at + 4, "XWB segment length")? as usize,
            );
            checked_region(data, segment.0, segment.1, "XWB segment")?;
        }

        let bank = segments[0].0;
        checked_region(data, bank, segments[0].1, "XWB bank data")?;
        let entry_count = read_be_u32(data, bank + 4, "XWB entry count")? as usize;
        let entry_size = read_be_u32(data, bank + 0x48, "XWB entry size")? as usize;
        if entry_size != 24 {
            return Err(XmaError::Unsupported {
                what: "XWB entry size",
                detail: format!("{entry_size}, expected 24"),
            });
        }
        let alignment = read_be_u32(data, bank + 0x50, "XWB alignment")?;
        if alignment == 0 || !alignment.is_power_of_two() {
            return Err(XmaError::Invalid {
                what: "XWB alignment",
                detail: alignment.to_string(),
            });
        }
        let metadata = segments[1];
        let required = entry_count
            .checked_mul(entry_size)
            .ok_or_else(|| XmaError::Invalid {
                what: "XWB entry table",
                detail: "size overflow".into(),
            })?;
        if required > metadata.1 {
            return Err(XmaError::Truncated {
                what: "XWB entry table",
                offset: metadata.0,
                needed: required,
                available: metadata.1,
            });
        }

        let mut waves = Vec::with_capacity(entry_count);
        for index in 0..entry_count {
            let at = metadata.0 + index * entry_size;
            let flags_duration = read_be_u32(data, at, "XWB flags/duration")?;
            let format = MiniFormat::parse(read_be_u32(data, at + 4, "XWB mini-format")?);
            waves.push(WaveEntry {
                index,
                flags: (flags_duration & 0xf) as u8,
                duration_samples: flags_duration >> 4,
                format,
                play_offset: read_be_u32(data, at + 8, "XWB play offset")?,
                play_length: read_be_u32(data, at + 12, "XWB play length")?,
                loop_start: read_be_u32(data, at + 16, "XWB loop start")?,
                loop_length: read_be_u32(data, at + 20, "XWB loop length")?,
            });
        }

        Ok(Self {
            version,
            alignment,
            wave_data_offset: segments[4].0,
            wave_data_length: segments[4].1,
            seek_table_offset: segments[2].0,
            seek_table_length: segments[2].1,
            waves,
        })
    }

    /// Return the encoded bytes for a wave entry.
    pub fn wave_bytes<'a>(&self, data: &'a [u8], index: usize) -> Result<(&'a [u8], &WaveEntry)> {
        let entry = self.waves.get(index).ok_or_else(|| XmaError::Invalid {
            what: "XWB wave index",
            detail: index.to_string(),
        })?;
        if entry.format.codec != 1 {
            return Err(XmaError::Unsupported {
                what: "XWB codec",
                detail: format!("entry {} uses codec {}", index, entry.format.codec),
            });
        }
        let rel = entry.play_offset as usize;
        let len = entry.play_length as usize;
        if rel > self.wave_data_length || len > self.wave_data_length - rel {
            return Err(XmaError::Truncated {
                what: "XWB wave data",
                offset: self.wave_data_offset.saturating_add(rel),
                needed: len,
                available: self.wave_data_length.saturating_sub(rel),
            });
        }
        let start = self
            .wave_data_offset
            .checked_add(rel)
            .ok_or_else(|| XmaError::Invalid {
                what: "XWB wave offset",
                detail: "offset overflow".into(),
            })?;
        let end = start.checked_add(len).ok_or_else(|| XmaError::Invalid {
            what: "XWB wave length",
            detail: "offset overflow".into(),
        })?;
        let bytes = data.get(start..end).ok_or_else(|| XmaError::Truncated {
            what: "XWB wave data",
            offset: start,
            needed: len,
            available: data.len().saturating_sub(start),
        })?;
        Ok((bytes, entry))
    }
}

/// Packet/frame summary of one XMA stream region.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct XmaScan {
    /// Number of 2048-byte packets.
    pub packets: usize,
    /// Number of interleaved XMA streams (`ceil(channels / 2)`).
    pub streams: usize,
    /// Packet indices of each stream, following the header skip counts.
    pub stream_packets: Vec<Vec<usize>>,
    /// Sum of the packet-header frame counts per stream.
    pub stream_frames: Vec<usize>,
}

impl XmaScan {
    /// Samples per channel implied by the frame counts (512 per frame).
    pub fn frame_samples(&self) -> usize {
        self.stream_frames.iter().copied().max().unwrap_or(0) * SAMPLES_PER_FRAME
    }
}

/// Walk the packets of an XMA region (no audio decoding).
pub fn scan_xma(data: &[u8], version: XmaVersion, channels: u8) -> Result<XmaScan> {
    if channels == 0 || channels > 16 {
        return Err(XmaError::Unsupported {
            what: "XMA channel count",
            detail: channels.to_string(),
        });
    }
    if data.len() < PACKET_BYTES {
        return Err(XmaError::Truncated {
            what: "XMA packet region",
            offset: 0,
            needed: PACKET_BYTES,
            available: data.len(),
        });
    }
    let packet_count = data.len() / PACKET_BYTES;
    let stream_count = usize::from(channels).div_ceil(2);
    let mut scan = XmaScan {
        packets: packet_count,
        streams: stream_count,
        stream_packets: vec![Vec::new(); stream_count],
        stream_frames: vec![0; stream_count],
    };
    for stream in 0..stream_count {
        let mut packet = stream;
        while packet < packet_count && scan.stream_packets[stream].len() < packet_count {
            let header = packet_header(&data[packet * PACKET_BYTES..(packet + 1) * PACKET_BYTES], version)?;
            scan.stream_packets[stream].push(packet);
            scan.stream_frames[stream] += usize::from(header.frame_count);
            packet += usize::from(header.skip_count) + 1;
        }
    }
    Ok(scan)
}

/// Scan one XWB wave directly from a complete bank (XMA entries only).
pub fn scan_xwb_wave(data: &[u8], index: usize) -> Result<XmaScan> {
    let bank = WaveBank::parse(data)?;
    let (encoded, entry) = bank.wave_bytes(data, index)?;
    if entry.format.codec != 1 {
        return Err(XmaError::Unsupported {
            what: "wave codec",
            detail: format!("codec {} is not XMA", entry.format.codec),
        });
    }
    scan_xma(encoded, XmaVersion::Xma2, entry.format.channels)
}

/// Decoded XMA2 packet header.
#[derive(Clone, Copy, Debug)]
pub struct PacketHeader {
    pub frame_count: u8,
    /// Bit offset of the first frame that starts in this packet.
    pub first_frame_bit: usize,
    pub skip_count: u8,
}

/// Parse the 32-bit header of one 2048-byte packet.
pub fn packet_header(packet: &[u8], version: XmaVersion) -> Result<PacketHeader> {
    if packet.len() < 4 {
        return Err(XmaError::Truncated {
            what: "XMA packet header",
            offset: 0,
            needed: 4,
            available: packet.len(),
        });
    }
    let frame_count = match version {
        XmaVersion::Xma1 => 1,
        XmaVersion::Xma2 => packet[0] >> 2,
    };
    let first_frame_offset = usize::from(
        ((packet[0] & 3) as u16) << 13 | (u16::from(packet[1]) << 5) | u16::from(packet[2] >> 3),
    );
    Ok(PacketHeader {
        frame_count,
        first_frame_bit: PACKET_HEADER_BITS + first_frame_offset,
        skip_count: packet[3],
    })
}

fn checked_region(data: &[u8], offset: usize, length: usize, what: &'static str) -> Result<()> {
    if offset > data.len() || length > data.len() - offset {
        return Err(XmaError::Truncated {
            what,
            offset,
            needed: length,
            available: data.len().saturating_sub(offset),
        });
    }
    Ok(())
}

fn read_be_u32(data: &[u8], offset: usize, what: &'static str) -> Result<u32> {
    let bytes = data
        .get(offset..offset.saturating_add(4))
        .ok_or_else(|| XmaError::Truncated {
            what,
            offset,
            needed: 4,
            available: data.len().saturating_sub(offset),
        })?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

impl fmt::Display for MiniFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "codec={} {}ch {}Hz {}-bit",
            self.codec, self.channels, self.sample_rate, self.bits_per_sample
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_input() {
        assert!(WaveBank::parse(&[]).is_err());
        assert!(scan_xma(&[0; 100], XmaVersion::Xma2, 2).is_err());
    }

    #[test]
    fn packet_chain_follows_skip_counts() {
        // Two stereo streams interleaved: stream 0 = packets 0, 2; stream 1 = 1, 3.
        let mut data = vec![0u8; PACKET_BYTES * 4];
        for p in 0..4 {
            data[p * PACKET_BYTES] = 3 << 2; // 3 frames
            data[p * PACKET_BYTES + 3] = 1; // skip one packet
        }
        let scan = scan_xma(&data, XmaVersion::Xma2, 4).unwrap();
        assert_eq!(scan.stream_packets, vec![vec![0, 2], vec![1, 3]]);
        assert_eq!(scan.stream_frames, vec![6, 6]);
        assert_eq!(scan.frame_samples(), 6 * 512);
    }
}
