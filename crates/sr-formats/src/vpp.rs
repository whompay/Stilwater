// SPDX-License-Identifier: Apache-2.0
//! VPP packfiles (`.vpp_xbox2`, magic `0x51890ACE`, version 3).
//!
//! Layout: 2 KiB header; directory of 28-byte entries (big-endian
//! `name_off, ?, data_off, ?, decoded_size, stored_size, ?`); filename blob;
//! data. Each block is 2 KiB aligned.
//!
//! Header flags at `0x14C`:
//! - bit 0 (`COMPRESSED`): each entry is its own zlib stream, stored back to
//!   back, each 2 KiB aligned, in directory order (`stored_size` bytes).
//! - bit 1 (`CONDENSED`): with bit 0, the *whole* data area is one zlib
//!   stream; after inflating it, entries sit at `data_off` (used by
//!   `preload.vpp_xbox2` for rigs and animations).

use crate::bytes::{align_up, cstr_at, ParseError, Reader, Result};
use flate2::read::ZlibDecoder;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const MAGIC: u32 = 0x5189_0ACE;
const HEADER_SIZE: usize = 2048;
const ALIGN: usize = 2048;
pub const FLAG_COMPRESSED: u32 = 1;
pub const FLAG_CONDENSED: u32 = 2;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    /// Offset in the archive file (or, if condensed, in the inflated data area).
    pub offset: u64,
    pub decoded_size: u32,
    pub stored_size: u32,
}

impl Entry {
    pub fn extension(&self) -> &str {
        self.name.rsplit_once('.').map(|(_, e)| e).unwrap_or("")
    }
}

/// One opened packfile.
pub struct Archive {
    pub path: PathBuf,
    pub flags: u32,
    pub entries: Vec<Entry>,
    data_start: u64,
    condensed_cache: Mutex<Option<Arc<Vec<u8>>>>,
}

impl Archive {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        let mut f = File::open(&path).map_err(io)?;
        let mut header = vec![0; HEADER_SIZE];
        f.read_exact(&mut header).map_err(io)?;
        let h = Reader::new(&header);
        let magic = h.peek_u32(0)?;
        if magic != MAGIC {
            return Err(ParseError::Magic { found: magic, expected: MAGIC });
        }
        let version = h.peek_u32(4)?;
        if version != 3 {
            return Err(ParseError::Version(version));
        }
        let flags = h.peek_u32(0x14c)?;
        let count = h.peek_u32(0x154)? as usize;
        let dir_size = h.peek_u32(0x15c)? as usize;
        let names_size = h.peek_u32(0x160)? as usize;
        let mut dir = vec![0; dir_size];
        f.read_exact(&mut dir).map_err(io)?;
        let names_start = align_up(HEADER_SIZE + dir_size, ALIGN);
        f.seek(SeekFrom::Start(names_start as u64)).map_err(io)?;
        let mut names = vec![0; names_size];
        f.read_exact(&mut names).map_err(io)?;
        let data_start = align_up(names_start + names_size, ALIGN) as u64;
        let d = Reader::new(&dir);
        let mut entries = Vec::with_capacity(count);
        let mut cursor = data_start;
        for i in 0..count {
            let b = i * 28;
            let name = cstr_at(&names, d.peek_u32(b)? as usize)?;
            let data_off = d.peek_u32(b + 8)? as u64;
            let decoded_size = d.peek_u32(b + 16)?;
            let stored_size = d.peek_u32(b + 20)?;
            let offset = if flags & FLAG_CONDENSED != 0 {
                data_off
            } else if flags & FLAG_COMPRESSED != 0 {
                let c = cursor;
                cursor = align_up((cursor + stored_size as u64) as usize, ALIGN) as u64;
                c
            } else {
                data_start + data_off
            };
            entries.push(Entry { name, offset, decoded_size, stored_size });
        }
        Ok(Self { path, flags, entries, data_start, condensed_cache: Mutex::new(None) })
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name.eq_ignore_ascii_case(name))
    }

    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        if self.flags & FLAG_CONDENSED != 0 {
            let blob = self.condensed()?;
            let s = entry.offset as usize;
            return blob
                .get(s..s + entry.decoded_size as usize)
                .map(|b| b.to_vec())
                .ok_or_else(|| ParseError::Invalid(format!("{}: entry outside condensed data", entry.name)));
        }
        let mut f = File::open(&self.path).map_err(io)?;
        f.seek(SeekFrom::Start(entry.offset)).map_err(io)?;
        if self.flags & FLAG_COMPRESSED == 0 {
            let mut out = vec![0; entry.decoded_size as usize];
            f.read_exact(&mut out).map_err(io)?;
            return Ok(out);
        }
        let mut stored = vec![0; entry.stored_size as usize];
        f.read_exact(&mut stored).map_err(io)?;
        inflate(&stored, entry.decoded_size as usize)
    }

    fn condensed(&self) -> Result<Arc<Vec<u8>>> {
        let mut cache = self.condensed_cache.lock().unwrap();
        if let Some(b) = cache.as_ref() {
            return Ok(b.clone());
        }
        let mut f = File::open(&self.path).map_err(io)?;
        f.seek(SeekFrom::Start(self.data_start)).map_err(io)?;
        let mut stored = Vec::new();
        f.read_to_end(&mut stored).map_err(io)?;
        let total: usize = self
            .entries
            .iter()
            .map(|e| e.offset as usize + e.decoded_size as usize)
            .max()
            .unwrap_or(0);
        let blob = Arc::new(inflate(&stored, total)?);
        *cache = Some(blob.clone());
        Ok(blob)
    }
}

