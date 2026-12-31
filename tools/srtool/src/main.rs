// SPDX-License-Identifier: Apache-2.0
//! `srtool` — inspect Saints Row packfiles.
//!
//! Packfile directory comes from `$SR1_PACKFILES` (default `./packfiles`).
//!
//!   srtool iso <image.iso> <out-dir>  copy the game files from your own disc image
//!   srtool ls [archive-substring]       list entries
//!   srtool stats                        count entries by extension
//!   srtool extract <out-dir> <name>...  extract named entries
//!   srtool extract-ext <out-dir> <ext>  extract every entry with an extension

mod iso;

use anyhow::{bail, Context, Result};
use sr_formats::vpp::PackSet;
use std::collections::BTreeMap;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(cmd) = args.first() else {
        bail!("usage: srtool <iso|ls|stats|extract|extract-ext> ...");
    };
    if cmd == "iso" {
        return iso::extract(args.get(1).context("disc image")?, args.get(2).context("out dir")?);
    }
    let packs = PackSet::open_default().context("opening packfiles (set SR1_PACKFILES)")?;
    match cmd.as_str() {
        "ls" => {
            let filter = args.get(1).map(|s| s.to_ascii_lowercase());
            for a in &packs.archives {
                let an = a.path.file_name().unwrap().to_string_lossy().to_ascii_lowercase();
                if filter.as_ref().is_some_and(|f| !an.contains(f.as_str())) {
                    continue;
                }
                for e in &a.entries {
                    println!("{an}\t{}\t{}", e.name, e.decoded_size);
                }
            }
        }
        "stats" => {
            let mut m: BTreeMap<String, (usize, u64)> = BTreeMap::new();
            for a in &packs.archives {
                for e in &a.entries {
                    let s = m.entry(e.extension().to_ascii_lowercase()).or_default();
                    s.0 += 1;
                    s.1 += e.decoded_size as u64;
                }
            }
            for (k, (n, b)) in m {
                println!("{k:20} {n:6} {:10.1} MB", b as f64 / 1e6);
            }
        }
        "extract" => {
            let out = args.get(1).context("out dir")?;
            std::fs::create_dir_all(out)?;
            for name in &args[2..] {
                std::fs::write(format!("{out}/{name}"), packs.read(name)?)?;
            }
        }
        "extract-ext" => {
            let out = args.get(1).context("out dir")?;
            let ext = args.get(2).context("extension")?;
            std::fs::create_dir_all(out)?;
            let mut n = 0;
            for (a, e) in packs.by_extension(ext) {
                std::fs::write(format!("{out}/{}", e.name), a.read(e)?)?;
                n += 1;
            }
            eprintln!("extracted {n}");
        }
        _ => bail!("unknown command {cmd}"),
    }
    Ok(())
}
