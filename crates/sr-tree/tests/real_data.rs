// SPDX-License-Identifier: Apache-2.0
//! Real-data checks: every `.spt_xbox2` and every `.bbchunk_xbox2` in `$SR1_PACKFILES`.

use sr_formats::vpp::PackSet;

fn packs() -> Option<PackSet> {
    let dir = std::env::var("SR1_PACKFILES").ok()?;
    Some(PackSet::open_dir(dir).expect("open packfiles"))
}

#[test]
fn every_spt_parses() {
    let Some(packs) = packs() else {
        eprintln!("SR1_PACKFILES not set; skipping");
        return;
    };
    let (mut total, mut ok, mut meshes) = (0, 0, 0);
    for (archive, entry) in packs.by_extension("spt_xbox2") {
        total += 1;
        let data = archive.read(entry).expect("read spt");
        match sr_tree::parse(&data) {
            Ok(asset) if !asset.meshes.is_empty() => {
                ok += 1;
                meshes += asset.meshes.len();
            }
            Ok(_) => println!("  FAIL {}: no mesh streams", entry.name),
            Err(e) => println!("  FAIL {}: {e}", entry.name),
        }
    }
    // The trees live in preload_lower.vpp_xbox2, which may not be staged.
    println!("sr-tree: {ok}/{total} .spt_xbox2 parse ({meshes} mesh streams)");
    assert_eq!(ok, total);
}