fn inflate(stored: &[u8], size: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    let r = ZlibDecoder::new(stored).take(size as u64).read_to_end(&mut out);
    match r {
        Ok(_) => Ok(out),
        Err(_) if out.len() >= size => Ok(out),
        Err(e) => Err(ParseError::Invalid(format!("zlib: {e}"))),
    }
}

fn io(e: std::io::Error) -> ParseError {
    ParseError::Invalid(format!("io: {e}"))
}

/// Every packfile in a directory, with a case-insensitive name index.
/// When two archives contain the same name, the first archive (sorted by
/// filename) wins, matching a simple search-path model.
pub struct PackSet {
    pub archives: Vec<Archive>,
    index: HashMap<String, (usize, usize)>,
}

/// mods175: a mod's replacement for a game file (None = not replaced). Set once at startup by the game executable.
static OVERRIDE175: std::sync::OnceLock<fn(&str) -> Option<Vec<u8>>> = std::sync::OnceLock::new();
pub fn set_override_hook175(f: fn(&str) -> Option<Vec<u8>>) {
    let _ = OVERRIDE175.set(f);
}

impl PackSet {
    /// Open every `*.vpp_xbox2` in `dir`.
    pub fn open_dir(dir: impl AsRef<Path>) -> Result<Self> {
        let mut paths: Vec<PathBuf> = std::fs::read_dir(dir.as_ref())
            .map_err(io)?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("vpp_xbox2")))
            .collect();
        paths.sort();
        let mut archives = Vec::new();
        for p in paths {
            archives.push(Archive::open(&p)?);
        }
        let mut index = HashMap::new();
        for (ai, a) in archives.iter().enumerate() {
            for (ei, e) in a.entries.iter().enumerate() {
                index.entry(e.name.to_ascii_lowercase()).or_insert((ai, ei));
            }
        }
        Ok(Self { archives, index })
    }

    /// Default location: `$SR1_PACKFILES`, else `./packfiles`.
    pub fn open_default() -> Result<Self> {
        let dir = std::env::var("SR1_PACKFILES").unwrap_or_else(|_| "packfiles".into());
        Self::open_dir(dir)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(&name.to_ascii_lowercase())
    }

    pub fn lookup(&self, name: &str) -> Option<(&Archive, &Entry)> {
        let (a, e) = *self.index.get(&name.to_ascii_lowercase())?;
        Some((&self.archives[a], &self.archives[a].entries[e]))
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        if let Some(b) = OVERRIDE175.get().filter(|_| self.contains(name)).and_then(|f| f(name)) {
            return Ok(b); // mods175
        }
        let (a, e) = self
            .lookup(name)
            .ok_or_else(|| ParseError::Invalid(format!("not found in packfiles: {name}")))?;
        a.read(e)
    }

    /// All (archive, entry) pairs whose name ends with `.ext` (case-insensitive).
    pub fn by_extension<'s>(&'s self, ext: &'s str) -> impl Iterator<Item = (&'s Archive, &'s Entry)> + 's {
        self.archives.iter().flat_map(move |a| {
            a.entries
                .iter()
                .filter(move |e| e.extension().eq_ignore_ascii_case(ext))
                .map(move |e| (a, e))
        })
    }
}
