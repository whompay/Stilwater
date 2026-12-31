// SPDX-License-Identifier: Apache-2.0
//! world14: decal-layer UV census (city chunks). Per triangle of every decal1/decal2 layer:
//! IN = uv bbox inside [-0.1,1.1] on that axis, OUT = fully outside [0,1] (parked),
//! SPAN = crosses beyond [-0.1,1.1] (needs wrap on that axis).
use std::collections::HashMap;
#[test]
fn decal_uv_census() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    // (slot, axis) -> [in, out, span]
    let mut tot: HashMap<(u32, usize), [u64; 3]> = HashMap::new();
    let mut per_tex: HashMap<String, [u64; 6]> = HashMap::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&d) else { continue };
        for m in &c.meshes {
            for s in &m.submeshes {
                let Some(mat) = c.materials.get(s.material) else { continue };
                for (slot, flag, uvs) in [(sr_chunk::SLOT_DECAL1, sr_chunk::SUBMESH_UV1, &m.uvs1), (sr_chunk::SLOT_DECAL2, sr_chunk::SUBMESH_UV2, &m.uvs2)] {
                    if s.flags & flag == 0 { continue; }
                    let Some(&(_, ti)) = mat.textures.iter().find(|t| t.0 == slot) else { continue };
                    let tn = c.texture_name(ti).unwrap_or("?").to_ascii_lowercase();
                    if tn.starts_with("missing") { continue; }
                    let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                    for tri in idx.chunks_exact(3) {
                        for ax in 0..2 {
                            let v: Vec<f32> = tri.iter().map(|&i| uvs[i as usize][ax]).collect();
                            let (lo, hi) = (v.iter().cloned().fold(f32::MAX, f32::min), v.iter().cloned().fold(f32::MIN, f32::max));
                            let k = if lo >= -0.1 && hi <= 1.1 { 0 } else if lo > 1.0 || hi < 0.0 { 1 } else { 2 };
                            tot.entry((slot, ax)).or_default()[k] += 1;
                            per_tex.entry(format!("{slot:08X} {tn}")).or_default()[ax * 3 + k] += 1;
                        }
                    }
                }
            }
        }
    }
    let mut keys: Vec<_> = tot.keys().cloned().collect();
    keys.sort();
    for k in keys { println!("TOT slot {:08X} axis {} in/out/span {:?}", k.0, if k.1 == 0 { "u" } else { "v" }, tot[&k]); }
    let mut v: Vec<_> = per_tex.into_iter().collect();
    v.sort_by(|a, b| (b.1.iter().sum::<u64>()).cmp(&a.1.iter().sum::<u64>()));
    for (t, c) in v.iter().take(60) { println!("TEX {t:40} u in/out/span {:?} v {:?}", &c[0..3], &c[3..6]); }
}
