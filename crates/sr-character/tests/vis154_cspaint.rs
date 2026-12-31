// SPDX-License-Identifier: Apache-2.0
//! vis154 (#283): which meshes carry the cutscene car paint shader 0x1468d022 and its colour 0x6d36ce11, and which of their
//! preset names the old "cs_" gate of cutscene/runtime.rs prop_paint missed.
//! Run: `cargo test --release -p sr-character --test vis154_cspaint -- --ignored --nocapture`.
use sr_character::{Assets, cmesh};

#[test]
#[ignore]
fn vis154_paint_census() {
    let Ok(a) = Assets::open_default() else { println!("vis154: no assets"); return };
    let names = ["CarPaint_VK", "CarPaint_VK_Bottom", "Trim_vk01", "Trim", "Trim_Bottom", "Trim_Plastic", "Chrome", "Chrome_Dull", "Chrome_Gold", "Rims", "Rims_Dull", "Rims_Gold"];
    let named: Vec<(u32, &str)> = names.iter().map(|n| (sr_hash::volition_crc(n.as_bytes()), *n)).collect();
    let mut files: Vec<String> = a.packs.by_extension("cmesh_xbox2").map(|(_, e)| e.name.clone()).collect();
    files.sort();
    files.dedup();
    for f in &files {
        let Ok(bytes) = a.read(f) else { continue };
        let Ok(m) = cmesh::parse(&bytes) else { continue };
        for mat in m.materials.iter().filter(|m| m.shader == 0x1468_d022) {
            let tris: u32 = m.submeshes.first().map_or(0, |s| s.regions.iter().flat_map(|r| &r.items).filter(|i| m.materials.get(i.material as usize).is_some_and(|x| x.id == mat.id)).map(|i| i.index_count as u32).sum());
            let n = named.iter().find(|(h, _)| *h == mat.id).map_or("?", |x| x.1);
            let l = f.to_ascii_lowercase();
            println!("vis154p {f} old {} new {} id {:08x} {n} idx {tris} paint {:?}", l.starts_with("cs_"), l.starts_with("cs"), mat.id, mat.constant(0x6d36_ce11));
        }
    }
}
