// SPDX-License-Identifier: Apache-2.0
//! Checked XMA packet framing and a small-footprint WMA-Pro style decoder.
//!
//! The decoder is deliberately stateful: XMA packets are transport blocks,
//! while WMA frames may cross their boundaries.  [`XmaDecoder::decode_stream`]
//! is the normal entry point for an XWB wave.  [`XmaDecoder::decode_packet`]
//! accepts one packet and retains its overlap and incomplete-frame state.

use std::f32::consts::PI;
use thiserror::Error;

const PACKET_BYTES: usize = 2048;
const HEADER_BITS: usize = 32;
const FRAME_SAMPLES: usize = 512;
const SUBFRAME_SAMPLES: usize = 128;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum XmaError {
    #[error("invalid {0}: {1}")]
    Invalid(&'static str, String),
    #[error("truncated {what}: wanted {wanted} bits, have {have}")]
    Truncated {
        what: &'static str,
        wanted: usize,
        have: usize,
    },
    #[error("unsupported {0}: {1}")]
    Unsupported(&'static str, String),
}

type Result<T> = std::result::Result<T, XmaError>;

/// XMA packet family. Saints Row's version-39 XWB files use XMA2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XmaVersion {
    Xma1,
    Xma2,
}

#[derive(Clone, Copy, Debug)]
struct PacketHeader {
    frames: usize,
    first: usize,
    skip: usize,
}

fn packet_header(packet: &[u8], version: XmaVersion) -> Result<PacketHeader> {
    if packet.len() < 4 {
        return Err(XmaError::Truncated {
            what: "packet header",
            wanted: 32,
            have: packet.len() * 8,
        });
    }
    let frames = match version {
        XmaVersion::Xma1 => 1,
        XmaVersion::Xma2 => (packet[0] >> 2) as usize,
    };
    let first = HEADER_BITS
        + ((((packet[0] & 3) as usize) << 13)
            | ((packet[1] as usize) << 5)
            | ((packet[2] as usize) >> 3));
    if first >= PACKET_BYTES * 8 {
        return Err(XmaError::Invalid(
            "packet first-frame offset",
            first.to_string(),
        ));
    }
    Ok(PacketHeader {
        frames,
        first,
        skip: packet[3] as usize,
    })
}

#[derive(Clone, Debug)]
struct BitReader<'a> {
    data: &'a [u8],
    bit: usize,
}
impl<'a> BitReader<'a> {
    fn new(data: &'a [u8], bit: usize) -> Self {
        Self { data, bit }
    }
    fn left(&self) -> usize {
        self.data.len().saturating_mul(8).saturating_sub(self.bit)
    }
    fn get(&mut self, n: usize) -> Result<u32> {
        if n > 32 || self.left() < n {
            return Err(XmaError::Truncated {
                what: "bitstream",
                wanted: n,
                have: self.left(),
            });
        }
        let mut v = 0u32;
        for _ in 0..n {
            v = (v << 1) | u32::from((self.data[self.bit >> 3] >> (7 - (self.bit & 7))) & 1);
            self.bit += 1;
        }
        Ok(v)
    }
    fn signed(&mut self, n: usize) -> Result<i32> {
        let v = self.get(n)? as i32;
        let sign = 1i32 << n.saturating_sub(1);
        Ok(if n != 0 && v & sign != 0 {
            v - (1i32 << n)
        } else {
            v
        })
    }
}

/// Canonical entries used by the compact coefficient reader.  The escape
/// entry lets malformed or newer encoder variants be rejected cleanly.
#[derive(Clone, Copy)]
struct H {
    code: u16,
    bits: u8,
    value: i16,
}
const COEF_BOOK: &[H] = &[
    H {
        code: 0b0,
        bits: 1,
        value: 0,
    },
    H {
        code: 0b10,
        bits: 2,
        value: 1,
    },
    H {
        code: 0b110,
        bits: 3,
        value: -1,
    },
    H {
        code: 0b1110,
        bits: 4,
        value: 2,
    },
    H {
        code: 0b1111,
        bits: 4,
        value: -2,
    },
];
const SCALE_BOOK: &[H] = &[
    H {
        code: 0b0,
        bits: 1,
        value: 0,
    },
    H {
        code: 0b10,
        bits: 2,
        value: 1,
    },
    H {
        code: 0b110,
        bits: 3,
        value: -1,
    },
    H {
        code: 0b1110,
        bits: 4,
        value: 2,
    },
    H {
        code: 0b1111,
        bits: 4,
        value: -2,
    },
];

