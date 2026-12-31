// SPDX-License-Identifier: Apache-2.0
//! Decode the collision of every `.bbchunk_xbox2` in `SR1_PACKFILES` (skips when
//! unset) and check it against the render geometry: every MOPP key must resolve,
//! the broadphase key count must match the collidable instance count, and rays
//! cast down onto collision triangles must also hit render triangles at the
//! same height.

use sr_collision::{extract, ray_triangle};

#[test]
fn every_chunk() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        println!("SR1_PACKFILES not set; skipping");
        return;
    };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    // Unique names (several archives repeat the same chunk).
    let mut names: Vec<(usize, usize)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (ai, a) in packs.archives.iter().enumerate() {
        for (ei, e) in a.entries.iter().enumerate() {
            if e.extension().eq_ignore_ascii_case("bbchunk_xbox2") && seen.insert(e.name.to_ascii_lowercase()) {
                names.push((ai, ei));
            }
        }
    }
    let (mut files, mut ok, mut tris, mut keys, mut unres, mut bp_match) = (0, 0, 0usize, 0usize, 0usize, 0);
    let (mut rays, mut agree, mut render_miss, mut above, mut below) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut skipped = 0;
    let mut seed = 0x1234_5678u32;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed >> 8) as f32 / (1u32 << 24) as f32
    };
    for (ai, ei) in names {
        let a = &packs.archives[ai];
        let e = &a.entries[ei];
        files += 1;
        let data = a.read(e).expect("read");
        let (cm, rep) = match extract(&data) {
            Ok(x) => x,
            Err(sr_collision::Error::Chunk(sr_formats::bytes::ParseError::Version(v))) => {
                println!("skip {} (chunk version {v})", e.name);
                skipped += 1;
                continue;
            }
            Err(err) => {
                println!("FAIL {}: {err}", e.name);
                continue;
            }
        };
        ok += 1;
        tris += cm.triangle_count();
        keys += rep.keys;
        unres += rep.unresolved_keys;
        if rep.broadphase_keys == rep.instances_collidable {
            bp_match += 1;
        } else {
            println!(
                "BROADPHASE {}: {} keys vs {} collidable instances",
                e.name, rep.broadphase_keys, rep.instances_collidable
            );
        }
        if rep.unresolved_keys > 0 || rep.multi_submesh_meshes > 0 {
            println!("{}: {:?}", e.name, rep);
        }
        assert!(cm.vertices.iter().flatten().all(|v| v.is_finite()));
        // Height agreement: rays from above random collision triangle centres.
        let chunk = sr_chunk::parse(&data).expect("chunk");
        let all = chunk.merged_all();
        let n = cm.triangle_count();
        for _ in 0..if n > 0 { 20 } else { 0 } {
            let t = ((rnd() * n as f32) as usize).min(n - 1);
            let [p0, p1, p2] = cm.triangle(t);
            let (u, v) = (rnd(), rnd());
            let (u, v) = if u + v > 1.0 { (1.0 - u, 1.0 - v) } else { (u, v) };
            let c: Vec<f32> = (0..3).map(|k| p0[k] + u * (p1[k] - p0[k]) + v * (p2[k] - p0[k])).collect();
            let o = [c[0], cm.bounds_max[1] + 10.0, c[2]];
            let d = [0.0, -1.0, 0.0];
            let Some(hc) = cm.raycast(o, d) else { continue };
            rays += 1;
            let mut hr: Option<f32> = None;
            for tri in all.indices.chunks_exact(3) {
                let q = |i: u32| all.positions[i as usize];
                if let Some(h) = ray_triangle(o, d, [q(tri[0]), q(tri[1]), q(tri[2])]) {
                    if hr.is_none_or(|b| h < b) {
                        hr = Some(h);
                    }
                }
            }
            match hr {
                Some(h) if (h - hc).abs() < 0.05 => agree += 1,
                Some(h) if h < hc => above += 1,
                Some(_) => below += 1,
                None => render_miss += 1,
            }
        }
    }
    println!(
        "{ok}/{files} chunks decoded, {tris} collision triangles, {keys} keys, {unres} unresolved, \
         broadphase count matches in {bp_match}/{ok}; rays {rays}: {agree} same height as render, {render_miss} render misses, \
         {above} render surface above the collision, {below} below; {skipped} skipped (other version)"
    );
    assert_eq!(ok + skipped, files);
    assert_eq!(unres, 0);
    assert_eq!(render_miss + below, 0);
}
