// SPDX-License-Identifier: Apache-2.0
// sr2fmt38: new file - Saints Row 2 PC packfiles (`.vpp_pc`), adopted from the Codex draft
// incoming/s25-sr2_containers and sr2grab35's working python reader
// (_engine_scratch/s35/sr2/py/vpp2.py, used to extract all 14755 anims.vpp_pc clips).
//! SR2 PC `vpp_pc` (little-endian, "v4 with extension table").
//!
//! - 0x000 u32 magic (0x51890ACE expected, LE; recorded, not enforced), 0x004 u32 version.
//! - 0x14C u32 flags, 0x154 u32 entry count, 0x15C u32 directory bytes, 0x160 u32 name-table
//!   bytes, 0x164 u32 extension-table bytes. Header is 2048 bytes.
//! - Directory at 0x800, 28-byte records: +0 name offset, +4 extension offset, +12 payload
//!   offset (relative to the payload base), +16 decoded size, +20 stored size
//!   (0xFFFFFFFF or == decoded: raw; otherwise a zlib stream of `stored` bytes).
//! - Names at align2048(0x800 + dir bytes), extensions at the next 2048 alignment, payload base
//!   at the next 2048 alignment after the extensions. Strings are NUL-terminated Latin-1;
//!   the member name is `name + "." + extension`.
//!
//! Bounds-checked: malformed archives return `Err`, never panic.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;

use crate::bytes::{ParseError, Result};

pub const SR2_VPP_MAGIC: u32 = 0x5189_0ACE;
const HEADER: usize = 2048;
const RECORD: usize = 28;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sr2Entry {
    /// `name.extension` as stored.
    pub name: String,
    /// Absolute offset of the stored bytes in the archive.
    pub offset: u64,
    pub size: u32,
    pub stored_size: u32,
}

impl Sr2Entry {
    pub fn is_compressed(&self) -> bool {
        self.stored_size != 0xffff_ffff && self.stored_size != self.size
    }
    pub fn stored_len(&self) -> u64 {
        if self.is_compressed() { self.stored_size as u64 } else { self.size as u64 }
    }
    pub fn extension(&self) -> &str {
        self.name.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
    }
}

#[derive(Debug, Clone)]
pub struct Sr2Vpp {
    /// File the index came from (None for [`Sr2Vpp::parse`] on bytes).
    pub path: Option<PathBuf>,
    pub magic: u32,
    pub version: u32,
    pub flags: u32,
    pub entries: Vec<Sr2Entry>,
}

fn eof(offset: usize, wanted: usize, len: usize) -> ParseError {
    ParseError::Eof { offset, wanted, len }
}

fn u32_at(d: &[u8], at: usize) -> Result<u32> {
    let b = at.checked_add(4).and_then(|e| d.get(at..e)).ok_or_else(|| eof(at, 4, d.len()))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn align2k(v: u64) -> u64 {
    (v + 2047) & !2047
}

fn cstr(table: &[u8], off: usize, what: &str) -> Result<String> {
    let tail = table.get(off..).ok_or_else(|| ParseError::Invalid(format!("{what} offset {off:#x} past table ({:#x})", table.len())))?;
    let end = tail.iter().position(|&b| b == 0).ok_or_else(|| ParseError::Invalid(format!("{what} at {off:#x} not terminated")))?;
    Ok(tail[..end].iter().map(|&b| b as char).collect())
}

/// Sizes read from the header: (flags, count, dir, names, exts).
fn header_fields(h: &[u8]) -> Result<(u32, u32, u32, usize, usize, usize, usize)> {
    if h.len() < HEADER {
        return Err(eof(0, HEADER, h.len()));
    }
    let count = u32_at(h, 0x154)? as usize;
    let dir = u32_at(h, 0x15c)? as usize;
    let names = u32_at(h, 0x160)? as usize;
    let exts = u32_at(h, 0x164)? as usize;
    if count > 1 << 20 || dir > 1 << 28 || names > 1 << 28 || exts > 1 << 28 {
        return Err(ParseError::Invalid(format!("implausible vpp_pc sizes: {count} entries, dir {dir}, names {names}, exts {exts}")));
    }
    if dir < count * RECORD {
        return Err(ParseError::Invalid(format!("vpp_pc directory {dir} bytes < {count} x {RECORD}")));
    }
    Ok((u32_at(h, 0)?, u32_at(h, 4)?, u32_at(h, 0x14c)?, count, dir, names, exts))
}

/// (names start, exts start, payload base) for the given table sizes.
pub fn table_layout(dir: usize, names: usize, exts: usize) -> (u64, u64, u64) {
    let n = align2k((HEADER + dir) as u64);
    let e = align2k(n + names as u64);
    let p = align2k(e + exts as u64);
    (n, e, p)
}

fn build(dir: &[u8], names: &[u8], exts: &[u8], count: usize, base: u64) -> Result<Vec<Sr2Entry>> {
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let r = i * RECORD;
        let name = cstr(names, u32_at(dir, r)? as usize, "name")?;
        let ext = cstr(exts, u32_at(dir, r + 4)? as usize, "extension")?;
        out.push(Sr2Entry {
            name: if ext.is_empty() { name } else { format!("{name}.{ext}") },
            offset: base + u32_at(dir, r + 12)? as u64,
            size: u32_at(dir, r + 16)?,
            stored_size: u32_at(dir, r + 20)?,
        });
    }
    Ok(out)
}

