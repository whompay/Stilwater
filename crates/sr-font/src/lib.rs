// SPDX-License-Identifier: Apache-2.0
//! Saints Row VF3 bitmap fonts (`.vf3_xbox2`, `.vf3_pc`) and text layout.
//!
//! # Layout (version 2)
//!
//! Xbox files are big-endian (raw magic `TNFV`); PC files are the same data
//! little-endian (raw magic `VFNT`).  The byte order is chosen from the magic.
//! Every retail file (27 Xbox + 18 PC) has exactly the length
//! `0xBC + kerning_count * 4 + char_count * 16 + char_count * 8` (verified).
//!
//! | offset | type | meaning | status |
//! |---:|---|---|---|
//! | `0x00` | `[u8;4]` | `TNFV` / `VFNT` | verified |
//! | `0x04` | `u32` | version `2` | verified |
//! | `0x08` | `u32` | character count (224 Latin, 219 ug-debug, 1801 jap) | verified |
//! | `0x0C` | `u32` | first character code (32 in every file) | verified |
//! | `0x10` | `u32` | width/format field (2..25) | value only; meaning unknown |
//! | `0x14` | `u16,u16` | height, render height | verified by atlas row pitch; see note |
//! | `0x18` | `u32` | baseline-like field, `0` or `0xCDCDCDCD` (uninitialised) | meaning guessed |
//! | `0x1C` | `i32` | extra character spacing (0, -3, -5, -8, -10) | meaning guessed |
//! | `0x20` | `u32` | kerning-pair count | verified (file length) |
//! | `0x24` | `i16,i16` | vertical / horizontal offset (0 or -2) | meaning guessed |
//! | `0x28` | `char[64]` | PEG name, e.g. `cellfont.peg` | verified |
//! | `0x68` | `char[64]` | atlas bitmap name inside the PEG, e.g. `cellfont_nobdr.tga` | verified |
//! | `0xA8` | 20 bytes | zero in every file | verified |
//! | `0xBC` | `kerning_count * 4` | kerning pairs | verified |
//! | then | `char_count * 16` | character records | verified |
//! | then | `char_count * i32` | atlas U (pixel x of the glyph's left edge) | verified visually |
//! | then | `char_count * i32` | atlas V (pixel y of the glyph's top edge) | verified visually |
//!
//! Height note: some files store the pair at `0x14` as one 32-bit value (the
//! PC file reads `14,0` and the Xbox file `0,14`), others as two u16 values
//! (`px_digital` reads `28,24` in both).  [`Font::height`] takes the first
//! u16 and falls back to the second when it is zero.
//!
//! Kerning pair (4 bytes): `u8 left`, `u8 right`, `i8 adjustment`, `u8 pad`
//! (`0xCD`).  `left`/`right` are character *indices* (code minus first code),
//! not codes: cellfont pairs are A-T, A-V, A-W, A-Y, P-comma, P-period ...
//! (verified by reading them back).  Pairs are sorted by `left`.
//!
//! Character record (16 bytes): `i32 advance`, `i32 width` (glyph pixel width
//! in the atlas), `i32 offset` (horizontal bearing; 0 in most fonts, meaning
//! guessed), `i16 first kerning pair index` (`-1` = none; verified: cellfont
//! `A` points at the A-T pair), `i16 user data`.
//!
//! Character code = first code + index.  For the Latin fonts the codes are
//! Windows-1252 (index 114 = code 146 = right single quote, used in kerning);
//! [`code_for_char`] maps a Rust `char` into that space.  The `jap` font's
//! 1801 codes are a game-specific encoding (not mapped here).

use std::collections::HashMap;
use thiserror::Error;

const HEADER_SIZE: usize = 0xBC;
const CHAR_RECORD_SIZE: usize = 16;
const NAME_LEN: usize = 64;
const MAX_CHARS: usize = 65_536;

#[derive(Debug, Error)]
pub enum Error {
    #[error("VF3 is truncated: needs {needed} bytes, file has {len}")]
    Truncated { needed: usize, len: usize },
    #[error("VF3 has bad magic {0:?}")]
    BadMagic([u8; 4]),
    #[error("unsupported VF3 version {0}")]
    UnsupportedVersion(u32),
    #[error("VF3 count too large: {0}")]
    BadCount(&'static str),
}

/// Byte order of the source file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Platform {
    /// `.vf3_xbox2`, big-endian.
    Xbox2,
    /// `.vf3_pc`, little-endian.
    Pc,
}

/// One kerning pair (indices are character indices, not codes).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KerningPair {
    pub left: u8,
    pub right: u8,
    pub adjust: i8,
}

