// SPDX-License-Identifier: Apache-2.0
//! Per batch of one shader: texture names by slot and the min/max of UV0..UV2.
//! usage: chunk_uv_ranges <shader hex> [name-substr] [max batches]

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let shader = u32::from_str_radix(a.get(1).map_or("c6ef4efd", |s| s.trim_start_matches("0x")), 16).unwrap_or(0);
    let filter = a.get(2).cloned().unwrap_or_else(|| "sr_chunk0".into());
    let max: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(20);
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut shown = 0;
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        if !entry.name.to_ascii_lowercase().contains(&filter) || shown >= max {
            continue;
        }
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        let Ok(locals) = sr_chunk::local_meshes(&data, &l) else { continue };
        let Ok(c) = sr_chunk::build(&data, &l, &locals) else { continue };
        for lm in &locals {
            for &(first, count, mat) in &lm.batches {
                let Some(m) = c.materials.get(mat) else { continue };
                if m.shader != shader || shown >= max {
                    continue;
                }
                shown += 1;
                let refs: Vec<String> = m.textures.iter().map(|(s, t)| format!("{s:08x}={}", c.textures[*t])).collect();
                println!("{} mat {mat} sets {} tris {}: {}", entry.name, lm.uv_sets, count / 3, refs.join(" "));
                let idx = &lm.indices[first as usize..(first + count) as usize];
                for (k, uvs) in [&lm.uvs, &lm.uvs1, &lm.uvs2].iter().enumerate() {
                    let mut lo = [f32::MAX; 2];
                    let mut hi = [f32::MIN; 2];
                    for &i in idx {
                        let u = uvs[i as usize];
                        for c in 0..2 {
                            lo[c] = lo[c].min(u[c]);
                            hi[c] = hi[c].max(u[c]);
                        }
                    }
                    let sample: Vec<String> = idx.iter().take(4).map(|&i| format!("{:.3},{:.3}", uvs[i as usize][0], uvs[i as usize][1])).collect();
                    println!("    uv{k}: u {:.3}..{:.3} v {:.3}..{:.3}   e.g. {}", lo[0], hi[0], lo[1], hi[1], sample.join(" "));
                }
                let p = &lm.positions;
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for &i in idx {
                    for c in 0..3 {
                        lo[c] = lo[c].min(p[i as usize][c]);
                        hi[c] = hi[c].max(p[i as usize][c]);
                    }
                }
                println!("    local extent {:.1} x {:.1} x {:.1}", hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]);
            }
        }
    }
}
