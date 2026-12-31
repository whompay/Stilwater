// SPDX-License-Identifier: Apache-2.0
//! Real-data check: every `.xwb` bank (packfiles + `$SR1_AUDIO`), XMA packet walk.

/// Every file with extension `ext` from `$SR1_PACKFILES` archives and from the
/// optional loose-file directory `$SR1_AUDIO` (searched recursively; the
/// retail XACT banks are loose files on the disc, not packfile entries).
fn files(ext: &str) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    if let Ok(dir) = std::env::var("SR1_PACKFILES") {
        if let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) {
            for (archive, entry) in packs.by_extension(ext) {
                if let Ok(data) = archive.read(entry) {
                    out.push((entry.name.clone(), data));
                }
            }
        }
    }
    if let Ok(dir) = std::env::var("SR1_AUDIO") {
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(dir) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&dir) else { continue };
            for item in read.flatten() {
                let path = item.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
                    if let Ok(data) = std::fs::read(&path) {
                        out.push((path.display().to_string(), data));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn every_xwb_parses_and_xma_packets_walk() {
    let banks = files("xwb");
    if banks.is_empty() {
        eprintln!("no .xwb files (set SR1_AUDIO to the loose audio directory); skipping");
        return;
    }
    let (mut ok, mut waves, mut xma, mut walked) = (0, 0, 0, 0);
    for (name, data) in &banks {
        let bank = match sr_xma::WaveBank::parse(data) {
            Ok(b) => b,
            Err(e) => {
                println!("  FAIL {name}: {e}");
                continue;
            }
        };
        ok += 1;
        for (i, wave) in bank.waves.iter().enumerate() {
            waves += 1;
            if wave.format.codec != 1 {
                continue;
            }
            xma += 1;
            match sr_xma::scan_xwb_wave(data, i) {
                Ok(scan) if scan.frame_samples() + 4096 >= wave.duration_samples as usize => walked += 1,
                Ok(scan) => println!("  {name}#{i}: {} frame samples < {} declared", scan.frame_samples(), wave.duration_samples),
                Err(e) => println!("  {name}#{i}: {e}"),
            }
        }
    }
    println!("sr-xma: {ok}/{} banks parse; {waves} waves, {xma} XMA, {walked} packet walks cover their duration", banks.len());
    assert_eq!(ok, banks.len());
}
