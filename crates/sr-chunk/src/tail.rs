// SPDX-License-Identifier: Apache-2.0
//! Walk of every section after the static records up to EOF (loader sub_82119E58
//! from 0x8211A6F0). VERIFIED: ends exactly at EOF on every stock chunk. Section
//! contents are mostly undecoded; names follow the header slot / record size that
//! the loader uses (e.g. `rec80_540` = n x 80-byte records stored at chunk +540).

use crate::layout::Layout;
use sr_formats::bytes::{ParseError, Reader, Result, align_up, cstr_at};

#[derive(Clone, Debug)]
pub struct Section {
    pub name: &'static str,
    pub start: usize,
    pub end: usize,
    /// Primary record count when the section has one.
    pub count: i64,
}

fn tree(r: &mut Reader) -> Result<u32> {
    let n = r.u32()?;
    r.align(64);
    let b = r.pos;
    if n as usize * 44 > r.len() {
        return Err(ParseError::Invalid("tree count".into()));
    }
    r.skip(44 * n as usize)?;
    let mut sum = 0usize;
    for i in 0..n as usize {
        sum += r.peek_u32(b + 44 * i + 12)? as usize;
    }
    r.skip(sum * 2)?;
    Ok(n)
}

fn kdtree(r: &mut Reader, mut node: usize, esz: usize, depth: u32) -> Result<()> {
    if depth > 256 {
        return Err(ParseError::Invalid("kd-tree too deep".into()));
    }
    while r.peek_i32(node)? >= 0 {
        let cnt = r.peek_i32(node)? as usize;
        let data = r.pos;
        if cnt == 0 {
            r.skip(64)?;
            kdtree(r, data, esz, depth + 1)?;
            node = data + 32;
            continue;
        }
        r.skip(cnt * esz)?;
        r.align(4);
        break;
    }
    Ok(())
}

