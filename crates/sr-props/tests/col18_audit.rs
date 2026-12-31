// SPDX-License-Identifier: Apache-2.0
// col18: audit of rendered chunk instances without static collision.
// Run: COL18_AUDIT=sr_chunk02,sr_chunk40 cargo test --release -p sr-props --test col18_audit -- --nocapture
use std::collections::{BTreeMap, HashMap};

#[test]
fn col18_audit() {
    let Ok(list) = std::env::var("COL18_AUDIT") else { return };
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("packfiles");
    let mut names: Vec<String> = if list == "ALL" {
        let mut v: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.to_ascii_lowercase()).collect();
        v.sort(); v.dedup(); v
    } else { list.split(',').map(|c| format!("{c}.bbchunk_xbox2")).collect() };
    names.retain(|n| !n.contains("gdc_"));
    let near: Option<[f32; 3]> = std::env::var("COL18_NEAR").ok().and_then(|v| { let p: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); (p.len() == 3).then(|| [p[0], p[1], p[2]]) });
    let mut totals: BTreeMap<(u32, bool), (usize, usize)> = BTreeMap::new();
    let mut stems: BTreeMap<(u32, bool, String), (usize, f32, f32)> = BTreeMap::new();
    let mut movers_total = 0usize;
    for name in names {
        let Ok(data) = packs.read(&name) else { println!("{name}: missing"); continue };
        let l = sr_chunk::layout::walk(&data).expect("layout");
        let parsed = sr_chunk::parse(&data).expect("parse");
        let (co, cs) = l.collision;
        let blocks = sr_collision::mopp::blocks(&data[co..co + cs]).expect("mopp");
        let has: Vec<bool> = (0..l.meshes.len()).map(|i| blocks.get(i).is_some_and(|b| !b.code.is_empty())).collect();
        let vbk: Vec<Option<u32>> = l.meshes.iter().map(|m| m.submeshes.first().map(|s| s.vb)).collect();
        let mut seen: HashMap<Option<u32>, usize> = HashMap::new();
        let canon: Vec<usize> = vbk.iter().enumerate().map(|(i, v)| *seen.entry(*v).or_insert(i)).collect();
        let mut objname: HashMap<usize, String> = HashMap::new();
        for o in &parsed.objects { if let Some(i) = o.instance { objname.insert(i, o.name.clone()); } }
        let skip = sr_chunk::skip_instance_flags();
        // key: (no-coll flag bits, has canonical shape) -> (count, tris, examples)
        let mut groups: BTreeMap<(u32, bool), (usize, usize, Vec<String>)> = BTreeMap::new();
        let (mut rendered, mut coll) = (0, 0);
        for ii in 0..l.instance_count {
            let a = l.instances_at + 112 * ii;
            let rd = |o: usize| u32::from_be_bytes(data[a + o..a + o + 4].try_into().unwrap());
            let f = |o: usize| f32::from_bits(rd(o));
            let mesh = rd(104) as usize;
            let flags = rd(108);
            if flags & skip != 0 { continue; }
            let Some(m) = l.meshes.get(mesh) else { continue };
            rendered += 1;
            let shape = canon.get(mesh).is_some_and(|&c| has[c]);
            let ok = flags & sr_collision::INSTANCE_NO_COLLISION_MASK == 0 && shape;
            if ok { coll += 1; continue; }
            let tris: usize = m.submeshes.iter().flat_map(|s| s.batches.iter()).map(|b| b.1 as usize).sum();
            let ext = [m.bbox_max[0] - m.bbox_min[0], m.bbox_max[1] - m.bbox_min[1], m.bbox_max[2] - m.bbox_min[2]];
            let g = groups.entry((flags & sr_collision::INSTANCE_NO_COLLISION_MASK, shape)).or_default();
            g.0 += 1; g.1 += tris;
            let (wx, wz) = (-f(4), f(12));
            let t = totals.entry((flags & sr_collision::INSTANCE_NO_COLLISION_MASK, shape)).or_default(); t.0 += 1; t.1 += tris;
            let stem: String = objname.get(&ii).map(|n| n.trim_end_matches(|c: char| c.is_ascii_digit()).to_ascii_lowercase()).unwrap_or_else(|| format!("<noname {:#x}>", flags & 0xFFFF_F000));
            let st = stems.entry((flags & sr_collision::INSTANCE_NO_COLLISION_MASK, shape, stem)).or_default(); st.0 += 1; st.1 = st.1.max(ext[1]); st.2 = st.2.max(ext[0].max(ext[2]));
            let close = near.is_none_or(|q| (wx - q[0]).hypot(wz - q[1]) < q[2]);
            if close && g.2.len() < 30 {
                g.2.push(format!("{} fl={flags:#x} m{mesh} ext=({:.1},{:.1},{:.1}) at=({:.0},{:.0},{:.0}) tris={tris}",
                    objname.get(&ii).cloned().unwrap_or_default(), ext[0], ext[1], ext[2], -f(4), f(8), f(12)));
            }
        }
        let names: Vec<&str> = parsed.objects.iter().map(|o| o.name.as_str()).collect();
        println!("COL18 {name}: instances {} rendered {rendered} collidable {coll} objects {}", l.instance_count, names.len());
        for ((bits, shape), (n, tris, ex)) in &groups {
            println!("  MISSING bits {bits:#05x} shape {shape}: {n} instances, {tris} idx");
            for e in ex { println!("      {e}"); }
        }
        // props/movers view
        if let Some(sec) = sr_chunk::tail::walk(&data, &l).ok().and_then(|(secs, _)| secs.into_iter().find(|s| s.name == "movers404")) {
            let n = u32::from_be_bytes(data[sec.start..sec.start + 4].try_into().unwrap()) as usize; movers_total += n; println!("  movers404 {n}");
        }
        if near.is_some() { continue; }
        if let Ok(tables) = sr_tables::TableSet::open_default() {
            if let Ok(set) = sr_props::PropSet::parse(&data, &sr_props::PropTables::from_table_set(&tables).unwrap()) {
                println!("  props kinds [static,breakable,movable,mover,pickup,staticgeo] {:?} movers {} hkcm {:?}", set.counts_by_kind(), set.movers.len(), set.hkcm.as_ref().map(|h| h.len()));
                for p in set.instances.iter().filter(|p| !matches!(p.kind, sr_props::PropKind::StaticGeometry)).take(40) {
                    let inst_flags = p.mesh.chunk_instance.and_then(|i| parsed.instances.get(i)).map(|i| i.flags);
                    println!("    PROP {:?} {} inst {:?} fl {:?} coll_tris {:?} pos {:?}", p.kind, p.name, p.mesh.chunk_instance, inst_flags.map(|f| format!("{f:#x}")), p.collision.triangles().map(|t| t.len()), p.transform.position);
                }
            } else { println!("  props parse failed"); }
        }
    }
    let mut sv: Vec<_> = stems.iter().collect(); sv.sort_by_key(|(_, v)| std::cmp::Reverse(v.0));
    for ((bits, shape, stem), (n, h, w)) in sv.iter().take(250) { println!("COL18 STEM {bits:#05x} {shape} {stem}: {n} maxh {h:.1} maxw {w:.1}"); }
    println!("COL18 movers total {movers_total}");
    for ((bits, shape), (n, tris)) in &totals { println!("COL18 TOTAL missing bits {bits:#05x} shape {shape}: {n} instances {tris} idx"); }
}
