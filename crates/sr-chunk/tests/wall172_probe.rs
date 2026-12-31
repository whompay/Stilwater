// SPDX-License-Identifier: Apache-2.0
//! wall172 (#313 / #312, QA only): what decal layers are drawn where a camera looks.
//! W172_PROBE="name,x,y,z,yaw,pitch,r;..." (engine cam as in the title bar). The centre ray is cast against every triangle of
//! the sr_chunk08* chunks (also with z mirrored, the chunk space is checked both ways); around the hit (radius r) every
//! submesh with a Decal_Map_1/2 texture is listed: texture, decal UV range, tris, tris fully outside [0,1], metres per UV unit.
//! Decal triangles containing the hit point (projected on their plane) are printed with their UVs.
const D1: u32 = 0xC596_A112;
const D2: u32 = 0x5C9F_F0A8;
use glam::Vec3;
fn slot(ch: &sr_chunk::Chunk, s: &sr_chunk::SubMesh, want: u32) -> Option<String> {
    let mt = ch.materials.get(s.material)?;
    let (_, i) = mt.textures.iter().find(|(sl, _)| *sl == want)?;
    let n = ch.texture_name(*i)?.to_owned();
    (!n.to_ascii_lowercase().starts_with("missing")).then_some(n)
}
fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let (e1, e2) = (b - a, c - a);
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-8 { return None; }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) { return None; }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 { return None; }
    let t = e2.dot(q) * inv;
    (t > 0.1).then_some(t)
}
#[test]
fn wall172_probe() {
    let Ok(spec) = std::env::var("W172_PROBE") else { eprintln!("W172_PROBE unset"); return };
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let pre = std::env::var("W172_CHUNKS").unwrap_or_else(|_| "sr_chunk08".into()).to_ascii_lowercase();
    let mut chunks = Vec::new();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !pre.split('+').any(|p| n.starts_with(p)) { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        chunks.push((n, ch));
    }
    println!("W172 chunks {:?}", chunks.iter().map(|c| c.0.as_str()).collect::<Vec<_>>());
    for st in spec.split(';') {
        let w: Vec<&str> = st.split(',').map(str::trim).collect();
        let f = |k: usize| w[k].parse::<f32>().unwrap();
        let (name, cam, yaw, pitch, r) = (w[0], Vec3::new(f(1), f(2), f(3)), f(4).to_radians(), f(5).to_radians(), f(6));
        let dir = Vec3::new(-yaw.sin() * pitch.cos(), pitch.sin(), -yaw.cos() * pitch.cos());
        for zs in [1.0f32, -1.0] {
            let m3 = |p: [f32; 3]| Vec3::new(p[0], p[1], p[2] * zs);
            let mut best: Option<(f32, String, String)> = None;
            for (cn, ch) in &chunks {
                for m in &ch.meshes {
                    for s in &m.submeshes {
                        let a0 = s.first_index as usize; let b0 = (a0 + s.index_count as usize).min(m.indices.len());
                        for tr in m.indices[a0.min(b0)..b0].chunks_exact(3) {
                            let [a, b, c] = [0, 1, 2].map(|k| m3(m.positions[tr[k] as usize]));
                            if let Some(t) = ray_tri(cam, dir, a, b, c) {
                                if best.as_ref().is_none_or(|q| t < q.0) {
                                    let on = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone()).unwrap_or_default();
                                    best = Some((t, format!("{cn} {on}"), format!("{:?} d1 {:?} d2 {:?}", s.texture.and_then(|i| ch.texture_name(i)), slot(ch, s, D1), slot(ch, s, D2))));
                                }
                            }
                        }
                    }
                }
            }
            let Some((t, who, tex)) = best else { println!("W172 {name} zs {zs}: no hit"); continue };
            let hit = cam + dir * t;
            println!("W172 {name} zs {zs}: hit t {t:.1} at {:.2?} on {who} {tex}", hit);
            for (cn, ch) in &chunks {
                for m in &ch.meshes {
                    let on = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone()).unwrap_or_default();
                    for (si, s) in m.submeshes.iter().enumerate() {
                        for (sl, want) in [(1u8, D1), (2u8, D2)] {
                            let Some(tx) = slot(ch, s, want) else { continue };
                            let set = if sl == 1 { &m.uvs1 } else { &m.uvs2 };
                            let a0 = s.first_index as usize; let b0 = (a0 + s.index_count as usize).min(m.indices.len());
                            let (mut n, mut out, mut mpu, mut lo, mut hi) = (0usize, 0usize, 0.0f32, [f32::MAX; 2], [f32::MIN; 2]);
                            let mut inside = Vec::new();
                            for tr in m.indices[a0.min(b0)..b0].chunks_exact(3) {
                                let p = [0, 1, 2].map(|k| m3(m.positions[tr[k] as usize]));
                                let ce = (p[0] + p[1] + p[2]) / 3.0;
                                if ce.distance(hit) > r { continue; }
                                let uv = [0, 1, 2].map(|k| set.get(tr[k] as usize).copied().unwrap_or_default());
                                n += 1;
                                for q in uv { for j in 0..2 { lo[j] = lo[j].min(q[j]); hi[j] = hi[j].max(q[j]); } }
                                let ulo = [uv[0][0].min(uv[1][0]).min(uv[2][0]), uv[0][1].min(uv[1][1]).min(uv[2][1])];
                                let uhi = [uv[0][0].max(uv[1][0]).max(uv[2][0]), uv[0][1].max(uv[1][1]).max(uv[2][1])];
                                if ulo[0] >= 1.0 || ulo[1] >= 1.0 || uhi[0] <= 0.0 || uhi[1] <= 0.0 { out += 1; }
                                let wa = (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
                                let ua = ((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1])).abs() * 0.5;
                                mpu += (wa / ua.max(1e-9)).sqrt().min(1e4);
                                // hit inside this triangle (projected on its plane)?
                                let nn = (p[1] - p[0]).cross(p[2] - p[0]);
                                if nn.length() > 1e-6 {
                                    let nn = nn.normalize();
                                    let q = hit - nn * nn.dot(hit - p[0]);
                                    if nn.dot(hit - p[0]).abs() < 0.6 {
                                        let ins = (0..3).all(|k| (p[(k + 1) % 3] - p[k]).cross(q - p[k]).dot(nn) >= -1e-4);
                                        if ins { inside.push(format!("tri {:.2?} uv {:.3?}", p, uv)); }
                                    }
                                }
                            }
                            if n == 0 { continue; }
                            println!("W172L {name} {cn} {on:?} sm {si} base {:?} slot{sl} {tx} op {:?} tris {n} out01 {out} m/uv {:.2} uv {:.2?}..{:.2?}{}", s.texture.and_then(|i| ch.texture_name(i)),
                                ch.materials.get(s.material).map(|mt| mt.consts.iter().filter(|c| c.0 == 0x671F_2F0B || c.0 == 0x5E92_13CE).map(|c| c.1[0]).collect::<Vec<_>>()),
                                mpu / n as f32, lo, hi, if inside.is_empty() { String::new() } else { format!(" HIT {}", inside.join(" | ")) });
                        }
                    }
                }
            }
        }
    }
}

