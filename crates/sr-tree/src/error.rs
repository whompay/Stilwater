// SPDX-License-Identifier: Apache-2.0
use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("unexpected end of {what} at {offset:#x}: need {needed} bytes, have {available}")]
    Eof {
        what: &'static str,
        offset: usize,
        needed: usize,
        available: usize,
    },
    #[error("bad {what} magic {found:#010x} (expected {expected:#010x})")]
    Magic {
        what: &'static str,
        found: u32,
        expected: u32,
    },
    #[error("unsupported .spt_xbox2 version {0:#x}")]
    Version(u32),
    #[error("invalid {what}: {detail}")]
    Invalid { what: &'static str, detail: String },
}

pub(crate) fn slice<'a>(
    data: &'a [u8],
    offset: usize,
    len: usize,
    what: &'static str,
) -> Result<&'a [u8], Error> {
    let end = offset.checked_add(len).ok_or_else(|| Error::Eof {
        what,
        offset,
        needed: len,
        available: data.len(),
    })?;
    data.get(offset..end).ok_or_else(|| Error::Eof {
        what,
        offset,
        needed: len,
        available: data.len().saturating_sub(offset),
    })
}

pub(crate) fn u32(data: &[u8], offset: usize, what: &'static str) -> Result<u32, Error> {
    let bytes = slice(data, offset, 4, what)?;
    Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

pub(crate) fn f32(data: &[u8], offset: usize, what: &'static str) -> Result<f32, Error> {
    Ok(f32::from_bits(u32(data, offset, what)?))
}

pub(crate) fn u16(data: &[u8], offset: usize, what: &'static str) -> Result<u16, Error> {
    let bytes = slice(data, offset, 2, what)?;
    Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
}

pub(crate) fn text64(data: &[u8], offset: usize, what: &'static str) -> Result<String, Error> {
    let bytes = slice(data, offset, 64, what)?;
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
}
