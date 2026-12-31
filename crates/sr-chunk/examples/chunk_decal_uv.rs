// SPDX-License-Identifier: Apache-2.0
//! Which UV set does each decal slot use? For every batch of a material with decal
//! slots, measures the spread (std dev) of UV0..UV2 and how often a UV set is
//! constant, split by which decal slots hold a real texture (not `missing-alpha`).
//!
//! usage: chunk_decal_uv [name-substr]

use std::collections::BTreeMap;

fn main() {
    let filter = std::env::args().nth(1).unwrap_or_else(|| "sr_chunk0".into());
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    // key (shader, decal1 real, decal2 real, uv_sets) -> (batches, [constant count; 3], [spread sum; 3], [in01 count;3])
    let mut acc: BTreeMap<(u32, bool, bool, u16), (usize, [usize; 3], [f64; 3], [usize; 3])> = BTreeMap::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        if !entry.name.to_ascii_lowercase().contains(&filter) {
            continue;
        }
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        let Ok(locals) = sr_chunk::local_meshes(&data, &l) else { continue };
        let Ok(c) = sr_chunk::build(&data, &l, &locals) else { continue };
        for lm in &locals {
            for &(first, count, mat) in &lm.batches {
                let Some(m) = c.materials.get(mat) else { continue };
                let real = |slot: u32| {
                    m.textures.iter().any(|&(s, t)| s == slot && !c.textures[t].to_ascii_lowercase().starts_with("missing"))
                };
                let has = |slot: u32| m.textures.iter().any(|&(s, _)| s == slot);
                if !has(sr_chunk::SLOT_DECAL1) && !has(sr_chunk::SLOT_DECAL2) {
                    continue;
                }
                let key = (m.shader, real(sr_chunk::SLOT_DECAL1), real(sr_chunk::SLOT_DECAL2), lm.uv_sets);
                let e = acc.entry(key).or_default();
                e.0 += 1;
                let idx = &lm.indices[first as usize..(first + count) as usize];
                for (k, uvs) in [&lm.uvs, &lm.uvs1, &lm.uvs2].iter().enumerate() {
                    let n = idx.len().max(1) as f64;
                    let (mut su, mut sv, mut su2, mut sv2) = (0.0, 0.0, 0.0, 0.0);
                    let mut in01 = true;
                    for &i in idx {
                        let [u, v] = uvs[i as usize];
                        let (u, v) = (u as f64, v as f64);
                        su += u;
                        sv += v;
                        su2 += u * u;
                        sv2 += v * v;
                        in01 &= (-0.01..=1.01).contains(&u) && (-0.01..=1.01).contains(&v);
                    }
                    let spread = ((su2 / n - (su / n).powi(2)).max(0.0) + (sv2 / n - (sv / n).powi(2)).max(0.0)).sqrt();
                    e.2[k] += spread;
                    e.1[k] += (spread < 1e-4) as usize;
                    e.3[k] += in01 as usize;
                }
            }
        }
    }
    for ((shader, d1, d2, sets), (n, constant, spread, in01)) in acc {
        if n < 20 {
            continue;
        }
        let avg: Vec<String> = spread.iter().map(|s| format!("{:.2}", s / n as f64)).collect();
        println!(
            "{shader:08x} decal1 {d1:5} decal2 {d2:5} sets {sets}: {n:5} batches  constant {constant:?}  spread [{}]  in0..1 {in01:?}",
            avg.join(" ")
        );
    }
}