/// wall172 #312: W172_AT="x,y,z,r" (chunk space), W172_TEX="graf,tag": every submesh near the point whose base / decal texture
/// matches: shader, flags, uv0/uv1/uv2 ranges, distinct uv0 tile cells of its triangles, metres per uv0 unit, plane normals.
#[test]
fn wall172_objs() {
    let Ok(at) = std::env::var("W172_AT") else { eprintln!("W172_AT unset"); return };
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let v: Vec<f32> = at.split(',').map(|s| s.trim().parse().unwrap()).collect();
    let (p0, r) = (Vec3::new(v[0], v[1], v[2]), v[3]);
    let keys: Vec<String> = std::env::var("W172_TEX").unwrap_or_else(|_| "graf,tag".into()).split(',').map(|s| s.trim().to_ascii_lowercase()).collect();
    let pre = std::env::var("W172_CHUNKS").unwrap_or_else(|_| "sr_chunk08".into()).to_ascii_lowercase();
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let cn = entry.name.to_ascii_lowercase();
        if !pre.split('+').any(|p| cn.starts_with(p)) || cn.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for m in &ch.meshes {
            let on = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone()).unwrap_or_default();
            let inst = ch.instances.get(m.instance).map(|i| i.flags).unwrap_or(0);
            for (si, s) in m.submeshes.iter().enumerate() {
                let t0 = s.texture.and_then(|i| ch.texture_name(i)).unwrap_or("").to_owned();
                let (d1, d2) = (slot(&ch, s, D1).unwrap_or_default(), slot(&ch, s, D2).unwrap_or_default());
                let all = format!("{t0} {d1} {d2}").to_ascii_lowercase();
                if !keys.iter().any(|k| all.contains(k.as_str())) { continue; }
                let a0 = s.first_index as usize; let b0 = (a0 + s.index_count as usize).min(m.indices.len());
                let (mut n, mut mpu) = (0usize, 0.0f32);
                let mut rg = [[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; 3];
                let mut cells = std::collections::BTreeSet::new();
                let mut nrm = std::collections::BTreeSet::new();
                let mut lo = Vec3::splat(f32::MAX); let mut hi = Vec3::splat(f32::MIN);
                for tr in m.indices[a0.min(b0)..b0].chunks_exact(3) {
                    let p = [0, 1, 2].map(|k| Vec3::from(m.positions[tr[k] as usize]));
                    let ce = (p[0] + p[1] + p[2]) / 3.0;
                    if ce.distance(p0) > r { continue; }
                    n += 1; lo = lo.min(ce); hi = hi.max(ce);
                    for (k, set) in [&m.uvs, &m.uvs1, &m.uvs2].into_iter().enumerate() {
                        for &i in tr { if let Some(q) = set.get(i as usize) { rg[k][0] = rg[k][0].min(q[0]); rg[k][1] = rg[k][1].min(q[1]); rg[k][2] = rg[k][2].max(q[0]); rg[k][3] = rg[k][3].max(q[1]); } }
                    }
                    let uv = [0, 1, 2].map(|k| m.uvs.get(tr[k] as usize).copied().unwrap_or_default());
                    let cu = (uv[0][0] + uv[1][0] + uv[2][0]) / 3.0; let cv = (uv[0][1] + uv[1][1] + uv[2][1]) / 3.0;
                    cells.insert((cu.floor() as i32, cv.floor() as i32));
                    let wa = (p[1] - p[0]).cross(p[2] - p[0]);
                    if wa.length() > 1e-6 { let w = wa.normalize(); nrm.insert(((w.x * 10.0).round() as i32, (w.y * 10.0).round() as i32, (w.z * 10.0).round() as i32)); }
                    let ua = ((uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1]) - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1])).abs() * 0.5;
                    mpu += (wa.length() * 0.5 / ua.max(1e-9)).sqrt().min(1e4);
                }
                if n == 0 { continue; }
                let sh = ch.materials.get(s.material).map_or(0, |mt| mt.shader);
                println!("W172O {cn} {on:?} instfl {inst:#x} sm {si} sh {sh:08X} fl {:X} tex0 {t0} d1 {d1} d2 {d2} tris {n} at {:.1?}..{:.1?} uv0 {:.2?} uv1 {:.2?} uv2 {:.2?} cells0 {} m/uv0 {:.2} normals {:?}",
                    s.flags, lo, hi, rg[0], rg[1], rg[2], cells.len(), mpu / n as f32, nrm.iter().take(4).collect::<Vec<_>>());
            }
        }
    }
}
