// SPDX-License-Identifier: Apache-2.0
//! tex17: print vertices (pos, normal, uv0/1/2) of meshes TEX17_MESH=chunk:mesh,chunk:mesh.
#[test]
fn tex17_mesh() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let list = std::env::var("TEX17_MESH").unwrap_or_else(|_| "sr_chunk07:3849,sr_chunk08:1524".into());
    for item in list.split(',') {
        let Some((cn, mi)) = item.split_once(':') else { continue };
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let Some(m) = mi.parse::<usize>().ok().and_then(|i| ch.meshes.get(i)) else { continue };
        println!("MESH {item} verts {} subs {}", m.positions.len(), m.submeshes.len());
        for s in &m.submeshes {
            println!(" SUB mat {} shader {:08X} first {} count {}", s.material, ch.materials[s.material].shader, s.first_index, s.index_count);
            for t in m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize].chunks(3) { println!("  TRI {:?}", t); }
        }
        for i in 0..m.positions.len().min(40) {
            let g = |v: &Vec<[f32; 2]>| v.get(i).copied().unwrap_or([f32::NAN; 2]);
            println!("  V{i} p {:?} n {:?} uv0 {:?} uv1 {:?} uv2 {:?}", m.positions[i], m.normals.get(i), g(&m.uvs), g(&m.uvs1), g(&m.uvs2));
        }
    }
}
