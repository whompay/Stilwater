// SPDX-License-Identifier: Apache-2.0
//! Decode every texture of the PEGs in `$SR1_PACKFILES` and count rainbow-noise
//! decodes with the packed-pair relocation ("after") and without it ("before",
//! every entry read at its stored offset). Also checks each relocated packed
//! partner byte-exact against the unpaired copies of the same texture (same name,
//! size and format) found in any PEG, and can list which PEGs hold given names.
//!
//! usage: peg_check [--filter <substr>] [--png <dir>] [--find a.tga,b.tga] [--extract <dir>]
//!   --filter  only PEG names containing <substr> (case-insensitive)
//!   --png     write noisy decodes (after) and relocated partners as PNGs
//!   --extract write the raw PEG files (filtered) to <dir> and do nothing else
//!   --find    print every PEG entry with one of these names (case-insensitive,
//!             extension optional)

use std::collections::HashMap;
use std::io::Write;

use sr_formats::peg::{self, PegEntry};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn write_png(path: &std::path::Path, w: usize, h: usize, rgba: &[u8]) -> std::io::Result<()> {
    let mut raw = Vec::with_capacity((w * 4 + 1) * h);
    for row in rgba.chunks_exact(w * 4) {
        raw.push(0);
        raw.extend_from_slice(row);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&raw)?;
    let idat = z.finish()?;
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        out.extend_from_slice(&(body.len() as u32).to_be_bytes());
        let mut c = kind.to_vec();
        c.extend_from_slice(body);
        out.extend_from_slice(&c);
        out.extend_from_slice(&crc32(&c).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &idat);
    chunk(b"IEND", &[]);
    std::fs::write(path, out)
}

