//! sr1fix57: Saints Row 1 leftovers (session 57). Each item behind STILWATER_<TAG>57 (=0 = old).
//! NEXTMIS57: after a save is loaded the next story mission is armed at its marker (retail shows its
//! start icon, e.g. the Saints crown at the church); before, the armed mission stayed the session's
//! (lc01 dev default or whatever ran), so the radar / pause map had no story icon after Load/Continue.

/// sr1fix57: STILWATER_<tag>57 switch, default ON (=0 = old behaviour).
pub fn on(tag: &str) -> bool {
    std::env::var(format!("STILWATER_{tag}57")).as_deref() != Ok("0")
}

/// NEXTMIS57: first story mission (front22 waived order) not in `done`.
/// STILWATER_RETAIL_RESPECT=1: only tss01 / tss01a (retail arms the rest by phone calls + respect).
pub fn next_story(done: &[String]) -> Option<&'static str> {
    let order = crate::mission::WAIVED_STORY_ORDER;
    let n = if std::env::var("STILWATER_RETAIL_RESPECT").as_deref() == Ok("1") { 2 } else { order.len() };
    order[..n].iter().copied().find(|m| !done.iter().any(|d| d.eq_ignore_ascii_case(m)))
        .or_else(|| if n == order.len() { endgame_next(done) } else { None }) // end111
}

/// END111: STILWATER_ENDGAME111 (default ON, =0 old). The final story missions tss03 -> tss04 -> tss05 were never
/// armed (WAIVED_STORY_ORDER stops at wr03, gang_starts only knows the lc / vk / wr lanes) = game could not be finished.
/// Retail mission_global.lua: tss03_main waits for wr09 complete + get_hood_owned_percentage() >= 1.0, plays
/// tss_final01 + credits_abbr_roll, unlocks tss03; tss04_unlock needs tss03; tss05 = Hughes phone call after tss04.
/// Here (respect / hood % waived like the rest, front22): all three lane finals lc10 + vk09 + wr09 done -> next of
/// tss03, tss04, tss05. Not done: tss_final01 cutscene + credits before tss03, the hood-percentage gate, the phone call.
pub fn endgame111_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(endgame111_on_raw146); } endgame111_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn endgame111_on_raw146() -> bool {
    std::env::var("STILWATER_ENDGAME111").as_deref() != Ok("0")
}

pub fn endgame_next(done: &[String]) -> Option<&'static str> {
    let has = |m: &str| done.iter().any(|d| d.eq_ignore_ascii_case(m));
    if !endgame111_on() || !["lc10", "vk09", "wr09"].iter().all(|m| has(m)) {
        return None;
    }
    let next = ["tss03", "tss04", "tss05"].into_iter().find(|m| !has(m));
    // fin112: retail mission_unlock("tss03") only after tss_final01 + credits_abbr_roll (app sr1_end112.rs plays them).
    if next == Some("tss03") && fin112_on() && !has(FIN112_SEEN) {
        return None;
    }
    // fix117 PHONE117: retail tss05_main (mission_global.lua l.806-822): tss05 unlocks only in Hughes' call end callback.
    if next == Some("tss05") && phone114_on() && !has(PHONE114_TSS05) {
        return None;
    }
    next
}

/// fix117 PHONE117 (SR1_ISSUES #12): retail incoming story phone calls (sr1_phone114.rs, written by phone114 in s114).
/// STILWATER_PHONE117=0 = old (no calls, tss05 armed at once after tss04).
pub fn phone114_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(phone114_on_raw146); } phone114_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn phone114_on_raw146() -> bool {
    std::env::var("STILWATER_PHONE117").as_deref() != Ok("0")
}
pub const PHONE114_TSS05: &str = "phone_tss05";

