// SPDX-License-Identifier: Apache-2.0
//! move9: diagnostic. Which render triangles lie under given engine-space
//! points, and which MOPP collision triangles hit there.
//! `SR1_PACKFILES=... cargo test --release -p sr-collision --test hole_probe -- --ignored --nocapture`
//! Points via `HOLE_PROBE="x,z;x,z"` (default: the sidewalk curb corner near the prologue start).

use sr_collision::{extract, ray_triangle};

#[test]
#[ignore]
fn hole_probe() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    // HOLE_PROBE env, else ../../out/hole_probe_pts.txt (cargo runs tests in the crate dir), else the default.
    let pts: Vec<(f32, f32)> = std::env::var("HOLE_PROBE")
        .ok()
        .or_else(|| std::fs::read_to_string("../../out/hole_probe_pts.txt").ok().map(|s| s.trim().to_string()))
        .unwrap_or_else(|| "695,98;698,93;692.3,103;695.2,97.9;694,100".into())
        .split(';')
        .filter_map(|p| {
            let mut it = p.split(',').map(|v| v.trim().parse::<f32>());
            Some((it.next()?.ok()?, it.next()?.ok()?))
        })
        .collect();
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let mut seen = std::collections::HashSet::new();
    for a in &packs.archives {
        for e in &a.entries {
            if !e.extension().eq_ignore_ascii_case("bbchunk_xbox2") || !seen.insert(e.name.to_ascii_lowercase()) {
                continue;
            }
            let Ok(data) = a.read(e) else { continue };
            let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
            let Ok(chunk) = sr_chunk::parse(&data) else { continue };
            let (mn, mx) = (chunk.bounds_min, chunk.bounds_max);
            if !pts.iter().any(|&(x, z)| x >= mn[0] - 2.0 && x <= mx[0] + 2.0 && z >= mn[2] - 2.0 && z <= mx[2] + 2.0) {
                continue;
            }
            let (cm, rep) = match extract(&data) {
                Ok(x) => x,
                Err(err) => {
                    println!("{}: extract error {err}", e.name);
                    continue;
                }
            };
            let (co, cs) = l.collision;
            let blocks = sr_collision::mopp::blocks(&data[co..co + cs]).unwrap_or_default();
            let has: Vec<bool> = blocks.iter().map(|b| !b.code.is_empty()).collect();
            let vbk: Vec<Option<u32>> = l.meshes.iter().map(|m| m.submeshes.first().map(|s| s.vb)).collect();
            let canon: Vec<usize> = vbk.iter().map(|v| vbk.iter().position(|w| w == v).unwrap_or(0)).collect();
            println!("== {} bounds {:?}..{:?} mopp tris {} rep {:?}", e.name, mn, mx, cm.triangle_count(), rep);
            for &(x, z) in &pts {
                let o = [x, 60.0, z];
                let d = [0.0, -1.0, 0.0];
                let mut coll: Vec<(f32, u32)> = Vec::new();
                for t in 0..cm.triangle_count() {
                    if let Some(h) = ray_triangle(o, d, cm.triangle(t)) {
                        coll.push((60.0 - h, cm.instances[t]));
                    }
                }
                coll.sort_by(|a, b| b.0.total_cmp(&a.0));
                println!("  pt ({x},{z}) collision hits (y, inst): {:?}", coll);
                for (mi, m) in chunk.meshes.iter().enumerate() {
                    for (si, s) in m.submeshes.iter().enumerate() {
                        let a0 = s.first_index as usize;
                        let e0 = (a0 + s.index_count as usize).min(m.indices.len());
                        for t in m.indices[a0.min(e0)..e0].chunks_exact(3) {
                            let tri = [0, 1, 2].map(|k| m.positions[t[k] as usize]);
                            let Some(h) = ray_triangle(o, d, tri) else { continue };
                            let ii = m.instance;
                            let inst = &chunk.instances[ii];
                            let me = inst.mesh;
                            let lm = &l.meshes[me];
                            let c = canon.get(me).copied().unwrap_or(me);
                            let same = l.meshes.get(c).and_then(|q| q.submeshes.first()).map(|s| &s.batches)
                                == lm.submeshes.first().map(|s| &s.batches);
                            let name = chunk.objects.iter().find(|ob| ob.instance == Some(ii)).map(|ob| ob.name.as_str()).unwrap_or("-");
                            let tex = s.texture.and_then(|t| chunk.texture_name(t)).unwrap_or("-");
                            println!(
                                "    render y {:.3} cmesh {mi} sub {si}/{} sflags {:#x} mat {} tex {tex} inst {ii} iflags {:#x} entry {me} nsub {} vb {:?} ownMopp {} canon {c} canonMopp {} sameBatches {same} obj {name}",
                                60.0 - h,
                                m.submeshes.len(),
                                s.flags,
                                s.material,
                                inst.flags,
                                lm.submeshes.len(),
                                vbk[me],
                                has.get(me).copied().unwrap_or(false),
                                has.get(c).copied().unwrap_or(false),
                            );
                        }
                    }
                }
            }
        }
    }
}

