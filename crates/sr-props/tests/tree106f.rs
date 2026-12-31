// SPDX-License-Identifier: Apache-2.0
//! s106: city census of tree placement flags (SR1 #7: the church-yard black_gum_1 has flags 0x2).
use std::collections::BTreeMap;
#[test]
fn tree106_flags() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut by: BTreeMap<u32, usize> = BTreeMap::new();
    let mut scales: BTreeMap<u32, Vec<f32>> = BTreeMap::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let Ok(d) = archive.read(entry) else { continue };
        for p in sr_props::tree_placements(&d).unwrap_or_default() {
            *by.entry(p.flags).or_default() += 1;
            scales.entry(p.flags).or_default().push(p.transform.matrix.x_axis.truncate().length());
            if p.flags & 0x2 != 0 {
                let w = p.transform.matrix.w_axis;
                if (w.x - 734.0).abs() < 60.0 && (w.z - 98.0).abs() < 60.0 {
                    println!("F2 {} {:08X} pos {:.1},{:.1},{:.1}", entry.name, p.tree, w.x, w.y, w.z);
                }
            }
        }
    }
    for (f, n) in &by {
        let mut s = scales[f].clone();
        s.sort_by(|a, b| a.total_cmp(b));
        println!("FLAGS {f:#x} n {n} scale median {:.1} min {:.1} max {:.1}", s[s.len() / 2], s[0], s[s.len() - 1]);
    }
}
