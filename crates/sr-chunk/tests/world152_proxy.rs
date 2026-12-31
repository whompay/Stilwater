// SPDX-License-Identifier: Apache-2.0
//! world152 (#17 / #92): census of the unnamed 0x80000 stand-in meshes over all stock chunks: how much of their surface lies
//! near real (named) geometry and how much is coplanar with it (= z-fight). Env W152P_OUT=<file> (unset = skipped).
use glam::Vec3;
use std::collections::HashMap;
use std::io::Write;

const CELL: f32 = 0.3;
const SKIP: u32 = sr_chunk::SUBMESH_POSITION_ONLY | sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_HELPER;

fn samples(t: &[Vec3; 3], step: f32, mut f: impl FnMut(Vec3)) {
    let l = (t[1] - t[0]).length().max((t[2] - t[0]).length()).max((t[2] - t[1]).length());
    let n = ((l / step).ceil() as usize).clamp(1, 400);
    for i in 0..n { for j in 0..(n - i) {
        let (u, v) = ((i as f32 + 0.33) / n as f32, (j as f32 + 0.33) / n as f32);
        if u + v <= 1.0 { f(t[0] + (t[1] - t[0]) * u + (t[2] - t[0]) * v); }
    } }
}

#[test]
fn world152_proxy_census() {
    let Ok(out) = std::env::var("W152P_OUT") else { return };
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut f = std::io::BufWriter::new(std::fs::File::create(out).unwrap());
    let mut files: Vec<_> = packs.by_extension("bbchunk_xbox2").collect();
    files.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    for (archive, entry) in files {
        let nm = entry.name.to_ascii_lowercase();
        if !nm.starts_with("sr_chunk") || nm.contains("_al") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let named: HashMap<usize, &str> = ch.objects.iter().filter_map(|o| Some((o.instance?, o.name.as_str()))).collect();
        let fl = |m: &sr_chunk::ChunkMesh| ch.instances.get(m.instance).map_or(0, |i| i.flags);
        let standin = |m: &sr_chunk::ChunkMesh| !named.contains_key(&m.instance) && fl(m) & 0x8_0000 != 0;
        let tris_of = |m: &sr_chunk::ChunkMesh| -> Vec<[Vec3; 3]> {
            let mut v = Vec::new();
            for s in m.submeshes.iter().filter(|s| s.flags & SKIP == 0) {
                let a = s.first_index as usize;
                let b = (a + s.index_count as usize).min(m.indices.len());
                for t in m.indices[a.min(b)..b].chunks_exact(3) { v.push([0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]))); }
            }
            v
        };
        let key = |p: Vec3| ((p.x / CELL).floor() as i32, (p.y / CELL).floor() as i32, (p.z / CELL).floor() as i32);
        // cells near the stand-ins only (memory)
        let mut want: std::collections::HashSet<(i32, i32, i32)> = Default::default();
        let st: Vec<(usize, Vec<[Vec3; 3]>)> = ch.meshes.iter().enumerate().filter(|(_, m)| standin(m)).map(|(i, m)| (i, tris_of(m))).filter(|x| !x.1.is_empty()).collect();
        if st.is_empty() { continue; }
        for (_, ts) in &st { for t in ts { samples(t, 0.25, |p| { let k = key(p); for x in -1..=1 { for y in -1..=1 { for z in -1..=1 { want.insert((k.0 + x, k.1 + y, k.2 + z)); } } } }); } }
        let mut real: Vec<([Vec3; 3], Vec3, usize)> = Vec::new();
        let mut cells: HashMap<(i32, i32, i32), Vec<u32>> = HashMap::new();
        for (mi, m) in ch.meshes.iter().enumerate() {
            if standin(m) { continue; }
            for t in tris_of(m) {
                let n = (t[1] - t[0]).cross(t[2] - t[0]).normalize_or_zero();
                let id = real.len() as u32;
                real.push((t, n, mi));
                samples(&t, 0.2, |p| { let k = key(p); if want.contains(&k) { let e = cells.entry(k).or_default(); if e.last() != Some(&id) { e.push(id); } } });
            }
        }
        // bbox per named instance (TWINLOD122 rule)
        let boxes: Vec<(usize, [f32; 3], [f32; 3], usize)> = { let mut b: HashMap<usize, ([f32; 3], [f32; 3], usize)> = HashMap::new(); for m in ch.meshes.iter().filter(|m| named.contains_key(&m.instance)) { let e = b.entry(m.instance).or_insert(([f32::MAX; 3], [f32::MIN; 3], 0)); for k in 0..3 { e.0[k] = e.0[k].min(m.bounds_min[k]); e.1[k] = e.1[k].max(m.bounds_max[k]); } e.2 += m.positions.len(); } b.into_iter().map(|(i, v)| (i, v.0, v.1, v.2)).collect() };
        for (mi, ts) in &st {
            let m = &ch.meshes[*mi];
            let twin = boxes.iter().find(|b| (0..3).all(|k| (m.bounds_min[k] - b.1[k]).abs() < 0.25 && (m.bounds_max[k] - b.2[k]).abs() < 0.25));
            let tw = match twin { Some(b) if m.positions.len() < b.3 => "cut", Some(_) => "kept", None => "alone" };
            let (mut n, mut near, mut fight, mut area) = (0usize, 0usize, 0usize, 0f32);
            let mut with: HashMap<usize, usize> = HashMap::new();
            for t in ts {
                let c = (t[1] - t[0]).cross(t[2] - t[0]);
                area += c.length() * 0.5;
                let tn = c.normalize_or_zero();
                samples(t, 0.25, |p| {
                    n += 1;
                    let k = key(p);
                    let mut nr = false;
                    let mut fg = None;
                    for x in -1..=1 { for y in -1..=1 { for z in -1..=1 {
                        let Some(l) = cells.get(&(k.0 + x, k.1 + y, k.2 + z)) else { continue };
                        nr = true;
                        if fg.is_some() { continue; }
                        for &i in l {
                            let (r, rn, rm) = &real[i as usize];
                            if rn.dot(tn) < 0.995 || (p - r[0]).dot(*rn).abs() > 0.01 { continue; }
                            let side = |a: Vec3, b: Vec3| (b - a).cross(p - a).dot(*rn) >= -1e-4;
                            if side(r[0], r[1]) && side(r[1], r[2]) && side(r[2], r[0]) { fg = Some(*rm); break; }
                        }
                    } } }
                    near += nr as usize;
                    if let Some(rm) = fg { fight += 1; *with.entry(rm).or_default() += 1; }
                });
            }
            let w = with.iter().max_by_key(|x| x.1).map_or("-".to_string(), |x| named.get(&ch.meshes[*x.0].instance).map_or("?".into(), |s| s.replace(' ', "_")));
            let tex: Vec<&str> = m.submeshes.iter().filter(|s| s.flags & SKIP == 0).map(|s| s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-")).collect();
            let c = [0, 1, 2].map(|k| (m.bounds_min[k] + m.bounds_max[k]) * 0.5);
            writeln!(f, "{} {mi} {} {:x} {tw} tris {} area {area:.1} near {:.3} fight {:.3} with {w} at {:.1} {:.1} {:.1} size {:.1} {:.1} {:.1} tex {}", nm.trim_end_matches(".bbchunk_xbox2"), m.instance, fl(m), ts.len(), near as f32 / n.max(1) as f32, fight as f32 / n.max(1) as f32, c[0], c[1], c[2], m.bounds_max[0] - m.bounds_min[0], m.bounds_max[1] - m.bounds_min[1], m.bounds_max[2] - m.bounds_min[2], tex.join(",")).unwrap();
        }
    }
}