/// move9: per-batch MOPP key coverage of one mesh entry. `ENTRY_PROBE=sr_chunk02:1762`
#[test]
#[ignore]
fn entry_probe() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let spec = std::env::var("ENTRY_PROBE").unwrap_or_else(|_| "sr_chunk02:1762".into());
    let (cname, ent) = spec.split_once(':').unwrap_or(("sr_chunk02", "1762"));
    let ent: usize = ent.parse().unwrap_or(1762);
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let data = packs.read(&format!("{cname}.bbchunk_xbox2")).expect("chunk");
    let l = sr_chunk::layout::walk(&data).expect("layout");
    let (co, cs) = l.collision;
    let blocks = sr_collision::mopp::blocks(&data[co..co + cs]).expect("blocks");
    let m = &l.meshes[ent];
    let s = &m.submeshes[0];
    let vb = &l.vbs[s.vb as usize];
    println!("entry {ent}: vb {} verts {} indices {} batches {}", s.vb, vb.vertex_count, vb.index_count, s.batches.len());
    let b = &blocks[ent];
    println!("  block offset {:?} scale {:?} code {} bytes", b.offset, b.scale, b.code.len());
    let mut keys = sr_collision::mopp::keys(b.code).expect("keys");
    keys.sort_unstable();
    keys.dedup();
    println!("  keys {} min {:#x} max {:#x}", keys.len(), keys.first().copied().unwrap_or(0), keys.last().copied().unwrap_or(0));
    let mut per: std::collections::BTreeMap<u32, (usize, u32, u32)> = Default::default();
    for &k in &keys {
        let e = per.entry(k >> 16).or_insert((0, u32::MAX, 0));
        e.0 += 1;
        e.1 = e.1.min(k & 0xFFFF);
        e.2 = e.2.max(k & 0xFFFF);
    }
    for (bi, &(first, count, mat)) in s.batches.iter().enumerate() {
        println!("  batch {bi}: first {first} count {count} mat {mat} keys(n,min,max) {:?}", per.get(&(bi as u32)));
    }
    // strip map per batch: '.' degenerate, 'K' keyed, 'u' unkeyed non-degenerate
    let ib: Vec<u16> = vb.index_offset.map(|at| data[at..at + 2 * vb.index_count].chunks_exact(2).map(|b| u16::from_be_bytes([b[0], b[1]])).collect()).unwrap_or_default();
    let ks: std::collections::HashSet<u32> = keys.iter().copied().collect();
    for (bi, &(first, count, _)) in s.batches.iter().enumerate() {
        let mut line = String::new();
        let mut kk = 0;
        for at in first as usize..(first as usize + count as usize).saturating_sub(2) {
            let t = [ib[at], ib[at + 1], ib[at + 2]];
            let deg = t[0] == t[1] || t[1] == t[2] || t[0] == t[2];
            let keyed = ks.contains(&(((bi as u32) << 16) | at as u32));
            if keyed { kk += 1; }
            line.push(if deg { if keyed { 'D' } else { '.' } } else if keyed { 'K' } else { 'u' });
        }
        println!("  strip {bi} ({kk} keyed): {line}");
    }
    for (bi, v) in &per {
        if *bi as usize >= s.batches.len() {
            println!("  keys for batch {bi} beyond batch list: {v:?}");
        }
    }
}

