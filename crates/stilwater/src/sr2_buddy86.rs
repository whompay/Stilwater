// SPDX-License-Identifier: Apache-2.0
//! buddy86d: SR2 follower / homie system for mission party members.
//! Retail (VERIFIED tss01.lua): tss01_jailbreak_setup party_add(CHARACTER_CARLOS, LOCAL_PLAYER) (ug_lib -> party_add_do),
//! follower_make_independent around scripted moves, tss01_cleanup party_dismiss(CARLOS) (ug_lib -> party_dismiss_do(arg)).
//! Retail hud.lua hud_player_followers_change(slot, head_img_name, hlth_pct, revive_time, slot_visible) on the data group
//! sr2_local_player_followers (VERIFIED), head image = hud bitmap ui_hud_recruit_story_carlos (bitmap_sheets.xtbl,
//! VERIFIED name; character -> head via follower_heads.xtbl when it lists the character, else GUESSED from the name).
//! What this module does:
//! - HUD: the party members (sorted like party_get_follower_index) fill HUD follower slots 1..3: retail head, health arc.
//! - Car: when the player sits in a car (veh65 mission car or traffic77 car), each follower RUNS to the front passenger
//!   door (combat MoveTo), then sits in the passenger seat (SEAT70 seated clip at the live seat point) and rides along;
//!   when the player gets out, the follower gets out (EXIT71 retail get-out clip for mission cars) and follows again.
//!   (Retail followers board the player's vehicle; the 12 s give-up warp is GUESSED.)
//! - party_dismiss_do native (was a stub: Carlos stayed a follower after tss01_cleanup).
//! STILWATER_BUDDY86=0 = old.

use crate::sr2_mission::Io;
use glam::{Mat4, Quat, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;

/// buddy86d: STILWATER_BUDDY86=0 = old (no follower HUD slot, followers do not board the player's car).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BUDDY86").map_or(true, |v| v.trim() != "0"))
}

/// follower gives up running to the door and is put into the seat after this long (s, GUESSED).
const BOARD_WARP86: f32 = 8.0;
/// start the retail enter clips this close to the clip start point (m; ENTER86 blends a start up to ~1.5 m away).
const ENTER_R86: f32 = 2.0;
/// follower is at the door (m, horizontal).
const DOOR_R86: f32 = 0.9;
/// door point this far outside the seat (m, GUESSED: seat ~0.45 m off centre + half door width).
const DOOR_OUT86: f32 = 1.0;
/// follower run speed to the car (m/s, = sr2_combat Follow run speed).
const RUN86: f32 = 4.5;
/// downed follower revive window (s): SR1 retail HELP_TEXT_HOMIES "thirty seconds"; SR2 value GUESSED the same.
const REVIVE86: f32 = 30.0;
/// player revive reach (m, GUESSED: homies.rs 2.2 + lying body length; job 10945 player stopped 2.7 m from the downed Carlos).
const REVIVE_R86: f32 = 3.0;

#[derive(Clone, Debug, PartialEq)]
enum Car86 { Mission(String), Traffic }

#[derive(Clone, Debug)]
enum St86 { Foot, Board { car: Car86, t: f32 }, Seated { car: Car86 } }

#[derive(Default)]
struct B86 {
    st: HashMap<String, St86>,
    /// traffic77: the car the player sits in: world transform + front passenger seat (car space)
    traffic: Option<(Mat4, Vec3)>,
    /// followers seated in the traffic car: (name, game pos, game yaw, seat index) for the SEAT70 seat list
    extra: Vec<(String, Vec3, f32, usize)>,
    /// HUD follower rows (sr2_local_player_followers handles, slot 1..3) + last values sent
    rows: Vec<u32>,
    sent: Vec<(Option<String>, i32, bool, i32)>,
    heads: Option<HashMap<String, String>>,
    log_t: f32,
    /// unconscious party members: name -> revive seconds left
    down: HashMap<String, f32>,
}
thread_local! { static B: RefCell<B86> = RefCell::new(B86::default()); }

fn e(v: Vec3) -> Vec3 { Vec3::new(-v.x, v.y, v.z) }

/// buddy86d (sr2_map, per frame // buddy86d): the traffic77 car the player sits in (seated), None = on foot / not seated.
pub(crate) fn traffic86(car: Option<(Mat4, Vec3)>) { if !on() { return; } B.with(|b| b.borrow_mut().traffic = car); }

/// buddy86d (sr2_mission flow62 seat loop // buddy86d): followers seated in the player's traffic car.
pub(crate) fn extra_seats86() -> Vec<(String, Vec3, f32, usize)> { if !on() { return Vec::new(); } B.with(|b| b.borrow().extra.clone()) }

