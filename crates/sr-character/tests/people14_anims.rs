// SPDX-License-Identifier: Apache-2.0
//! people14: which locomotion clip each ambient anim set resolves to, and whether the
//! skeleton-set table (Parent_Skeleton, walk/idle variants) is readable from the packfiles.
//! Run: `cargo test -p sr-character --test people14_anims -- --ignored --nocapture`.

use sr_character::{Assets, Locomotion};

#[test]
#[ignore]
fn people14_anim_sets() {
    if std::env::var("SR1_PACKFILES").is_err() { return; }
    let Ok(a) = Assets::open_default() else { return };
    for set in ["GML1", "GFL1", "PML1", "PFL1", "GHL1", "PHL1", "CML1", "PFL1_High_Heels", "GML3", "GFL3", "ITEM_CHAR"] {
        let mut line = format!("SET {set}:");
        for st in [Locomotion::Idle, Locomotion::Walk, Locomotion::Run] {
            match a.locomotion_clip(set, st) {
                Ok((n, clip)) => line += &format!(" {st:?}={n}({:.2}s,{:.2}m/s)", clip.duration(), clip.root_motion_translation.length() / clip.duration().max(1e-3)),
                Err(_) => line += &format!(" {st:?}=NONE"),
            }
        }
        println!("{line}");
        match a.tables.get(set) {
            Ok(t) => {
                let r = t.records().first();
                let parent = r.and_then(|r| r.text_at("Parent_Skeleton")).unwrap_or("-");
                let mut ids = Vec::new();
                fn visit(e: &sr_tables::Element, ids: &mut Vec<(String, String)>) {
                    if e.name.eq_ignore_ascii_case("State") {
                        let id = e.text_at("ID").unwrap_or("").to_string();
                        let f = e.text_at("Animation/Filename").unwrap_or("").to_string();
                        let l = id.to_ascii_lowercase();
                        if l.starts_with("walk") || l.starts_with("idle") || l.starts_with("stand") || l == "run" { ids.push((id, f)); }
                    }
                    for c in &e.children { visit(c, ids); }
                }
                if let Some(r) = r { visit(r, &mut ids); }
                println!("  TABLE parent {parent} states {}: {:?}", ids.len(), ids.iter().take(24).collect::<Vec<_>>());
                for (_, f) in ids.iter().take(24) {
                    let n = f.trim_end_matches(".animx").to_ascii_lowercase();
                    if !n.is_empty() && !a.exists(&sr_character::xbox_name(&n, "anim_xbox2")) { println!("    missing clip {n}"); }
                }
            }
            Err(e) => println!("  TABLE none ({e})"),
        }
    }
}