/// move9: which MOPP code bytes the key walk never reaches (unreached = possibly missed subtrees).
fn cover(code: &[u8], mut i: usize, seen: &mut Vec<u8>, depth: usize) {
    if depth > 256 { return; }
    let b = |at: usize| code.get(at).copied().unwrap_or(0) as usize;
    let be16 = |at: usize| b(at) << 8 | b(at + 1);
    loop {
        if i >= code.len() { return; }
        let op = code[i];
        let len = match op {
            0x30..=0x4F | 0x00 => 1, 0x50 => 2, 0x51 => 3, 0x52 => 4, 0x53 => 5,
            0x05 => 2, 0x06 => 3, 0x07 => 4, 0x08 => 5, 0x09 => 2, 0x0A => 3, 0x0B => 5,
            0x01..=0x04 => 4, 0x10..=0x1C => 4, 0x23..=0x25 => 7, 0x20..=0x22 | 0x26..=0x28 => 3, 0x29..=0x2B => 7, _ => 1,
        };
        for k in i..(i + len).min(code.len()) { seen[k] = seen[k].max(1); }
        seen[i] = 2;
        match op {
            0x30..=0x53 | 0x00 => return,
            0x05 => i += 2 + b(i + 1),
            0x06 => i += 3 + be16(i + 1),
            0x07 => i += 4 + (b(i + 1) << 16 | be16(i + 2)),
            0x08 => i += 5 + (be16(i + 1) << 16 | be16(i + 3)),
            0x10..=0x1C => { cover(code, i + 4, seen, depth + 1); i += 4 + b(i + 3); }
            0x20..=0x22 => { cover(code, i + 3, seen, depth + 1); i += 3 + b(i + 2); }
            0x23..=0x25 => { cover(code, i + 7 + be16(i + 3), seen, depth + 1); i += 7 + be16(i + 5); }
            0x01..=0x0B | 0x20..=0x2B => i += len,
            _ => return,
        }
    }
}

#[test]
#[ignore]
fn mopp_coverage() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let spec = std::env::var("ENTRY_PROBE").unwrap_or_else(|_| "sr_chunk02:1762".into());
    let (cname, ent) = spec.split_once(':').unwrap_or(("sr_chunk02", "1762"));
    let ent: usize = ent.parse().unwrap_or(1762);
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let data = packs.read(&format!("{cname}.bbchunk_xbox2")).expect("chunk");
    let l = sr_chunk::layout::walk(&data).expect("layout");
    let (co, cs) = l.collision;
    let blocks = sr_collision::mopp::blocks(&data[co..co + cs]).expect("blocks");
    let code = blocks[ent].code;
    let mut seen = vec![0u8; code.len()];
    cover(code, 0, &mut seen, 0);
    let un = seen.iter().filter(|&&v| v == 0).count();
    println!("entry {ent}: code {} bytes, unreached {un}", code.len());
    let mut i = 0;
    let mut shown = 0;
    while i < code.len() && shown < 40 {
        if seen[i] == 0 {
            let s = i;
            while i < code.len() && seen[i] == 0 { i += 1; }
            let hex: Vec<String> = code[s..i.min(s + 24)].iter().map(|b| format!("{b:02x}")).collect();
            let ctx: Vec<String> = (s.saturating_sub(24)..s).map(|k| format!("{}{:02x}", if seen[k] == 2 { "|" } else { "" }, code[k])).collect();
            println!("  unreached {s:#x}..{i:#x} ({} B) after [{}]: {}", i - s, ctx.join(" "), hex.join(" "));
            shown += 1;
        } else { i += 1; }
    }
    // whole chunk: total unreached bytes over all blocks
    let mut tot = 0usize; let mut totc = 0usize;
    for b in &blocks { let mut s = vec![0u8; b.code.len()]; if !b.code.is_empty() { cover(b.code, 0, &mut s, 0); } tot += s.iter().filter(|&&v| v == 0).count(); totc += b.code.len(); }
    println!("chunk {cname}: unreached {tot} of {totc} code bytes");
}

