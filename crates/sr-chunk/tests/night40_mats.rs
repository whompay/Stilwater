// SPDX-License-Identifier: Apache-2.0
//! night40: census of glow/neon/window materials (texture name pattern) -> shader hash,
//! slots, constants, triangle count. Env NIGHT40_CHUNKS=sr_chunk06,... // night40
use std::collections::BTreeMap;

fn glowy(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    ["neon", "_gl.", "_ill", "glow", "_lt.", "_wo.", "lite", "_lit", "emis", "night"].iter().any(|p| n.contains(p))
}

#[test]
fn night40_mats() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let list = std::env::var("NIGHT40_CHUNKS").unwrap_or_else(|_| "sr_chunk06".into());
    let mut per_shader: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    for cn in list.split(',') {
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("no {cn}"); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let mut tris: BTreeMap<usize, usize> = BTreeMap::new();
        for m in &ch.meshes {
            for s in &m.submeshes {
                *tris.entry(s.material).or_default() += s.index_count as usize / 3;
            }
        }
        for (mi, m) in ch.materials.iter().enumerate() {
            let names: Vec<String> = m.textures.iter().map(|&(s, t)| format!("{s:08X}={}", ch.textures.get(t).map(|x| x.as_str()).unwrap_or("?"))).collect();
            let g = m.textures.iter().any(|&(_, t)| ch.textures.get(t).is_some_and(|x| glowy(x)));
            let e = per_shader.entry(m.shader).or_default();
            e.0 += 1;
            if g {
                e.1 += 1;
                let consts: Vec<String> = m.consts.iter().map(|(h, v)| format!("{h:08X}=[{:.2},{:.2},{:.2},{:.2}]", v[0], v[1], v[2], v[3])).collect();
                println!("NIGHT40MAT {cn} m{mi} sh={:08X} name={:08X} tris={} tex={} consts={}", m.shader, m.name_hash, tris.get(&mi).copied().unwrap_or(0), names.join(","), consts.join(","));
            }
        }
    }
    for (s, (n, g)) in &per_shader {
        println!("NIGHT40SH {s:08X} mats={n} glowy={g}");
    }
}
