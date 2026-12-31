// SPDX-License-Identifier: Apache-2.0
// col65: SR1 audit - rendered instances near a spot with no collision triangle in their box (MOPP only vs MOPP + col18 extras).
// Run: SR1_PACKFILES=... COL65_NEAR=747,36,45 cargo test --release -p sr-props --test col65_sr1 -- --nocapture
use std::collections::{BTreeMap, HashMap};

#[test]
fn col65_sr1() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("col65: SR1_PACKFILES not set"); return };
    let near: Vec<f32> = std::env::var("COL65_NEAR").unwrap_or_else(|_| "747,36,45".into()).split(',').filter_map(|x| x.parse().ok()).collect();
    let (cx, cz, rad) = (near[0], near[1], near[2]);
    let packs = sr_formats::vpp::PackSet::open_dir(&dir).expect("packfiles");
    let mut names: Vec<String> = packs.by_extension("bbchunk_xbox2").map(|(_, e)| e.name.to_ascii_lowercase()).collect();
    names.sort(); names.dedup();
    names.retain(|n| !n.contains("gdc_"));
    let skip = sr_chunk::skip_instance_flags();
    let (mut vis, mut miss_before, mut miss_after) = (0, 0, 0);
    let mut still: BTreeMap<String, usize> = BTreeMap::new();
    let mut fixed_by_extras: BTreeMap<String, usize> = BTreeMap::new();
    let mut ex = Vec::new();
    for name in names {
        let Ok(data) = packs.read(&name) else { continue };
        let Ok(l) = sr_chunk::layout::walk(&data) else { continue };
        let rd = |a: usize, o: usize| u32::from_be_bytes(data[a + o..a + o + 4].try_into().unwrap());
        let f = |a: usize, o: usize| f32::from_bits(rd(a, o));
        // any instance near?
        if !(0..l.instance_count).any(|ii| { let a = l.instances_at + 112 * ii; (-f(a, 4) - cx).hypot(f(a, 12) - cz) < rad }) { continue; }
        let Ok((cm, _)) = sr_collision::extract_layout(&data, &l) else { continue };
        let extras = sr_collision::extract_extras(&data, &l).unwrap_or_default();
        let parsed = sr_chunk::parse(&data).ok();
        let mut objname: HashMap<usize, String> = HashMap::new();
        if let Some(p) = &parsed { for o in &p.objects { if let Some(i) = o.instance { objname.insert(i, o.name.clone()); } } }
        let cent = |m: &sr_collision::CollisionMesh| m.triangles.iter().map(|t| { let a = m.vertices[t[0] as usize]; let b = m.vertices[t[1] as usize]; let c = m.vertices[t[2] as usize]; [(a[0] + b[0] + c[0]) / 3., (a[1] + b[1] + c[1]) / 3., (a[2] + b[2] + c[2]) / 3.] }).collect::<Vec<[f32; 3]>>();
        let mo = cent(&cm);
        let mut ext = cent(&extras.solid);
        ext.extend(cent(&extras.soft));
        let inbox = |c: &[[f32; 3]], lo: [f32; 3], hi: [f32; 3]| c.iter().any(|p| p[0] >= lo[0] - 0.1 && p[0] <= hi[0] + 0.1 && p[1] >= lo[1] + 0.25 && p[1] <= hi[1] + 0.1 && p[2] >= lo[2] - 0.1 && p[2] <= hi[2] + 0.1);
        for ii in 0..l.instance_count {
            let a = l.instances_at + 112 * ii;
            let flags = rd(a, 108);
            if flags & skip != 0 { continue; }
            let Some(m) = l.meshes.get(rd(a, 104) as usize) else { continue };
            let pos = [f(a, 4), f(a, 8), f(a, 12)];
            if (-pos[0] - cx).hypot(pos[2] - cz) > rad { continue; }
            let r = [[f(a, 16), f(a, 20), f(a, 24)], [f(a, 28), f(a, 32), f(a, 36)], [f(a, 40), f(a, 44), f(a, 48)]];
            let (mut lo, mut hi) = ([f32::MAX; 3], [f32::MIN; 3]);
            for c in 0..8 {
                let p = [if c & 1 == 0 { m.bbox_min[0] } else { m.bbox_max[0] }, if c & 2 == 0 { m.bbox_min[1] } else { m.bbox_max[1] }, if c & 4 == 0 { m.bbox_min[2] } else { m.bbox_max[2] }];
                let mut w = [0f32; 3];
                for k in 0..3 { w[k] = p[0] * r[0][k] + p[1] * r[1][k] + p[2] * r[2][k] + pos[k]; }
                w[0] = -w[0];
                for k in 0..3 { lo[k] = lo[k].min(w[k]); hi[k] = hi[k].max(w[k]); }
            }
            if !lo[0].is_finite() || hi[1] - lo[1] < 0.4 || (0..3).map(|k| hi[k] - lo[k]).fold(0f32, f32::max) > 40. { continue; }
            vis += 1;
            let b = inbox(&mo, lo, hi);
            let e = b || inbox(&ext, lo, hi);
            let stem = objname.get(&ii).map(|n| n.trim_end_matches(|c: char| c.is_ascii_digit()).to_ascii_lowercase()).unwrap_or_else(|| format!("<noname fl {:#x}>", flags & 0xfff));
            if !b { miss_before += 1; }
            if !b && e { *fixed_by_extras.entry(stem.clone()).or_default() += 1; }
            if !e {
                miss_after += 1;
                *still.entry(stem.clone()).or_default() += 1;
                if ex.len() < 60 { ex.push(format!("{name} inst {ii} {} fl {flags:#x} box {:.1} {:.1} {:.1} .. {:.1} {:.1} {:.1}", objname.get(&ii).cloned().unwrap_or_default(), lo[0], lo[1], lo[2], hi[0], hi[1], hi[2])); }
            }
        }
    }
    let mut sv: Vec<_> = still.iter().collect(); sv.sort_by_key(|x| std::cmp::Reverse(*x.1));
    let mut fv: Vec<_> = fixed_by_extras.iter().collect(); fv.sort_by_key(|x| std::cmp::Reverse(*x.1));
    let log = format!("COL65 SR1 near {cx},{cz} r {rad}: visible instances {vis}: without collision MOPP-only {miss_before}, with col18 extras {miss_after}\n  covered by extras: {fv:?}\n  STILL MISSING by stem: {sv:?}\n  examples:\n    {}\n", ex.join("\n    "));
    println!("{log}");
    let _ = std::fs::create_dir_all("../../_engine_scratch/s65/col65");
    let _ = std::fs::write("../../_engine_scratch/s65/col65/audit_sr1.txt", &log);
}
