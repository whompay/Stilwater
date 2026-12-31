// SPDX-License-Identifier: Apache-2.0
//! vis153 (#282): material dump of cutscene car meshes (windows white in vk01_kidnapper).
//! Run: `cargo test --release -p sr-character --test vis153_cs4dr -- --ignored --nocapture`.
use sr_character::{Assets, cmesh};

#[test]
#[ignore]
fn vis153_cs4dr() {
    let Ok(a) = Assets::open_default() else { println!("vis153: no assets"); return };
    for name in ["cs4drstd_vk", "cs_lc_gangcar", "cs4drstd", "cs_kidnapdoor"] {
        let Ok(bytes) = a.read(&format!("{name}.cmesh_xbox2")) else { println!("vis153: {name} not found"); continue };
        let Ok(m) = cmesh::parse(&bytes) else { println!("vis153: {name} parse failed"); continue };
        println!("vis153 {name}: textures {:?}", m.texture_names);
        for (i, mat) in m.materials.iter().enumerate() {
            println!("vis153 {name} mat {i} id {:08x} shader {:08x}", mat.id, mat.shader);
            for (h, t) in &mat.textures {
                println!("vis153     tex {h:08x} = {:?}", m.texture_names.get(*t));
            }
            for (h, v) in &mat.constants {
                println!("vis153     const {h:08x} = {v:?}");
            }
        }
        for (si, s) in m.submeshes.iter().enumerate().take(1) {
            for r in &s.regions {
                for it in &r.items {
                    println!("vis153 {name} sub {si} item mat {:?} idx {}", it.material, it.index_count);
                }
            }
        }
    }
}

/// vis153 #282 census: every cmesh material that carries the glass colour constant 0x5bdfabb1 or uses
/// shader 0xfcae7df7 / 0xee1bd219: shader, diffuse present, constants -> which ones the GLASS153 rule turns to glass.
#[test]
#[ignore]
fn vis153_glass_census() {
    let Ok(a) = Assets::open_default() else { println!("vis153: no assets"); return };
    let mut names: Vec<String> = a.packs.by_extension("cmesh_xbox2").map(|(_, e)| e.name.clone()).collect();
    names.sort();
    names.dedup();
    let (mut n_files, mut n_hit) = (0, 0);
    for name in &names {
        let Ok(bytes) = a.read(name) else { continue };
        let Ok(m) = cmesh::parse(&bytes) else { continue };
        n_files += 1;
        for (i, mat) in m.materials.iter().enumerate() {
            let gc = mat.constants.iter().find(|(h, _)| *h == 0x5bdf_abb1).map(|(_, v)| *v);
            let rf = mat.constants.iter().find(|(h, _)| *h == 0x4945_268e).map(|(_, v)| v[0]);
            if gc.is_none() && mat.shader != 0xfcae_7df7 && mat.shader != 0xee1b_d219 { continue; }
            let diff = mat.textures.iter().find(|(h, _)| *h == 0x69b4_8f91).and_then(|(_, t)| m.texture_names.get(*t)).cloned();
            let texs: Vec<String> = mat.textures.iter().filter_map(|(_, t)| m.texture_names.get(*t).cloned()).collect();
            n_hit += 1;
            println!("vis153g {name} mat {i} id {:08x} shader {:08x} diffuse {diff:?} glasscol {gc:?} refl {rf:?} tex {texs:?}", mat.id, mat.shader);
        }
    }
    println!("vis153g files {n_files} hits {n_hit}");
}