/// move9: city-wide audit. For every upward-facing render triangle textured as
/// sidewalk/curb/road (texture name contains sidewk|sidewalk|curb|road|street|ter_),
/// cast a ray down from its centroid + 0.3 m and require a collision hit within 0.35 m.
#[test]
#[ignore]
fn sidewalk_audit() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let mut seen = std::collections::HashSet::new();
    let (mut tot, mut miss) = (0usize, 0usize);
    for a in &packs.archives {
        for e in &a.entries {
            let lname = e.name.to_ascii_lowercase();
            if !lname.ends_with(".bbchunk_xbox2") || !lname.starts_with("sr_chunk") || lname.contains("_al.") || !seen.insert(lname.clone()) {
                continue;
            }
            let Ok(data) = a.read(e) else { continue };
            let Ok(chunk) = sr_chunk::parse(&data) else { continue };
            let Ok((cm, _)) = extract(&data) else { continue };
            // 2 m grid of collision triangles
            let cell = |x: f32, z: f32| ((x / 2.0).floor() as i32, (z / 2.0).floor() as i32);
            let mut grid: std::collections::HashMap<(i32, i32), Vec<u32>> = Default::default();
            for t in 0..cm.triangle_count() {
                let tr = cm.triangle(t);
                let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                for v in tr { x0 = x0.min(v[0]); x1 = x1.max(v[0]); z0 = z0.min(v[2]); z1 = z1.max(v[2]); }
                if x1 - x0 > 400.0 || z1 - z0 > 400.0 { continue; }
                let (a0, b0) = cell(x0, z0);
                let (a1, b1) = cell(x1, z1);
                for i in a0..=a1 { for j in b0..=b1 { grid.entry((i, j)).or_default().push(t as u32); } }
            }
            let (mut ct, mut cmiss) = (0usize, 0usize);
            let mut ex: Vec<String> = Vec::new();
            for m in &chunk.meshes {
                let flags = chunk.instances.get(m.instance).map_or(0, |i| i.flags);
                if flags & sr_collision::INSTANCE_NO_COLLISION_MASK != 0 { continue; }
                for s in &m.submeshes {
                    if s.flags & (sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_FX | sr_chunk::SUBMESH_HELPER) != 0 { continue; }
                    let tex = s.texture.and_then(|t| chunk.texture_name(t)).unwrap_or("").to_ascii_lowercase();
                    if !["sidewk", "sidewalk", "curb", "road", "street", "ter_"].iter().any(|k| tex.contains(k)) { continue; }
                    let a0 = s.first_index as usize;
                    let e0 = (a0 + s.index_count as usize).min(m.indices.len());
                    for t in m.indices[a0.min(e0)..e0].chunks_exact(3) {
                        let [p, q, r] = [0, 1, 2].map(|k| m.positions[t[k] as usize]);
                        let u = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                        let v = [r[0] - p[0], r[1] - p[1], r[2] - p[2]];
                        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                        if len < 0.02 || n[1].abs() / len < 0.7 { continue; } // area > 0.01 m2, flat-ish
                        let c = [(p[0] + q[0] + r[0]) / 3.0, (p[1] + q[1] + r[1]) / 3.0, (p[2] + q[2] + r[2]) / 3.0];
                        ct += 1;
                        let o = [c[0], c[1] + 0.3, c[2]];
                        let hit = grid.get(&cell(c[0], c[2])).is_some_and(|l| {
                            l.iter().any(|&ti| ray_triangle(o, [0.0, -1.0, 0.0], cm.triangle(ti as usize)).is_some_and(|h| h <= 0.65))
                        });
                        if !hit {
                            cmiss += 1;
                            if ex.len() < 6 { ex.push(format!("({:.1},{:.2},{:.1}) {tex} area {:.2}", c[0], c[1], c[2], len / 2.0)); }
                        }
                    }
                }
            }
            tot += ct;
            miss += cmiss;
            println!("{lname}: ground tris {ct}, uncovered {cmiss} ({:.2}%) e.g. {:?}", 100.0 * cmiss as f32 / ct.max(1) as f32, ex);
        }
    }
    println!("TOTAL ground tris {tot}, uncovered {miss} ({:.3}%)", 100.0 * miss as f32 / tot.max(1) as f32);
}