/// Walk from the end of the static records to EOF. Returns the sections and the
/// final cursor (== file length on a well-formed chunk).
pub fn walk(data: &[u8], l: &Layout) -> Result<(Vec<Section>, usize)> {
    let mut r = Reader::at(data, l.static_end);
    let h = |o: usize| Reader::new(data).peek_u32(o);
    let hi = |o: usize| Reader::new(data).peek_i32(o);
    let mut out = Vec::new();
    macro_rules! mark {
        ($name:expr, $s:expr, $n:expr) => {
            out.push(Section { name: $name, start: $s, end: r.pos, count: $n as i64 })
        };
    }
    macro_rules! start {
        () => {{
            r.align(64);
            r.pos
        }};
    }
    let u16_at = |r: &Reader, o: usize| r.peek_u16(o).map(|v| v as usize);
    let u32_at = |r: &Reader, o: usize| r.peek_u32(o).map(|v| v as usize);

    let s = start!();
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    mark!("rec_blob308", s, sz);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(4 * n)?;
    mark!("u32_list524", s, n);
    for name in ["rec80_540", "rec80_548"] {
        let s = start!();
        let n = r.u32()? as usize;
        let b = r.pos;
        r.skip(80 * n)?;
        for i in 0..n {
            r.skip(u32_at(&r, b + 80 * i + 72)? * 4)?;
        }
        mark!(name, s, n);
    }
    let s = start!();
    let n = hi(900)?.max(0) as usize;
    r.skip(84 * n)?;
    mark!("spawns900", s, n);
    let s = start!();
    let n = h(872)? as usize;
    r.skip(48 * n)?;
    mark!("rec48_204", s, n);
    let s = start!();
    let n = tree(&mut r)?;
    mark!("tree236", s, n);
    let s = start!();
    let n = h(936)? as usize;
    r.skip(2 * n)?;
    mark!("u16_936", s, n);
    let s = start!();
    r.skip(h(864)? as usize)?;
    mark!("skip864", s, h(864)?);
    let s = start!();
    let nav = 28 * h(908)? as usize
        + 24 * h(912)? as usize
        + 28 * h(916)? as usize
        + 4 * h(920)? as usize
        + 12 * h(924)? as usize
        + 8 * h(928)? as usize
        + h(932)? as usize;
    r.skip(nav)?;
    mark!("nav908", s, h(908)?);
    let s = start!();
    let n = h(896)?;
    if n > 0 {
        return Err(ParseError::Invalid("header[896] mesh section present (not supported)".into()));
    }
    mark!("mesh896", s, n);
    let s = start!();
    let n = h(884)? as usize;
    let b = r.pos;
    r.skip(136 * n)?;
    for _ in 0..n {
        let t = cstr_at(data, r.pos)?;
        r.pos += t.len() + 1;
    }
    r.align(64);
    for i in 0..n {
        let v = r.peek_i32(b + 136 * i + 20)?;
        if v > 0 {
            r.skip(4 * v as usize)?;
        }
    }
    r.align(64);
    for i in 0..n {
        let v = r.peek_i32(b + 136 * i + 28)?;
        r.skip(2 * v.unsigned_abs() as usize)?;
    }
    mark!("rec136_260", s, n);
    r.align(4096);
    let s = r.pos;
    let n = tree(&mut r)?;
    mark!("tree192", s, n);
    let s = start!();
    r.skip(2 * h(888)? as usize)?;
    mark!("u16_196", s, h(888)?);
    let s = start!();
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    mark!("blob_a", s, sz);
    let s = start!();
    let sz = r.u32()? as usize;
    let n = r.peek_u32(r.pos)?;
    r.skip(sz)?;
    mark!("rec40_324", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(80 * n)?;
    mark!("rec80_268", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(200 * n)?;
    tree(&mut r)?;
    mark!("rec200_52+tree60", s, n);
    let s = start!();
    let sz = r.peek_u32(r.pos + 8)? as usize;
    r.skip(sz)?;
    mark!("block556", s, sz);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(52 * n)?;
    mark!("rec52_424", s, n);
    for name in ["blobs76_84", "blobs92_100"] {
        let s = start!();
        for _ in 0..2 {
            let sz = r.u32()? as usize;
            r.skip(sz)?;
        }
        mark!(name, s, 2);
    }
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(100 * n)?;
    mark!("rec100_104", s, n);
    let s = start!();
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    mark!("blob_82515210", s, sz);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(32 * n)?;
    mark!("rec32_348", s, n);
    let s = start!();
    let n = r.u32()?;
    if n > 0 {
        let esz = r.peek_u32(r.pos)? as usize;
        let root = r.pos + 12;
        r.skip(44)?;
        kdtree(&mut r, root, esz, 0)?;
    }
    mark!("kdtree356", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    let b = r.pos;
    r.skip(40 * n)?;
    for i in 0..n {
        r.skip(u32_at(&r, b + 40 * i)? * 12 + u32_at(&r, b + 40 * i + 8)? * 12)?;
    }
    mark!("rec40_360", s, n);
    let s = start!();
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    mark!("blob_822500D8", s, sz);
    let s = start!();
    let sz = r.u32()? as usize;
    let n372 = r.peek_u32(r.pos)? as usize;
    r.skip(sz)?;
    mark!("list372", s, n372);
    let s = start!();
    let n = r.u32()?;
    r.skip((h(204)? as usize).saturating_sub(4))?;
    mark!("skip388", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(76 * n)?;
    mark!("rec76_396", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    if n > 0 {
        r.skip(96 * n)?;
        let sz = r.u32()? as usize;
        r.skip(sz)?;
    }
    mark!("movers404", s, n);
    for name in ["block440", "block444", "block448"] {
        let s = start!();
        let sz = r.peek_u32(r.pos + 8)? as usize;
        r.skip(sz)?;
        mark!(name, s, sz);
    }
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(60 * n)?;
    mark!("rec60_416", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    for _ in 0..n {
        r.align(4);
        let hh = r.pos;
        r.skip(40)?;
        r.align(16);
        r.skip(u16_at(&r, hh + 24)? * 16 + u16_at(&r, hh + 32)? * 6)?;
    }
    mark!("rec40_380", s, n);
    let s = start!();
    for _ in 0..n372 {
        r.align(4);
        let sz = r.u32()? as usize;
        r.skip(sz)?;
    }
    mark!("blobs384", s, n372);
    let s = start!();
    let n = r.u32()? as usize;
    if n > 0 {
        r.skip(36 * n)?;
        let m = r.u32()? as usize;
        r.skip(36 * m)?;
        let sz = r.u32()? as usize;
        r.skip(sz)?;
    }
    mark!("rec36_432", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(52 * n)?;
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    mark!("rec52_452", s, n);
    let s = start!();
    let n1 = r.u32()? as usize;
    r.skip(4 * n1)?;
    let n2 = r.u32()? as usize;
    r.skip(88 * n2)?;
    let n3 = r.u32()? as usize;
    r.skip(3 * n3)?;
    let sz = r.u32()? as usize;
    r.skip(sz)?;
    mark!("rec_460_468_476", s, n1);
    let s = start!();
    let n = r.u32()? as usize;
    if n > 0 {
        r.skip(88 * n)?;
        for _ in 0..n {
            r.align(4);
            let a = u32_at(&r, r.pos)?;
            let b2 = u32_at(&r, r.pos + 4)?;
            r.skip(16 + a * 16 + b2 * 6)?;
        }
    }
    mark!("rec88_484", s, n);
    let s = start!();
    let mut n = r.peek_i32(r.pos)?;
    if !(0..=32767).contains(&n) {
        n = i32::from_le_bytes(r.peek_u32(r.pos)?.to_be_bytes());
    }
    r.skip(4 + 44 * n.max(0) as usize)?;
    mark!("rec44_492", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(8 * n)?;
    mark!("rec8_504", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(72 * n)?;
    mark!("rec72_512", s, n);
    let s = start!();
    let n = r.u32()? as usize;
    r.skip(4 * n)?;
    mark!("u32_532", s, n);
    let s = r.pos;
    for _ in 0..32 {
        r.align(64);
        r.pos += 4;
    }
    r.pos = align_up(r.pos, 2048);
    mark!("pad32", s, 32);
    Ok((out, r.pos))
}
