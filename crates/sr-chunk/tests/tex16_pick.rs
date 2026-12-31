// SPDX-License-Identifier: Apache-2.0
//! tex16: CPU ray pick listing EVERY surface along each ray (decals stacked over roads).
//! Input file TEX16_PICK (default ../../../_agents/tex16/pick.txt), groups of 2 lines:
//! "x y z yaw pitch" (exe --pos/--look) and "px,py;px,py" on a 1280x720 shot (fov 65).
//! Chunks: every city chunk whose mesh bounds the ray crosses (sr_chunk*.bbchunk_xbox2).
use glam::Vec3;

#[test]
fn tex16_pick() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let path = std::env::var("TEX16_PICK").unwrap_or_else(|_| "../../../_agents/tex16/pick.txt".into());
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("no {path}; skipped");
        return;
    };
    let names: Vec<String> = packs
        .by_extension("bbchunk_xbox2")
        .map(|(_, e)| e.name.clone())
        .filter(|n| n.to_ascii_lowercase().starts_with("sr_chunk"))
        .collect();
    let loaded: Vec<(String, sr_chunk::Chunk)> = names
        .iter()
        .filter_map(|n| Some((n.clone(), sr_chunk::parse(&packs.read(n).ok()?).ok()?)))
        .collect();
    println!("loaded {} chunks", loaded.len());
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for g in lines.chunks_exact(2) {
        println!("== {}", g[0]);
        pick_one(&loaded, g[0], g[1]);
    }
}

fn pick_one(loaded: &[(String, sr_chunk::Chunk)], cam: &str, pxs: &str) {
    let c: Vec<f32> = cam.split_whitespace().map(|v| v.parse().unwrap()).collect();
    let eye = Vec3::new(c[0], c[1], c[2]);
    let (y, p) = (c[3].to_radians(), c[4].to_radians());
    let fwd = Vec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos());
    let right = Vec3::new(y.cos(), 0.0, -y.sin());
    let up = right.cross(fwd).normalize();
    let t = (65f32.to_radians() / 2.0).tan();
    for px in pxs.split(';') {
        let v: Vec<f32> = px.split(',').map(|v| v.parse().unwrap()).collect();
        let nx = (2.0 * v[0] / 1280.0 - 1.0) * t * 1280.0 / 720.0;
        let ny = (1.0 - 2.0 * v[1] / 720.0) * t;
        let dir = (fwd + right * nx + up * ny).normalize();
        let mut hits: Vec<(f32, usize, usize, usize, [f32; 3])> = Vec::new();
        for (ci, (_, ch)) in loaded.iter().enumerate() {
            for (mi, m) in ch.meshes.iter().enumerate() {
                let (lo, hi) = (Vec3::from(m.bounds_min), Vec3::from(m.bounds_max));
                let inv = dir.recip();
                let (t1, t2) = ((lo - eye) * inv, (hi - eye) * inv);
                let (tn, tf) = (t1.min(t2).max_element(), t1.max(t2).min_element());
                if tn > tf + 0.01 || tf < 0.0 {
                    continue;
                }
                for (si, s) in m.submeshes.iter().enumerate() {
                    let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                    for tri in idx.chunks_exact(3) {
                        let a = Vec3::from(m.positions[tri[0] as usize]);
                        let b = Vec3::from(m.positions[tri[1] as usize]);
                        let cc = Vec3::from(m.positions[tri[2] as usize]);
                        let (e1, e2) = (b - a, cc - a);
                        let pv = dir.cross(e2);
                        let det = e1.dot(pv);
                        if det.abs() < 1e-12 {
                            continue;
                        }
                        let tv = eye - a;
                        let u = tv.dot(pv) / det;
                        if !(0.0..=1.0).contains(&u) {
                            continue;
                        }
                        let q = tv.cross(e1);
                        let w = dir.dot(q) / det;
                        if w < 0.0 || u + w > 1.0 {
                            continue;
                        }
                        let d = e2.dot(q) / det;
                        if d > 0.1 {
                            // barycentric uv0/uv1/uv2 at the hit
                            let bw = [1.0 - u - w, u, w];
                            let lerp = |uv: &Vec<[f32; 2]>| -> [f32; 2] {
                                if uv.is_empty() { return [f32::NAN; 2]; }
                                let mut o = [0.0; 2];
                                for k in 0..3 { for j in 0..2 { o[j] += uv[tri[k] as usize][j] * bw[k]; } }
                                o
                            };
                            let (u0, u1, u2) = (lerp(&m.uvs), lerp(&m.uvs1), lerp(&m.uvs2));
                            hits.push((d, ci, mi, si, [u0[0], u0[1], u1[0]]));
                            let _ = (u1, u2);
                        }
                    }
                }
            }
        }
        hits.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some(first) = hits.first().map(|h| h.0) else {
            println!("PICK {px}: nothing");
            continue;
        };
        println!("PICK {px}:");
        for &(d, ci, mi, si, uv) in hits.iter().filter(|h| h.0 < first + 1.0).take(8) {
            let (cn, ch) = &loaded[ci];
            let m = &ch.meshes[mi];
            let s = &m.submeshes[si];
            let mat = &ch.materials[s.material];
            let slots: Vec<String> = mat.textures.iter().map(|(h, i)| format!("{h:08X}={}", ch.texture_name(*i).unwrap_or("?"))).collect();
            let consts: Vec<String> = mat.consts.iter().map(|(h, v)| format!("{h:08X}={:.2},{:.2},{:.2},{:.2}", v[0], v[1], v[2], v[3])).collect();
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
            let inst = &ch.instances[m.instance];
            println!(
                "  d {d:.3} {cn} mesh {mi} inst {} iflags {:#x} obj {:?} mat {} shader {:08X} sflags {:#x} diffuse {:?} uv0 {:.2},{:.2} [{}] consts [{}]",
                m.instance, inst.flags, obj, s.material, mat.shader, s.flags, s.texture.and_then(|i| ch.texture_name(i)), uv[0], uv[1], slots.join(" "), consts.join(" ")
            );
        }
    }
}
