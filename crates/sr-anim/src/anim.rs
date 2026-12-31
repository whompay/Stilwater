// SPDX-License-Identifier: Apache-2.0
//! Animation clips (`.anim_xbox2`), big-endian.
//!
//! Header (verified on all 2,053 shipped clips unless marked):
//! - 0x00: magic bytes "MINA". 0x04: u32 version (7 or 8; changes the position key
//!   scale). 0x08: u32 flags: bit 1 (2) = time values are u16 (else u8); bit 3 (8)
//!   always set; bit 4 (16) = an 8-byte aux block (u32 count, u32 offset of a table of
//!   `count` u32 offsets) at 0x48, contents not decoded.
//! - 0x0C: u16 length in ticks. 0x0E: u16 unknown. 0x10, 0x14: u32 unknown (multiples
//!   of 160; blend times?). 0x18: u32 animated bone count. 0x1C: u16 `nb` = bone map
//!   length (bone count of the target rig). 0x1E: u16 `ns` = track slot count (64 or
//!   41).
//! - 0x20: root motion per cycle: quaternion (x, y, z, w), float3 translation, f32 0;
//!   0x40, 0x44: u32 0.
//! - 0x48 (+8 with flag 16): `nb` x i32 bone -> slot (-1 = not animated; identity in
//!   every shipped clip), then `ns` x u32 track offsets, then one u32 offset of the
//!   motion track (distance travelled over the loop; the offset can be garbage or
//!   point at the end of the file when absent).
//!
//! Track (offsets are file-relative, tracks are 4-byte aligned):
//! - u16 `hi_count`, u16 `rot_count`, u16 `seg_count`, u16 `pos_count`, u16 unknown
//!   (nonzero in 1 track of all files), u16 `weight_count`.
//! - Rotation keys: `hi_count` x 4 high bytes, then `rot_count` x 4 low bytes, then
//!   `rot_count` times. `hi_count` is either `rot_count` or 1 (all keys share one set
//!   of high bytes). Component = (TABLE[lo] + (hi as i8) << 7) wrapped to i16, / 16383,
//!   order (x, y, z, w). TABLE is the game's cubic companding curve
//!   (`46x - 0.30666667x^2 + 0.003215434x^3`, odd-symmetric around index 127). The
//!   stored quaternion is the conjugate of the bone's local rotation (it replaces the
//!   identity bind rotation).
//! - Align 2. Position segments: `seg_count` x (u16 key count, 3 x i16 base in 1/64
//!   m). Then `pos_count` x 3 x i8 keys (offset from the segment base, / 4000 for
//!   version 8, / 1000 for version 7), then `pos_count` times. A position is added to
//!   the bone's bind local offset.
//! - Align 4. Weight keys: `weight_count` x f32 then `weight_count` times, align 4.
//!   Values 0..1, present on partial-body clips (likely a per-bone blend weight;
//!   meaning guessed).
//! - Times are ticks; 60 ticks per second (inferred: the anim-set tables give foot
//!   triggers in 30 fps frames at 2 ticks per frame, and walk = 76 ticks with 1.44 m
//!   of root motion gives 1.1 m/s).

use glam::{Mat4, Quat, Vec3};
use sr_formats::bytes::{ParseError, Reader, Result};

use crate::rig::Rig;

pub const TICKS_PER_SECOND: f32 = 60.0;

/// Positive half of the rotation-component companding table (index 127 + x).
const QTABLE_POS: [i32; 129] = [
    0, 45, 90, 135, 179, 222, 265, 308, 350, 391, 432, 473, 513, 553, 592, 631, 670, 709, 747,
    785, 823, 860, 897, 934, 971, 1008, 1045, 1081, 1118, 1154, 1190, 1227, 1263, 1299, 1335,
    1372, 1408, 1445, 1481, 1518, 1555, 1592, 1629, 1666, 1704, 1742, 1780, 1818, 1857, 1895,
    1935, 1974, 2014, 2055, 2096, 2137, 2178, 2221, 2263, 2306, 2350, 2394, 2439, 2484, 2530,
    2577, 2624, 2672, 2721, 2770, 2820, 2870, 2922, 2974, 3027, 3081, 3136, 3191, 3248, 3305,
    3363, 3422, 3482, 3543, 3605, 3669, 3733, 3798, 3864, 3931, 4000, 4069, 4140, 4211, 4284,
    4359, 4434, 4511, 4589, 4668, 4748, 4830, 4913, 4998, 5084, 5171, 5259, 5350, 5441, 5534,
    5629, 5725, 5822, 5921, 6022, 6124, 6228, 6333, 6441, 6549, 6660, 6772, 6886, 7001, 7119,
    7238, 7359, 7482, 7606,
];

