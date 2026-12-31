// SPDX-License-Identifier: Apache-2.0
//! world128 (#54 / #47 / #17): meshes of W128_CHUNKS near W128_NEAR=x,z,r (engine space), optional W128_TEX=substr filter on
//! texture names: instance flags, object, bbox, per submesh texture + material (shader, all texture slots, consts).
#[test]
fn world128_mat() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let list = std::env::var("W128_CHUNKS").unwrap_or_else(|_| "sr_chunk02_gunshop".into());
    let near: Vec<f32> = std::env::var("W128_NEAR").unwrap_or_default().split(',').filter_map(|t| t.trim().parse().ok()).collect();
    let filt = std::env::var("W128_TEX").unwrap_or_default().to_ascii_lowercase();
    for cn in list.split(',') {
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("W128 {cn}: not found"); continue };
        let ch = sr_chunk::parse(&d).unwrap();
        /* phys131c (#47): W131_OBJ=substr lists matching static objects (flags, instance + its flags, lo_type, bounds) */
        if let Ok(f) = std::env::var("W131_OBJ") {
            for o in ch.objects.iter().filter(|o| o.name.to_ascii_lowercase().contains(&f.to_ascii_lowercase())) {
                println!("W131O {cn} '{}' oflags {:#x} inst {:?} iflags {:#x} lo {:?} box {:.2?}..{:.2?}", o.name, o.flags, o.instance, o.instance.and_then(|i| ch.instances.get(i)).map_or(0, |i| i.flags), o.lo_type, o.bounds_min, o.bounds_max);
            }
            continue;
        }
        for (k, m) in ch.meshes.iter().enumerate() {
            let c = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
            /* world129: W128_CONTAIN=x,y,z,pad keeps meshes whose bbox contains the point (instead of the centre test) */
            let cont: Vec<f32> = std::env::var("W128_CONTAIN").unwrap_or_default().split(',').filter_map(|t| t.trim().parse().ok()).collect();
            if cont.len() >= 4 { if (0..3).any(|k| cont[k] < m.bounds_min[k] - cont[3] || cont[k] > m.bounds_max[k] + cont[3]) { continue; } }
            else if near.len() >= 3 && ((c[0] - near[0]).abs() > near[2] || (c[1] - near[1]).abs() > near[2]) { continue; }
            /* phys131c (#47): W128_TRIBOX=x0,x1,y0,y1,z0,z1 lists per submesh the tris whose centroid lies in the box */
            let tb: Vec<f32> = std::env::var("W128_TRIBOX").unwrap_or_default().split(',').filter_map(|t| t.trim().parse().ok()).collect();
            if tb.len() >= 6 {
                for s in &m.submeshes {
                    let a = s.first_index as usize; let b = (a + s.index_count as usize).min(m.indices.len());
                    let mut c = 0; let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for t in m.indices[a..b].chunks_exact(3) { let p: Vec<[f32; 3]> = t.iter().map(|&q| m.positions[q as usize]).collect();
                        let cc = [(p[0][0] + p[1][0] + p[2][0]) / 3.0, (p[0][1] + p[1][1] + p[2][1]) / 3.0, (p[0][2] + p[1][2] + p[2][2]) / 3.0];
                        if cc[0] >= tb[0] && cc[0] <= tb[1] && cc[1] >= tb[2] && cc[1] <= tb[3] && cc[2] >= tb[4] && cc[2] <= tb[5] { c += 1; for v in &p { for j in 0..3 { lo[j] = lo[j].min(v[j]); hi[j] = hi[j].max(v[j]); } } } }
                    if c > 0 { let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
                        println!("W131T {cn} mesh {k} inst {} iflags {:#x} obj {:?} sub {} sflags {:#x} tris_in {c} box {:.2?}..{:.2?}", m.instance, ch.instances.get(m.instance).map_or(0, |i| i.flags), obj,
                            s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-"), s.flags, lo, hi); }
                }
                continue;
            }
            let names: Vec<String> = m.submeshes.iter().map(|s| s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-").to_string()).collect();
            if !filt.is_empty() && !names.iter().any(|n| filt.split('|').any(|f| n.to_ascii_lowercase().contains(f))) { continue; }
            let inst = ch.instances.get(m.instance);
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance));
            println!("W128 {cn} mesh {k} inst {} iflags {:#x} obj {:?} box {:.2?}..{:.2?} tris {}", m.instance, inst.map_or(0, |i| i.flags),
                obj.map(|o| o.name.as_str()), m.bounds_min, m.bounds_max, m.indices.len() / 3);
            for (s, n) in m.submeshes.iter().zip(&names) {
                if std::env::var("W128_SUBBOX").is_ok_and(|v| n.to_ascii_lowercase().contains(&v.to_ascii_lowercase())) {
                    let a = s.first_index as usize; let b = (a + s.index_count as usize).min(m.indices.len());
                    let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                    for &q in &m.indices[a..b] { let v = m.positions[q as usize]; for j in 0..3 { lo[j] = lo[j].min(v[j]); hi[j] = hi[j].max(v[j]); } }
                    println!("W128B {cn} mesh {k} sub {n} tris {} box {:.2?}..{:.2?}", s.index_count / 3, lo, hi);
                    /* clusters: tris whose centre lies in W128_NEAR box */
                    if near.len() >= 3 { let mut c = 0; for t in m.indices[a..b].chunks_exact(3) { let p: Vec<[f32; 3]> = t.iter().map(|&q| m.positions[q as usize]).collect();
                        let cx = (p[0][0] + p[1][0] + p[2][0]) / 3.0; let cz = (p[0][2] + p[1][2] + p[2][2]) / 3.0;
                        if (cx - near[0]).abs() < 1.5 && (cz - near[1]).abs() < 1.5 { c += 1; if c <= 6 { println!("W128T {:.2?}", p); } } } println!("W128B   tris near {c}"); }
                    continue;
                }
                if std::env::var("W128_SUBBOX").is_ok() { continue; }
                let mat = ch.materials.get(s.material);
                let slots: Vec<String> = mat.map(|mt| mt.textures.iter().map(|(h, t)| format!("{h:08X}={}", ch.texture_name(*t).unwrap_or("?"))).collect()).unwrap_or_default();
                let consts: Vec<String> = mat.map(|mt| mt.consts.iter().map(|(h, v)| format!("{h:08X}={:.3?}", v)).collect()).unwrap_or_default();
                println!("W128   sub {n} sflags {:#x} tris {} mat {} shader {:08X} slots [{}] consts [{}]", s.flags, s.index_count / 3, s.material,
                    mat.map_or(0, |mt| mt.shader), slots.join(" "), consts.join(" "));
            }
        }
    }
}
