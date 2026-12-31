// SPDX-License-Identifier: Apache-2.0
//! Prints the tail section ranges of every chunk (analysis helper).
fn main() {
    let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES");
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let Ok(bytes) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&bytes) else { continue };
        let Ok((secs, _)) = sr_chunk::tail::walk(&bytes, &l) else { continue };
        for s in secs { println!("{} {} {} {} {}", entry.name, s.name, s.start, s.end, s.count); }
    }
}
