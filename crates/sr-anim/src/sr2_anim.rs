// SPDX-License-Identifier: Apache-2.0
// sr2fmt37: new file - Saints Row 2 PC animation clips (`.anim_pc`, "ANIM" version 10,
// little-endian) and the SR2 PC rig (`.rig_pc`), plus retargeting onto an SR1 rig so the
// existing SR1 sampling (`Anim::sample*`) can play SR2 clips on SR1 bodies.
//!
//! Layout (reversed by sr2fmt36/sr2fmt37 from the 14,755 clips in anims.vpp_pc; VERIFIED =
//! the record walker ends exactly at the footer offset for the file):
//! - 0x00 "ANIM", 0x04 u8 version 10, 0x05 u8 flags, 0x06 u16 length in ticks (60/s).
//! - 0x08 u8, u8 unknown. 0x0A u8 `nb` = bone records in the clip, 0x0B u8 target rig
//!   bone count (124/125 for humans; informative only).
//! - 0x0C quat root motion per cycle (x, y, z, w f32), 0x1C float3 root translation per
//!   cycle (GML1_HS_Walk_A: z 1.0933 m over 60 ticks = 1.09 m/s).
//! - 0x28 u32: if nonzero, offset of a bone map (`nb` u8 rig bone indices) and the records
//!   follow it; else the records start at 0x30 and record i drives rig bone i.
//! - sr2fmt38: flag 0x10: 0x30 u32 morph count, 0x34 u32 offset of a u32 offset table of morph
//!   tracks (u32 name hash, u16 n, n u8 weights, [2-align if u16] n times, 4-align); the records
//!   then start at 0x38 (VERIFIED on all 4731 flag-0x10 clips).
//! - sr2fmt38: flag 0x40: `nb` u8 float-key counts precede the records, then (file-absolute
//!   4-align) all f32 values, all times, and a 2-align only if flag 0x02 is also set.
//! - sr2fmt38: flag 0x80: record counts are u16 (u16 nr, u16 np [, u16 ns]).
//! - sr2fmt38: flag 0x20: a third u8/u16 count `ns` per record; after the position block a
//!   4-aligned block of ns x 12 bytes + ns times (meaning GUESSED: scale); a record that ends in
//!   one is not padded before the next record.
//! - 0x2C u32: footer offset (end of the records, 2-aligned). sr2fmt38: the footer is one
//!   more record section (1 record, same rules), ending at the file end or the morph table.
//! - Bone record (2-aligned except the first): u8 rotation key count `nr`, u8 position key
//!   count `np`.
//!   Rotation: 5-byte segment headers (A0..A3, f) until the sum of `(f & 15) + 1` is `nr`,
//!   then `nr` x 4 i8 keys (x, y, z, w), then `nr` times (u8; u16 2-aligned if ticks > 255).
//!   Component c = sext7(A_c) / 64 + (running sum of the segment's keys) * 2^-E, where
//!   code = (A_c >> 7) << 1 | (f >> (7 - c)) & 1 and E = [14, 13, 12, 9][code]
//!   (VERIFIED: 99.95% of 50k segments give unit quaternions within 0.005; the rest are
//!   quantisation at E = 9). Same sense as SR1's stored quaternion (conjugate of the local
//!   rotation; signs match SR1 gml1_bs_walk bone by bone).
//!   Position (2-aligned): 8-byte segments (u16 key count, 3 x i16 base) until the counts
//!   sum to `np`, then `np` x 3 i8 keys, then `np` times. Value = base / 64 + key / 4000,
//!   an offset added to the bind local offset like SR1 v8 (divisor VERIFIED by minimum
//!   jerk over 53 multi-segment tracks; walk root bob matches SR1 magnitudes; loops close).
//! - sr2fmt38: 14748/14755 retail clips decode byte-exact; the rest return Err (never garbage),
//!   as do records whose key times are not sorted.

use glam::{Quat, Vec3};
use sr_formats::bytes::{ParseError, Result};

use crate::anim::{Anim, Track};
use crate::rig::{Bone, Rig, Tag};

fn eof(offset: usize, wanted: usize, len: usize) -> ParseError {
    ParseError::Eof { offset, wanted, len }
}