/// FIN112: STILWATER_FIN112 (default ON, =0 old): tss_final01 cutscene + teleport + abbreviated credits before
/// tss03 is armed (sr1_end112.rs). The shown-once flag is this pseudo id in the missions-done list (saved).
pub fn fin112_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(fin112_on_raw146); } fin112_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn fin112_on_raw146() -> bool {
    std::env::var("STILWATER_FIN112").as_deref() != Ok("0")
}
pub const FIN112_SEEN: &str = "tss_final01";

/// END111: start nav of an endgame mission (retail mission_add: tss04 starts at mission_start_tss03).
pub fn endgame_nav(id: &str) -> &str {
    if id.eq_ignore_ascii_case("tss04") { "tss03" } else { id }
}

/// NEXTMIS57: arm the next story mission (walk into its marker) unless a mission runs. Returns the armed name.
pub fn arm_after_load(m: &mut crate::mission::Mission, packs: Option<std::path::PathBuf>, done: &[String]) -> Option<&'static str> {
    if !on("NEXTMIS") || m.active() {
        return None;
    }
    let next = next_story(done)?;
    if !m.name().eq_ignore_ascii_case(next) || m.completed() {
        *m = crate::mission::Mission::new(packs, next, false);
    }
    log::info!("sr1fix57 nextmis: done {done:?} -> armed {next}");
    Some(next)
}

/// NEXTMIS57: the prologue start-icon filter keeps the armed mission when it is the next story mission
/// (old: everything but tss01 was hidden for the whole session after a new game, e.g. tss02's crown).
pub fn keep_prologue_icon(name: &str, done: &[String]) -> bool {
    on("NEXTMIS") && next_story(done).is_some_and(|n| n.eq_ignore_ascii_case(name))
}

/// NEXTMIS57: natural story order key: "lc10" after "lc02", "vk03a" < "vk03b" < "vk04".
pub fn story_key(id: &str) -> (String, u32, String) {
    let id = id.to_ascii_lowercase();
    let a = id.find(|c: char| c.is_ascii_digit()).unwrap_or(id.len());
    let b = id[a..].find(|c: char| !c.is_ascii_digit()).map_or(id.len(), |i| a + i);
    (id[..a].to_owned(), id[a..b].parse().unwrap_or(0), id[b..].to_owned())
}

/// NEXTMIS57: the three gang storylines are open once tss02 is done (retail: Julius' call after tss02 /
/// respect; respect waived, front22). STILWATER_RETAIL_RESPECT=1 = closed (old armed-only icon).
pub fn gang_lanes_open(done: &[String]) -> bool {
    on("NEXTMIS") && std::env::var("STILWATER_RETAIL_RESPECT").as_deref() != Ok("1") && done.iter().any(|d| d.eq_ignore_ascii_case("tss02"))
}

/// NEXTMIS57: retail radar/pause map shows the next mission of EACH gang storyline (retail radar at the church:
/// LC cross + VK crown + WR icon pinned to the ring, map55r_g_radar / q7_radar_sbs). Adds the next lc / vk / wr
/// start (all = radar_pois Pois.missions) to `starts` (the armed mission's icon) while no mission runs.
pub fn gang_starts(starts: &mut Vec<(String, sr_ui::RadarBlip)>, all: &[(String, sr_ui::RadarBlip)], done: &[String], active: bool) {
    if active || !on("NEXTMIS") {
        return;
    }
    // retail pins mission starts to the ring at ANY distance (q7 retail radar: WR wheel for wr01 ~1.5 km away);
    // radar_pois START_RANGE_M 450 was GUESSED.
    for (_, b) in starts.iter_mut() {
        b.range = f32::INFINITY;
    }
    if !gang_lanes_open(done) {
        return;
    }
    for g in ["lc", "vk", "wr"] {
        let next = all.iter().map(|(i, _)| i.as_str()).filter(|i| story_key(i).0 == g && !done.iter().any(|d| d.eq_ignore_ascii_case(i))).min_by_key(|i| story_key(i));
        if let Some(id) = next.map(str::to_owned) {
            if !starts.iter().any(|(i, _)| *i == id) {
                starts.extend(all.iter().filter(|(i, _)| *i == id).cloned().map(|(i, mut b)| { b.range = f32::INFINITY; (i, b) }));
            }
        }
    }
    // end111: the final story mission's start icon once all three lanes are done.
    if let Some(id) = endgame_next(done) {
        let nav = endgame_nav(id);
        if !starts.iter().any(|(i, _)| i.eq_ignore_ascii_case(id)) {
            starts.extend(all.iter().filter(|(i, _)| i.eq_ignore_ascii_case(nav)).take(1).cloned().map(|(_, mut b)| { b.range = f32::INFINITY; (id.to_owned(), b) }));
        }
    }
}