/// buddy86d: is `name` a follower riding with the player (seated) - other systems leave it alone.
#[allow(dead_code)]
pub(crate) fn seated86(name: &str) -> bool { on() && B.with(|b| matches!(b.borrow().st.get(name), Some(St86::Seated { .. }))) }

/// buddy86d (sr2_mission combat death events // buddy86d): a party member at 0 hp goes unconscious (revivable) instead of
/// dying (retail follower_is_unconscious, HUD revive counter). true = swallowed (not a death).
pub(crate) fn downed86(s: &Io, name: &str) -> bool {
    if !on() { return false; }
    let n = name.to_ascii_lowercase();
    let party = s.actors.get(&n).is_some_and(|a| a.follow && !a.dead && !a.removed);
    if !party { return false; }
    let fresh = B.with(|b| !b.borrow().down.contains_key(&n));
    if !fresh || !crate::sr2_combat::down86(&n) { return false; }
    B.with(|b| { let mut b = b.borrow_mut(); b.down.insert(n.clone(), REVIVE86); b.st.insert(n.clone(), St86::Foot); });
    log::info!("buddy86: {n} is DOWN (unconscious) - revive within {REVIVE86:.0} s (E next to him)");
    true
}

/// buddy86d: is the party member unconscious (lua follower_is_unconscious).
pub(crate) fn unconscious86(name: &str) -> bool { on() && B.with(|b| b.borrow().down.contains_key(&name.to_ascii_lowercase())) }

/// buddy86d (sr2_map key E // buddy86d): revive an unconscious party member next to the player (engine feet).
pub(crate) fn revive_key86(feet: Vec3) -> bool {
    if !on() { return false; }
    let near = B.with(|b| b.borrow().down.keys().find(|n| crate::sr2_combat::pos(n).is_some_and(|p| Vec3::new(p.0.x - feet.x, 0.0, p.0.z - feet.z).length() < REVIVE_R86)).cloned());
    let Some(n) = near else { return false };
    B.with(|b| b.borrow_mut().down.remove(&n));
    crate::sr2_combat::revive86(&n);
    crate::sr2_combat::follow(&n, crate::sr2_combat::PLAYER);
    log::info!("buddy86: player REVIVED {n}");
    true
}

/// the mission car the player sits in (rider '#player1#', wheeled veh65 car with live seats).
fn player_mission_car(s: &Io) -> Option<String> {
    s.vehicles.iter().find(|(_, v)| v.riders.iter().any(|r| r == "#player1#") && !v.destroyed && crate::sr2_missionveh65::owns(&v.kind)).map(|(n, _)| n.clone())
}

/// engine passenger seat point + car rotation + engine car centre.
fn seat_of(s: &Io, car: &Car86, traffic: Option<(Mat4, Vec3)>) -> Option<(Vec3, Quat, Vec3)> {
    match car {
        Car86::Mission(vn) => { let (p, q) = crate::sr2_esc67::seat73(vn, 1)?; let c = s.vehicles.get(vn).map(|v| e(v.pos)).unwrap_or(p); Some((p, q, c)) }
        Car86::Traffic => { let (m, l) = traffic?; let (_, q, t) = m.to_scale_rotation_translation(); Some((m.transform_point3(l), q, t)) }
    }
}

/// engine door point outside the passenger seat.
fn door_of(seat: Vec3, q: Quat, centre: Vec3) -> Vec3 {
    let side = q * Vec3::X;
    let sg = if (seat - centre).dot(side) >= 0.0 { 1.0 } else { -1.0 };
    let d = seat + side * sg * DOOR_OUT86;
    Vec3::new(d.x, seat.y - 0.5, d.z)
}

