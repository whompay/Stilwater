// SPDX-License-Identifier: Apache-2.0
//! s106: vertex normals vs face normals of the church window metal sheets (SR1_ISSUES #2).
#[test]
fn church106_normals() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    for (stem, insts) in [("sr_chunk02", vec![3673usize, 3683, 3743]), ("sr_chunk02_church", vec![25usize, 230, 232])] {
        let Ok(d) = packs.read(&format!("{stem}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for m in ch.meshes.iter().filter(|m| insts.contains(&m.instance)) {
            for s in &m.submeshes {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                let (mut agree, mut against) = (0, 0);
                let mut vn = glam::Vec3::ZERO;
                for t in idx.chunks_exact(3) {
                    let p = |k: usize| glam::Vec3::from(m.positions[t[k] as usize]);
                    let f = (p(1) - p(0)).cross(p(2) - p(0)).normalize_or_zero();
                    for k in 0..3 {
                        let n = glam::Vec3::from(m.normals[t[k] as usize]);
                        vn += n;
                        if n.dot(f) > 0.0 { agree += 1 } else { against += 1 }
                    }
                }
                let vn = vn.normalize_or_zero();
                println!("NRM {stem} inst {} tex {:?} uv0 {:?} vnorm {:.2},{:.2},{:.2} agree {agree} against {against}",
                    m.instance, s.texture.and_then(|i| ch.texture_name(i)),
                    idx.iter().take(3).map(|&i| m.uvs[i as usize]).collect::<Vec<_>>(), vn.x, vn.y, vn.z);
            }
        }
    }
}
