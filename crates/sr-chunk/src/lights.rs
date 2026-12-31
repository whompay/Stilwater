// SPDX-License-Identifier: Apache-2.0
//! night38: retail level lights (tail section `rec136_260`) and glares (`rec52_424`).
//!
//! VERIFIED on stock sr_chunk02 (night38, python dump `_agents/tex16/l2.py`): `rec136_260`
//! is the chunk's light list: 136-B records, then one NUL-terminated name per record
//! (`2lampPostStLightA24`, `GSaBBspot06`, `mechOmni14` ...), align 64, per record
//! `i32@20` floats (intensity, 1.0 on every street lamp), align 64, `|i32@28|` u16s.
//! Record dwords (big-endian):
//!   0 flags (bit 1 = spot: every `*spot*` name has it, every `*Omni*` lacks it),
//!   2..4 colour 0..1 (street lamps 1.0/0.89/0.80), 5 intensity count, 9..11 direction,
//!   12..14 position, 15..23 3x3 orientation, 24/25 spot cone inner/outer FULL angle in
//!   radians (0.35/0.92 street lamps; 2.03 on a wide shop spot = full angle, a half
//!   angle > pi/2 would be meaningless), 26/27 attenuation start/end m (11/17), 28 ?,
//!   30 parent static record index (-1 = none; then 9..14 are world space), 33 parent kind.
//! Parented lights (street lamps: `2lampPostStLightA24` -> static record `2lampPostStA24`)
//! store position/direction in the parent instance's local space (0, 5.01..6.27, 3.30
//! = lamp head on the arm).
//! `rec52_424`: 52-B glare records after a u32 count: hash = `volition_crc(glares.xtbl
//! Name)` (`LevelParking GL` = 0xDCF3E187 on every street lamp of sr_chunk02),
//! u32 flags (0x02000000 = attached to light `light`), u32 light index, f32 scale,
//! 3 f32 offset/position, 3 f32 direction, 3 f32 colour.
use crate::layout::{self, Layout};
use crate::tail;
use sr_formats::bytes::{ParseError, Result};

#[derive(Clone, Debug)]
pub struct ChunkLight {
    pub name: String,
    pub flags: u32,
    pub color: [f32; 3],
    pub intensity: f32,
    /// ENGINE world space (X mirrored).
    pub position: [f32; 3],
    /// ENGINE world space unit direction (spots).
    pub direction: [f32; 3],
    pub spot: bool,
    /// Full cone angles (radians): inner, outer.
    pub cone: [f32; 2],
    /// Attenuation start / end (m).
    pub atten: [f32; 2],
    /// Name of the parent static object, if any.
    pub parent: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ChunkGlare {
    pub hash: u32,
    /// Index into the light list when attached.
    pub light: Option<usize>,
    pub scale: f32,
    /// ENGINE world space.
    pub position: [f32; 3],
    pub direction: [f32; 3],
    pub color: [f32; 3],
}

fn be32(d: &[u8], o: usize) -> Result<u32> {
    d.get(o..o + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| ParseError::Invalid(format!("lights: read past end at {o:#x}")))
}
fn f(d: &[u8], o: usize) -> Result<f32> {
    be32(d, o).map(f32::from_bits)
}

/// Parent transform (game space, row vectors) of static record `idx`.
fn parent_xf(d: &[u8], l: &Layout, idx: usize) -> Option<(String, [f32; 3], [[f32; 3]; 3])> {
    let s = l.static_records.get(idx)?;
    let inst = be32(d, s.at + 60).ok()? as i32;
    if inst < 0 || inst as usize >= l.instance_count {
        return None;
    }
    let a = l.instances_at + 112 * inst as usize;
    let g = |o: usize| f(d, a + o).unwrap_or(0.0);
    Some((s.name.clone(), [g(4), g(8), g(12)], [[g(16), g(20), g(24)], [g(28), g(32), g(36)], [g(40), g(44), g(48)]]))
}

fn xf_point(p: [f32; 3], t: [f32; 3], r: &[[f32; 3]; 3]) -> [f32; 3] {
    let mut o = t;
    for j in 0..3 {
        for (i, pi) in p.iter().enumerate() {
            o[j] += pi * r[i][j];
        }
    }
    o
}
fn xf_dir(p: [f32; 3], r: &[[f32; 3]; 3]) -> [f32; 3] {
    xf_point(p, [0.0; 3], r)
}
fn mirror(p: [f32; 3]) -> [f32; 3] {
    [-p[0], p[1], p[2]]
}
fn norm(p: [f32; 3]) -> [f32; 3] {
    let l = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
    if l > 1e-6 && l.is_finite() { [p[0] / l, p[1] / l, p[2] / l] } else { [0.0, -1.0, 0.0] }
}
fn finite3(p: [f32; 3]) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() < 1.0e5)
}

