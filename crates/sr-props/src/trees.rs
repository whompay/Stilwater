// SPDX-License-Identifier: Apache-2.0
//! SpeedTree placements: the chunk tail section `movers404` (sr-chunk `tail.rs`).
//!
//! VERIFIED (examples/mover_ids.rs over every `sr_chunk*`): the record's +8 word is
//! the lower-case CRC-32 (sr-hash `volition_crc`) of a SpeedTree source name, e.g.
//! 0x7ED89ACB = `american_boxwood_1.spt`. All 17,311 records in the city match one of
//! the 21 placed `.spt_xbox2` files (preload_lower.vpp), so these records are tree
//! placements, not movers. Positions are game space (X mirrored below), not near
//! any chunk instance (median 4 m from the nearest one).
//! Record (96 B, big-endian): +8 tree hash, +12 position, +24 3x3 rotation (row
//! vectors, like chunk instances), +60 scale (GUESSED meaning; the SpeedTree models
//! are about 1 unit tall, so this is the tree size in metres), +88 flags (raw).

use crate::math::{engine_transform, Transform};
use crate::error::{PropError, Result};

/// One placed tree.
#[derive(Clone, Debug)]
pub struct TreePlacement {
    /// CRC-32 of the lower-case `.spt` source name, see [`tree_hash`].
    pub tree: u32,
    /// Engine-space transform (X mirrored; includes the scale).
    pub transform: Transform,
    pub flags: u32,
}

/// Hash used by the placement records: CRC-32 (reflected 0xEDB88320, init 0, no
/// final xor) over the ASCII-lower-cased name, e.g. `"american_boxwood_1.spt"`.
pub fn tree_hash(name: &str) -> u32 {
    let mut c = 0u32;
    for b in name.bytes() {
        c ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    c
}

fn be32(d: &[u8], at: usize) -> Result<u32> {
    d.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| PropError::Invalid(format!("tree record read at {at:#x}")))
}

/// Tree placements of a chunk (empty when the chunk has none). Records with a
/// non-finite transform or an absurd scale are skipped.
pub fn tree_placements(data: &[u8]) -> Result<Vec<TreePlacement>> {
    let layout = sr_chunk::layout::walk(data)?;
    let (sections, _) = sr_chunk::tail::walk(data, &layout)?;
    let Some(s) = sections.iter().find(|s| s.name == "movers404") else { return Ok(Vec::new()) };
    let n = be32(data, s.start)? as usize;
    if n > s.end.saturating_sub(s.start + 4) / 96 {
        return Err(PropError::Invalid(format!("tree count {n} exceeds its section")));
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let at = s.start + 4 + 96 * i;
        let f = |o: usize| be32(data, at + o).map(f32::from_bits);
        let position = [f(12)?, f(16)?, f(20)?];
        let mut rotation = [[0.0f32; 3]; 3];
        for (r, row) in rotation.iter_mut().enumerate() {
            for (c, v) in row.iter_mut().enumerate() {
                *v = f(24 + (r * 3 + c) * 4)?;
            }
        }
        let scale = f(60)?;
        let finite = position.iter().chain(rotation.iter().flatten()).all(|v| v.is_finite() && v.abs() < 1.0e5);
        if !finite || !scale.is_finite() || !(0.01..=200.0).contains(&scale) {
            continue;
        }
        out.push(TreePlacement { tree: be32(data, at + 8)?, transform: engine_transform(position, rotation, scale), flags: be32(data, at + 88)? });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn hash_matches_known_tree() {
        assert_eq!(super::tree_hash("american_boxwood_1.spt"), 0x7ED8_9ACB);
        assert_eq!(super::tree_hash("Blue_Spruce_3.SPT"), 0x3D25_52D0);
    }

    #[test]
    fn truncated_chunk_is_an_error() {
        assert!(super::tree_placements(&[0u8; 64]).is_err());
    }
}
