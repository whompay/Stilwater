// SPDX-License-Identifier: Apache-2.0
//! Xbox 360 PEG texture containers (`.peg_xbox2`, magic "VKEG").
//!
//! 0x18-byte header: +4 u16 version (8), +6 u16 platform (3), +8 u32 header size,
//! +0xC u32 data size, +0x10 u16 texture count, +0x14 u16 ENTRY count (verified:
//! animated textures add one entry per extra frame, so +0x14 >= +0x10; reading only
//! +0x10 entries drops the last ones, e.g. `streetlamp01.tga` / `a01_brick05_co.tga`
//! in sr_chunk02). Then 0x48-byte entries: +0 u32 absolute data offset, +4 u16
//! width, +6 u16 height, +8 u16 format, +0xC u16 frame count (first frame entry
//! only; the following frames are separate entries with the same name), +0x14 u8
//! storage flags (0x10 / 0x20 below; 0x01 and 0x04 unknown), +0x15 u8 fps,
//! +0x16 u8 mip count, +0x17..0x47 name.
//!
//! Surfaces use the Xbox 360 GPU tiling (32x32 element macro tiles, elements are
//! 4x4 blocks for BC formats). Storage: a texture with flag 0x20 (or 0x00) stores
//! its full mip chain: each level until the packed tail fills whole 32x32-block
//! tiles; the packed tail (levels whose short side is <= 16 texels, Xenos rule
//! `ceil_log2(min(w, h)) - 4`) takes one more tile. A flag-0x10 texture stores
//! only its base level.
//!
//! PACKED PAIRS: a 0x10 texture ("partner") may share its stored offset with a
//! 0x20 texture ("owner"); 14,081 of 79,605 entries in all 1,152 PEGs are such
//! partners. The partner lives in the unused bottom half (tile rows 16..31) of one
//! of the owner's 32x32-element tiles; its base = that tile + 16 rows x 32
//! elements x the partner's element size, tiled with its own width from there.
//! Which tile: a chain of `t + 1` tiles (t = packed-tail level, clamped to the
//! stored mip count) is counted for both; the partner's tiles END with the
//! owner's, so its base shares owner tile `owner_tiles - partner_tiles` (tile 0
//! if the partner has more tiles). E.g. a 64x64 partner with 5 mips (3 tiles) in
//! a 128x128 owner (4 tiles) sits in the owner's 64x64 tile; with 1 mip it sits
//! in the owner's packed-tail tile. Verified byte-exact against unpaired copies of
//! the same texture (same name, size, format) in other PEGs, see
//! `examples/peg_check.rs` and docs/sr-formats.md. (Guess, consistent with this:
//! the partner's smaller mips fill the bottom halves of the following owner tiles.) [`entries`] returns the corrected offset
//! (`stored_offset` keeps the raw value).
//!
//! Formats (PEG numbering 0x190 + n follows D3D order): 0x190 DXT1, 0x191 DXT3,
//! 0x192 DXT5, 0x193 R5G6B5, 0x194 A1R5G5B5, 0x195 A4R4G4B4, 0x197 A8R8G8B8 (all
//! verified except 0x193/0x195, unseen; the only 0x194 texture, `flat-green.tga`
//! in sr_alwaysload, is one constant big-endian value 0xBF75); normal maps 0x25B
//! (8 bytes per block, decoded as CTX1: two 8:8 X/Y endpoints + 2-bit indices) and
//! 0x258 (16 bytes per block, decoded as DXN/BC5); for those `rgba` holds X, Y,
//! reconstructed Z, 255.

#[derive(Clone, Debug)]
pub struct PegEntry {
    pub name: String,
    pub offset: usize,
    pub width: usize,
    pub height: usize,
    pub format: u16,
    /// Entry +0x14 flags (0x10 / 0x20 = packed pair members, see module docs).
    pub flags: u8,
    /// Entry +0x16 mip level count.
    pub mips: u8,
    /// Entry +0xC frame count (animated textures; 1 otherwise).
    pub frames: u16,
    /// Offset as stored in the entry (differs from `offset` for packed partners).
    pub stored_offset: usize,
}

