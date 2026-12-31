// SPDX-License-Identifier: Apache-2.0
//! Car-level texture names and material block.
//!
//! Texture names: header `+0x2C` count, `+0x30` offset of a table of absolute
//! u32 offsets to NUL-terminated names (VERIFIED, 84/84 files).
//!
//! Material block at header `+0x34`, same layout as in world meshes/chunks
//! (walk VERIFIED on all 84 cars: it ends 0..0x68 bytes before the section that
//! header `+0x04` points to; the gap is the per-part u32 lists, see
//! [`crate::car::Part::shape_list`]):
//! ```text
//! align 16: header 12 bytes {u16 material count, u16 secondary count, ...}
//! align 16: count * 56-byte records {u32 shader hash, u32 id, u16 n6, u16 ntex,
//!   .., +0x14 i16 n8, .., +0x1C u16 nconstA, u16 nidxA, .., +0x28 u16 nconstB, u16 nidxB}
//! align 16, then per material:
//!   align 4, ntex * 12 {u32 parameter hash, u32 texture index, u16 slot, u16 0}
//!   align 4, n8 * 8
//!   for A, B: align 16, nconst * 24 {u32 hash, u16 index, u16 0, f32[4]}, align 16, nidx * 2
//!   align 4, n6 * 6
//! secondary: align 4, count * 16, each followed by (align 4, u16(+8) * 4)
//! ```
//! Texture parameter hashes seen on cars (meaning GUESSED from texture names):
//! 0x69b48f91 diffuse, 0xc596a112 decal/livery, 0x5c9ff0a8 alpha, 0x8918b5e6 dirt
//! pattern, 0x94b490e8 dirt mask, 0x2808eb90 normal, 0xd9ba6450 damage normal,
//! 0x6738f7fb paint flecks, 0x80ab3f75 glass cracks, 0xe848c9ca specular/emissive.

use crate::read::{Cursor, cstr_at, f32_at, i16_at, u16_at, u32_at};
use crate::{Error, Result};

pub const DIFFUSE: u32 = 0x69b4_8f91;
pub const DECAL: u32 = 0xc596_a112;
pub const CRACKS: u32 = 0x80ab_3f75;
/// cars25: more texture slots (meaning GUESSED from names, see module doc).
pub const NORMAL: u32 = 0x2808_eb90;
pub const SPECULAR: u32 = 0xe848_c9ca;
pub const DIRT_PATTERN: u32 = 0x8918_b5e6;
pub const DIRT_MASK: u32 = 0x94b4_90e8;
/// cars25: per-material dirt amount constant (0..1; 0 where the mask is shd_noise01). GUESSED.
pub const DIRT_AMOUNT: u32 = 0xa407_b0ff;
/// cars25: second body paint shader (bumpers/lower trims, same slots as PAINT_SHADER).
pub const PAINT2_SHADER: u32 = 0x1177_12ad;
/// Body paint shader (paint colour multiplies the diffuse; GUESSED from use:
/// every exterior body panel material of every car uses it).
pub const PAINT_SHADER: u32 = 0xb53b_b71e;
/// Light lens shader (diffuse + crack map; headlight/taillight covers). GUESSED.
pub const LENS_SHADER: u32 = 0x055c_3e11;
/// Window glass (no diffuse; used by every door/side/rear window part). GUESSED.
pub const WINDOW_SHADER: u32 = 0xefbc_0802;
/// Mirror glass (no diffuse; on mirror parts). GUESSED.
pub const MIRROR_SHADER: u32 = 0x7abe_4ee0;

#[derive(Clone, Debug, Default)]
pub struct Material {
    pub shader: u32,
    pub id: u32,
    /// (parameter hash, texture name index)
    pub textures: Vec<(u32, u32)>,
    /// Shader constants (parameter hash, values) from both constant lists.
    pub constants: Vec<(u32, [f32; 4])>,
}

impl Material {
    pub fn texture(&self, hash: u32) -> Option<u32> {
        self.textures.iter().find(|(h, _)| *h == hash).map(|(_, t)| *t)
    }
}

pub fn texture_names(file: &[u8]) -> Result<Vec<String>> {
    let count = u32_at(file, 0x2c)? as usize;
    let table = u32_at(file, 0x30)? as usize;
    if count > 4096 {
        return Err(Error::Invalid(format!("{count} textures")));
    }
    (0..count)
        .map(|i| cstr_at(file, u32_at(file, table + 4 * i)? as usize))
        .collect()
}

/// Walk the material block at absolute offset `at`; returns the materials and
/// the end offset of the block.
pub fn materials(file: &[u8], at: usize) -> Result<(Vec<Material>, usize)> {
    let mut w = Cursor::new(file, at);
    w.align(16);
    let h = w.take(12)?;
    let nm = u16_at(file, h)? as usize;
    let n2 = u16_at(file, h + 2)? as usize;
    let mut out = Vec::with_capacity(nm);
    if nm > 0 {
        w.align(16);
        let recs = w.take(nm * 56)?;
        w.align(16);
        for i in 0..nm {
            let m = recs + 56 * i;
            let mut mat = Material {
                shader: u32_at(file, m)?,
                id: u32_at(file, m + 4)?,
                ..Default::default()
            };
            w.align(4);
            let ntex = u16_at(file, m + 10)? as usize;
            let t = w.take(ntex * 12)?;
            for k in 0..ntex {
                mat.textures.push((u32_at(file, t + 12 * k)?, u32_at(file, t + 12 * k + 4)?));
            }
            w.align(4);
            w.take(i16_at(file, m + 20)?.max(0) as usize * 8)?;
            for off in [28usize, 40] {
                w.align(16);
                let n = u16_at(file, m + off)? as usize;
                let c = w.take(n * 24)?;
                for k in 0..n {
                    let o = c + 24 * k;
                    mat.constants.push((
                        u32_at(file, o)?,
                        [f32_at(file, o + 8)?, f32_at(file, o + 12)?, f32_at(file, o + 16)?, f32_at(file, o + 20)?],
                    ));
                }
                w.align(16);
                w.take(u16_at(file, m + off + 2)? as usize * 2)?;
            }
            w.align(4);
            w.take(u16_at(file, m + 8)? as usize * 6)?;
            out.push(mat);
        }
    }
    if n2 > 0 {
        w.align(4);
        let e = w.take(n2 * 16)?;
        for i in 0..n2 {
            w.align(4);
            w.take(u16_at(file, e + 16 * i + 8)? as usize * 4)?;
        }
    }
    Ok((out, w.c))
}
