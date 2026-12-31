// SPDX-License-Identifier: Apache-2.0
//! cars25: per-material UV ranges + UV layouts (uv0 / uv1 wireframes) of paint materials,
//! written to out/cars25/uv/<car>_uv{0,1}.<w>x<h>.rgba (512x512, 1 = covered) to see which
//! UV set the dirt mask (car*drt.tga) is laid out on.
use sr_formats::vpp::PackSet;
use sr_vehicle::Car;
#[test]
fn cars25_uv() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let out = "../../out/cars25/uv";
    std::fs::create_dir_all(out).ok();
    let cars = std::env::var("CARS25_CARS").unwrap_or_else(|_| "car_4dr_standard08,minivan_4dr_01,car_2dr_muscle01".into());
    for name in cars.split(',') {
        let Ok(data) = packs.read(&format!("{name}.car_xbox2")) else { continue };
        let Ok(car) = Car::from_file(name, &data) else { continue };
        let mut geos = vec![car.body.clone()];
        for p in &car.parts { if p.visible { let mut g = p.geometry.clone(); g.transform(&p.world); geos.push(g); } }
        let n = 512usize;
        let mut img = [vec![0u8; n * n * 4], vec![0u8; n * n * 4]];
        let mut stats: std::collections::BTreeMap<u16, [f32; 9]> = Default::default();
        for g in &geos {
            for &(first, count, mat) in &g.draws {
                let m = car.materials.get(mat as usize);
                let paint = m.is_some_and(|m| m.shader == 0xb53b_b71e || m.shader == 0x1177_12ad);
                let s = stats.entry(mat).or_insert([f32::MAX, f32::MAX, f32::MIN, f32::MIN, f32::MAX, f32::MAX, f32::MIN, f32::MIN, 0.0]);
                for k in (first..first + count).step_by(3) {
                    let tri = [g.indices[k as usize] as usize, g.indices[k as usize + 1] as usize, g.indices[k as usize + 2] as usize];
                    s[8] += 1.0;
                    for (set, uvs) in [&g.uvs, &g.uvs1].into_iter().enumerate() {
                        let Some(u) = tri.iter().map(|&i| uvs.get(i).copied()).collect::<Option<Vec<_>>>() else { continue };
                        for p in &u { s[set * 4] = s[set * 4].min(p[0]); s[set * 4 + 1] = s[set * 4 + 1].min(p[1]); s[set * 4 + 2] = s[set * 4 + 2].max(p[0]); s[set * 4 + 3] = s[set * 4 + 3].max(p[1]); }
                        if !paint { continue; }
                        for e in 0..3 {
                            let (a, b) = (u[e], u[(e + 1) % 3]);
                            for t in 0..64 {
                                let f = t as f32 / 63.0;
                                let x = a[0] + (b[0] - a[0]) * f;
                                let y = a[1] + (b[1] - a[1]) * f;
                                let (x, y) = ((x.rem_euclid(1.0) * n as f32) as usize % n, (y.rem_euclid(1.0) * n as f32) as usize % n);
                                let o = (y * n + x) * 4;
                                img[set][o..o + 4].copy_from_slice(&[255, 255, 0, 255]);
                            }
                        }
                    }
                }
            }
        }
        for (set, im) in img.iter().enumerate() { std::fs::write(format!("{out}/{name}_uv{set}.512x512.rgba"), im).ok(); }
        for (mat, s) in &stats {
            let sh = car.materials.get(*mat as usize).map_or(0, |m| m.shader);
            println!("UV {name} mat {mat} shader {sh:08x} tris {} uv0 [{:.2},{:.2}]-[{:.2},{:.2}] uv1 [{:.2},{:.2}]-[{:.2},{:.2}]", s[8], s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]);
        }
    }
}