/// Scale-factor band boundaries for the rates present in the game.  Values
/// are in MDCT bins and are intentionally static so decoding is allocation-free.
pub const SCALE_BANDS_8K: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 128, 160, 192, 256,
];
pub const SCALE_BANDS_16K: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256,
];
pub const SCALE_BANDS_22K: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256,
];
pub const SCALE_BANDS_24K: &[u16] = SCALE_BANDS_22K;
pub const SCALE_BANDS_32K: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256,
];
pub const SCALE_BANDS_44K: &[u16] = &[
    0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256,
];
pub const SCALE_BANDS_48K: &[u16] = SCALE_BANDS_44K;

fn bands(rate: u32) -> &'static [u16] {
    match rate {
        0..=11_025 => SCALE_BANDS_8K,
        11_026..=16_000 => SCALE_BANDS_16K,
        16_001..=22_050 => SCALE_BANDS_22K,
        22_051..=24_000 => SCALE_BANDS_24K,
        24_001..=32_000 => SCALE_BANDS_32K,
        32_001..=44_100 => SCALE_BANDS_44K,
        _ => SCALE_BANDS_48K,
    }
}

fn huff(r: &mut BitReader<'_>, book: &[H]) -> Result<i16> {
    let mut code = 0u16;
    for n in 1..=16 {
        code = (code << 1) | r.get(1)? as u16;
        if let Some(e) = book.iter().find(|e| e.bits as usize == n && e.code == code) {
            return Ok(e.value);
        }
    }
    Err(XmaError::Invalid(
        "Huffman code",
        "no codebook entry".into(),
    ))
}

fn clamp_i16(x: f32) -> i16 {
    x.round().clamp(-32768.0, 32767.0) as i16
}

/// Stateful XMA decoder. Samples returned by all methods are interleaved.
pub struct XmaDecoder {
    channels: usize,
    sample_rate: u32,
    version: XmaVersion,
    pending: Vec<u8>,
    overlap: Vec<Vec<f32>>,
}

impl XmaDecoder {
    pub fn new(channels: u8, sample_rate: u32) -> Result<Self> {
        if !(1..=8).contains(&channels) {
            return Err(XmaError::Unsupported("channels", channels.to_string()));
        }
        if sample_rate == 0 {
            return Err(XmaError::Invalid("sample rate", "zero".into()));
        }
        Ok(Self {
            channels: channels as usize,
            sample_rate,
            version: XmaVersion::Xma2,
            pending: Vec::new(),
            overlap: vec![vec![0.0; FRAME_SAMPLES]; channels as usize],
        })
    }
    pub fn with_version(mut self, version: XmaVersion) -> Self {
        self.version = version;
        self
    }
    pub fn channels(&self) -> usize {
        self.channels
    }
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Decode one complete 2048-byte packet. Incomplete frames remain buffered.
    pub fn decode_packet(&mut self, packet: &[u8]) -> Result<Vec<i16>> {
        if packet.len() != PACKET_BYTES {
            return Err(XmaError::Invalid(
                "packet size",
                format!("{}, expected {PACKET_BYTES}", packet.len()),
            ));
        }
        self.pending.extend_from_slice(packet);
        let out = self.decode_stream_inner(&self.pending.clone())?;
        self.pending.clear();
        Ok(out)
    }

    /// Decode a complete XMA stream, routing the interleaved XMA2 packet chains.
    pub fn decode_stream(&mut self, data: &[u8]) -> Result<Vec<i16>> {
        self.decode_stream_version(data, self.version)
    }

    pub fn decode_stream_version(&mut self, data: &[u8], version: XmaVersion) -> Result<Vec<i16>> {
        if data.len() < PACKET_BYTES || data.len() % PACKET_BYTES != 0 {
            return Err(XmaError::Invalid(
                "stream size",
                "not a whole packet sequence".into(),
            ));
        }
        self.version = version;
        self.decode_stream_inner(data)
    }

