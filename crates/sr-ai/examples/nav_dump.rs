// SPDX-License-Identifier: Apache-2.0
//! Dumps every chunk's raw nav908 section (+ a small header) for offline analysis.
//! Usage: cargo run -p sr-ai --example nav_dump -- <out_dir>
fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| "nav_dump".into());
    std::fs::create_dir_all(&out).ok();
    let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES");
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let Ok(bytes) = archive.read(entry) else { continue };
        let Ok(nav) = sr_ai::parse_chunk_nav(&bytes) else { continue };
        let c = nav.counts;
        let mut hdr = format!("{} {} {} {} {} {} {} {}", entry.name, c.records_28, c.records_24, c.auxiliary_28, c.records_u32, c.records_12, c.records_8, c.byte_pool);
        if let Ok(ch) = sr_chunk::parse(&bytes) { hdr += &format!(" {} {} {} {} {} {}", ch.bounds_min[0], ch.bounds_min[1], ch.bounds_min[2], ch.bounds_max[0], ch.bounds_max[1], ch.bounds_max[2]); }
        std::fs::write(format!("{out}/{}.nav", entry.name), &nav.raw).ok();
        println!("{hdr}");
    }
}