/// buddy86d (sr2_mission frame, before the flow62 seat loop // buddy86d): follower boards / rides / leaves the player's car.
pub(crate) fn frame86(s: &mut Io, dt: f32) {
    if !on() { return; }
    let traffic = B.with(|b| b.borrow().traffic);
    let pcar = player_mission_car(s).map(Car86::Mission).or_else(|| traffic.map(|_| Car86::Traffic));
    let mut party: Vec<String> = s.actors.iter().filter(|(_, a)| a.follow && !a.independent && !a.dead && !a.removed).map(|(n, _)| n.clone()).collect();
    party.sort();
    let mut extra = Vec::new();
    let mut logs: Vec<String> = Vec::new();
    B.with(|b| {
        let mut b = b.borrow_mut();
        b.log_t += dt;
        // QA: STILWATER_BUDDY86_QA_DOWN=<s> = the first party member takes lethal damage at s seconds of frame86 time (downed/revive test)
        static QDOWN: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
        if let Some(qt) = *QDOWN.get_or_init(|| std::env::var("STILWATER_BUDDY86_QA_DOWN").ok().and_then(|v| v.trim().parse().ok())) && b.log_t >= qt && b.log_t - dt < qt && let Some(n) = party.first() { crate::sr2_combat::damage66(n, 1.0e6, "qa"); logs.push(format!("QA: {n} takes lethal damage")); }
        // unconscious: revive window runs out -> dead (sr2_mission sees is_dead -> on_death, tss01_failure_carlos)
        let mut out86 = Vec::new();
        for (n, t) in b.down.iter_mut() { *t -= dt; if *t <= 0.0 { out86.push(n.clone()); } }
        for n in out86 { b.down.remove(&n); crate::sr2_combat::kill86(&n); logs.push(format!("{n} bled out (not revived in {REVIVE86:.0} s) -> dead")); }
        // dismissed / dead / independent while riding: get out
        let gone: Vec<String> = b.st.keys().filter(|n| !party.contains(n)).cloned().collect();
        for n in gone {
            if let Some(St86::Seated { car }) = b.st.remove(&n) { leave(s, &n, &car, traffic, false); logs.push(format!("{n} leaves the car (no longer a follower)")); }
        }
        for n in &party {
            if !crate::sr2_combat::exists(n) || b.down.contains_key(n) { continue; }
            let st = b.st.get(n).cloned().unwrap_or(St86::Foot);
            // a script put him in a vehicle (tss01 yacht driver) -> not ours
            let scripted = s.vehicles.iter().any(|(vn, v)| v.riders.iter().any(|r| r == n) && !matches!(&st, St86::Seated { car: Car86::Mission(c) } if c == vn));
            if crate::sr2_esc66::entering86(n) { continue; } // entern86d enter clips running: stay Seated
            if scripted || crate::sr2_esc66::exiting71(n) { if !matches!(st, St86::Foot) { b.st.insert(n.clone(), St86::Foot); } continue; }
            if ride92() && let St86::Seated { car } = &st && pcar.as_ref() == Some(car) { seated92(s, n, car, &mut logs); } // ride92
            let next = match st {
                St86::Board { car, t } if ride92() => board92(s, n, car, t, dt, &pcar, traffic, &mut logs), // ride92
                St86::Foot => match &pcar {
                    Some(c) if seat_of(s, c, traffic).is_some() => { logs.push(format!("{n} runs to the player's car {c:?}")); St86::Board { car: c.clone(), t: 0.0 } }
                    _ => St86::Foot,
                },
                St86::Board { car, t } => {
                    if pcar.as_ref() != Some(&car) { crate::sr2_combat::follow(n, crate::sr2_combat::PLAYER); logs.push(format!("{n} stops boarding (player left the car)")); St86::Foot }
                    else if let Some((seat, q, c)) = seat_of(s, &car, traffic) {
                        // entern86d ENTER86: mission car -> walk to the retail get-in clip start, then the retail enter clips
                        let door86 = if let Car86::Mission(vn) = &car { crate::sr2_esc66::enter86_door(vn, 1).map(|(p, _)| e(p)) } else { None };
                        let door = door86.unwrap_or_else(|| door_of(seat, q, c));
                        let at = crate::sr2_combat::pos(n).map(|p| p.0).unwrap_or(door);
                        let d = Vec3::new(at.x - door.x, 0.0, at.z - door.z).length();
                        let t = t + dt;
                        let clip86 = (d < ENTER_R86 || t > BOARD_WARP86) && match &car { Car86::Mission(vn) => crate::sr2_esc66::enter86_start(s, n, vn, 1), _ => false };
                        if clip86 {
                            crate::sr2_combat::go_idle(n);
                            logs.push(format!("{n} gets in {car:?} with the retail enter clips after {t:.1} s, {d:.1} m from the door"));
                            St86::Seated { car }
                        } else if d < DOOR_R86 || t > BOARD_WARP86 {
                            crate::sr2_combat::go_idle(n);
                            if let Car86::Mission(vn) = &car { if let Some(v) = s.vehicles.get_mut(vn) && !v.riders.iter().any(|r| r == n) { v.riders.push(n.clone()); } s.seat62.insert(n.clone(), 1); }
                            logs.push(format!("{n} gets in {car:?} (passenger seat) after {t:.1} s, {d:.1} m from the door{}", if t > BOARD_WARP86 { " - GIVE-UP WARP" } else { "" }));
                            St86::Seated { car }
                        } else {
                            if (t / 0.5).floor() != ((t - dt) / 0.5).floor() || t <= dt { crate::sr2_combat::order(n, crate::sr2_combat::Order::MoveTo { at: door, speed: if d > 2.5 { RUN86 } else { 1.6 } }); } // re-aim 2x/s (was every frame: order log spam)
                            St86::Board { car, t }
                        }
                    } else { crate::sr2_combat::follow(n, crate::sr2_combat::PLAYER); St86::Foot }
                }
                St86::Seated { car } => {
                    if pcar.as_ref() != Some(&car) { leave(s, n, &car, traffic, true); logs.push(format!("{n} gets out of {car:?} with the player")); St86::Foot }
                    else {
                        if car == Car86::Traffic && let Some((seat, q, _)) = seat_of(s, &car, traffic) {
                            let f = q * Vec3::Z;
                            extra.push((n.clone(), e(seat), -f.x.atan2(f.z), 1usize));
                        }
                        St86::Seated { car }
                    }
                }
            };
            b.st.insert(n.clone(), next);
        }
        b.extra = extra;
    });
    if ride92() { lua_tick92(s, dt, &mut logs); } // ride92
    for l in logs { log::info!("buddy86: {l}"); }
}

