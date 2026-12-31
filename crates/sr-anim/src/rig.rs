// SPDX-License-Identifier: Apache-2.0
//! Skeleton files (`.rig_xbox2`), big-endian.
//!
//! Layout (verified on all 246 shipped rigs):
//! - 0x00..0x1F: padding (0xCC bytes, last byte 0).
//! - 0x20: u32 flags. Bit 2 (value 4) = records carry a trailing u32 (always
//!   0xFFFFFFFF, a runtime slot); 224 rigs have it, 22 have flags 0. Names are present
//!   in both kinds (flag-0 rigs store them lower-case).
//! - 0x24: u32 bone count `nb`, 0x28: u32 main bone count, 0x2C: u32 secondary
//!   (cloth / hair / jewellery) bone count (main + secondary == nb), 0x30: u32 tag
//!   count, 0x34..0x3F: zero.
//! - 0x40: `nb` x u32 bone name hashes (hash function not identified; same values
//!   for the same names across rigs).
//! - Bone records (`32` bytes, `36` with flag 4): u32 name offset (into the string
//!   table), float3 inverse-bind translation, float3 local offset from the parent,
//!   i32 parent (-1 = root, always < own index), [u32 0xFFFFFFFF].
//! - Tag records (`56` bytes, `60` with flag 4): u32 name offset, 9 x f32 rotation,
//!   float3 translation, u32 bone the tag is attached to, [u32 0xFFFFFFFF]. Tags are
//!   attachment points / collision volumes (`po-*`, `l-hand`, `mouth`, ...).
//!   The rotation's row/column order is a guess (stored as rows here).
//! - String table to the end of the file: NUL-terminated names.
//!
//! The bind pose has translations only: a bone's model-space bind position is the
//! sum of the local offsets up its chain, and the stored inverse-bind translation is
//! its negation (verified to < 1e-4 on every rig). Coordinates: Y up, the character
//! faces +Z, its left side is -X (game convention).

use glam::{Mat3, Mat4, Vec3};
use sr_formats::bytes::{ParseError, Reader, Result, cstr_at};

#[derive(Debug, Clone)]
pub struct Bone {
    pub name: String,
    pub name_hash: u32,
    pub parent: Option<usize>,
    /// Offset from the parent bone in the bind pose (no bind rotation exists).
    pub local_offset: Vec3,
    /// Translation of the inverse-bind matrix (= minus the model-space bind position).
    pub inv_bind_translation: Vec3,
}

#[derive(Debug, Clone)]
pub struct Tag {
    pub name: String,
    pub bone: usize,
    pub rotation: Mat3,
    pub translation: Vec3,
}

#[derive(Debug, Clone)]
pub struct Rig {
    pub flags: u32,
    pub main_bone_count: usize,
    pub secondary_bone_count: usize,
    pub bones: Vec<Bone>,
    pub tags: Vec<Tag>,
}

impl Rig {
    pub fn parse(data: &[u8]) -> Result<Rig> {
        let r = Reader::new(data);
        let flags = r.peek_u32(0x20)?;
        let nb = r.peek_u32(0x24)? as usize;
        let main = r.peek_u32(0x28)? as usize;
        let secondary = r.peek_u32(0x2C)? as usize;
        let nt = r.peek_u32(0x30)? as usize;
        if nb > 1024 || nt > 4096 {
            return Err(ParseError::Invalid(format!("implausible rig counts {nb} bones {nt} tags")));
        }
        let extra = if flags & 4 != 0 { 4 } else { 0 };
        let bone_base = 0x40 + 4 * nb;
        let tag_base = bone_base + (32 + extra) * nb;
        let strings = tag_base + (56 + extra) * nt;
        if strings > data.len() {
            return Err(ParseError::Eof { offset: strings, wanted: 0, len: data.len() });
        }
        let name = |off: u32| -> Result<String> {
            let at = strings.checked_add(off as usize).filter(|&a| a < data.len());
            match at {
                Some(a) => cstr_at(data, a),
                None => Err(ParseError::Invalid(format!("name offset {off:#x} outside string table"))),
            }
        };
        let mut bones = Vec::with_capacity(nb);
        for i in 0..nb {
            let mut c = Reader::at(data, bone_base + (32 + extra) * i);
            let name_off = c.u32()?;
            let inv = Vec3::from(c.vec3()?);
            let local = Vec3::from(c.vec3()?);
            let parent = c.i32()?;
            let parent = match parent {
                -1 => None,
                p if p >= 0 && (p as usize) < i => Some(p as usize),
                p => return Err(ParseError::Invalid(format!("bone {i} has bad parent {p}"))),
            };
            bones.push(Bone {
                name: name(name_off)?,
                name_hash: r.peek_u32(0x40 + 4 * i)?,
                parent,
                local_offset: local,
                inv_bind_translation: inv,
            });
        }
        let mut tags = Vec::with_capacity(nt);
        for i in 0..nt {
            let mut c = Reader::at(data, tag_base + (56 + extra) * i);
            let name_off = c.u32()?;
            let mut m = [0f32; 9];
            for v in &mut m {
                *v = c.f32()?;
            }
            let translation = Vec3::from(c.vec3()?);
            let bone = c.u32()? as usize;
            tags.push(Tag {
                name: name(name_off)?,
                bone,
                rotation: Mat3::from_cols_array(&m).transpose(),
                translation,
            });
        }
        Ok(Rig { flags, main_bone_count: main, secondary_bone_count: secondary, bones, tags })
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.bones.iter().position(|b| b.name.eq_ignore_ascii_case(name))
    }

    /// Model-space bind positions (sum of local offsets up the chain).
    pub fn bind_positions(&self) -> Vec<Vec3> {
        let mut out: Vec<Vec3> = Vec::with_capacity(self.bones.len());
        for b in &self.bones {
            let p = b.parent.map_or(Vec3::ZERO, |p| out[p]);
            out.push(p + b.local_offset);
        }
        out
    }

    /// Local bind matrices (translation only).
    pub fn bind_local(&self) -> Vec<Mat4> {
        self.bones.iter().map(|b| Mat4::from_translation(b.local_offset)).collect()
    }

    /// Model-space bind matrices.
    pub fn bind_global(&self) -> Vec<Mat4> {
        self.bind_positions().into_iter().map(Mat4::from_translation).collect()
    }

    /// Inverse-bind matrices as stored in the file.
    pub fn inverse_bind(&self) -> Vec<Mat4> {
        self.bones.iter().map(|b| Mat4::from_translation(b.inv_bind_translation)).collect()
    }
}