/// (block width in texels, bytes per block) of a PEG format.
pub fn format_block(format: u16) -> Option<(usize, usize)> {
    Some(match format {
        0x190 | 0x25B => (4, 8),
        0x191 | 0x192 | 0x258 => (4, 16),
        0x193..=0x195 => (1, 2),
        0x197 => (1, 4),
        _ => return None,
    })
}

fn ceil_log2(value: usize) -> u32 {
    usize::BITS - value.max(1).saturating_sub(1).leading_zeros()
}

/// Level index of the Xenos packed mip tail (levels whose short side is <= 16
/// texels share one tile), clamped to the stored levels: the number of 32x32
/// tiles a texture's chain takes is this + 1.
fn tail_level(entry: &PegEntry) -> usize {
    let tail = ceil_log2(entry.width.min(entry.height)).saturating_sub(4) as usize;
    tail.min(entry.mips.max(1) as usize - 1)
}

/// Byte offset, from an owner texture's base, where its packed 0x10 partner is
/// stored (see module docs).
fn packed_slot(owner: &PegEntry, partner: &PegEntry) -> Option<usize> {
    let (bw_texels, block_bytes) = format_block(owner.format)?;
    let (_, partner_element_bytes) = format_block(partner.format)?;
    // The partner's tiles end with the owner's: its base level shares the owner
    // tile that is (partner tile count) tiles before the end.
    let first = (tail_level(owner) + 1).saturating_sub(tail_level(partner) + 1);
    let mut offset = 0;
    for level in 0..first {
        let w = (owner.width >> level).max(1).div_ceil(bw_texels);
        let h = (owner.height >> level).max(1).div_ceil(bw_texels);
        offset += w.next_multiple_of(32) * h.next_multiple_of(32) * block_bytes;
    }
    Some(offset + 16 * 32 * partner_element_bytes)
}

/// Where one mip level of a texture is stored, relative to the texture's offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelLayout {
    /// Level size in texels.
    pub width: usize,
    pub height: usize,
    /// Byte offset of the level's tiled surface from [`PegEntry::offset`].
    pub offset: usize,
    /// Element (block) position of the level inside that surface: non-zero for
    /// levels in the packed mip tail.
    pub origin: (usize, usize),
    /// Surface pitch in elements (the tiling width).
    pub pitch: usize,
}

/// Layout of mip `level` (Xenos rules, as in Xenia's `GetPackedMipOffset`):
/// levels before the packed tail are separate surfaces, each padded to whole
/// 32x32-element tiles (mips use power-of-two padded sizes); the levels whose
/// short side is <= 16 texels share one tail surface (pitch of the first tail
/// level), level `packed_base + p` at 16 >> p texels along x (taller or square
/// textures) or y (wider ones) for p < 3, then smaller ones along the other axis.
/// So a texture whose base is <= 16 texels on its short side does NOT start at
/// its offset: a 16x16 DXT1 base sits at block (4, 0) of its tile. Verified on
/// `misc-white.tga` (16x16 DXT1, always_loaded): 16x16 / 8x8 / 4x4 levels at block
/// x 4 / 2 / 1; and over all PEGs by comparing each base level, box-filtered,
/// with its stored mip 1 (`examples/peg_check.rs`).
pub fn level_layout(entry: &PegEntry, level: usize) -> Option<LevelLayout> {
    let (bw, block_bytes) = format_block(entry.format)?;
    let (width, height) = (entry.width.max(1), entry.height.max(1));
    let (log_w, log_h) = (ceil_log2(width), ceil_log2(height));
    let packed_base = log_w.min(log_h).saturating_sub(4) as usize;
    let dims = |l: usize| {
        if l == 0 {
            (width, height)
        } else {
            ((width.next_power_of_two() >> l).max(1), (height.next_power_of_two() >> l).max(1))
        }
    };
    let elements = |l: usize| {
        let (w, h) = dims(l);
        (w.div_ceil(bw), h.div_ceil(bw))
    };
    let mut offset = 0;
    for l in 0..level.min(packed_base) {
        let (w, h) = elements(l);
        offset += w.next_multiple_of(32) * h.next_multiple_of(32) * block_bytes;
    }
    let (w, h) = dims(level);
    if level < packed_base {
        return Some(LevelLayout { width: w, height: h, offset, origin: (0, 0), pitch: elements(level).0 });
    }
    let p = level - packed_base;
    let wide = log_w > log_h;
    let texels = if p < 3 {
        16 >> p
    } else {
        let long = if wide { log_w } else { log_h } as usize - packed_base;
        (1 << long) >> (p - 2)
    };
    let along_y = (p < 3) == wide;
    let origin = if along_y { (0, texels / bw) } else { (texels / bw, 0) };
    let pitch = elements(packed_base).0.max(origin.0 + 1);
    Some(LevelLayout { width: w, height: h, offset, origin, pitch })
}

