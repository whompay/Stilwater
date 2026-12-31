// SPDX-License-Identifier: Apache-2.0
//! Dump every entry of a loose .peg_xbox2 as `<out>/<name>.rgba` (+ size line).
//! usage: peg_raw <file.peg_xbox2> <out dir>
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).expect("read");
    for e in sr_formats::peg::entries(&data).expect("entries") {
        match sr_formats::peg::decode(&data, &e) {
            Ok(t) => {
                println!("{} {}x{} fmt {:#x}", t.name, t.width, t.height, t.format);
                std::fs::write(format!("{}/{}.{}x{}.rgba", a[2], t.name, t.width, t.height), &t.rgba).ok();
            }
            Err(err) => println!("{}: {err}", e.name),
        }
    }
}
