// SPDX-License-Identifier: Apache-2.0
//! Real-data check: every `.xwb`, `.xsb`, `.xgs` (packfiles + `$SR1_AUDIO`).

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
fn every_xact_file_parses() {
    let (xwb, xsb, xgs) = (files("xwb"), files("xsb"), files("xgs"));
    if xwb.is_empty() && xsb.is_empty() && xgs.is_empty() {
        eprintln!("no XACT files (set SR1_AUDIO to the loose audio directory); skipping");
        return;
    }
    let mut fails = 0;
    let mut banks = Vec::new();
    for (name, data) in &xwb {
        match sr_xact::xwb::WaveBank::parse(data) {
            Ok(b) => banks.push(b),
            Err(e) => {
                fails += 1;
                println!("  FAIL {name}: {e}")
            }
        }
    }
    let mut sound_banks = Vec::new();
    for (name, data) in &xsb {
        match sr_xact::xsb::SoundBank::parse(data) {
            Ok(b) => sound_banks.push(b),
            Err(e) => {
                fails += 1;
                println!("  FAIL {name}: {e}")
            }
        }
    }
    let mut settings = 0;
    for (name, data) in &xgs {
        match sr_xact::xgs::GlobalSettings::parse(data) {
            Ok(_) => settings += 1,
            Err(e) => {
                fails += 1;
                println!("  FAIL {name}: {e}")
            }
        }
    }
    // Resolve every cue against the parsed wave banks.
    let (mut cues, mut resolved) = (0, 0);
    for bank in &sound_banks {
        for cue in bank.list_cues() {
            cues += 1;
            if bank.resolve_cue(&cue.name.clone(), &banks).is_ok() {
                resolved += 1;
            }
        }
    }
    println!(
        "sr-xact: {}/{} XWB, {}/{} XSB, {settings}/{} XGS parse; {resolved}/{cues} cues resolve",
        banks.len(), xwb.len(), sound_banks.len(), xsb.len(), xgs.len()
    );
    assert_eq!(fails, 0);
}
