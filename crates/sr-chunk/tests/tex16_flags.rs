// SPDX-License-Identifier: Apache-2.0
//! tex16: census of render-instance flags over the city chunks: instance count,
//! how many have a static object record, triangles, most common diffuse textures.
//! Env TEX16_CHUNKS=sr_chunk02,... (default sr_chunk02).
use std::collections::BTreeMap;

#[test]
fn tex16_flags() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let list = std::env::var("TEX16_CHUNKS").unwrap_or_else(|_| "sr_chunk02".into());
    // flags -> (instances, with object, tris, texture counts)
    let mut agg: BTreeMap<u32, (usize, usize, usize, BTreeMap<String, usize>)> = BTreeMap::new();
    for cn in list.split(',') {
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("no {cn}"); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for m in &ch.meshes {
            let inst = &ch.instances[m.instance];
            let e = agg.entry(inst.flags).or_default();
            e.0 += 1;
            if ch.objects.iter().any(|o| o.instance == Some(m.instance)) {
                e.1 += 1;
            }
            e.2 += m.indices.len() / 3;
            for s in &m.submeshes {
                let t = s.texture.and_then(|i| ch.texture_name(i)).unwrap_or("-").to_owned();
                *e.3.entry(t).or_default() += 1;
            }
        }
    }
    for (f, (n, obj, tris, tex)) in &agg {
        let mut t: Vec<_> = tex.iter().collect();
        t.sort_by(|a, b| b.1.cmp(a.1));
        let top: Vec<String> = t.iter().take(8).map(|(k, v)| format!("{k}x{v}")).collect();
        println!("FLAGS {f:#08x}: meshes {n} with-obj {obj} tris {tris} tex [{}]", top.join(" "));
    }
}
