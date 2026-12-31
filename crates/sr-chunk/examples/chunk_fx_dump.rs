// SPDX-License-Identifier: Apache-2.0
//! Effect-shader (0x3A094298) draws (WATER=1: water draws) by texture: world AABB, area, share of
//! upward-facing area, and the static-object names of the instances using them.
//! usage: chunk_fx_dump [name-substr] [texture-substr]

use std::collections::BTreeMap;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let filter = a.get(1).cloned().unwrap_or_else(|| "sr_chunk".into());
    let tfilter = a.get(2).cloned().unwrap_or_default().to_ascii_lowercase();
    let packs = sr_formats::vpp::PackSet::open_default().expect("open $SR1_PACKFILES");
    let mut files: Vec<_> =
        packs.by_extension("bbchunk_xbox2").filter(|(_, e)| e.name.to_ascii_lowercase().contains(&filter)).collect();
    files.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (archive, entry) in files {
        let Ok(data) = archive.read(entry) else { continue };
        let Ok(c) = sr_chunk::parse(&data) else { continue };
        // texture -> (area, up area, min, max, instance names)
        let mut acc: BTreeMap<String, (f32, f32, [f32; 3], [f32; 3], BTreeMap<String, usize>)> = BTreeMap::new();
        let names: BTreeMap<usize, &str> =
            c.objects.iter().filter_map(|o| o.instance.map(|i| (i, o.name.as_str()))).collect();
        for m in &c.meshes {
            let want = if std::env::var("WATER").is_ok() { sr_chunk::SUBMESH_WATER } else { sr_chunk::SUBMESH_FX };
            for s in m.submeshes.iter().filter(|s| s.flags & want != 0) {
                let t = s.texture.map_or("-".to_string(), |t| c.textures[t].to_ascii_lowercase());
                if !t.contains(&tfilter) {
                    continue;
                }
                let e = acc.entry(t).or_insert((0.0, 0.0, [f32::MAX; 3], [f32::MIN; 3], BTreeMap::new()));
                *e.4.entry(names.get(&m.instance).copied().unwrap_or("?").to_string()).or_default() += 1;
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                for tri in idx.chunks_exact(3) {
                    let p = |i: u32| glam::Vec3::from(m.positions[i as usize]);
                    let n = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0]));
                    let area = n.length() * 0.5;
                    e.0 += area;
                    if n.normalize_or_zero().y.abs() > 0.9 {
                        e.1 += area;
                    }
                    for &i in tri {
                        for k in 0..3 {
                            e.2[k] = e.2[k].min(m.positions[i as usize][k]);
                            e.3[k] = e.3[k].max(m.positions[i as usize][k]);
                        }
                    }
                }
            }
        }
        for (t, (area, up, lo, hi, inst)) in acc {
            let inst: Vec<String> = inst.iter().take(5).map(|(k, v)| format!("{k}x{v}")).collect();
            println!(
                "{} {t}: {area:.0} m2 ({:.0}% horizontal) y {:.1}..{:.1} x {:.0}..{:.0} z {:.0}..{:.0}  {}",
                entry.name, 100.0 * up / area.max(1e-6), lo[1], hi[1], lo[0], hi[0], lo[2], hi[2], inst.join(" ")
            );
        }
    }
}