impl Sr2Vpp {
    /// Index an archive held in memory.
    pub fn parse(data: &[u8]) -> Result<Sr2Vpp> {
        let (magic, version, flags, count, dir, names, exts) = header_fields(data)?;
        let (n, e, p) = table_layout(dir, names, exts);
        let get = |at: u64, len: usize| -> Result<&[u8]> {
            let at = at as usize;
            at.checked_add(len).and_then(|end| data.get(at..end)).ok_or_else(|| eof(at, len, data.len()))
        };
        let entries = build(get(HEADER as u64, count * RECORD)?, get(n, names)?, get(e, exts)?, count, p)?;
        Ok(Sr2Vpp { path: None, magic, version, flags, entries })
    }

    /// Index an archive on disk (reads only the header and tables).
    pub fn open(path: impl AsRef<Path>) -> Result<Sr2Vpp> {
        let path = path.as_ref();
        let io = |e: std::io::Error| ParseError::Invalid(format!("{}: {e}", path.display()));
        let mut f = File::open(path).map_err(io)?;
        let mut h = vec![0u8; HEADER];
        f.read_exact(&mut h).map_err(io)?;
        let (magic, version, flags, count, dir, names, exts) = header_fields(&h)?;
        let (n, e, p) = table_layout(dir, names, exts);
        let mut read = |at: u64, len: usize| -> Result<Vec<u8>> {
            let mut v = vec![0u8; len];
            f.seek(SeekFrom::Start(at)).map_err(io)?;
            f.read_exact(&mut v).map_err(io)?;
            Ok(v)
        };
        let d = read(HEADER as u64, count * RECORD)?;
        let nt = read(n, names)?;
        let et = read(e, exts)?;
        let entries = build(&d, &nt, &et, count, p)?;
        Ok(Sr2Vpp { path: Some(path.to_path_buf()), magic, version, flags, entries })
    }

