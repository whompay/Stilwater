// SPDX-License-Identifier: Apache-2.0
//! tex17: census of materials whose textures match TEX17_PAT (default graf,tag,gang):
//! shader, slots, consts, and every submesh using them (chunk, mesh centre, sflags, uv ranges per set).
#[test]
fn tex17_graf() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let pats: Vec<String> = std::env::var("TEX17_PAT").unwrap_or_else(|_| "graf,tag,gang".into()).split(',').map(|s| s.to_ascii_lowercase()).collect();
    let names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).filter(|n| n.to_ascii_lowercase().starts_with("sr_chunk")).collect();
    let mut shown = 0usize;
    for cn in &names {
        let Ok(d) = packs.read(cn) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for (mi_, mat) in ch.materials.iter().enumerate() {
            let hit = mat.textures.iter().any(|(_, i)| ch.texture_name(*i).is_some_and(|n| { let n = n.to_ascii_lowercase(); pats.iter().any(|p| n.contains(p.as_str())) }));
            if !hit { continue; }
            let slots: Vec<String> = mat.textures.iter().map(|(h, i)| format!("{h:08X}={}", ch.texture_name(*i).unwrap_or("?"))).collect();
            let consts: Vec<String> = mat.consts.iter().map(|(h, v)| format!("{h:08X}={:.2},{:.2},{:.2},{:.2}", v[0], v[1], v[2], v[3])).collect();
            println!("MAT {cn} #{mi_} shader {:08X} diffuse {:?} [{}] consts [{}]", mat.shader, mat.diffuse.and_then(|i| ch.texture_name(i)), slots.join(" "), consts.join(" "));
            let mut n = 0;
            for (mesh_i, m) in ch.meshes.iter().enumerate() {
                for s in m.submeshes.iter().filter(|s| s.material == mi_) {
                    n += 1;
                    if n > 4 { continue; }
                    let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                    let rng = |uv: &Vec<[f32; 2]>| -> String {
                        if uv.is_empty() { return "-".into(); }
                        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                        for &i in idx { let u = uv[i as usize]; for k in 0..2 { lo[k] = lo[k].min(u[k]); hi[k] = hi[k].max(u[k]); } }
                        format!("{:.2},{:.2}..{:.2},{:.2}", lo[0], lo[1], hi[0], hi[1])
                    };
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for &i in idx { let p = m.positions[i as usize]; for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
                    let inst = &ch.instances[m.instance];
                    println!("  SUB mesh {mesh_i} inst {} iflags {:#x} sflags {:#x} tex {:?} tris {} pos {:.0},{:.0},{:.0}..{:.0},{:.0},{:.0} uv0 {} uv1 {} uv2 {}", m.instance, inst.flags, s.flags,
                        s.texture.and_then(|i| ch.texture_name(i)), idx.len() / 3, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2], rng(&m.uvs), rng(&m.uvs1), rng(&m.uvs2));
                }
            }
            println!("  total submeshes {n}");
            shown += 1;
        }
    }
    println!("materials {shown}");
}
