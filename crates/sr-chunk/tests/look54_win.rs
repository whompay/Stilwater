// SPDX-License-Identifier: Apache-2.0
//! look54: census of retail tod-window materials (bb-tod-window1/2: lit windows / neon) over
//! every city chunk: slots, Night_Additive_Color / Self_Illumination consts, triangle counts. // look54
use std::collections::BTreeMap;

const WIN: [u32; 2] = [0x7B64_25DF, 0x7922_9B86];

#[test]
fn look54_win() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
    names.sort();
    names.dedup();
    let (mut mats, mut tris_all, mut chunks) = (0usize, 0usize, 0usize);
    let mut consts_seen: BTreeMap<u32, usize> = BTreeMap::new();
    let mut slots_seen: BTreeMap<u32, usize> = BTreeMap::new();
    let mut printed = 0;
    for cn in &names {
        let Ok(d) = packs.read(cn) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let mut tris: BTreeMap<usize, usize> = BTreeMap::new();
        for m in &ch.meshes {
            for s in &m.submeshes {
                *tris.entry(s.material).or_default() += s.index_count as usize / 3;
            }
        }
        let mut here = 0;
        for (mi, m) in ch.materials.iter().enumerate() {
            if !WIN.contains(&m.shader) { continue; }
            mats += 1; here += 1;
            tris_all += tris.get(&mi).copied().unwrap_or(0);
            for (h, _) in &m.consts { *consts_seen.entry(*h).or_default() += 1; }
            for (s, _) in &m.textures { *slots_seen.entry(*s).or_default() += 1; }
            if printed < 40 {
                printed += 1;
                let tex: Vec<String> = m.textures.iter().map(|&(s, t)| format!("{s:08X}={}", ch.textures.get(t).map(|x| x.as_str()).unwrap_or("?"))).collect();
                let consts: Vec<String> = m.consts.iter().map(|(h, v)| format!("{h:08X}=[{:.3},{:.3},{:.3},{:.3}]", v[0], v[1], v[2], v[3])).collect();
                println!("LOOK54WIN {cn} m{mi} sh={:08X} tris={} tex={} consts={}", m.shader, tris.get(&mi).copied().unwrap_or(0), tex.join(","), consts.join(","));
            }
        }
        if here > 0 { chunks += 1; }
    }
    println!("LOOK54WIN TOTAL chunks_with={chunks}/{} mats={mats} tris={tris_all}", names.len());
    println!("LOOK54WIN consts {:?}", consts_seen.iter().map(|(k, v)| format!("{k:08X}:{v}")).collect::<Vec<_>>());
    println!("LOOK54WIN slots {:?}", slots_seen.iter().map(|(k, v)| format!("{k:08X}:{v}")).collect::<Vec<_>>());
}
