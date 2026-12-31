// SPDX-License-Identifier: Apache-2.0
//! CPU-side texture preparation: PEG entry -> GPU-ready mip chain.
//!
//! Runs on loader threads (no GPU access). Two paths:
//! - Block-compressed (BC1/BC2/BC3 = DXT1/3/5): level 0 is the original blocks,
//!   untiled from the Xbox 360 layout and byte-swapped to little-endian (exact,
//!   no re-encoding). Lower mips are box-filtered from the RGBA decode of level 0
//!   and re-encoded with a small range-fit encoder.
//! - RGBA8 (32-bit PEG formats, or when the adapter lacks BC support, or for
//!   sizes that are not a multiple of 4): RGBA decode + box-filtered mips.
//!
//! - Normal maps (PEG 0x258 DXN, 0x25B CTX1): decoded X/Y stored as linear RG8
//!   with box-filtered mips; the shader reconstructs Z.
//!
//! PEG entries carry no mip count we trust yet, so stored mips are ignored and
//! a full chain down to 1x1 is always generated.
//!
//! Every texture is classified by its alpha channel ([`AlphaMode`]) so the
//! renderer can pick opaque (no discard, early-Z), cut-out or blended drawing
//! from the data instead of from name heuristics.

use sr_formats::peg::{self, PegEntry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TexFormat {
    Rgba8,
    /// Linear two-channel (normal map X/Y).
    Rg8,
    Bc1,
    Bc2,
    Bc3,
}

impl TexFormat {
    /// Bytes per 4x4 block (BC) or per texel (RGBA8).
    pub fn unit_bytes(self) -> usize {
        match self {
            TexFormat::Rgba8 => 4,
            TexFormat::Rg8 => 2,
            TexFormat::Bc1 => 8,
            TexFormat::Bc2 | TexFormat::Bc3 => 16,
        }
    }
    pub fn is_block(self) -> bool {
        matches!(self, TexFormat::Bc1 | TexFormat::Bc2 | TexFormat::Bc3)
    }
}

/// How a texture's alpha channel should be drawn (measured on level 0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AlphaMode {
    /// (Almost) every texel has alpha >= 250: draw opaque, no discard.
    #[default]
    Opaque,
    /// Alpha is mostly 0 or 255 (fences, leaves, signs): alpha test.
    Cutout,
    /// Many texels have intermediate alpha (glass, decals, stains): blend.
    Blend,
}

/// Classify RGBA8 texels by alpha. Thresholds: < 0.2% non-opaque texels ->
/// opaque; otherwise blend when more than 40% of the non-opaque texels are
/// clearly intermediate (16..240), else cut-out.
pub fn classify_alpha(rgba: &[u8]) -> AlphaMode {
    let mut transparent = 0usize;
    let mut mid = 0usize;
    let total = rgba.len() / 4;
    for px in rgba.chunks_exact(4) {
        let a = px[3];
        if a < 250 {
            transparent += 1;
            if (16..240).contains(&a) {
                mid += 1;
            }
        }
    }
    if total == 0 || transparent * 500 < total {
        AlphaMode::Opaque
    } else if mid * 10 > transparent * 4 {
        AlphaMode::Blend
    } else {
        AlphaMode::Cutout
    }
}

/// tex18: true when >= 97% of the level-0 border texels have alpha < 24 (stamp decal).
pub fn border_clear(w: usize, h: usize, rgba: &[u8]) -> bool {
    if w < 2 || h < 2 || rgba.len() < w * h * 4 {
        return false;
    }
    let a = |x: usize, y: usize| rgba[(y * w + x) * 4 + 3];
    let (mut n, mut clear) = (0usize, 0usize);
    for x in 0..w {
        for y in [0, h - 1] {
            n += 1;
            clear += usize::from(a(x, y) < 24);
        }
    }
    for y in 1..h - 1 {
        for x in [0, w - 1] {
            n += 1;
            clear += usize::from(a(x, y) < 24);
        }
    }
    clear * 100 >= n * 97
}