/// NEXTMIS57: walking up to another storyline's start icon (12 m) arms that mission so its marker starts it.
/// Called after the mission is borrowed for drawing, so it only records the wish; [`frame`] applies it next frame.
pub fn want_near(name: &str, active: bool, starts: &[(String, sr_ui::RadarBlip)], pos: glam::Vec3) {
    if !on("NEXTMIS") || active {
        return;
    }
    let d = |b: &sr_ui::RadarBlip| (b.x - pos.x).hypot(b.z - pos.z);
    let armed = starts.iter().filter(|(i, _)| i.eq_ignore_ascii_case(name)).map(|(_, b)| d(b)).fold(f32::INFINITY, f32::min);
    let near = starts.iter().filter(|(i, _)| !i.eq_ignore_ascii_case(name)).map(|(i, b)| (i, d(b))).min_by(|a, b| a.1.total_cmp(&b.1));
    // 2 m hysteresis: two storylines' starts can be ~7 m apart (lc / vk at the church), no ping-pong.
    if let Some((id, _)) = near.filter(|&(_, dist)| dist < 12.0 && dist + 2.0 < armed) {
        *PENDING.lock().unwrap() = Some(id.clone());
    }
}

static PENDING: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// NEXTMIS57: once per frame before the mission is borrowed: QA fake save + the [`want_near`] re-arm.
pub fn frame(m: &mut crate::mission::Mission, packs: Option<std::path::PathBuf>, done: &mut Vec<String>) {
    if let Some(d) = qa_done_once() {
        *done = d;
        arm_after_load(m, packs.clone(), done);
    }
    savept_log_once();
    let Some(id) = PENDING.lock().unwrap().take() else { return };
    if on("NEXTMIS") && !m.active() && !m.name().eq_ignore_ascii_case(&id) {
        log::info!("sr1fix57 nextmis: near {id} start -> armed {id} (was {})", m.name());
        *m = crate::mission::Mission::new(packs, &id, false);
    }
}

/// SAVEPT57 diag (debug once): hood + owner at the three retail Mission Beach save spots (saintsrow.cts).
fn savept_log_once() {
    static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if DONE.load(std::sync::atomic::Ordering::Relaxed) || !crate::map55::overlay_ready() {
        return;
    }
    DONE.store(true, std::sync::atomic::Ordering::Relaxed);
    let Some(h) = crate::map55::hoods() else { return };
    for (n, p) in [("church_save000", [732.04, 81.70]), ("crib_save000", [656.41, -159.20]), ("saintsrow_save", [827.53, 361.67])] {
        let hood = crate::map55::hood_at(p).map(|i| h[i].name.clone());
        log::info!("sr1fix57 savept: {n} at {p:?} hood {hood:?} saints {}", crate::map55::saints_hood(p));
    }
}

