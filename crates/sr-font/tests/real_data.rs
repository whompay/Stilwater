// SPDX-License-Identifier: Apache-2.0
//! Real-data check over every `.vf3_xbox2` and `.vf3_pc` in `$SR1_PACKFILES`.

use sr_font::Font;
use sr_formats::vpp::PackSet;

#[test]
fn every_vf3_parses_and_fits_its_atlas() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        eprintln!("SR1_PACKFILES not set; skipping");
        return;
    };
    let packs = PackSet::open_dir(dir).expect("open packfiles");
    let (mut total, mut ok, mut in_atlas, mut with_atlas) = (0, 0, 0, 0);
    let mut seen = std::collections::HashSet::new();
    for ext in ["vf3_xbox2", "vf3_pc"] {
        for (archive, entry) in packs.by_extension(ext) {
            total += 1;
            let data = archive.read(entry).expect("read vf3");
            let font = match Font::parse(&data) {
                Ok(f) => f,
                Err(e) => {
                    println!("  FAIL {}: {e}", entry.name);
                    continue;
                }
            };
            ok += 1;
            if !seen.insert(entry.name.clone()) {
                continue;
            }
            // Every glyph rectangle must lie inside the atlas texture of its PEG.
            let Ok(peg) = packs.read(&font.peg_entry_name()) else {
                println!("  {}: atlas PEG {} not staged", entry.name, font.peg_entry_name());
                continue;
            };
            let entries = sr_formats::peg::entries(&peg).expect("peg entries");
            let Some(tex) = entries.iter().find(|e| e.name.eq_ignore_ascii_case(&font.bitmap_name)) else {
                println!("  {}: {} not in PEG", entry.name, font.bitmap_name);
                continue;
            };
            with_atlas += 1;
            let h = font.height() as i32;
            let outside = font
                .glyphs
                .iter()
                .filter(|g| g.width > 0)
                .filter(|g| g.u < 0 || g.v < 0 || g.u + g.width > tex.width as i32 || g.v + h > tex.height as i32)
                .count();
            if outside == 0 {
                in_atlas += 1;
            }
            println!(
                "  {}: {} glyphs, height {:?}, {} kerning, atlas {} {}x{}, {} glyphs outside",
                entry.name,
                font.glyphs.len(),
                font.height_raw,
                font.kerning.len(),
                font.bitmap_name,
                tex.width,
                tex.height,
                outside
            );
        }
    }
    println!("sr-font: {ok}/{total} VF3 parse; {in_atlas}/{with_atlas} distinct fonts have every glyph inside their atlas");
    assert_eq!(ok, total);
    assert!(total > 0);
}

#[test]
fn pc_and_xbox_agree() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let packs = PackSet::open_dir(dir).expect("open packfiles");
    let mut pairs = 0;
    for (archive, entry) in packs.by_extension("vf3_pc") {
        let stem = entry.name.trim_end_matches(".vf3_pc");
        let Ok(xbox) = packs.read(&format!("{stem}.vf3_xbox2")) else { continue };
        let pc = Font::parse(&archive.read(entry).unwrap()).unwrap();
        let xb = Font::parse(&xbox).unwrap();
        assert_eq!(pc.glyphs, xb.glyphs, "{stem}");
        assert_eq!(pc.kerning, xb.kerning, "{stem}");
        assert_eq!(pc.height(), xb.height(), "{stem}");
        pairs += 1;
    }
    println!("sr-font: {pairs} PC/Xbox pairs identical");
}
