// SPDX-License-Identifier: Apache-2.0
//! interior54: how interior chunks are shaded. INT54_CHUNKS=a,b (default thrift/gunshop/liquor/clothing + sr_chunk02).
//! Prints materials (shader, slots, consts), VB strides/uv sets, the u32 at vertex +16 ("tangent" or colour?),
//! table100 records, floor materials (up-facing tris, area) and chunk lights.
use std::collections::BTreeMap;

fn be32(d: &[u8], o: usize) -> u32 { u32::from_be_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]) }
fn bef(d: &[u8], o: usize) -> f32 { f32::from_bits(be32(d, o)) }

#[test]
fn int54_dump() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { eprintln!("no packs"); return };
    let list = std::env::var("INT54_CHUNKS").unwrap_or_else(|_| "sr_chunk04_cs,sr_chunk02_gunshop,sr_chunk02_liquor,sr_chunk10_cs".into());
    for cn in list.split(',') {
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("I54 {cn}: not found"); continue };
        let l = match sr_chunk::layout::walk(&d) { Ok(l) => l, Err(e) => { println!("I54 {cn}: walk {e}"); continue } };
        let ch = sr_chunk::parse(&d).unwrap();
        println!("I54 CHUNK {cn} vbs {} mats {} meshes {} inst {} t100 {} @ {:#x}", l.vbs.len(), l.materials.len(), l.meshes.len(), l.instance_count, l.table100_count, l.table100_at);
        for (i, m) in ch.materials.iter().enumerate() {
            let tx: Vec<String> = m.textures.iter().map(|(s, t)| format!("{s:08X}={}", ch.textures.get(*t).map(String::as_str).unwrap_or("?"))).collect();
            let cs: Vec<String> = m.consts.iter().map(|(k, v)| format!("{k:08X}={:.3},{:.3},{:.3},{:.3}", v[0], v[1], v[2], v[3])).collect();
            println!("I54 MAT {cn} #{i} sh {:08X} nm {:08X} tex [{}] consts [{}]", m.shader, m.name_hash, tx.join(" "), cs.join(" "));
        }
        for (i, vb) in l.vbs.iter().enumerate() {
            let Some(off) = vb.vertex_offset else { continue };
            if vb.stride < 24 { println!("I54 VB {cn} #{i} stride {} n {}", vb.stride, vb.vertex_count); continue; }
            let mut distinct = std::collections::HashSet::new();
            let mut bytes = [[0u64; 4]; 1];
            let n = vb.vertex_count;
            let mut sample = Vec::new();
            for k in 0..n {
                let w = be32(&d, off + k * vb.stride + 16);
                distinct.insert(w);
                for b in 0..4 { bytes[0][b] += ((w >> (24 - 8 * b)) & 0xFF) as u64; }
                if k < 6 { sample.push(format!("{w:08X}")); }
            }
            let avg: Vec<u64> = bytes[0].iter().map(|s| s / n.max(1) as u64).collect();
            println!("I54 VB {cn} #{i} stride {} uvsets {} fmt {} n {} w16 distinct {} avgbytes {:?} sample {}", vb.stride, vb.uv_sets, vb.format, n, distinct.len(), avg, sample.join(" "));
        }
        for i in 0..l.table100_count.min(6) {
            let o = l.table100_at + i * 100;
            let f: Vec<String> = (0..25).map(|k| { let w = be32(&d, o + 4 * k); let x = f32::from_bits(w); if x.is_finite() && x.abs() < 1e5 && (x == 0.0 || x.abs() > 1e-4) { format!("{x:.3}") } else { format!("#{w:08X}") } }).collect();
            println!("I54 T100 {cn} #{i} {}", f.join(" "));
        }
        let _ = bef;
        // floor materials: up-facing tris, area by material over the merged mesh (engine space)
        let m = ch.merged();
        let mut floor: BTreeMap<usize, (f32, f32, f32, [f32; 4])> = BTreeMap::new();
        for s in &m.submeshes {
            let a = s.first_index as usize; let b = a + s.index_count as usize;
            for t in m.indices[a..b].chunks_exact(3) {
                let p = |i: u32| m.positions[i as usize];
                let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
                let e1 = [p1[0]-p0[0], p1[1]-p0[1], p1[2]-p0[2]]; let e2 = [p2[0]-p0[0], p2[1]-p0[1], p2[2]-p0[2]];
                let c = [e1[1]*e2[2]-e1[2]*e2[1], e1[2]*e2[0]-e1[0]*e2[2], e1[0]*e2[1]-e1[1]*e2[0]];
                let len = (c[0]*c[0]+c[1]*c[1]+c[2]*c[2]).sqrt();
                if len < 1e-6 || c[1] / len < 0.9 { continue; }
                let e = floor.entry(s.material).or_insert((0.0, f32::MAX, f32::MIN, [f32::MAX, f32::MIN, f32::MAX, f32::MIN]));
                e.0 += len * 0.5; e.1 = e.1.min(p0[1]); e.2 = e.2.max(p0[1]);
                for q in [t[0], t[1], t[2]] { let u = m.uvs[q as usize]; e.3[0] = e.3[0].min(u[0]); e.3[1] = e.3[1].max(u[0]); e.3[2] = e.3[2].min(u[1]); e.3[3] = e.3[3].max(u[1]); }
            }
        }
        for (mat, (area, y0, y1, uv)) in floor.iter().filter(|f| f.1 .0 > 2.0) {
            let sub = m.submeshes.iter().find(|s| s.material == *mat).unwrap();
            let tn = sub.texture.and_then(|i| ch.textures.get(i)).map(String::as_str).unwrap_or("-");
            println!("I54 FLOOR {cn} mat #{mat} sh {:08X} area {area:.1} y {y0:.2}..{y1:.2} uv0 u {:.2}..{:.2} v {:.2}..{:.2} flags {} tex {tn}", ch.materials[*mat].shader, uv[0], uv[1], uv[2], uv[3], sub.flags);
        }
        match sr_chunk::lights::parse_with(&d, &l) {
            Ok((lights, glares)) => {
                println!("I54 LIGHTS {cn} {} glares {}", lights.len(), glares.len());
                for li in &lights { println!("I54 LIGHT {cn} {:?} flags {:08X} col {:?} int {:.2} pos {:?} dir {:?} spot {} cone {:?} att {:?} parent {:?}", li.name, li.flags, li.color, li.intensity, li.position, li.direction, li.spot, li.cone, li.atten, li.parent); }
            }
            Err(e) => println!("I54 LIGHTS {cn} err {e}"),
        }
    }
}