/// A texture ready for upload: `levels[i]` is mip `i`, tightly packed rows.
#[derive(Clone)]
pub struct TextureData {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub format: TexFormat,
    pub levels: Vec<Vec<u8>>,
    pub alpha: AlphaMode,
    /// tex18: the outer texel ring is (almost) fully transparent: a "stamp" decal
    /// (graffiti, tags) that retail shows once; tiling decals (rust/dirt streaks) keep
    /// alpha at their borders and must wrap. See [`border_clear`].
    pub border_clear: bool,
}

impl TextureData {
    pub fn byte_size(&self) -> usize {
        self.levels.iter().map(Vec::len).sum()
    }

    /// Plain RGBA8 texture with a generated mip chain.
    pub fn from_rgba(name: &str, width: u32, height: u32, rgba: Vec<u8>) -> Self {
        let alpha = classify_alpha(&rgba);
        let border_clear = border_clear(width as usize, height as usize, &rgba); // tex18
        let levels = rgba_mips(width as usize, height as usize, rgba)
            .into_iter()
            .map(|(_, _, d)| d)
            .collect();
        Self { name: name.to_owned(), width, height, format: TexFormat::Rgba8, levels, alpha, border_clear }
    }

    /// cars25: decoded PEG RGBA -> texture; `*.tgn` normal maps become linear Rg8 (X, Y)
    /// like `from_peg` does for world normal maps (sRGB colour would bend the normals).
    pub fn from_rgba_auto(name: &str, width: u32, height: u32, rgba: Vec<u8>) -> Self {
        if !name.to_ascii_lowercase().ends_with(".tgn") {
            return Self::from_rgba(name, width, height, rgba);
        }
        let levels = rgba_mips(width as usize, height as usize, rgba)
            .into_iter()
            .map(|(_, _, d)| d.chunks_exact(4).flat_map(|p| [p[0], p[1]]).collect())
            .collect();
        Self { name: name.to_owned(), width, height, format: TexFormat::Rg8, levels, alpha: AlphaMode::Opaque, border_clear: false }
    }

    /// 1x1-based flat normal map (X = Y = 0.5): used when a draw has none.
    pub fn flat_normal(name: &str) -> Self {
        let n = 4usize;
        let rg = vec![128u8; n * n * 2];
        let levels = vec![rg, vec![128u8; 2 * 2 * 2], vec![128u8; 2]];
        Self { name: name.to_owned(), width: n as u32, height: n as u32, format: TexFormat::Rg8, levels, alpha: AlphaMode::Opaque, border_clear: false }
    }

    /// True for linear (non-colour) data such as normal maps.
    pub fn is_linear(&self) -> bool {
        self.format == TexFormat::Rg8
    }

