// SPDX-License-Identifier: Apache-2.0
//! look26: per-material shader + textures + constants of a few cars (names recovered from
//! bb-carpaint1 fxo strings via volition_crc), to pick retail values for the car shader.
use sr_formats::vpp::PackSet;
use sr_vehicle::Car;
#[test]
fn look26_consts() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let names: &[(u32, &str)] = &[(0xa407b0ff, "DirtRevBright"), (0xad238987, "DirtRevContr"), (0xf2c8daa8, "ReflFallBright"), (0xdfb80b49, "ReflFallContr"), (0x70a93eef, "ReflOpac"), (0x08cc10ef, "SpecPow"), (0x73a62825, "SpecAlpha"), (0x9f9a4f60, "SelfIllum"), (0x03e0b860, "DiffCol"), (0x57af8c9f, "NrmHeight"), (0x8e0a60b6, "FlecksAmt"), (0x8ff31c81, "FlecksContr"), (0xcf3cbd59, "SpecMapAmt"), (0xc51059a6, "SpecCol"), (0x478ac9a7, "FresnelCol"), (0xe4d8120b, "FresFallB"), (0x04b16387, "FresFallC"), (0x671f2f0b, "Dcl1Opac")];
    let slots: &[(u32, &str)] = &[(0x69b48f91, "D"), (0x2808eb90, "N"), (0xe848c9ca, "S"), (0x8918b5e6, "Dirt"), (0x94b490e8, "Rev"), (0xc596a112, "Dcl1"), (0x5c9ff0a8, "Dcl2"), (0x6738f7fb, "Fleck"), (0xd9ba6450, "DmgN")];
    let cars = std::env::var("LOOK26_CARS").unwrap_or_else(|_| "car_4dr_standard08,minivan_4dr_01,car_2dr_muscle01,car_4dr_taxi01,car_4dr_luxury01,car_2dr_compact01".into());
    for name in cars.split(',') {
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { println!("C {name} missing"); continue };
        let Ok(car) = Car::from_file(name, &data) else { println!("C {name} parse fail"); continue };
        for (i, m) in car.materials.iter().enumerate() {
            let mut s = format!("C {name} m{i} sh {:08x}", m.shader);
            for (h, t) in &m.textures {
                let l = slots.iter().find(|x| x.0 == *h).map_or(format!("{h:08x}"), |x| x.1.to_string());
                s += &format!(" {l}={}", car.texture_names.get(*t as usize).map_or("?", |x| x.as_str()));
            }
            for (h, v) in &m.constants {
                let l = names.iter().find(|x| x.0 == *h).map_or(format!("{h:08x}"), |x| x.1.to_string());
                s += &format!(" {l}=[{:.2},{:.2},{:.2},{:.2}]", v[0], v[1], v[2], v[3]);
            }
            println!("{s}");
        }
    }
}