/// INT54_MAT=chunk:mat[,chunk:mat]: meshes using a material (instance, object name, bbox, tris, area, uv ranges).
#[test]
fn int54_mat() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let list = std::env::var("INT54_MAT").unwrap_or_else(|_| "sr_chunk04_cs:9,sr_chunk04_cs:112".into());
    for item in list.split(',') {
        let Some((cn, mi)) = item.split_once(':') else { continue };
        let Ok(want) = mi.parse::<usize>() else { continue };
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for (k, m) in ch.meshes.iter().enumerate() {
            for s in m.submeshes.iter().filter(|s| s.material == want) {
                let a = s.first_index as usize; let b = a + s.index_count as usize;
                let mut area = 0.0f32; let mut lo = [f32::MAX; 3]; let mut hi = [f32::MIN; 3];
                let mut uvlo = [[f32::MAX; 2]; 3]; let mut uvhi = [[f32::MIN; 2]; 3];
                for t in m.indices[a..b].chunks_exact(3) {
                    let p = |i: u32| m.positions[i as usize];
                    let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
                    let e1 = [p1[0]-p0[0], p1[1]-p0[1], p1[2]-p0[2]]; let e2 = [p2[0]-p0[0], p2[1]-p0[1], p2[2]-p0[2]];
                    let c = [e1[1]*e2[2]-e1[2]*e2[1], e1[2]*e2[0]-e1[0]*e2[2], e1[0]*e2[1]-e1[1]*e2[0]];
                    area += (c[0]*c[0]+c[1]*c[1]+c[2]*c[2]).sqrt() * 0.5;
                    for &q in t { let v = m.positions[q as usize]; for j in 0..3 { lo[j] = lo[j].min(v[j]); hi[j] = hi[j].max(v[j]); }
                        for (u, set) in [&m.uvs, &m.uvs1, &m.uvs2].iter().enumerate() { if let Some(x) = set.get(q as usize) { for j in 0..2 { uvlo[u][j] = uvlo[u][j].min(x[j]); uvhi[u][j] = uvhi[u][j].max(x[j]); } } } }
                }
                let inst = m.instance;
                let obj = ch.objects.iter().find(|o| o.instance == Some(inst)).map(|o| o.name.as_str()).unwrap_or("-");
                let fl = ch.instances.get(inst).map(|i| i.flags).unwrap_or(0);
                println!("I54M {item} mesh {k} inst {inst} flags {fl:08X} obj {obj} tris {} area {area:.1} box {:?}..{:?} uv0 {:?}..{:?} uv1 {:?}..{:?} uv2 {:?}..{:?}", s.index_count / 3, lo, hi, uvlo[0], uvhi[0], uvlo[1], uvhi[1], uvlo[2], uvhi[2]);
            }
        }
    }
}

