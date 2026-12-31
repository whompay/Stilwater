// SPDX-License-Identifier: Apache-2.0
//! story64: SR2 story progression after tss01 (mission table, mission start markers, free roam between missions).
//! New file, owner story64 (session 64).
//!
//! RETAIL (VERIFIED, job world12_7401 dump): common.vpp_pc sr2_city_missions.xtbl = <Mission> Name/Type/Team/
//! Prerequisites/Prereq/Cost/display_group/StartNav (+ Flags 'Development Only'); misc mission_start_sr2_city.cts =
//! the StartNav navpoints (tss02 at <275.9 -3.7 -585.5>). Story order: tss01 -> tss02 -> tss03 -> tss04 ->
//! bh01/rn01/ss01..11 (+ strongholds) -> ep00..ep04. tss01 ends with mission_end_success("tss01","TSSP01-02",
//! {LOCAL_PLAYER_FINISH,..}) = player stands at tss01_$local_player_finish after the cutscene (sr2_mission.rs hook).
//! GUESSED: the start marker look (purple column + name), the 2.5 m start radius, auto start on entering it, the
//! respect Cost (retail 8000 = one respect bar) is not enforced (no SR2 respect yet).
//! STILWATER_STORY64=0 = old (mission stays loaded after its success, no start markers).

use glam::Vec3;
use std::cell::RefCell;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STORY64").map_or(true, |v| v.trim() != "0"))
}

/// one retail mission (sr2_city_missions.xtbl) with its start navpoint (retail coords, game x = -retail x)
#[derive(Clone, Debug)]
pub(crate) struct Start64 {
    pub id: String,
    pub team: String,
    pub group: String,
    pub cost: f32,
    pub prereq: Vec<String>,
    pub pos: Option<Vec3>,
    pub name: String,
}

#[derive(Default)]
struct State64 {
    loaded: bool,
    table: Vec<Start64>,
    /// seconds the finished mission has been idle (completion screen closed, cutscene + teleport done)
    idle: f32,
    /// mission we just left free roam for (no re-trigger until the player walks away)
    cooldown: Option<String>,
    log_t: f32,
}

thread_local! { static ST: RefCell<State64> = RefCell::new(State64::default()); }

fn tag<'a>(m: &'a str, t: &str) -> &'a str {
    let (o, c) = (format!("<{t}>"), format!("</{t}>"));
    m.find(&o).and_then(|i| { let r = &m[i + o.len()..]; r.find(&c).map(|j| r[..j].trim()) }).unwrap_or("")
}

/// parse sr2_city_missions.xtbl text (retail) into the mission list (no positions yet).
pub(crate) fn parse_missions(x: &str) -> Vec<Start64> {
    let mut v = Vec::new();
    for part in x.split("<Mission>").skip(1) {
        let m = part.split("</Mission>").next().unwrap_or("");
        if m.contains("Development Only") { continue; }
        let id = tag(m, "Name").to_ascii_lowercase();
        if id.is_empty() || tag(m, "Type") != "Mission" { continue; }
        let prereq = m.split("<Prereq>").skip(1).filter_map(|p| p.split("</Prereq>").next()).map(|p| p.trim().to_ascii_lowercase()).filter(|p| !p.is_empty()).collect();
        v.push(Start64 { id: id.clone(), team: tag(m, "Team").into(), group: tag(m, "display_group").into(), cost: tag(m, "Cost").parse().unwrap_or(0.0), prereq, pos: None, name: id });
    }
    v
}

fn load(st: &mut State64) {
    st.loaded = true;
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { log::warn!("story64: no SR2 install"); return };
    let Some(x) = inst.read("sr2_city_missions.xtbl") else { log::warn!("story64: sr2_city_missions.xtbl missing"); return };
    let mut t = parse_missions(&String::from_utf8_lossy(&x));
    let mut navs = std::collections::HashMap::new();
    if let Some(d) = inst.read("mission_start_sr2_city.cts") && let Ok(c) = sr_cutscene::parse(&d) {
        for n in c.scene().navpoints { if let Some(p) = n.position { navs.insert(n.name.to_ascii_lowercase(), p); } }
    }
    let mut strings = std::collections::HashMap::new();
    for f in ["missions_US.le_strings", "mission_US.le_strings", "static_US.le_strings"] { if let Some(d) = inst.read(f) { crate::sr2_cutscene::load_le_strings(&d, &mut strings); } }
    for m in t.iter_mut() {
        m.pos = navs.get(&format!("mission_start_sr2_city_${}", m.id)).copied();
        let up = m.id.to_ascii_uppercase();
        if let Some(n) = [format!("{}_name", m.id), format!("msn_{}_name", m.id), format!("msn_{}_display_name", m.id), format!("{up}_NAME"), format!("MISSION_NAME_{up}")].iter()
            .find_map(|k| strings.get(&sr_formats::sr2_charmesh::sr2_name_crc(k))) { m.name = n.clone(); }
    }
    log::info!("story64: {} retail missions, {} start navs; story: {:?}", t.len(), navs.len(), t.iter().filter(|m| m.group == "prologue").map(|m| (m.id.as_str(), m.name.as_str(), m.pos)).collect::<Vec<_>>());
    st.table = t;
    // QA: STILWATER_STORY64_QA_DONE="tss01,tss02" = pretend these missions are complete (start a later story step)
    if let Ok(v) = std::env::var("STILWATER_STORY64_QA_DONE") { for id in v.split(',').map(str::trim).filter(|x| !x.is_empty()) { crate::sr2fix57::mission_set57(id, true); log::info!("story64 QA: {id} marked complete"); } }
}