/// world32 (user s32 item 7: "some places on the map have no collider on the roads"):
/// every chunk (no name / texture filter, flagged instances too), every flat upward render
/// triangle > 0.5 m2: ray down from centroid + 0.3 m against MOPP + col18 solid extras, hit
/// within 0.65 m. Uncovered area grouped per chunk / texture / instance flags.
/// `cargo test --release -p sr-collision --test hole_probe road_audit32 -- --ignored --nocapture`
#[test]
#[ignore]
fn road_audit32() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let mut seen = std::collections::HashSet::new();
    let mut by_tex: std::collections::HashMap<(String, u32), (f32, usize, String)> = Default::default();
    let mut fails = Vec::new();
    let mut samples: Vec<([f32; 3], f32, String, String, u32)> = Vec::new();
    let (mut tot_a, mut miss_a) = (0.0f64, 0.0f64);
    for a in &packs.archives {
        for e in &a.entries {
            let lname = e.name.to_ascii_lowercase();
            if !lname.ends_with(".bbchunk_xbox2") || !(lname.starts_with("sr_chunk") || lname.starts_with("sr_hwy")) || lname.contains("_al.") || !seen.insert(lname.clone()) {
                continue;
            }
            let Ok(data) = a.read(e) else { fails.push(format!("{lname}: read")); continue };
            let chunk = match sr_chunk::parse(&data) { Ok(c) => c, Err(err) => { fails.push(format!("{lname}: parse {err}")); continue } };
            let mut cm = match extract(&data) {
                Ok((c, rep)) => {
                    if rep.unresolved_keys > 0 || rep.multi_submesh_meshes > 0 {
                        println!("REP {lname}: unresolved keys {} multi-submesh {}", rep.unresolved_keys, rep.multi_submesh_meshes);
                    }
                    c
                }
                Err(err) => { fails.push(format!("{lname}: extract {err} (game uses render fallback)")); continue }
            };
            if let Ok(l) = sr_chunk::layout::walk(&data) && let Ok(ex) = sr_collision::extract_extras(&data, &l) {
                sr_collision::append(&mut cm, &ex.solid);
            }
            let cell = |x: f32, z: f32| ((x / 2.0).floor() as i32, (z / 2.0).floor() as i32);
            let mut grid: std::collections::HashMap<(i32, i32), Vec<u32>> = Default::default();
            for t in 0..cm.triangle_count() {
                let tr = cm.triangle(t);
                let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                for v in tr { x0 = x0.min(v[0]); x1 = x1.max(v[0]); z0 = z0.min(v[2]); z1 = z1.max(v[2]); }
                if x1 - x0 > 400.0 || z1 - z0 > 400.0 { continue; }
                let (a0, b0) = cell(x0, z0);
                let (a1, b1) = cell(x1, z1);
                for i in a0..=a1 { for j in b0..=b1 { grid.entry((i, j)).or_default().push(t as u32); } }
            }
            let (mut ca, mut cmiss) = (0.0f32, 0.0f32);
            for m in &chunk.meshes {
                let flags = chunk.instances.get(m.instance).map_or(0, |i| i.flags);
                for s in &m.submeshes {
                    if s.flags & (sr_chunk::SUBMESH_WATER | sr_chunk::SUBMESH_FX) != 0 { continue; }
                    let tex = s.texture.and_then(|t| chunk.texture_name(t)).unwrap_or("").to_ascii_lowercase();
                    let a0 = s.first_index as usize;
                    let e0 = (a0 + s.index_count as usize).min(m.indices.len());
                    for t in m.indices[a0.min(e0)..e0].chunks_exact(3) {
                        let [p, q, r] = [0, 1, 2].map(|k| m.positions.get(t[k] as usize).copied().unwrap_or([0.0; 3]));
                        let u = [q[0] - p[0], q[1] - p[1], q[2] - p[2]];
                        let v = [r[0] - p[0], r[1] - p[1], r[2] - p[2]];
                        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                        if len < 1.0 || len > 2000.0 || n[1].abs() / len < 0.9 { continue; }
                        // Top faces only (vertex normals up): deck undersides need no collider.
                        let ny: f32 = [0, 1, 2].iter().map(|&k| m.normals.get(t[k] as usize).map_or(0.0, |v| v[1])).sum();
                        if ny < 1.5 { continue; }
                        if flags & 0x4C7 != 0 && !["street", "road", "asphalt", "sidewlk", "sidewalk", "curb", "freeway", "concrete", "ter_"].iter().any(|k| tex.contains(k)) { continue; }
                        let area = len / 2.0;
                        let c = [(p[0] + q[0] + r[0]) / 3.0, (p[1] + q[1] + r[1]) / 3.0, (p[2] + q[2] + r[2]) / 3.0];
                        ca += area;
                        let o = [c[0], c[1] + 0.3, c[2]];
                        let hit = grid.get(&cell(c[0], c[2])).is_some_and(|l| {
                            l.iter().any(|&ti| ray_triangle(o, [0.0, -1.0, 0.0], cm.triangle(ti as usize)).is_some_and(|h| h <= 0.65))
                                || l.iter().any(|&ti| ray_triangle(o, [0.0, 1.0, 0.0], cm.triangle(ti as usize)).is_some_and(|h| h <= 0.35))
                        });
                        if !hit {
                            if !lname.starts_with("sr_hwy") { samples.push((c, area, lname.clone(), tex.clone(), flags & 0x4C7)); }
                            cmiss += area;
                            let en = by_tex.entry((tex.clone(), flags & 0x4C7)).or_insert((0.0, 0, String::new()));
                            en.0 += area;
                            en.1 += 1;
                            if en.2.len() < 160 { en.2.push_str(&format!("{lname}({:.0},{:.1},{:.0}) ", c[0], c[1], c[2])); }
                        }
                    }
                }
            }
            tot_a += ca as f64;
            miss_a += cmiss as f64;
            if cmiss > 300.0 {
                println!("CHUNK {lname}: flat area {ca:.0} m2, uncovered {cmiss:.0} m2 ({:.1}%)", 100.0 * cmiss / ca.max(1.0));
            }
        }
    }
    let mut v: Vec<_> = by_tex.into_iter().collect();
    v.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    for ((tex, fl), (area, n, ex)) in v.iter().take(60) {
        println!("TEX {tex:<32} flags {fl:#05x}: {area:.0} m2 in {n} tris e.g. {ex}");
    }
    // Which uncovered exterior samples does a highway chunk's collision cover?
    let mut hw_cov: std::collections::BTreeMap<String, (f32, f32)> = Default::default();
    let mut hseen = std::collections::HashSet::new();
    let mut hwys = Vec::new();
    for a in &packs.archives {
        for e in &a.entries {
            let ln = e.name.to_ascii_lowercase();
            if ln.starts_with("sr_hwy") && ln.ends_with(".bbchunk_xbox2") && !ln.contains("_al.") && hseen.insert(ln.clone()) && let Ok(d) = a.read(e) && let Ok((cm, _)) = extract(&d) {
                let mut g: std::collections::HashMap<(i32, i32), Vec<u32>> = Default::default();
                for t in 0..cm.triangle_count() {
                    let tr = cm.triangle(t);
                    let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                    for v in tr { x0 = x0.min(v[0]); x1 = x1.max(v[0]); z0 = z0.min(v[2]); z1 = z1.max(v[2]); }
                    if x1 - x0 > 400.0 || z1 - z0 > 400.0 { continue; }
                    for i in (x0 / 4.0).floor() as i32..=(x1 / 4.0).floor() as i32 { for j in (z0 / 4.0).floor() as i32..=(z1 / 4.0).floor() as i32 { g.entry((i, j)).or_default().push(t as u32); } }
                }
                hwys.push((cm, g));
            }
        }
    }
    // Any OTHER exterior / variant chunk's collision covering the sample (neighbour overlap)?
    let mut other = vec![false; samples.len()];
    let mut oseen = std::collections::HashSet::new();
    for a in &packs.archives {
        for e in &a.entries {
            let ln = e.name.to_ascii_lowercase();
            if !ln.starts_with("sr_chunk") || !ln.ends_with(".bbchunk_xbox2") || ln.contains("_al.") || !oseen.insert(ln.clone()) { continue; }
            let Ok(d) = a.read(e) else { continue };
            let Ok((cm, _)) = extract(&d) else { continue };
            let idx: Vec<usize> = (0..samples.len()).filter(|&k| !other[k] && samples[k].2 != ln && { let c = samples[k].0; c[0] >= cm.bounds_min[0] && c[0] <= cm.bounds_max[0] && c[2] >= cm.bounds_min[2] && c[2] <= cm.bounds_max[2] }).collect();
            if idx.is_empty() { continue; }
            let mut g: std::collections::HashMap<(i32, i32), Vec<u32>> = Default::default();
            for t in 0..cm.triangle_count() {
                let tr = cm.triangle(t);
                let (mut x0, mut x1, mut z0, mut z1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
                for v in tr { x0 = x0.min(v[0]); x1 = x1.max(v[0]); z0 = z0.min(v[2]); z1 = z1.max(v[2]); }
                if x1 - x0 > 400.0 || z1 - z0 > 400.0 { continue; }
                for i in (x0 / 4.0).floor() as i32..=(x1 / 4.0).floor() as i32 { for j in (z0 / 4.0).floor() as i32..=(z1 / 4.0).floor() as i32 { g.entry((i, j)).or_default().push(t as u32); } }
            }
            for k in idx {
                let c = samples[k].0;
                let o = [c[0], c[1] + 0.3, c[2]];
                if g.get(&((c[0] / 4.0).floor() as i32, (c[2] / 4.0).floor() as i32)).is_some_and(|l| l.iter().any(|&t| ray_triangle(o, [0.0, -1.0, 0.0], cm.triangle(t as usize)).is_some_and(|h| h <= 0.65))) {
                    other[k] = true;
                }
            }
        }
    }
    let mut real: std::collections::BTreeMap<String, (f32, String)> = Default::default();
    for (k, (c, area, ln, tex, fl)) in samples.iter().enumerate() {
        let o = [c[0], c[1] + 0.3, c[2]];
        let key = ((c[0] / 4.0).floor() as i32, (c[2] / 4.0).floor() as i32);
        let cov = hwys.iter().any(|(cm, g)| g.get(&key).is_some_and(|l| l.iter().any(|&t| ray_triangle(o, [0.0, -1.0, 0.0], cm.triangle(t as usize)).is_some_and(|h| h <= 0.65))));
        let en = hw_cov.entry(format!("{ln} {tex} {fl:#05x}")).or_insert((0.0, 0.0));
        en.0 += area;
        if cov { en.1 += area; }
        if !cov && !other[k] {
            let r = real.entry(format!("{ln} {tex} {fl:#05x}")).or_insert((0.0, String::new()));
            r.0 += area;
            if r.1.len() < 120 { r.1.push_str(&format!("({:.0},{:.1},{:.0}) ", c[0], c[1], c[2])); }
        } else if cov && !other[k] {
            let r = real.entry(format!("HWYONLY {ln} {tex} {fl:#05x}")).or_insert((0.0, String::new()));
            r.0 += area;
            if r.1.len() < 120 { r.1.push_str(&format!("({:.0},{:.1},{:.0}) ", c[0], c[1], c[2])); }
        }
    }
    let mut hv: Vec<_> = hw_cov.into_iter().filter(|(_, v)| v.0 > 200.0).collect();
    hv.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    for (k, (a, c)) in hv.iter().take(50) {
        println!("UNCOV {k}: {a:.0} m2, covered by sr_hwy collision {c:.0} m2");
    }
    let mut rv: Vec<_> = real.into_iter().filter(|(_, v)| v.0 > 150.0).collect();
    rv.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
    for (k, (a, ex)) in rv.iter().take(60) {
        println!("HOLE {k}: {a:.0} m2 e.g. {ex}");
    }
    for f in &fails {
        println!("FAIL {f}");
    }
    println!("TOTAL flat area {tot_a:.0} m2, uncovered {miss_a:.0} m2 ({:.2}%)", 100.0 * miss_a / tot_a.max(1.0));
}