    /// A small grey/magenta-free checkerboard used for missing textures.
    pub fn checker(name: &str) -> Self {
        let n = 64usize;
        let mut rgba = vec![0u8; n * n * 4];
        for y in 0..n {
            for x in 0..n {
                let v = if ((x / 8) + (y / 8)) % 2 == 0 { 150 } else { 110 };
                rgba[(y * n + x) * 4..][..4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        Self::from_rgba(name, n as u32, n as u32, rgba)
    }
}

/// mods175: a texture from plain RGBA8 texels (a mod's PNG), with mips and the usual alpha class.
pub fn from_rgba175(name: &str, w: u32, h: u32, rgba: Vec<u8>) -> TextureData {
    let alpha = classify_alpha(&rgba);
    let border_clear = border_clear(w as usize, h as usize, &rgba);
    let levels = rgba_mips(w as usize, h as usize, rgba).into_iter().map(|(_, _, d)| d).collect();
    TextureData { name: name.to_owned(), width: w, height: h, format: TexFormat::Rgba8, levels, alpha, border_clear }
}

/// Decode one PEG entry into an uploadable texture.
pub fn from_peg(data: &[u8], entry: &PegEntry, allow_bc: bool) -> Result<TextureData, String> {
    if entry.width == 0 || entry.height == 0 || entry.width > 8192 || entry.height > 8192 {
        return Err(format!("{}: bad size {}x{}", entry.name, entry.width, entry.height));
    }
    if matches!(entry.format, 0x258 | 0x25B) {
        let decoded = peg::decode(data, entry)?;
        let (w, h) = (decoded.width, decoded.height);
        let levels = rgba_mips(w, h, decoded.rgba)
            .into_iter()
            .map(|(_, _, d)| d.chunks_exact(4).flat_map(|p| [p[0], p[1]]).collect())
            .collect();
        return Ok(TextureData {
            name: entry.name.clone(),
            width: w as u32,
            height: h as u32,
            format: TexFormat::Rg8,
            levels,
            alpha: AlphaMode::Opaque,
            border_clear: false, // tex18
        });
    }
    if !peg::is_colour_format(entry.format) {
        return Err(format!("{}: not a colour format (0x{:03X})", entry.name, entry.format));
    }
    if entry.width == 0 || entry.height == 0 || entry.width > 8192 || entry.height > 8192 {
        return Err(format!("{}: bad size {}x{}", entry.name, entry.width, entry.height));
    }
    let decoded = peg::decode(data, entry)?;
    let (w, h) = (decoded.width, decoded.height);
    let bc = match entry.format {
        0x190 => Some(TexFormat::Bc1),
        0x191 => Some(TexFormat::Bc2),
        0x192 => Some(TexFormat::Bc3),
        _ => None,
    };
    let alpha = if entry.format == 0x190 && !decoded.rgba.chunks_exact(4).any(|p| p[3] < 128) {
        AlphaMode::Opaque
    } else {
        classify_alpha(&decoded.rgba)
    };
    let border_clear = border_clear(w, h, &decoded.rgba); // tex18
    let mips = rgba_mips(w, h, decoded.rgba);
    match bc {
        Some(format) if allow_bc && w % 4 == 0 && h % 4 == 0 => {
            let mut levels = Vec::with_capacity(mips.len());
            levels.push(untile_blocks(data, entry, format));
            for (mw, mh, rgba) in mips.iter().skip(1) {
                levels.push(encode_bc(*mw, *mh, rgba, format));
            }
            Ok(TextureData { name: entry.name.clone(), width: w as u32, height: h as u32, format, levels, alpha, border_clear })
        }
        _ => Ok(TextureData {
            name: entry.name.clone(),
            width: w as u32,
            height: h as u32,
            format: TexFormat::Rgba8,
            levels: mips.into_iter().map(|(_, _, d)| d).collect(),
            alpha,
            border_clear, // tex18
        }),
    }
}

/// Box-filtered mip chain down to 1x1, level 0 included. Returns (w, h, rgba).
pub fn rgba_mips(width: usize, height: usize, rgba: Vec<u8>) -> Vec<(usize, usize, Vec<u8>)> {
    let mut out = vec![(width, height, rgba)];
    loop {
        let (w, h, src) = out.last().unwrap();
        let (w, h) = (*w, *h);
        if w <= 1 && h <= 1 {
            break;
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let mut dst = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                let (x0, y0) = ((x * 2).min(w - 1), (y * 2).min(h - 1));
                let (x1, y1) = ((x * 2 + 1).min(w - 1), (y * 2 + 1).min(h - 1));
                for c in 0..4 {
                    let s = src[(y0 * w + x0) * 4 + c] as u32
                        + src[(y0 * w + x1) * 4 + c] as u32
                        + src[(y1 * w + x0) * 4 + c] as u32
                        + src[(y1 * w + x1) * 4 + c] as u32;
                    dst[(y * nw + x) * 4 + c] = ((s + 2) / 4) as u8;
                }
            }
        }
        out.push((nw, nh, dst));
    }
    out
}

/// Xbox 360 tiled surface address in elements (same as the PEG decoder).
fn tiled_offset(x: usize, y: usize, width: usize, log_bpp: usize) -> usize {
    let aligned_width = (width + 31) & !31;
    let macro_part = ((x >> 5) + (y >> 5) * (aligned_width >> 5)) << (log_bpp + 7);
    let micro = ((x & 7) + ((y & 6) << 2)) << log_bpp;
    let offset = macro_part
        + ((micro & !15) << 1)
        + (micro & 15)
        + ((y & 8) << (3 + log_bpp))
        + ((y & 1) << 4);
    (((offset & !511) << 3)
        + ((offset & 448) << 2)
        + (offset & 63)
        + ((y & 16) << 7)
        + (((((y & 8) >> 2) + (x >> 3)) & 3) << 6))
        >> log_bpp
}

/// Level-0 blocks in linear order, little-endian. Blocks outside the file are zero.
fn untile_blocks(data: &[u8], entry: &PegEntry, format: TexFormat) -> Vec<u8> {
    let bs = format.unit_bytes();
    let log_bpp = if bs == 8 { 3 } else { 4 };
    let (bw, bh) = (entry.width.div_ceil(4), entry.height.div_ceil(4));
    let mut out = vec![0u8; bw * bh * bs];
    // render14: honour the Xenos level layout (packed mip tail origin + surface
    // pitch), as peg::decode does. Textures whose short side is <= 16 texels
    // (e.g. misc-white.tga, base at block (4,0)) uploaded garbage/black blocks,
    // which turned the player's black tee half grey, half black.
    let (base, (ox, oy), pitch) = match peg::level_layout(entry, 0) {
        Some(l) => (entry.offset + l.offset, l.origin, l.pitch),
        None => (entry.offset, (0, 0), bw),
    };
    for by in 0..bh {
        for bx in 0..bw {
            let src = base + tiled_offset(bx + ox, by + oy, pitch, log_bpp) * bs;
            let Some(raw) = data.get(src..src + bs) else { continue };
            let dst = &mut out[(by * bw + bx) * bs..][..bs];
            for i in (0..bs).step_by(2) {
                dst[i] = raw[i + 1];
                dst[i + 1] = raw[i];
            }
        }
    }
    out
}

fn to565(c: [i32; 3]) -> u16 {
    let r = (c[0].clamp(0, 255) * 31 + 127) / 255;
    let g = (c[1].clamp(0, 255) * 63 + 127) / 255;
    let b = (c[2].clamp(0, 255) * 31 + 127) / 255;
    ((r << 11) | (g << 5) | b) as u16
}

fn from565(v: u16) -> [i32; 3] {
    [
        (((v >> 11) & 31) as i32 * 255) / 31,
        (((v >> 5) & 63) as i32 * 255) / 63,
        ((v & 31) as i32 * 255) / 31,
    ]
}

fn dist(a: [i32; 3], b: [i32; 3]) -> i32 {
    (a[0] - b[0]).pow(2) + (a[1] - b[1]).pow(2) + (a[2] - b[2]).pow(2)
}

/// 8-byte colour block. `punch`: BC1 3-colour mode with transparent index 3.
fn encode_colour(px: &[[u8; 4]; 16], punch: bool, out: &mut [u8]) {
    let mut lo = [255i32; 3];
    let mut hi = [0i32; 3];
    let mut any = false;
    for p in px {
        if punch && p[3] < 128 {
            continue;
        }
        any = true;
        for c in 0..3 {
            lo[c] = lo[c].min(p[c] as i32);
            hi[c] = hi[c].max(p[c] as i32);
        }
    }
    if !any {
        lo = [0; 3];
        hi = [0; 3];
    }
    for c in 0..3 {
        let inset = (hi[c] - lo[c]) / 16;
        lo[c] += inset;
        hi[c] -= inset;
    }
    let (mut c0, mut c1) = (to565(hi), to565(lo));
    if punch {
        if c0 > c1 {
            std::mem::swap(&mut c0, &mut c1);
        }
    } else if c0 < c1 {
        std::mem::swap(&mut c0, &mut c1);
    }
    let (p0, p1) = (from565(c0), from565(c1));
    let mut pal = [p0, p1, [0; 3], [0; 3]];
    let colours = if punch || c0 == c1 {
        pal[2] = [0, 1, 2].map(|c| (p0[c] + p1[c]) / 2);
        3
    } else {
        pal[2] = [0, 1, 2].map(|c| (2 * p0[c] + p1[c]) / 3);
        pal[3] = [0, 1, 2].map(|c| (p0[c] + 2 * p1[c]) / 3);
        4
    };
    let mut bits = 0u32;
    for (i, p) in px.iter().enumerate() {
        let idx = if punch && p[3] < 128 {
            3
        } else {
            let q = [p[0] as i32, p[1] as i32, p[2] as i32];
            (0..colours).min_by_key(|&k| dist(q, pal[k])).unwrap_or(0) as u32
        };
        bits |= idx << (i * 2);
    }
    out[0..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..8].copy_from_slice(&bits.to_le_bytes());
}

fn encode_alpha_bc3(px: &[[u8; 4]; 16], out: &mut [u8]) {
    let a0 = px.iter().map(|p| p[3]).max().unwrap_or(255);
    let a1 = px.iter().map(|p| p[3]).min().unwrap_or(255);
    out[0] = a0;
    out[1] = a1;
    let mut table = [a0 as i32; 8];
    table[1] = a1 as i32;
    if a0 > a1 {
        for i in 2..8 {
            table[i] = ((8 - i as i32) * a0 as i32 + (i as i32 - 1) * a1 as i32) / 7;
        }
    }
    let mut bits = 0u64;
    for (i, p) in px.iter().enumerate() {
        let a = p[3] as i32;
        let idx = if a0 > a1 { (0..8).min_by_key(|&k| (table[k] - a).abs()).unwrap_or(0) } else { 0 };
        bits |= (idx as u64) << (i * 3);
    }
    out[2..8].copy_from_slice(&bits.to_le_bytes()[..6]);
}

/// Encode an RGBA image (any size >= 1) into BC blocks covering its padded size.
fn encode_bc(w: usize, h: usize, rgba: &[u8], format: TexFormat) -> Vec<u8> {
    let bs = format.unit_bytes();
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let mut out = vec![0u8; bw * bh * bs];
    for by in 0..bh {
        for bx in 0..bw {
            let mut px = [[0u8; 4]; 16];
            for (i, p) in px.iter_mut().enumerate() {
                let x = (bx * 4 + i % 4).min(w - 1);
                let y = (by * 4 + i / 4).min(h - 1);
                p.copy_from_slice(&rgba[(y * w + x) * 4..][..4]);
            }
            let dst = &mut out[(by * bw + bx) * bs..][..bs];
            match format {
                TexFormat::Bc1 => {
                    let punch = px.iter().any(|p| p[3] < 128);
                    encode_colour(&px, punch, dst);
                }
                TexFormat::Bc2 => {
                    let mut bits = 0u64;
                    for (i, p) in px.iter().enumerate() {
                        bits |= ((p[3] as u64 * 15 + 127) / 255) << (i * 4);
                    }
                    dst[0..8].copy_from_slice(&bits.to_le_bytes());
                    encode_colour(&px, false, &mut dst[8..16]);
                }
                TexFormat::Bc3 => {
                    encode_alpha_bc3(&px, &mut dst[0..8]);
                    encode_colour(&px, false, &mut dst[8..16]);
                }
                TexFormat::Rgba8 | TexFormat::Rg8 => {}
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mips_reach_one() {
        let m = rgba_mips(8, 2, vec![255; 8 * 2 * 4]);
        assert_eq!(m.len(), 4);
        assert_eq!((m[3].0, m[3].1), (1, 1));
    }

    #[test]
    fn bc1_flat_block() {
        let rgba = vec![200u8, 100, 50, 255].repeat(16);
        let b = encode_bc(4, 4, &rgba, TexFormat::Bc1);
        assert_eq!(b.len(), 8);
        let c = from565(u16::from_le_bytes([b[0], b[1]]));
        assert!((c[0] - 200).abs() < 9 && (c[1] - 100).abs() < 5);
    }
}
