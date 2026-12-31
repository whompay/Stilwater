// SPDX-License-Identifier: Apache-2.0
//! Havok MOPP blocks as stored in the chunk collision blob.
//!
//! Block layout (big endian), VERIFIED on all stock chunks:
//!
//! | off | type | meaning |
//! |---|---|---|
//! | +0 | 4 B | `PPOM` |
//! | +4 | u32 | version, 300 |
//! | +8 | f32 ×3 | quantisation offset (game space) |
//! | +20 | f32 | quantisation scale |
//! | +24 | u32 | code size (0 = no collision for this mesh) |
//! | +28 | bytes | bytecode |
//!
//! The next block starts at the next 64-byte boundary measured from the start of
//! the blob (not the file). There is one block per mesh entry, in mesh-entry
//! order, then one chunk-wide block over the collidable instances.
//!
//! The bytecode is only walked to enumerate every terminal key (no spatial
//! query). Opcode sizes follow the reference decoder (`mopp.py`); every split
//! visits both children.

use crate::Error;

/// One parsed MOPP block (borrowing its bytecode).
#[derive(Clone, Debug)]
pub struct MoppBlock<'a> {
    /// Offset of the block inside the collision blob.
    pub at: usize,
    pub version: u32,
    pub offset: [f32; 3],
    pub scale: f32,
    pub code: &'a [u8],
}

fn be32(b: &[u8], at: usize) -> Result<u32, Error> {
    b.get(at..at + 4)
        .map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
        .ok_or_else(|| Error::Invalid(format!("MOPP blob truncated at {at:#x}")))
}

/// Split a collision blob into its MOPP blocks.
pub fn blocks(blob: &[u8]) -> Result<Vec<MoppBlock<'_>>, Error> {
    let mut out = Vec::new();
    let mut c = 0usize;
    while c < blob.len() {
        if blob.get(c..c + 4) != Some(b"PPOM") {
            return Err(Error::Invalid(format!("no PPOM magic at blob offset {c:#x}")));
        }
        let f = |o: usize| be32(blob, c + o).map(f32::from_bits);
        let n = be32(blob, c + 24)? as usize;
        let code = blob
            .get(c + 28..c + 28 + n)
            .ok_or_else(|| Error::Invalid(format!("MOPP code of {n} B at {c:#x} leaves the blob")))?;
        out.push(MoppBlock {
            at: c,
            version: be32(blob, c + 4)?,
            offset: [f(8)?, f(12)?, f(16)?],
            scale: f(20)?,
            code,
        });
        c = (c + 28 + n).div_ceil(64) * 64;
    }
    Ok(out)
}

/// Upper bound on keys from one block (corrupt-data guard).
const MAX_KEYS: usize = 1 << 22;
const MAX_DEPTH: usize = 256;

/// Every terminal key reachable in `code` (in traversal order, may repeat).
pub fn keys(code: &[u8]) -> Result<Vec<u32>, Error> {
    let mut out = Vec::new();
    if !code.is_empty() {
        walk(code, 0, 0, 0, &mut out)?;
    }
    Ok(out)
}

fn walk(code: &[u8], mut i: usize, mut off: u32, depth: usize, out: &mut Vec<u32>) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(Error::Invalid("MOPP tree too deep".into()));
    }
    let byte = |at: usize| {
        code.get(at)
            .copied()
            .ok_or_else(|| Error::Invalid(format!("MOPP code ends inside an instruction at {at:#x}")))
    };
    let be16 = |at: usize| -> Result<u32, Error> { Ok((byte(at)? as u32) << 8 | byte(at + 1)? as u32) };
    let emit = |k: u32, off: u32, out: &mut Vec<u32>| {
        if out.len() >= MAX_KEYS {
            return Err(Error::Invalid("too many MOPP keys".into()));
        }
        out.push(off.wrapping_add(k));
        Ok(())
    };
    loop {
        let op = byte(i)?;
        match op {
            0x30..=0x4F => return emit((op - 0x30) as u32, off, out),
            0x50 => return emit(byte(i + 1)? as u32, off, out),
            0x51 => return emit(be16(i + 1)?, off, out),
            0x52 => return emit((byte(i + 1)? as u32) << 16 | be16(i + 2)?, off, out),
            0x53 => return emit(be16(i + 1)? << 16 | be16(i + 3)?, off, out),
            0x05 => i += 2 + byte(i + 1)? as usize,
            0x06 => i += 3 + be16(i + 1)? as usize,
            0x07 => i += 4 + ((byte(i + 1)? as usize) << 16 | be16(i + 2)? as usize),
            0x08 => i += 5 + ((be16(i + 1)? as usize) << 16 | be16(i + 3)? as usize),
            0x00 => return Ok(()),
            0x09 => {
                off = off.wrapping_add(byte(i + 1)? as u32);
                i += 2;
            }
            0x0A => {
                off = off.wrapping_add(be16(i + 1)?);
                i += 3;
            }
            0x0B => {
                off = be16(i + 1)? << 16 | be16(i + 3)?;
                i += 5;
            }
            0x01..=0x04 => i += 4,
            0x10..=0x1C => {
                let j = byte(i + 3)? as usize;
                walk(code, i + 4, off, depth + 1, out)?;
                i += 4 + j;
            }
            0x23..=0x25 => {
                let (j1, j2) = (be16(i + 3)? as usize, be16(i + 5)? as usize);
                walk(code, i + 7 + j1, off, depth + 1, out)?;
                i += 7 + j2;
            }
            // move9: 0x20-0x22 are single-plane splits with an 8-bit jump:
            // [op, plane, jump] -> children at i + 3 and i + 3 + jump. Walking them as
            // 3-byte no-ops skipped ~2% of the MOPP code (e.g. sidewalk/curb triangles
            // of sr_chunk02 TER_02_blk at the prologue start had no collision).
            0x20..=0x22 => {
                let j = byte(i + 2)? as usize;
                walk(code, i + 3, off, depth + 1, out)?;
                i += 3 + j;
            }
            0x26..=0x28 => i += 3,
            0x29..=0x2B => i += 7,
            _ => return Err(Error::Invalid(format!("unknown MOPP opcode {op:#04x} at {i:#x}"))),
        }
    }
}
