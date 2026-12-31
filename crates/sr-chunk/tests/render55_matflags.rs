// render55: TEXFLIP55 census of SR1 chunk material records (56 bytes) to find a two-sided flag.
use std::collections::BTreeMap;

#[test]
#[ignore]
fn render55_matflags() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("render55: no packs"); return };
    // key = (u16 at +12, u16 +14, u32 +16) -> (count, examples)
    let mut groups: BTreeMap<String, (usize, Vec<String>)> = BTreeMap::new();
    let mut raw = String::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&d) else { continue };
        for m in &l.materials {
            let r = sr_formats::bytes::Reader::new(&d);
            let w = |o: usize| r.peek_u32(m.at + o).unwrap_or(0);
            let names: Vec<String> = m.textures.iter().filter_map(|t| l.strings.get(t.1 as usize).cloned()).collect();
            let diff = names.first().cloned().unwrap_or_default();
            let key = format!("sh {:08x} w8 {:08x} w12 {:08x} w16 {:08x} w20 {:08x} w24 {:08x}", w(0), w(8), w(12), w(16), w(20), w(24));
            let e = groups.entry(format!("w12 {:08x} w16 {:08x}", w(12), w(16))).or_default();
            e.0 += 1;
            if e.1.len() < 12 && !e.1.contains(&diff) { e.1.push(diff.clone()); }
            raw += &format!("{} {} | {}\n", n, key, names.join(" "));
        }
    }
    let mut out = String::new();
    for (k, (c, ex)) in &groups { out += &format!("{k} x{c}: {}\n", ex.join(" ")); }
    let _ = std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/render55/matflags.txt"), &out);
    let _ = std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../out/render55/matflags_raw.txt"), &raw);
    eprintln!("render55 matflags: {} groups", groups.len());
}
