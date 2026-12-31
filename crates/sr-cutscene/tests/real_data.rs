// SPDX-License-Identifier: Apache-2.0
//! Real-data check over every `.cts` in `$SR1_PACKFILES`.

use sr_cutscene::{Value, parse};
use sr_formats::vpp::PackSet;

#[test]
fn every_cts_parses() {
    let Ok(dir) = std::env::var("SR1_PACKFILES") else {
        eprintln!("SR1_PACKFILES not set; skipping");
        return;
    };
    let packs = PackSet::open_dir(dir).expect("open packfiles");
    let (mut total, mut ok, mut sections, mut directives, mut raw) = (0, 0, 0, 0, 0);
    let (mut navs, mut cutscenes, mut humans, mut vehicles, mut audio) = (0, 0, 0, 0, 0);
    let mut section_names = std::collections::BTreeMap::<String, usize>::new();
    let mut raw_examples = Vec::new();
    for (archive, entry) in packs.by_extension("cts") {
        total += 1;
        let data = archive.read(entry).expect("read cts");
        let file = match parse(&data) {
            Ok(f) => f,
            Err(e) => {
                println!("  FAIL {}: {e}", entry.name);
                continue;
            }
        };
        ok += 1;
        sections += file.sections.len();
        for s in &file.sections {
            *section_names.entry(s.name.to_ascii_lowercase()).or_default() += 1;
            for d in &s.entries {
                directives += 1;
                if let Value::Raw(r) = &d.value {
                    raw += 1;
                    if raw_examples.len() < 8 {
                        raw_examples.push(format!("{}:{} ${}: {r}", entry.name, d.line, d.key));
                    }
                }
            }
        }
        let scene = file.scene();
        navs += scene.navpoints.len();
        cutscenes += scene.cutscenes.len();
        humans += scene.characters.len();
        vehicles += scene.vehicles.len();
        audio += scene.audio_emitters.len();
    }
    println!("  sections: {section_names:?}");
    println!("  Raw (unclassified) values, e.g.: {raw_examples:#?}");
    println!(
        "sr-cutscene: {ok}/{total} .cts parse; {sections} sections, {directives} directives ({raw} raw); \
         {navs} navpoints, {cutscenes} cutscenes, {humans} characters, {vehicles} vehicles, {audio} audio emitters"
    );
    assert_eq!(ok, total);
}