/// follower leaves `car` (player got out / dismissed): retail get-out clip for mission cars (EXIT71), else beside the door.
fn leave(s: &mut Io, n: &str, car: &Car86, traffic: Option<(Mat4, Vec3)>, follow: bool) {
    let door = seat_of(s, car, traffic).map(|(p, q, c)| door_of(p, q, c));
    let clip = matches!(car, Car86::Mission(_)) && crate::sr2_esc66::exit_follower86(s, n);
    if !clip {
        for v in s.vehicles.values_mut() { v.riders.retain(|r| r != n); }
        s.seat62.remove(n);
        if let Some(d) = door { let yaw = crate::sr2_combat::pos(n).map_or(0.0, |p| p.1); crate::sr2_combat::add(n, Vec3::new(d.x, d.y + 0.05, d.z), yaw, false, ""); if let Some(a) = s.actors.get_mut(n) { a.pos = e(d); } }
    }
    if follow { crate::sr2_combat::follow(n, crate::sr2_combat::PLAYER); } else { crate::sr2_combat::go_idle(n); }
}

/// buddy86d (sr2_hud59 open // buddy86d): the 3 sr2_local_player_followers row handles (slot 1..3).
pub(crate) fn rows86(h: Vec<u32>) { B.with(|b| { let mut b = b.borrow_mut(); b.sent = vec![(None, -1, false, 0); h.len()]; b.rows = h; }); }

/// retail follower_heads.xtbl: character -> HUD head bitmap (lowercase keys).
fn heads86() -> HashMap<String, String> {
    let mut m = HashMap::new();
    let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { return m };
    match inst.xtbl("follower_heads") {
        Ok(t) => {
            for r in t.records() {
                let mut name = None; let mut img = None;
                r.walk(&mut |x, _| { let tx = x.text().trim().to_string(); if tx.is_empty() { return; } let k = x.name.to_ascii_lowercase(); if name.is_none() && (k == "name" || k == "character") { name = Some(tx.clone()); } if img.is_none() && (k.contains("image") || k.contains("head") || tx.starts_with("ui_hud_recruit")) && tx.starts_with("ui_") { img = Some(tx); } });
                if let (Some(n), Some(i)) = (name, img) { m.insert(n.to_ascii_lowercase(), i); }
            }
            log::info!("buddy86: follower_heads.xtbl {} rows: {:?}", m.len(), m.iter().filter(|(k, _)| k.contains("carlos")).collect::<Vec<_>>());
        }
        Err(err) => log::warn!("buddy86: follower_heads.xtbl: {err}"),
    }
    m
}

/// HUD head bitmap for a party member (`preset` = cts character preset, e.g. npc_Carlos_Jail).
fn head_of(heads: &HashMap<String, String>, name: &str, preset: &str) -> String {
    let p = preset.to_ascii_lowercase();
    if let Some(h) = heads.get(&p) { return h.clone(); }
    let base = p.trim_start_matches("snpc_").trim_start_matches("cnpc_").trim_start_matches("npc_").trim_start_matches("homie_").to_string();
    for (k, v) in heads { let kb = k.trim_start_matches("snpc_").trim_start_matches("cnpc_").trim_start_matches("npc_").trim_start_matches("homie_"); if !kb.is_empty() && (base.starts_with(kb) || kb.starts_with(&base)) { return v.clone(); } }
    // GUESSED fallback: story character bitmap by name (tss01_$carlos -> ui_hud_recruit_story_carlos)
    let n = name.rsplit('$').next().unwrap_or(name).to_ascii_lowercase();
    format!("ui_hud_recruit_story_{n}")
}

