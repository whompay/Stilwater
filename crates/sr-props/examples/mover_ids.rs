// SPDX-License-Identifier: Apache-2.0
//! Try to name the `movers404` record id (+8) by hashing candidate strings:
//! every packfile entry name (with and without extension), chunk static-object
//! names, and xtbl `<Name>` values. Prints matches and the most common ids.
//! usage: mover_ids [chunk-substr]

use std::collections::{BTreeMap, HashMap};

fn be32(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}
fn volition(s: &str) -> u32 {
    s.bytes().fold(0u32, |h, b| h.rotate_left(6) ^ b.to_ascii_lowercase() as u32)
}
fn crc(s: &str) -> u32 {
    let mut c = 0u32;
    for b in s.bytes() {
        c ^= b.to_ascii_lowercase() as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    c
}

fn main() {
    let filter = std::env::args().nth(1).unwrap_or_else(|| "sr_chunk".into());
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut ids: BTreeMap<u32, usize> = BTreeMap::new();
    let mut strings: Vec<String> = Vec::new();
    for a in &packs.archives {
        for e in &a.entries {
            strings.push(e.name.clone());
            if let Some((s, _)) = e.name.rsplit_once('.') {
                strings.push(s.to_owned());
            }
        }
    }
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        if !entry.name.to_ascii_lowercase().contains(&filter) {
            continue;
        }
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        for s in &l.static_records {
            strings.push(s.name.clone());
        }
        let Ok((sections, _)) = sr_chunk::tail::walk(&data, &l) else { continue };
        if let Some(s) = sections.iter().find(|s| s.name == "movers404") {
            let n = be32(&data, s.start) as usize;
            for i in 0..n.min(100_000) {
                let at = s.start + 4 + 96 * i;
                if at + 96 > s.end {
                    break;
                }
                *ids.entry(be32(&data, at + 8)).or_default() += 1;
            }
        }
    }
    for (archive, entry) in packs.by_extension("xtbl") {
        let Ok(data) = archive.read(entry) else { continue };
        let text = String::from_utf8_lossy(&data);
        for part in text.split("<Name>").skip(1) {
            if let Some(end) = part.find("</Name>") {
                strings.push(part[..end].trim().to_owned());
            }
        }
    }
    let mut spt = 0;
    for (archive, entry) in packs.by_extension("spt_xbox2") {
        spt += 1;
        let Ok(data) = archive.read(entry) else { continue };
        for at in [0x0c, 0x4c, 0x8c, 0xcc] {
            if let Some(raw) = data.get(at..at + 64) {
                let n = raw.iter().position(|b| *b == 0).unwrap_or(64);
                let name = String::from_utf8_lossy(&raw[..n]).to_string();
                if let Some((stem, _)) = name.rsplit_once('.') {
                    strings.push(stem.to_owned());
                }
                if let Some(base) = name.rsplit(['\\', '/']).next() {
                    strings.push(base.to_owned());
                    if let Some((stem, _)) = base.rsplit_once('.') {
                        strings.push(stem.to_owned());
                    }
                }
                strings.push(name);
            }
        }
    }
    println!("{spt} spt files");
    strings.sort();
    strings.dedup();
    let mut table: HashMap<u32, Vec<String>> = HashMap::new();
    for s in &strings {
        table.entry(volition(s)).or_default().push(format!("vol:{s}"));
        table.entry(crc(s)).or_default().push(format!("crc:{s}"));
    }
    let total: usize = ids.values().sum();
    let named: usize = ids.iter().filter(|(id, _)| table.contains_key(id)).map(|(_, c)| c).sum();
    println!("{} distinct mover ids, {total} records, {named} records named, {} candidate strings", ids.len(), strings.len());
    let mut v: Vec<_> = ids.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    for (id, n) in v.iter().take(40) {
        println!("{id:08x} x{n}: {:?}", table.get(id).map(|t| &t[..t.len().min(3)]));
    }
}
