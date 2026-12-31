// SPDX-License-Identifier: Apache-2.0
//! sr2fix57: SR2-mode visual/UI leftovers. Master switch STILWATER_SR2FIX57 (default ON, =0 old);
//! per item STILWATER_<ITEM>57=0 turns one item off.
use glam::Vec3;

/// Item switch: STILWATER_SR2FIX57=0 turns all off, STILWATER_<item>=0 one item. Default ON.
pub(crate) fn on(item: &str) -> bool {
    let off = |k: &str| std::env::var(k).is_ok_and(|v| v.trim() == "0");
    !off("STILWATER_SR2FIX57") && !off(item)
}

fn env_f32(name: &str, default: f32) -> f32 {
    std::env::var(name).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(default)
}

/// Retail SR2 Player-Creation-Lightset.xtbl (misc, light set "ALL DAY", VERIFIED values): the character lights
/// (LightCharacter=1): name, colour, multiplier, position (body frame: x right, y up, z forward - GUESSED frame,
/// same as the SR1 creator set), attenuation start..end. The ShadowCast light lights only the level (skipped).
pub(crate) const SR2_CREATOR_LIGHTS: [([f32; 3], [f32; 3], f32, [f32; 2]); 4] = [
    ([-1.23095, 1.60414, 0.712345], [0.675, 0.573, 0.557], 0.910001, [2.1, 2.85]),   // PC Front Left
    ([1.231, 1.53224, 0.712345], [0.722, 0.722, 0.722], 1.38, [1.35, 2.225]),        // PC Front Right
    ([-0.780513, 2.09515, -0.731334], [0.922, 0.518, 0.475], 1.4, [2.15, 4.075]),    // PC Rim Left
    ([-0.00217135, 2.41155, -0.499082], [0.475, 0.983, 0.475], 2.0, [0.899999, 1.075]), // PC Hair Rim
];
/// Retail cs_slate Char_Ambient_Color 0.144 grey (VERIFIED).
pub(crate) const SR2_CREATOR_AMBIENT: f32 = 0.144;

/// CLIGHT57: retail creator light set around the SR2 player while the SR2 creator is open.
/// Our shader falls off (1-d/r)^2 from 0 (retail: flat to `start`, fades to `end`) -> r = end * LR, i = mult * LI
/// (STILWATER_CLIGHT57_LR / _LI, GUESSED tuning like the SR1 creator).
pub(crate) fn creator_lights(feet: Vec3, facing: f32) -> [sr_render::PointLight; sr_render::PointLight::MAX] {
    let mut out = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
    let lr = env_f32("STILWATER_CLIGHT57_LR", 1.6);
    let li = env_f32("STILWATER_CLIGHT57_LI", 1.6);
    let sx = env_f32("STILWATER_CLIGHT57_SX", 1.0);
    let fwd = Vec3::new(-facing.sin(), 0., -facing.cos());
    let right = fwd.cross(Vec3::Y);
    for (i, (p, c, m, att)) in SR2_CREATOR_LIGHTS.iter().enumerate() {
        out[i] = sr_render::PointLight { position: feet + right * (p[0] * sx) + Vec3::Y * p[1] + fwd * p[2], color: Vec3::from(*c), radius: att[1] * lr, intensity: m * li };
    }
    out
}

/// Saved ambient while the creator light set owns the lighting (restored on close).
static SAVED_AMB: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);

/// CLIGHT57 per creator frame: lights + ambient floor (retail char ambient).
pub(crate) fn creator_light_frame(renderer: &mut sr_render::Renderer, feet: Vec3, facing: f32) {
    if !on("STILWATER_CLIGHT57") { return; }
    renderer.lighting.local_lights = creator_lights(feet, facing);
    let mut s = SAVED_AMB.lock().unwrap();
    if s.is_none() {
        *s = Some(renderer.lighting.tod.ambient);
        log::info!("sr2fix57: CLIGHT57 creator light set on (4 retail character lights, ambient {:?} -> max {})", renderer.lighting.tod.ambient, SR2_CREATOR_AMBIENT * env_f32("STILWATER_CLIGHT57_AK", 1.0));
    }
    let a = SR2_CREATOR_AMBIENT * env_f32("STILWATER_CLIGHT57_AK", 1.0);
    let base = s.unwrap();
    renderer.lighting.tod.ambient = base.max(Vec3::splat(a));
}

/// CLIGHT57 creator closed: lights off, ambient back.
pub(crate) fn creator_light_off(renderer: &mut sr_render::Renderer) {
    if let Some(a) = SAVED_AMB.lock().unwrap().take() {
        renderer.lighting.tod.ambient = a;
        renderer.lighting.local_lights = [sr_render::PointLight::default(); sr_render::PointLight::MAX];
        log::info!("sr2fix57: CLIGHT57 creator light set off");
    }
}

