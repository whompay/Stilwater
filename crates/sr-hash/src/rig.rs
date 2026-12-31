// SPDX-License-Identifier: Apache-2.0
//! `.rig_xbox2` layout and verified bone-name hash validation.
//!
//! All fields are big-endian.  The observed layout is:
//!
//! ```text
//! 0x20 u32 flags
//! 0x24 u32 total-bone count
//! 0x28 u32 main-bone count
//! 0x2c u32 secondary-bone count
//! 0x30 u32 tag count
//! 0x40 u32 bone-name hash[count]
//!      bone records: name offset, inverse-bind translation (3 f32),
//!      local offset (3 f32), parent i32, optional u32 0xffffffff
//!      (36 bytes when flags == 4, otherwise 32 bytes)
//!      tag records follow: name offset, 3x3 matrix, translation, bone index,
//!      optional u32 0xffffffff (60 bytes when flags == 4, otherwise 56)
//!      NUL-terminated strings follow the tag records.
//! ```
//!
//! The 36/60-byte form is verified on the supplied `pc.rig_xbox2` and the
//! shipped flags-4 rigs.  The 32/56-byte form is verified by the existing
//! 22 flags-0 rigs.  Name offsets are relative to the string block.  The
//! name hash is [`crate::volition_hash`]; every recovered retail bone name
//! matched it in the source audit.

use glam::Vec3;
use thiserror::Error;

use crate::volition_hash;

#[derive(Debug, Error)]
pub enum RigError {
    #[error("rig is truncated at 0x{offset:x}: wanted {wanted} bytes, have {remaining}")]
    Truncated {
        offset: usize,
        wanted: usize,
        remaining: usize,
    },
    #[error("rig has an invalid count: {0}")]
    Count(&'static str),
    #[error("rig string offset {offset:#x} is outside the string block")]
    BadStringOffset { offset: usize },
    #[error("rig string at {offset:#x} is not NUL terminated")]
    UnterminatedString { offset: usize },
    #[error("bone {index} name hash mismatch: stored {stored:#010x}, computed {computed:#010x} for {name:?}")]
    BoneHashMismatch {
        index: usize,
        stored: u32,
        computed: u32,
        name: String,
    },
}

#[derive(Clone, Debug)]
pub struct Bone {
    pub hash: u32,
    pub name_offset: u32,
    pub name: String,
    pub inverse_bind_translation: Vec3,
    pub local_offset: Vec3,
    pub parent: i32,
}

#[derive(Clone, Debug)]
pub struct Rig {
    pub flags: u32,
    pub total_bones: u32,
    pub main_bones: u32,
    pub secondary_bones: u32,
    pub tags: u32,
    pub bones: Vec<Bone>,
    pub string_offset: usize,
}

impl Rig {
    /// Parse and validate one `.rig_xbox2` from memory.
    pub fn parse(data: &[u8]) -> Result<Self, RigError> {
        parse_rig(data)
    }
}

fn read_u32(data: &[u8], offset: usize) -> Result<u32, RigError> {
    let bytes = data.get(offset..offset.saturating_add(4)).ok_or(RigError::Truncated {
        offset,
        wanted: 4,
        remaining: data.len().saturating_sub(offset),
    })?;
    Ok(u32::from_be_bytes(bytes.try_into().map_err(|_| RigError::Truncated {
        offset,
        wanted: 4,
        remaining: data.len().saturating_sub(offset),
    })?))
}

fn read_i32(data: &[u8], offset: usize) -> Result<i32, RigError> {
    Ok(read_u32(data, offset)? as i32)
}

fn read_f32(data: &[u8], offset: usize) -> Result<f32, RigError> {
    Ok(f32::from_bits(read_u32(data, offset)?))
}

fn read_vec3(data: &[u8], offset: usize) -> Result<Vec3, RigError> {
    Ok(Vec3::new(
        read_f32(data, offset)?,
        read_f32(data, offset + 4)?,
        read_f32(data, offset + 8)?,
    ))
}

fn add_bytes(a: usize, b: usize) -> Result<usize, RigError> {
    a.checked_add(b).ok_or(RigError::Count("offset overflow"))
}

fn read_name(data: &[u8], string_offset: usize, relative: u32) -> Result<String, RigError> {
    let start = add_bytes(string_offset, relative as usize)?;
    if start >= data.len() {
        return Err(RigError::BadStringOffset { offset: start });
    }
    let tail = &data[start..];
    let end = tail
        .iter()
        .position(|&byte| byte == 0)
        .ok_or(RigError::UnterminatedString { offset: start })?;
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

/// Parse one `.rig_xbox2` from memory and validate every bone-name hash.
pub fn parse_rig(data: &[u8]) -> Result<Rig, RigError> {
    let flags = read_u32(data, 0x20)?;
    let total_bones = read_u32(data, 0x24)?;
    let main_bones = read_u32(data, 0x28)?;
    let secondary_bones = read_u32(data, 0x2c)?;
    let tags = read_u32(data, 0x30)?;
    let bone_count = total_bones as usize;
    if total_bones != main_bones.saturating_add(secondary_bones) {
        return Err(RigError::Count("total bone count differs from main + secondary"));
    }
    if bone_count > 4096 {
        return Err(RigError::Count("bone count > 4096"));
    }
    if tags > 4096 {
        return Err(RigError::Count("tag count > 4096"));
    }
    let hashes_end = add_bytes(0x40, bone_count.checked_mul(4).ok_or(RigError::Count("hash table overflow"))?)?;
    let bone_size = if flags == 4 { 36 } else { 32 };
    let tag_size = if flags == 4 { 60 } else { 56 };
    let bones_end = add_bytes(hashes_end, bone_count.checked_mul(bone_size).ok_or(RigError::Count("bone records overflow"))?)?;
    let string_offset = add_bytes(bones_end, (tags as usize).checked_mul(tag_size).ok_or(RigError::Count("tag records overflow"))?)?;
    if string_offset > data.len() {
        return Err(RigError::Truncated {
            offset: string_offset,
            wanted: 0,
            remaining: 0,
        });
    }

    let mut bones = Vec::with_capacity(bone_count);
    for index in 0..bone_count {
        let hash = read_u32(data, 0x40 + index * 4)?;
        let record = hashes_end + index * bone_size;
        let name_offset = read_u32(data, record)?;
        let inverse_bind_translation = read_vec3(data, record + 4)?;
        let local_offset = read_vec3(data, record + 16)?;
        let parent = read_i32(data, record + 28)?;
        let name = read_name(data, string_offset, name_offset)?;
        let computed = volition_hash(name.as_bytes());
        if computed != hash {
            return Err(RigError::BoneHashMismatch {
                index,
                stored: hash,
                computed,
                name,
            });
        }
        bones.push(Bone {
            hash,
            name_offset,
            name,
            inverse_bind_translation,
            local_offset,
            parent,
        });
    }
    Ok(Rig {
        flags,
        total_bones,
        main_bones,
        secondary_bones,
        tags,
        bones,
        string_offset,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn sample_rig_if_present() {
        let path = "../research/backrooms/pc.rig_xbox2";
        let Ok(data) = std::fs::read(path) else { return };
        let rig = super::parse_rig(&data).expect("sample rig must parse");
        assert_eq!(rig.bones.first().map(|bone| bone.name.as_str()), Some("Root"));
        assert_eq!(rig.bones.len(), 64);
    }
}