fn stem(name: &str) -> String {
    let l = name.to_ascii_lowercase();
    l.rsplit_once('.').map(|(s, _)| s.to_owned()).unwrap_or(l)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let filter = opt("--filter").unwrap_or_default().to_ascii_lowercase();
    let png_dir = opt("--png").map(std::path::PathBuf::from);
    let find: Vec<String> = opt("--find")
        .map(|s| s.split(',').filter(|s| !s.is_empty()).map(stem).collect())
        .unwrap_or_default();
    let extract_dir = opt("--extract").map(std::path::PathBuf::from);
    if let Some(d) = &extract_dir {
        std::fs::create_dir_all(d).expect("create extract dir");
    }
    if let Some(d) = &png_dir {
        std::fs::create_dir_all(d).expect("create png dir");
    }
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let pegs: Vec<_> = packs
        .by_extension("peg_xbox2")
        .filter(|(_, e)| e.name.to_ascii_lowercase().contains(&filter))
        .collect();

    // Byte probes of unpaired textures, and relocated partners to check against them.
    let mut probes: HashMap<(String, usize, usize, u16), Vec<Vec<u8>>> = HashMap::new();
    // (key, bytes at the relocated offset, PEG name, PEG index, stored offset, owner description)
    let mut partners: Vec<((String, usize, usize, u16), Vec<u8>, String, usize, usize, String)> = Vec::new();
    let (mut total, mut undecodable, mut noisy_before, mut noisy_after, mut moved) = (0, 0, 0, 0, 0);
    let mut noisy_by_format: HashMap<u16, (usize, usize)> = HashMap::new();
    let (mut noisy_pngs, mut moved_pngs) = (0, 0);
    for (peg_index, (archive, entry)) in pegs.iter().enumerate() {
        let Ok(data) = archive.read(entry) else { continue };
        if let Some(dir) = &extract_dir {
            let _ = std::fs::write(dir.join(&entry.name), &data);
            continue;
        }
        let Ok(list) = peg::entries(&data) else {
            eprintln!("{}: not a PEG", entry.name);
            continue;
        };
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for e in &list {
            *shared.entry(e.stored_offset).or_default() += 1;
        }
        for e in &list {
            if !find.is_empty() && find.contains(&stem(&e.name)) {
                println!(
                    "FOUND {} in {} ({}): {}x{} fmt 0x{:03X} flags 0x{:02X}",
                    e.name,
                    entry.name,
                    archive.path.file_name().unwrap_or_default().to_string_lossy(),
                    e.width,
                    e.height,
                    e.format,
                    e.flags
                );
            }
            total += 1;
            let key = (e.name.to_ascii_lowercase(), e.width, e.height, e.format);
            let probe = data.get(e.offset..e.offset + 128).map(|p| p.to_vec());
            if e.offset != e.stored_offset {
                moved += 1;
                if let Some(p) = probe {
                    let owner = list
                        .iter()
                        .find(|o| o.stored_offset == e.stored_offset && o.offset == o.stored_offset)
                        .map(|o| format!("{} {}x{} fmt 0x{:03X} mips {}", o.name, o.width, o.height, o.format, o.mips))
                        .unwrap_or_default()
                        + &format!(" (partner mips {} flags 0x{:02X})", e.mips, e.flags);
                    partners.push((key, p, entry.name.clone(), peg_index, e.stored_offset, owner));
                }
            } else if shared[&e.stored_offset] == 1 {
                if let Some(p) = probe.filter(|p| p.iter().any(|b| *b != p[0])) {
                    let known = probes.entry(key).or_default();
                    if !known.contains(&p) {
                        known.push(p);
                    }
                }
            }
            let Ok(after) = peg::decode(&data, e) else {
                undecodable += 1;
                continue;
            };
            let naive = PegEntry { offset: e.stored_offset, ..e.clone() };
            let before = peg::decode(&data, &naive).expect("decodes like the relocated entry");
            let sb = peg::noise_score(before.width, before.height, &before.rgba);
            let sa = peg::noise_score(after.width, after.height, &after.rgba);
            let slot = noisy_by_format.entry(e.format).or_default();
            if sb > peg::NOISE_THRESHOLD {
                noisy_before += 1;
                slot.0 += 1;
            }
            if sa > peg::NOISE_THRESHOLD {
                noisy_after += 1;
                slot.1 += 1;
                let how = if e.offset != e.stored_offset { " (relocated partner)" } else { "" };
                println!(
                    "noisy: {} {} {}x{} fmt 0x{:03X} score {sa:.0}{how}",
                    entry.name, e.name, e.width, e.height, e.format
                );
            }
            if let Some(dir) = &png_dir {
                let noisy = sa > peg::NOISE_THRESHOLD;
                let (count, tag) = if noisy { (&mut noisy_pngs, "noisy") } else { (&mut moved_pngs, "moved") };
                if (noisy || e.offset != e.stored_offset) && *count < 300 {
                    *count += 1;
                    let file = format!("{tag}_{}_{}.png", stem(&entry.name), e.name.replace(['/', '\\'], "_"));
                    let _ = write_png(&dir.join(file), after.width, after.height, &after.rgba);
                }
            }
        }
    }
    let (mut same, mut differ, mut unchecked) = (0, 0, 0);
    for (key, bytes, peg_name, peg_index, stored, owner) in &partners {
        match probes.get(key) {
            Some(p) if p.contains(bytes) => same += 1,
            Some(p) => {
                differ += 1;
                // Where (relative to the stored offset) does an unpaired copy's data occur?
                let (archive, entry) = &pegs[*peg_index];
                let data = archive.read(entry).unwrap_or_default();
                let lo = stored.saturating_sub(1 << 20);
                let hi = (stored + (1 << 20)).min(data.len());
                let mut found = Vec::new();
                for probe in p {
                    let mut at = lo;
                    while at + 128 <= hi {
                        if data[at..at + 128] == probe[..] {
                            found.push(at as i64 - *stored as i64);
                        }
                        at += 256;
                    }
                }
                println!(
                    "partner differs from its unpaired copy: {peg_name} {} {}x{} fmt 0x{:03X}, owner {owner}, copy found at {found:?}",
                    key.0, key.1, key.2, key.3
                );
            }
            None => unchecked += 1,
        }
    }
    println!("PEGs {}  entries {total}  undecodable {undecodable}  relocated partners {moved}", pegs.len());
    println!(
        "noise score > {}: before {noisy_before}, after {noisy_after}",
        peg::NOISE_THRESHOLD
    );
    let mut formats: Vec<_> = noisy_by_format.into_iter().filter(|(_, v)| v.0 + v.1 > 0).collect();
    formats.sort();
    for (f, (b, a)) in formats {
        println!("  format 0x{f:03X}: before {b}, after {a}");
    }
    println!("partners vs unpaired copies: {same} identical, {differ} differ, {unchecked} without a copy");
}