#[cfg(test)]
mod tests {
    /// MOUTH57: build the SR2 player body male vs female (log lines = batches drawn / hidden per mesh).
    #[test]
    #[ignore]
    fn sr2fix57_bodies() {
        let _ = env_logger::builder().is_test(true).filter_level(log::LevelFilter::Info).try_init();
        for p in ["male_white", "female_white", "female_black"] {
            let mut l = crate::sr2_player::Sr2Look::default_male();
            l.preset = p.into();
            let b = crate::sr2_player::build_body(&l);
            eprintln!("MOUTH57 {p}: parts {:?}", b.as_ref().map(|b| b.lods[0].iter().map(|x| format!("{}:{}", x.name, x.indices.len() / 3)).collect::<Vec<_>>()));
        }
    }
    /// SAVE57: mission progress survives an SR2 save encode/decode.
    #[test]
    fn sr2fix57_save_missions() {
        super::set_missions57(Vec::new());
        super::mission_set57("tss01", false);
        super::mission_set57("tss01", true);
        let g = crate::saves::Saves::for_game(crate::saves::Game::Sr2).sr2_snapshot(glam::Vec3::new(1., 2., 3.), 0.5, String::new(), 17.25);
        let b = crate::savefile::encode(&g).unwrap();
        let d = crate::savefile::decode(&b).unwrap();
        eprintln!("sr2fix57 save: missions {:?} tod {}", d.missions, d.time_of_day_minutes);
        assert_eq!(d.missions.len(), 1);
        assert!(d.missions[0].completed && d.missions[0].attempts == 1 && d.missions[0].id == "tss01");
        assert_eq!(d.time_of_day_minutes, 1035);
        assert!(super::mission_done57("tss01"));
    }
    /// MOUTH57 diagnosis: cmbod_human + gender morphs: seam split vertices, mouth region deltas.
    #[test]
    #[ignore]
    fn sr2fix57_mouth() {
        use sr_formats::sr2_charmesh::{load_sr2_charmesh, sr2_name_crc};
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("no SR2"); return };
        for mesh in ["cmbod_human", "cmtet_humanteeth"] {
            let m = match load_sr2_charmesh(&inst, mesh) { Ok(m) => m, Err(e) => { eprintln!("{mesh}: {e}"); continue } };
            let l = &m.lods[0];
            let base: Vec<[f32; 3]> = l.vertices.iter().map(|v| v.pos).collect();
            let mo = sr_formats::sr2_morph::load_sr2_morph(&inst, &format!("{mesh}_pc"));
            let Ok(mo) = mo else { eprintln!("{mesh}: no morph bank, {} verts", base.len()); continue };
            if mesh == "cmbod_human" {
                // FACE57: every player_creation Morph_Info key: present in the bank? deltas / max |d| (m)
                let (mut hit, mut miss) = (Vec::new(), Vec::new());
                for (info, keys) in crate::sr2_wear::morph_infos(&inst) {
                    for (k, _, _) in keys {
                        let h = sr2_name_crc(&k);
                        match mo.sections[0].iter().find(|t| t.hash == h) {
                            Some(t) => { let mx = t.deltas.iter().flat_map(|d| d.dpos).fold(0f32, |a, b| a.max(b.abs())); hit.push(format!("{info}/{k}:{}:{mx:.4}", t.deltas.len())); }
                            None => miss.push(format!("{info}/{k}")),
                        }
                    }
                }
                eprintln!("FACE57 morph keys found {} missing {}: {}\nMISSING: {:?}", hit.len(), miss.len(), hit.join(" "), miss);
            }
            eprintln!("{mesh}: verts {} morph sections {} part counts {:?} targets {}", base.len(), mo.sections.len(), mo.part_counts, mo.sections[0].len());
            for g in ["male", "female"] {
                let mut pos = base.clone();
                let mut n = 0;
                for k in [format!("body gender {g}"), format!("face gender {g}")] { n += mo.apply(sr2_name_crc(&k), 1.0, &mut pos, None); }
                // seam groups: same base position (0.05 mm)
                let key = |p: &[f32; 3]| ((p[0] * 20000.).round() as i64, (p[1] * 20000.).round() as i64, (p[2] * 20000.).round() as i64);
                let mut groups: std::collections::HashMap<(i64, i64, i64), Vec<usize>> = Default::default();
                for (i, p) in base.iter().enumerate() { groups.entry(key(p)).or_default().push(i); }
                let (mut split, mut maxgap, mut at) = (0, 0f32, [0f32; 3]);
                for v in groups.values().filter(|v| v.len() > 1) {
                    for &i in &v[1..] {
                        let d = ((pos[i][0] - pos[v[0]][0]).powi(2) + (pos[i][1] - pos[v[0]][1]).powi(2) + (pos[i][2] - pos[v[0]][2]).powi(2)).sqrt();
                        if d > 0.0005 { split += 1; if d > maxgap { maxgap = d; at = base[i]; } }
                    }
                }
                // head front region: y > 1.4: max delta + where
                let (mut md, mut mp) = (0f32, [0f32; 3]);
                for (b, p) in base.iter().zip(&pos) { let d = ((p[0] - b[0]).powi(2) + (p[1] - b[1]).powi(2) + (p[2] - b[2]).powi(2)).sqrt(); if b[1] > 1.4 && d > md { md = d; mp = *b; } }
                eprintln!("  {g}: deltas {n}, seam groups split {split} max gap {maxgap:.4} at {at:?}; head max delta {md:.4} at {mp:?}");
                // mouth-area profile: midline vertices |x| < 0.006, y in head, sort by y: print y, z before/after
                let mut mid: Vec<usize> = (0..base.len()).filter(|&i| base[i][0].abs() < 0.004 && base[i][1] > 1.5 && base[i][1] < 1.72).collect();
                mid.sort_by(|&a, &b| base[a][1].total_cmp(&base[b][1]));
                let s: Vec<String> = mid.iter().map(|&i| format!("{:.3}/{:.3}->{:.3}/{:.3}", base[i][1], base[i][2], pos[i][1], pos[i][2])).collect();
                eprintln!("  {g} midline y/z: {}", s.join(" "));
            }
        }
    }
}

