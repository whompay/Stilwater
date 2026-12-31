// SPDX-License-Identifier: Apache-2.0
use crate::error::{PropError, Result};
use crate::math::{engine_transform, Transform};
use sr_chunk::layout::Layout;

/// A retained tail range from the verified chunk walk.  The bytes are owned so
/// a caller may unload the source chunk after building an entity cache.
#[derive(Clone, Debug)]
pub struct RawTailSection {
    pub name: String,
    pub start: usize,
    pub end: usize,
    pub count: i64,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Placement900 {
    pub flags: u32,
    pub transform: Transform,
    pub raw: [u8; 84],
}

/// Parse the conservative `spawns900` section.  Its count and 84-byte stride
/// are verified by the tail walker; the internal field layout is not.  We
/// expose a transform only when the candidate float/matrix values are finite,
/// and always retain the full record.
pub fn parse_spawns900(data: &[u8], section: &sr_chunk::tail::Section) -> Result<Vec<Placement900>> {
    let n = section.count.max(0) as usize;
    let body = data.get(section.start..section.end).ok_or_else(|| PropError::Invalid("spawns900 outside chunk".into()))?;
    if n > body.len() / 84 { return Err(PropError::Invalid("spawns900 record count".into())); }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let at = i * 84; // count comes from header +900; records start at the 64-aligned section start
        let raw: [u8; 84] = body[at..at + 84].try_into().map_err(|_| PropError::Invalid("spawns900 raw record".into()))?;
        let f = |o: usize| f32::from_bits(u32::from_be_bytes(body[o..o + 4].try_into().unwrap_or([0; 4])));
        let position = [f(at), f(at + 4), f(at + 8)];
        let mut rotation = [[0.0; 3]; 3];
        for row in 0..3 { for col in 0..3 { rotation[row][col] = f(at + 12 + (row * 3 + col) * 4); } }
        let flags = u32::from_be_bytes(body[at + 76..at + 80].try_into().map_err(|_| PropError::Invalid("spawns900 flags".into()))?);
        let finite = position.iter().all(|v| v.is_finite()) && rotation.iter().flatten().all(|v| v.is_finite());
        let transform = if finite { engine_transform(position, rotation, 1.0) } else { Transform::default() };
        out.push(Placement900 { flags, transform, raw });
    }
    Ok(out)
}

pub fn retain_sections(data: &[u8], sections: &[sr_chunk::tail::Section]) -> Result<Vec<RawTailSection>> {
    sections.iter().map(|s| Ok(RawTailSection { name: s.name.to_owned(), start: s.start, end: s.end, count: s.count, bytes: data.get(s.start..s.end).ok_or_else(|| PropError::Invalid(format!("tail section {} outside chunk", s.name)))?.to_vec() })).collect()
}

pub fn retain_collision_header(layout: &Layout, data: &[u8]) -> Result<Vec<u8>> {
    let end = layout.collision.0.checked_add(layout.collision.1).ok_or_else(|| PropError::Invalid("collision range overflow".into()))?;
    Ok(data.get(layout.collision.0..end).ok_or_else(|| PropError::Invalid("collision range outside chunk".into()))?.to_vec())
}