#[derive(Clone)]
pub struct DecodedTexture {
    pub name: String,
    pub width: usize,
    pub height: usize,
    pub format: u16,
    pub rgba: Vec<u8>,
    /// DXT1 with punch-through transparency in use.
    #[allow(dead_code)]
    pub has_cutout: bool,
}

/// Number of bytes needed from the start of a PEG to read its entry table.
pub fn header_size(data: &[u8]) -> Option<usize> {
    if data.len() < 0x18 || &data[0..4] != b"VKEG" {
        return None;
    }
    Some(0x18 + entry_count(data) * 0x48)
}

/// Entry count (+0x14; +0x10, the texture count, if +0x14 is zero).
fn entry_count(data: &[u8]) -> usize {
    let entries = u16::from_be_bytes([data[0x14], data[0x15]]) as usize;
    if entries > 0 { entries } else { u16::from_be_bytes([data[0x10], data[0x11]]) as usize }
}

pub fn entries(data: &[u8]) -> Result<Vec<PegEntry>, String> {
    if data.len() < 0x18 || &data[0..4] != b"VKEG" {
        return Err("Not a PEG texture container".to_owned());
    }
    let count = entry_count(data);
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let base = 0x18 + index * 0x48;
        let Some(entry) = data.get(base..base + 0x48) else {
            break;
        };
        let offset = u32::from_be_bytes(entry[0..4].try_into().unwrap()) as usize;
        let width = u16::from_be_bytes([entry[4], entry[5]]) as usize;
        let height = u16::from_be_bytes([entry[6], entry[7]]) as usize;
        let format = u16::from_be_bytes([entry[8], entry[9]]);
        let raw = &entry[0x17..0x47];
        let length = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
        let name = String::from_utf8_lossy(&raw[..length]).trim().to_owned();
        out.push(PegEntry {
            name,
            offset,
            width,
            height,
            format,
            flags: entry[0x14],
            mips: entry[0x16],
            frames: u16::from_be_bytes([entry[0xC], entry[0xD]]),
            stored_offset: offset,
        });
    }
    // Relocate packed 0x10 textures into their 0x20 owner's tile padding.
    let mut by_offset: std::collections::HashMap<usize, Vec<usize>> = Default::default();
    for (i, e) in out.iter().enumerate() {
        by_offset.entry(e.offset).or_default().push(i);
    }
    for group in by_offset.values().filter(|g| g.len() == 2) {
        let (a, b) = (group[0], group[1]);
        let (packed, owner) = match (out[a].flags & 0x30, out[b].flags & 0x30) {
            (0x10, 0x20) => (a, b),
            (0x20, 0x10) => (b, a),
            _ => continue,
        };
        if let Some(delta) = packed_slot(&out[owner], &out[packed]) {
            out[packed].offset += delta;
        }
    }
    Ok(out)
}

/// Xbox 360 tiled surface address, in elements (`log_bpp` = log2 bytes per
/// element: 3 for DXT1 blocks, 4 for DXT3/5 blocks, 2 for 32-bit texels).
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

