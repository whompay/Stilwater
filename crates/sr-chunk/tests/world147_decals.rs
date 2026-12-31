// SPDX-License-Identifier: Apache-2.0
//! world147 (#257 graffiti drawn twice): census of decal layers (slots C596A112 UV1 / 5C9FF0A8 UV2).
//! W147_KEYS = anchors (texture / object name substrings, default "keep"): every mesh with a decal within W147_R m (xz) is dumped.
//! Census: (a) submesh with decal1 tex == decal2 tex, (b) overlapping meshes (bbox) drawing the same decal texture.
const D1: u32 = 0xC596_A112;
const D2: u32 = 0x5C9F_F0A8;
fn rng(u: &[[f32; 2]], idx: &[u32]) -> String {
    let (mut a, mut b) = ([f32::MAX; 2], [f32::MIN; 2]);
    for &i in idx { if let Some(v) = u.get(i as usize) { for k in 0..2 { a[k] = a[k].min(v[k]); b[k] = b[k].max(v[k]); } } }
    if a[0] == f32::MAX { "none".into() } else { format!("{:.2?}..{:.2?}", a, b) }
}
fn slot(ch: &sr_chunk::Chunk, s: &sr_chunk::SubMesh, want: u32) -> Option<String> {
    let mt = ch.materials.get(s.material)?;
    let (_, i) = mt.textures.iter().find(|(sl, _)| *sl == want)?;
    let n = ch.texture_name(*i)?.to_ascii_lowercase();
    (!n.starts_with("missing")).then_some(n)
}
#[test]
fn world147_decals() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let keys: Vec<String> = std::env::var("W147_KEYS").unwrap_or_else(|_| "keep".into()).split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
    let r: f32 = std::env::var("W147_R").ok().and_then(|v| v.parse().ok()).unwrap_or(10.0);
    let (mut same12, mut overl, mut overl_twin, mut dumped) = (0usize, 0usize, 0usize, 0usize);
    let mut decal_tex: std::collections::BTreeMap<String, usize> = Default::default();
    let list: Vec<String> = std::env::var("W147_LIST").unwrap_or_else(|_| "graf,keep,tag,sign".into()).split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
    let dupk: Vec<String> = std::env::var("W147_DUP").unwrap_or_else(|_| "graf".into()).split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect();
    let mut names: std::collections::BTreeMap<String, usize> = Default::default();
    let (mut anchor_n, mut dup_n, mut dup_uv) = (0usize, 0usize, 0usize);
    for (archive, entry) in packs.by_extension("bbchunk_xbox2") {
        let n = entry.name.to_ascii_lowercase();
        if !n.starts_with("sr_chunk") { continue; }
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let named: std::collections::HashSet<usize> = ch.objects.iter().filter_map(|o| o.instance).collect();
        let oname = |m: &sr_chunk::ChunkMesh| ch.objects.iter().find(|o| o.instance == Some(m.instance)).map(|o| o.name.clone()).unwrap_or_default();
        // per mesh: set of decal textures (slot, tex)
        let mut md: Vec<Vec<(u32, String)>> = Vec::new();
        for m in &ch.meshes {
            let mut v = Vec::new();
            for s in &m.submeshes {
                let a = slot(&ch, s, D1); let b = slot(&ch, s, D2);
                if let Some(a) = &a { *decal_tex.entry(a.clone()).or_default() += 1; v.push((1, a.clone())); }
                if let Some(b) = &b { v.push((2, b.clone())); }
                if a.is_some() && a == b {
                    same12 += 1;
                    if same12 <= 30 { println!("W147 SAME12 {n} mesh inst {} obj {:?} tex {:?} box {:.1?}", m.instance, oname(m), a, m.bounds_min); }
                }
            }
            md.push(v);
        }
        let ov = |a: &sr_chunk::ChunkMesh, b: &sr_chunk::ChunkMesh| (0..3).all(|k| a.bounds_min[k] <= b.bounds_max[k] + 0.05 && b.bounds_min[k] <= a.bounds_max[k] + 0.05);
        for i in 0..ch.meshes.len() {
            if md[i].is_empty() { continue; }
            for j in i + 1..ch.meshes.len() {
                if md[j].is_empty() || !ov(&ch.meshes[i], &ch.meshes[j]) { continue; }
                let common: Vec<&String> = md[i].iter().map(|x| &x.1).filter(|t| md[j].iter().any(|y| &y.1 == *t)).collect();
                if common.is_empty() { continue; }
                overl += 1;
                let (a, b) = (&ch.meshes[i], &ch.meshes[j]);
                let fa = ch.instances.get(a.instance).map_or(0, |x| x.flags); let fb = ch.instances.get(b.instance).map_or(0, |x| x.flags);
                let twin = (!named.contains(&a.instance) && fa & 0x8_0000 != 0) || (!named.contains(&b.instance) && fb & 0x8_0000 != 0);
                if twin { overl_twin += 1; }
                if overl <= 0 { println!("W147 OVERLAP {n} m{i} inst {} fl {fa:#x} named {} {:?} v{} | m{j} inst {} fl {fb:#x} named {} {:?} v{} | tex {:?} | {:.1?}..{:.1?}", a.instance, named.contains(&a.instance), oname(a), a.positions.len(), b.instance, named.contains(&b.instance), oname(b), b.positions.len(), common[0], a.bounds_min, a.bounds_max); }
            }
        }
        // anchors
        let anchors: Vec<[f32; 3]> = ch.meshes.iter().filter(|m| {
            let on = oname(m).to_ascii_lowercase();
            keys.iter().any(|k| on.contains(k.as_str()) || m.submeshes.iter().any(|s| ch.materials.get(s.material).is_some_and(|mt| mt.textures.iter().any(|(_, t)| ch.texture_name(*t).is_some_and(|t| t.to_ascii_lowercase().contains(k.as_str()))))))
        }).map(|m| [(m.bounds_min[0] + m.bounds_max[0]) * 0.5, (m.bounds_min[1] + m.bounds_max[1]) * 0.5, (m.bounds_min[2] + m.bounds_max[2]) * 0.5]).collect();
        for a in &anchors { anchor_n += 1; if anchor_n <= 80 { println!("W147 ANCHOR {n} at {:.1?}", a); } }
        // texture name list (all slots) matching W147_LIST substrings
        for (ti, t) in ch.textures.iter().enumerate() {
            let tl = t.to_ascii_lowercase();
            if list.iter().any(|k| tl.contains(k.as_str())) {
                let uses = ch.meshes.iter().filter(|m| m.submeshes.iter().any(|s| s.texture == Some(ti) || ch.materials.get(s.material).is_some_and(|mt| mt.textures.iter().any(|(_, i)| *i == ti)))).count();
                *names.entry(tl).or_default() += uses;
            }
        }
        // world147: coplanar duplicate triangles carrying the same graffiti texture (diffuse or decal slot) in two different (mesh, submesh)
        {
            let mut tris: Vec<(usize, usize, String, u8, [f32; 3], [f32; 3], [f32; 2], [glam::Vec3; 3], [[f32; 2]; 3])> = Vec::new();
            for (mi, m) in ch.meshes.iter().enumerate() {
                for (si, s) in m.submeshes.iter().enumerate() {
                    let mut ts: Vec<(String, u8)> = Vec::new();
                    if let Some(t) = s.texture.and_then(|t| ch.texture_name(t)) { ts.push((t.to_ascii_lowercase(), 0)); }
                    if let Some(t) = slot(&ch, s, D1) { ts.push((t, 1)); }
                    if let Some(t) = slot(&ch, s, D2) { ts.push((t, 2)); }
                    ts.retain(|(t, _)| dupk.iter().any(|k| t.contains(k.as_str())));
                    if ts.is_empty() { continue; }
                    let a = s.first_index as usize; let b = (a + s.index_count as usize).min(m.indices.len());
                    for t in m.indices[a.min(b)..b].chunks_exact(3) {
                        let p: Vec<glam::Vec3> = t.iter().map(|&i| glam::Vec3::from(m.positions[i as usize])).collect();
                        let n = (p[1] - p[0]).cross(p[2] - p[0]);
                        if n.length() < 1e-6 { continue; }
                        let c = (p[0] + p[1] + p[2]) / 3.0;
                        for (tn, sl) in &ts {
                            let set = match sl { 0 => &m.uvs, 1 => &m.uvs1, _ => &m.uvs2 };
                            let mut uv = [0.0f32; 2];
                            let mut uvs3 = [[0.0f32; 2]; 3];
                            for (q, &i) in t.iter().enumerate() { if let Some(v) = set.get(i as usize) { uv[0] += v[0] / 3.0; uv[1] += v[1] / 3.0; uvs3[q] = *v; } }
                            tris.push((mi, si, tn.clone(), *sl, c.to_array(), n.normalize().to_array(), uv, [p[0], p[1], p[2]], uvs3));
                        }
                    }
                }
            }
            let mut grid: std::collections::HashMap<(i32, i32, i32), Vec<usize>> = Default::default();
            let mut ex: Vec<(usize, usize, usize, usize)> = Vec::new();
            for (k, t) in tris.iter().enumerate() { grid.entry(((t.4[0] * 4.0).floor() as i32, (t.4[1] * 4.0).floor() as i32, (t.4[2] * 4.0).floor() as i32)).or_default().push(k); }
            let mut pairs: std::collections::BTreeMap<(usize, usize, usize, usize, String, u8, u8), (usize, f32)> = Default::default();
            for (k, t) in tris.iter().enumerate() {
                let g = ((t.4[0] * 4.0).floor() as i32, (t.4[1] * 4.0).floor() as i32, (t.4[2] * 4.0).floor() as i32);
                for dx in -1..=1 { for dy in -1..=1 { for dz in -1..=1 {
                    let Some(v) = grid.get(&(g.0 + dx, g.1 + dy, g.2 + dz)) else { continue };
                    for &j in v {
                        if j <= k { continue; }
                        let u = &tris[j];
                        if (u.0, u.1) == (t.0, t.1) || u.2 != t.2 { continue; }
                        let d = glam::Vec3::from(u.4).distance(glam::Vec3::from(t.4));
                        let nd = glam::Vec3::from(u.5).dot(glam::Vec3::from(t.5)).abs();
                        let same_v = t.7.iter().all(|a| u.7.iter().any(|b| a.distance(*b) < 0.03));
                        if d < 0.12 && nd > 0.95 && same_v { if ex.len() < 40 && !ex.iter().any(|e: &(usize, usize, usize, usize)| *e == (t.0, t.1, u.0, u.1)) { ex.push((t.0, t.1, u.0, u.1)); println!("W147 TRIUV {n} m{}.s{} {:.2?} uv {:.3?} | m{}.s{} uv {:.3?}", t.0, t.1, t.7, t.8, u.0, u.1, u.8); } let e = pairs.entry((t.0, t.1, u.0, u.1, t.2.clone(), t.3, u.3)).or_default(); e.0 += 1; e.1 += (t.6[0] - u.6[0]).abs() + (t.6[1] - u.6[1]).abs(); }
                    }
                }}}
            }
            for ((ma, sa, mb, sb, tn, la, lb), (c, uvd)) in pairs {
                if c < 2 { continue; }
                let uvd = uvd / c as f32;
                if uvd > 0.02 { dup_uv += 1; }
                let sfa = ch.meshes[ma].submeshes[sa].flags; let sfb = ch.meshes[mb].submeshes[sb].flags;
                let sha = ch.materials.get(ch.meshes[ma].submeshes[sa].material).map_or(0, |m| m.shader); let shb = ch.materials.get(ch.meshes[mb].submeshes[sb].material).map_or(0, |m| m.shader);
                let ofa = ch.objects.iter().find(|o| o.instance == Some(ch.meshes[ma].instance)).map_or(0, |o| o.flags); let ofb = ch.objects.iter().find(|o| o.instance == Some(ch.meshes[mb].instance)).map_or(0, |o| o.flags);
                println!("W147 DUPX {n} uvdiff {uvd:.3} sflags {sfa:#x}/{sfb:#x} shader {sha:08X}/{shb:08X} objflags {ofa:#x}/{ofb:#x} same_mesh {}", ma == mb);
                dup_n += 1;
                if dup_n > 400 { continue; }
                let (a, b) = (&ch.meshes[ma], &ch.meshes[mb]);
                let fa = ch.instances.get(a.instance).map_or(0, |x| x.flags); let fb = ch.instances.get(b.instance).map_or(0, |x| x.flags);
                println!("W147 DUPTRI {n} {c} tris {tn} | m{ma}.s{sa} slot{la} inst {} fl {fa:#x} named {} {:?} v{} | m{mb}.s{sb} slot{lb} inst {} fl {fb:#x} named {} {:?} v{} | at {:.1?}", a.instance, named.contains(&a.instance), oname(a), a.positions.len(), b.instance, named.contains(&b.instance), oname(b), b.positions.len(), a.bounds_min);
            }
        }
    }
    let mut top: Vec<_> = decal_tex.into_iter().collect(); top.sort_by(|a, b| b.1.cmp(&a.1));
    println!("W147 decal1 textures top: {:?}", &top[..top.len().min(40)]);
    println!("W147 names: {:?}", names);
    println!("W147 dup pairs {dup_n} with uv difference {dup_uv}");
    println!("W147 total same12 {same12} overlap {overl} overlap_with_unnamed_twin {overl_twin} near-dumped {dumped}");
}
