// SPDX-License-Identifier: Apache-2.0
//! Minimal, bounds-checked VPP header parsing used by the real-data tests.
//!
//! The full archive reader lives in `sr-formats`. This small parser keeps the
//! incoming crate independent while checking the on-disk records that were
//! used for the script corpus: VPP magic/version, flags, entry count, and
//! directory/name sizes. All fields are big-endian.

use core::fmt;

const HEADER_SIZE: usize = 2048;
const MAGIC: u32 = 0x5189_0ACE;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VppHeader {
    pub version: u32,
    pub flags: u32,
    pub entry_count: u32,
    pub directory_size: u32,
    pub names_size: u32,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum VppError {
    TooShort { needed: usize, actual: usize },
    BadMagic(u32),
    BadVersion(u32),
    InvalidDirectorySize(u32),
}

impl fmt::Display for VppError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooShort { needed, actual } => {
                write!(f, "VPP header needs {needed} bytes, got {actual}")
            }
            Self::BadMagic(v) => write!(f, "bad VPP magic 0x{v:08x}"),
            Self::BadVersion(v) => write!(f, "unsupported VPP version {v}"),
            Self::InvalidDirectorySize(v) => {
                write!(f, "directory size {v} is not a 28-byte record count")
            }
        }
    }
}

impl std::error::Error for VppError {}

fn be_u32(bytes: &[u8], offset: usize) -> Result<u32, VppError> {
    let end = offset.checked_add(4).ok_or(VppError::TooShort {
        needed: usize::MAX,
        actual: bytes.len(),
    })?;
    let b = bytes.get(offset..end).ok_or(VppError::TooShort {
        needed: end,
        actual: bytes.len(),
    })?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Parse the stable VPP header fields from a byte slice.
pub fn parse_vpp_header(bytes: &[u8]) -> Result<VppHeader, VppError> {
    if bytes.len() < HEADER_SIZE {
        return Err(VppError::TooShort {
            needed: HEADER_SIZE,
            actual: bytes.len(),
        });
    }
    let magic = be_u32(bytes, 0)?;
    if magic != MAGIC {
        return Err(VppError::BadMagic(magic));
    }
    let version = be_u32(bytes, 4)?;
    if version != 3 {
        return Err(VppError::BadVersion(version));
    }
    let directory_size = be_u32(bytes, 0x15c)?;
    if directory_size % 28 != 0 {
        return Err(VppError::InvalidDirectorySize(directory_size));
    }
    Ok(VppHeader {
        version,
        flags: be_u32(bytes, 0x14c)?,
        entry_count: be_u32(bytes, 0x154)?,
        directory_size,
        names_size: be_u32(bytes, 0x160)?,
    })
}
