// SPDX-License-Identifier: Apache-2.0
//! tex18: census of bb-floatingdecal1 (599F1C05) materials over all city chunks:
//! texture -> (materials, submeshes, opacity values), and the texture order inside meshes
//! that hold several floating-decal submeshes (authoring order).
use std::collections::BTreeMap;
#[test]
fn tex18_fdecal() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).filter(|n| n.to_ascii_lowercase().starts_with("sr_chunk") && !n.contains("_al")).collect();
    let mut by_tex: BTreeMap<String, (usize, usize, BTreeMap<String, usize>)> = BTreeMap::new();
    let mut seqs: BTreeMap<String, usize> = BTreeMap::new();
    let mut street: BTreeMap<String, usize> = BTreeMap::new();
    for cn in &names {
        let Ok(d) = packs.read(cn) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let tname = |m: usize| ch.materials.get(m).and_then(|mat| mat.textures.iter().find(|(h, _)| *h == 0xC596A112 || *h == 0x69B48F91)).and_then(|(_, i)| ch.texture_name(*i)).unwrap_or("?").to_ascii_lowercase();
        for (mi, mat) in ch.materials.iter().enumerate() {
            if mat.shader == 0xD0814BD3 { *street.entry(format!("{} a{:?}", tname(mi), mat.textures.iter().map(|(h,_)| format!("{h:08X}")).collect::<Vec<_>>())).or_default() += 1; }
            if mat.shader != 0x599F1C05 { continue; }
            let op = mat.consts.iter().find(|(k, _)| *k == 0x671F2F0B).map_or("none".to_string(), |(_, v)| format!("{:.2}", v[0]));
            let e = by_tex.entry(tname(mi)).or_default();
            e.0 += 1;
            *e.2.entry(op).or_default() += 1;
        }
        for m in &ch.meshes {
            let fd: Vec<String> = m.submeshes.iter().filter(|s| ch.materials.get(s.material).is_some_and(|x| x.shader == 0x599F1C05)).map(|s| tname(s.material)).collect();
            for t in &fd { by_tex.entry(t.clone()).or_default().1 += 1; }
            if fd.len() > 1 { *seqs.entry(fd.join(" > ")).or_default() += 1; }
        }
    }
    for (t, (nm, ns, ops)) in &by_tex { println!("FD {t} mats {nm} subs {ns} opacity {ops:?}"); }
    let mut v: Vec<_> = seqs.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    for (s, n) in v.iter().take(60) { println!("SEQ {n} {s}"); }
    for (s, n) in &street { println!("STREET {n} {s}"); }
}
