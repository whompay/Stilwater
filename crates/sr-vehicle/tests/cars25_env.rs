// SPDX-License-Identifier: Apache-2.0
//! cars25: list + dump env_maps.peg_xbox2 (retail reflection maps) and the shared car
//! layer textures (shd_dirt01, carpaint-flecks, shd_noise01) to out/cars25/env/.
use sr_formats::peg;
use sr_formats::vpp::PackSet;
#[test]
fn cars25_env() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
    let Ok(packs) = PackSet::open_dir(dir) else { return };
    let out = "../../out/cars25/env";
    std::fs::create_dir_all(out).ok();
    for name in ["env_maps.peg_xbox2"] {
        let Ok(d) = packs.read(name) else { println!("ENV {name} missing"); continue };
        for e in peg::entries(&d).unwrap_or_default() {
            println!("ENV {name} {} {}x{} fmt {:#x} flags {:#x} mips {} frames {} off {}", e.name, e.width, e.height, e.format, e.flags, e.mips, e.frames, e.offset);
            if let Ok(t) = peg::decode(&d, &e) { std::fs::write(format!("{out}/{}.{}x{}.rgba", e.name, t.width, t.height), &t.rgba).ok(); }
        }
    }
    let want = ["shd_dirt01.tga", "carpaint-flecks.tga", "shd_noise01.tga", "z_wheels_d.tga", "z_wheels_s.tga"];
    let mut found = 0;
    for (a, e) in packs.by_extension("peg_xbox2") {
        let Ok(d) = a.read(e) else { continue };
        for x in peg::entries(&d).unwrap_or_default() {
            let k = x.name.to_ascii_lowercase();
            if want.contains(&k.as_str()) && !std::path::Path::new(&format!("{out}/{k}.done")).exists() {
                if let Ok(t) = peg::decode(&d, &x) {
                    println!("LAYER {k} in {} {}x{} fmt {:#x}", e.name, t.width, t.height, x.format);
                    std::fs::write(format!("{out}/{k}.{}x{}.rgba", t.width, t.height), &t.rgba).ok();
                    std::fs::write(format!("{out}/{k}.done"), b"").ok();
                    found += 1;
                }
            }
        }
        if found >= want.len() { break; }
    }
}
