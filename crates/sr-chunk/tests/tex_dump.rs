// SPDX-License-Identifier: Apache-2.0
//! world14: dump textures by name from chunk PEGs as raw RGBA (`<out>/<name>.<w>x<h>.rgba`).
//! Env TEX_PEGS=sr_chunk17,... (PEG stems), TEX_NAMES=a.tga,b.tga, TEX_OUT=dir.
#[test]
fn tex_dump() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let pegs = std::env::var("TEX_PEGS").unwrap_or_else(|_| "sr_chunk17".into());
    let names = std::env::var("TEX_NAMES").unwrap_or_default().to_ascii_lowercase();
    let out = std::env::var("TEX_OUT").unwrap_or_else(|_| "../../out/texdump".into());
    std::fs::create_dir_all(&out).ok();
    for p in pegs.split(',') {
        let Ok(d) = packs.read(&format!("{p}.peg_xbox2")) else { println!("no peg {p}"); continue };
        for e in sr_formats::peg::entries(&d).unwrap_or_default() {
            if !names.split(',').any(|n| n == e.name.to_ascii_lowercase()) { continue; }
            match sr_formats::peg::decode(&d, &e) {
                Ok(t) => {
                    println!("DUMP {p} {} {}x{} fmt {:#x} mips {}", t.name, t.width, t.height, t.format, e.mips);
                    std::fs::write(format!("{out}/{}.{}x{}.rgba", t.name, t.width, t.height), &t.rgba).ok();
                }
                Err(err) => println!("ERR {} {err}", e.name),
            }
        }
    }
}