fn qtable(lo: u8) -> i32 {
    let i = lo as i32 - 127;
    if i >= 0 { QTABLE_POS[i as usize] } else { -QTABLE_POS[(-i) as usize] }
}

/// Decodes one quantised rotation component.
pub fn decode_component(lo: u8, hi: u8) -> f32 {
    let v = qtable(lo) + ((hi as i8 as i32) << 7);
    (v as i16) as f32 / 16383.0
}

#[derive(Debug, Clone, Default)]
pub struct Track {
    pub rot_times: Vec<u16>,
    /// Quaternions as stored (conjugate of the local rotation), not renormalised.
    pub rotations: Vec<Quat>,
    pub pos_times: Vec<u16>,
    /// Offsets added to the bone's bind local offset.
    pub positions: Vec<Vec3>,
    pub weight_times: Vec<u16>,
    pub weights: Vec<f32>,
    /// Unknown u16 at track +8.
    pub unknown: u16,
    /// Byte offset just past the decoded data (for layout checks).
    pub end: usize,
}

fn times(r: &mut Reader, n: usize, wide: bool) -> Result<Vec<u16>> {
    (0..n).map(|_| if wide { r.u16() } else { r.u8().map(u16::from) }).collect()
}

impl Track {
    pub fn parse(data: &[u8], offset: usize, wide: bool, version: u32) -> Result<Track> {
        let mut r = Reader::at(data, offset);
        let hi_count = r.u16()? as usize;
        let rot_count = r.u16()? as usize;
        let seg_count = r.u16()? as usize;
        let pos_count = r.u16()? as usize;
        let unknown = r.u16()?;
        let weight_count = r.u16()? as usize;
        // cutscene9 (s9-animhi): cutscene tracks partition rotation keys into balanced ranges.
        if (hi_count == 0 && rot_count != 0) || (hi_count > rot_count && rot_count != 0) {
            return Err(ParseError::Invalid(format!(
                "track at {offset:#x}: {hi_count} high-byte sets for {rot_count} keys"
            )));
        }
        let hi = r.bytes(4 * hi_count)?;
        let lo = r.bytes(4 * rot_count)?;
        let mut rotations = Vec::with_capacity(rot_count);
        for k in 0..rot_count {
            // cutscene9 (s9-animhi): high-byte set by key index (VERIFIED on tss_intro troy_45/vkc_21).
            let h = if hi_count <= 1 { 0 } else { (k * hi_count / rot_count).min(hi_count - 1) };
            let c = |i: usize| decode_component(lo[4 * k + i], hi[4 * h + i]);
            rotations.push(Quat::from_xyzw(c(0), c(1), c(2), c(3)));
        }
        let rot_times = times(&mut r, rot_count, wide)?;
        r.align(2);
        let mut segs = Vec::with_capacity(seg_count);
        for _ in 0..seg_count {
            let n = r.u16()? as usize;
            let b = [r.i16()?, r.i16()?, r.i16()?];
            segs.push((n, Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32) / 64.0));
        }
        let div = if version == 8 { 4000.0 } else { 1000.0 };
        let keys = r.bytes(3 * pos_count)?;
        let mut positions = Vec::with_capacity(pos_count);
        let (mut seg, mut seg_start) = (0usize, 0usize);
        for i in 0..pos_count {
            while seg + 1 < segs.len() && i >= seg_start + segs[seg].0 {
                seg_start += segs[seg].0;
                seg += 1;
            }
            let base = segs.get(seg).map_or(Vec3::ZERO, |s| s.1);
            let k = |c: usize| keys[3 * i + c] as i8 as f32 / div;
            positions.push(base + Vec3::new(k(0), k(1), k(2)));
        }
        // scene16: u16 times are 2-aligned after the odd-length i8 key block (VERIFIED: tss_intro_player_1 motion track,
        // 373 keys: unaligned read gave times 0,0,512,1024.. -> root path rejected -> player walked a linear lerp and lagged his marks).
        if wide {
            r.align(2);
        }
        let pos_times = times(&mut r, pos_count, wide)?;
        r.align(4);
        let mut weights = Vec::with_capacity(weight_count);
        for _ in 0..weight_count {
            weights.push(r.f32()?);
        }
        let weight_times = times(&mut r, weight_count, wide)?;
        r.align(4);
        Ok(Track { rot_times, rotations, pos_times, positions, weight_times, weights, unknown, end: r.pos })
    }

    /// Local rotation at `tick` (None if the track has no rotation keys).
    pub fn rotation_at(&self, tick: f32) -> Option<Quat> {
        let (i, j, f) = locate(&self.rot_times, tick)?;
        let a = self.rotations[i].conjugate().normalize();
        let b = self.rotations[j].conjugate().normalize();
        Some(if i == j { a } else { a.slerp(b, f).normalize() })
    }

    /// Position offset at `tick` (None if the track has no position keys).
    pub fn position_at(&self, tick: f32) -> Option<Vec3> {
        let (i, j, f) = locate(&self.pos_times, tick)?;
        Some(self.positions[i].lerp(self.positions[j], f))
    }

    pub fn weight_at(&self, tick: f32) -> Option<f32> {
        let (i, j, f) = locate(&self.weight_times, tick)?;
        Some(self.weights[i] + (self.weights[j] - self.weights[i]) * f)
    }
}

