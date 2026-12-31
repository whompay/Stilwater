// SPDX-License-Identifier: Apache-2.0
//! gun102 (session 102): SR2 player SHOTGUN + shooting feel vs retail weapons.xtbl / GML1.xtbl. STILWATER_GUN102 (default ON, =0 old).
//! Probe test gun102_dump writes the retail tables + GML1 weapon anim groups (clip durations) to _engine_scratch/s102/gun102/.

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::sr2_gun70::on() && std::env::var("STILWATER_GUN102").map_or(true, |v| v.trim() != "0"))
}

/// QA log (STILWATER_GUN102_LOG=1): player fire-layer restarts / wraps (sr2_move82).
pub(crate) fn log102() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_GUN102_LOG").is_ok_and(|v| v.trim() == "1")) }
/// gun102: a single-shot click this many seconds before the refire ends is kept (GUESSED; retail input buffering lives in the exe).
pub(crate) const BUFFER102: f32 = 0.25;
/// gun102: retail weapons.xtbl Fire_Cone_Angle (pump 6.0, twelve_gauge 8.5, AS14 / XS-2 9) read as the FULL cone angle -> half-angle
/// for the pellet disk (GUESSED; old gun75 used it as the half-angle: pump pellets 2.1 m wide at 10 m, most missed a body).
pub(crate) fn cone_half102(cone: f32) -> f32 { if on() { cone * 0.5 } else { cone } }

