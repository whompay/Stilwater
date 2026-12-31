// SPDX-License-Identifier: Apache-2.0
//! world12: CPU ray pick for screenshot debugging. Env: PICK_CHUNKS=a,b (stems),
//! PICK_CAM="x y z yaw pitch" (exe --pos/--look), PICK_PX="x,y;x,y" on a 1280x720 shot (fov 65).
//! Prints chunk, material, shader, slots and the drawn diffuse of the nearest hit.
use glam::Vec3;

#[test]
fn pick() {
    // Input file (3 lines: chunks, cam, pixels); default = the world12 helper folder.
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let path = std::env::var("PICK_FILE").unwrap_or_else(|_| "../../../_agents/world12/pick.txt".into());
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("no {path}; skipped");
        return;
    };
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    for g in lines.chunks_exact(3) {
        println!("== {}", g[1]);
        pick_one(&packs, g[0], g[1], g[2]);
    }
}

fn pick_one(packs: &sr_formats::vpp::PackSet, chunks: &str, cam: &str, pxs: &str) {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let c: Vec<f32> = cam.split_whitespace().map(|v| v.parse().unwrap()).collect();
    let eye = Vec3::new(c[0], c[1], c[2]);
    let (y, p) = (c[3].to_radians(), c[4].to_radians());
    let fwd = Vec3::new(-y.sin() * p.cos(), p.sin(), -y.cos() * p.cos());
    let right = Vec3::new(y.cos(), 0.0, -y.sin());
    let up = right.cross(fwd).normalize();
    let t = (65f32.to_radians() / 2.0).tan();
    let loaded: Vec<(String, sr_chunk::Chunk)> = chunks
        .split(',')
        .filter_map(|s| {
            let n = format!("{s}.bbchunk_xbox2");
            let d = packs.read(&n).ok()?;
            Some((n, sr_chunk::parse(&d).ok()?))
        })
        .collect();
    for px in pxs.split(';') {
        let v: Vec<f32> = px.split(',').map(|v| v.parse().unwrap()).collect();
        let nx = (2.0 * v[0] / 1280.0 - 1.0) * t * 1280.0 / 720.0;
        let ny = (1.0 - 2.0 * v[1] / 720.0) * t;
        let dir = (fwd + right * nx + up * ny).normalize();
        let mut best: Option<(f32, String, usize, usize, Vec3)> = None;
        for (cn, ch) in &loaded {
            for (mi, m) in ch.meshes.iter().enumerate() {
                let (lo, hi) = (Vec3::from(m.bounds_min), Vec3::from(m.bounds_max));
                // slab test
                let inv = dir.recip();
                let (t1, t2) = ((lo - eye) * inv, (hi - eye) * inv);
                let (tn, tf) = (t1.min(t2).max_element(), t1.max(t2).min_element());
                if tn > tf || tf < 0.0 {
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
                        if det.abs() < 1e-9 {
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
                        // world13: PICK_CULL=1 skips triangles facing away (dir . n > 0)
                        if std::env::var("PICK_CULL").is_ok() && e1.cross(e2).dot(dir) > 0.0 {
                            continue;
                        }
                        if d > 0.1 && best.as_ref().is_none_or(|b| d < b.0) {
                            best = Some((d, cn.clone(), mi, si, e1.cross(e2).normalize()));
                        }
                    }
                }
            }
        }
        match best {
            None => println!("PICK {px}: nothing"),
            Some((d, cn, mi, si, n)) => {
                let ch = &loaded.iter().find(|(n, _)| *n == cn).unwrap().1;
                let m = &ch.meshes[mi];
                let s = &m.submeshes[si];
                let mat = &ch.materials[s.material];
                let slots: Vec<String> = mat.textures.iter().map(|(h, i)| format!("{h:08X}={}", ch.texture_name(*i).unwrap_or("?"))).collect();
                let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone());
                let inst = &ch.instances[m.instance];
                println!(
                    "  inst flags {:#x} mesh-entry {} tris {} bbox {:?}..{:?}",
                    inst.flags, inst.mesh, m.indices.len() / 3, m.bounds_min, m.bounds_max
                );
                // world13: UV ranges of the picked submesh (all sets)
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                for (name, uv) in [("uv0", &m.uvs), ("uv1", &m.uvs1), ("uv2", &m.uvs2)] {
                    if uv.is_empty() { println!("  {name}: none"); continue; }
                    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                    for &i in idx { let v = uv[i as usize]; for k in 0..2 { lo[k] = lo[k].min(v[k]); hi[k] = hi[k].max(v[k]); } }
                    println!("  {name}: {:.3},{:.3} .. {:.3},{:.3}", lo[0], lo[1], hi[0], hi[1]);
                }
                println!(
                    "PICK {px}: dist {d:.1} {cn} mesh {mi} inst {} obj {:?} mat {} shader {:08X} flags {:#x} uvsets? diffuse {:?} normal {:.2},{:.2},{:.2} [{}]",
                    m.instance, obj, s.material, mat.shader, s.flags, s.texture.and_then(|i| ch.texture_name(i)), n.x, n.y, n.z, slots.join(" ")
                );
            }
        }
    }
}