/// Level lights + glares of a chunk (empty when the chunk has none).
pub fn parse(data: &[u8]) -> Result<(Vec<ChunkLight>, Vec<ChunkGlare>)> {
    let l = layout::walk(data)?;
    parse_with(data, &l)
}

pub fn parse_with(d: &[u8], l: &Layout) -> Result<(Vec<ChunkLight>, Vec<ChunkGlare>)> {
    let (secs, _) = tail::walk(d, l)?;
    let mut lights = Vec::new();
    let mut glares = Vec::new();
    if let Some(s) = secs.iter().find(|s| s.name == "rec136_260") {
        let n = s.count.max(0) as usize;
        if n > 0 && s.start + 136 * n <= d.len() {
            // names follow the records
            let mut c = s.start + 136 * n;
            let mut names = Vec::with_capacity(n);
            for _ in 0..n {
                let end = d[c.min(d.len())..].iter().position(|&b| b == 0).map(|p| c + p).ok_or_else(|| ParseError::Invalid("lights: name".into()))?;
                names.push(String::from_utf8_lossy(&d[c..end]).into_owned());
                c = end + 1;
            }
            c = (c + 63) & !63;
            let mut inten = Vec::with_capacity(n);
            for i in 0..n {
                let k = be32(d, s.start + 136 * i + 20)? as i32;
                let v = if k > 0 { f(d, c).unwrap_or(1.0) } else { 1.0 };
                if k > 0 {
                    c += 4 * k as usize;
                }
                inten.push(if v.is_finite() { v } else { 1.0 });
            }
            for (i, name) in names.into_iter().enumerate() {
                let b = s.start + 136 * i;
                let g = |k: usize| f(d, b + 4 * k);
                let flags = be32(d, b)?;
                let mut pos = [g(12)?, g(13)?, g(14)?];
                let mut dir = [g(9)?, g(10)?, g(11)?];
                let parent_idx = be32(d, b + 120)?;
                let mut parent = None;
                if parent_idx != u32::MAX {
                    match parent_xf(d, l, parent_idx as usize) {
                        Some((pn, t, r)) => {
                            pos = xf_point(pos, t, &r);
                            dir = xf_dir(dir, &r);
                            parent = Some(pn);
                        }
                        None => continue, // parent without an instance: position unknown
                    }
                }
                if !finite3(pos) {
                    continue;
                }
                let col = [g(2)?, g(3)?, g(4)?];
                lights.push(ChunkLight {
                    name,
                    flags,
                    color: col.map(|v| if v.is_finite() { v.clamp(0.0, 4.0) } else { 0.0 }),
                    intensity: inten[i],
                    position: mirror(pos),
                    direction: norm(mirror(dir)),
                    spot: flags & 2 != 0,
                    cone: [g(24)?, g(25)?],
                    atten: [g(26)?, g(27)?],
                    parent,
                });
            }
        }
    }
    // glares (light indices refer to the full record list; keep only attached-to-kept lights by name order)
    if let Some(s) = secs.iter().find(|s| s.name == "rec52_424") {
        let n = s.count.max(0) as usize;
        for i in 0..n {
            let b = s.start + 4 + 52 * i;
            if b + 52 > d.len() {
                break;
            }
            let g = |k: usize| f(d, b + 4 * k).unwrap_or(0.0);
            let fl = be32(d, b + 4)?;
            let li = be32(d, b + 8)?;
            glares.push(ChunkGlare {
                hash: be32(d, b)?,
                light: (fl & 0x0200_0000 != 0 && li != u32::MAX).then_some(li as usize),
                scale: g(3),
                position: mirror([g(4), g(5), g(6)]),
                direction: mirror([g(7), g(8), g(9)]),
                color: [g(10), g(11), g(12)],
            });
        }
    }
    Ok((lights, glares))
}