/// SAVEPT57: strongholds hand their hood to the Saints and enable the hood's save spot (VERIFIED research lua
/// <stronghold>_success: hood_set_owner(.., "Playas") + trigger_enable("<..>save"); e.g. saintsrow.lua
/// saintsrow_stronghold_success -> ts_saintsrow03 + saintsrow_save = retail's 3rd Mission Beach save point).
/// map55 saints_after only had the story missions, so these hoods (and their save points) never turned Saints.
pub fn stronghold_hoods(done_id: &str) -> &'static [&'static str] {
    if !on("SAVEPT") {
        return &[];
    }
    match done_id {
        "saintsrow_stronghold" => &["ts_saintsrow03"],
        "barrio_stronghold" => &["lc_barrio04"],
        "docks_stronghold_ware" => &["lc_docks02"],
        "docks_sh_peninsula" => &["lc_docks03"],
        "downtown_sh_parking" => &["vk_downtown01"],
        "factory_sh_oil" => &["lc_factory03"],
        "factory_sh_steel" => &["lc_factory02"],
        "projects_police" => &["vk_projects02"],
        "projects_sh_loft" => &["vk_projects01"],
        "racetrack_stronghold_store" => &["wr_arena02"],
        "redlight_sh_rooftop" => &["vk_redlight02"],
        "truckyard_stronghold" => &["wr_truckyard01"],
        "vksuburb_sh_grocery" => &["wr_suburb03"],
        "wrsuburb_stronghold_price" => &["wr_suburb01"],
        "wrsuburb_stronghold_apart" => &["wr_suburb02"],
        _ => &[],
    }
}

/// PADTRICK57: pad wheelie / stoppie on a motorbike (keyboard: Left Shift / Left Ctrl + brake, bike53).
/// Left stick pulled back = lean back (wheelie), pushed forward = lean forward (stoppie together with the
/// brake X). GUESSED from the SR2 console layout (SR1 has no motorbikes; bikes are SR2 assets): the stick y is
/// unused while driving (A/X = throttle/brake), so no conflict. Mostly-vertical stick only (|y| > 0.6 and
/// |y| > 0.8 |x|) so a hard diagonal steer does not pop a wheelie.
pub fn pad_bike_trick(lx: f32, ly: f32, keys: &mut Vec<winit::keyboard::KeyCode>) {
    if !on("PADTRICK") || ly.abs() <= 0.6 || ly.abs() <= 0.8 * lx.abs() {
        return;
    }
    keys.push(if ly < 0.0 { winit::keyboard::KeyCode::ShiftLeft } else { winit::keyboard::KeyCode::ControlLeft });
}

/// sr1polish58 PADDZ58: the pad stick reaching the bike is already dead-zoned and rescaled by input_device.rs
/// (0.24 per axis, XInput's recommended value; retail SR1's poller has none). bike55's pad_steer55 added a 2nd 0.10
/// dead zone on top (raw 0.31 = still 0, raw 0.5 = 0.14 steer). PADDZ58 keeps only its ^1.5 fine-control curve.
/// STILWATER_PADDZ58=0 = old (pad_steer55).
pub fn paddz58_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PADDZ58").as_deref() != Ok("0"))
}

