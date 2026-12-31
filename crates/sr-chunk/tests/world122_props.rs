// SPDX-License-Identifier: Apache-2.0
//! world122 (#91/#92/#106): find the newspaper boxes / church fridge box and dump their materials:
//! every texture slot, shader, consts, per-submesh UV0/UV1 range, instance flags + duplicates (same bbox).
//! W122_KEYS = comma list of lowercase substrings matched against object name or texture names.
//! W122_NEAR = x,z,r (engine space) dumps every mesh there too. W122_CHUNKS = optional chunk name filter.
fn rng(u: &[[f32; 2]], idx: &[u32]) -> String {
    let (mut a, mut b) = ([f32::MAX; 2], [f32::MIN; 2]);
    for &i in idx { if let Some(v) = u.get(i as usize) { for k in 0..2 { a[k] = a[k].min(v[k]); b[k] = b[k].max(v[k]); } } }
    if a[0] == f32::MAX { "none".into() } else { format!("{:.2?}..{:.2?}", a, b) }
}
#[test]
fn world122_props() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let keys: Vec<String> = std::env::var("W122_KEYS").unwrap_or_else(|_| "news,scorch,chron,vend,fridge".into()).split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
    let near: Vec<f32> = std::env::var("W122_NEAR").unwrap_or_default().split(',').filter_map(|t| t.trim().parse().ok()).collect();
    let only = std::env::var("W122_CHUNKS").unwrap_or_default().to_ascii_lowercase();
    let mut shown = 0;
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") { continue; }
        if !only.is_empty() && !only.split(',').any(|o| n.trim_end_matches(".bbchunk_xbox2") == o) { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for (mi, m) in ch.meshes.iter().enumerate() {
            let c = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance));
            let oname = obj.map(|o| o.name.to_ascii_lowercase()).unwrap_or_default();
            let texs: Vec<String> = m.submeshes.iter().flat_map(|s| ch.materials.get(s.material).map(|mt| mt.textures.iter().filter_map(|(_, i)| ch.texture_name(*i)).map(|t| t.to_ascii_lowercase()).collect::<Vec<_>>()).unwrap_or_default()).collect();
            let hit_key = keys.iter().any(|k| !k.is_empty() && (oname.contains(k.as_str()) || texs.iter().any(|t| t.contains(k.as_str()))));
            let hit_near = near.len() >= 3 && (c[0] - near[0]).abs() <= near[2] && (c[1] - near[1]).abs() <= near[2];
            if !hit_key && !hit_near { continue; }
            shown += 1;
            if shown > 400 { continue; }
            let inst = ch.instances.get(m.instance);
            let twins = ch.meshes.iter().enumerate().filter(|(j, o)| *j != mi && (0..3).all(|k| (o.bounds_min[k] - m.bounds_min[k]).abs() < 0.05 && (o.bounds_max[k] - m.bounds_max[k]).abs() < 0.05)).map(|(j, _)| j).collect::<Vec<_>>();
            println!("W122 {n} mesh {mi} inst {} iflags {:#x} obj {:?} type {:?} box {:.2?}..{:.2?} tris {} verts {} twins {:?}",
                m.instance, inst.map_or(0, |i| i.flags), obj.map(|o| o.name.as_str()), obj.and_then(|o| o.lo_type.as_deref()), m.bounds_min, m.bounds_max, m.indices.len() / 3, m.positions.len(), twins);
            for (si, s) in m.submeshes.iter().enumerate() {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                let mt = ch.materials.get(s.material);
                let slots: Vec<String> = mt.map(|mt| mt.textures.iter().map(|(sl, i)| format!("{sl:08X}={}", ch.texture_name(*i).unwrap_or("?"))).collect()).unwrap_or_default();
                let consts: Vec<String> = mt.map(|mt| mt.consts.iter().map(|(k, v)| format!("{k:08X}={v:.2?}")).collect()).unwrap_or_default();
                println!("W122   sub {si} mat {} shader {:08X} flags {:#x} tris {} tex {:?} uv0 {} uv1 {} uv2 {} slots [{}] consts [{}]",
                    s.material, mt.map_or(0, |m| m.shader), s.flags, s.index_count / 3, s.texture.and_then(|t| ch.texture_name(t)), rng(&m.uvs, idx), rng(&m.uvs1, idx), rng(&m.uvs2, idx), slots.join(" "), consts.join(" "));
            }
        }
    }
    println!("W122 total {shown}");
}
