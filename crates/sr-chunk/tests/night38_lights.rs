// SPDX-License-Identifier: Apache-2.0
//! night38: retail level lights + glares on the stock chunks (skips without packfiles).
#[test]
fn night38_chunk_lights() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { println!("no packs; skipped"); return };
    let (mut nl, mut ng, mut lamps, mut chunks) = (0usize, 0usize, 0usize, 0usize);
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let (lights, glares) = sr_chunk::lights::parse(&d).expect("lights parse");
        chunks += 1;
        nl += lights.len();
        ng += glares.len();
        let c = sr_chunk::parse(&d).expect("chunk");
        for l in &lights {
            assert!(l.position.iter().all(|v| v.is_finite()));
            if l.parent.as_deref().is_some_and(|p| p.to_ascii_lowercase().contains("lamppost")) {
                lamps += 1;
                if n == "sr_chunk02.bbchunk_xbox2" && lamps % 9 == 1 {
                    let o = c.objects.iter().find(|o| Some(&o.name) == l.parent.as_ref()).unwrap();
                    println!("LAMP {} pos {:?} dir {:?} col {:?} i {} cone {:?} att {:?} | pole aabb {:?}..{:?}", l.name, l.position, l.direction, l.color, l.intensity, l.cone, l.atten, o.bounds_min, o.bounds_max);
                }
            }
        }
        if n == "sr_chunk02.bbchunk_xbox2" {
            for g in glares.iter().step_by(15) { println!("GLARE {:08x} light {:?} {:?}", g.hash, g.light.map(|i| lights.get(i).map(|l| l.name.clone())), g.position); }
            let mut fl = std::collections::BTreeMap::new();
            for l in &lights { *fl.entry((l.flags, l.parent.is_some())).or_insert(0) += 1; }
            println!("FLAGS {fl:x?}");
        }
    }
    println!("night38: {chunks} chunks, {nl} lights ({lamps} street lamps), {ng} glares");
    assert!(lamps > 100);
}
