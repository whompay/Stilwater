// SPDX-License-Identifier: Apache-2.0
//! door152 (USER s152 vk01 warehouse door + floor flicker): objects near a point in a few chunks, duplicate floor triangles
//! between a base chunk and its variant, and a census of dynamic (0x2000) door-type objects the swing-door rule misses.
//! Env D152_OUT (file, unset = skipped), D152_CHUNKS=a,b, D152_BOX=x0,z0,x1,z1 (engine space).
use glam::{Mat4, Vec3};
use std::io::Write;

fn leaf(ch: &sr_chunk::Chunk, inst: usize) -> Option<(f32, f32, f32, f32)> {
    let i = ch.instances.get(inst)?;
    let inv = Mat4::from_cols_array_2d(&i.world_matrix()).inverse();
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    let mut any = false;
    for m in ch.meshes.iter().filter(|m| m.instance == inst) {
        for p in &m.positions { let l = inv.transform_point3(Vec3::from(*p)); lo = lo.min(l); hi = hi.max(l); any = true; }
    }
    if !any { return None; }
    let dir = if hi.x.abs() > lo.x.abs() { 1.0 } else { -1.0 };
    Some((hi.x - lo.x, hi.y - lo.y, hi.z - lo.z, if dir > 0.0 { lo.x } else { hi.x }))
}