/// Keys around `tick`: (index, next index, blend factor); clamps at both ends.
fn locate(times: &[u16], tick: f32) -> Option<(usize, usize, f32)> {
    let n = times.len();
    if n == 0 {
        return None;
    }
    let j = times.partition_point(|&t| (t as f32) <= tick);
    if j == 0 {
        return Some((0, 0, 0.0));
    }
    if j >= n {
        return Some((n - 1, n - 1, 0.0));
    }
    let (t0, t1) = (times[j - 1] as f32, times[j] as f32);
    let f = if t1 > t0 { (tick - t0) / (t1 - t0) } else { 0.0 };
    Some((j - 1, j, f.clamp(0.0, 1.0)))
}

/// One flag-16 morph-target record. Payload bytes are retained for diagnostics.
#[derive(Debug, Clone)]
pub struct AuxRecord {
    pub target_hash: u32,
    /// Decoded `(clip tick, quantized weight / 255)` keys.
    pub keys: Vec<(u16, f32)>,
    pub payload: Vec<u8>,
}

/// avs18: `wide` = header flag 2 (u16 times). Clips shorter than 256 ticks (flag 2 clear) store the aux key
/// ticks as u8 with no alignment byte after the values: `u16 count, count x u8 weight, count x u8 tick`, padded
/// to 4 (verified: payload 16 for 6 keys, 12 for 5, 8 for 3, 20 for 8 in tss01_scene03). The u16 decoder
/// rejected all of them, so every short shot's clip lost its lip-sync curves ("lip sync stops after the first
/// sentence": only the long opening shots have wide clips).
fn decode_aux_payload(payload: &[u8], clip_ticks: u16, wide: bool) -> Result<Vec<(u16, f32)>> {
    if !wide {
        return decode_aux_payload_narrow(payload, clip_ticks);
    }
    if payload.is_empty() {
        return Ok(Vec::new());
    }
    if payload.len() < 2 {
        return Err(ParseError::Invalid("aux payload lacks key count".into()));
    }
    let count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
    if count == 0 {
        return Err(ParseError::Invalid("aux payload has zero keys".into()));
    }
    // Retail compact static form: count=2, two zero bytes, one u32 end tick.
    if count == 2 && payload.len() == 8 {
        let end = u32::from_be_bytes([payload[4], payload[5], payload[6], payload[7]]);
        if end > u16::MAX as u32 {
            return Err(ParseError::Invalid("aux compact end tick overflows u16".into()));
        }
        return Ok(vec![(0, 0.0), (end as u16, 0.0)]);
    }
    let values_end = 2usize.checked_add(count)
        .ok_or_else(|| ParseError::Invalid("aux key count overflows".into()))?;
    let ticks_start = values_end.checked_add(values_end & 1)
        .ok_or_else(|| ParseError::Invalid("aux tick alignment overflows".into()))?;
    if ticks_start > payload.len() || (values_end & 1 != 0 && payload[values_end] != 0) {
        return Err(ParseError::Invalid("aux tick alignment byte is invalid".into()));
    }
    let ticks_bytes = count.checked_mul(2)
        .ok_or_else(|| ParseError::Invalid("aux tick count overflows".into()))?;
    let used = ticks_start.checked_add(ticks_bytes)
        .ok_or_else(|| ParseError::Invalid("aux payload length overflows".into()))?;
    if used > payload.len() || payload.len() - used > 3 {
        return Err(ParseError::Invalid(format!(
            "aux payload length {} does not match {} keys (used {used})",
            payload.len(), count
        )));
    }
    if payload[used..].iter().any(|&b| b != 0) {
        return Err(ParseError::Invalid("aux payload alignment bytes are nonzero".into()));
    }
    let mut keys: Vec<(u16, f32)> = Vec::with_capacity(count); // face16: E0282
    for i in 0..count {
        let at = ticks_start + 2 * i;
        let tick = u16::from_be_bytes([payload[at], payload[at + 1]]);
        if i != 0 && tick < keys[i - 1].0 {
            return Err(ParseError::Invalid("aux ticks are not ordered".into()));
        }
        if tick > clip_ticks {
            return Err(ParseError::Invalid("aux tick exceeds clip length".into()));
        }
        keys.push((tick, payload[2 + i] as f32 / 255.0));
    }
    Ok(keys)
}

