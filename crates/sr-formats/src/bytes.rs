// SPDX-License-Identifier: Apache-2.0
//! Bounds-checked big-endian cursor shared by all format readers.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("unexpected end of data at offset {offset:#x} (wanted {wanted} bytes, have {len})")]
    Eof { offset: usize, wanted: usize, len: usize },
    #[error("bad magic {found:#010x} (expected {expected:#010x})")]
    Magic { found: u32, expected: u32 },
    #[error("unsupported version {0}")]
    Version(u32),
    #[error("{0}")]
    Invalid(String),
}

pub type Result<T> = std::result::Result<T, ParseError>;

/// A big-endian reader over a byte slice.
#[derive(Clone)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

macro_rules! be_read {
    ($name:ident, $peek:ident, $ty:ty) => {
        pub fn $name(&mut self) -> Result<$ty> {
            let v = self.$peek(self.pos)?;
            self.pos += std::mem::size_of::<$ty>();
            Ok(v)
        }
        pub fn $peek(&self, at: usize) -> Result<$ty> {
            const N: usize = std::mem::size_of::<$ty>();
            let b = self.slice_at(at, N)?;
            Ok(<$ty>::from_be_bytes(b.try_into().unwrap()))
        }
    };
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn at(data: &'a [u8], pos: usize) -> Self {
        Self { data, pos }
    }
    pub fn len(&self) -> usize {
        self.data.len()
    }
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }
    pub fn slice_at(&self, at: usize, n: usize) -> Result<&'a [u8]> {
        self.data.get(at..at.checked_add(n).unwrap_or(usize::MAX)).ok_or(ParseError::Eof {
            offset: at,
            wanted: n,
            len: self.data.len(),
        })
    }
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self.slice_at(self.pos, n)?;
        self.pos += n;
        Ok(s)
    }
    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.bytes(n).map(|_| ())
    }
    /// Round the cursor up to a multiple of `a` (power of two).
    pub fn align(&mut self, a: usize) {
        self.pos = align_up(self.pos, a);
    }
    be_read!(u8, peek_u8, u8);
    be_read!(u16, peek_u16, u16);
    be_read!(u32, peek_u32, u32);
    be_read!(u64, peek_u64, u64);
    be_read!(i16, peek_i16, i16);
    be_read!(i32, peek_i32, i32);
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn peek_f32(&self, at: usize) -> Result<f32> {
        Ok(f32::from_bits(self.peek_u32(at)?))
    }
    pub fn vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    /// NUL-terminated string starting at the cursor.
    pub fn cstr(&mut self) -> Result<String> {
        let s = cstr_at(self.data, self.pos)?;
        self.pos += s.len() + 1;
        Ok(s)
    }
    pub fn expect_magic(&mut self, expected: u32) -> Result<()> {
        let found = self.u32()?;
        if found != expected {
            return Err(ParseError::Magic { found, expected });
        }
        Ok(())
    }
}

pub fn align_up(v: usize, a: usize) -> usize {
    (v + a - 1) & !(a - 1)
}

pub fn cstr_at(data: &[u8], at: usize) -> Result<String> {
    let tail = data.get(at..).ok_or(ParseError::Eof { offset: at, wanted: 1, len: data.len() })?;
    let end = tail.iter().position(|b| *b == 0).unwrap_or(tail.len());
    Ok(String::from_utf8_lossy(&tail[..end]).into_owned())
}