#[test]
fn door152_dump() {
    let Ok(out) = std::env::var("D152_OUT") else { return };
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let mut f = std::io::BufWriter::new(std::fs::File::create(&out).unwrap());
    let names = std::env::var("D152_CHUNKS").unwrap_or_else(|_| "sr_chunk07,sr_chunk07_vk1".into());
    let b: Vec<f32> = std::env::var("D152_BOX").unwrap_or_else(|_| "-95,-190,-15,-120".into()).split(',').filter_map(|v| v.parse().ok()).collect();
    let inb = |x: f32, z: f32| x >= b[0] && x <= b[2] && z >= b[1] && z <= b[3];
    let mut tris: Vec<std::collections::HashSet<[i32; 9]>> = Vec::new();
    for stem in names.split(',') {
        let n = format!("{stem}.bbchunk_xbox2");
        let Ok(d) = packs.read(&n) else { writeln!(f, "no {n}").unwrap(); continue };
        let Ok(ch) = sr_chunk::parse(&d) else { writeln!(f, "parse fail {n}").unwrap(); continue };
        let tot: usize = ch.meshes.iter().map(|m| m.indices.len() / 3).sum();
        writeln!(f, "== {n} bounds {:?}..{:?} meshes {} objects {} tris {tot}", ch.bounds_min, ch.bounds_max, ch.meshes.len(), ch.objects.len()).unwrap();
        for o in &ch.objects {
            let (cx, cz) = ((o.bounds_min[0] + o.bounds_max[0]) * 0.5, (o.bounds_min[2] + o.bounds_max[2]) * 0.5);
            if !inb(cx, cz) { continue; }
            let l = o.name.to_ascii_lowercase();
            let interesting = o.flags & 0x2000 != 0 || l.contains("door") || l.contains("mover") || l.contains("floor") || l.contains("wh_");
            if !interesting { continue; }
            let lf = o.instance.and_then(|i| leaf(&ch, i));
            writeln!(f, "OBJ {stem} '{}' inst {:?} oflags {:#x} lo {:?} bounds {:.2?}..{:.2?} leaf(w h t hinge) {:.2?}", o.name, o.instance, o.flags, o.lo_type, o.bounds_min, o.bounds_max, lf).unwrap();
        }
        // triangles in box, per mesh, rounded to cm
        let mut set = std::collections::HashSet::new();
        let mut per: std::collections::BTreeMap<String, usize> = Default::default();
        for m in &ch.meshes {
            let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-".to_string(), |o| o.name.clone());
            for s in m.submeshes.iter().filter(|s| s.flags & (sr_chunk::SUBMESH_NORENDER | sr_chunk::SUBMESH_POSITION_ONLY) == 0) {
                let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                for t in idx.chunks_exact(3) {
                    let p = [0, 1, 2].map(|k| m.positions[t[k] as usize]);
                    let cx = (p[0][0] + p[1][0] + p[2][0]) / 3.0;
                    let cz = (p[0][2] + p[1][2] + p[2][2]) / 3.0;
                    if !inb(cx, cz) { continue; }
                    let mut v = p.map(|q| [(q[0] * 100.0).round() as i32, (q[1] * 100.0).round() as i32, (q[2] * 100.0).round() as i32]);
                    v.sort();
                    set.insert([v[0][0], v[0][1], v[0][2], v[1][0], v[1][1], v[1][2], v[2][0], v[2][1], v[2][2]]);
                    *per.entry(format!("{} '{}' tex {}", m.instance, obj, s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-"))).or_default() += 1;
                }
            }
        }
        writeln!(f, "TRIS {stem} in box {}", set.len()).unwrap();
        for (k, v) in &per { writeln!(f, "MESH {stem} {k} tris {v}").unwrap(); }
        tris.push(set);
    }
    if tris.len() >= 2 {
        let same = tris[0].intersection(&tris[1]).count();
        writeln!(f, "DUP identical tris between first two chunks in box: {same} (of {} / {})", tris[0].len(), tris[1].len()).unwrap();
    }

    // floor: near-horizontal triangles at D152_FLOOR_Y (+-3 cm) inside the box, per mesh/submesh: area, texture, flags
    if let Some(fy) = std::env::var("D152_FLOOR_Y").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
        for stem in names.split(',') {
            let n = format!("{stem}.bbchunk_xbox2");
            let Ok(d) = packs.read(&n) else { continue };
            let Ok(ch) = sr_chunk::parse(&d) else { continue };
            for m in &ch.meshes {
                let obj = ch.objects.iter().find(|o| o.instance == Some(m.instance)).map_or("-".to_string(), |o| o.name.clone());
                let ifl = ch.instances.get(m.instance).map_or(0, |i| i.flags);
                for (si, s) in m.submeshes.iter().enumerate() {
                    let idx = &m.indices[s.first_index as usize..(s.first_index + s.index_count) as usize];
                    let (mut area, mut cnt) = (0.0f32, 0usize);
                    let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
                    for t in idx.chunks_exact(3) {
                        let p = [0, 1, 2].map(|k| Vec3::from(m.positions[t[k] as usize]));
                        if p.iter().any(|q| (q.y - fy).abs() > 0.03) { continue; }
                        let c = (p[0] + p[1] + p[2]) / 3.0;
                        if !inb(c.x, c.z) { continue; }
                        area += (p[1] - p[0]).cross(p[2] - p[0]).length() * 0.5;
                        cnt += 1;
                        for q in p { lo[0] = lo[0].min(q.x); lo[1] = lo[1].min(q.z); hi[0] = hi[0].max(q.x); hi[1] = hi[1].max(q.z); }
                    }
                    if cnt == 0 { continue; }
                    let ys: Vec<f32> = idx.iter().map(|&i| m.positions[i as usize][1]).filter(|y| (y - fy).abs() <= 0.03).collect();
                    let ymin = ys.iter().cloned().fold(f32::MAX, f32::min); let ymax = ys.iter().cloned().fold(f32::MIN, f32::max);
                    let sh = ch.materials.get(s.material).map_or(0, |x| x.shader);
                    writeln!(f, "FLOOR {stem} inst {} '{}' iflags {ifl:#x} sub {si} sflags {:#x} shader {sh:08X} tex {} tris {cnt} area {area:.1} x {:.2}..{:.2} z {:.2}..{:.2} y {ymin:.4}..{ymax:.4}", m.instance, obj, s.flags,
                        s.texture.and_then(|t| ch.texture_name(t)).unwrap_or("-"), lo[0], hi[0], lo[1], hi[1]).unwrap();
                }
            }
        }
    }
    // census: dynamic objects of a door lo_type or named *mover* that the swing-door rule (name *door*) misses
    if std::env::var("D152_CENSUS").is_ok() {
        let mut all: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.clone()).collect();
        all.sort();
        all.dedup();
        for n in &all {
            let Ok(d) = packs.read(n) else { continue };
            let Ok(ch) = sr_chunk::parse(&d) else { continue };
            for o in &ch.objects {
                if o.flags & 0x2000 == 0 || o.instance.is_none() { continue; }
                let l = o.name.to_ascii_lowercase();
                let lt = o.lo_type.clone().unwrap_or_default();
                let door_type = lt.to_ascii_lowercase().contains("door");
                if !(door_type || l.contains("mover") || l.contains("door")) { continue; }
                let lf = leaf(&ch, o.instance.unwrap());
                let ok = lf.is_some_and(|(w, h, t, he)| (0.5..2.0).contains(&w) && (1.6..3.4).contains(&h) && t < 0.45 && he.abs() < 0.2);
                let named = l.contains("door") && !l.contains("garage") && !l.contains("safe");
                writeln!(f, "CENSUS {n} '{}' inst {:?} lo {lt:?} named_door {named} leaf_ok {ok} leaf {:.2?} at {:.1?}", o.name, o.instance, lf, o.bounds_min).unwrap();
            }
        }
    }
}
