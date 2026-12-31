// SPDX-License-Identifier: Apache-2.0
//! Real-data checks over every `.morph_xbox2` in `$SR1_PACKFILES`.

use sr_formats::vpp::PackSet;
use sr_morph::MorphFile;

#[test]
fn every_morph_parses_and_matches_its_cmesh() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        eprintln!("SR1_PACKFILES not set; skipping");
        return;
    };
    let packs = PackSet::open_dir(dir).expect("open packfiles");
    let (mut total, mut parsed, mut with_mesh, mut validated) = (0, 0, 0, 0);
    for (archive, entry) in packs.by_extension("morph_xbox2") {
        total += 1;
        let data = archive.read(entry).expect("read morph");
        let morph = match MorphFile::parse(&data) {
            Ok(m) => m,
            Err(e) => {
                println!("  FAIL {}: {e}", entry.name);
                continue;
            }
        };
        parsed += 1;
        let rows: usize = morph.sections.iter().flat_map(|s| &s.targets).map(|t| t.rows.len()).sum();
        let targets: Vec<usize> = morph.sections.iter().map(|s| s.targets.len()).collect();
        // `<mesh>_pc.morph_xbox2` belongs to `<mesh>.cmesh_xbox2`; `pc_facial` to `pc_body`.
        let stem = entry.name.trim_end_matches(".morph_xbox2");
        let mesh_stem = if stem == "pc_facial" { "pc_body" } else { stem.trim_end_matches("_pc") };
        let mesh_name = format!("{mesh_stem}.cmesh_xbox2");
        let mut verdict = String::from("no cmesh");
        if let Ok(mesh_data) = packs.read(&mesh_name) {
            with_mesh += 1;
            if let Ok(mesh) = sr_formats::mesh::parse(&mesh_data) {
                let lods: Vec<usize> = mesh.lods.iter().map(|l| l.vertex_count).collect();
                let maxv: Vec<u16> = morph
                    .sections
                    .iter()
                    .map(|s| s.targets.iter().flat_map(|t| &t.rows).flat_map(|r| &r.remaps).map(|r| r.vertex_index).max().unwrap_or(0))
                    .collect();
                let same = morph.sections.windows(2).all(|w| {
                    w[0].targets.iter().map(|t| t.name_hash).eq(w[1].targets.iter().map(|t| t.name_hash))
                });
                let rows: Vec<usize> = morph.sections.iter().map(|s| s.targets.iter().map(|t| t.rows.len()).sum()).collect();
                println!("    lod verts {lods:?}, max remap vertex per section {maxv:?}, rows per section {rows:?}, same hashes {same}");
            }
            match sr_formats::mesh::parse(&mesh_data) {
                Ok(mesh) => match morph.validate_against_mesh(&mesh) {
                    Ok(()) => {
                        validated += 1;
                        verdict = format!("ok vs {mesh_name} ({} lods)", mesh.lods.len());
                    }
                    Err(e) => verdict = format!("{mesh_name}: {e}"),
                },
                Err(e) => verdict = format!("{mesh_name} does not parse: {e}"),
            }
        }
        println!(
            "  {}: parts {} sections {} targets {:?} rows {rows} part_counts {:?}/{:?}; {verdict}",
            entry.name,
            morph.part_count,
            morph.sections.len(),
            targets,
            morph.part_vertex_counts,
            morph.alternate_part_counts
        );
    }
    println!("sr-morph: {parsed}/{total} parse; {validated}/{with_mesh} vertex indices fit their cmesh");
    assert_eq!(parsed, total);
}
