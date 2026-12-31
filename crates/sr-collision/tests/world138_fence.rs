// SPDX-License-Identifier: Apache-2.0
//! world138 (#181): survey fence / pole / post static objects in every chunk and why props_dyn does or does not
//! make them knockable (prop_instance flags 0x2, car_prop Push, fence55_mass name rule, fence55_fits size rule).
//! W138_NEAR=x,z,r (engine space) prints every object there. Skips when SR1_PACKFILES is unset.
#[test]
fn world138_fence() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { println!("SR1_PACKFILES not set; skipping"); return };
    let packs = sr_formats::vpp::PackSet::open_dir(dir).expect("packfiles");
    let near: Vec<f32> = std::env::var("W138_NEAR").unwrap_or_default().split(',').filter_map(|t| t.trim().parse().ok()).collect();
    let mut seen = std::collections::HashSet::new();
    let mut groups: std::collections::BTreeMap<String, (usize, Vec<String>)> = Default::default();
    let mask = sr_collision::INSTANCE_NO_COLLISION_MASK;
    for a in packs.archives.iter() {
        for e in a.entries.iter() {
            let n = e.name.to_ascii_lowercase();
            if !n.ends_with(".bbchunk_xbox2") || !n.starts_with("sr_chunk") || !seen.insert(n.clone()) { continue; }
            let Ok(d) = a.read(e) else { continue };
            let Ok(ch) = sr_chunk::parse(&d) else { continue };
            for o in &ch.objects {
                let ln = o.name.to_ascii_lowercase();
                let ty = o.lo_type.clone().unwrap_or_default();
                let lt = ty.to_ascii_lowercase();
                let c = [(o.bounds_min[0] + o.bounds_max[0]) * 0.5, (o.bounds_min[1] + o.bounds_max[1]) * 0.5, (o.bounds_min[2] + o.bounds_max[2]) * 0.5];
                let sz = [o.bounds_max[0] - o.bounds_min[0], o.bounds_max[1] - o.bounds_min[1], o.bounds_max[2] - o.bounds_min[2]];
                let is_near = near.len() >= 3 && (c[0] - near[0]).abs() <= near[2] && (c[2] - near[1]).abs() <= near[2];
                let key = ["fence", "fnc", "chain", "pole", "post", "pst", "lamp", "light", "barrier"].iter().any(|k| ln.contains(k)) || ["fence", "chain", "pole", "light", "post", "sign"].iter().any(|k| lt.contains(k));
                if !key && !is_near { continue; }
                let iflags = o.instance.and_then(|i| ch.instances.get(i)).map(|i| i.flags);
                let pi = iflags.is_some_and(|f| { let b = f & mask; b & 0x2 != 0 && b & !0x3 == 0 });
                let cp = sr_collision::car_prop(&o.name);
                let f55 = sr_collision::fence55_mass(&ln).is_some();
                let fits = sr_collision::fence55_fits([sz[0].max(sz[2]), sz[1], sz[0].min(sz[2])]);
                let verdict = if !pi { "NOT_PROP_FLAGS" } else if !matches!(cp, Some(sr_collision::CarProp::Push { .. })) { "NOT_PUSH" } else if f55 && !fits { "FENCE_TOO_BIG" } else if !f55 && (sz[0].max(sz[2]) >= 5.0 || sz[1] >= 3.5) { "PROP_TOO_BIG(pole rules?)" } else { "KNOCKABLE" };
                let line = format!("{n} '{}' type '{ty}' iflags {:?} pi {pi} car {:?} f55 {f55} size ({:.1},{:.1},{:.1}) at ({:.1},{:.1},{:.1})", o.name, iflags.map(|f| format!("{f:#x}")), cp, sz[0], sz[1], sz[2], c[0], c[1], c[2]);
                if is_near { println!("W138 NEAR {line} -> {verdict}"); }
                if !key { continue; }
                let stem: String = ln.trim_end_matches(|ch: char| ch.is_ascii_digit()).to_string();
                let g = groups.entry(format!("{verdict} | type {ty} | {stem}")).or_default();
                g.0 += 1;
                if g.1.len() < 2 { g.1.push(line); }
            }
        }
    }
    for (k, (cnt, ex)) in &groups { println!("W138 G {cnt:5} {k}"); for e in ex { println!("W138      ex {e}"); } }
}
