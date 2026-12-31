// SPDX-License-Identifier: Apache-2.0
//! Dump the city index; with `--geom`, compare every rectangle with the
//! bounds of the chunk's parsed render geometry.
//!
//! `cargo run --release -p sr-world --example city_dump -- [--geom] [--all]`

use sr_formats::vpp::PackSet;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let geom = args.iter().any(|a| a == "--geom");
    let all = args.iter().any(|a| a == "--all");
    let dir = std::env::var("SR1_PACKFILES").expect("set SR1_PACKFILES");
    let packs = PackSet::open_dir(dir).expect("open packfiles");
    let data = packs.read("sr_city.bbcity_xbox2").expect("read sr_city.bbcity_xbox2");
    let city = sr_world::parse_city(&data).expect("parse");
    if let Some(i) = args.iter().position(|a| a == "--overlap") {
        // Fraction of triangles (by quantised centroid) of A that also occur in B.
        let load = |n: &str| {
            let d = packs.read(&format!("{n}.bbchunk_xbox2")).expect("read chunk");
            let c = sr_chunk::parse(&d).expect("parse chunk");
            let m = c.merged();
            let names: Vec<String> = m.submeshes.iter().map(|s| s.texture.and_then(|t| c.texture_name(t)).unwrap_or("-").to_owned()).collect();
            (m, names)
        };
        let key = |m: &sr_chunk::ChunkMesh, t: &[u32]| {
            let mut c = [0i64; 3];
            for &v in t {
                let p = m.positions[v as usize];
                for k in 0..3 {
                    c[k] += (p[k] * 10.0).round() as i64;
                }
            }
            c
        };
        let ((a, ta), (b, _)) = (load(&args[i + 1]), load(&args[i + 2]));
        let set: std::collections::HashSet<[i64; 3]> = b.indices.chunks_exact(3).map(|t| key(&b, t)).collect();
        let total = a.indices.len() / 3;
        let shared = a.indices.chunks_exact(3).filter(|t| set.contains(&key(&a, t))).count();
        let mut by_tex: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for (si, sm) in a.submeshes.iter().enumerate() {
            let tris = &a.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize];
            let n = tris.chunks_exact(3).filter(|t| set.contains(&key(&a, t))).count();
            *by_tex.entry(ta[si].as_str()).or_default() += n;
        }
        let mut v: Vec<_> = by_tex.into_iter().filter(|x| x.1 > 0).collect();
        v.sort_by(|x, y| y.1.cmp(&x.1));
        println!("  top shared textures: {:?}", &v[..v.len().min(8)]);
        println!("{} -> {}: {shared} of {total} triangles shared ({:.2}%)", args[i + 1], args[i + 2], 100.0 * shared as f64 / total.max(1) as f64);
        return;
    }
    println!(
        "version {:#x}, source count {}, bounds x {:.1}..{:.1} z {:.1}..{:.1}, spawn {:?}",
        city.version, city.source_descriptor_count, city.min.x, city.max.x, city.min.z, city.max.z, city.spawn
    );
    println!("raw records: {}", city.records.len());
    for (i, r) in city.records.iter().enumerate() {
        println!("  rec {i:3} {:28} rect [{:9.1} {:9.1} {:9.1} {:9.1}]", r.name, r.rect[0], r.rect[1], r.rect[2], r.rect[3]);
    }
    for c in &city.chunks {
        if c.is_interior && !all {
            continue;
        }
        let mut line = format!(
            "{:24} {:8} x {:8.1}..{:8.1} z {:8.1}..{:8.1}",
            c.name,
            if c.is_interior { "interior" } else { "exterior" },
            c.min.x,
            c.max.x,
            c.min.z,
            c.max.z
        );
        if geom {
            match packs.read(&format!("{}.bbchunk_xbox2", c.name)).map_err(|e| e.to_string()).and_then(|d| sr_chunk::parse(&d).map_err(|e| e.to_string())) {
                Ok(ch) => {
                    let m = ch.merged();
                    let mut lo = [f32::INFINITY; 3];
                    let mut hi = [f32::NEG_INFINITY; 3];
                    // Robust bounds: 1st/99th percentile per axis, plus the raw extremes.
                    let mut xs: Vec<f32> = m.positions.iter().map(|p| -p[0]).filter(|v| v.is_finite()).collect();
                    let mut ys: Vec<f32> = m.positions.iter().map(|p| p[1]).filter(|v| v.is_finite()).collect();
                    let mut zs: Vec<f32> = m.positions.iter().map(|p| p[2]).filter(|v| v.is_finite()).collect();
                    for p in &m.positions {
                        let g = [-p[0], p[1], p[2]];
                        for k in 0..3 {
                            lo[k] = lo[k].min(g[k]);
                            hi[k] = hi[k].max(g[k]);
                        }
                    }
                    let pct = |v: &mut Vec<f32>, q: f32| -> f32 {
                        if v.is_empty() {
                            return f32::NAN;
                        }
                        v.sort_by(|a, b| a.total_cmp(b));
                        v[((v.len() - 1) as f32 * q) as usize]
                    };
                    let (x1, x99) = (pct(&mut xs, 0.01), pct(&mut xs, 0.99));
                    let (y20,) = (pct(&mut ys, 0.2),);
                    let (z1, z99) = (pct(&mut zs, 0.01), pct(&mut zs, 0.99));
                    let cx = (x1 + x99) * 0.5;
                    let cz = (z1 + z99) * 0.5;
                    let inside = cx >= c.min.x && cx <= c.max.x && cz >= c.min.z && cz <= c.max.z;
                    line += &format!(
                        " | geom(game) x {:8.1}..{:8.1} z {:8.1}..{:8.1} p1-99 x {:8.1}..{:8.1} z {:8.1}..{:8.1} y {:6.1}..{:6.1} y20 {:6.1} verts {} centre_in_rect {}",
                        lo[0], hi[0], lo[2], hi[2], x1, x99, z1, z99, lo[1], hi[1], y20, m.positions.len(), inside
                    );
                }
                Err(e) => line += &format!(" | geom error {e}"),
            }
        }
        println!("{line}");
    }
}
