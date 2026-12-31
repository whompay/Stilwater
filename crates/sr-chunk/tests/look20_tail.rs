// SPDX-License-Identifier: Apache-2.0
//! look20: dump the first records of each fixed-size tail section of sr_chunk02 as BE floats (light record hunt).
#[test]
fn look20_tail_dump() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if n != "sr_chunk02.bbchunk_xbox2" { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&d) else { continue };
        let Ok((secs, end)) = sr_chunk::tail::walk(&d, &l) else { println!("tail fail"); continue };
        println!("END {end} len {}", d.len());
        for s in &secs {
            println!("SEC {} start {} end {} count {} bytes {}", s.name, s.start, s.end, s.count, s.end - s.start);
            let sz: usize = s.name.strip_prefix("rec").and_then(|x| x.split('_').next()).and_then(|x| x.parse().ok()).unwrap_or(0);
            if sz == 0 || s.count <= 0 { continue; }
            let base = s.end.saturating_sub(sz * s.count as usize);
            for k in 0..(s.count as usize).min(4) {
                let o = base + k * sz;
                let f: Vec<String> = (0..sz / 4).map(|i| { let b = &d[o + 4 * i..o + 4 * i + 4]; let v = f32::from_be_bytes([b[0], b[1], b[2], b[3]]); let u = u32::from_be_bytes([b[0], b[1], b[2], b[3]]); if v.is_finite() && v.abs() > 1e-4 && v.abs() < 1e5 { format!("{v:.3}") } else { format!("#{u:x}") } }).collect();
                println!("  R{k} {}", f.join(" "));
            }
        }
        break;
    }
}