/// INT54_SHELLS=chunk,chunk: big "shell" meshes (instance spans most of the chunk box, few tris per m2).
#[test]
fn int54_shells() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let list = std::env::var("INT54_SHELLS").unwrap_or_else(|_| "sr_chunk04_cs".into());
    for cn in list.split(',').filter(|s| !s.is_empty()) {
        let Ok(d) = packs.read(&format!("{cn}.bbchunk_xbox2")) else { println!("I54S {cn} missing"); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        let (cmin, cmax) = (ch.bounds_min, ch.bounds_max);
        let mut n = 0;
        for (k, m) in ch.meshes.iter().enumerate() {
            let (lo, hi) = (m.bounds_min, m.bounds_max);
            let fx = (hi[0] - lo[0]) / (cmax[0] - cmin[0]).abs().max(1e-3);
            let fz = (hi[2] - lo[2]) / (cmax[2] - cmin[2]).abs().max(1e-3);
            let tris = m.indices.len() / 3;
            let mut area = 0.0f32;
            for t in m.indices.chunks_exact(3) {
                let p = |i: u32| m.positions[i as usize];
                let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
                let e1 = [p1[0]-p0[0], p1[1]-p0[1], p1[2]-p0[2]]; let e2 = [p2[0]-p0[0], p2[1]-p0[1], p2[2]-p0[2]];
                let c = [e1[1]*e2[2]-e1[2]*e2[1], e1[2]*e2[0]-e1[0]*e2[2], e1[0]*e2[1]-e1[1]*e2[0]];
                area += (c[0]*c[0]+c[1]*c[1]+c[2]*c[2]).sqrt() * 0.5;
            }
            if !(fx > 0.5 && fz > 0.5) { continue; }
            n += 1;
            let inst = m.instance;
            let obj = ch.objects.iter().find(|o| o.instance == Some(inst)).map(|o| o.name.as_str()).unwrap_or("-");
            let fl = ch.instances.get(inst).map(|i| i.flags).unwrap_or(0);
            let uvspan = |v: &Vec<[f32; 2]>| { let mut a = [f32::MAX, f32::MIN, f32::MAX, f32::MIN]; for x in v { a[0] = a[0].min(x[0]); a[1] = a[1].max(x[0]); a[2] = a[2].min(x[1]); a[3] = a[3].max(x[1]); } a };
            let mats: Vec<String> = m.submeshes.iter().map(|s| format!("{}:{:08X}:{}", s.material, ch.materials[s.material].shader, s.texture.and_then(|i| ch.textures.get(i)).map(String::as_str).unwrap_or("-"))).collect();
            println!("I54S {cn} mesh {k} inst {inst} flags {fl:08X} obj {obj} tris {tris} area {area:.0} fx {fx:.2} fz {fz:.2} y {:.1}..{:.1} uv0 {:?} uv1 {:?} uv2 {:?} subs {}", lo[1], hi[1], uvspan(&m.uvs), uvspan(&m.uvs1), uvspan(&m.uvs2), mats.join(" "));
        }
        println!("I54S {cn} chunk box {:?}..{:?} meshes {} shells {n}", cmin, cmax, ch.meshes.len());
    }
}