/// load88: forget the finished-mission idle timer + start-marker cooldown (save loaded / quit to menu).
pub(crate) fn reset88() { ST.with(|s| { let mut st = s.borrow_mut(); st.idle = 0.0; st.cooldown = None; }); }

/// state90: a save was just loaded with the player at `player` (engine feet): hold the available start marker within the
/// start radius (cooldown, released when the player is > 6 m away) so it does not auto start on the first frame.
pub(crate) fn hold90(player: Vec3) -> Option<(String, f32)> {
    let rp = Vec3::new(-player.x, player.y, player.z); // engine -> retail
    let near = available64().into_iter().filter_map(|m| m.pos.map(|p| (m.id.clone(), (p - rp).length()))).min_by(|a, b| a.1.total_cmp(&b.1))?;
    if near.1 > 6.0 { return None; }
    ST.with(|s| s.borrow_mut().cooldown = Some(near.0.clone()));
    Some(near)
}

/// missions the player can start now: not done, all prereqs done (retail Prerequisites), with a start nav.
pub(crate) fn available64() -> Vec<Start64> {
    ST.with(|s| {
        let mut st = s.borrow_mut();
        if !st.loaded { load(&mut st); }
        st.table.iter().filter(|m| m.pos.is_some() && !crate::sr2fix57::mission_done57(&m.id) && m.prereq.iter().all(|p| crate::sr2fix57::mission_done57(p))
            && m.group != "extra" && !m.id.ends_with("_demo")).cloned().collect()
    })
}

/// story64 frame (sr2_map update, after mission_frame55). Drops a finished mission once its completion screen, end
/// cutscene and finish teleport are over (-> free roam), and returns a mission to start when the player walks into
/// an available start marker. `player` = walker feet (engine coords).
pub(crate) fn frame64(mission: &mut Option<crate::sr2_mission::Sr2Mission>, player: Vec3, cutscene: bool, creator: bool, dt: f32) -> Option<String> {
    if !on() || creator { return None; }
    let mut leave = false;
    if let Some(m) = mission.as_ref() {
        let io = m.io.borrow();
        let done = (io.ended == Some(true) || io.exit69) && !io.cutscene_running && io.teleport.is_none() && !cutscene && (crate::sr2_hud59::ui62_open() & 2) == 0; // look69: + exit69
        ST.with(|s| { let mut st = s.borrow_mut(); if done { st.idle += dt; } else { st.idle = 0.0; } leave = st.idle > 1.0; });
        if leave && io.exit69 { log::info!("look69: mission {} EXITED after a failure -> free roam", io.mission_name); } // look69
        if leave { log::info!("story64: mission {} complete -> free roam at engine {:?} (next: {:?})", io.mission_name, player, available64().iter().map(|m| m.id.clone()).collect::<Vec<_>>()); }
    }
    if leave { *mission = None; ST.with(|s| s.borrow_mut().idle = 0.0); return None; }
    if mission.is_some() || cutscene { return None; }
    let av = available64();
    let rp = Vec3::new(-player.x, player.y, player.z); // engine -> retail
    let mut start = None;
    ST.with(|s| {
        let mut st = s.borrow_mut();
        st.log_t -= dt;
        let near = av.iter().filter_map(|m| m.pos.map(|p| (m, (p - rp).length()))).min_by(|a, b| a.1.total_cmp(&b.1));
        if st.log_t <= 0.0 { st.log_t = 5.0; log::info!("story64: free roam player retail {rp:?}, nearest start {:?}", near.map(|(m, d)| (m.id.clone(), d as i32))); }
        if let Some(c) = st.cooldown.clone() && near.is_none_or(|(m, d)| m.id != c || d > 6.0) { st.cooldown = None; }
        if let Some((m, d)) = near && d < 2.5 && st.cooldown.as_deref() != Some(m.id.as_str()) {
            log::info!("story64: player entered the {} start marker ({d:.1} m, team {}, retail cost {} not enforced) -> START {}", m.id, m.team, m.cost, m.id);
            st.cooldown = Some(m.id.clone());
            start = Some(m.id.clone());
        }
    });
    start
}

