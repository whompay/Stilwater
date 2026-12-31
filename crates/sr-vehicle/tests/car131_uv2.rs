// SPDX-License-Identifier: Apache-2.0
//! car131 (#170 rest): research dump. SR1 car materials with a real Decal_Map_2 (slot 0x5c9ff0a8) texture: per batch the vertex
//! stride and the ranges of the i16/1024 pairs at +0x14 (uv0), +0x18 (uv1), +0x1C, +0x20 of the vertices the batch uses.
use sr_formats::vpp::PackSet;
#[test]
fn car131_uv2() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let cars = std::env::var("CAR131_CARS").unwrap_or_else(|_| "car_4dr_police01,car_4dr_taxi01,suv_4dr_police01".into());
    for name in cars.split(',') {
        let name = name.trim();
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { println!("CAR {name} missing"); continue };
        let Ok(cf) = sr_vehicle::car::parse(&data) else { println!("CAR {name} parse fail"); continue };
        println!("CAR {name} textures {:?}", cf.texture_names);
        for (mi, m) in cf.materials.iter().enumerate() {
            let slots: Vec<String> = m.textures.iter().map(|(h, t)| format!("{h:08x}={}", cf.texture_names.get(*t as usize).map_or("?", |s| s.as_str()))).collect();
            println!("  MAT {mi} shader {:08x} {}", m.shader, slots.join(" "));
        }
        let mut meshes = vec![("body".to_string(), &cf.body)];
        for p in &cf.parts { meshes.push((format!("part{}", p.index), &p.mesh)); }
        for (mn, pm) in meshes {
            for (si, sub) in pm.submeshes.iter().enumerate() {
                let (Some(io), Some(vo)) = (sub.index_offset, sub.vertex_offset) else { continue };
                for b in &sub.batches {
                    let m = &cf.materials[b.material as usize];
                    let Some((_, t)) = m.textures.iter().find(|(h, _)| *h == 0x5c9f_f0a8) else { continue };
                    let tn = cf.texture_names.get(*t as usize).cloned().unwrap_or_default();
                    if tn.to_ascii_lowercase().starts_with("missing") { continue; }
                    let mut r = [[f32::MAX, f32::MAX, f32::MIN, f32::MIN]; 4];
                    let mut n = 0;
                    for k in b.first_index as usize..(b.first_index as usize + b.index_count as usize) {
                        let o = io + 2 * k;
                        let v = u16::from_be_bytes([data[o], data[o + 1]]) as usize;
                        if v >= sub.vertex_count { continue; }
                        n += 1;
                        for (j, off) in [20usize, 24, 28, 32].iter().enumerate() {
                            if off + 4 > sub.stride { continue; }
                            let at = vo + v * sub.stride + off;
                            let u = i16::from_be_bytes([data[at], data[at + 1]]) as f32 / 1024.0;
                            let w = i16::from_be_bytes([data[at + 2], data[at + 3]]) as f32 / 1024.0;
                            r[j][0] = r[j][0].min(u); r[j][1] = r[j][1].min(w); r[j][2] = r[j][2].max(u); r[j][3] = r[j][3].max(w);
                        }
                    }
                    let f = |x: [f32; 4]| if x[0] > x[2] { "-".to_string() } else { format!("[{:.2},{:.2}]-[{:.2},{:.2}]", x[0], x[1], x[2], x[3]) };
                    println!("  {mn} sub {si} flags {:#x} stride {} mat {} dcl2 {tn} verts {n}: +14 {} +18 {} +1C {} +20 {}", sub.flags, sub.stride, b.material, f(r[0]), f(r[1]), f(r[2]), f(r[3]));
                }
            }
        }
    }
}

/// car131 (#154): SR1 2-door cars (and trucks) with rear seat locators.
#[test]
fn car131_rear_seats() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let mut all: Vec<String> = packs.by_extension("car_xbox2").map(|(_, e)| e.name.clone()).collect();
    all.sort();
    for f in all {
        let name = f.trim_end_matches(".car_xbox2");
        let Ok(data) = packs.read(&f) else { continue };
        let Ok(car) = sr_vehicle::Car::from_file(name, &data) else { println!("SEATS {name} parse fail"); continue };
        let seats: Vec<&str> = car.locators.iter().map(|l| l.name.as_str()).filter(|n| n.to_ascii_lowercase().contains("passenger") || n.eq_ignore_ascii_case("driver")).collect();
        println!("SEATS {name} doors {} {:?}", name.contains("_2dr_"), seats);
    }
}