/// PADDZ58: dead-zoned stick x (> 0 = left) -> bike steer.
pub fn bike_pad58(x: f32) -> f32 {
    if paddz58_on() { x.clamp(-1.0, 1.0).abs().powf(1.5).copysign(x) } else { sr_vehicle::bike::pad_steer55(x) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn padtrick57_map() {
        use winit::keyboard::KeyCode as K;
        let t = |x, y| { let mut v = Vec::new(); pad_bike_trick(x, y, &mut v); v };
        assert_eq!(t(0.0, -1.0), vec![K::ShiftLeft]);
        assert_eq!(t(0.1, 0.9), vec![K::ControlLeft]);
        assert!(t(0.9, -0.7).is_empty() && t(0.0, 0.5).is_empty() && t(0.0, 0.0).is_empty());
    }

    #[test]
    fn nextmis57_order() {
        assert_eq!(next_story(&[]), Some("tss01"));
        assert_eq!(next_story(&["tss01".into()]), Some("tss01a"));
        assert_eq!(next_story(&["TSS01".into(), "tss01a".into()]), Some("tss02"));
        assert_eq!(next_story(&["tss01".into(), "tss01a".into(), "tss02".into(), "lc01".into()]), Some("vk01"));
        assert!(keep_prologue_icon("tss02", &["tss01".into(), "tss01a".into()]));
        assert!(!keep_prologue_icon("lc01", &[]));
        assert!(story_key("lc10") > story_key("lc02"));
        assert!(story_key("vk03a") < story_key("vk03b") && story_key("vk03b") < story_key("vk04"));
    }
    /// sr1polish58 PADDZ58: raw stick -> input_device dead zone (0.24, rescaled) -> bike steer, new vs old.
    #[test]
    fn paddz58_table() {
        let dz = |r: f32| if r.abs() < 0.24 { 0.0 } else { r.signum() * (r.abs() - 0.24) / 0.76 };
        for r in [0.2f32, 0.3, 0.35, 0.4, 0.5, 0.7, 1.0] {
            let x = dz(r);
            let new = x.abs().powf(1.5);
            let old = sr_vehicle::bike::pad_steer55(x);
            eprintln!("PADDZ58 raw {r:.2} stick {x:.3} bike steer new {new:.3} old {old:.3} car {x:.3}");
            assert!(new >= old - 1e-6);
            assert!((super::bike_pad58(x) - new).abs() < 1e-6 || std::env::var("STILWATER_PADDZ58").as_deref() == Ok("0"));
        }
        assert_eq!(super::bike_pad58(1.0), 1.0);
        assert_eq!(super::bike_pad58(-1.0), -1.0);
    }
}

/// NEXTMIS57 QA: STILWATER_NEXTMIS57_QADONE="tss01,tss01a" = pretend a save with these missions done was
/// loaded (once, first frame). Empty value = a save with nothing done.
pub fn qa_done_once() -> Option<Vec<String>> {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    let v = std::env::var("STILWATER_NEXTMIS57_QADONE").ok()?;
    if ONCE.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    Some(v.split(',').map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect())
}

/// sr1polish58 ROUTEDOT58: pause-map GPS route resampled at the retail dot pitch (12.5 px at max zoom) with retail
/// dot sizes (10.3 / 9 px), like the radar (RADARDOT55). STILWATER_ROUTEDOT58=0 = old (gps points, 9.5 px skip, 8 / 5 px).
pub fn routedot58_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ROUTEDOT58").as_deref() != Ok("0"))

}

#[cfg(test)]
mod end111_tests {
    use super::*;
    fn v(a: &[&str]) -> Vec<String> { a.iter().map(|s| s.to_string()).collect() }
    #[test]
    fn end111_chain() {
        let lanes = ["tss01", "tss01a", "tss02", "lc01", "vk01", "wr01", "lc02", "vk02", "wr02", "lc03", "vk03a", "wr03", "lc10", "vk09"];
        assert_eq!(next_story(&v(&lanes)), None); // wr09 missing -> nothing yet
        let mut d = v(&lanes); d.push("wr09".into());
        assert_eq!(next_story(&d), None); // fin112: tss_final01 + credits first
        d.push(FIN112_SEEN.into());
        assert_eq!(next_story(&d), Some("tss03"));
        d.push("tss03".into());
        assert_eq!(next_story(&d), Some("tss04"));
        assert_eq!(endgame_nav("tss04"), "tss03");
        d.push("tss04".into());
        if phone114_on() { assert_eq!(next_story(&d), None); d.push(PHONE114_TSS05.into()); } // fix117 PHONE117: Hughes' call first
        assert_eq!(next_story(&d), Some("tss05"));
        d.push("tss05".into());
        assert_eq!(next_story(&d), None);
        assert_eq!(next_story(&v(&["tss01"])), Some("tss01a")); // early game unchanged
    }
}
