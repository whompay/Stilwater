// SPDX-License-Identifier: Apache-2.0
//! s106: city census of two-sided rust sheets (SR1_ISSUES #2): instances whose only
//! drawn textures are rusty_metal-01_me + E05_MeRustBri_me (one per face).
#[test]
fn church106_rust_sheets() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let (mut n, mut with_obj) = (0, 0);
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for m in &ch.meshes {
            let texs: Vec<String> = m.submeshes.iter().map(|s| s.texture.and_then(|i| ch.texture_name(i)).unwrap_or("-").to_ascii_lowercase()).collect();
            let rust = texs.iter().filter(|t| t.as_str() == "rusty_metal-01_me.tga").count();
            let bri = texs.iter().filter(|t| t.as_str() == "e05_merustbri_me.tga").count();
            if rust == 0 || bri == 0 || rust + bri != texs.len() { continue; }
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
            n += 1;
            if obj.is_some() { with_obj += 1; }
            let e = |k: usize| m.bounds_max[k] - m.bounds_min[k];
            println!("SHEET {} inst {} flags {:#x} obj {:?} tris {} min {:.1},{:.1},{:.1} ext {:.1},{:.1},{:.1}",
                ch.name, m.instance, ch.instances[m.instance].flags, obj, m.indices.len() / 3,
                m.bounds_min[0], m.bounds_min[1], m.bounds_min[2], e(0), e(1), e(2));
        }
    }
    println!("SHEETS {n} with object {with_obj}");
}
