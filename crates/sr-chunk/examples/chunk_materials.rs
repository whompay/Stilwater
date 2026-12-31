// SPDX-License-Identifier: Apache-2.0
//! Material survey over the chunks in `$SR1_PACKFILES`: per shader hash, the
//! triangle count and area, the UV-set counts of the vertices it is drawn with,
//! its texture slots (with sample names), and for every extra UV set whether it
//! differs from UV0.
//!
//! usage: chunk_materials [name-substr] [--shader <hex>]  (default substr "sr_chunk")

use std::collections::BTreeMap;

#[derive(Default)]
struct Stat {
    tris: usize,
    area: f64,
    mats: usize,
    uv_sets: BTreeMap<u16, usize>,
    slots: BTreeMap<u32, (usize, BTreeMap<String, usize>)>,
    uv1_differs: usize,
    uv2_differs: usize,
    uv_range: [[f32; 2]; 3],
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let opt = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let only = opt("--shader").and_then(|h| u32::from_str_radix(h.trim_start_matches("0x"), 16).ok());
    let filter = args
        .iter()
        .enumerate()
        .skip(1)
        .find(|(i, a)| !a.starts_with("--") && !args[i - 1].starts_with("--"))
        .map(|(_, a)| a.to_ascii_lowercase())
        .unwrap_or_else(|| "sr_chunk".into());
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut stats: BTreeMap<u32, Stat> = BTreeMap::new();
    let mut files: Vec<_> =
        packs.by_extension("bbchunk_xbox2").filter(|(_, e)| e.name.to_ascii_lowercase().contains(&filter)).collect();
    files.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (archive, entry) in files {
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        let Ok(locals) = sr_chunk::local_meshes(&data, &l) else { continue };
        let Ok(c) = sr_chunk::build(&data, &l, &locals) else { continue };
        for m in &c.materials {
            if only.is_some_and(|o| o != m.shader) {
                continue;
            }
            let st = stats.entry(m.shader).or_default();
            st.mats += 1;
            for &(slot, ti) in &m.textures {
                let e = st.slots.entry(slot).or_default();
                e.0 += 1;
                *e.1.entry(c.textures[ti].to_ascii_lowercase()).or_default() += 1;
            }
        }
        for lm in &locals {
            for &(first, count, mat) in &lm.batches {
                let Some(m) = c.materials.get(mat) else { continue };
                if only.is_some_and(|o| o != m.shader) {
                    continue;
                }
                let st = stats.entry(m.shader).or_default();
                st.tris += count as usize / 3;
                *st.uv_sets.entry(lm.uv_sets).or_default() += count as usize / 3;
                let idx = &lm.indices[first as usize..(first + count) as usize];
                for t in idx.chunks_exact(3) {
                    let p = |i: u32| glam::Vec3::from(lm.positions[i as usize]);
                    st.area += ((p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0])).length() * 0.5) as f64;
                    for &i in t {
                        let i = i as usize;
                        let (u0, u1, u2) = (lm.uvs[i], lm.uvs1[i], lm.uvs2[i]);
                        st.uv1_differs += (u1 != u0) as usize;
                        st.uv2_differs += (u2 != u0 && u2 != [0.0; 2]) as usize;
                        for (k, u) in [u0, u1, u2].iter().enumerate() {
                            st.uv_range[k][0] = st.uv_range[k][0].max(u[0].abs());
                            st.uv_range[k][1] = st.uv_range[k][1].max(u[1].abs());
                        }
                    }
                }
            }
        }
    }
    let mut v: Vec<_> = stats.into_iter().collect();
    v.sort_by(|a, b| b.1.area.partial_cmp(&a.1.area).unwrap());
    for (shader, st) in v {
        println!(
            "shader {shader:08x}: {} materials, {} tris, {:.0} m2, uv sets {:?}, uv1!=uv0 {} uv2!=uv0 {} verts, |uv|max {:?}",
            st.mats, st.tris, st.area, st.uv_sets, st.uv1_differs, st.uv2_differs, st.uv_range
        );
        for (slot, (n, names)) in &st.slots {
            let mut names: Vec<_> = names.iter().collect();
            names.sort_by(|a, b| b.1.cmp(a.1));
            let sample: Vec<String> = names.iter().take(6).map(|(k, c)| format!("{k}x{c}")).collect();
            println!("    slot {slot:08x}: {n} refs, {} names: {}", names.len(), sample.join(" "));
        }
    }
}