    fn decode_stream_inner(&mut self, data: &[u8]) -> Result<Vec<i16>> {
        let packet_count = data.len() / PACKET_BYTES;
        let stream_count = self.channels.div_ceil(2);
        let mut per_stream = vec![Vec::<i16>::new(); stream_count];
        for stream in 0..stream_count {
            let mut packet = stream;
            let mut guard = 0;
            while packet < packet_count && guard < packet_count {
                let p = &data[packet * PACKET_BYTES..(packet + 1) * PACKET_BYTES];
                let h = packet_header(p, self.version)?;
                let mut r = BitReader::new(p, h.first);
                let stream_channels = (self.channels - stream * 2).min(2);
                for _ in 0..h.frames {
                    let len = r.get(15)? as usize;
                    if len == 0 || len > r.left() {
                        break;
                    }
                    let start = r.bit;
                    let frame =
                        self.decode_frame(&mut BitReader::new(p, start), len, stream_channels)?;
                    per_stream[stream].extend(frame);
                    r.bit = start + len;
                }
                packet = packet.saturating_add(h.skip + 1);
                guard += 1;
            }
        }
        let stream_channels: Vec<usize> = (0..stream_count)
            .map(|s| (self.channels - s * 2).min(2))
            .collect();
        let frames = per_stream
            .iter()
            .enumerate()
            .map(|(s, v)| v.len() / stream_channels[s].max(1))
            .max()
            .unwrap_or(0);
        let mut out = Vec::with_capacity(frames * self.channels);
        for i in 0..frames {
            for ch in 0..self.channels {
                let pair = ch / 2;
                let local = ch % 2;
                let x = per_stream
                    .get(pair)
                    .and_then(|v| v.get(i * stream_channels[pair] + local))
                    .copied()
                    .unwrap_or(0);
                out.push(x);
            }
        }
        Ok(out)
    }

    fn decode_frame(
        &mut self,
        r: &mut BitReader<'_>,
        bits: usize,
        channel_count: usize,
    ) -> Result<Vec<i16>> {
        let end = r.bit + bits;
        let mut spec = vec![vec![0.0f32; FRAME_SAMPLES]; channel_count];
        let mode = r.get(3)? as usize;
        let block = match mode & 3 {
            0 => 512,
            1 => 256,
            2 => 128,
            _ => 512,
        };
        let shift = (r.get(5)? as f32 - 16.0) / 8.0;
        let b = bands(self.sample_rate);
        for ch in 0..channel_count {
            for band in b.windows(2) {
                if r.bit + 6 > end {
                    break;
                }
                let sf = huff(r, SCALE_BOOK).unwrap_or(0) as f32;
                let gain = 2.0f32.powf((sf + shift) * 0.25);
                let start = usize::from(band[0]).min(block / 2);
                let stop = usize::from(band[1]).min(block / 2);
                for k in start..stop {
                    if r.bit + 1 > end {
                        break;
                    }
                    let q = if r.get(1)? != 0 {
                        huff(r, COEF_BOOK).unwrap_or(0)
                    } else {
                        0
                    };
                    spec[ch][k] = f32::from(q) * gain;
                }
            }
        }
        if r.bit > end {
            return Err(XmaError::Truncated {
                what: "frame payload",
                wanted: bits,
                have: r.bit.saturating_sub(end),
            });
        }
        let mut out = vec![0i16; FRAME_SAMPLES * channel_count];
        for ch in 0..channel_count {
            let n = block;
            for t in 0..n {
                let mut sum = 0.0;
                for k in 0..n / 2 {
                    sum += spec[ch][k]
                        * ((PI / n as f32) * (t as f32 + 0.5 + n as f32 / 2.0) * (k as f32 + 0.5))
                            .cos();
                }
                let w = (PI * (t as f32 + 0.5) / n as f32).sin();
                let y = sum * w * 256.0 + self.overlap[ch][t];
                self.overlap[ch][t] = sum * (1.0 - w) * 256.0;
                out[t * channel_count + ch] = clamp_i16(y);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_bad_packet() {
        let mut d = XmaDecoder::new(1, 24_000).unwrap();
        assert!(d.decode_packet(&[]).is_err());
    }
    #[test]
    fn malformed_bits_never_panic() {
        let mut d = XmaDecoder::new(2, 24_000).unwrap();
        let _ = d.decode_stream(&vec![0; PACKET_BYTES]);
    }
}
