// SPDX-License-Identifier: Apache-2.0
//! vis170 (#257 graffiti 'doubled' on a stoop): find (mesh, graffiti decal texture) whose decal triangles lie on two or more
//! PARALLEL planes 0.8-6 m apart with the same decal UV range (= the same tag painted on both stoop side walls).
//! Such copies are authored in the retail chunk data (one mesh) -> drawn by retail too. Prints mesh name + plane centres.
const D1: u32 = 0xC596_A112;
const D2: u32 = 0x5C9F_F0A8;
fn slot(ch: &sr_chunk::Chunk, s: &sr_chunk::SubMesh, want: u32) -> Option<String> {
    let mt = ch.materials.get(s.material)?;
    let (_, i) = mt.textures.iter().find(|(sl, _)| *sl == want)?;
    let n = ch.texture_name(*i)?.to_ascii_lowercase();
    (!n.starts_with("missing")).then_some(n)
}
#[test]
fn vis170_graf() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let keys: Vec<String> = std::env::var("V170_KEYS").unwrap_or_else(|_| "graf,tag".into()).split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
    let (mut hits, mut groups) = (0usize, 0usize);
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") || n.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for m in &ch.meshes {
            let on = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone()).unwrap_or_default();
            // (tex, slot) -> planes: (normal, offset, uv min, uv max, centre sum, count)
            let mut planes: std::collections::BTreeMap<(String, u8), Vec<(glam::Vec3, f32, [f32; 2], [f32; 2], glam::Vec3, usize)>> = Default::default();
            for s in &m.submeshes {
                for (sl, want) in [(1u8, D1), (2u8, D2)] {
                    let Some(t) = slot(&ch, s, want) else { continue };
                    if !keys.iter().any(|k| t.contains(k.as_str())) { continue; }
                    let set = if sl == 1 { &m.uvs1 } else { &m.uvs2 };
                    let a = s.first_index as usize; let b = (a + s.index_count as usize).min(m.indices.len());
                    for tr in m.indices[a.min(b)..b].chunks_exact(3) {
                        let p: Vec<glam::Vec3> = tr.iter().map(|&i| glam::Vec3::from(m.positions[i as usize])).collect();
                        let nn = (p[1] - p[0]).cross(p[2] - p[0]);
                        if nn.length() < 1e-6 { continue; }
                        let nn = nn.normalize();
                        let c = (p[0] + p[1] + p[2]) / 3.0;
                        let off = nn.dot(c);
                        let v = planes.entry((t.clone(), sl)).or_default();
                        let k = v.iter().position(|q| q.0.dot(nn) > 0.98 && (q.1 - off).abs() < 0.05);
                        let k = k.unwrap_or_else(|| { v.push((nn, off, [f32::MAX; 2], [f32::MIN; 2], glam::Vec3::ZERO, 0)); v.len() - 1 });
                        let q = &mut v[k];
                        for &i in tr { if let Some(uv) = set.get(i as usize) { for j in 0..2 { q.2[j] = q.2[j].min(uv[j]); q.3[j] = q.3[j].max(uv[j]); } } }
                        q.4 += c; q.5 += 1;
                    }
                }
            }
            for ((t, sl), v) in &planes {
                groups += 1;
                for i in 0..v.len() { for j in i + 1..v.len() {
                    let (a, b) = (&v[i], &v[j]);
                    let ca = a.4 / a.5 as f32; let cb = b.4 / b.5 as f32;
                    let par = a.0.dot(b.0).abs() > 0.98; let gap = (a.1 - b.1 * a.0.dot(b.0).signum()).abs();
                    let uvs = (0..2).all(|k| (a.2[k] - b.2[k]).abs() < 0.05 && (a.3[k] - b.3[k]).abs() < 0.05);
                    let spread = (0..2).all(|k| a.3[k] - a.2[k] > 0.05); // collapsed UVs are not drawn (chunk.rs layer_uvs_vary)
                    if par && (0.8..6.0).contains(&gap) && uvs && spread && ca.distance(cb) < 8.0 {
                        hits += 1;
                        if hits <= 60 { println!("V170 TWIN {n} {on:?} {t} slot{sl} gap {gap:.2} m | A {:.1?} n {:.2?} ({} tris) | B {:.1?} n {:.2?} ({} tris) | uv {:.2?}..{:.2?}", ca, a.0, a.5, cb, b.0, b.5, a.2, a.3); }
                    }
                }}
            }
        }
    }
    println!("V170 total twin plane pairs {hits} (graffiti groups {groups})");
}