/// BC4 / DXT5-alpha style 8-entry table.
fn bc4_table(a0: u8, a1: u8) -> [u8; 8] {
    let (a0, a1) = (a0 as u16, a1 as u16);
    let mut table = [0_u8; 8];
    table[0] = a0 as u8;
    table[1] = a1 as u8;
    if a0 > a1 {
        for i in 0..6 {
            table[i + 2] = (((6 - i as u16) * a0 + (i as u16 + 1) * a1) / 7) as u8;
        }
    } else {
        for i in 0..4 {
            table[i + 2] = (((4 - i as u16) * a0 + (i as u16 + 1) * a1) / 5) as u8;
        }
        table[6] = 0;
        table[7] = 255;
    }
    table
}

fn rgb565(value: u16) -> [u8; 3] {
    [
        (((value >> 11) & 31) * 255 / 31) as u8,
        (((value >> 5) & 63) * 255 / 63) as u8,
        ((value & 31) * 255 / 31) as u8,
    ]
}

pub fn is_colour_format(format: u16) -> bool {
    matches!(format, 0x190..=0x195 | 0x197)
}

/// Rainbow-noise score of a decoded RGBA image: mean chroma (colour minus its grey
/// level) difference between neighbouring 4x4 block averages, summed over RGB.
/// Correct decodes of the city PEGs score ~4 (median; 99th percentile ~45); a
/// colour texture decoded from another texture's normal-map data scores ~115.
/// Above [`NOISE_THRESHOLD`] a decode is very likely wrong.
pub fn noise_score(width: usize, height: usize, rgba: &[u8]) -> f32 {
    let (bw, bh) = (width / 4, height / 4);
    if bw < 2 || bh < 2 || rgba.len() < width * height * 4 {
        return 0.0;
    }
    let mut chroma = vec![[0f32; 3]; bw * bh];
    for by in 0..bh {
        for bx in 0..bw {
            let mut sum = [0f32; 3];
            for y in 0..4 {
                for x in 0..4 {
                    let p = ((by * 4 + y) * width + bx * 4 + x) * 4;
                    for c in 0..3 {
                        sum[c] += rgba[p + c] as f32;
                    }
                }
            }
            let grey = (sum[0] + sum[1] + sum[2]) / 3.0;
            chroma[by * bw + bx] = [(sum[0] - grey) / 16.0, (sum[1] - grey) / 16.0, (sum[2] - grey) / 16.0];
        }
    }
    let diff = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs();
    let (mut h, mut v) = (0f64, 0f64);
    for by in 0..bh {
        for bx in 0..bw {
            let c = chroma[by * bw + bx];
            if bx + 1 < bw {
                h += diff(c, chroma[by * bw + bx + 1]) as f64;
            }
            if by + 1 < bh {
                v += diff(c, chroma[(by + 1) * bw + bx]) as f64;
            }
        }
    }
    ((h / ((bw - 1) * bh) as f64 + v / (bw * (bh - 1)) as f64) / 2.0) as f32
}

/// [`noise_score`] above which a decode counts as rainbow noise.
pub const NOISE_THRESHOLD: f32 = 60.0;

pub fn decode(data: &[u8], entry: &PegEntry) -> Result<DecodedTexture, String> {
    decode_level(data, entry, 0)
}