struct Le<'a> {
    d: &'a [u8],
}

impl<'a> Le<'a> {
    fn bytes(&self, at: usize, n: usize) -> Result<&'a [u8]> {
        let end = at.checked_add(n).ok_or_else(|| eof(at, n, self.d.len()))?;
        self.d.get(at..end).ok_or_else(|| eof(at, n, self.d.len()))
    }
    fn u8(&self, at: usize) -> Result<u8> {
        Ok(self.bytes(at, 1)?[0])
    }
    fn u16(&self, at: usize) -> Result<u16> {
        let b = self.bytes(at, 2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn i16(&self, at: usize) -> Result<i16> {
        Ok(self.u16(at)? as i16)
    }
    fn u32(&self, at: usize) -> Result<u32> {
        let b = self.bytes(at, 4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn f32(&self, at: usize) -> Result<f32> {
        Ok(f32::from_bits(self.u32(at)?))
    }
    fn vec3(&self, at: usize) -> Result<Vec3> {
        Ok(Vec3::new(self.f32(at)?, self.f32(at + 4)?, self.f32(at + 8)?))
    }
}

fn sext7(x: u8) -> i32 {
    let v = (x & 0x7f) as i32;
    if v & 0x40 != 0 { v - 128 } else { v }
}

/// Key-delta exponent per component code (hi bit of A, f bit): 2^-E per key unit.
const KEY_EXP: [i32; 4] = [14, 13, 12, 9];

/// One bone's keys, SR2 rig order. Rotations are stored-sense (SR1 convention, conjugate of
/// the local rotation), normalised; `raw_norms` are the norms before normalising (QA).
#[derive(Debug, Clone, Default)]
pub struct Sr2Track {
    pub rot_times: Vec<u16>,
    pub rotations: Vec<Quat>,
    pub raw_norms: Vec<f32>,
    pub pos_times: Vec<u16>,
    pub positions: Vec<Vec3>,
    /// sr2fmt38: flag-0x20 third channel, 12 raw bytes per key (GUESSED scale, encoding open).
    pub scale_times: Vec<u16>,
    pub scale_raw: Vec<[u8; 12]>,
}

#[derive(Debug, Clone)]
pub struct Sr2Anim {
    pub flags: u8,
    pub ticks: u16,
    pub unknown_08: [u8; 2],
    /// Header byte 0x0B (target rig bone count, informative).
    pub rig_bone_count: usize,
    pub root_motion_rotation: Quat,
    pub root_motion_translation: Vec3,
    /// Flag-0x40 per-record float-key counts (sr2fmt38: was a 0/1 table), empty otherwise.
    pub bone_table: Vec<u8>,
    /// (SR2 rig bone index, track) for every bone record with keys.
    pub tracks: Vec<(usize, Sr2Track)>,
    /// Number of bone records (header 0x0A).
    pub record_count: usize,
    pub footer_offset: usize,
    /// sr2fmt38: flag-0x40 float curves of the main records.
    pub curves: Vec<Sr2Curve>,
    /// sr2fmt38: flag-0x10 morph weight tracks.
    pub morphs: Vec<Sr2Morph>,
    /// sr2fmt38: the footer section (one extra record, GUESSED: an extra root/helper bone).
    pub footer_decoded: bool,
    pub footer_track: Option<Sr2Track>,
    pub footer_curves: Vec<Sr2Curve>,
}

/// sr2fmt38: per-record float curve from the flag-0x40 prefix (values mostly 0..1; meaning
/// GUESSED: per-bone blend weight over time). `record` is the record index in its section.
#[derive(Debug, Clone, Default)]
pub struct Sr2Curve {
    pub record: usize,
    pub times: Vec<u16>,
    pub values: Vec<f32>,
}

/// sr2fmt38: flag-0x10 morph (facial) weight track: name hash, u8 weights (0..255) at times.
/// VERIFIED layout on all 4731 flag-0x10 clips (169 distinct hashes, names not resolved yet).
#[derive(Debug, Clone, Default)]
pub struct Sr2Morph {
    pub name_hash: u32,
    pub times: Vec<u16>,
    pub weights: Vec<u8>,
}

struct Section {
    tracks: Vec<(usize, Sr2Track)>,
    curves: Vec<Sr2Curve>,
    end: usize,
}

fn read_times(r: &Le, at: usize, n: usize, wide: bool) -> Result<Vec<u16>> {
    (0..n).map(|i| if wide { r.u16(at + 2 * i) } else { r.u8(at + i).map(u16::from) }).collect()
}

fn check_sorted(t: &[u16], what: &str, rec: usize) -> Result<()> {
    if t.windows(2).any(|w| w[0] > w[1]) {
        return Err(ParseError::Invalid(format!("record {rec}: {what} times not sorted (layout not decoded)")));
    }
    Ok(())
}

/// sr2fmt38: one record section (the main bone records, or the single footer record).
/// Layout VERIFIED by sr2fmt38's walker (_agents/audio12/py/w.py) on 14748/14755 clips.
fn read_section(r: &Le, flags: u8, ticks: u16, start: usize, map: &[usize], limit: usize) -> Result<Section> {
    let wide = ticks > 255;
    let tw = if wide { 2 } else { 1 };
    let nb = map.len();
    let mut p = start;
    let mut curves = Vec::new();
    if flags & 0x40 != 0 {
        // nb u8 key counts, 4-align (file-absolute), all f32 values, all times, 2-align if flag 0x02.
        let counts = r.bytes(p, nb)?.to_vec();
        p = (p + nb + 3) & !3;
        let total: usize = counts.iter().map(|&c| c as usize).sum();
        let vals_at = p;
        p += 4 * total;
        if wide && p & 1 == 1 {
            p += 1;
        }
        let times_at = p;
        p += tw * total;
        if flags & 0x02 != 0 && p & 1 == 1 {
            p += 1;
        }
        let mut k = 0;
        for (i, &c) in counts.iter().enumerate() {
            let c = c as usize;
            if c == 0 {
                continue;
            }
            let values = (0..c).map(|j| r.f32(vals_at + 4 * (k + j))).collect::<Result<Vec<_>>>()?;
            let times = read_times(r, times_at + tw * k, c, wide)?;
            check_sorted(&times, "curve", i)?;
            curves.push(Sr2Curve { record: i, times, values });
            k += c;
        }
    }
    let first = p;
    let mut last_scale = false;
    let mut tracks = Vec::new();
    for (bi, &bone) in map.iter().enumerate() {
        // Records are 2-aligned, except the first and one following a scale block.
        if p & 1 == 1 && p != first && !last_scale {
            p += 1;
        }
        let (nr, np) = if flags & 0x80 != 0 {
            let v = (r.u16(p)? as usize, r.u16(p + 2)? as usize);
            p += 4;
            v
        } else {
            let v = (r.u8(p)? as usize, r.u8(p + 1)? as usize);
            p += 2;
            v
        };
        let ns = if flags & 0x20 == 0 {
            0
        } else if flags & 0x80 != 0 {
            p += 2;
            r.u16(p - 2)? as usize
        } else {
            p += 1;
            r.u8(p - 1)? as usize
        };
        last_scale = ns > 0;
        if nr == 0 && np == 0 && ns == 0 {
            continue;
        }
        let mut t = Sr2Track::default();
        if nr > 0 {
            let mut segs: Vec<(&[u8], usize)> = Vec::new();
            let mut total = 0;
            while total < nr {
                let h = r.bytes(p, 5)?;
                let k = (h[4] & 15) as usize + 1;
                segs.push((h, k));
                total += k;
                p += 5;
            }
            if total != nr {
                return Err(ParseError::Invalid(format!("record {bi}: segments hold {total} keys, header {nr}")));
            }
            let keys = r.bytes(p, 4 * nr)?;
            p += 4 * nr;
            if wide && p & 1 == 1 {
                p += 1; // u16 times are 2-aligned (2d_M02_Door_Test, 270 ticks)
            }
            t.rot_times = read_times(r, p, nr, wide)?;
            p += tw * nr;
            let mut ki = 0;
            for (h, k) in segs {
                let f = h[4];
                let mut base = [0f32; 4];
                let mut scale = [0f32; 4];
                for c in 0..4 {
                    base[c] = sext7(h[c]) as f32 / 64.0;
                    let code = (((h[c] >> 7) << 1) | ((f >> (7 - c)) & 1)) as usize;
                    scale[c] = (2f32).powi(-KEY_EXP[code]);
                }
                let mut acc = [0i32; 4];
                for _ in 0..k {
                    let mut q = [0f32; 4];
                    for c in 0..4 {
                        acc[c] += keys[4 * ki + c] as i8 as i32;
                        q[c] = base[c] + acc[c] as f32 * scale[c];
                    }
                    let q = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
                    let n = q.length();
                    t.raw_norms.push(n);
                    t.rotations.push(if n > 1e-6 { q / n } else { Quat::IDENTITY });
                    ki += 1;
                }
            }
        }
        if np > 0 {
            if p & 1 == 1 {
                p += 1;
            }
            let mut segs = Vec::new();
            let mut total = 0;
            while total < np {
                let n = r.u16(p)? as usize;
                if n == 0 {
                    return Err(ParseError::Invalid(format!("record {bi}: empty position segment")));
                }
                let b = Vec3::new(r.i16(p + 2)? as f32, r.i16(p + 4)? as f32, r.i16(p + 6)? as f32) / 64.0;
                segs.push((n, b));
                total += n;
                p += 8;
            }
            if total != np {
                return Err(ParseError::Invalid(format!("record {bi}: position segments hold {total} keys, header {np}")));
            }
            let keys = r.bytes(p, 3 * np)?;
            p += 3 * np;
            if wide && p & 1 == 1 {
                p += 1;
            }
            t.pos_times = read_times(r, p, np, wide)?;
            p += tw * np;
            let mut ki = 0;
            for (n, b) in segs {
                for _ in 0..n {
                    let k = |c: usize| keys[3 * ki + c] as i8 as f32 / 4000.0;
                    t.positions.push(b + Vec3::new(k(0), k(1), k(2)));
                    ki += 1;
                }
            }
        }
        if ns > 0 {
            // sr2fmt38 flag 0x20: 4-align, ns x 12 bytes (VERIFIED size; meaning GUESSED: scale,
            // not plain LE f32), then ns times. No record padding after it.
            p = (p + 3) & !3;
            let raw = r.bytes(p, 12 * ns)?;
            p += 12 * ns;
            if wide && p & 1 == 1 {
                p += 1;
            }
            t.scale_times = read_times(r, p, ns, wide)?;
            p += tw * ns;
            t.scale_raw = raw.chunks_exact(12).map(|c| <[u8; 12]>::try_from(c).unwrap_or([0; 12])).collect();
        }
        check_sorted(&t.rot_times, "rotation", bi)?;
        check_sorted(&t.pos_times, "position", bi)?;
        check_sorted(&t.scale_times, "scale", bi)?;
        if p > limit {
            return Err(ParseError::Invalid(format!("record {bi} runs past {limit:#x} ({p:#x})")));
        }
        tracks.push((bone, t));
    }
    Ok(Section { tracks, curves, end: p })
}

impl Sr2Anim {
    pub fn parse(data: &[u8]) -> Result<Sr2Anim> {
        let r = Le { d: data };
        if r.bytes(0, 4)? != b"ANIM" {
            return Err(ParseError::Invalid("not an SR2 anim (magic)".into()));
        }
        let version = r.u8(4)?;
        if version != 10 {
            return Err(ParseError::Version(version as u32));
        }
        let flags = r.u8(5)?;
        let ticks = r.u16(6)?;
        let unknown_08 = [r.u8(8)?, r.u8(9)?];
        let nb = r.u8(10)? as usize;
        let rig_bone_count = r.u8(11)? as usize;
        let root_motion_rotation = Quat::from_xyzw(r.f32(0x0c)?, r.f32(0x10)?, r.f32(0x14)?, r.f32(0x18)?);
        let root_motion_translation = r.vec3(0x1c)?;
        let map_off = r.u32(0x28)? as usize;
        let footer_offset = r.u32(0x2c)? as usize;
        if footer_offset > data.len() {
            return Err(ParseError::Invalid(format!("footer {footer_offset:#x} past end {:#x}", data.len())));
        }
        // sr2fmt38: flag 0x10 puts 8 more header bytes at 0x30 (u32 morph count, u32 morph
        // offset-table offset), so the records start at 0x38.
        let base = if flags & 0x10 != 0 { 0x38 } else { 0x30 };
        let (map, start): (Vec<usize>, usize) = if map_off != 0 {
            (r.bytes(map_off, nb)?.iter().map(|&b| b as usize).collect(), map_off + nb)
        } else {
            ((0..nb).collect(), base)
        };
        let main = read_section(&r, flags, ticks, start, &map, footer_offset)?;
        let p = main.end;
        if p != footer_offset && p + (p & 1) != footer_offset {
            return Err(ParseError::Invalid(format!(
                "flags {flags:#x}: records end at {p:#x}, footer at {footer_offset:#x} (layout not decoded)"
            )));
        }
        let mut bone_table = vec![0u8; if flags & 0x40 != 0 { nb } else { 0 }];
        for c in &main.curves {
            if let Some(b) = bone_table.get_mut(c.record) {
                *b = c.values.len().min(255) as u8;
            }
        }
        // sr2fmt38: morph table (flag 0x10).
        let mut morphs = Vec::new();
        let mut footer_end = data.len();
        if flags & 0x10 != 0 {
            let cnt = r.u32(0x30)? as usize;
            let table = r.u32(0x34)? as usize;
            if cnt > 4096 || table < footer_offset {
                return Err(ParseError::Invalid(format!("implausible morph table {cnt} at {table:#x}")));
            }
            footer_end = table;
            let wide = ticks > 255;
            for i in 0..cnt {
                let o = r.u32(table + 4 * i)? as usize;
                let name_hash = r.u32(o)?;
                let n = r.u16(o + 4)? as usize;
                let weights = r.bytes(o + 6, n)?.to_vec();
                let mut q = o + 6 + n;
                if wide && q & 1 == 1 {
                    q += 1;
                }
                let times = read_times(&r, q, n, wide)?;
                q += if wide { 2 * n } else { n };
                let next = if i + 1 < cnt { r.u32(table + 4 * (i + 1))? as usize } else { data.len() };
                if (q + 3) & !3 != next && !(i + 1 == cnt && q == next) {
                    return Err(ParseError::Invalid(format!("morph {i}: ends at {q:#x}, next at {next:#x}")));
                }
                check_sorted(&times, "morph", i)?;
                morphs.push(Sr2Morph { name_hash, times, weights });
            }
        }
        // sr2fmt38: the footer is one more record section (same rules, 1 record); VERIFIED it
        // ends at the file end / morph table on all but 4 decoded clips. Best effort: None if not.
        let footer = match read_section(&r, flags, ticks, footer_offset, &[nb], footer_end) {
            Ok(s) if s.end == footer_end || s.end + (s.end & 1) == footer_end => Some((s.tracks.into_iter().next().map(|(_, t)| t), s.curves)),
            _ => None,
        };
        let footer_decoded = footer.is_some();
        let (footer_track, footer_curves) = footer.unwrap_or((None, Vec::new()));
        Ok(Sr2Anim {
            flags,
            ticks,
            unknown_08,
            rig_bone_count,
            root_motion_rotation,
            root_motion_translation,
            bone_table,
            tracks: main.tracks,
            record_count: nb,
            footer_offset,
            curves: main.curves,
            morphs,
            footer_decoded,
            footer_track,
            footer_curves,
        })
    }

    pub fn duration(&self) -> f32 {
        self.ticks as f32 / crate::anim::TICKS_PER_SECOND
    }

    /// Root-motion speed over one cycle (m/s, horizontal).
    pub fn root_speed(&self) -> f32 {
        let d = self.root_motion_translation;
        if self.ticks == 0 { 0.0 } else { (d.x * d.x + d.z * d.z).sqrt() / self.duration() }
    }

    /// Retarget onto an SR1 rig: tracks are matched by bone name hash (SR2 and SR1 share
    /// names and hashes for the main skeleton). The result is a regular SR1 [`Anim`], so
    /// `sample`, `sample_local_trs` etc. work unchanged. Returns the clip and the number of
    /// SR2 tracks that found an SR1 bone.
    pub fn to_sr1(&self, sr2_rig: &Rig, sr1_rig: &Rig) -> (Anim, usize) {
        let mut tracks: Vec<Option<Track>> = vec![None; sr1_rig.bones.len()];
        let mut mapped = 0;
        for (b2, t) in &self.tracks {
            let Some(hash) = sr2_rig.bones.get(*b2).map(|b| b.name_hash) else { continue };
            let Some(b1) = sr1_rig.bones.iter().position(|b| b.name_hash == hash) else { continue };
            mapped += 1;
            tracks[b1] = Some(Track {
                rot_times: t.rot_times.clone(),
                rotations: t.rotations.clone(),
                pos_times: t.pos_times.clone(),
                positions: t.positions.clone(),
                weight_times: Vec::new(),
                weights: Vec::new(),
                unknown: 0,
                end: 0,
            });
        }
        let anim = Anim {
            version: 8,
            flags: 2,
            ticks: self.ticks,
            unknown_0e: 0,
            unknown_10: 0,
            unknown_14: 0,
            animated_bones: mapped as u32,
            bone_count: sr1_rig.bones.len(),
            slot_count: 0,
            root_motion_rotation: self.root_motion_rotation,
            root_motion_translation: self.root_motion_translation,
            tracks,
            motion: None,
            aux: None,
            aux_error: None,
        };
        (anim, mapped)
    }
}

/// Parses an SR2 PC rig (`.rig_pc`): the SR1 rig layout little-endian, 36-byte bone
/// records and 60-byte tag records (VERIFIED on sr2_main_rig: 127 bones, names Root,
/// Pelvis, ... at the string table that follows the 23 tags).
pub fn parse_sr2_rig(data: &[u8]) -> Result<Rig> {
    let r = Le { d: data };
    let flags = r.u32(0x20)?;
    let nb = r.u32(0x24)? as usize;
    let main = r.u32(0x28)? as usize;
    let secondary = r.u32(0x2c)? as usize;
    let nt = r.u32(0x30)? as usize;
    if nb > 1024 || nt > 4096 {
        return Err(ParseError::Invalid(format!("implausible SR2 rig counts {nb} bones {nt} tags")));
    }
    let bone_base = 0x40 + 4 * nb;
    let tag_base = bone_base + 36 * nb;
    let strings = tag_base + 60 * nt;
    if strings > data.len() {
        return Err(eof(strings, 0, data.len()));
    }
    let name = |off: u32| -> Result<String> {
        let at = strings + off as usize;
        let tail = data.get(at..).ok_or_else(|| eof(at, 1, data.len()))?;
        let end = tail.iter().position(|&b| b == 0).ok_or_else(|| eof(at, 1, data.len()))?;
        Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
    };
    let mut bones = Vec::with_capacity(nb);
    for i in 0..nb {
        let at = bone_base + 36 * i;
        let parent = r.u32(at + 28)? as i32;
        let parent = match parent {
            -1 => None,
            p if p >= 0 && (p as usize) < i => Some(p as usize),
            p => return Err(ParseError::Invalid(format!("SR2 rig bone {i} has bad parent {p}"))),
        };
        bones.push(Bone {
            name: name(r.u32(at)?)?,
            name_hash: r.u32(0x40 + 4 * i)?,
            parent,
            local_offset: r.vec3(at + 16)?,
            inv_bind_translation: r.vec3(at + 4)?,
        });
    }
    let mut tags = Vec::with_capacity(nt);
    for i in 0..nt {
        let at = tag_base + 60 * i;
        let mut m = [0f32; 9];
        for (j, v) in m.iter_mut().enumerate() {
            *v = r.f32(at + 4 + 4 * j)?;
        }
        tags.push(Tag {
            name: name(r.u32(at)?)?,
            bone: r.u32(at + 52)? as usize,
            rotation: glam::Mat3::from_cols_array(&m).transpose(),
            translation: r.vec3(at + 40)?,
        });
    }
    Ok(Rig { flags, main_bone_count: main, secondary_bone_count: secondary, bones, tags })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Retail samples live outside the repo: $SR2_SAMPLES or <repo>/../_engine_scratch.
    fn scratch() -> PathBuf {
        std::env::var_os("SR2_SAMPLES")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch"))
    }
    fn anims_dir() -> PathBuf {
        scratch().join("s36/sr2/anims_all")
    }
    fn read(p: PathBuf) -> Vec<u8> {
        std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    }
    fn rigs() -> (Rig, Rig) {
        let sr2 = parse_sr2_rig(&read(scratch().join("s37/sr2/sr2_main_rig.rig_pc"))).unwrap();
        let sr1 = Rig::parse(&read(scratch().join("s37/sr2/gml1.rig_xbox2"))).unwrap();
        (sr2, sr1)
    }

    #[test]
    fn sr2_rig_parses_with_names() {
        let (sr2, sr1) = rigs();
        assert_eq!(sr2.bones.len(), 127);
        assert_eq!(sr2.bones[0].name, "Root");
        assert_eq!(sr2.bones[1].name, "Pelvis");
        // Same name -> same hash in both games.
        let mut shared = 0;
        for b in &sr2.bones {
            if let Some(o) = sr1.bones.iter().find(|o| o.name.eq_ignore_ascii_case(&b.name)) {
                assert_eq!(o.name_hash, b.name_hash, "{}", b.name);
                shared += 1;
            }
        }
        assert!(shared >= 40, "only {shared} shared bones");
        eprintln!("sr2fmt37: SR2 rig {} bones, {} shared with SR1 gml1 ({} bones)", sr2.bones.len(), shared, sr1.bones.len());
    }

    #[test]
    fn hs_walk_root_motion_and_quats() {
        let a = Sr2Anim::parse(&read(anims_dir().join("GML1_HS_Walk_A.anim_pc"))).unwrap();
        assert_eq!(a.ticks, 60);
        assert_eq!(a.record_count, 52);
        let v = a.root_speed();
        assert!((v - 1.0933).abs() < 0.01, "HS walk {v} m/s");
        let worst = a.tracks.iter().flat_map(|(_, t)| t.raw_norms.iter()).map(|n| (n - 1.0).abs()).fold(0.0, f32::max);
        assert!(worst < 0.01, "worst raw quat norm error {worst}");
        // Looping clip: root position at the last key equals the first.
        let root = &a.tracks.iter().find(|(b, _)| *b == 0).unwrap().1;
        let (p0, p1) = (root.positions[0], *root.positions.last().unwrap());
        assert!((p0 - p1).length() < 0.005, "{p0} vs {p1}");
        eprintln!("sr2fmt37: HS_Walk_A {} tracks, {v:.3} m/s, worst norm err {worst:.4}", a.tracks.len());
    }

    #[test]
    fn all_human_shield_clips_decode_and_retarget() {
        let (sr2, sr1) = rigs();
        let mut n = 0;
        for e in std::fs::read_dir(anims_dir()).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if !name.to_ascii_lowercase().starts_with("gml1_hs_") {
                continue;
            }
            let a = Sr2Anim::parse(&read(p)).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (clip, mapped) = a.to_sr1(&sr2, &sr1);
            let mappable = a.tracks.iter().filter(|(b, _)| sr1.bones.iter().any(|o| o.name_hash == sr2.bones[*b].name_hash)).count();
            assert!(mapped == mappable && mapped >= 30, "{name}: {mapped} of {} tracks mapped", a.tracks.len());
            let pose = clip.sample(&sr1, clip.duration() * 0.5);
            assert!(pose.iter().all(|m| m.is_finite()), "{name}");
            n += 1;
        }
        assert_eq!(n, 77, "expected the 77 GML1_HS_* clips");
    }

    // sr2fmt38: never panics per file; aggregates and asserts only at the end.
    #[test]
    fn every_sample_decodes_or_reports() {
        let dir = anims_dir();
        let (mut ok, mut total, mut worst, mut footers, mut morph_files, mut curve_files) = (0usize, 0usize, 0f32, 0usize, 0usize, 0usize);
        let mut fail: std::collections::BTreeMap<u8, (usize, String)> = Default::default();
        let mut bad_values = 0usize;
        let mut bad_norm_files = 0usize;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().and_then(|s| s.to_str()) != Some("anim_pc") {
                continue;
            }
            total += 1;
            let Ok(d) = std::fs::read(&p) else { continue };
            match Sr2Anim::parse(&d) {
                Ok(a) => {
                    ok += 1;
                    footers += a.footer_decoded as usize;
                    morph_files += !a.morphs.is_empty() as usize;
                    curve_files += !a.curves.is_empty() as usize;
                    let mut file_worst = 0f32;
                    for (_, t) in &a.tracks {
                        for n in &t.raw_norms {
                            file_worst = file_worst.max((n - 1.0).abs());
                        }
                        bad_values += t.positions.iter().filter(|v| !v.is_finite()).count();
                    }
                    worst = worst.max(file_worst);
                    // 32 prop / weapon clips (SHGUN, SHOT, CUFF, flags 0/0x20/0x80) hold one
                    // segment with raw norm 1.47: byte-exact layout, value encoding still open.
                    if file_worst > 0.02 {
                        bad_norm_files += 1;
                        if bad_norm_files <= 3 {
                            eprintln!("sr2fmt38:   raw quat norm err {file_worst:.3} in {}", p.file_name().unwrap().to_string_lossy());
                        }
                    }
                    for m in &a.morphs {
                        bad_values += (m.times.last().copied().unwrap_or(0) > a.ticks) as usize;
                    }
                }
                Err(e) => {
                    let f = fail.entry(d.get(5).copied().unwrap_or(0)).or_insert((0, String::new()));
                    f.0 += 1;
                    if f.1.is_empty() {
                        f.1 = format!("{}: {e}", p.file_name().unwrap().to_string_lossy());
                    }
                }
            }
        }
        eprintln!("sr2fmt38: anim_pc {ok}/{total} decode, footers {footers}, morph clips {morph_files}, curve clips {curve_files}, worst raw quat norm err {worst:.4} ({bad_norm_files} files > 0.02), bad values {bad_values}");
        for (f, (n, ex)) in &fail {
            eprintln!("sr2fmt38:   flags {f:#04x}: {n} not decoded, e.g. {ex}");
        }
        assert_eq!(total, 14755, "sample dir {}", dir.display());
        assert!(bad_norm_files <= 40, "{bad_norm_files} clips with raw quat norm error > 0.02");
        assert_eq!(bad_values, 0);
        assert!(ok >= 14740, "only {ok} decode");
        assert!(footers >= 14700, "only {footers} footers");
    }

    // sr2fmt38: flag 0x10 cutscene clip with 60 morph tracks and a position-only footer.
    #[test]
    fn cutscene_clip_with_morphs() {
        let a = Sr2Anim::parse(&read(anims_dir().join("CRLO_br04_02_1.anim_pc"))).unwrap();
        assert_eq!(a.flags, 0x10);
        assert_eq!(a.ticks, 250);
        assert_eq!(a.record_count, 51);
        assert_eq!(a.morphs.len(), 60);
        assert!(a.morphs.iter().all(|m| m.times.len() == m.weights.len() && m.times.iter().all(|&t| t <= 250)));
        let f = a.footer_track.as_ref().expect("footer");
        assert_eq!(f.positions.len(), 126);
        let root = &a.tracks[0].1;
        assert_eq!((root.rotations.len(), root.positions.len()), (101, 120));
        let worst = a.tracks.iter().flat_map(|(_, t)| t.raw_norms.iter()).map(|n| (n - 1.0).abs()).fold(0.0, f32::max);
        assert!(worst < 0.01, "{worst}");
        // flag 0x40 clip: 6 bones with 13 float keys each
        let b = Sr2Anim::parse(&read(anims_dir().join("AUTO_DrvL_BM_Thrw_RgtB.anim_pc"))).unwrap();
        assert_eq!(b.curves.len(), 6);
        assert!(b.curves.iter().all(|c| c.values.len() == 13 && c.values.iter().all(|v| (-0.01..=1.01).contains(v))));
        // garbage never panics
        let mut junk = std::fs::read(anims_dir().join("CRLO_br04_02_1.anim_pc")).unwrap();
        for i in (0x30..junk.len()).step_by(7) {
            junk[i] ^= 0x5a;
        }
        let _ = Sr2Anim::parse(&junk);
        for n in [0usize, 4, 0x30, 0x100, 0x1000] {
            let _ = Sr2Anim::parse(&junk[..n.min(junk.len())]);
        }
    }
}
