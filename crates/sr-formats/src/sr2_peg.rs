// SPDX-License-Identifier: Apache-2.0
//! sr2_40: Saints Row 2 PC texture packs: `*.peg_pc` (header / directory) + `*.g_peg_pc` (pixel data).
//!
//! Layout VERIFIED (sr2_39, python walker over all 6740 pegs.vpp_pc headers; mip sums == frame size):
//! little-endian, 0x18-byte header `GEKV` u32, u16 version 10, u16 platform 0, u32 header size
//! (== file length), u32 g_peg data size, u16 bitmap count, u16 flags, u16 total entries (>= bitmaps:
//! animated frames get extra entries), u16 alignment (16). Then `total` entries of 0x30 bytes and
//! `bitmaps` NUL-terminated names. Entry: u32 offset, u16 w, u16 h, u16 format, u16 palette fmt, u16 anim
//! tiles w/h, u16 frames @0x10, u16 flags @0x12, u32 name ptr, u16 pal size, u8 fps @0x1a, u8 mips @0x1b,
//! u32 frame size @0x1c, 16 zero bytes. An entry with frames > 1 is followed by frames-1 frame entries.
//! PC data is linear (no Xbox tiling). Mips are stored largest first, each frame = sum of its levels.
//! Formats (community enum, sizes VERIFIED): 400 DXT1, 401 DXT3, 402 DXT5, 403 565 (GUESSED by name),
//! 404 1555, 405 4444, 406 888, 407 8888, 410 A8. Channel order of the uncompressed formats is the
//! D3D9 convention (B,G,R[,A] in memory) - GUESSED for 404-406. sr2tex42: 407 VERIFIED B,G,R,A by eye on
//! retail always_loaded_effects glare_sirenblue.tga (blue), interface-chopshop1_1 (Boost magazine), ui_bms_01.

use crate::bytes::{ParseError, Result};

pub const SR2_PEG_MAGIC: &[u8; 4] = b"GEKV";
pub const SR2_PEG_VERSION: u16 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sr2PegFormat {
    Dxt1,
    Dxt3,
    Dxt5,
    R5G6B5,
    A1R5G5B5,
    A4R4G4B4,
    R8G8B8,
    A8R8G8B8,
    A8,
}

