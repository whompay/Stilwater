// SPDX-License-Identifier: Apache-2.0
//! PEG checks over the real game files (skipped when `SR1_PACKFILES` is unset).
//! Full decode + noise statistics: `cargo run --release -p sr-formats --example peg_check`.

use sr_formats::peg;
use sr_formats::vpp::PackSet;

fn packs() -> Option<PackSet> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    PackSet::open_dir(dir).ok()
}

#[test]
fn every_peg_entry_table_parses() {
    let Some(packs) = packs() else {
        eprintln!("SR1_PACKFILES not set, skipping");
        return;
    };
    let (mut pegs, mut entries, mut partners, mut bad) = (0, 0, 0, 0);
    for (archive, entry) in packs.by_extension("peg_xbox2") {
        let data = archive.read(entry).expect("read PEG");
        match peg::entries(&data) {
            Ok(list) => {
                pegs += 1;
                entries += list.len();
                for e in &list {
                    if e.offset != e.stored_offset {
                        partners += 1;
                    }
                    let (bw, bb) = peg::format_block(e.format).expect("known format");
                    let base = (e.width.div_ceil(bw) * e.height.div_ceil(bw) * bb).min(4096);
                    if e.offset + base > data.len() {
                        bad += 1;
                    }
                }
            }
            Err(_) => bad += 1,
        }
    }
    eprintln!("{pegs} PEGs, {entries} entries, {partners} packed partners relocated, {bad} bad");
    assert!(pegs > 0);
    assert_eq!(bad, 0);
}

#[test]
fn packed_partners_and_late_entries_decode() {
    let Some(packs) = packs() else {
        eprintln!("SR1_PACKFILES not set, skipping");
        return;
    };
    let Ok(data) = packs.read("sr_chunk02.peg_xbox2") else {
        eprintln!("sr_chunk02.peg_xbox2 not available, skipping");
        return;
    };
    let list = peg::entries(&data).unwrap();
    let find = |n: &str| list.iter().find(|e| e.name.eq_ignore_ascii_case(n)).unwrap();
    // Entry count lives at +0x14; the last entries are past the +0x10 texture count.
    assert_eq!(list.len(), 1253);
    find("streetlamp01.tga");
    find("a01_brick05_co.tga");
    // Partner in the bottom half of its 256x256 CTX1 owner's 64x64 mip tile.
    let concrete = find("b07_concrete_co.tga");
    let owner = find("f15_wabase_norm.tgn");
    assert_eq!(concrete.stored_offset, owner.offset);
    assert_eq!(concrete.offset, owner.offset + 32768 + 8192 + 16 * 32 * 8);
    for e in [concrete, owner, find("b07_window01_gl.tga"), find("plywood01_nm.tgn")] {
        let d = peg::decode(&data, e).unwrap();
        let score = peg::noise_score(d.width, d.height, &d.rgba);
        assert!(score < peg::NOISE_THRESHOLD, "{} noise {score}", e.name);
    }
    if let Ok(always) = packs.read("sr_alwaysload.peg_xbox2") {
        let list = peg::entries(&always).unwrap();
        let green = list.iter().find(|e| e.name == "flat-green.tga").unwrap();
        assert_eq!(green.format, 0x194);
        let d = peg::decode(&always, green).unwrap();
        assert_eq!(&d.rgba[..4], &[123, 222, 172, 255]);
    }
}

/// Shared-offset groups: every 0x10 partner must sit in a group with exactly one
/// 0x20 owner (the only layout `entries` relocates). Prints the group shapes.
#[test]
fn shared_offset_groups_are_pairs() {
    let Some(packs) = packs() else {
        eprintln!("SR1_PACKFILES not set, skipping");
        return;
    };
    let mut shapes: std::collections::BTreeMap<(usize, usize, usize), usize> = Default::default();
    for (archive, entry) in packs.by_extension("peg_xbox2") {
        let data = archive.read(entry).expect("read PEG");
        let Ok(list) = peg::entries(&data) else { continue };
        let mut groups: std::collections::HashMap<usize, Vec<&peg::PegEntry>> = Default::default();
        for e in &list {
            // Animated frames repeat the name at their own offsets; skip exact duplicates.
            groups.entry(e.stored_offset).or_default().push(e);
        }
        for g in groups.values().filter(|g| g.len() > 1) {
            let owners = g.iter().filter(|e| e.flags & 0x30 == 0x20).count();
            let partners = g.iter().filter(|e| e.flags & 0x30 == 0x10).count();
            *shapes.entry((g.len(), owners, partners)).or_default() += 1;
        }
    }
    for ((n, o, p), count) in &shapes {
        eprintln!("group of {n}: {o} owner(s), {p} partner(s): {count}");
    }
    let odd: usize = shapes.iter().filter(|((n, o, p), _)| !(*n == 2 && *o == 1 && *p == 1)).map(|(_, c)| c).sum();
    eprintln!("non-pair groups: {odd}");
    assert_eq!(odd, 0, "entries() only relocates 1 owner + 1 partner groups");
}