/// buddy86d (sr2_hud59 Hud60::frame // buddy86d): party members -> retail HUD follower slots (head + health arc).
pub(crate) fn hud86(vint: &crate::sr2_vint::VintHost, mission: Option<&crate::sr2_mission::Sr2Mission>) {
    use crate::sr2_vint::DV;
    if !on() { return; }
    let mut party: Vec<(String, String, bool)> = Vec::new();
    if let Some(m) = mission {
        let s = m.io.borrow();
        let mut v: Vec<(&String, &crate::sr2_mission::Actor)> = s.actors.iter().filter(|(_, a)| a.follow && !a.removed).collect();
        v.sort_by(|a, b| a.0.cmp(b.0));
        for (n, a) in v.into_iter().take(3) { party.push((n.clone(), s.chars.get(n).map(|c| c.0.clone()).unwrap_or_default(), a.dead)); }
    }
    B.with(|b| {
        let mut b = b.borrow_mut();
        if b.rows.is_empty() { return; }
        if !party.is_empty() && b.heads.is_none() { b.heads = Some(heads86()); }
        for slot in 0..b.rows.len().min(3) {
            let want = party.get(slot).map(|(n, preset, dead)| {
                let hp = if *dead { 0.0 } else { match (crate::sr2_combat::health(n), crate::sr2_combat::max_health(n)) { (Some(h), Some(mx)) if mx > 0.0 => (h / mx).clamp(0.0, 1.0), _ => 1.0 } };
                let rev = b.down.get(n).map_or(0, |t| t.ceil() as i32);
                (Some(head_of(b.heads.as_ref().unwrap(), n, preset)), (hp * 100.0).round() as i32, true, rev)
            }).unwrap_or((None, 0, false, 0));
            if b.sent.get(slot) == Some(&want) { continue; }
            let vals = vec![DV::N((slot + 1) as f64), want.0.clone().map_or(DV::Nil, DV::S), DV::N(want.1 as f64 / 100.0), DV::N(want.3 as f64), DV::B(want.2)];
            vint.group_update(b.rows[slot], vals);
            log::info!("buddy86 hud: slot {} -> {:?}", slot + 1, want);
            b.sent[slot] = want;
        }
    });
}

