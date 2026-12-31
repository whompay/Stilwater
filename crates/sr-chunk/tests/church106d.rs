// SPDX-License-Identifier: Apache-2.0
//! s106: depth of every submesh near the CH_Int_Wall09 window plane along the wall normal
//! (SR1_ISSUES #2: is the metal sheet inst 3673 in front of or behind the stained glass?).
#[test]
fn church106_depth() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    // wall normal (engine xz) pointing into the nave, from the window submesh
    let n = glam::Vec3::new(0.44, 0.0, -0.90).normalize();
    let along = glam::Vec3::new(0.90, 0.0, 0.44);
    let o = glam::Vec3::new(743.6, 1.0, 83.9);
    for stem in ["sr_chunk02", "sr_chunk02_church"] {
        let Ok(d) = packs.read(&format!("{stem}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for m in &ch.meshes {
            for s in &m.submeshes {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                let (mut dmin, mut dmax, mut amin, mut amax, mut ymin, mut ymax) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                for &i in idx {
                    let p = glam::Vec3::from(m.positions[i as usize]) - o;
                    dmin = dmin.min(p.dot(n)); dmax = dmax.max(p.dot(n));
                    amin = amin.min(p.dot(along)); amax = amax.max(p.dot(along));
                    ymin = ymin.min(p.y + o.y); ymax = ymax.max(p.y + o.y);
                }
                // within 1.5 m of the plane, overlapping the 14 m window span, lower wall
                if dmax < -1.5 || dmin > 1.5 || amax < -7.5 || amin > 7.5 || ymin > 3.5 || ymax < -1.0 { continue; }
                let obj = ch.objects.iter().find(|ob| ob.instance == Some(m.instance)).map(|ob| ob.name.clone());
                println!("D {stem} inst {} {:?} iflags {:#x} tex {:?} sflags {:#x} depth {dmin:.3}..{dmax:.3} along {amin:.1}..{amax:.1} y {ymin:.1}..{ymax:.1} tris {}",
                    m.instance, obj, ch.instances[m.instance].flags, s.texture.and_then(|i| ch.texture_name(i)), s.flags, idx.len() / 3);
            }
        }
    }
}
