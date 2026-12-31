// SPDX-License-Identifier: Apache-2.0
use sr_formats::vpp::PackSet;
use sr_props::{PropSet, PropTables};
use std::collections::BTreeSet;
use std::sync::Arc;

#[test]
fn city_chunks_report_prop_counts() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { eprintln!("SR1_PACKFILES is not set; skipping real city chunks"); return };
    let packs = Arc::new(PackSet::open_dir(&dir).expect("open SR1_PACKFILES"));
    let tables = sr_tables::TableSet::from_packset(packs.clone());
    let props = PropTables::from_table_set(&tables).expect("load prop tables");
    let mut names = BTreeSet::new();
    for (_, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if n.starts_with("sr_chunk") && !n.contains("_al.") { names.insert(entry.name.clone()); }
    }
    assert!(!names.is_empty(), "no sr_chunk*.bbchunk_xbox2 entries in {dir}");
    let mut total = [0usize; 6];
    for name in names {
        let bytes = packs.read(&name).expect("read chunk");
        let set = PropSet::parse(&bytes, &props).unwrap_or_else(|e| panic!("{name}: {e}"));
        let c = set.counts_by_kind();
        for (a, b) in total.iter_mut().zip(c) { *a += b; }
        println!("{name}: static={} breakable={} movable={} movers={} pickups={} unclaimed={}", c[0], c[1], c[2], c[3], c[4], c[5]);
    }
    println!("all city chunks: static={} breakable={} movable={} movers={} pickups={} unclaimed={}", total[0], total[1], total[2], total[3], total[4], total[5]);
}


/// Tree placements (`movers404`): every record names a placed `.spt_xbox2`.
#[test]
fn tree_placements_name_speedtrees() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        eprintln!("SR1_PACKFILES not set, skipping");
        return;
    };
    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
    let names: std::collections::HashMap<u32, String> = packs
        .by_extension("spt_xbox2")
        .map(|(_, e)| {
            let stem = e.name.trim_end_matches(".spt_xbox2").to_ascii_lowercase();
            (sr_props::tree_hash(&format!("{stem}.spt")), stem)
        })
        .collect();
    if names.is_empty() {
        eprintln!("no .spt_xbox2 (preload_lower.vpp) staged, skipping");
        return;
    }
    let (mut total, mut unnamed, mut scales) = (0usize, 0usize, Vec::new());
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        if !entry.name.starts_with("sr_chunk") {
            continue;
        }
        let data = archive.read(entry).expect("read chunk");
        let trees = sr_props::tree_placements(&data).unwrap_or_default();
        for t in &trees {
            total += 1;
            unnamed += !names.contains_key(&t.tree) as usize;
            scales.push(t.transform.scale);
        }
    }
    scales.sort_by(|a, b| a.total_cmp(b));
    if let (Some(lo), Some(hi)) = (scales.first(), scales.last()) {
        eprintln!("{total} trees, {unnamed} unnamed, scale {lo:.2} / median {:.2} / {hi:.2}", scales[scales.len() / 2]);
    }
    assert!(total > 10_000);
    assert_eq!(unnamed, 0);
}