/// City-wide census of the interior "shell" pattern: instance flag 0x80000 without a static record,
/// UV1/UV2 declared (SUBMESH_UV1|UV2) but all zero, UV0 inside [0,1]x[-1,0].
#[test]
fn int54_shell_census() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let only = std::env::var("INT54_CENSUS_CHUNKS").unwrap_or_default();
    let declared = only.is_empty();
    let mut files: Vec<_> = packs.by_extension("bbchunk_xbox2").filter(|(_, e)| only.is_empty() || only.split(',').any(|c| e.name.to_ascii_lowercase() == format!("{c}.bbchunk_xbox2"))).collect();
    files.sort_by(|a, b| a.1.name.cmp(&b.1.name));
    let (mut total, mut tris_all) = (0usize, 0usize);
    for (archive, entry) in files {
        let Ok(d) = archive.read(entry) else { continue };
        let Ok(ch) = sr_chunk::parse(&d) else { continue };
        for (k, m) in ch.meshes.iter().enumerate() {
            let inst = m.instance;
            let fl = ch.instances.get(inst).map(|i| i.flags).unwrap_or(0);
            if fl & 0x80000 == 0 || ch.objects.iter().any(|o| o.instance == Some(inst)) { continue; }
            if declared && !m.submeshes.iter().all(|s| s.flags & (sr_chunk::SUBMESH_UV1 | sr_chunk::SUBMESH_UV2) != 0) { continue; }
            if !m.uvs1.iter().chain(m.uvs2.iter()).all(|u| u[0] == 0.0 && u[1] == 0.0) { continue; }
            if !m.uvs.iter().all(|u| (0.0..=1.0).contains(&u[0]) && (-1.0..=0.0).contains(&u[1])) { continue; }
            let mut area = 0.0f32;
            for t in m.indices.chunks_exact(3) {
                let p = |i: u32| m.positions[i as usize];
                let (p0, p1, p2) = (p(t[0]), p(t[1]), p(t[2]));
                let e1 = [p1[0]-p0[0], p1[1]-p0[1], p1[2]-p0[2]]; let e2 = [p2[0]-p0[0], p2[1]-p0[1], p2[2]-p0[2]];
                let c = [e1[1]*e2[2]-e1[2]*e2[1], e1[2]*e2[0]-e1[0]*e2[2], e1[0]*e2[1]-e1[1]*e2[0]];
                area += (c[0]*c[0]+c[1]*c[1]+c[2]*c[2]).sqrt() * 0.5;
            }
            total += 1; tris_all += m.indices.len() / 3;
            let mats: Vec<String> = m.submeshes.iter().map(|s| format!("{}:{:08X}:{}", s.material, ch.materials[s.material].shader, s.texture.and_then(|i| ch.textures.get(i)).map(String::as_str).unwrap_or("-"))).collect();
            let fx = (m.bounds_max[0] - m.bounds_min[0]) / (ch.bounds_max[0] - ch.bounds_min[0]).abs().max(1e-3);
            let fz = (m.bounds_max[2] - m.bounds_min[2]) / (ch.bounds_max[2] - ch.bounds_min[2]).abs().max(1e-3);
            if !declared && (m.indices.len() / 3 < 40 || area < 60.0) { continue; }
            println!("I54C {} mesh {k} inst {inst} flags {fl:08X} tris {} area {area:.0} fx {fx:.2} fz {fz:.2} box {:?}..{:?} subs {}", ch.name, m.indices.len() / 3, m.bounds_min, m.bounds_max, mats.join(" "));
        }
    }
    println!("I54C total {total} meshes {tris_all} tris");
}
