// SPDX-License-Identifier: Apache-2.0
//! car130 (#170 #163 #160): research dump. For each SR1 car: every material's diffuse + decal (Decal_Map_1) texture, shader,
//! uv0/uv1 ranges, share of triangles with uv1 fully inside 0..1 / straddling / fully outside, and the decal texture's border
//! alpha (own peg) -> does the retail layout rely on clamp / transparent border? CAR130_CARS=a,b (default list), CAR130_ALL=1 = names.
use sr_formats::peg;
use sr_formats::vpp::PackSet;
use sr_vehicle::Car;
#[test]
fn car130_uv() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
    all.sort();
    println!("CAR130 ALL {}", all.join(" "));
    let cars = std::env::var("CAR130_CARS").unwrap_or_else(|_| "car_4dr_police01,car_4dr_taxi01,suv_4dr_01,suv_4dr_02,suv_4dr_03,car_2dr_muscle01".into());
    for name in cars.split(',') {
        let name = name.trim();
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { println!("CAR {name} missing"); continue };
        let Ok(car) = Car::from_file(name, &data) else { println!("CAR {name} parse fail"); continue };
        let own = packs.read(&format!("{name}.peg_xbox2")).ok();
        let ents = own.as_deref().and_then(|d| peg::entries(d).ok()).unwrap_or_default();
        println!("CAR {name} materials {} textures {:?}", car.materials.len(), car.texture_names);
        let mut geos = vec![car.body.clone()];
        for p in &car.parts { if p.visible { geos.push(p.geometry.clone()); } }
        let mut st: std::collections::BTreeMap<u16, [f32; 11]> = Default::default();
        for g in &geos {
            for &(first, count, mat) in &g.draws {
                let s = st.entry(mat).or_insert([f32::MAX, f32::MAX, f32::MIN, f32::MIN, f32::MAX, f32::MAX, f32::MIN, f32::MIN, 0.0, 0.0, 0.0]);
                for k in (first..first + count).step_by(3) {
                    let tri = [g.indices[k as usize] as usize, g.indices[k as usize + 1] as usize, g.indices[k as usize + 2] as usize];
                    for (set, uvs) in [&g.uvs, &g.uvs1].into_iter().enumerate() {
                        for &i in &tri { if let Some(p) = uvs.get(i) { s[set * 4] = s[set * 4].min(p[0]); s[set * 4 + 1] = s[set * 4 + 1].min(p[1]); s[set * 4 + 2] = s[set * 4 + 2].max(p[0]); s[set * 4 + 3] = s[set * 4 + 3].max(p[1]); } }
                    }
                    let ins = |i: usize| g.uvs1.get(i).is_some_and(|u| u[0] >= -0.001 && u[0] <= 1.001 && u[1] >= -0.001 && u[1] <= 1.001);
                    let n = tri.iter().filter(|&&i| ins(i)).count();
                    s[if n == 3 { 8 } else if n == 0 { 10 } else { 9 }] += 1.0;
                }
            }
        }
        for (mat, s) in &st {
            let m = &car.materials[*mat as usize];
            let dec = car.decal_texture(*mat as usize).unwrap_or("-");
            let dif = car.diffuse_texture(*mat as usize).unwrap_or("-");
            let slots: Vec<String> = m.textures.iter().map(|(h, t)| format!("{h:08x}={}", car.texture_names.get(*t as usize).map_or("?", |s| s.as_str()))).collect();
            println!("  MAT {mat} shader {:08x} dif {dif} decal {dec} uv0 [{:.2},{:.2}]-[{:.2},{:.2}] uv1 [{:.2},{:.2}]-[{:.2},{:.2}] tris in {} straddle {} out {} slots {}", m.shader, s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7], s[8], s[9], s[10], slots.join(" "));
        }
        for e in &ents {
            let Some(d) = own.as_deref() else { break };
            let Ok(t) = peg::decode(d, e) else { continue };
            let (w, h) = (t.width as usize, t.height as usize);
            let mut border = 0usize; let mut clear = 0usize;
            for y in 0..h { for x in 0..w { if x == 0 || y == 0 || x + 1 == w || y + 1 == h { border += 1; if t.rgba[(y * w + x) * 4 + 3] < 24 { clear += 1; } } } }
            let mean_a = t.rgba.chunks_exact(4).map(|p| p[3] as f32).sum::<f32>() / (w * h).max(1) as f32;
            println!("  TEX {} {w}x{h} border clear {:.0}% mean alpha {mean_a:.0}", e.name, 100.0 * clear as f32 / border.max(1) as f32);
        }
    }
}