/// buddy86d: party natives that were stubs (registered before natives83).
pub(crate) fn natives86(h: &sr_script::ScriptHost, io: &std::rc::Rc<RefCell<Io>>) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    let i = io.clone();
    // ug_lib party_dismiss(...) -> party_dismiss_do(arg) (Lua 5.0 vararg table)
    h.register("party_dismiss_do", move |_, a| {
        let mut names = Vec::new();
        for v in a.iter() {
            match v { mlua::Value::Table(t) => names.extend(t.clone().sequence_values::<String>().flatten()), mlua::Value::String(x) => names.push(x.to_string_lossy().to_string()), _ => {} }
        }
        let mut s = i.borrow_mut();
        for n in names {
            let n = n.to_ascii_lowercase();
            if let Some(x) = s.actors.get_mut(&n) && x.follow { x.follow = false; crate::sr2_combat::go_idle(&n); log::info!("buddy86 lua: party_dismiss {n}"); }
        }
        Ok(mlua::MultiValue::new())
    })?;
    // retail follower_is_unconscious(name) (tss01_carlos_move / kill_guards wait on it) - was a 'false' stub
    h.register("follower_is_unconscious", move |_, a| {
        let n = match a.iter().next() { Some(mlua::Value::String(x)) => x.to_string_lossy().to_string(), _ => String::new() };
        Ok(mlua::MultiValue::from_vec(vec![mlua::Value::Boolean(unconscious86(&n))]))
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    /// buddy86d: dump retail files for the follower HUD (STILWATER_BUDDY86_DUMP="a.lua;b.xtbl") + list members matching
    /// homie/follow/recruit/party into _engine_scratch/s86/buddy86/.
    #[test]
    fn buddy86_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { eprintln!("buddy86 dump: no SR2 install"); return };
        let out = std::path::Path::new("../../../_engine_scratch/s86/buddy86");
        let _ = std::fs::create_dir_all(out);
        let want = std::env::var("STILWATER_BUDDY86_DUMP").unwrap_or_default();
        for n in want.split(';').map(str::trim).filter(|n| !n.is_empty()) {
            match inst.read(n) { Some(b) => { let _ = std::fs::write(out.join(n), &b); eprintln!("buddy86 dump: {n} {} bytes", b.len()); } None => eprintln!("buddy86 dump: {n} NOT FOUND") }
        }
        let mut list = String::new();
        for v in &inst.vpps {
            let vn = v.path.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            for e in &v.entries {
                let l = e.name.to_ascii_lowercase();
                if ["homie", "follow", "recruit", "party", "hud_sheet", "carlos"].iter().any(|k| l.contains(k)) || l.starts_with("hud") { list.push_str(&format!("{vn}\t{}\t{}\n", e.name, e.size)); }
            }
        }
        let _ = std::fs::write(out.join("members.txt"), list);
        eprintln!("buddy86 dump: done");
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// ride92: followers board the player's car visibly (user s92: "Carlos doesn't enter the vehicle ... when he teleports into it
// i don't even see his character in the car"). Cause (user log 01:02Z): the 8 s give-up started the retail enter clips on a car
// that was already driving (Carlos 48 m away, stuck) -> esc66 'get-in ABORTED' left him on foot while buddy86 kept him Seated
// (in no car = invisible), he only reappeared at the door when the player got out. ride92:
// - the retail enter clips (esc66 enter86: AUTO_EntrR_opn / AUTO_EntrR_Med / AUTO_RideR_Close) start only at the door of a
//   STOPPED car; far / blocked / car driving off = warp into the seat (rider + seat62 -> SEAT70 retail AUTO_RideR loop);
// - Seated but not a rider of the car (aborted get-in, lost rider) -> put back into the seat (always drawn in the car);
// - free passenger seat (1 front right, else 3 / 2);
// - lua vehicle_enter_do for npcs on foot (mission scripts): walk to the door + retail clips, check_done 0 until seated.
// STILWATER_RIDE92=0 = old buddy86d boarding.
/// ride92: STILWATER_RIDE92=0 = old (buddy86d 8 s give-up clip / warp).
pub(crate) fn ride92() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RIDE92").map_or(true, |v| v.trim() != "0"))
}
/// ride92: give up running to the door after this long (s, GUESSED; retail homies warp into the player's car when left behind).
const GIVEUP92: f32 = 12.0;
/// ride92: no progress towards the door for this long = blocked -> warp (s, GUESSED).
const STUCK92: f32 = 3.0;
/// ride92: the car drove off (> 2 m/s) this long while the follower was still running -> warp (s, GUESSED).
const DRIVEOFF92: f32 = 1.5;
/// ride92: car speed below which the retail get-in clip may start (m/s; esc66 aborts the clip > 1.5 m/s).
const STOPPED92: f32 = 1.0;
/// ride92: farther than this (m) after 3 s = warp (GUESSED).
const FAR92: f32 = 40.0;

#[derive(Default, Clone)]
struct R92 { prev_seat: Option<Vec3>, speed: f32, moving_t: f32, chk_t: f32, chk_d: f32, stuck_t: f32, seat: Option<usize> }
#[derive(Default)]
struct L92 { veh: String, k: usize, t: f32, started: bool, done: u8, chk_t: f32, chk_d: f32, stuck_t: f32 }
thread_local! {
    static R92S: RefCell<HashMap<String, R92>> = RefCell::new(HashMap::new());
    /// ride92: lua vehicle_enter_do npcs walking to the door: name -> state (done 1 = seated, 2 = failed)
    static L92S: RefCell<HashMap<String, L92>> = RefCell::new(HashMap::new());
}

/// ride92: free passenger seat of mission car `vn` for `n` (1 front right, else 3 rear right, 2 rear left).
fn free_seat92(s: &Io, vn: &str, n: &str) -> usize {
    let Some(v) = s.vehicles.get(vn) else { return 1 };
    let used: Vec<usize> = v.riders.iter().filter(|r| *r != n && !r.starts_with('#')).filter_map(|r| s.seat62.get(r).copied()).collect();
    [1usize, 3, 2].into_iter().find(|k| !used.contains(k) && crate::sr2_esc67::seat73(vn, *k).is_some()).unwrap_or(1)
}

/// ride92: put `n` straight into seat `k` of mission car `vn` (SEAT70 seat loop draws him there with the retail seated clip).
fn warp_in92(s: &mut Io, n: &str, vn: &str, k: usize) {
    crate::sr2_combat::go_idle(n);
    for v in s.vehicles.values_mut() { v.riders.retain(|r| r != n); }
    if let Some(v) = s.vehicles.get_mut(vn) { v.riders.push(n.to_string()); }
    s.seat62.insert(n.to_string(), k);
    if let Some(a) = s.actors.get_mut(n) { a.goal = None; }
}

/// ride92 (frame86 St86::Board guard arm): run to the free passenger door, retail get-in clips at the door of a stopped car,
/// warp when far / blocked / the car drove off.
fn board92(s: &mut Io, n: &str, car: Car86, t: f32, dt: f32, pcar: &Option<Car86>, traffic: Option<(Mat4, Vec3)>, logs: &mut Vec<String>) -> St86 {
    if pcar.as_ref() != Some(&car) { R92S.with(|r| r.borrow_mut().remove(n)); crate::sr2_combat::follow(n, crate::sr2_combat::PLAYER); logs.push(format!("ride92: {n} stops boarding (player left the car)")); return St86::Foot; }
    let k = match &car { Car86::Mission(vn) => { let k = R92S.with(|r| r.borrow().get(n).and_then(|x| x.seat)); k.unwrap_or_else(|| free_seat92(s, vn, n)) } Car86::Traffic => 1 };
    let seat = match &car { Car86::Mission(vn) => crate::sr2_esc67::seat73(vn, k).map(|(p, q)| (p, q, s.vehicles.get(vn).map(|v| e(v.pos)).unwrap_or(p))), _ => seat_of(s, &car, traffic) };
    let Some((seat, q, c)) = seat else { R92S.with(|r| r.borrow_mut().remove(n)); crate::sr2_combat::follow(n, crate::sr2_combat::PLAYER); return St86::Foot; };
    let door = match &car { Car86::Mission(vn) => crate::sr2_esc66::enter86_door(vn, k).map(|(p, _)| e(p)), _ => None }.unwrap_or_else(|| door_of(seat, q, c));
    let at = crate::sr2_combat::pos(n).map(|p| p.0).unwrap_or(door);
    let d = Vec3::new(at.x - door.x, 0.0, at.z - door.z).length();
    let dy = (at.y - door.y).abs();
    let t = t + dt;
    let mut r = R92S.with(|r| r.borrow().get(n).cloned()).unwrap_or_default();
    r.seat = Some(k);
    if let Some(p) = r.prev_seat && dt > 1e-4 { r.speed = Vec3::new(seat.x - p.x, 0.0, seat.z - p.z).length() / dt; }
    r.prev_seat = Some(seat);
    if r.speed > 2.0 { r.moving_t += dt; } else { r.moving_t = 0.0; }
    r.chk_t += dt;
    if r.chk_t >= 1.0 { if r.chk_d > 0.0 && r.chk_d - d < 0.3 { r.stuck_t += r.chk_t; } else { r.stuck_t = 0.0; } r.chk_t = 0.0; r.chk_d = d; }
    if r.chk_d == 0.0 { r.chk_d = d; }
    R92S.with(|m| m.borrow_mut().insert(n.to_string(), r.clone()));
    // 1) at the door of a stopped mission car: retail get-in clips
    if let Car86::Mission(vn) = &car && d < ENTER_R86 && dy < 1.2 && r.speed < STOPPED92 && crate::sr2_esc66::enter86_start(s, n, vn, k) {
        crate::sr2_combat::go_idle(n);
        logs.push(format!("ride92: {n} gets in {vn} seat {k} with the retail enter clips after {t:.1} s, {d:.1} m from the door"));
        R92S.with(|m| m.borrow_mut().remove(n));
        return St86::Seated { car };
    }
    // 2) traffic car (no clip rig): at the door -> seat
    if car == Car86::Traffic && d < DOOR_R86 {
        crate::sr2_combat::go_idle(n);
        logs.push(format!("ride92: {n} gets in the traffic car (passenger seat) after {t:.1} s"));
        R92S.with(|m| m.borrow_mut().remove(n));
        return St86::Seated { car };
    }
    // 3) far / blocked / car driving off -> warp into the seat
    let why = if r.moving_t > DRIVEOFF92 { Some("car drives off") } else if r.stuck_t >= STUCK92 { Some("blocked") } else if d > FAR92 && t > 3.0 { Some("far away") } else if t > GIVEUP92 { Some("give-up") } else { None };
    if let Some(why) = why {
        if let Car86::Mission(vn) = &car { warp_in92(s, n, vn, k); } else { crate::sr2_combat::go_idle(n); }
        logs.push(format!("ride92: {n} WARPS into {car:?} seat {k} ({why}: {d:.1} m from the door, dy {dy:.1}, car {:.1} m/s, {t:.1} s)", r.speed));
        R92S.with(|m| m.borrow_mut().remove(n));
        return St86::Seated { car };
    }
    // 4) run to the door (re-aim 2x/s); wait next to the door while the car still rolls
    if (t / 0.5).floor() != ((t - dt) / 0.5).floor() || t <= dt {
        let sp = if d > 6.0 { RUN86 * 1.3 } else if d > 2.5 { RUN86 } else { 1.6 }; // GUESSED: sprint when far
        crate::sr2_combat::order(n, crate::sr2_combat::Order::MoveTo { at: door, speed: sp });
    }
    if (t / 1.0).floor() != ((t - dt) / 1.0).floor() { logs.push(format!("ride92: {n} boarding seat {k}: {d:.1} m from the door (dy {dy:.1}), car {:.1} m/s, stuck {:.0} s", r.speed, r.stuck_t)); }
    St86::Board { car, t }
}

/// ride92 (frame86 St86::Seated guard arm, car == the player's car): a follower Seated in a mission car but not its rider
/// (get-in aborted because the car drove off, rider list reset) is put back into the seat - never 'in the car' but invisible.
fn seated92(s: &mut Io, n: &str, car: &Car86, logs: &mut Vec<String>) {
    let Car86::Mission(vn) = car else { return };
    if crate::sr2_esc66::entering86(n) || crate::sr2_esc66::exiting71(n) { return; }
    if s.vehicles.get(vn).is_some_and(|v| v.riders.iter().any(|r| r == n)) { return; }
    let k = free_seat92(s, vn, n);
    warp_in92(s, n, vn, k);
    logs.push(format!("ride92: {n} was Seated but not in {vn} (aborted get-in) -> put into seat {k}"));
}

/// ride92 (sr2_mission vehicle_enter_do // ride92): an npc on foot told to enter mission car `veh` (seat `k`) walks to the door
/// and gets in with the retail clips. false = not handled (caller boards instantly as before).
pub(crate) fn lua_enter92(s: &mut Io, who: &str, veh: &str, k: Option<usize>) -> bool {
    if !ride92() || who.starts_with('#') { return false; }
    let (w, vn) = (who.to_ascii_lowercase(), veh.to_ascii_lowercase());
    if !crate::sr2_combat::exists(&w) || s.vehicles.get(&vn).is_none_or(|v| v.riders.iter().any(|r| *r == w)) { return false; }
    let k = k.unwrap_or_else(|| free_seat92(s, &vn, &w));
    let Some((door, _)) = crate::sr2_esc66::enter86_door(&vn, k) else { return false };
    let at = crate::sr2_combat::pos(&w).map(|p| e(p.0)).unwrap_or(door);
    if Vec3::new(at.x - door.x, 0.0, at.z - door.z).length() > 30.0 { return false; } // far: retail pathfinds, we board instantly
    log::info!("ride92: lua vehicle_enter {w} -> {vn} seat {k} (walks to the door, retail clips)");
    L92S.with(|l| l.borrow_mut().insert(w, L92 { veh: vn, k, ..Default::default() }));
    true
}

/// ride92 (lua vehicle_enter_check_done): Some(0) walking / getting in, Some(1) seated, Some(2) failed, None = not ours.
pub(crate) fn lua_enter_done92(who: &str) -> Option<i64> {
    let w = who.to_ascii_lowercase();
    L92S.with(|l| l.borrow().get(&w).map(|x| x.done as i64))
}

/// ride92 (frame86 tail): lua-entering npcs: walk to the door, start the retail clips, finish when seated.
fn lua_tick92(s: &mut Io, dt: f32, logs: &mut Vec<String>) {
    let names: Vec<String> = L92S.with(|l| l.borrow().iter().filter(|(_, x)| x.done == 0).map(|(n, _)| n.clone()).collect());
    for n in names {
        let Some(mut x) = L92S.with(|l| l.borrow_mut().remove(&n)) else { continue };
        x.t += dt;
        if x.started {
            if !crate::sr2_esc66::entering86(&n) {
                let ok = s.vehicles.get(&x.veh).is_some_and(|v| v.riders.iter().any(|r| *r == n));
                if !ok { warp_in92(s, &n, &x.veh, x.k); }
                x.done = 1; logs.push(format!("ride92: lua enter {n} -> {} done{}", x.veh, if ok { "" } else { " (warped: clip aborted)" }));
            }
        } else if let Some((door, _)) = crate::sr2_esc66::enter86_door(&x.veh, x.k) {
            let at = crate::sr2_combat::pos(&n).map(|p| e(p.0)).unwrap_or(door);
            let d = Vec3::new(at.x - door.x, 0.0, at.z - door.z).length();
            x.chk_t += dt;
            if x.chk_t >= 1.0 { if x.chk_d > 0.0 && x.chk_d - d < 0.3 { x.stuck_t += x.chk_t; } else { x.stuck_t = 0.0; } x.chk_t = 0.0; x.chk_d = d; }
            if d < ENTER_R86 && crate::sr2_esc66::enter86_start(s, &n, &x.veh, x.k) { x.started = true; logs.push(format!("ride92: lua enter {n} -> {} seat {} retail clips after {:.1} s", x.veh, x.k, x.t)); }
            else if x.stuck_t >= STUCK92 || x.t > GIVEUP92 { warp_in92(s, &n, &x.veh, x.k); x.done = 1; logs.push(format!("ride92: lua enter {n} -> {} WARP ({:.1} m, {:.1} s)", x.veh, d, x.t)); }
            else if (x.t / 0.5).floor() != ((x.t - dt) / 0.5).floor() || x.t <= dt { crate::sr2_combat::order(&n, crate::sr2_combat::Order::MoveTo { at: e(door), speed: if d > 2.5 { RUN86 } else { 1.6 } }); }
        } else { warp_in92(s, &n, &x.veh, x.k); x.done = 1; }
        L92S.with(|l| l.borrow_mut().insert(n, x));
    }
}
