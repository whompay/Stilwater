// SPDX-License-Identifier: Apache-2.0
//! tex17: dump packfile entries by name (TEX17_FILES=a,b) to TEX17_OUT (default ../../out/tex17fxo).
#[test]
fn tex17_fxo() {
    let Ok(packs) = sr_formats::vpp::PackSet::open_default() else { return };
    let list = std::env::var("TEX17_FILES").unwrap_or_else(|_| "bb-tagging1_s.fxo_xbox2,bb-standard_s.fxo_xbox2,bb-floatingdecal1_s.fxo_xbox2,bb-decal1_s.fxo_xbox2,bb-standard-ns_s.fxo_xbox2".into());
    let out = std::env::var("TEX17_OUT").unwrap_or_else(|_| "../../out/tex17fxo".into());
    std::fs::create_dir_all(&out).ok();
    for n in list.split(',') {
        match packs.read(n) {
            Ok(d) => { println!("FXO {n} {} bytes", d.len()); std::fs::write(format!("{out}/{n}"), &d).ok(); }
            Err(e) => println!("FXO {n} ERR {e}"),
        }
    }
}