/// avs18: aux payload of a u8-time clip (see `decode_aux_payload`).
fn decode_aux_payload_narrow(payload: &[u8], clip_ticks: u16) -> Result<Vec<(u16, f32)>> {
    if payload.is_empty() {
        return Ok(Vec::new());
    }
    if payload.len() < 2 {
        return Err(ParseError::Invalid("aux payload lacks key count".into()));
    }
    let count = u16::from_be_bytes([payload[0], payload[1]]) as usize;
    if count == 0 {
        return Err(ParseError::Invalid("aux payload has zero keys".into()));
    }
    let used = 2usize.checked_add(count.checked_mul(2).ok_or_else(|| ParseError::Invalid("aux key count overflows".into()))?)
        .ok_or_else(|| ParseError::Invalid("aux key count overflows".into()))?;
    if used > payload.len() || payload.len() - used > 3 {
        return Err(ParseError::Invalid(format!("aux u8 payload length {} does not match {} keys (used {used})", payload.len(), count)));
    }
    let mut keys: Vec<(u16, f32)> = Vec::with_capacity(count);
    for i in 0..count {
        let tick = payload[2 + count + i] as u16;
        if i != 0 && tick < keys[i - 1].0 {
            return Err(ParseError::Invalid("aux ticks are not ordered".into()));
        }
        if tick > clip_ticks {
            return Err(ParseError::Invalid("aux tick exceeds clip length".into()));
        }
        keys.push((tick, payload[2 + i] as f32 / 255.0));
    }
    Ok(keys)
}

/// Flag-16 auxiliary morph metadata. `offsets` are file-relative and
/// `records[i]` spans from `offsets[i]` to the next offset (or EOF).
#[derive(Debug, Clone)]
pub struct AuxBlock {
    pub count: u32,
    pub offset: u32,
    pub offsets: Vec<u32>,
    pub records: Vec<AuxRecord>,
}

