// SPDX-License-Identifier: Apache-2.0
//! look20: lamp props (names with "light"/"lamp") near the church + junction, engine-space transforms.
#[test]
fn look20_lamp_props() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let Ok(tables) = sr_tables::TableSet::open_default() else { return };
    let Ok(pt) = sr_props::PropTables::from_table_set(&tables) else { return };
    let mut names = std::collections::BTreeMap::<String, usize>::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !(n.starts_with("sr_chunk02") || n.starts_with("sr_chunk04") || n.starts_with("sr_chunk05")) { continue; }
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(set) = sr_props::PropSet::parse(&data, &pt) else { println!("FAIL {n}"); continue };
        for p in &set.instances {
            let l = p.name.to_ascii_lowercase();
            if !(l.contains("light") || l.contains("lamp")) { continue; }
            let base: String = l.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
            *names.entry(format!("{base} {:?}", p.kind)).or_default() += 1;
            let q = p.transform.position;
            if (q.x - 712.0).abs() < 120.0 && (q.z - 70.0).abs() < 120.0 {
                let up = p.transform.matrix.transform_vector3(glam::Vec3::Y);
                println!("PL {n} {} {:?} pos {:.1} {:.1} {:.1} up {:.2} {:.2} {:.2} mesh {:?}", p.name, p.kind, q.x, q.y, q.z, up.x, up.y, up.z, p.mesh.asset_name);
            }
        }
    }
    for (k, v) in names { println!("PN {v} {k}"); }
}
