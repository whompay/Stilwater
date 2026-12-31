// SPDX-License-Identifier: Apache-2.0
//! tss139 (#195 / #194, tss01 Canonized): switches + a QA camera/shot harness.
//!
//! SEED139 (`STILWATER_SEED139=0` = old): a mission human of a GENERIC character type (`<gang>_X_...`, e.g. TS_X_M_Thug2-01)
//! without `+Variant` spawns with a per-actor seeded look (`@seed`, as cutscene extras since CSVAR130). Was: the bare type =
//! seed 0 = first variant, top-chance VIDs, no tints -> every tss01 Thug2-01 (thug2/4/6/8, spec2/4/6/8) was the SAME big
//! black-tee guy. Retail random look for an unspecified variant = GUESSED (same rule as CSVAR130).
//! HIDE139 (`STILWATER_HIDE139=0` = old): tss01 only - members of the group created by `cutscene_play(name, group)` start
//! hidden until the script character_show's them (retail tss01.lua shows thug1-5, spec1-8 and the 4 story characters;
//! thug6/7/8 are never shown during the fight - VERIFIED lua; "group starts hidden" = exe rule GUESSED from the lua pattern
//! tss01 / lc04 / vk02), and hidden tss01 actors are not drawn and not hittable.
use glam::Vec3;

pub fn seed139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEED139").map_or(true, |v| v.trim() != "0"))
}
pub fn hide139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HIDE139").map_or(true, |v| v.trim() != "0"))
}

/// SEED139: preset string for a mission human (`char_type`, `+Variant`).
pub fn preset139(mission: &str, actor: &str, char_type: &str, variant: Option<&str>) -> String {
    let generic = char_type.split('_').nth(1).is_some_and(|t| t.eq_ignore_ascii_case("x"));
    let has_var = variant.is_some_and(|v| { let v = v.trim().trim_matches('"').trim(); !v.is_empty() && !v.eq_ignore_ascii_case("undefined") });
    if !seed139_on() || !generic || has_var || char_type.contains('@') || char_type.contains('#') { return char_type.to_owned(); }
    let seed = sr_hash::volition_crc(format!("{}/{}", mission.to_ascii_lowercase(), actor.to_ascii_lowercase()).as_bytes()) | 1;
    format!("{char_type}@{seed}")
}

/// QA only: STILWATER_CAM139 = "x y z yaw pitch;..." render cameras cycled while `active` (mission running, no cutscene):
/// every STILWATER_CAM139_EVERY s (default 1) the next camera, one shot 0.5 s after the switch, label
/// <STILWATER_CAM139_TAG>_<n>_c<cam>, at most STILWATER_CAM139_SHOTS (default 30) shots.
static CUR: std::sync::Mutex<Option<(Vec3, f32, f32)>> = std::sync::Mutex::new(None);
static ST: std::sync::Mutex<(f32, i64, u32, bool)> = std::sync::Mutex::new((0.0, -1, 0, false));

fn cams() -> &'static Vec<(Vec3, f32, f32)> {
    static C: std::sync::OnceLock<Vec<(Vec3, f32, f32)>> = std::sync::OnceLock::new();
    C.get_or_init(|| std::env::var("STILWATER_CAM139").unwrap_or_default().split(';').filter_map(|c| {
        let v: Vec<f32> = c.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        (v.len() >= 5).then(|| (Vec3::new(v[0], v[1], v[2]), v[3], v[4]))
    }).collect())
}
fn env_f(k: &str, d: f32) -> f32 { std::env::var(k).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d) }

pub fn cam139() -> Option<(Vec3, f32, f32)> { CUR.lock().ok().and_then(|c| *c) }

pub fn frame139(dt: f32, active: bool, actors: &[crate::mission::actors::Actor], hidden: &std::collections::HashSet<u64>, ground: impl Fn(Vec3) -> Option<f32>) -> Option<String> {
    let cs = cams();
    if cs.is_empty() { return None; }
    let mut st = ST.lock().ok()?;
    if !active { if let Ok(mut c) = CUR.lock() { *c = None; } return None; }
    let every = env_f("STILWATER_CAM139_EVERY", 1.0).max(0.6);
    let max = env_f("STILWATER_CAM139_SHOTS", 30.0) as u32;
    if st.2 >= max { if let Ok(mut c) = CUR.lock() { *c = None; } return None; }
    st.0 += dt;
    let step = (st.0 / every).floor() as i64;
    if step != st.1 {
        st.1 = step;
        st.3 = false;
        let i = (step as usize) % cs.len();
        if let Ok(mut c) = CUR.lock() { *c = Some(cs[i]); }
    }
    if !st.3 && st.0 - st.1 as f32 * every >= 0.5 {
        st.3 = true;
        st.2 += 1;
        let i = (st.1 as usize) % cs.len();
        let mut s = String::new();
        for a in actors.iter().filter(|a| a.alive) {
            let g = ground(a.pos).map_or("-".into(), |g| format!("{:+.2}", a.pos.y - g));
            s += &format!(" | {} {} ({:.2},{:.2},{:.2}) yaw {:.1} above-ground {g}{}", a.name, a.preset, a.pos.x, a.pos.y, a.pos.z, a.yaw.to_degrees(), if hidden.contains(&a.id) { " HIDDEN" } else { "" });
        }
        log::info!("tss139 qa: shot {} cam {i} t {:.1}{s}", st.2, st.0);
        let tag = std::env::var("STILWATER_CAM139_TAG").unwrap_or_else(|_| "s139/tss139/q".into());
        return Some(format!("{tag}_{:02}_c{i}", st.2));
    }
    None
}

/// QA only: STILWATER_CAM139_SKIP=1 skips a mission cutscene after 3 s (as the mission bot).
pub fn skip139(dt: f32, cs: bool) -> bool {
    static T: std::sync::Mutex<f32> = std::sync::Mutex::new(0.0);
    if !std::env::var("STILWATER_CAM139_SKIP").is_ok_and(|v| v.trim() == "1") { return false; }
    let Ok(mut t) = T.lock() else { return false };
    if !cs { *t = 0.0; return false; }
    *t += dt;
    if *t > 3.0 { *t = 0.0; log::info!("tss139 qa: skip cutscene"); return true; }
    false
}

/// STAIR139 (#194, `STILWATER_STAIR139=0` = old): tss01_fighters members that are not in the player's party stay on their
/// retail tss01.cts start navs (tss01_Ts_x_m_thug2-01#000..#003 for Troy / Dex / Gat / Julius on the church steps, VERIFIED).
/// Was: ALLY125 made every tss01 Saint an ally and sep125 / camline131 pushed allies apart and out of the camera line, so
/// Dex and Gat slid 0.1 m off their steps (log 14801: Dex 0.18 m inside the step above, Gat 0.22 m above the step below)
/// and spectators drifted metres from their marks. Retail: IgnoreAI story characters / spectators stand still (GUESSED
/// from +IgnoreAI and the lua: no move orders until release).
pub fn stair139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STAIR139").map_or(true, |v| v.trim() != "0"))
}