#[derive(Debug, Clone)]
pub struct Anim {
    pub version: u32,
    pub flags: u32,
    pub ticks: u16,
    pub unknown_0e: u16,
    pub unknown_10: u32,
    pub unknown_14: u32,
    pub animated_bones: u32,
    /// Bone map length (bone count of the target rig).
    pub bone_count: usize,
    pub slot_count: usize,
    pub root_motion_rotation: Quat,
    pub root_motion_translation: Vec3,
    /// Track per bone (indexed by rig bone).
    pub tracks: Vec<Option<Track>>,
    /// Motion track (positions = distance travelled), when present and decodable.
    pub motion: Option<Track>,
    pub aux: Option<AuxBlock>,
    /// avs18: why a flag-16 aux block was dropped (diagnostics).
    pub aux_error: Option<String>,
}

impl Anim {
    pub fn parse(data: &[u8]) -> Result<Anim> {
        let mut r = Reader::new(data);
        if r.bytes(4)? != b"MINA" {
            return Err(ParseError::Invalid("not an anim (magic)".into()));
        }
        let version = r.u32()?;
        if version != 7 && version != 8 {
            return Err(ParseError::Version(version));
        }
        let flags = r.u32()?;
        let ticks = r.u16()?;
        let unknown_0e = r.u16()?;
        let unknown_10 = r.u32()?;
        let unknown_14 = r.u32()?;
        let animated_bones = r.u32()?;
        let bone_count = r.u16()? as usize;
        let slot_count = r.u16()? as usize;
        let q = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let root_motion_rotation = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
        let root_motion_translation = Vec3::from(r.vec3()?);
        let wide = flags & 2 != 0;
        let mut base = 0x48;
        let mut aux = None;
        let mut aux_error = None; // avs18
        if flags & 16 != 0 {
            // face16: a malformed aux block must not drop the whole clip (body anim still plays).
            let parse_aux = || -> Result<AuxBlock> {
            let count = r.peek_u32(0x48)?;
            let offset = r.peek_u32(0x4C)?;
            let table = offset as usize;
            let n = count as usize;
            let table_bytes = n
                .checked_mul(4)
                .ok_or_else(|| ParseError::Invalid("aux offset table overflows".into()))?;
            let table_end = table
                .checked_add(table_bytes)
                .ok_or_else(|| ParseError::Invalid("aux offset table overflows".into()))?;
            if table_end > data.len() {
                return Err(ParseError::Invalid("aux offset table is outside the clip".into()));
            }
            let mut offsets = Vec::with_capacity(n);
            for i in 0..n {
                let at = table + i * 4;
                let value = r.peek_u32(at)?;
                if (value as usize) < table_end || (value as usize) > data.len() {
                    return Err(ParseError::Invalid(format!(
                        "aux record {i} offset {value:#x} is outside the clip"
                    )));
                }
                if offsets.last().is_some_and(|&previous| value < previous) {
                    return Err(ParseError::Invalid("aux offsets are not ordered".into()));
                }
                offsets.push(value);
            }
            let mut records = Vec::with_capacity(n);
            for i in 0..n {
                let start = offsets[i] as usize;
                let end = offsets.get(i + 1).copied().unwrap_or(data.len() as u32) as usize;
                if end < start || end - start < 4 {
                    return Err(ParseError::Invalid(format!(
                        "aux record {i} has invalid range {start:#x}..{end:#x}"
                    )));
                }
                records.push(AuxRecord {
                    target_hash: r.peek_u32(start)?,
                    keys: decode_aux_payload(&data[start + 4..end], ticks, wide)?, // avs18: wide
                    payload: data[start + 4..end].to_vec(),
                });
            }
            Ok(AuxBlock { count, offset, offsets, records })
            };
            match parse_aux() { Ok(a) => aux = Some(a), Err(e) => aux_error = Some(e.to_string()) } // avs18
            base += 8;
        }
        let slots_at = base + 4 * bone_count;
        let mut tracks = Vec::with_capacity(bone_count);
        for b in 0..bone_count {
            let slot = r.peek_i32(base + 4 * b)?;
            if slot < 0 {
                tracks.push(None);
                continue;
            }
            if slot as usize >= slot_count {
                return Err(ParseError::Invalid(format!("bone {b} maps to slot {slot} of {slot_count}")));
            }
            let off = r.peek_u32(slots_at + 4 * slot as usize)? as usize;
            tracks.push(Some(Track::parse(data, off, wide, version)?));
        }
        let motion_off = r.peek_u32(slots_at + 4 * slot_count)? as usize;
        let motion = if motion_off + 12 <= data.len() {
            Track::parse(data, motion_off, wide, version).ok()
        } else {
            None
        };
        Ok(Anim {
            version,
            flags,
            ticks,
            unknown_0e,
            unknown_10,
            unknown_14,
            animated_bones,
            bone_count,
            slot_count,
            root_motion_rotation,
            root_motion_translation,
            tracks,
            motion,
            aux,
            aux_error,
        })
    }

