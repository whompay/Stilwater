// SPDX-License-Identifier: Apache-2.0
//! look20: census of lamp-like static objects / textures near the church (engine 712,-2,100).
use std::collections::HashMap;
#[test]
fn look20_lamp_census() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut names: HashMap<String, usize> = HashMap::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        for o in &c.objects {
            let base: String = o.name.to_ascii_lowercase().trim_end_matches(|ch: char| ch.is_ascii_digit() || ch == '_').to_string();
            *names.entry(base).or_default() += 1;
            let cx = 0.5 * (o.bounds_min[0] + o.bounds_max[0]);
            let cz = 0.5 * (o.bounds_min[2] + o.bounds_max[2]);
            if o.name.to_ascii_lowercase().contains("lamppost") && !o.name.to_ascii_lowercase().contains("bse") && (cx - 740.0).abs() < 60.0 && (cz - 60.0).abs() < 60.0 {
                println!("LAMP {} {} min {:?} max {:?} inst {:?} flags {:x}", c.name, o.name, o.bounds_min, o.bounds_max, o.instance.and_then(|i| c.instances.get(i)).map(|x| (x.mesh, x.position)), o.flags);
            }
            if false && (cx - 712.0).abs() < 90.0 && (cz - 100.0).abs() < 90.0 {
                println!("NEAR {} {} min {:?} max {:?} inst {:?} flags {:x}", c.name, o.name, o.bounds_min, o.bounds_max, o.instance, o.flags);
            }
        }
        if (0.5 * (c.bounds_min[0] + c.bounds_max[0]) - 712.0).abs() < 150.0 && (0.5 * (c.bounds_min[2] + c.bounds_max[2]) - 100.0).abs() < 150.0 {
            for (i, t) in c.textures.iter().enumerate() {
                let l = t.to_ascii_lowercase();
                if l.contains("light") || l.contains("lamp") || l.contains("glow") || l.contains("pole") { println!("TEX {} {} {}", c.name, i, t); }
            }
        }
    }
    let mut v: Vec<_> = names.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    for (n, k) in v.iter().filter(|(n, _)| n.contains("lamp") || n.contains("light")) { println!("NAME {k} {n}"); }
}
