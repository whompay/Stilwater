// SPDX-License-Identifier: Apache-2.0
//! world14: dump the raw strip/VB data of one chunk instance (RIB_CHUNK, RIB_INST) to
//! debug the downtown "blue ribbon" trims (sr_chunk31 inst 150 MODDWNT5_MedA03).
#[test]
fn ribbon_dump() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let cn = std::env::var("RIB_CHUNK").unwrap_or_else(|_| "sr_chunk31".into());
    let ii: usize = std::env::var("RIB_INST").ok().and_then(|v| v.parse().ok()).unwrap_or(150);
    let Ok(data) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("no chunk"); return };
    let l = sr_chunk::layout::walk(&data).unwrap();
    let locals = sr_chunk::local_meshes(&data, &l).unwrap();
    let ch = sr_chunk::build_masked(&data, &l, &locals, 0).unwrap();
    for o in &ch.objects {
        if o.name.to_ascii_uppercase().starts_with("MODDWNT5") {
            let f = o.instance.map(|i| (ch.instances[i].flags, ch.instances[i].mesh));
            println!("OBJ {} inst {:?} flags/mesh {:x?}", o.name, o.instance, f);
            if let Some(i) = o.instance {
                let it = &ch.instances[i];
                let lm = &locals[it.mesh];
                let vbs: Vec<String> = l.meshes[it.mesh].submeshes.iter().map(|s| { let v = &l.vbs[s.vb as usize]; format!("vb{} n{} st{} uv{} f{:#x}", s.vb, v.vertex_count, v.stride, v.uv_sets, v.format) }).collect();
                let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
                for p in &lm.positions { for k in 0..3 { lo[k] = lo[k].min(p[k]); hi[k] = hi[k].max(p[k]); } }
                println!("    pos {:?} rot {:?} tris {} local {:?}..{:?} {}", it.position, it.rotation, lm.indices.len() / 3, lo, hi, vbs.join(" "));
            }
        }
    }
    let inst = &ch.instances[ii];
    println!("INST {ii} flags {:#x} mesh-entry {} pos {:?}", inst.flags, inst.mesh, inst.position);
    let me = &l.meshes[inst.mesh];
    for s in &me.submeshes {
        let vb = &l.vbs[s.vb as usize];
        println!("  sub vb {} verts {} idx {} stride {} uvsets {} fmt {:#x} batches {:?}", s.vb, vb.vertex_count, vb.index_count, vb.stride, vb.uv_sets, vb.format, s.batches);
        let io = vb.index_offset.unwrap();
        for &(first, count, _) in &s.batches {
            let ix: Vec<u16> = (0..count as usize).map(|k| u16::from_le_bytes([data[io + 2 * (first as usize + k)], data[io + 2 * (first as usize + k) + 1]])).collect();
            let ixb: Vec<u16> = (0..count as usize).map(|k| u16::from_be_bytes([data[io + 2 * (first as usize + k)], data[io + 2 * (first as usize + k) + 1]])).collect();
            println!("   strip le {:?}", &ix[..ix.len().min(60)]);
            println!("   strip be {:?}", &ixb[..ixb.len().min(60)]);
        }
    }
    let lm = &locals[inst.mesh];
    for v in 0..12 { println!("   v{v} {:?} n {:?} uv {:?}", lm.positions[v], lm.normals[v], lm.uvs[v]); }
    let mut long: Vec<(f32, f32, usize)> = Vec::new();
    for (t, tri) in lm.indices.chunks_exact(3).enumerate() {
        let p = |i: u32| glam::Vec3::from(lm.positions[i as usize]);
        let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
        let e = [(b - a).length(), (c - b).length(), (a - c).length()];
        let mx = e.iter().cloned().fold(0.0, f32::max);
        let area = (b - a).cross(c - a).length() * 0.5;
        long.push((mx, area, t));
    }
    long.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap());
    println!("  tris {} verts {}", long.len(), lm.positions.len());
    for x in long.iter().take(25) { println!("   tri {} maxedge {:.2} area {:.3}", x.2, x.0, x.1); }
    let thin = long.iter().filter(|x| x.0 > 5.0 && x.1 / (x.0 * x.0) < 0.002).count();
    println!("  slivers(>5m, area/e^2<0.002): {thin}");
}