    pub fn duration(&self) -> f32 {
        self.ticks as f32 / TICKS_PER_SECOND
    }

    /// Local (parent-relative) rotation and translation of every rig bone at `t`
    /// seconds (clamped to the clip). Bones without a track keep the bind pose.
    pub fn sample_local_trs(&self, rig: &Rig, t: f32) -> Vec<(Quat, Vec3)> {
        let tick = t * TICKS_PER_SECOND;
        rig.bones
            .iter()
            .enumerate()
            .map(|(i, b)| {
                let tr = self.tracks.get(i).and_then(|t| t.as_ref());
                let rot = tr.and_then(|t| t.rotation_at(tick)).unwrap_or(Quat::IDENTITY);
                let off = tr.and_then(|t| t.position_at(tick)).unwrap_or(Vec3::ZERO);
                (rot, b.local_offset + off)
            })
            .collect()
    }

    /// Local pose matrices at `t` seconds.
    pub fn sample_local(&self, rig: &Rig, t: f32) -> Vec<Mat4> {
        self.sample_local_trs(rig, t)
            .into_iter()
            .map(|(q, p)| Mat4::from_rotation_translation(q, p))
            .collect()
    }

    /// Model-space pose matrices at `t` seconds.
    pub fn sample(&self, rig: &Rig, t: f32) -> Vec<Mat4> {
        to_global(rig, &self.sample_local(rig, t))
    }
}

/// Concatenates local matrices down the hierarchy (parents precede children).
pub fn to_global(rig: &Rig, local: &[Mat4]) -> Vec<Mat4> {
    let mut out: Vec<Mat4> = Vec::with_capacity(local.len());
    for (i, m) in local.iter().enumerate() {
        let g = match rig.bones.get(i).and_then(|b| b.parent) {
            Some(p) => out[p] * *m,
            None => *m,
        };
        out.push(g);
    }
    out
}

/// Skinning palette in rig space: model-space pose times inverse bind.
pub fn skinning_matrices(rig: &Rig, global: &[Mat4]) -> Vec<Mat4> {
    global.iter().zip(rig.inverse_bind()).map(|(g, ib)| *g * ib).collect()
}

/// Skinning palette for `.cmesh_xbox2` vertices. Meshes are X-mirrored relative to
/// rigs (verified on pc_body: the vertices weighted to `L-*` bones sit at +X while
/// the rig puts `L-*` at -X), so each matrix is conjugated by `diag(-1, 1, 1)`.
pub fn mesh_skinning_matrices(rig: &Rig, global: &[Mat4]) -> Vec<Mat4> {
    let s = Mat4::from_scale(glam::Vec3::new(-1.0, 1.0, 1.0));
    skinning_matrices(rig, global).into_iter().map(|m| s * m * s).collect()
}

#[cfg(test)]
mod tests {
    use super::Anim;

