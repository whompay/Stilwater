// SPDX-License-Identifier: Apache-2.0
//! tex18: which texture every ambient/parked car material resolves to (own peg or fallback peg),
//! dumps paint-shader diffuse/decal textures to out/tex18/cars/<name>.<w>x<h>.rgba.
use sr_formats::peg;
use sr_formats::vpp::PackSet;
use sr_vehicle::Car;
#[test]
fn tex18_cars() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let out = "../../out/tex18/cars";
    std::fs::create_dir_all(out).ok();
    let cars = std::env::var("TEX18_CARS").unwrap_or_else(|_| "car_4dr_standard08,car_4dr_standard02,car_2dr_standard02,car_2dr_compact01,car_4dr_taxi01,car_2dr_muscle01,car_4dr_luxury01,car_2dr_exoticsports02".into());
    for name in cars.split(',') {
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { println!("CAR {name} missing"); continue };
        let Ok(car) = Car::from_file(name, &data) else { println!("CAR {name} parse fail"); continue };
        let own = packs.read(&format!("{name}.peg_xbox2")).ok();
        let own_names: Vec<String> = own.as_deref().and_then(|d| peg::entries(d).ok()).unwrap_or_default().iter().map(|e| e.name.to_ascii_lowercase()).collect();
        println!("CAR {name} materials {} textures {} own peg {}", car.materials.len(), car.texture_names.len(), own_names.len());
        for (i, m) in car.materials.iter().enumerate() {
            let slots: Vec<String> = m.textures.iter().map(|(h, t)| format!("{h:08x}={}", car.texture_names.get(*t as usize).map_or("?", |s| s.as_str()))).collect();
            let consts: Vec<String> = m.constants.iter().map(|(h, v)| format!("{h:08x}={:.2},{:.2},{:.2},{:.2}", v[0], v[1], v[2], v[3])).collect();
            println!("  MAT {i} shader {:08x} [{}] consts [{}]", m.shader, slots.join(" "), consts.join(" "));
        }
        for t in &car.texture_names {
            let k = t.to_ascii_lowercase();
            if own_names.contains(&k) || std::env::var_os("TEX18_SEARCH").is_none() { continue; }
            let mut found = Vec::new();
            for (a, e) in packs.by_extension("peg_xbox2") {
                let Ok(d) = a.read(e) else { continue };
                if peg::entries(&d).unwrap_or_default().iter().any(|x| x.name.eq_ignore_ascii_case(&k)) { found.push(e.name.clone()); if found.len() > 4 { break; } }
            }
            println!("  NOT-OWN {k} found in {found:?}");
        }
        if let Some(d) = own.as_deref() {
            for e in peg::entries(d).unwrap_or_default() {
                if let Ok(t) = peg::decode(d, &e) {
                    std::fs::write(format!("{out}/{name}__{}.{}x{}.rgba", e.name, t.width, t.height), &t.rgba).ok();
                }
            }
        }
    }
}