/// One character.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Glyph {
    /// Character code (first code + index).
    pub code: u32,
    /// Pen advance in pixels (before the font-wide `spacing`).
    pub advance: i32,
    /// Glyph width in atlas pixels.
    pub width: i32,
    /// Horizontal bearing in pixels (meaning guessed).
    pub offset: i32,
    /// First kerning pair whose `left` is this glyph, or -1.
    pub kerning_index: i16,
    pub user_data: i16,
    /// Atlas pixel x of the glyph's left edge.
    pub u: i32,
    /// Atlas pixel y of the glyph's top edge.
    pub v: i32,
}

/// A parsed VF3 font.
#[derive(Clone, Debug)]
pub struct Font {
    pub platform: Platform,
    pub version: u32,
    pub first_code: u32,
    pub format: u32,
    pub height_raw: [u16; 2],
    pub baseline_raw: u32,
    pub spacing: i32,
    pub offset_y: i16,
    pub offset_x: i16,
    /// PEG file name (as stored, e.g. `cellfont.peg`; the packfile entry is `cellfont.peg_xbox2`).
    pub peg_name: String,
    /// Atlas texture name inside the PEG.
    pub bitmap_name: String,
    pub kerning: Vec<KerningPair>,
    pub glyphs: Vec<Glyph>,
    by_code: HashMap<u32, usize>,
}

/// One positioned glyph rectangle, in output pixels, with atlas pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphQuad {
    pub code: u32,
    /// Top-left of the quad on screen.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Source rectangle in atlas pixels (divide by the atlas size for UVs).
    pub atlas_x: i32,
    pub atlas_y: i32,
    pub atlas_w: i32,
    pub atlas_h: i32,
}

/// Map a Rust `char` to the Windows-1252 code used by the Latin VF3 fonts.
pub fn code_for_char(ch: char) -> Option<u32> {
    const CP1252_80: [u16; 32] = [
        0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160,
        0x2039, 0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013,
        0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    ];
    let c = ch as u32;
    if c < 0x80 || (0xA0..0x100).contains(&c) {
        return Some(c);
    }
    CP1252_80
        .iter()
        .position(|&u| u != 0 && u as u32 == c)
        .map(|i| 0x80 + i as u32)
}

struct Rd<'a> {
    data: &'a [u8],
    big: bool,
}

impl Rd<'_> {
    fn u32(&self, at: usize) -> u32 {
        let b: [u8; 4] = self.data[at..at + 4].try_into().unwrap_or([0; 4]);
        if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }
    }
    fn i32(&self, at: usize) -> i32 {
        self.u32(at) as i32
    }
    fn u16(&self, at: usize) -> u16 {
        let b = [self.data[at], self.data[at + 1]];
        if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) }
    }
    fn name(&self, at: usize) -> String {
        let raw = &self.data[at..at + NAME_LEN];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(NAME_LEN);
        String::from_utf8_lossy(&raw[..end]).into_owned()
    }
}

impl Font {
    /// For fonts that only have capitals: small letters show the capital.
    pub fn small_as_capitals(&mut self) {
        for (small, big) in (0x61..=0x7A).chain(0xE0..=0xFE).map(|c| (c, c - 0x20)) {
            if let Some(&i) = self.by_code.get(&big) { self.by_code.insert(small, i); }
        }
    }

