// SPDX-License-Identifier: Apache-2.0
//! fix173 (#205): where is the steering wheel of an SR1 car? No part is one (play141b parts141), so look in the BODY mesh:
//! connected components (vertices merged by position, 1 mm) whose bbox lies in the driver's front zone (engine space:
//! driver side = +X, front = +Z). Prints WHEEL lines (component bbox, tris, texture) + every body locator name.
use glam::Vec3;
use sr_formats::vpp::PackSet;
use std::collections::HashMap;

#[test]
fn car173_wheel() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let want = std::env::var("CAR173_ONLY").unwrap_or_else(|_| "car_4dr_standard05,car_2dr_sports05,car_4dr_police01,suv_4dr_03,car_2dr_compact01,car_4dr_taxi01".into());
    let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
    all.sort();
    all.dedup();
    for f in all {
        let name = f.trim_end_matches(".car_xbox2");
        if want != "all" && !want.split(',').any(|w| name.eq_ignore_ascii_case(w)) { continue; }
        let Ok(data) = packs.read(&f) else { continue };
        let Ok(file) = sr_vehicle::car::parse(&data) else { continue };
        let Ok(car) = sr_vehicle::Car::from_car_file(name, &file, &data) else { continue };
        let locs: Vec<String> = car.locators.iter().map(|l| format!("{}@({:.2},{:.2},{:.2})", l.name, l.position[0], l.position[1], l.position[2])).collect();
        println!("LOCS {name} {}", locs.join(" "));
        let g = &car.body;
        // union-find over vertices merged by quantised position
        let mut key: HashMap<(i32, i32, i32), usize> = HashMap::new();
        let vid: Vec<usize> = g.positions.iter().map(|p| { let k = ((p[0] * 1000.0) as i32, (p[1] * 1000.0) as i32, (p[2] * 1000.0) as i32); let n = key.len(); *key.entry(k).or_insert(n) }).collect();
        let mut par: Vec<usize> = (0..key.len()).collect();
        fn find(p: &mut Vec<usize>, mut x: usize) -> usize { while p[x] != x { p[x] = p[p[x]]; x = p[x]; } x }
        for t in g.indices.chunks(3) {
            if t.len() < 3 { continue; }
            let a = find(&mut par, vid[t[0] as usize]);
            for &k in &t[1..] { let b = find(&mut par, vid[k as usize]); if a != b { par[b] = a; } }
        }
        let mut comp: HashMap<usize, (Vec3, Vec3, usize, Vec<u16>)> = HashMap::new();
        for (d0, dn, mat) in &g.draws {
            for t in g.indices[*d0 as usize..(*d0 + *dn) as usize].chunks(3) {
                let r = find(&mut par, vid[t[0] as usize]);
                let e = comp.entry(r).or_insert((Vec3::splat(9e9), Vec3::splat(-9e9), 0, Vec::new()));
                for &k in t { let p = Vec3::from(g.positions[k as usize]); e.0 = e.0.min(p); e.1 = e.1.max(p); }
                e.2 += 1;
                if !e.3.contains(mat) { e.3.push(*mat); }
            }
        }
        let mut v: Vec<_> = comp.values().filter(|(lo, hi, _, _)| {
            let c = (*lo + *hi) * 0.5; let s = *hi - *lo;
            c.x.abs() > 0.1 && c.x.abs() < 0.8 && c.y > -0.4 && c.y < 0.8 && c.z > -0.4 && c.z < 1.3 && s.max_element() < 0.7 && s.max_element() > 0.15
        }).collect();
        v.sort_by(|a, b| b.2.cmp(&a.2));
        println!("BODY {name} comps {} tris {} candidates {}", comp.len(), g.indices.len() / 3, v.len());
        for (lo, hi, n, mats) in v.iter().take(12) {
            let tex: Vec<&str> = mats.iter().map(|m| car.diffuse_texture(*m as usize).unwrap_or("-")).collect();
            println!("WHEEL {name} bb ({:.2},{:.2},{:.2})..({:.2},{:.2},{:.2}) size ({:.2},{:.2},{:.2}) tris {n} tex {:?}", lo.x, lo.y, lo.z, hi.x, hi.y, hi.z, hi.x - lo.x, hi.y - lo.y, hi.z - lo.z, tex);
        }
    }
}
