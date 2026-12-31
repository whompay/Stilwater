// SPDX-License-Identifier: Apache-2.0
//! look71: character material + cutscene motion fixes (session 71). See docs/agent_notes/look71.md.

/// look71: STILWATER_CSROOT71=0 = old linear root motion (csroot66: header T * t / duration).
pub(crate) fn csroot71_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CSROOT71").map_or(true, |v| v.trim() != "0"))
}

/// look71: SR2 clip root motion at `t` seconds from the clip FOOTER track (VERIFIED look71_probe on every TSSP01..04 clip
/// with root motion: footer positions start at 0 and end exactly at the header root_motion_translation, ~1 key / 2 ticks;
/// TSSP01-01 shot 2 GURD1 walks, stops at tick ~372-434 and walks on -> the old linear T * t / dur slid him = USER s71 'gliding').
/// Same frame as the header T (game space metres at the actor orientation). None = no footer positions (use the old path).
pub(crate) fn root_curve71(anim: &sr_anim::Anim, t: f32) -> Option<glam::Vec3> {
    if !csroot71_on() { return None; }
    anim.motion.as_ref()?.position_at(t * sr_anim::anim::TICKS_PER_SECOND) // Sr2Clip::new: motion = footer track (look71)
}

/// look71 QA: STILWATER_LOOK71_FOOT=1 logs the world feet of cutscene actors every frame ('look71 foot <name> t L R'),
/// so foot sliding (planted foot moving in world x/z) can be measured with CSROOT71 on/off.
pub(crate) fn foot_log71(name: &str, t: f32, rig: &sr_anim::Rig, g: &[glam::Mat4], base: &glam::Mat4) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_LOOK71_FOOT").is_ok_and(|v| v.trim() == "1")) { return; }
    let w = |n: &str| rig.find(n).and_then(|i| g.get(i)).map(|m| { let l = m.w_axis.truncate(); base.transform_point3(glam::Vec3::new(-l.x, l.y, l.z)) });
    if let (Some(l), Some(r)) = (w("L-Foot"), w("R-Foot")) {
        log::info!("look71 foot {name} {t:.3} {:.3} {:.3} {:.3} {:.3} {:.3} {:.3}", l.x, l.y, l.z, r.x, r.y, r.z);
    }
}

#[cfg(test)]
mod tests {
    /// look71: tss01 cutscene actors: bodies (draws per part: shader family + texture) and per-clip root motion
    /// (header T vs footer track).
    #[test]
    #[ignore]
    fn look71_probe() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let rig = crate::sr2_peds::load_rig2().unwrap();
        let mut names = Vec::new();
        for v in &inst.vpps { for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.starts_with("tssp0") && l.ends_with(".xtbl") && !l.contains("light") { names.push(e.name.clone()); } } }
        names.sort(); names.dedup();
        println!("look71 cutscenes {names:?}");
        let mut seen = std::collections::HashSet::new();
        for n in &names {
            let Some(x) = inst.read(n) else { continue };
            let Ok(def) = crate::sr2_cutscene::parse_def(&x) else { println!("look71 {n}: parse fail"); continue };
            println!("look71 {n}: chars {:?}", def.chars.iter().map(|c| format!("{}={}/{}", c.name, c.mesh, c.variant)).collect::<Vec<_>>());
            for c in &def.chars {
                if c.mesh.is_empty() || !seen.insert(format!("{}/{}", c.mesh, c.variant)) { continue; }
                let Some(b) = crate::sr2_peds::load_named_body(&rig, &c.mesh, &c.variant, 1) else { println!("look71   {} body MISSING", c.mesh); continue };
                for p in b.lods.first().into_iter().flatten() {
                    for d in &p.draws {
                        let s = d.sr2.as_ref();
                        println!("look71   {}/{} part {} draw tris {} tex {:?} fam {} makeup {} tattoo {}", c.mesh, c.variant, p.name, d.count / 3, d.texture, s.map_or("-", |s| s.shader_name), s.is_some_and(|s| s.makeup), s.is_some_and(|s| s.tattoo));
                    }
                }
            }
            for (si, sh) in def.shots.iter().enumerate() {
                for (ci, ch) in def.chars.iter().enumerate() {
                    let a = &sh.actors[ci];
                    if !a.present || a.hide { continue; }
                    let Some(cl) = &a.clip else { continue };
                    let Some(d) = inst.read(cl) else { continue };
                    let Ok(raw) = sr_anim::sr2_anim::Sr2Anim::parse(&d) else { continue };
                    let ft = raw.footer_track.as_ref();
                    let fp = ft.map_or(0, |f| f.positions.len());
                    let fr = ft.map_or(0, |f| f.rotations.len());
                    let first = ft.and_then(|f| f.positions.first().copied());
                    let last = ft.and_then(|f| f.positions.last().copied());
                    let mid: Vec<String> = ft.map(|f| f.positions.iter().zip(&f.pos_times).step_by((f.positions.len() / 8).max(1)).map(|(p, t)| format!("{t}:{:.2},{:.2},{:.2}", p.x, p.y, p.z)).collect()).unwrap_or_default();
                    println!("look71 {n} shot {} {} clip {cl} ticks {} T {:.2?} footer rot {fr} pos {fp} first {first:.2?} last {last:.2?} curve {mid:?}", si + 1, ch.name, raw.ticks, raw.root_motion_translation);
                }
            }
        }
    }
}
