// SPDX-License-Identifier: Apache-2.0
//! hair22: per hair style, dump the head-item materials, the hair-to-scalp gap (with and without
//! morphs) and each hair texture as a PPM strip (rgb | r | g | b | a) into out/hair22/tex/.
//! Run: `cargo test --release -p sr-character --test hair22_dump -- --ignored --nocapture`.

use sr_character::{Assets, ItemSpec};

fn gap_stats(c: &sr_character::Character, part: usize) -> (f32, f32, f32, usize) {
    // Distance from each hair vertex to the nearest body (part 0) vertex, signed by the body normal.
    let body = &c.parts[0];
    let hair = &c.parts[part];
    let mut d = Vec::new();
    for v in &hair.vertices {
        let p = glam::Vec3::from(v.position);
        let mut best = (f32::MAX, 0.0f32);
        for b in &body.vertices {
            let q = glam::Vec3::from(b.position);
            let dd = p.distance_squared(q);
            if dd < best.0 {
                best = (dd, (p - q).dot(glam::Vec3::from(b.normal)));
            }
        }
        if best.0 < 0.03 * 0.03 {
            d.push(best.1);
        }
    }
    if d.is_empty() {
        return (0.0, 0.0, 0.0, 0);
    }
    d.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let neg = d.iter().filter(|x| **x < 0.0).count();
    (d[0], d[d.len() / 2], d[d.len() * 9 / 10], neg * 1000 / d.len())
}

#[test]
#[ignore]
fn hair22_dump() {
    if std::env::var("SR1_PACKFILES").is_err() {
        return;
    }
    let Ok(a) = Assets::open_default() else { return };
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/hair22/tex");
    let _ = std::fs::create_dir_all(&out);
    let list = std::env::var("HAIR22_LIST").unwrap_or_else(|_| "htop_forward,htop_fuzzymowhawkb,htop_fuzzymohawk,htop_shortclippered,htop_afro,htop_cornrows,htop_fuzz".into());
    for hair in list.split(',') {
        let mut spec = sr_character::assemble::player_spec(&a).unwrap();
        spec.items.retain(|i| !i.mesh.starts_with("htop") && !i.mesh.starts_with("hsbur") && !i.mesh.starts_with("heyeb"));
        let m = format!("{hair}_pc.morph_xbox2");
        spec.items.push(ItemSpec { mesh: hair.into(), variant: None, morph: a.exists(&m).then_some(m.clone()) });
        let morphed = sr_character::assemble::assemble(&a, &spec).unwrap();
        let mut flat = spec.clone();
        flat.morph_weights.clear();
        let plain = sr_character::assemble::assemble(&a, &flat).unwrap();
        let hi = morphed.parts.len() - 1;
        let hp = &morphed.parts[hi];
        println!("== {hair} morph file {} verts {} tris {}", a.exists(&m), hp.vertices.len(), hp.indices.len() / 3);
        for d in &hp.draws {
            let mm = &hp.materials[d.material];
            println!("   draw tris {} id {:08x} shader {:08x} kind {:?} diffuse {:?} opacity {:?} tint {:?}", d.count / 3, mm.id, mm.shader, mm.kind, mm.diffuse, mm.opacity, mm.tint);
        }
        println!("   gap morphed (min, median, p90, neg/1000) {:?}", gap_stats(&morphed, hi));
        println!("   gap flat    (min, median, p90, neg/1000) {:?}", gap_stats(&plain, hi));
        let tex = morphed.load_textures(&a);
        for mm in &hp.materials {
            for n in [&mm.diffuse, &mm.opacity].into_iter().flatten() {
                let Some(t) = tex.get(&n.to_ascii_lowercase()) else { continue };
                let (w, h) = (t.width as usize, t.height as usize);
                let mut s = [0u64; 4];
                for px in t.rgba.chunks_exact(4) { for k in 0..4 { s[k] += px[k] as u64; } }
                println!("   tex {n} {w}x{h} fmt {:#x} avg {:?}", t.format, s.map(|v| v / (w * h).max(1) as u64));
                let mut ppm = format!("P6 {} {} 255\n", w * 5, h).into_bytes();
                for y in 0..h {
                    for k in 0..5 {
                        for x in 0..w {
                            let px = &t.rgba[(y * w + x) * 4..(y * w + x) * 4 + 4];
                            if k == 0 { ppm.extend_from_slice(&px[..3]); } else { let c = px[k - 1]; ppm.extend_from_slice(&[c, c, c]); }
                        }
                    }
                }
                let _ = std::fs::write(out.join(format!("{}.ppm", n.replace(['.', '/', '\\'], "_"))), ppm);
            }
        }
    }
}
