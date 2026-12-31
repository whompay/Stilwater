// SPDX-License-Identifier: Apache-2.0
//! Bounds-checked big-endian helpers and an aligned cursor.

use crate::{Error, Result};

pub(crate) fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    d.get(o..o.wrapping_add(2))
        .filter(|_| o.checked_add(2).is_some())
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or(Error::Eof(o))
}
pub(crate) fn i16_at(d: &[u8], o: usize) -> Result<i16> {
    u16_at(d, o).map(|v| v as i16)
}
pub(crate) fn u32_at(d: &[u8], o: usize) -> Result<u32> {
    d.get(o..o.wrapping_add(4))
        .filter(|_| o.checked_add(4).is_some())
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(Error::Eof(o))
}
pub(crate) fn i32_at(d: &[u8], o: usize) -> Result<i32> {
    u32_at(d, o).map(|v| v as i32)
}
pub(crate) fn f32_at(d: &[u8], o: usize) -> Result<f32> {
    u32_at(d, o).map(f32::from_bits)
}
pub(crate) fn vec3_at(d: &[u8], o: usize) -> Result<[f32; 3]> {
    Ok([f32_at(d, o)?, f32_at(d, o + 4)?, f32_at(d, o + 8)?])
}
pub(crate) fn cstr_at(d: &[u8], o: usize) -> Result<String> {
    let rest = d.get(o..).ok_or(Error::Eof(o))?;
    let n = rest.iter().position(|b| *b == 0).ok_or(Error::Eof(o))?;
    Ok(String::from_utf8_lossy(&rest[..n]).into_owned())
}

/// Cursor over a byte slice whose alignments are relative to the slice start.
pub(crate) struct Cursor<'a> {
    pub d: &'a [u8],
    pub c: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(d: &'a [u8], c: usize) -> Self {
        Self { d, c }
    }
    pub fn align(&mut self, n: usize) {
        self.c = self.c.div_ceil(n) * n;
    }
    /// Reserve `n` bytes, returning their start; fails past the end.
    pub fn take(&mut self, n: usize) -> Result<usize> {
        let at = self.c;
        let end = at.checked_add(n).ok_or(Error::Eof(at))?;
        if end > self.d.len() {
            return Err(Error::Eof(at));
        }
        self.c = end;
        Ok(at)
    }
}
