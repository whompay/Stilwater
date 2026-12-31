// SPDX-License-Identifier: Apache-2.0
//! source190: `srtool iso <image.iso> <out-dir>` copies what Stilwater needs from the player's own Saints Row Xbox 360
//! disc image: `packfiles/*` and the three menu videos (only the PSP port uses those). Same reader as Setup's `Disc`.

use anyhow::{Context, Result, bail, ensure};
use std::collections::HashSet;
use std::fs::{File, OpenOptions, create_dir_all};
use std::io::{Read, Seek, SeekFrom, copy};
use std::path::Path;

const VIDEOS: [&str; 3] = ["videos/logo_thq_hd.bik", "videos/logo_volition_hd.bik", "videos/sr_nite_01.bik"];

struct Entry {
    name: String,
    offset: u64,
    size: u64,
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}
fn u16_at(b: &[u8], at: usize) -> usize {
    u16::from_le_bytes(b[at..at + 2].try_into().unwrap()) as usize
}

struct Disc {
    file: File,
    len: u64,
    partition: u64,
    seen: HashSet<u32>,
    files: Vec<Entry>,
}

impl Disc {
    fn open(path: &str) -> Result<Self> {
        let mut file = File::open(path).with_context(|| format!("opening {path}"))?;
        let len = file.metadata()?.len();
        for partition in [0, 0xFD9_0000, 0x208_0000, 0xFDA_0000u64] {
            if partition + 65_568 > len {
                continue;
            }
            let mut head = [0; 28];
            file.seek(SeekFrom::Start(partition + 65_536))?;
            file.read_exact(&mut head)?;
            if &head[..20] == b"MICROSOFT*XBOX*MEDIA" {
                let mut disc = Disc { file, len, partition, seen: HashSet::new(), files: Vec::new() };
                disc.walk(u32_at(&head, 20), u32_at(&head, 24), "", 0)?;
                return Ok(disc);
            }
        }
        bail!("{path} is not a supported Xbox 360 disc image")
    }

    fn check(&self, offset: u64, size: u64) -> Result<()> {
        ensure!(offset + size <= self.len, "the disc image is incomplete or damaged");
        Ok(())
    }

    fn walk(&mut self, sector: u32, size: u32, prefix: &str, depth: u32) -> Result<()> {
        ensure!(depth <= 64 && size <= 32 << 20 && self.seen.insert(sector), "the disc directory is damaged");
        let start = self.partition + u64::from(sector) * 2048;
        self.check(start, size.into())?;
        if size == 0 {
            return Ok(());
        }
        let mut table = vec![0; size as usize];
        self.file.seek(SeekFrom::Start(start))?;
        self.file.read_exact(&mut table)?;
        let (mut pending, mut visited) = (vec![0usize], HashSet::new());
        while let Some(at) = pending.pop() {
            ensure!(at + 14 <= table.len() && visited.insert(at), "the disc directory is damaged");
            let count = table[at + 13] as usize;
            ensure!(count > 0 && at + 14 + count <= table.len(), "the disc has an invalid file name");
            let name: String = table[at + 14..at + 14 + count].iter().map(|&c| c as char).collect();
            // names become paths below: nothing that could leave the output folder
            ensure!(!name.contains(['/', '\\', ':']) && name != "." && name != "..", "the disc has an unsafe file name");
            let full = if prefix.is_empty() { name } else { format!("{prefix}/{name}") };
            pending.extend([u16_at(&table, at) * 4, u16_at(&table, at + 2) * 4].into_iter().filter(|&n| n != 0));
            let (child, length) = (u32_at(&table, at + 4), u32_at(&table, at + 8));
            if table[at + 12] & 16 != 0 {
                self.walk(child, length, &full, depth + 1)?;
            } else {
                let offset = self.partition + u64::from(child) * 2048;
                self.files.push(Entry { name: full, offset, size: length.into() });
            }
        }
        Ok(())
    }
}

pub fn extract(image: &str, out: &str) -> Result<()> {
    let mut disc = Disc::open(image)?;
    let wanted: Vec<Entry> = std::mem::take(&mut disc.files)
        .into_iter()
        .filter(|e| {
            let n = e.name.to_ascii_lowercase();
            VIDEOS.contains(&n.as_str()) || n.strip_prefix("packfiles/").is_some_and(|r| !r.contains('/'))
        })
        .collect();
    ensure!(wanted.iter().any(|e| e.name.to_ascii_lowercase().ends_with(".vpp_xbox2")), "this disc has no Saints Row packfiles");
    let total: u64 = wanted.iter().map(|e| e.size).sum();
    eprintln!("{} files, {:.1} GB", wanted.len(), total as f64 / 1e9);
    for e in &wanted {
        disc.check(e.offset, e.size)?;
        let path = Path::new(out).join(e.name.to_ascii_lowercase());
        create_dir_all(path.parent().unwrap())?;
        let mut to = OpenOptions::new().write(true).create_new(true).open(&path).with_context(|| format!("creating {} (is it there already?)", path.display()))?;
        disc.file.seek(SeekFrom::Start(e.offset))?;
        let n = copy(&mut (&mut disc.file).take(e.size), &mut to)?;
        ensure!(n == e.size, "the disc image is incomplete");
        eprintln!("  {}", e.name);
    }
    eprintln!("done: {out}");
    Ok(())
}
