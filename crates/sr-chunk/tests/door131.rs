// SPDX-License-Identifier: Apache-2.0
//! phys131c (#47): door objects present in more than one chunk at the same place (same name + bbox): cross-chunk copies of
//! swing doors (object flag 0x2000 in one chunk, baked in another) leave a closed, solid copy in the doorway.
#[test]
fn door131_twins() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
    names.sort();
    names.dedup();
    let mut all: std::collections::BTreeMap<String, Vec<String>> = Default::default();
    for n in &names {
        let Ok(d) = packs.read(n) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for o in &ch.objects {
            let l = o.name.to_ascii_lowercase();
            if !l.contains("door") || l.contains("garage") || l.contains("safe") || o.instance.is_none() { continue; }
            let k = format!("{} {:.1} {:.1} {:.1}", o.name, o.bounds_min[0], o.bounds_min[1], o.bounds_min[2]);
            all.entry(k).or_default().push(format!("{n}#{} oflags {:#x} iflags {:#x} lo {:?}", o.instance.unwrap(), o.flags,
                o.instance.and_then(|i| ch.instances.get(i)).map_or(0, |i| i.flags), o.lo_type));
        }
    }
    let mut groups = 0;
    for (k, v) in &all {
        if v.len() < 2 { continue; }
        let sw = v.iter().filter(|s| s.contains("oflags") && { let f = s.split("oflags ").nth(1).unwrap().split(' ').next().unwrap(); u32::from_str_radix(f.trim_start_matches("0x"), 16).unwrap_or(0) & 0x2000 != 0 }).count();
        groups += 1;
        println!("DOOR131 {k} copies {} swing {sw}: {}", v.len(), v.join(" | "));
    }
    println!("DOOR131 chunks {} door keys {} multi-copy groups {groups}", names.len(), all.len());
}