    /// Parse a whole `.vf3_xbox2` or `.vf3_pc` file.
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        if data.len() < HEADER_SIZE {
            return Err(Error::Truncated { needed: HEADER_SIZE, len: data.len() });
        }
        let magic: [u8; 4] = [data[0], data[1], data[2], data[3]];
        let (platform, big) = match &magic {
            b"TNFV" => (Platform::Xbox2, true),
            b"VFNT" => (Platform::Pc, false),
            _ => return Err(Error::BadMagic(magic)),
        };
        let r = Rd { data, big };
        let version = r.u32(4);
        if version != 2 {
            return Err(Error::UnsupportedVersion(version));
        }
        let count = r.u32(8) as usize;
        let kerning_count = r.u32(0x20) as usize;
        if count > MAX_CHARS {
            return Err(Error::BadCount("character count"));
        }
        if kerning_count > MAX_CHARS * 4 {
            return Err(Error::BadCount("kerning count"));
        }
        let records = HEADER_SIZE + kerning_count * 4;
        let us = records + count * CHAR_RECORD_SIZE;
        let vs = us + count * 4;
        let needed = vs + count * 4;
        if data.len() < needed {
            return Err(Error::Truncated { needed, len: data.len() });
        }
        let first_code = r.u32(0x0C);
        let kerning = (0..kerning_count)
            .map(|i| {
                let at = HEADER_SIZE + i * 4;
                KerningPair { left: data[at], right: data[at + 1], adjust: data[at + 2] as i8 }
            })
            .collect();
        let mut glyphs = Vec::with_capacity(count);
        let mut by_code = HashMap::with_capacity(count);
        for i in 0..count {
            let at = records + i * CHAR_RECORD_SIZE;
            let code = first_code.wrapping_add(i as u32);
            by_code.insert(code, i);
            glyphs.push(Glyph {
                code,
                advance: r.i32(at),
                width: r.i32(at + 4),
                offset: r.i32(at + 8),
                kerning_index: r.u16(at + 12) as i16,
                user_data: r.u16(at + 14) as i16,
                u: r.i32(us + i * 4),
                v: r.i32(vs + i * 4),
            });
        }
        Ok(Self {
            platform,
            version,
            first_code,
            format: r.u32(0x10),
            height_raw: [r.u16(0x14), r.u16(0x16)],
            baseline_raw: r.u32(0x18),
            spacing: r.i32(0x1C),
            offset_y: r.u16(0x24) as i16,
            offset_x: r.u16(0x26) as i16,
            peg_name: r.name(0x28),
            bitmap_name: r.name(0x68),
            kerning,
            glyphs,
            by_code,
        })
    }

    /// Glyph cell height in pixels (see the height note in the module docs).
    pub fn height(&self) -> u32 {
        let [a, b] = self.height_raw;
        if a != 0 { a as u32 } else { b as u32 }
    }

    /// Packfile entry name of the atlas PEG (`<name>.peg_xbox2`).
    pub fn peg_entry_name(&self) -> String {
        let stem = self.peg_name.strip_suffix(".peg").unwrap_or(&self.peg_name);
        format!("{stem}.peg_xbox2")
    }

    pub fn glyph_index(&self, code: u32) -> Option<usize> {
        self.by_code.get(&code).copied()
    }

    pub fn glyph(&self, code: u32) -> Option<&Glyph> {
        self.glyph_index(code).map(|i| &self.glyphs[i])
    }

    /// Kerning adjustment between two glyph indices (0 when none).
    pub fn kerning_between(&self, left: usize, right: usize) -> i32 {
        let Some(g) = self.glyphs.get(left) else { return 0 };
        if g.kerning_index < 0 {
            return 0;
        }
        self.kerning
            .iter()
            .skip(g.kerning_index as usize)
            .take_while(|p| p.left as usize == left)
            .find(|p| p.right as usize == right)
            .map_or(0, |p| p.adjust as i32)
    }

    /// Lay out `text` at pixel position (`x`, `y`) (top-left of the first line)
    /// with an integer-free `scale`.  `\n` starts a new line; characters with
    /// no glyph advance by the space width.  Returns one quad per visible glyph.
    pub fn layout(&self, text: &str, x: f32, y: f32, scale: f32) -> Vec<GlyphQuad> {
        let height = self.height() as i32;
        let space = self
            .glyph(32)
            .map_or(height / 3, |g| g.advance)
            .max(1);
        let mut quads = Vec::new();
        let (mut pen_x, mut pen_y) = (x, y);
        let mut previous: Option<usize> = None;
        for ch in text.chars() {
            if ch == '\n' {
                pen_x = x;
                pen_y += (height + 2) as f32 * scale;
                previous = None;
                continue;
            }
            let Some(index) = code_for_char(ch).and_then(|c| self.glyph_index(c)) else {
                pen_x += (space + self.spacing) as f32 * scale;
                previous = None;
                continue;
            };
            if let Some(prev) = previous {
                pen_x += self.kerning_between(prev, index) as f32 * scale;
            }
            let g = &self.glyphs[index];
            if g.width > 0 && ch != ' ' {
                quads.push(GlyphQuad {
                    code: g.code,
                    x: pen_x + g.offset as f32 * scale,
                    y: pen_y,
                    w: g.width as f32 * scale,
                    h: height as f32 * scale,
                    atlas_x: g.u,
                    atlas_y: g.v,
                    atlas_w: g.width,
                    atlas_h: height,
                });
            }
            pen_x += (g.advance + self.spacing) as f32 * scale;
            previous = Some(index);
        }
        quads
    }

    /// Width in pixels of the widest line of `text` at scale 1.
    pub fn measure(&self, text: &str) -> f32 {
        text.split('\n')
            .map(|line| {
                let q = self.layout(line, 0.0, 0.0, 1.0);
                q.last().map_or(0.0, |q| q.x + q.w)
            })
            .fold(0.0, f32::max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_garbage() {
        assert!(Font::parse(b"").is_err());
        assert!(Font::parse(&[0u8; 0x200]).is_err());
        let mut d = vec![0u8; HEADER_SIZE];
        d[..4].copy_from_slice(b"TNFV");
        d[7] = 2;
        d[8..12].copy_from_slice(&1000u32.to_be_bytes());
        assert!(matches!(Font::parse(&d), Err(Error::Truncated { .. })));
    }

    #[test]
    fn cp1252() {
        assert_eq!(code_for_char('A'), Some(65));
        assert_eq!(code_for_char('\u{2019}'), Some(146));
        assert_eq!(code_for_char('é'), Some(0xE9));
        assert_eq!(code_for_char('\u{4e00}'), None);
    }
}