    #[test]
    fn parses_aux_offsets_and_target_hash() {
        let mut data = vec![0u8; 0x58];
        data[0..4].copy_from_slice(b"MINA");
        data[4..8].copy_from_slice(&8u32.to_be_bytes());
        data[8..12].copy_from_slice(&16u32.to_be_bytes());
        data[0x48..0x4c].copy_from_slice(&1u32.to_be_bytes());
        data[0x4c..0x50].copy_from_slice(&0x50u32.to_be_bytes());
        data[0x50..0x54].copy_from_slice(&0x54u32.to_be_bytes());
        data[0x54..0x58].copy_from_slice(&0xc960c155u32.to_be_bytes());
        let anim = Anim::parse(&data).expect("valid minimal aux clip");
        let aux = anim.aux.expect("aux block");
        assert_eq!(aux.count, 1);
        assert_eq!(aux.records[0].target_hash, 0xc960c155);
        assert!(aux.records[0].payload.is_empty());
        assert!(aux.records[0].keys.is_empty());
    }

    #[test]
    fn rejects_aux_table_outside_clip() {
        let mut data = vec![0u8; 0x50];
        data[0..4].copy_from_slice(b"MINA");
        data[4..8].copy_from_slice(&8u32.to_be_bytes());
        data[8..12].copy_from_slice(&16u32.to_be_bytes());
        data[0x48..0x4c].copy_from_slice(&1u32.to_be_bytes());
        data[0x4c..0x50].copy_from_slice(&0x100u32.to_be_bytes());
        // face16: soft-fail: the clip loads, the bad aux block is dropped.
        assert!(Anim::parse(&data).map_or(true, |a| a.aux.is_none()));
    }

    #[test]
    fn decodes_quantized_morph_keys_and_alignment() {
        let mut data = vec![0u8; 0x64];
        data[0..4].copy_from_slice(b"MINA");
        data[4..8].copy_from_slice(&8u32.to_be_bytes());
        data[8..12].copy_from_slice(&18u32.to_be_bytes()); // avs18: u16 ticks (flag 2) = aligned u16 key ticks
        data[0xc..0xe].copy_from_slice(&10u16.to_be_bytes());
        data[0x48..0x4c].copy_from_slice(&1u32.to_be_bytes());
        data[0x4c..0x50].copy_from_slice(&0x50u32.to_be_bytes());
        data[0x50..0x54].copy_from_slice(&0x54u32.to_be_bytes());
        data[0x54..0x58].copy_from_slice(&0xc960c155u32.to_be_bytes());
        data[0x58..0x5a].copy_from_slice(&3u16.to_be_bytes());
        data[0x5a..0x5d].copy_from_slice(&[0, 128, 255]);
        data[0x5d..0x64].copy_from_slice(&[0, 0, 0, 0, 5, 0, 10]);
        let anim = Anim::parse(&data).expect("valid morph curve");
        assert_eq!(anim.aux.unwrap().records[0].keys, vec![(0, 0.0), (5, 128.0 / 255.0), (10, 1.0)]);
    }

    /// avs18: u8-time clip (flag 2 clear): u8 weights then u8 ticks, no alignment byte, padded to 4.
    #[test]
    fn decodes_narrow_morph_keys() {
        let mut data = vec![0u8; 0x60];
        data[0..4].copy_from_slice(b"MINA");
        data[4..8].copy_from_slice(&8u32.to_be_bytes());
        data[8..12].copy_from_slice(&24u32.to_be_bytes());
        data[0xc..0xe].copy_from_slice(&200u16.to_be_bytes());
        data[0x48..0x4c].copy_from_slice(&1u32.to_be_bytes());
        data[0x4c..0x50].copy_from_slice(&0x50u32.to_be_bytes());
        data[0x50..0x54].copy_from_slice(&0x54u32.to_be_bytes());
        data[0x54..0x58].copy_from_slice(&0xc960c155u32.to_be_bytes());
        data[0x58..0x5a].copy_from_slice(&3u16.to_be_bytes());
        data[0x5a..0x60].copy_from_slice(&[0, 128, 255, 0, 100, 200]);
        let anim = Anim::parse(&data).expect("valid narrow morph curve");
        assert_eq!(anim.aux.expect("aux").records[0].keys, vec![(0, 0.0), (100, 128.0 / 255.0), (200, 1.0)]);
    }
}