/// Decode mip `level` (0 = base) of a texture; see [`level_layout`]. Levels the
/// PEG does not store (>= [`PegEntry::mips`]) decode from whatever follows.
pub fn decode_level(data: &[u8], entry: &PegEntry, level: usize) -> Result<DecodedTexture, String> {
    let format = entry.format;
    let Some(layout) = level_layout(entry, level) else {
        return Err(format!("Unsupported PEG format 0x{format:03X}"));
    };
    let (width, height) = (layout.width, layout.height);
    let (ox, oy) = layout.origin;
    let pitch = layout.pitch;
    let base = entry.offset + layout.offset;
    let mut rgba = vec![0_u8; width * height * 4];
    let mut has_cutout = false;
    match format {
        0x197 => {
            for y in 0..height {
                for x in 0..width {
                    let source = base + tiled_offset(x + ox, y + oy, pitch, 2) * 4;
                    let Some(texel) = data.get(source..source + 4) else {
                        continue;
                    };
                    let target = (y * width + x) * 4;
                    rgba[target] = texel[1];
                    rgba[target + 1] = texel[2];
                    rgba[target + 2] = texel[3];
                    rgba[target + 3] = texel[0];
                }
            }
        }
        0x193..=0x195 => {
            for y in 0..height {
                for x in 0..width {
                    let source = base + tiled_offset(x + ox, y + oy, pitch, 1) * 2;
                    let Some(texel) = data.get(source..source + 2) else {
                        continue;
                    };
                    let v = u16::from_be_bytes([texel[0], texel[1]]);
                    let c5 = |s: u16| (((v >> s) & 31) * 255 / 31) as u8;
                    let c4 = |s: u16| (((v >> s) & 15) * 17) as u8;
                    let px = match format {
                        0x193 => {
                            let [r, g, b] = rgb565(v);
                            [r, g, b, 255]
                        }
                        0x194 => [c5(10), c5(5), c5(0), if v & 0x8000 != 0 { 255 } else { 0 }],
                        _ => [c4(8), c4(4), c4(0), c4(12)],
                    };
                    let target = (y * width + x) * 4;
                    rgba[target..target + 4].copy_from_slice(&px);
                    has_cutout |= format == 0x194 && px[3] == 0;
                }
            }
        }
        0x258 | 0x25B => {
            let block_size = if format == 0x25B { 8 } else { 16 };
            let log_bpp = if block_size == 8 { 3 } else { 4 };
            let (width_blocks, height_blocks) = (width.div_ceil(4), height.div_ceil(4));
            for block_y in 0..height_blocks {
                for block_x in 0..width_blocks {
                    let source =
                        base + tiled_offset(block_x + ox, block_y + oy, pitch, log_bpp) * block_size;
                    let Some(raw) = data.get(source..source + block_size) else {
                        continue;
                    };
                    let mut block = [0_u8; 16];
                    block[..block_size].copy_from_slice(raw);
                    for pair in block[..block_size].as_chunks_mut::<2>().0 {
                        pair.swap(0, 1);
                    }
                    let mut xy = [[0_u8; 2]; 16];
                    if block_size == 8 {
                        // CTX1: X0 Y0 X1 Y1, then 2-bit indices.
                        let (p0, p1) = ([block[0] as u16, block[1] as u16], [block[2] as u16, block[3] as u16]);
                        let bits = u32::from_le_bytes(block[4..8].try_into().unwrap());
                        for (pixel, out) in xy.iter_mut().enumerate() {
                            let i = (bits >> (pixel * 2)) & 3;
                            for c in 0..2 {
                                out[c] = match i {
                                    0 => p0[c],
                                    1 => p1[c],
                                    2 => (2 * p0[c] + p1[c]) / 3,
                                    _ => (p0[c] + 2 * p1[c]) / 3,
                                } as u8;
                            }
                        }
                    } else {
                        // DXN: two BC4 blocks (X, then Y).
                        for c in 0..2 {
                            let table = bc4_table(block[c * 8], block[c * 8 + 1]);
                            let b = &block[c * 8 + 2..c * 8 + 8];
                            let bits = u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], 0, 0]);
                            for (pixel, out) in xy.iter_mut().enumerate() {
                                out[c] = table[((bits >> (pixel * 3)) & 7) as usize];
                            }
                        }
                    }
                    for (pixel, [nx, ny]) in xy.iter().copied().enumerate() {
                        let x = block_x * 4 + pixel % 4;
                        let y = block_y * 4 + pixel / 4;
                        if x >= width || y >= height {
                            continue;
                        }
                        let (fx, fy) = (nx as f32 / 127.5 - 1.0, ny as f32 / 127.5 - 1.0);
                        let fz = (1.0 - fx * fx - fy * fy).max(0.0).sqrt();
                        let target = (y * width + x) * 4;
                        rgba[target..target + 4].copy_from_slice(&[nx, ny, ((fz + 1.0) * 127.5) as u8, 255]);
                    }
                }
            }
        }
        0x190..=0x192 => {
            let block_size = if format == 0x190 { 8 } else { 16 };
            let log_bpp = if block_size == 8 { 3 } else { 4 };
            let width_blocks = width.div_ceil(4);
            let height_blocks = height.div_ceil(4);
            for block_y in 0..height_blocks {
                for block_x in 0..width_blocks {
                    let source =
                        base + tiled_offset(block_x + ox, block_y + oy, pitch, log_bpp) * block_size;
                    let Some(raw) = data.get(source..source + block_size) else {
                        continue;
                    };
                    let mut block = [0_u8; 16];
                    block[..block_size].copy_from_slice(raw);
                    for pair in block[..block_size].as_chunks_mut::<2>().0 {
                        pair.swap(0, 1);
                    }
                    let colour = if block_size == 8 { 0 } else { 8 };
                    let c0 = u16::from_le_bytes([block[colour], block[colour + 1]]);
                    let c1 = u16::from_le_bytes([block[colour + 2], block[colour + 3]]);
                    let (p0, p1) = (rgb565(c0), rgb565(c1));
                    let mut palette = [[0_u8; 3]; 4];
                    palette[0] = p0;
                    palette[1] = p1;
                    let punch = block_size == 8 && c0 <= c1;
                    for channel in 0..3 {
                        let (a, b) = (p0[channel] as u16, p1[channel] as u16);
                        if punch {
                            palette[2][channel] = ((a + b) / 2) as u8;
                        } else {
                            palette[2][channel] = ((2 * a + b) / 3) as u8;
                            palette[3][channel] = ((a + 2 * b) / 3) as u8;
                        }
                    }
                    let bits =
                        u32::from_le_bytes(block[colour + 4..colour + 8].try_into().unwrap());
                    let mut alphas = [255_u8; 16];
                    if format == 0x191 {
                        let alpha_bits = u64::from_le_bytes(block[0..8].try_into().unwrap());
                        for (pixel, alpha) in alphas.iter_mut().enumerate() {
                            *alpha = (((alpha_bits >> (pixel * 4)) & 15) * 17) as u8;
                        }
                    } else if format == 0x192 {
                        let (a0, a1) = (block[0] as u16, block[1] as u16);
                        let alpha_bits = u64::from_le_bytes([
                            block[2], block[3], block[4], block[5], block[6], block[7], 0, 0,
                        ]);
                        let mut table = [0_u8; 8];
                        table[0] = a0 as u8;
                        table[1] = a1 as u8;
                        if a0 > a1 {
                            for i in 0..6 {
                                table[i + 2] =
                                    (((6 - i as u16) * a0 + (i as u16 + 1) * a1) / 7) as u8;
                            }
                        } else {
                            for i in 0..4 {
                                table[i + 2] =
                                    (((4 - i as u16) * a0 + (i as u16 + 1) * a1) / 5) as u8;
                            }
                            table[6] = 0;
                            table[7] = 255;
                        }
                        for (pixel, alpha) in alphas.iter_mut().enumerate() {
                            *alpha = table[((alpha_bits >> (pixel * 3)) & 7) as usize];
                        }
                    }
                    for (pixel, alpha) in alphas.iter().copied().enumerate() {
                        let x = block_x * 4 + pixel % 4;
                        let y = block_y * 4 + pixel / 4;
                        if x >= width || y >= height {
                            continue;
                        }
                        let index = ((bits >> (pixel * 2)) & 3) as usize;
                        let target = (y * width + x) * 4;
                        rgba[target..target + 3].copy_from_slice(&palette[index]);
                        rgba[target + 3] = if punch && index == 3 {
                            has_cutout = true;
                            0
                        } else {
                            alpha
                        };
                    }
                }
            }
        }
        other => return Err(format!("Unsupported PEG format 0x{other:03X}")),
    }
    Ok(DecodedTexture {
        name: entry.name.clone(),
        width,
        height,
        format,
        rgba,
        has_cutout,
    })
}
