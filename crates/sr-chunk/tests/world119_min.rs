// SPDX-License-Identifier: Apache-2.0
//! world119 (#47 / #48): dump the meshes of W119_CHUNKS (default sr_chunk03_min) within W119_NEAR=x,z,r (engine space):
//! instance flags, static object (name, level-object type), bbox, tris, submesh textures + flags, UV0 range.
#[test]
fn world119_min() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let list = std::env::var("W119_CHUNKS").unwrap_or_else(|_| "sr_chunk03_min".into());
    let near: Vec<f32> = std::env::var("W119_NEAR").unwrap_or_else(|_| "826,350,30".into()).split(',').filter_map(|t| t.trim().parse().ok()).collect();
    for cn in list.split(',') {
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("W119 {cn}: not found"); continue };
        let ch = sr_chunk::parse(&d).unwrap();
        for m in &ch.meshes {
            let c = [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5];
            if near.len() >= 3 && ((c[0] - near[0]).abs() > near[2] || (c[1] - near[1]).abs() > near[2]) { continue; }
            let inst = ch.instances.get(m.instance);
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance));
            let tex: Vec<String> = m.submeshes.iter().map(|s| format!("{}:{:#x}:{}", s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-"), s.flags, s.index_count / 3)).collect();
            let (mut u0, mut u1) = ([f32::MAX; 2], [f32::MIN; 2]);
            for u in &m.uvs { for k in 0..2 { u0[k] = u0[k].min(u[k]); u1[k] = u1[k].max(u[k]); } }
            println!("W119 {cn} inst {} iflags {:#x} obj {:?} type {:?} oflags {:#x} box {:.1?}..{:.1?} tris {} uv {:.2?}..{:.2?} uv1 {} sub [{}]",
                m.instance, inst.map_or(0, |i| i.flags), obj.map(|o| o.name.as_str()), obj.and_then(|o| o.lo_type.as_deref()), obj.map_or(0, |o| o.flags),
                m.bounds_min, m.bounds_max, m.indices.len() / 3, u0, u1, m.uvs1.iter().any(|u| u[0] != 0.0 || u[1] != 0.0), tex.join(" "));
        }
    }
}