    /// Case-insensitive lookup by `name.ext`.
    pub fn find(&self, name: &str) -> Option<&Sr2Entry> {
        self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// Member bytes from the archive file this index was opened from.
    pub fn read(&self, e: &Sr2Entry) -> Result<Vec<u8>> {
        let path = self.path.as_ref().ok_or_else(|| ParseError::Invalid("index has no file (use read_from)".into()))?;
        let io = |err: std::io::Error| ParseError::Invalid(format!("{}: {err}", path.display()));
        let mut f = File::open(path).map_err(io)?;
        let len = e.stored_len();
        if len > 1 << 31 {
            return Err(ParseError::Invalid(format!("{}: implausible size {len}", e.name)));
        }
        let mut stored = vec![0u8; len as usize];
        f.seek(SeekFrom::Start(e.offset)).map_err(io)?;
        f.read_exact(&mut stored).map_err(io)?;
        finish(e, &stored)
    }

    /// Member bytes from an archive held in memory.
    pub fn read_from(data: &[u8], e: &Sr2Entry) -> Result<Vec<u8>> {
        let at = e.offset as usize;
        let len = e.stored_len() as usize;
        let stored = at.checked_add(len).and_then(|end| data.get(at..end)).ok_or_else(|| eof(at, len, data.len()))?;
        finish(e, stored)
    }
}

fn finish(e: &Sr2Entry, stored: &[u8]) -> Result<Vec<u8>> {
    if !e.is_compressed() {
        return Ok(stored.to_vec());
    }
    let mut out = Vec::with_capacity(e.size as usize);
    ZlibDecoder::new(stored)
        .take(e.size as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|err| ParseError::Invalid(format!("{}: zlib: {err}", e.name)))?;
    if out.len() != e.size as usize {
        return Err(ParseError::Invalid(format!("{}: inflated {} bytes, directory says {}", e.name, out.len(), e.size)));
    }
    Ok(out)
}

/// The SR2 install: $SR2_DIR, else Steam's default and every library in libraryfolders.vdf.
pub fn find_sr2_install() -> Option<PathBuf> {
    // inst53: STILWATER_NO_SR2=1 = run Saints Row 1 only (installer launcher sets it when no SR2 folder was chosen)
    if std::env::var("STILWATER_NO_SR2").is_ok_and(|v| v.trim() == "1") {
        return None;
    }
    if let Some(d) = std::env::var_os("SR2_DIR") {
        // inst53: an SR2_DIR without the archives (empty / wrong folder) = no SR2 install (was: Some -> stub bodies/cars)
        let d = PathBuf::from(d);
        return d.join("anims.vpp_pc").is_file().then_some(d);
    }
    let mut steams = vec![PathBuf::from(r"C:\Program Files (x86)\Steam"), PathBuf::from(r"C:\Program Files\Steam")];
    let mut libs = Vec::new();
    for s in &steams {
        libs.push(s.clone());
        if let Ok(v) = std::fs::read_to_string(s.join(r"steamapps\libraryfolders.vdf")) {
            for line in v.lines() {
                let l = line.trim();
                if let Some(rest) = l.strip_prefix("\"path\"") {
                    let p = rest.trim().trim_matches('"').replace("\\\\", "\\");
                    libs.push(PathBuf::from(p));
                }
            }
        }
    }
    for d in ["D:", "E:", "F:"] {
        libs.push(PathBuf::from(format!(r"{d}\SteamLibrary")));
        steams.push(PathBuf::from(format!(r"{d}\Steam")));
    }
    libs.extend(steams);
    libs.into_iter().map(|l| l.join(r"steamapps\common\Saints Row 2")).find(|p| p.join("anims.vpp_pc").is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Builds a vpp_pc with the given members (zlib-compress when `z`).
    fn build_vpp(members: &[(&str, &str, &[u8], bool)]) -> Vec<u8> {
        let mut names = Vec::new();
        let mut exts = Vec::new();
        let mut payload = Vec::new();
        let mut dir = Vec::new();
        for (n, e, data, z) in members {
            let no = names.len() as u32;
            names.extend_from_slice(n.as_bytes());
            names.push(0);
            let eo = exts.len() as u32;
            exts.extend_from_slice(e.as_bytes());
            exts.push(0);
            let off = payload.len() as u32;
            let stored = if *z {
                let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                enc.write_all(data).unwrap();
                enc.finish().unwrap()
            } else {
                data.to_vec()
            };
            payload.extend_from_slice(&stored);
            while payload.len() % 16 != 0 {
                payload.push(0);
            }
            for v in [no, eo, 0, off, data.len() as u32, if *z { stored.len() as u32 } else { 0xffff_ffff }, 0] {
                dir.extend_from_slice(&v.to_le_bytes());
            }
        }
        let (n, e, p) = table_layout(dir.len(), names.len(), exts.len());
        let mut out = vec![0u8; p as usize];
        out[0..4].copy_from_slice(&SR2_VPP_MAGIC.to_le_bytes());
        out[4..8].copy_from_slice(&4u32.to_le_bytes());
        out[0x154..0x158].copy_from_slice(&(members.len() as u32).to_le_bytes());
        out[0x15c..0x160].copy_from_slice(&(dir.len() as u32).to_le_bytes());
        out[0x160..0x164].copy_from_slice(&(names.len() as u32).to_le_bytes());
        out[0x164..0x168].copy_from_slice(&(exts.len() as u32).to_le_bytes());
        out[HEADER..HEADER + dir.len()].copy_from_slice(&dir);
        out[n as usize..n as usize + names.len()].copy_from_slice(&names);
        out[e as usize..e as usize + exts.len()].copy_from_slice(&exts);
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn synthetic_raw_and_zlib_members_round_trip() {
        let big: Vec<u8> = (0..5000u32).map(|i| (i * 7 % 251) as u8).collect();
        let v = build_vpp(&[("GML1_HS_Walk_A", "anim_pc", b"ANIM raw bytes", false), ("big", "peg_pc", &big, true)]);
        let a = Sr2Vpp::parse(&v).unwrap();
        assert_eq!(a.entries.len(), 2);
        assert_eq!(a.entries[0].name, "GML1_HS_Walk_A.anim_pc");
        assert!(!a.entries[0].is_compressed() && a.entries[1].is_compressed());
        assert_eq!(Sr2Vpp::read_from(&v, a.find("gml1_hs_walk_a.ANIM_PC").unwrap()).unwrap(), b"ANIM raw bytes");
        assert_eq!(Sr2Vpp::read_from(&v, &a.entries[1]).unwrap(), big);
        // On disk too.
        let p = std::env::temp_dir().join(format!("sr2fmt38_vpp_{}.vpp_pc", std::process::id()));
        std::fs::write(&p, &v).unwrap();
        let d = Sr2Vpp::open(&p).unwrap();
        assert_eq!(d.entries, a.entries);
        assert_eq!(d.read(&d.entries[1]).unwrap(), big);
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn malformed_archives_err_not_panic() {
        let v = build_vpp(&[("a", "b", b"xyz", false), ("c", "d", b"hello hello hello", true)]);
        for n in [0, 10, 0x154, HEADER, HEADER + 20, v.len() - 1] {
            let _ = Sr2Vpp::parse(&v[..n]);
        }
        let mut bad = v.clone();
        bad[HEADER..HEADER + 4].copy_from_slice(&0xffff_fff0u32.to_le_bytes()); // name offset past table
        assert!(Sr2Vpp::parse(&bad).is_err());
        let mut bad = v.clone();
        bad[0x154..0x158].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(Sr2Vpp::parse(&bad).is_err());
        let a = Sr2Vpp::parse(&v).unwrap();
        let mut e = a.entries[1].clone();
        e.size += 1; // wrong decoded size -> Err
        assert!(Sr2Vpp::read_from(&v, &e).is_err());
        e.offset = u64::MAX / 2;
        assert!(Sr2Vpp::read_from(&v, &e).is_err());
    }

    /// Real retail archives when the SR2 install is found ($SR2_DIR or Steam); otherwise prints
    /// SKIPPED.
    #[test]
    fn retail_sr2_archives() {
        let Some(dir) = find_sr2_install() else {
            eprintln!("sr2fmt38: SR2 install not found (set SR2_DIR) - retail vpp_pc test SKIPPED");
            return;
        };
        eprintln!("sr2fmt38: SR2 install {}", dir.display());
        let mut vpps: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpp_pc"))).collect();
        vpps.sort();
        let mut total = 0;
        for p in &vpps {
            match Sr2Vpp::open(p) {
                Ok(a) => {
                    let mut ext: std::collections::BTreeMap<String, usize> = Default::default();
                    for e in &a.entries {
                        *ext.entry(e.extension().to_ascii_lowercase()).or_default() += 1;
                    }
                    let z = a.entries.iter().filter(|e| e.is_compressed()).count();
                    // Read the first, the last and the largest member.
                    let mut checked = 0;
                    let mut errs = Vec::new();
                    let largest = a.entries.iter().max_by_key(|e| e.size);
                    for e in a.entries.first().into_iter().chain(a.entries.last()).chain(largest) {
                        match a.read(e) {
                            Ok(b) if b.len() == e.size as usize => checked += 1,
                            Ok(b) => errs.push(format!("{} len {}", e.name, b.len())),
                            Err(err) => errs.push(err.to_string()),
                        }
                    }
                    let top: Vec<String> = { let mut v: Vec<_> = ext.iter().collect(); v.sort_by(|a, b| b.1.cmp(a.1)); v.iter().take(6).map(|(k, n)| format!("{k}:{n}")).collect() };
                    eprintln!("sr2fmt38: {} magic {:#x} v{} flags {:#x} {} entries ({z} zlib) read {checked}/3 {:?} [{}]", p.file_name().unwrap().to_string_lossy(), a.magic, a.version, a.flags, a.entries.len(), errs, top.join(" "));
                    assert!(errs.is_empty(), "{}: {errs:?}", p.display());
                    total += a.entries.len();
                }
                Err(e) => eprintln!("sr2fmt38: {} NOT INDEXED: {e}", p.display()),
            }
        }
        eprintln!("sr2fmt38: {} vpp_pc, {total} entries", vpps.len());
        // anims.vpp_pc must match the extracted copy byte for byte (the 14755 anim_pc set).
        let a = Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let n = a.entries.iter().filter(|e| e.extension().eq_ignore_ascii_case("anim_pc")).count();
        eprintln!("sr2fmt38: anims.vpp_pc {n} anim_pc");
        let walk = a.find("GML1_HS_Walk_A.anim_pc").expect("GML1_HS_Walk_A in anims.vpp_pc");
        let bytes = a.read(walk).unwrap();
        let copy = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s36/sr2/anims_all/GML1_HS_Walk_A.anim_pc");
        if let Ok(c) = std::fs::read(&copy) {
            assert_eq!(bytes, c, "GML1_HS_Walk_A differs from the s36 extracted copy");
        }
        assert_eq!(&bytes[..4], b"ANIM");
    }

    /// sr2fmt38 tool: SR2_EXTRACT=<dir> writes every archive's listing (<vpp>.txt: name size)
    /// and peg_pc samples with their g_peg_pc partners (looked up in all archives) for reversing.
    #[test]
    fn extract_samples() {
        let (Some(dir), Some(out)) = (find_sr2_install(), std::env::var_os("SR2_EXTRACT").map(PathBuf::from)) else {
            eprintln!("sr2fmt38: extract_samples SKIPPED (needs SR2 install + SR2_EXTRACT)");
            return;
        };
        std::fs::create_dir_all(&out).unwrap();
        let mut all = Vec::new();
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vpp_pc")) {
                if let Ok(a) = Sr2Vpp::open(&p) {
                    let list: String = a.entries.iter().map(|e| format!("{} {}\n", e.name, e.size)).collect();
                    std::fs::write(out.join(format!("{}.txt", p.file_name().unwrap().to_string_lossy())), list).unwrap();
                    all.push(a);
                }
            }
        }
        let want: Vec<String> = std::env::var("SR2_EXTRACT_NAMES").unwrap_or_default().split(',').filter(|s| !s.is_empty()).map(|s| s.to_ascii_lowercase()).collect();
        let mut n = 0;
        for a in &all {
            for e in &a.entries {
                let lower = e.name.to_ascii_lowercase();
                let pick = if want.is_empty() {
                    lower.ends_with(".peg_pc") && n < 12 && e.size < 1 << 20 && a.path.as_ref().is_some_and(|p| p.ends_with("pegs.vpp_pc"))
                } else {
                    want.iter().any(|w| lower.starts_with(w.as_str()))
                };
                if !pick {
                    continue;
                }
                n += 1;
                let stem = &e.name[..e.name.len() - e.extension().len()];
                std::fs::write(out.join(&e.name), a.read(e).unwrap()).unwrap();
                for b in &all {
                    for g in b.entries.iter().filter(|g| g.name.eq_ignore_ascii_case(&format!("{stem}g_peg_pc"))) {
                        std::fs::write(out.join(&g.name), b.read(g).unwrap()).unwrap();
                    }
                }
            }
        }
        eprintln!("sr2fmt38: extracted {n} samples (+ g_peg_pc partners) to {}", out.display());
    }
}