impl Sr2PegFormat {
    pub fn from_code(c: u16) -> Option<Self> {
        Some(match c {
            400 => Self::Dxt1,
            401 => Self::Dxt3,
            402 => Self::Dxt5,
            403 => Self::R5G6B5,
            404 => Self::A1R5G5B5,
            405 => Self::A4R4G4B4,
            406 => Self::R8G8B8,
            407 => Self::A8R8G8B8,
            410 => Self::A8,
            _ => return None,
        })
    }
    /// Bytes for one `w` x `h` level.
    pub fn level_size(self, w: usize, h: usize) -> usize {
        let blocks = w.div_ceil(4).max(1) * h.div_ceil(4).max(1);
        match self {
            Self::Dxt1 => blocks * 8,
            Self::Dxt3 | Self::Dxt5 => blocks * 16,
            Self::R5G6B5 | Self::A1R5G5B5 | Self::A4R4G4B4 => w * h * 2,
            Self::R8G8B8 => w * h * 3,
            Self::A8R8G8B8 => w * h * 4,
            Self::A8 => w * h,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Sr2PegEntry {
    pub name: String,
    /// Offset of frame 0 in the g_peg data (16-aligned).
    pub offset: u32,
    pub width: u16,
    pub height: u16,
    pub format: u16,
    pub flags: u16,
    pub frames: u16,
    pub fps: u8,
    pub mips: u8,
    /// Bytes of one frame (all mips).
    pub frame_size: u32,
    /// Offsets of every frame (frame 0 = `offset`; the rest from the following frame entries).
    pub frame_offsets: Vec<u32>,
}

impl Sr2PegEntry {
    pub fn kind(&self) -> Option<Sr2PegFormat> {
        Sr2PegFormat::from_code(self.format)
    }
    /// (byte offset inside a frame, width, height) of mip `level`.
    pub fn level(&self, level: usize) -> Option<(usize, usize, usize)> {
        let k = self.kind()?;
        if level >= self.mips.max(1) as usize {
            return None;
        }
        let (mut w, mut h, mut off) = (self.width as usize, self.height as usize, 0usize);
        for _ in 0..level {
            off += k.level_size(w, h);
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        Some((off, w, h))
    }
    /// Sum of all mip level sizes (== frame_size on every retail file).
    pub fn mip_sum(&self) -> Option<usize> {
        let k = self.kind()?;
        let (mut w, mut h, mut s) = (self.width as usize, self.height as usize, 0usize);
        for _ in 0..self.mips.max(1) {
            s += k.level_size(w, h);
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        Some(s)
    }
}

#[derive(Clone, Debug)]
pub struct Sr2Peg {
    pub version: u16,
    pub data_size: u32,
    pub align: u16,
    pub entries: Vec<Sr2PegEntry>,
}

fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or(ParseError::Eof { offset: o, wanted: 2, len: d.len() })
}
fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(ParseError::Eof { offset: o, wanted: 4, len: d.len() })
}

/// Parse a `.peg_pc` header file.
pub fn parse(d: &[u8]) -> Result<Sr2Peg> {
    if d.len() < 0x18 {
        return Err(ParseError::Eof { offset: 0, wanted: 0x18, len: d.len() });
    }
    if &d[0..4] != SR2_PEG_MAGIC {
        return Err(ParseError::Magic { found: u32_at(d, 0)?, expected: u32::from_le_bytes(*SR2_PEG_MAGIC) });
    }
    let version = u16_at(d, 4)?;
    if version != SR2_PEG_VERSION {
        return Err(ParseError::Version(version as u32));
    }
    let data_size = u32_at(d, 0x0c)?;
    let nb = u16_at(d, 0x10)? as usize;
    let tot = u16_at(d, 0x14)? as usize;
    let align = u16_at(d, 0x16)?;
    if tot < nb {
        return Err(ParseError::Invalid(format!("sr2 peg: {tot} entries < {nb} bitmaps")));
    }
    let mut raw = Vec::with_capacity(tot);
    for i in 0..tot {
        let o = 0x18 + i * 0x30;
        if d.len() < o + 0x30 {
            return Err(ParseError::Eof { offset: o, wanted: 0x30, len: d.len() });
        }
        raw.push((u32_at(d, o)?, u16_at(d, o + 4)?, u16_at(d, o + 6)?, u16_at(d, o + 8)?, u16_at(d, o + 0x10)?, u16_at(d, o + 0x12)?, d[o + 0x1a], d[o + 0x1b], u32_at(d, o + 0x1c)?));
    }
    // names
    let mut names = Vec::with_capacity(nb);
    let mut p = 0x18 + tot * 0x30;
    for _ in 0..nb {
        let tail = d.get(p..).ok_or(ParseError::Eof { offset: p, wanted: 1, len: d.len() })?;
        let n = tail.iter().position(|&b| b == 0).ok_or_else(|| ParseError::Invalid(format!("sr2 peg: name at {p:#x} not terminated")))?;
        names.push(String::from_utf8_lossy(&tail[..n]).into_owned());
        p += n + 1;
    }
    let mut entries = Vec::with_capacity(nb);
    let mut i = 0;
    for name in names {
        let Some(&(offset, w, h, format, frames, flags, fps, mips, fsz)) = raw.get(i) else {
            return Err(ParseError::Invalid(format!("sr2 peg: bitmap {name} has no entry")));
        };
        let nf = frames.max(1) as usize;
        let frame_offsets: Vec<u32> = (0..nf).map(|f| if nb == tot { offset + f as u32 * fsz } else { raw.get(i + f).map(|r| r.0).unwrap_or(offset + f as u32 * fsz) }).collect();
        i += if nb == tot { 1 } else { nf };
        entries.push(Sr2PegEntry { name, offset, width: w, height: h, format, flags, frames, fps, mips, frame_size: fsz, frame_offsets });
    }
    Ok(Sr2Peg { version, data_size, align, entries })
}

#[derive(Clone, Debug)]
pub struct Sr2Image {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

fn c565(v: u16) -> [u8; 3] {
    let r = (v >> 11) & 31;
    let g = (v >> 5) & 63;
    let b = v & 31;
    [((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8]
}

/// BC1 colour block -> 16 RGBA texels. `four` forces the 4-colour mode (DXT3/5 colour part).
fn bc1_block(b: &[u8], four: bool, out: &mut [[u8; 4]; 16]) {
    let c0 = u16::from_le_bytes([b[0], b[1]]);
    let c1 = u16::from_le_bytes([b[2], b[3]]);
    let (p0, p1) = (c565(c0), c565(c1));
    let mut pal = [[0u8; 4]; 4];
    pal[0] = [p0[0], p0[1], p0[2], 255];
    pal[1] = [p1[0], p1[1], p1[2], 255];
    if c0 > c1 || four {
        for k in 0..3 {
            pal[2][k] = ((2 * p0[k] as u16 + p1[k] as u16) / 3) as u8;
            pal[3][k] = ((p0[k] as u16 + 2 * p1[k] as u16) / 3) as u8;
        }
        pal[2][3] = 255;
        pal[3][3] = 255;
    } else {
        for k in 0..3 {
            pal[2][k] = ((p0[k] as u16 + p1[k] as u16) / 2) as u8;
        }
        pal[2][3] = 255;
        pal[3] = [0, 0, 0, 0];
    }
    let idx = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
    for (t, o) in out.iter_mut().enumerate() {
        *o = pal[((idx >> (2 * t)) & 3) as usize];
    }
}

fn bc3_alpha(b: &[u8], out: &mut [[u8; 4]; 16]) {
    let (a0, a1) = (b[0] as u16, b[1] as u16);
    let mut pal = [0u8; 8];
    pal[0] = a0 as u8;
    pal[1] = a1 as u8;
    if a0 > a1 {
        for k in 1..7u16 {
            pal[k as usize + 1] = (((7 - k) * a0 + k * a1) / 7) as u8;
        }
    } else {
        for k in 1..5u16 {
            pal[k as usize + 1] = (((5 - k) * a0 + k * a1) / 5) as u8;
        }
        pal[6] = 0;
        pal[7] = 255;
    }
    let mut bits = 0u64;
    for k in 0..6 {
        bits |= (b[2 + k] as u64) << (8 * k);
    }
    for (t, o) in out.iter_mut().enumerate() {
        o[3] = pal[((bits >> (3 * t)) & 7) as usize];
    }
}

/// Decode mip `level` of `frame` of `e` from the g_peg_pc data.
pub fn decode(g: &[u8], e: &Sr2PegEntry, frame: usize, level: usize) -> Result<Sr2Image> {
    let k = e.kind().ok_or_else(|| ParseError::Invalid(format!("sr2 peg: {} format {} unsupported", e.name, e.format)))?;
    let (lo, w, h) = e.level(level).ok_or_else(|| ParseError::Invalid(format!("sr2 peg: {} has no mip {level}", e.name)))?;
    let fo = *e.frame_offsets.get(frame).ok_or_else(|| ParseError::Invalid(format!("sr2 peg: {} has no frame {frame}", e.name)))? as usize;
    let start = fo + lo;
    let size = k.level_size(w, h);
    let src = g.get(start..start + size).ok_or(ParseError::Eof { offset: start, wanted: size, len: g.len() })?;
    let mut rgba = vec![0u8; w * h * 4];
    match k {
        Sr2PegFormat::Dxt1 | Sr2PegFormat::Dxt3 | Sr2PegFormat::Dxt5 => {
            let bs = if k == Sr2PegFormat::Dxt1 { 8 } else { 16 };
            let bw = w.div_ceil(4).max(1);
            let mut px = [[0u8; 4]; 16];
            for (bi, blk) in src.chunks_exact(bs).enumerate() {
                let (bx, by) = (bi % bw, bi / bw);
                match k {
                    Sr2PegFormat::Dxt1 => bc1_block(blk, false, &mut px),
                    Sr2PegFormat::Dxt3 => {
                        bc1_block(&blk[8..], true, &mut px);
                        for (t, p) in px.iter_mut().enumerate() {
                            let a = (blk[t / 2] >> (4 * (t % 2))) & 15;
                            p[3] = a * 17;
                        }
                    }
                    _ => {
                        bc1_block(&blk[8..], true, &mut px);
                        bc3_alpha(blk, &mut px);
                    }
                }
                for (t, p) in px.iter().enumerate() {
                    let (x, y) = (bx * 4 + t % 4, by * 4 + t / 4);
                    if x < w && y < h {
                        rgba[(y * w + x) * 4..][..4].copy_from_slice(p);
                    }
                }
            }
        }
        _ => {
            for i in 0..w * h {
                let o = &mut rgba[i * 4..i * 4 + 4];
                match k {
                    Sr2PegFormat::R5G6B5 => {
                        let c = c565(u16::from_le_bytes([src[i * 2], src[i * 2 + 1]]));
                        o.copy_from_slice(&[c[0], c[1], c[2], 255]);
                    }
                    Sr2PegFormat::A1R5G5B5 => {
                        let v = u16::from_le_bytes([src[i * 2], src[i * 2 + 1]]);
                        let f = |s: u16| (((v >> s) & 31) << 3 | ((v >> s) & 31) >> 2) as u8;
                        o.copy_from_slice(&[f(10), f(5), f(0), if v & 0x8000 != 0 { 255 } else { 0 }]);
                    }
                    Sr2PegFormat::A4R4G4B4 => {
                        let v = u16::from_le_bytes([src[i * 2], src[i * 2 + 1]]);
                        let f = |s: u16| (((v >> s) & 15) * 17) as u8;
                        o.copy_from_slice(&[f(8), f(4), f(0), f(12)]);
                    }
                    Sr2PegFormat::R8G8B8 => o.copy_from_slice(&[src[i * 3 + 2], src[i * 3 + 1], src[i * 3], 255]),
                    Sr2PegFormat::A8R8G8B8 => o.copy_from_slice(&[src[i * 4 + 2], src[i * 4 + 1], src[i * 4], src[i * 4 + 3]]),
                    Sr2PegFormat::A8 => o.copy_from_slice(&[255, 255, 255, src[i]]),
                    _ => unreachable!(),
                }
            }
        }
    }
    Ok(Sr2Image { width: w, height: h, rgba })
}

/// Encode a minimal valid `.peg_pc` header (tests and tools).
pub fn build_header(bitmaps: &[(&str, u16, u16, u16, u8, u32, u32)]) -> Vec<u8> {
    // (name, w, h, format, mips, offset, frame_size)
    let tot = bitmaps.len();
    let mut d = Vec::new();
    d.extend_from_slice(SR2_PEG_MAGIC);
    d.extend_from_slice(&SR2_PEG_VERSION.to_le_bytes());
    d.extend_from_slice(&0u16.to_le_bytes());
    d.extend_from_slice(&0u32.to_le_bytes()); // header size, patched
    let data: u32 = bitmaps.iter().map(|b| b.5 + b.6).max().unwrap_or(0);
    d.extend_from_slice(&data.to_le_bytes());
    d.extend_from_slice(&(tot as u16).to_le_bytes());
    d.extend_from_slice(&0u16.to_le_bytes());
    d.extend_from_slice(&(tot as u16).to_le_bytes());
    d.extend_from_slice(&16u16.to_le_bytes());
    for &(_, w, h, f, mips, off, fsz) in bitmaps {
        let mut e = [0u8; 0x30];
        e[0..4].copy_from_slice(&off.to_le_bytes());
        e[4..6].copy_from_slice(&w.to_le_bytes());
        e[6..8].copy_from_slice(&h.to_le_bytes());
        e[8..10].copy_from_slice(&f.to_le_bytes());
        e[0x10..0x12].copy_from_slice(&1u16.to_le_bytes());
        e[0x1a] = 1;
        e[0x1b] = mips;
        e[0x1c..0x20].copy_from_slice(&fsz.to_le_bytes());
        d.extend_from_slice(&e);
    }
    for b in bitmaps {
        d.extend_from_slice(b.0.as_bytes());
        d.push(0);
    }
    let n = d.len() as u32;
    d[8..12].copy_from_slice(&n.to_le_bytes());
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sr2peg40_synthetic_formats() {
        // 4x4 of each format, one mip.
        let fmts: [(u16, usize); 9] = [(400, 8), (401, 16), (402, 16), (403, 32), (404, 32), (405, 32), (406, 48), (407, 64), (410, 16)];
        let mut bm = Vec::new();
        let mut off = 0u32;
        let names: Vec<String> = fmts.iter().map(|f| format!("t{}.tga", f.0)).collect();
        for (i, &(f, sz)) in fmts.iter().enumerate() {
            bm.push((names[i].as_str(), 4u16, 4u16, f, 1u8, off, sz as u32));
            off += (sz as u32).div_ceil(16) * 16;
        }
        let hdr = build_header(&bm);
        let p = parse(&hdr).unwrap();
        assert_eq!(p.entries.len(), 9);
        let mut g = vec![0u8; off as usize];
        // DXT1: c0 = pure red 0xF800 > c1 = blue 0x001F, indices 0 -> all red
        g[0..2].copy_from_slice(&0xF800u16.to_le_bytes());
        g[2..4].copy_from_slice(&0x001Fu16.to_le_bytes());
        // DXT1 texel 1 = index 1 (blue)
        g[4] = 0b0000_0100;
        for e in &p.entries {
            assert_eq!(e.mip_sum().unwrap(), e.frame_size as usize, "{}", e.name);
            let im = decode(&g, e, 0, 0).unwrap();
            assert_eq!((im.width, im.height, im.rgba.len()), (4, 4, 64));
        }
        let im = decode(&g, &p.entries[0], 0, 0).unwrap();
        assert_eq!(&im.rgba[0..4], &[255, 0, 0, 255]);
        assert_eq!(&im.rgba[4..8], &[0, 0, 255, 255]);
        // 8888 BGRA in memory -> RGBA
        let e = &p.entries[7];
        let o = e.offset as usize;
        g[o..o + 4].copy_from_slice(&[10, 20, 30, 40]);
        let im = decode(&g, e, 0, 0).unwrap();
        assert_eq!(&im.rgba[0..4], &[30, 20, 10, 40]);
        // A8
        let e = &p.entries[8];
        g[e.offset as usize] = 77;
        assert_eq!(&decode(&g, e, 0, 0).unwrap().rgba[0..4], &[255, 255, 255, 77]);
        // DXT5 alpha: a0=255 a1=0 index 1 for texel 0 -> 0
        let e = &p.entries[2];
        let o = e.offset as usize;
        g[o] = 255;
        g[o + 1] = 0;
        g[o + 2] = 1;
        let im = decode(&g, e, 0, 0).unwrap();
        assert_eq!(im.rgba[3], 0);
        assert_eq!(im.rgba[7], 255);
    }

    #[test]
    fn sr2peg40_mips_and_errors() {
        let hdr = build_header(&[("a.tga", 256, 256, 400, 7, 0, 43688)]);
        let p = parse(&hdr).unwrap();
        let e = &p.entries[0];
        assert_eq!(e.mip_sum(), Some(43688));
        assert_eq!(e.level(1), Some((32768, 128, 128)));
        assert_eq!(e.level(6), Some((43680, 4, 4)));
        assert!(e.level(7).is_none());
        assert!(parse(b"GEKV").is_err());
        let mut bad = hdr.clone();
        bad[0] = b'X';
        assert!(parse(&bad).is_err());
        // empty peg (retail: 24 bytes, nb 0)
        let empty = build_header(&[]);
        assert_eq!(empty.len(), 24);
        assert_eq!(parse(&empty).unwrap().entries.len(), 0);
        // truncated data errs, no panic
        assert!(decode(&[0u8; 100], e, 0, 0).is_err());
    }

    fn samples_dir() -> Option<std::path::PathBuf> {
        if let Some(d) = std::env::var_os("SR2_PEG_SAMPLES") {
            return Some(d.into());
        }
        let d = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s39/sr2/peg");
        d.is_dir().then_some(d)
    }

    /// Retail SR2 samples (extracted from pegs.vpp_pc + textures.vpp_pc by sr2_39). Writes small
    /// PPM dumps to $SR2_PEG_DUMP when set (to LOOK at them).
    #[test]
    fn sr2peg40_retail_samples() {
        let Some(dir) = samples_dir() else {
            eprintln!("sr2peg40: samples not found - SKIPPED");
            return;
        };
        let dump = std::env::var_os("SR2_PEG_DUMP").map(std::path::PathBuf::from);
        let mut files = 0;
        let mut bitmaps = 0;
        for de in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = de.path();
            if p.extension().map_or(true, |x| x != "peg_pc") {
                continue;
            }
            let h = std::fs::read(&p).unwrap();
            let g = std::fs::read(p.with_extension("g_peg_pc")).unwrap();
            let peg = parse(&h).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            assert_eq!(peg.data_size as usize, g.len(), "{}", p.display());
            assert_eq!(u32_at(&h, 8).unwrap() as usize, h.len());
            for e in &peg.entries {
                assert_eq!(e.mip_sum(), Some(e.frame_size as usize), "{} {}", p.display(), e.name);
                assert_eq!(e.offset % peg.align as u32, 0);
                assert!(e.offset as usize + e.frame_size as usize <= g.len());
                for l in 0..e.mips as usize {
                    let im = decode(&g, e, 0, l).unwrap();
                    assert_eq!(im.rgba.len(), im.width * im.height * 4);
                }
                bitmaps += 1;
                if let Some(dd) = &dump {
                    let im = decode(&g, e, 0, 0).unwrap();
                    let stem = p.file_stem().unwrap().to_string_lossy().to_string();
                    let mut out = format!("P6\n{} {}\n255\n", im.width, im.height).into_bytes();
                    for px in im.rgba.chunks_exact(4) {
                        out.extend_from_slice(&px[..3]);
                    }
                    let _ = std::fs::create_dir_all(dd);
                    let _ = std::fs::write(dd.join(format!("{stem}__{}.ppm", e.name.replace('.', "_"))), out);
                }
            }
            files += 1;
        }
        eprintln!("sr2peg40: retail samples {files} files {bitmaps} bitmaps decoded (all mips)");
        assert!(files >= 1);
    }

    /// Whole retail pegs.vpp_pc + textures.vpp_pc when the SR2 install is found.
    #[test]
    fn sr2peg40_retail_install() {
        let Some(dir) = crate::sr2_vpp::find_sr2_install() else {
            eprintln!("sr2peg40: SR2 install not found (set SR2_DIR) - SKIPPED");
            return;
        };
        let (Ok(pegs), Ok(texs)) = (crate::sr2_vpp::Sr2Vpp::open(dir.join("pegs.vpp_pc")), crate::sr2_vpp::Sr2Vpp::open(dir.join("textures.vpp_pc"))) else {
            eprintln!("sr2peg40: pegs/textures.vpp_pc not readable in {} - SKIPPED", dir.display());
            return;
        };
        let (mut ok, mut bad, mut dec) = (0, 0, 0);
        let mut fmts = std::collections::BTreeMap::new();
        let mut bad_names = Vec::new();
        for e in &pegs.entries {
            let h = pegs.read(e).unwrap();
            match parse(&h) {
                Ok(p) if p.entries.iter().all(|b| b.kind().is_none() || b.mip_sum() == Some(b.frame_size as usize) || b.mip_sum().map(|m| m * b.frames.max(1) as usize) == Some(b.frame_size as usize)) => {
                    for b in &p.entries {
                        *fmts.entry((b.format, b.frames > 1)).or_insert(0usize) += 1;
                    }
                    ok += 1;
                    let stem = e.name.trim_end_matches(".peg_pc");
                    if dec < 200 {
                        if let Some(ge) = texs.find(&format!("{stem}.g_peg_pc")) {
                            let g = texs.read(ge).unwrap();
                            for b in &p.entries {
                                if decode(&g, b, 0, 0).is_ok() {
                                    dec += 1;
                                }
                            }
                        }
                    }
                }
                r => {
                    bad += 1;
                    if bad_names.len() < 5 {
                        bad_names.push(format!("{} {:?}", e.name, r.err()));
                    }
                }
            }
        }
        // sr2_40: dump 2 examples per format + animated frames 0/1 to $SR2_PEG_DUMP (to LOOK at channel order).
        if let Some(dd) = std::env::var_os("SR2_PEG_DUMP").map(std::path::PathBuf::from) {
            let mut seen: std::collections::BTreeMap<(u16, bool), usize> = Default::default();
            for e in &pegs.entries {
                let Ok(p) = parse(&pegs.read(e).unwrap()) else { continue };
                let want: Vec<&Sr2PegEntry> = p.entries.iter().filter(|b| matches!(b.format, 401 | 403 | 407 | 410) || b.frames > 1).filter(|b| seen.get(&(b.format, b.frames > 1)).copied().unwrap_or(0) < 2).collect();
                if want.is_empty() {
                    continue;
                }
                let stem = e.name.trim_end_matches(".peg_pc");
                let Some(ge) = texs.find(&format!("{stem}.g_peg_pc")) else { continue };
                let g = texs.read(ge).unwrap();
                for b in want {
                    *seen.entry((b.format, b.frames > 1)).or_insert(0) += 1;
                    for f in 0..(b.frames.max(1) as usize).min(2) {
                        match decode(&g, b, f, 0) {
                            Ok(im) => {
                                let mut out = format!("P6\n{} {}\n255\n", im.width, im.height).into_bytes();
                                let mut amin = 255u8;
                                for px in im.rgba.chunks_exact(4) {
                                    out.extend_from_slice(&px[..3]);
                                    amin = amin.min(px[3]);
                                }
                                eprintln!("sr2peg40 dump: {stem} {} fmt {} {}x{} frames {} fps {} f{f} offs {:?} alpha min {amin}", b.name, b.format, im.width, im.height, b.frames, b.fps, &b.frame_offsets[..b.frame_offsets.len().min(4)]);
                                let _ = std::fs::create_dir_all(&dd);
                                let _ = std::fs::write(dd.join(format!("i_{}_{stem}__{}_f{f}.ppm", b.format, b.name.replace('.', "_"))), out);
                            }
                            Err(er) => eprintln!("sr2peg40 dump: {stem} {} fmt {} ERR {er}", b.name, b.format),
                        }
                    }
                }
            }
        }
        eprintln!("sr2peg40: retail pegs {ok} ok {bad} bad {bad_names:?}, {dec} bitmaps decoded; (format, animated) counts {fmts:?}");
        assert_eq!(bad, 0);
    }
}