// ---- SAVE57: SR2 save mission progress (filled by sr2mission57) + time of day restore ----
/// SR2 mission progress of the running SR2 game (saved in SaveGame.missions of SR2 saves, restored on load,
/// cleared on NEW GAME > SAINTS ROW 2). sr2mission57 writes it with `mission_set57`.
static MISSIONS57: std::sync::Mutex<Vec<crate::savefile::MissionRecord>> = std::sync::Mutex::new(Vec::new());

/// SR2 mission progress (copy) for the save.
pub(crate) fn missions57() -> Vec<crate::savefile::MissionRecord> {
    if !on("STILWATER_SAVE57") { return Vec::new(); }
    MISSIONS57.lock().map(|m| m.clone()).unwrap_or_default()
}
/// Replace all progress (save load / new game = empty).
pub(crate) fn set_missions57(v: Vec<crate::savefile::MissionRecord>) {
    if let Ok(mut m) = MISSIONS57.lock() { *m = v; }
}
/// sr2mission57 API: record mission `id` (e.g. "tss01"): `completed` true on mission success; every call with
/// completed=false counts an attempt (call once per mission start). Unlocked is set.
#[allow(dead_code)]
pub(crate) fn mission_set57(id: &str, completed: bool) {
    let Ok(mut m) = MISSIONS57.lock() else { return };
    let i = match m.iter().position(|r| r.id.eq_ignore_ascii_case(id)) {
        Some(i) => i,
        None => { m.push(crate::savefile::MissionRecord { id: id.to_ascii_lowercase(), completed: false, unlocked: true, attempts: 0, completion_time_ms: 0, cash_rewarded: 0, respect_rewarded: 0, props_rewarded: 0 }); m.len() - 1 }
    };
    let r = &mut m[i];
    r.unlocked = true;
    if completed { r.completed = true; r.completion_time_ms = crate::savefile::unix_time_ms(); } else { r.attempts = r.attempts.saturating_add(1); }
    log::info!("sr2fix57: SR2 mission progress {} completed {} attempts {}", r.id, r.completed, r.attempts);
}
/// sr2mission57 API: is SR2 mission `id` completed in this game.
#[allow(dead_code)]
pub(crate) fn mission_done57(id: &str) -> bool {
    MISSIONS57.lock().is_ok_and(|m| m.iter().any(|r| r.completed && r.id.eq_ignore_ascii_case(id)))
}

/// QA: STILWATER_SR2FIX57_QA="t:command;t:command" (seconds from start, console commands e.g. 'map sr2' / 'map sr1'),
/// typed into the developer console as the user would (sr2exit56 NEXT check: map sr2 -> map sr1 -> quit).
pub(crate) fn qa_cmd57(dt: f32) -> Option<String> {
    static QA: std::sync::Mutex<Option<(f32, Vec<(f32, String)>)>> = std::sync::Mutex::new(None);
    let mut g = QA.lock().ok()?;
    let q = g.get_or_insert_with(|| (0.0, std::env::var("STILWATER_SR2FIX57_QA").unwrap_or_default().split(';')
        .filter_map(|e| e.split_once(':')).filter_map(|(t, c)| Some((t.trim().parse::<f32>().ok()?, c.trim().to_string()))).collect()));
    if q.1.is_empty() { return None; }
    q.0 += dt.max(0.0);
    let i = q.1.iter().position(|(t, _)| *t <= q.0)?;
    let (_, c) = q.1.remove(i);
    log::info!("sr2fix57 QA: console '{c}' at {:.1} s", q.0);
    Some(c)
}
