// SPDX-License-Identifier: Apache-2.0
//! s106: SR1_ISSUES #2 church black panels. Lists large flat submeshes (window-sized
//! panels) of sr_chunk02_church / sr_chunk02 near the church with material + slots.
//! Env CH106_CHUNKS=a,b (default sr_chunk02_church,sr_chunk02).
use glam::Vec3;

#[test]
fn church106_panels() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let names = std::env::var("CH106_CHUNKS").unwrap_or_else(|_| "sr_chunk02_church,sr_chunk02".into());
    for stem in names.split(',') {
        let n = format!("{stem}.bbchunk_xbox2");
        let Ok(d) = packs.read(&n) else { println!("no {n}"); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { println!("parse fail {n}"); continue };
        println!("== {n} bounds {:?}..{:?} meshes {} mats {}", ch.bounds_min, ch.bounds_max, ch.meshes.len(), ch.materials.len());
        for (mi, m) in ch.meshes.iter().enumerate() {
            // church interior box (engine space): x 740..790, z 50..100
            let c = (Vec3::from(m.bounds_min) + Vec3::from(m.bounds_max)) * 0.5;
            if !(735.0..795.0).contains(&c.x) || !(45.0..105.0).contains(&c.z) {
                continue;
            }
            for (si, s) in m.submeshes.iter().enumerate() {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                let mut area = 0.0f32;
                let mut nsum = Vec3::ZERO;
                for t in idx.chunks_exact(3) {
                    let a = Vec3::from(m.positions[t[0] as usize]);
                    let b = Vec3::from(m.positions[t[1] as usize]);
                    let cc = Vec3::from(m.positions[t[2] as usize]);
                    for p in [a, b, cc] {
                        lo = lo.min(p);
                        hi = hi.max(p);
                    }
                    let cr = (b - a).cross(cc - a);
                    area += cr.length() * 0.5;
                    nsum += cr;
                }
                let ext = hi - lo;
                let thin = ext.min_element();
                let planar = if area > 0.0 { nsum.length() * 0.5 / area } else { 0.0 };
                let nn = nsum.normalize_or_zero();
                let _ = thin;
                if area < 3.0 || planar < 0.95 || nn.y.abs() > 0.3 || hi.y < 1.0 {
                    continue;
                }
                let mat = &ch.materials[s.material];
                let slots: Vec<String> = mat.textures.iter().map(|(h, i)| format!("{h:08X}={}", ch.texture_name(*i).unwrap_or("?"))).collect();
                let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
                let inst = ch.instances.get(m.instance);
                println!(
                    "PANEL n {:.2},{:.2} mesh {mi} sub {si} inst {} iflags {:#x} obj {:?} tris {} area {area:.1} ext {:.1},{:.1},{:.1} lo {:.1},{:.1},{:.1} mat {} shader {:08X} sflags {:#x} diffuse {:?} consts {} [{}]",
                    nn.x, nn.z,
                    m.instance,
                    inst.map(|i| i.flags).unwrap_or(0),
                    obj,
                    idx.len() / 3,
                    ext.x, ext.y, ext.z, lo.x, lo.y, lo.z,
                    s.material,
                    mat.shader,
                    s.flags,
                    s.texture.and_then(|i| ch.texture_name(i)),
                    mat.consts.len(),
                    slots.join(" ")
                );
            }
        }
    }
}
