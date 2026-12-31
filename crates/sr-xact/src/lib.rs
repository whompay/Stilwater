// SPDX-License-Identifier: Apache-2.0
//! Big-endian Xbox 360 XACT readers used by Saints Row 1.
//!
//! The public parsers accept the complete file as `&[u8]` and never assume that
//! a table offset is valid until it has been bounds checked.  Saints Row uses
//! XACT tool version 39: `.xwb` has no separate header-version word, while
//! `.xsb` and `.xgs` use the unaligned version-39 headers documented in their
//! modules.  Later XWB files using the standard header-version word are also
//! accepted.

use sr_formats::bytes::ParseError;
use thiserror::Error;

pub mod xgs;
pub mod xsb;
pub mod xwb;
pub mod sr2pc; // sr2audio57: SR2 PC banks + xWMA
pub mod sr2xsb; // sound61: SR2 PC LE sound banks (cue -> waves)
pub mod msadpcm; // sound61: XACT ADPCM decode

pub use xgs::{Category, GlobalSettings, Variable};
pub use xsb::{Cue, CueWave, Sound, SoundBank, Track, Variation, WaveRef};
pub use xwb::{Codec, WaveBank, WaveEntry, WaveFormat};

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    Parse(#[from] ParseError),
    #[error("invalid XACT data: {0}")]
    Invalid(String),
    #[error("XACT name not found: {0}")]
    NotFound(String),
}

pub(crate) fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}

pub(crate) fn range(data: &[u8], offset: usize, length: usize) -> Result<&[u8], Error> {
    let end = offset
        .checked_add(length)
        .ok_or_else(|| invalid(format!("range overflow at {offset:#x}")))?;
    data.get(offset..end).ok_or_else(|| {
        Error::Parse(ParseError::Eof {
            offset,
            wanted: length,
            len: data.len(),
        })
    })
}

pub(crate) fn be_u16(data: &[u8], offset: usize) -> Result<u16, Error> {
    Ok(u16::from_be_bytes(
        range(data, offset, 2)?
            .try_into()
            .map_err(|_| invalid("u16"))?,
    ))
}

pub(crate) fn be_u32(data: &[u8], offset: usize) -> Result<u32, Error> {
    Ok(u32::from_be_bytes(
        range(data, offset, 4)?
            .try_into()
            .map_err(|_| invalid("u32"))?,
    ))
}

pub(crate) fn checked_offset(value: u32, data: &[u8], label: &str) -> Result<usize, Error> {
    let offset = usize::try_from(value).map_err(|_| invalid(format!("{label} is too large")))?;
    if offset > data.len() {
        return Err(invalid(format!("{label} {offset:#x} is outside the file")));
    }
    Ok(offset)
}

pub(crate) fn c_string(data: &[u8], offset: usize) -> Result<String, Error> {
    let tail = data.get(offset..).ok_or_else(|| {
        Error::Parse(ParseError::Eof {
            offset,
            wanted: 1,
            len: data.len(),
        })
    })?;
    let end = tail.iter().position(|&b| b == 0).unwrap_or(tail.len());
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}

pub(crate) fn fixed_string(data: &[u8], offset: usize, length: usize) -> Result<String, Error> {
    let bytes = range(data, offset, length)?;
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
}
