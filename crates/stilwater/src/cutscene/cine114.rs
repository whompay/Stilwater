// SPDX-License-Identifier: Apache-2.0
//! cine114 (s114): cutscene follow-ups. (1) hand-prop offsets outside tss_intro (hitman_chinatown Wong magnum,
//! lc10_scene02 Angelo cellphone); (2) tod105 light set pick (lc08_scene01 'Midnight1' at noon).
//! Analysis tests write out/s114/cine114/*.txt.

/// csprop114 (s114): cutscene held-prop Lua fixes outside tss_intro. STILWATER_CSPROP114=0 = old.
/// - npc_unholster_best_weapon(weapon, actor): the actor is the last argument (hitman_chinatown Wong's magnum).
/// - npc_holster(actor): the held item is put away (lc10_scene02 Angelo's cellphone).
pub fn csprop_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSPROP114").map_or(true, |v| v.trim() != "0"))
}

/// csprop114: actor name of an npc_unholster_best_weapon argument list (`"CS_x"` or `"weapon", "CS_x"`).
pub fn unholster_actor(args: &str) -> String {
    args.split(',').map(|x| x.trim().trim_matches('"').trim()).filter(|x| !x.is_empty()).last().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::super::def;
    use std::fmt::Write as _;
    use std::sync::Arc;

    #[test]
    fn csprop114_unholster_actor() {
        assert_eq!(super::unholster_actor(r#""magnuml", "CS_wong""#), "CS_wong");
        assert_eq!(super::unholster_actor(r#""CS_angelo""#), "CS_angelo");
    }

    /// kd114: the two retail get-up clips start lying on opposite sides (chest normal y sign) - the rule that picks the
    /// clip for a thrown actor depends on it. Also prints pelvis / head heights at the first and last frame.
    #[test]
    fn kd114_getup_sides() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("kd114: no packfiles, skipped"); return };
        let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).expect("packs"));
        let assets = sr_character::Assets::from_packset(packs.clone());
        let c = crate::entities::load_char(&assets, "pd_x_m_poor-01").expect("char");
        let rig = &c.ch.rig;
        let mut ys = Vec::new();
        for clip in ["gml1_fl_bk_getup", "gml1_fl_fr_getup"] {
            let a = assets.anim(clip).expect("clip");
            for t in [0.0, a.duration()] {
                let (pel, head, ny) = crate::mission::actors::body114(rig, &a.sample(rig, t)).expect("bones");
                eprintln!("kd114: {clip} t {t:.2} dur {:.2} pelvis {pel:.2?} head {head:.2?} chest-normal y {ny:.2}", a.duration());
                if t == 0.0 { ys.push(ny); }
            }
        }
        assert!(ys[0] * ys[1] < 0.0, "get-up clips start on opposite sides: {ys:?}");
    }

    /// csprop114 census: every cutscene Lua with npc_holster / npc_unholster_best_weapon; the actors' item timeline and
    /// armed shot after def::load (out/s114/cine114/holster114.txt).
    #[test]
    fn csprop114_census() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("csprop114: no packfiles, skipped"); return };
        let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).expect("packs"));
        let mut s = String::new();
        for n in def::all_names(&packs) {
            let Ok(b) = packs.read(&format!("{n}.lua")) else { continue };
            let txt = String::from_utf8_lossy(&b).to_string();
            let calls: Vec<&str> = txt.lines().map(str::trim).filter(|l| l.starts_with("npc_holster") || l.starts_with("npc_unholster")).collect();
            if calls.is_empty() { continue; }
            let _ = writeln!(s, "{n}: {calls:?}");
            if let Ok(d) = def::load(&packs, &n) {
                for a in d.actors.iter().filter(|a| !a.items.is_empty() || a.armed.is_some()) {
                    let _ = writeln!(s, "   {} items {:?} armed {:?}", a.name, a.items, a.armed);
                }
            }
        }
        std::fs::write(out_dir().join("holster114.txt"), &s).expect("write");
    }

    fn out_dir() -> std::path::PathBuf {
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../out/s114/cine114");
        let _ = std::fs::create_dir_all(&out);
        out
    }

    /// cine114_props: Lua equip lines, actor items, and per clip the hand-prop bones: offset from bind, rig-space
    /// position, nearest other bone (holster? table?), hand / pelvis / head positions.
    #[test]
    fn cine114_props() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("cine114: no packfiles, skipped"); return };
        let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).expect("packs"));
        let assets = sr_character::Assets::from_packset(packs.clone());
        let mut s = String::new();
        for scene in ["hitman_chinatown", "lc10_scene02"] {
            let _ = writeln!(s, "==== {scene}");
            if let Ok(b) = packs.read(&format!("{scene}.lua")) {
                for l in String::from_utf8_lossy(&b).lines() {
                    let ll = l.to_ascii_lowercase();
                    if ll.contains("equip") || ll.contains("weapon") || ll.contains("item") || ll.contains("holster") || ll.contains("phone") { let _ = writeln!(s, "lua: {}", l.trim()); }
                }
            }
            let Ok(d) = def::load(&packs, scene) else { let _ = writeln!(s, "no def"); continue };
            let starts: Vec<f32> = d.camera.shots.iter().map(|x| x.start).collect();
            let _ = writeln!(s, "shots {:?}", starts.iter().map(|t| format!("{t:.2}")).collect::<Vec<_>>());
            for a in &d.actors {
                let _ = writeln!(s, "actor {} preset {} items {:?} armed {:?}", a.name, a.preset, a.items, a.armed);
                if a.items.is_empty() { continue; }
                let Ok(c) = crate::entities::load_char(&assets, &a.preset) else { continue };
                let rig = &c.ch.rig;
                let tags: Vec<(String, usize)> = rig.tags.iter().filter(|t| t.name.to_ascii_lowercase().contains("hand")).map(|t| (t.name.clone(), t.bone)).collect();
                let _ = writeln!(s, "  tags {:?}", tags.iter().map(|(n, b)| format!("{n}->{}#{} bind ({:.3},{:.3},{:.3}) parent {:?}", rig.bones[*b].name, b, rig.bones[*b].local_offset.x, rig.bones[*b].local_offset.y, rig.bones[*b].local_offset.z, rig.bones[*b].parent.map(|p| rig.bones[p].name.clone()))).collect::<Vec<_>>());
                let pel = rig.find("Pelvis").or_else(|| rig.find("Bip01 Pelvis"));
                let head = rig.find("Head").or_else(|| rig.find("Bip01 Head"));
                for (shot, _, clip) in &a.shots {
                    let Some(clip) = clip else { continue };
                    let Ok(anim) = assets.anim(clip) else { continue };
                    let t0 = starts.get(*shot).copied().unwrap_or(0.0);
                    let dur = anim.duration();
                    let _ = writeln!(s, "  clip {clip} shot {} t0 {t0:.2} dur {dur:.2}", shot + 1);
                    for k in 0..=4 {
                        let lt = dur * k as f32 / 4.0;
                        let loc = anim.sample_local_trs(rig, lt);
                        let g = anim.sample(rig, lt);
                        let mut line = format!("    t {lt:.2} (cs {:.2})", t0 + lt);
                        if let Some(p) = pel { let v = g[p].w_axis; let _ = write!(line, " pelvis ({:.2},{:.2},{:.2})", v.x, v.y, v.z); }
                        if let Some(p) = head { let v = g[p].w_axis; let _ = write!(line, " head ({:.2},{:.2},{:.2})", v.x, v.y, v.z); }
                        for (n, b) in &tags {
                            let off = loc[*b].1 - rig.bones[*b].local_offset;
                            let p = g[*b].w_axis.truncate();
                            let par = rig.bones[*b].parent.map(|pp| g[pp].w_axis.truncate()).unwrap_or_default();
                            let near = rig.bones.iter().enumerate().filter(|(i, bb)| *i != *b && !bb.name.to_ascii_lowercase().contains("prop")).map(|(i, bb)| ((g[i].w_axis.truncate() - p).length(), bb.name.clone())).min_by(|x, y| x.0.total_cmp(&y.0));
                            let _ = write!(line, " | {n} off {:.3} ({:.2},{:.2},{:.2}) pos ({:.2},{:.2},{:.2}) hand ({:.2},{:.2},{:.2}) near {:?}", off.length(), off.x, off.y, off.z, p.x, p.y, p.z, par.x, par.y, par.z, near.map(|(d, nm)| format!("{nm} {d:.2}")));
                        }
                        let _ = writeln!(s, "{line}");
                    }
                }
            }
        }
        for n in ["hitman_chinatown", "lc10_scene02", "lc08_scene01", "lc09_scene02", "lc03_scene01", "vk05_scene05", "vk06b_scene01"] {
            if let Ok(b) = packs.read(&format!("{n}.lua")) { let _ = std::fs::write(out_dir().join(format!("{n}.lua.txt")), &b); }
            for x in [format!("cutscene_{n}_lightsets.xtbl"), format!("{n}_lightsets.xtbl")] {
                if let Ok(b) = packs.read(&x) { let _ = std::fs::write(out_dir().join(format!("{x}.txt")), &b); }
            }
        }
        std::fs::write(out_dir().join("props114.txt"), &s).expect("write");
        eprintln!("cine114 props: {} bytes", s.len());
    }

    /// cine114_tod: every cutscene with a _lightsets.xtbl: Lua set_time_of_day, the LightSet headers, tod105 pick at
    /// the scene hour / noon.
    #[test]
    fn cine114_tod() {
        let Some(dir) = crate::find_packfiles(None) else { eprintln!("cine114: no packfiles, skipped"); return };
        let packs = Arc::new(sr_formats::vpp::PackSet::open_dir(&dir).expect("packs"));
        let mut s = String::new();
        for n in def::all_names(&packs) {
            let Some(bytes) = [format!("cutscene_{n}_lightsets.xtbl"), format!("{n}_lightsets.xtbl")].into_iter().find_map(|x| packs.read(&x).ok()) else { continue };
            let text = String::from_utf8_lossy(&bytes).to_string();
            let mut heads = Vec::new();
            let mut rest = text.as_str();
            while let Some(a) = rest.find("<LightSet>") {
                rest = &rest[a + 10..];
                let b = rest.find("</LightSet>").unwrap_or(rest.len());
                let blk = &rest[..b];
                let f = |k: &str| blk.find(&format!("<{k}>")).and_then(|i| blk[i + k.len() + 2..].find(&format!("</{k}>")).map(|j| blk[i + k.len() + 2..i + k.len() + 2 + j].trim().to_string()));
                heads.push(format!("{:?} {:?}-{:?} n{}", f("Name"), f("StartTime"), f("EndTime"), blk.matches("<LightProperties>").count()));
                rest = &rest[b.min(rest.len())..];
            }
            let mut tod = Vec::new();
            if let Ok(b) = packs.read(&format!("{n}.lua")) {
                for l in String::from_utf8_lossy(&b).lines() { if l.to_ascii_lowercase().contains("time_of_day") { tod.push(l.trim().to_string()); } }
            }
            let d = def::load(&packs, &n).ok();
            let h = d.as_ref().and_then(|d| d.time_of_day);
            let pick = |hr: f32| super::super::lights::pick_set105(&bytes, hr).map(|x| format!("{} ({})", x.0, x.1.len()));
            let _ = writeln!(s, "{n}: lua {tod:?} parsed hour {h:?} sets {heads:?} pick@scene {:?} pick@12 {:?} pick@0 {:?}", h.and_then(|h| pick(h)), pick(12.0), pick(0.0));
        }
        // tod105 lc08_scene01 (VERIFIED bytes): sets Midnight 0-359 / Midnight1 400-2159 / Daytime 2200-2359; Midnight1 has
        // the SAME 19 lights + ambient as Midnight, Daytime = those + Omni03. The noon pick 'Midnight1' is the data's own
        // time range (set names are labels, cf. vk05_scene05 'Midnight' 800-1759), so tod105 is right; nothing to fix.
        if let Some(b) = packs.read("lc08_scene01_lightsets.xtbl").ok().or_else(|| packs.read("cutscene_lc08_scene01_lightsets.xtbl").ok()) {
            let noon = super::super::lights::pick_set105(&b, 12.0).expect("lc08 sets");
            let night = super::super::lights::pick_set105(&b, 1.0).expect("lc08 sets");
            assert_eq!(noon.0, "Midnight1");
            assert_eq!(noon.1.len(), night.1.len());
            assert!(noon.1.iter().zip(&night.1).all(|(a, b)| a.name == b.name && (a.multiplier - b.multiplier).abs() < 1e-6));
        }
        std::fs::write(out_dir().join("tod114.txt"), &s).expect("write");
        eprintln!("cine114 tod: {} lines", s.lines().count());
    }
}
