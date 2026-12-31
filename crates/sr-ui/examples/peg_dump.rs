// SPDX-License-Identifier: Apache-2.0
//! List (and optionally decode to PNG) the textures of PEG files.
//!
//!   cargo run -p sr-ui --example peg_dump -- <out dir or -> <name.peg_xbox2>...
//!
//! Reads `$SR1_PACKFILES`. With an output directory every entry is written as
//! `<peg>__<texture>.png`.

use sr_formats::vpp::PackSet;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some((out, pegs)) = args.split_first() else {
        return Err("usage: peg_dump <out dir|-> <peg>...".into());
    };
    let packs = PackSet::open_default()?;
    for peg_name in pegs {
        let data = match packs.read(peg_name) {
            Ok(d) => d,
            Err(e) => {
                println!("{peg_name}: {e}");
                continue;
            }
        };
        let entries = sr_formats::peg::entries(&data)?;
        println!("{peg_name}: {} entries", entries.len());
        for e in &entries {
            println!("  {:40} {:4}x{:<4} fmt {:#06x} mips {}", e.name, e.width, e.height, e.format, e.mips);
            if out == "-" {
                continue;
            }
            match sr_formats::peg::decode(&data, e) {
                Ok(t) => {
                    let path = format!("{out}/{}__{}.png", peg_name.trim_end_matches(".peg_xbox2"), e.name.trim_end_matches(".tga"));
                    let file = std::io::BufWriter::new(std::fs::File::create(&path)?);
                    let mut enc = png::Encoder::new(file, t.width as u32, t.height as u32);
                    enc.set_color(png::ColorType::Rgba);
                    enc.set_depth(png::BitDepth::Eight);
                    enc.write_header()?.write_image_data(&t.rgba)?;
                }
                Err(err) => println!("    decode failed: {err}"),
            }
        }
    }
    Ok(())
}