/// story64: start markers (in-world purple marker + name + distance; GUESSED look) while in free roam.
pub(crate) fn draw64(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32, cam: &sr_render::FlyCamera) {
    if !on() { return; }
    let px = (crate::sr2_vint::ui_h88(w, h) * 0.03).max(14.0); // hud88: 16:9 frame height (was h)
    let (f, r) = (cam.forward(), cam.right());
    let up = r.cross(f);
    let th = (cam.fov_y_deg.to_radians() * 0.5).tan();
    let av = available64();
    let c = [0.62, 0.25, 0.95, 0.95];
    let hide99 = crate::sr2_map64::hud99() && crate::sr2_hud59::active60(); // hud99: retail HUD up -> no debug-font marker label (start = radar/map icon)
    for m in av.iter().filter(|_| !hide99) {
        let Some(p) = m.pos else { continue };
        let e = Vec3::new(-p.x, p.y + 1.2, p.z);
        let d = e - cam.pos;
        let z = d.dot(f);
        if z < 0.3 { continue; }
        let (x, y) = (d.dot(r) / z / th / (w / h), d.dot(up) / z / th);
        if x.abs() > 1.1 || y.abs() > 1.1 { continue; }
        let (sx, sy) = ((x * 0.5 + 0.5) * w, (0.5 - y * 0.5) * h);
        let k = (px * 0.9).max(10.0);
        out.push(sr_ui::UiQuad::solid(sx - k * 0.5, sy - k * 0.5, k, k, c));
        sr_ui::text(out, font, &format!("{}  {:.0} m", m.name, d.length()), sx, sy + k * 0.6, px * 0.6, c, sr_ui::Align::Center);
    }
    if let Some(m) = av.first() && !(crate::sr2_vint::prompt95_on() && crate::sr2_hud59::active60()) { // prompt95: retail HUD help region instead (next95)
        sr_ui::text(out, font, &format!("Next mission: {} - go to the purple marker", m.name), w * 0.5, h * 0.12, px * 0.8, [1.0, 1.0, 1.0, 0.9], sr_ui::Align::Center);
    }
}

/// prompt95: the 'Next mission' line as a retail hud_msg HELP-region message (retail font/position) while in free roam.
/// GUESSED: retail SR2 has no such line (missions are found via the map / phone); kept as our help text, hidden while
/// an interaction prompt or a store screen is up. Text unchanged from story64 (not a retail string).
pub(crate) fn next95() -> Option<String> {
    if !on() || !crate::sr2_vint::prompt95_on() || crate::sr2_store89::open89() { return None; }
    available64().first().map(|m| format!("Next mission: {} - go to the purple marker", m.name))
}

#[cfg(test)]
mod tests {
    #[test]
    fn story64_table() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let x = inst.read("sr2_city_missions.xtbl").expect("sr2_city_missions.xtbl");
        let t = super::parse_missions(&String::from_utf8_lossy(&x));
        let ids: Vec<&str> = t.iter().map(|m| m.id.as_str()).collect();
        println!("story64_table: {} missions {:?}", t.len(), ids);
        let tss02 = t.iter().find(|m| m.id == "tss02").expect("tss02");
        assert_eq!(tss02.prereq, vec!["tss01".to_string()]);
    }
    /// story64: dump the retail mission tables + mission .cts / str2 listings to _engine_scratch/s64/story64/x.
    #[test]
    fn story64_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("no SR2 install"); return };
        let out = std::path::PathBuf::from("../../_engine_scratch/s64/story64/x");
        std::fs::create_dir_all(&out).unwrap();
        let mut list = String::new();
        let mut n = 0;
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                list.push_str(&format!("{vn}\t{}\t{}\n", e.name, e.size));
                let want = (l.ends_with(".xtbl") && (l.contains("mission") || l.contains("cellphone") || l.contains("contact") || l.contains("crib") || l.contains("store") || l.contains("activit") || l.contains("diversion") || l.contains("newspaper") || l.contains("unlock")))
                    || (l.ends_with(".cts") && (l.starts_with("tss") || l.starts_with("bh0") || l.starts_with("mission")))
                    || (l.ends_with(".lua") && !out.join(&e.name).exists());
                if want && let Ok(d) = v.read(e) { let _ = std::fs::write(out.join(&e.name), d); n += 1; }
                if l.ends_with(".str2_pc") && (l.starts_with("tss") || l.starts_with("bh01")) && let Ok(b) = v.read(e) && let Ok(s) = sr_formats::sr2_vpp::Sr2Vpp::parse(&b) {
                    for m in &s.entries {
                        list.push_str(&format!("{vn}/{}\t{}\t{}\n", e.name, m.name, m.size));
                        let ml = m.name.to_ascii_lowercase();
                        if (ml.ends_with(".cts") || ml.ends_with(".xtbl") || ml.ends_with(".lua")) && let Ok(d) = sr_formats::sr2_vpp::Sr2Vpp::read_from(&b, m) { let _ = std::fs::write(out.join(format!("{}__{}", e.name, m.name)), d); n += 1; }
                    }
                }
            }
        }
        std::fs::write(out.join("vpp_list.txt"), list).unwrap();
        println!("story64 dump: {n} files -> {}", out.display());
    }
}