/// world32: which dynamic *door* objects keep / lose their collider (door_leaf_ok vs doors.rs log).
/// `cargo test --release -p sr-collision --test hole_probe door_leaf32 -- --ignored --nocapture`
#[test]
#[ignore]
fn door_leaf32() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let mut hist: std::collections::BTreeMap<(bool, String), usize> = Default::default();
    for name in ["sr_chunk02", "sr_chunk04b", "sr_chunk05", "sr_chunk12", "sr_chunk14", "sr_chunk18", "sr_chunk34", "sr_chunk02_liquor", "sr_chunk03", "sr_chunk06"] {
        let Ok(d) = packs.read(&format!("{name}.bbchunk_xbox2")) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&d) else { continue };
        for s in &l.static_records {
            let n = s.name.to_ascii_lowercase();
            if !n.contains("door") || n.contains("garage") || n.contains("safe") { continue; }
            let of = d.get(s.at + 32..s.at + 36).map_or(0, |b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]));
            if of & 0x2000 == 0 { continue; }
            let Some(i) = d.get(s.at + 60..s.at + 64).map(|b| i32::from_be_bytes([b[0], b[1], b[2], b[3]])) else { continue };
            if i < 0 { continue; }
            let ok = sr_collision::door_leaf_ok(&d, &l, i as usize);
            let stem: String = s.name.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
            *hist.entry((ok, stem)).or_default() += 1;
        }
    }
    for ((ok, n), c) in hist {
        println!("DOORLEAF {} {n} x{c}", if ok { "SWING(no collider)" } else { "BAKED(keeps collider)" });
    }
}