thread_local! { static QA102: std::cell::Cell<Option<(glam::Vec3, glam::Vec3)>> = const { std::cell::Cell::new(None) }; } // (feet, aim dir)
fn qa_aim_pt() -> Option<glam::Vec3> {
    static P: std::sync::OnceLock<Option<glam::Vec3>> = std::sync::OnceLock::new();
    *P.get_or_init(|| std::env::var("STILWATER_GUN102_QA_AIM").ok().and_then(|v| { let f: Vec<f32> = v.split(';').filter_map(|x| x.trim().parse().ok()).collect(); (f.len() == 3).then(|| glam::Vec3::new(f[0], f[1], f[2])) }))
}
/// QA only (STILWATER_GUN102_QA_AIM=x;y;z engine coords, unset = nothing): sr2_gun70 frame70 aims from the player's head at this point
/// (so a QA side camera can show the shot without moving the aim). Returns (aim ray origin, dir).
pub(crate) fn qa_aim102(feet: glam::Vec3) -> Option<(glam::Vec3, glam::Vec3)> {
    // 'ped<d>' = the nearest live non-friend fighter (crowd ped / cop) within d m, chest height; else the fixed point
    static PED: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
    let ped = *PED.get_or_init(|| std::env::var("STILWATER_GUN102_QA_AIM").ok().and_then(|v| v.trim().strip_prefix("ped").map(|r| r.parse().unwrap_or(15.0))));
    let t = match ped {
        Some(r) => crate::sr2_combat::targets70().into_iter().filter(|x| !x.2).map(|x| x.1 + glam::Vec3::Y * 1.2).filter(|p| p.distance(feet) < r && p.distance(feet) > 2.0)
            .min_by(|a, b| a.distance(feet).total_cmp(&b.distance(feet))).or_else(|| QA102.with(|c| c.get()).map(|(f, d)| f + glam::Vec3::Y * 1.6 + d * 10.0))?,
        None => qa_aim_pt()?,
    };
    let o = feet + glam::Vec3::Y * 1.6;
    let d = (t - o).normalize_or_zero();
    QA102.with(|c| c.set(Some((feet, d))));
    Some((o, d))
}
/// QA only (STILWATER_GUN102_QA_CAM=side;height;fwd metres, needs GUN102_QA_AIM): camera beside the player, looking across the shot.
pub(crate) fn qa_cam102() -> Option<(glam::Vec3, glam::Vec3)> {
    static C: std::sync::OnceLock<Option<[f32; 3]>> = std::sync::OnceLock::new();
    let c = (*C.get_or_init(|| std::env::var("STILWATER_GUN102_QA_CAM").ok().and_then(|v| { let f: Vec<f32> = v.split(';').filter_map(|x| x.trim().parse().ok()).collect(); (f.len() == 3).then(|| [f[0], f[1], f[2]]) })))?;
    let (feet, d) = QA102.with(|q| q.get())?;
    let fwd = glam::Vec3::new(d.x, 0., d.z).normalize_or_zero();
    let side = fwd.cross(glam::Vec3::Y).normalize_or_zero();
    let eye = feet + side * c[0] + glam::Vec3::Y * c[1] + fwd * c[2];
    Some((eye, feet + glam::Vec3::Y * 1.3 + fwd * (c[2] * 0.5 + 0.6)))
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore]
    fn gun102_dump() {
        use std::fmt::Write as _;
        let out = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../_engine_scratch/s102/gun102");
        let _ = std::fs::create_dir_all(&out);
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("sr2");
        let mut names = String::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if l.ends_with(".xtbl") || l.contains("muzz") || l.contains("pump") || l.contains("shotgun") || l.contains("12gauge") || l.contains("gun_tracer") || l.contains("sg_") { let _ = writeln!(names, "{vn} {} {}", e.name, e.size); }
            }
        }
        let _ = std::fs::write(out.join("names.txt"), &names);
        for f in ["GML1.xtbl", "weapons.xtbl", "ammo.xtbl", "effects.xtbl", "items_3d.xtbl", "weapon_anims.xtbl", "anim_states.xtbl", "difficulty_levels.xtbl", "foley.xtbl", "weapon_effects.xtbl", "decals.xtbl", "gore.xtbl", "impacts.xtbl", "material_effects.xtbl"] {
            match inst.read(f) { Some(b) => { let _ = std::fs::write(out.join(f), &b); eprintln!("gun102 dump {f} {} bytes", b.len()); } None => eprintln!("gun102 dump {f} missing") }
        }
        let rig = crate::sr2_peds::load_rig2().expect("rig");
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("sr2");
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("vpp");
        let mut s = String::new();
        if let Ok(g) = inst.xtbl("GML1") {
            for set in g.records() {
                let Some(gs) = set.child("Groups") else { continue };
                for gr in gs.children_named("Group") {
                    let Some(name) = gr.get("group") else { continue };
                    let _ = writeln!(s, "GROUP {name}");
                    for (sec, item) in [("States", "State"), ("Actions", "Action")] {
                        let Some(st) = gr.child(sec) else { continue };
                        for x in st.children_named(item) {
                            let id = x.get("ID").unwrap_or("?");
                            for a in x.children_named("Animation") {
                                let f = a.get("Filename").unwrap_or("?");
                                let clip = f.trim().trim_end_matches(".animx").trim_end_matches(".ANIMX").to_string();
                                let fname = format!("{clip}.anim_pc");
                                let dur = vpp.find(&fname).and_then(|e| vpp.read(e).ok()).and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(&clip, &d, &rig).ok()).map(|c| c.duration());
                                let _ = writeln!(s, "  {sec} '{id}' -> {clip} dur {dur:?}");
                            }
                        }
                    }
                }
            }
        }
        let _ = std::fs::write(out.join("gml1_groups.txt"), &s);
        let mut a = String::new();
        for e in &vpp.entries { let l = e.name.to_ascii_lowercase(); if l.contains("_sg_") || l.contains("pump") || l.contains("shot") || l.contains("_sh_") || l.starts_with("w_") || l.contains("12g") { let _ = writeln!(a, "{} {}", e.name, e.size); } }
        let _ = std::fs::write(out.join("anims_sg.txt"), &a);
        eprintln!("gun102 dump done: names {} B, gml1 {} B, anims {} B", names.len(), s.len(), a.len());
    }
}
