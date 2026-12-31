// SPDX-License-Identifier: Apache-2.0
//! Parse every `.xtbl` in every packfile under `SR1_PACKFILES` (skips when
//! unset) and exercise the typed views.

use sr_tables::views::*;
use sr_tables::{Encoding, Table, TableSet};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

#[test]
fn parse_all_xtbl() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        println!("SR1_PACKFILES not set; skipped");
        return;
    };
    let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).unwrap());
    let mut per_archive: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut enc: HashMap<Encoding, usize> = HashMap::new();
    let (mut files, mut ok, mut records, mut elements, mut no_table, mut editor) = (0, 0, 0, 0, 0, 0);
    let mut kinds: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut seen: HashMap<String, Vec<u8>> = HashMap::new();
    let (mut dups, mut dups_differ) = (0, 0);
    for (a, e) in packs.by_extension("xtbl") {
        files += 1;
        let arch = a.path.file_name().unwrap().to_string_lossy().into_owned();
        let slot = per_archive.entry(arch).or_default();
        slot.0 += 1;
        let bytes = a.read(e).unwrap();
        match Table::parse(&e.name, &bytes) {
            Ok(t) => {
                ok += 1;
                slot.1 += 1;
                *enc.entry(t.encoding).or_default() += 1;
                records += t.records().len();
                elements += t.root.count();
                editor += t.records().iter().filter(|r| r.child("_Editor").is_some()).count();
                if let Some(l) = ObjectList::from_table(&t) {
                    let k = kinds.entry(format!("{:?}", l.kind)).or_default();
                    k.0 += 1;
                    k.1 += l.names.len();
                }
            }
            Err(sr_tables::TableError::NoTable(_)) => no_table += 1,
            Err(err) => println!("FAIL {}: {err}", e.name),
        }
        let key = e.name.to_ascii_lowercase();
        if let Some(prev) = seen.get(&key) {
            dups += 1;
            if *prev != bytes {
                dups_differ += 1;
            }
        } else {
            seen.insert(key, bytes);
        }
    }
    println!("xtbl: {ok}/{files} parsed ({no_table} without <Table>), {} unique names, {dups} duplicates ({dups_differ} differ)", seen.len());
    println!("  per archive (files, ok): {per_archive:?}");
    println!("  encodings: {enc:?}");
    println!("  {records} records ({editor} with <_Editor>), {elements} elements");
    println!("  object lists (files, names): {kinds:?}");
    assert_eq!(ok + no_table, files);

    let ts = TableSet::from_packset(packs);
    let v = Vehicle::from_tables(&ts).unwrap();
    let with_mass = v.iter().filter(|x| x.mass.is_some()).count();
    println!("vehicles: {} ({} with mass after group inheritance)", v.len(), with_mass);
    for x in v.iter().filter(|x| ["car_4dr_police01", "sp_eltrain_01", "truck_2dr_semi01"].contains(&x.name.as_str())) {
        println!(
            "  {} '{}' group={} mass={:?} axles={} torque={:?} gears={:?} vmax={:?}",
            x.name, x.display_name, x.group, x.mass, x.axles.len(), x.engine.torque, x.transmission.gear_ratios, x.max_speed
        );
    }
    let w = Weapon::from_tables(&ts).unwrap();
    println!("weapons: {}", w.len());
    for x in w.iter().take(3) {
        println!("  {} class={} mag={:?} dmg={:?}/{:?}", x.name, x.class, x.magazine_size, x.damage_npc, x.damage_player);
    }
    let c = Character::from_tables(&ts).unwrap();
    println!("characters: {} (e.g. {} model={} rig={})", c.len(), c[0].name, c[0].model, c[0].rig);
    let ch = Chunk::from_table(&ts.get("chunks").unwrap());
    println!("chunks.xtbl: {} chunks", ch.len());
    let cs = ChunkSet::from_table(&ts.get("debug_chunk_browser").unwrap());
    println!("chunk sets: {:?}", cs.iter().map(|s| (s.name.as_str(), s.chunks.len())).collect::<Vec<_>>());
    println!("districts: {}", District::from_table(&ts.get("districts").unwrap()).len());
    println!("neighborhoods: {}", Neighborhood::from_table(&ts.get("neighborhoods").unwrap()).len());
    println!("sr_city activities: {}", Activity::from_table(&ts.get("sr_city_activities").unwrap()).len());
    assert!(v.len() > 50 && w.len() > 40 && c.len() > 300);
}
