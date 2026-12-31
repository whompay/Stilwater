// SPDX-License-Identifier: Apache-2.0
//! esc66: SR2 tss01 'Jailbreak' escape: the scripted police response on 'Get to the docks'.
//! Retail tss01.lua forces notoriety spawning OFF for the whole mission (notoriety_force_no_spawn("police", true)),
//! so every cop / police car of the escape is scripted: dock / roadblock / random guards, search cars (wp09),
//! the T-in-road car (heli_backup trigger), the run_gun chase cars (courtyard path), the heli drop.
//! What this file adds on top of sr2_mission / sr2_flow61 natives:
//! - attack_do(npc, nil) = attack the player (retail ug_lib attack(npc) without a target; was a no-op -> cops stood still).
//! - vehicle_chase(veh, target): physics cars steer to the target (sr2_missionveh65), helis follow above; on arrival
//!   (or stuck) the riders get out and attack (GUESSED retail AI: cops leave a stopped car to fight).
//! - riders with an attack order leave a stopped (non-scripted) car after 0.8 s (T-in-road cops, retail AI GUESSED),
//!   vehicle_suppress_npc_exit keeps them inside; vehicle_exit_do puts the npc beside the car (left/right door).
//! - skip-ahead (V fly / noclip): reaching the docks route before the docks stage runs the retail 'docks' checkpoint
//!   setup (tss01_docks_checkpoint + tss01_to_the_docks_from_checkpoint, + the run_gun chase when entered there) and
//!   brings Carlos along. STILWATER_ESC66=0 = old.

use crate::sr2_mission::Io;
use glam::Vec3;
use mlua::{MultiValue, Value};
use sr_script::ScriptHost;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// esc66: STILWATER_ESC66=0 = old (no-target attack ignored, no chase, riders stay in cars, no skip catch-up).
pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ESC66").map_or(true, |v| v.trim() != "0"))
}

fn arg_str(a: &MultiValue, i: usize) -> Option<String> {
    match a.get(i)? { Value::String(s) => Some(s.to_string_lossy().to_string()), _ => None }
}
fn boolean(a: &MultiValue, i: usize) -> Option<bool> { match a.get(i)? { Value::Boolean(b) => Some(*b), Value::Nil => None, _ => Some(true) } }

const PLAYER: &str = "#player1#";
const CARLOS: &str = "tss01_$carlos";
/// docks-route trigger navs (retail tss01.cts) + catch-up radius (m, GUESSED ~ trigger box size)
const ROUTE: [(&str, f32); 6] = [("tss01_$run_gun_start", 18.0), ("tss01_$cancel", 20.0), ("tss01_$ambush_start", 20.0), ("tss01_$warden", 20.0), ("tss01_$wp12", 25.0), ("tss01_$heli_backup", 15.0)];

#[derive(Default)]
struct St {
    io_ptr: usize,
    t: f32,
    /// vehicle -> chase target (lowercase)
    chase: HashMap<String, String>,
    /// physics chase goals this frame (vehicle, game pos) for sr2_missionveh65
    goals: Vec<(String, Vec3)>,
    /// chase progress: vehicle -> (pos at last progress, seconds without 2 m progress)
    prog: HashMap<String, (Vec3, f32)>,
    stopped: HashMap<String, f32>,
    suppress: HashSet<String>,
    /// chase cars that got stuck as physics cars and now follow kinematically (straight line, GUESSED)
    kin: HashSet<String>,
    caught: bool,
    qa: Vec<(f32, String)>,
    log_t: f32,
}
thread_local! { static ST: RefCell<St> = RefCell::new(St::default()); }

fn air(kind: &str) -> bool { let k = kind.to_ascii_lowercase(); k.contains("heli") || k.contains("boat") || k.contains("plane") }
fn wheeled_physics(kind: &str) -> bool { crate::sr2_missionveh65::on() && crate::sr2_missionveh65::owns(kind) }

/// QA: STILWATER_ESC66_QA="<secs>:tp=<nav or x;y;z> ..." (space separated) teleports the player (game space) at mission secs.
fn qa_plan() -> Vec<(f32, String)> {
    std::env::var("STILWATER_ESC66_QA").unwrap_or_default().split_whitespace().filter_map(|e| { let (t, v) = e.split_once(':')?; Some((t.trim().parse().ok()?, v.trim().to_ascii_lowercase())) }).collect()
}

/// npc `who` (lowercase) leaves its vehicle: beside the car (k even = left door, odd = right; 2 m GUESSED), optionally attacks.
fn exit_rider(s: &mut Io, who: &str, k: usize, attack: bool) -> bool {
    if exit71_start(s, who, attack) { return true; } // esc71 EXIT71: retail get-out clip instead of the teleport
    let mut at = None;
    for v in s.vehicles.values_mut() { if v.riders.iter().any(|r| r == who) { v.riders.retain(|r| r != who); at = Some((v.pos, v.yaw)); } }
    let Some((p, y)) = at else { return false };
    s.seat62.remove(who);
    let right = Vec3::new(y.cos(), 0.0, -y.sin());
    let mut q = p + right * if k % 2 == 0 { -2.0 } else { 2.0 } + Vec3::Y * 0.3;
    // story70: 8203 c039 + c040 both got out on the same spot (the 2nd exit saw seat index 0 after the 1st left):
    // other side if that door is taken, then 1.5 m further back (GUESSED spacing)
    let busy = |q: Vec3, s: &Io| s.actors.iter().any(|(n, a)| n != who && !a.dead && !a.removed && (a.pos - q).length() < 1.2);
    if busy(q, s) { q = p + right * if k % 2 == 0 { 2.0 } else { -2.0 } + Vec3::Y * 0.3; }
    if busy(q, s) { q -= Vec3::new(y.sin(), 0.0, y.cos()) * 1.5; }
    let mut tgt = None;
    if let Some(a) = s.actors.get_mut(who) {
        a.pos = q;
        a.goal = None;
        if attack && a.attack.is_none() { a.attack = Some(PLAYER.into()); }
        tgt = a.attack.clone();
    }
    if crate::sr2_combat::exists(who) { crate::sr2_combat::add(who, Vec3::new(-q.x, q.y, q.z), -y, false, ""); }
    if attack && let Some(t) = &tgt { crate::sr2_combat::attack(who, Some(t)); }
    log::info!("esc66: {who} gets out of its vehicle at game ({:.1} {:.1} {:.1}){}", q.x, q.y, q.z, if attack { format!(" and attacks {tgt:?}") } else { String::new() });
    true
}

// ---------------------------------------------------------------------------------------------
// esc71 EXIT71: user s71 'the cop just teleported out of the car'. A seated rider of a veh65 physics car (SEAT70 seat point)
// gets out with the retail anims.vpp_pc clip AUTO_ExtL_Med / AUTO_ExtR_Med (driver / rear-left = L, passengers right = R;
// sr-anim Sr2CarRider GetOut: root motion to the ground beside the door, the door opens over the first 35% and stays open),
// then is handed to the AI where the clip ends (position + facing). Front doors swing on the car (veh65 push). Rear doors
// stay shut (GUESSED). STILWATER_EXIT71=0 = old teleport.
/// ride73 EXIT73: hand-over fixes after the get-out clip (pinned combat body during the clip). STILWATER_EXIT73=0 = old.
pub(crate) fn exit73_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXIT73").map_or(true, /* coord74 ON */ |v| v.trim() != "0")) // ride73: default OFF until a visual user-path check (=1 on)
}
/// entern86d BUS86: retail shortbus exits (driver Exit Left Fast, passengers through the front door). =0 old (side door per seat).
pub(crate) fn bus86_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTERN86_BUS").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn exit71_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_EXIT71").map_or(true, |v| v.trim() != "0"))
}
struct Exit71 {
    veh: String,
    seat: Vec3,
    yaw: f32,
    ground: f32,
    rider: sr_anim::sr2_carride::Sr2CarRider,
    attack: bool,
    last: Option<glam::Mat4>,
    out: bool,
    t: f32,
    /// jack77: pulled out by the player (victim clip AUTO_ExtL_Extctd_Pull[_Trck]), flee after (civilians)
    jack: bool,
    truck: bool,
    flee: bool,
    /// entern86d BUS86: retail shortbus exit (vehicle_interaction_info 'Short Bus'): 0 = no, 1 = driver ('extreme driver' =
    /// Exit Left Fast), 2 = passenger ('bus passenger' = Exit Traverse Stairs through the Passenger 1 door, queued)
    bus86: u8,
    /// entern86d: seconds to wait in the seat (queue at the bus door), then the door seat to exit from
    wait86: f32,
    door86: Option<Vec3>,
    /// entern86d STOP86: < 0 = not waiting; >= 0 = seconds waited in the seat for the car to stop before the get-out clip
    hold86: f32,
    /// entern86d: seat index + live seat (engine pos, rot) at the start, seat / yaw at the start (follow the rolling car while waiting)
    k86: usize,
    base86: Option<(Vec3, glam::Quat)>,
    seat0: Vec3,
    yaw0: f32,
    prev86: Option<Vec3>,
    /// entern86d ENTER86: this rider gets IN (door open / climb in / close clips), boarded into the car at the end
    enter86: bool,
    /// entern86d ENTER86: engine position of the npc when the get-in started (root blended from here, no pop)
    from86: Option<Vec3>,
    /// entern86d ENTER86: the car drove off during the get-in (door open / climbing) -> back on foot where the clip was
    abort86: bool,
}
#[derive(Default)]
struct Exit71St {
    riders: HashMap<String, Exit71>,
    /// vehicle -> front door opening [engine +X (driver), -X]
    doors: HashMap<String, [f32; 2]>,
    clips: Option<Option<sr_anim::sr2_carride::Sr2CarClips>>,
    dt: f32,
    /// entern86d: retail auto_extl_fast + auto_ext_trvs_strs (loaded with the car clips)
    bus86: [Option<sr_anim::sr2_pose::Sr2Clip>; 2],
    /// entern86d: bus passengers queued per vehicle so far
    queue86: HashMap<String, usize>,
    /// entern86d ENTER86: get-in clip start root (seat frame) [left, right], measured when the clips load
    start86: [Option<glam::Mat4>; 2],
}
thread_local! { static EX71: RefCell<Exit71St> = RefCell::new(Exit71St::default()); }
/// esc71: front door opening of a mission car [engine +X side, -X side] (0 shut .. 1 open).
/// copnpc78: `who` is playing a get-out clip right now (body pinned to the clip).
pub(crate) fn exiting71(who: &str) -> bool { EX71.with(|e| e.borrow().riders.get(who).is_some_and(|x| !x.enter86)) }
pub(crate) fn doors71(veh: &str) -> Option<[f32; 2]> { if !exit71_on() { return None; } EX71.with(|e| e.borrow().doors.get(veh).copied()) }
fn exit71_start(s: &mut Io, who: &str, attack: bool) -> bool { exit71_start77(s, who, attack, false, false) }
/// jack77: a rider of the car the player takes gets out (jacked = the driver is pulled out with the retail victim clip);
/// cops attack the player afterwards, everybody else flees (GUESSED retail AI reaction). Fallback: esc66 teleport exit.
pub(crate) fn exit77(s: &mut Io, who: &str, k: usize, jacked: bool) -> bool {
    let cop = s.chars.get(who).is_some_and(|c| crate::sr2_esc67::is_cop(&c.0));
    log::info!("jack77: rider {who} (seat {k}, cop {cop}) {}", if jacked { "is pulled out" } else { "gets out" });
    if exit71_start77(s, who, cop, !cop, jacked) { return true; }
    let r = exit_rider(s, who, k, cop);
    if !cop && crate::sr2_combat::exists(who) { crate::sr2_combat::flee(who, PLAYER); }
    r
}
/// buddy86d: a follower gets out of the player's car with the retail get-out clip (no attack / flee afterwards).
pub(crate) fn exit_follower86(s: &mut Io, who: &str) -> bool { exit71_start77(s, who, false, false, false) } // buddy86d
fn exit71_start77(s: &mut Io, who: &str, attack: bool, flee: bool, jack: bool) -> bool {
    if !exit71_on() { return false; }
    let Some((vn, kind, vpos)) = s.vehicles.iter().find(|(_, v)| v.riders.iter().any(|r| r == who)).map(|(n, v)| (n.clone(), v.kind.clone(), v.pos)) else { return false };
    if !wheeled_physics(&kind) || air(&kind) { return false; }
    let Some((k, seat, yaw)) = crate::sr2_mission::seat70_of(who) else { return false };
    for v in s.vehicles.values_mut() { v.riders.retain(|r| r != who); }
    s.seat62.remove(who);
    let mut rider = sr_anim::sr2_carride::Sr2CarRider::seated(k % 2 == 1);
    let vpos = match crate::sr2_esc67::ground73(&vn) { Some(g) => Vec3::new(vpos.x, g, vpos.z), None => vpos }; // ride73 SEAT73: real ground under the car (v.pos = body - spawn lift sat 0.66 m too high)
    let sh = seat.y - vpos.y;
    if (0.3..1.3).contains(&sh) { rider.seat_height = Some(sh); }
    // entern86d BUS86 (retail vehicle_interaction_info 'Short Bus', VERIFIED xtbl): driver = 'extreme driver' (Exit Left Fast,
    // point set 'Truck Left'), every passenger leaves through the Passenger 1 door ('bus pass1', Primary_Access_Seat Passenger 1)
    // with 'Exit Traverse Stairs' - not out of a side door at his own seat. Queue spacing 1.4 s GUESSED.
    let bus = bus86_on() && !jack && kind.to_ascii_lowercase().contains("bus");
    let (bus86, wait86, door86) = if !bus { (0, 0.0, None) } else if k == 0 { (1, 0.0, None) } else {
        let q = EX71.with(|e| { let mut e = e.borrow_mut(); let n = e.queue86.entry(vn.clone()).or_insert(0); *n += 1; *n - 1 });
        let door = crate::sr2_esc67::seat73(&vn, 1).map(|x| x.0);
        (2, q as f32 * 1.4, door)
    };
    if bus86 == 2 { rider.passenger = true; }
    // entern86d STOP86: the get-out clip starts once the car has stopped (retail AI stops before exiting; job 10923 c_47 the v009
    // driver door opened while the car still rolled 2 m) - the rider stays seated on the live seat meanwhile, the car brakes.
    let hold86 = if crate::sr2_drivers::on86() && !jack && bus86 == 0 { 0.0 } else { -1.0 };
    let base86 = crate::sr2_esc67::seat73(&vn, k);
    if !jack && bus86 == 0 && hold86 < 0.0 { rider.exit(); } // jack77: jacked = exit_jacked at the first pose (clip needs the loaded lib)
    let truck = { let k = kind.to_ascii_lowercase(); k.contains("truck") || k.contains("pickup") }; // jack77 (as sr2_cars Jack45)
    if let Some(a) = s.actors.get_mut(who) { a.goal = None; }
    log::info!("exit71: {who} gets out of {vn} (seat {k}, {} side, seat height {sh:.2}) with the retail clip{}", if k % 2 == 1 { "right" } else { "left" }, if attack { ", then attacks" } else { "" });
    EX71.with(|e| e.borrow_mut().riders.insert(who.to_string(), Exit71 { veh: vn, seat, yaw, ground: vpos.y, rider, attack, last: None, out: false, t: 0.0, jack, truck, flee, bus86, wait86, door86, hold86, k86: k, base86, seat0: seat, yaw0: yaw, prev86: None, enter86: false, from86: None, abort86: false }));
    true
}
/// entern86d ENTER86: `who` (a mission npc on foot) gets INTO seat `k` of the mission car `veh` with the retail clips
/// (AUTO_EntrL/R_opn door open, AUTO_EntrL/R_Med climb in, AUTO_RideL/R_Close; even seats = left/driver door, odd = right),
/// the car brakes meanwhile, and at the end the npc is a seated rider (v.riders + seat62 = SEAT70 seat loop). Call it when
/// the npc stands at `enter86_door(veh, k)` (a start up to ~1.5 m away is blended in over 0.35 s). false = not possible
/// (no live physics seat / ENTERN86=0 / already busy). Used by buddy86d (followers boarding the player's car).
pub(crate) fn enter86_start(s: &mut Io, who: &str, veh: &str, k: usize) -> bool {
    if !crate::sr2_drivers::on86() || !exit71_on() { return false; }
    let (w, vn) = (who.to_ascii_lowercase(), veh.to_ascii_lowercase());
    if EX71.with(|e| e.borrow().riders.contains_key(&w)) { return false; }
    let Some(v) = s.vehicles.get(&vn) else { return false };
    if !wheeled_physics(&v.kind) || air(&v.kind) || v.riders.iter().any(|r| *r == w) { return false; }
    let yaw = v.yaw;
    let Some((seat, rot)) = crate::sr2_esc67::seat73(&vn, k) else { return false };
    let ground = crate::sr2_esc67::ground73(&vn).unwrap_or(v.pos.y);
    let mut rider = sr_anim::sr2_carride::Sr2CarRider::enter(k % 2 == 1);
    let sh = seat.y - ground;
    if (0.3..1.3).contains(&sh) { rider.seat_height = Some(sh); }
    let from86 = s.actors.get(&w).map(|a| Vec3::new(-a.pos.x, a.pos.y, a.pos.z));
    if let Some(a) = s.actors.get_mut(&w) { a.goal = None; a.attack = None; }
    if crate::sr2_combat::exists(&w) { crate::sr2_combat::go_idle(&w); } // entern86d: no shooting while climbing in (10927 c_85)
    log::info!("entern86d: {w} gets IN {vn} (seat {k}, {} door, seat height {sh:.2}) with the retail clips, from {from86:?}", if k % 2 == 1 { "right" } else { "left" });
    EX71.with(|e| e.borrow_mut().riders.insert(w, Exit71 { veh: vn, seat, yaw, ground, rider, attack: false, last: None, out: false, t: 0.0, jack: false, truck: false, flee: false, bus86: 0, wait86: 0.0, door86: None, hold86: -1.0, k86: k, base86: Some((seat, rot)), seat0: seat, yaw0: yaw, prev86: None, enter86: true, from86, abort86: false }));
    true
}
/// entern86d ENTER86: game-space point (+ game yaw) where the get-in clip of seat `k` of `veh` starts (walk the npc here first).
/// Measured from the loaded clip once any car clip ran, else GUESSED 0.95 m out of the seat on the door side.
pub(crate) fn enter86_door(veh: &str, k: usize) -> Option<(Vec3, f32)> {
    let vn = veh.to_ascii_lowercase();
    let (seat, rot) = crate::sr2_esc67::seat73(&vn, k)?;
    let g = crate::sr2_esc67::ground73(&vn).unwrap_or(seat.y - 0.6);
    let start = EX71.with(|e| e.borrow().start86[k % 2]);
    let (p, f) = match start {
        Some(m) => { let t = glam::Mat4::from_rotation_translation(rot, seat) * sr_anim::sr2_carride::Sr2CarRider::mirror_root_x(m); (t.w_axis.truncate(), t.z_axis.truncate()) }
        None => { let side = rot * Vec3::X * if k % 2 == 1 { -1.0 } else { 1.0 }; (seat + side * 0.95, -side) }
    };
    Some((Vec3::new(-p.x, g, p.z), (-f.x).atan2(f.z)))
}
/// entern86d ENTER86: `who` is playing the get-in clips right now.
pub(crate) fn entering86(who: &str) -> bool { EX71.with(|e| e.borrow().riders.get(&who.to_ascii_lowercase()).is_some_and(|x| x.enter86)) }
/// entern86d STOP86 / ENTER86: somebody is getting in / out of mission car `veh` (the car must stand still, brakes on).
pub(crate) fn busy_veh86(veh: &str) -> bool { crate::sr2_drivers::on86() && EX71.with(|e| e.borrow().riders.values().any(|x| x.veh.eq_ignore_ascii_case(veh) && !x.out)) }
/// esc71: pose of a rider getting out (sr2_mission npc pose hook): (local pose, engine transform).
pub(crate) fn exit71_pose(name: &str, rig: &sr_anim::Rig) -> Option<(Vec<(glam::Quat, Vec3)>, glam::Mat4)> {
    if !exit71_on() { return None; }
    EX71.with(|e| {
        let mut e = e.borrow_mut();
        let e = &mut *e;
        if !e.riders.contains_key(name) { return None; }
        if e.clips.is_none() {
            let set = sr_formats::sr2_vpp::find_sr2_install().and_then(|dir| sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()).map(|vpp| {
                sr_anim::sr2_carride::Sr2CarClips::load(rig, sr_anim::sr2_carride::Sr2CarSize::Med, |n| { let f = format!("{n}.anim_pc"); vpp.find(&f).and_then(|x| vpp.read(x).ok()) })
            });
            log::info!("exit71: car clips {:?}", set.as_ref().map(|s| (s.found(), s.names.clone())));
            if let Some(set) = set.as_ref() { for i in 0..2 { e.start86[i] = Some(sr_anim::sr2_carride::Sr2CarRider::enter(i == 1).update(set, rig, 0.0, 0.0, 0.0).root); } } // entern86d
            e.clips = Some(set);
            if bus86_on() && let Some(vpp) = sr_formats::sr2_vpp::find_sr2_install().and_then(|dir| sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).ok()) {
                for (i, n) in ["auto_extl_fast", "auto_ext_trvs_strs"].iter().enumerate() {
                    e.bus86[i] = vpp.find(&format!("{n}.anim_pc")).and_then(|x| vpp.read(x).ok()).and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(n, &d, rig).ok()).filter(|k| k.anim.ticks > 0);
                    log::info!("entern86d: bus clip {n}: {:?}", e.bus86[i].as_ref().map(|k| (k.duration(), k.anim.root_motion_translation)));
                }
            }
        }
        let set = e.clips.as_ref()?.as_ref()?;
        let x = e.riders.get_mut(name)?;
        // entern86d STOP86: seated, waiting for the car to stop: follow the live seat, start the get-out once < 0.7 m/s (or 2.5 s)
        if x.hold86 >= 0.0 {
            if let Some((b, bq)) = x.base86 && let Some((now, q)) = crate::sr2_esc67::seat73(&x.veh, x.k86) {
                let dq = q * bq.inverse();
                x.seat = now + dq * (x.seat0 - b);
                x.yaw = x.yaw0 - 2.0 * dq.y.atan2(dq.w);
                let v = x.prev86.map_or(0.0, |p| (now - p).length() / e.dt.max(1e-3));
                x.prev86 = Some(now);
                x.hold86 += e.dt;
                if (x.hold86 > 0.15 && v < 0.7) || x.hold86 > 2.5 {
                    log::info!("entern86d: {name} car {} stopped ({v:.2} m/s) after {:.2} s -> get-out clip", x.veh, x.hold86);
                    x.hold86 = -1.0; x.rider.exit();
                }
            } else { x.hold86 = -1.0; x.rider.exit(); }
        }
        // entern86d BUS86: queue in the seat, then (passengers) move to the Passenger 1 door seat and play the retail clip
        if x.bus86 > 0 && x.rider.state == sr_anim::sr2_carride::Sr2CarRideState::Seated {
            if x.wait86 > 0.0 { x.wait86 -= e.dt; } else {
                if x.bus86 == 2 && let Some(d) = x.door86 { x.seat = d; }
                let c = e.bus86[(x.bus86 - 1) as usize].clone();
                log::info!("entern86d: {name} leaves {} by the retail bus exit {:?} (seat {:?})", x.veh, c.as_ref().map(|k| k.name.clone()), x.seat);
                match c { Some(c) => x.rider.exit_jacked(c), None => x.rider.exit() }
            }
        }
        if x.jack && !x.rider.jacked() && x.rider.state == sr_anim::sr2_carride::Sr2CarRideState::Seated { match crate::sr2_jack77::victim_clip77(x.truck) { Some(c) => x.rider.exit_jacked(c), None => x.rider.exit() } } // jack77: victim clip
        // entern86d ENTER86: the get-in rides the live seat (car nudged / settling); the car driving off (> 1.5 m/s) before the door
        // is shut aborts it (the npc stays outside on foot instead of being dragged half inside the moving car)
        if x.enter86 && let Some((b, bq)) = x.base86 && let Some((now, q)) = crate::sr2_esc67::seat73(&x.veh, x.k86) {
            let dq = q * bq.inverse();
            x.seat = now + dq * (x.seat0 - b);
            x.yaw = x.yaw0 - 2.0 * dq.y.atan2(dq.w);
            let v = x.prev86.map_or(0.0, |p| (now - p).length() / e.dt.max(1e-3));
            x.prev86 = Some(now);
            if v > 1.5 && matches!(x.rider.state, sr_anim::sr2_carride::Sr2CarRideState::OpenDoor | sr_anim::sr2_carride::Sr2CarRideState::GetIn) && !x.abort86 {
                log::info!("entern86d: {name} get-in ABORTED, {} drives off at {v:.1} m/s ({:?})", x.veh, x.rider.state);
                x.abort86 = true;
            }
        }
        if x.abort86 { x.out = true; return x.last.map(|t| (x.rider.update(set, rig, 0.0, 0.0, 0.0).local, t)); }
        let p = x.rider.update(set, rig, 0.0, 0.0, e.dt);
        let car = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-x.yaw), x.seat);
        let mut t = car * sr_anim::sr2_carride::Sr2CarRider::mirror_root_x(p.root);
        if let Some(f) = x.from86 && x.t < 0.35 { let w = x.t / 0.35; let w = w * w * (3.0 - 2.0 * w); t.w_axis = (f.lerp(t.w_axis.truncate(), w)).extend(1.0); } // entern86d: walk-in -> clip start blend
        x.last = Some(t);
        x.out = if x.enter86 { matches!(p.state, sr_anim::sr2_carride::Sr2CarRideState::Seated) } else { matches!(p.state, sr_anim::sr2_carride::Sr2CarRideState::Out) };
        let side = if x.rider.passenger { 1 } else { 0 };
        let d = e.doors.entry(x.veh.clone()).or_insert([0.0; 2]);
        if x.enter86 { d[side] = p.door01; } else { d[side] = d[side].max(p.door01); } // entern86d: the get-in closes the door again
        Some((p.local, t))
    })
}
/// esc71: per frame: clip dt + hand finished riders to the AI where the clip ended.
fn exit71_tick(s: &mut Io, dt: f32) {
    if !exit71_on() { return; }
    let done: Vec<(String, Exit71)> = EX71.with(|e| {
        let mut e = e.borrow_mut();
        e.dt = dt;
        for x in e.riders.values_mut() { x.t += dt; }
        // ride73 EXIT73: pin the combat body to the clip root while the get-out clip plays - the police AI ordered MoveTo
        // at the clip start (job 8960: c040 moved 1.5 m during the clip) and the body snapped back at the hand-over.
        if exit73_on() { for (n, x) in e.riders.iter() { if let Some(t) = x.last && crate::sr2_combat::exists(n) { let p = t.w_axis.truncate(); let f = t.z_axis.truncate(); crate::sr2_combat::add(n, Vec3::new(p.x, x.ground, p.z), f.x.atan2(f.z), false, ""); } } }
        let names: Vec<String> = e.riders.iter().filter(|(_, x)| x.out || x.t > 6.0 + x.wait86.max(0.0) + if x.bus86 == 2 { 6.0 } else { 0.0 } + if x.k86 < 99 && crate::sr2_drivers::on86() { 2.6 } else { 0.0 }).map(|(n, _)| n.clone()).collect();
        names.into_iter().filter_map(|n| e.riders.remove(&n).map(|x| (n, x))).collect()
    });
    for (who, x) in done {
        if x.abort86 { EX71.with(|e| if let Some(d) = e.borrow_mut().doors.get_mut(&x.veh) { d[if x.rider.passenger { 1 } else { 0 }] = 0.0; }); } // entern86d: aborted get-in shuts its door
        if x.enter86 && !x.abort86 { // entern86d ENTER86: seated -> a rider of the car (SEAT70 seat loop takes the pose over)
            if let Some(v) = s.vehicles.get_mut(&x.veh) && !v.riders.iter().any(|r| *r == who) { v.riders.push(who.clone()); }
            s.seat62.insert(who.clone(), x.k86);
            if let Some(a) = s.actors.get_mut(&who) { a.goal = None; }
            log::info!("entern86d: {who} seated in {} (seat {}) after {:.2} s{}", x.veh, x.k86, x.t, if x.out { "" } else { " - TIMEOUT" });
            continue;
        }
        let t = x.last.unwrap_or_else(|| glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(-x.yaw), x.seat));
        let e = t.w_axis.truncate();
        let f = t.z_axis.truncate();
        let yaw = (-f.x).atan2(f.z);
        let q = Vec3::new(-e.x, x.ground + 0.05, e.z);
        let mut tgt = None;
        if let Some(a) = s.actors.get_mut(&who) {
            a.pos = q;
            a.yaw = yaw;
            a.goal = None;
            if x.attack && a.attack.is_none() { a.attack = Some(PLAYER.into()); }
            tgt = a.attack.clone();
        }
        if crate::sr2_combat::exists(&who) { crate::sr2_combat::add(&who, Vec3::new(-q.x, q.y, q.z), -yaw, false, ""); }
        if x.attack && let Some(t) = &tgt { crate::sr2_combat::attack(&who, Some(t)); }
        if x.flee && crate::sr2_combat::exists(&who) { crate::sr2_combat::flee(&who, PLAYER); } // jack77: civilians run from the car-jacker
        log::info!("exit71: {who} out of {} at game ({:.1} {:.1} {:.1}) yaw {:.0} after {:.2} s{}", x.veh, q.x, q.y, q.z, yaw.to_degrees(), x.t, if x.attack { format!(" -> attacks {tgt:?}") } else { String::new() });
    }
}

const CATCHUP_LUA: &str = r#"
function esc66_catchup(run_gun)
	mission_set_checkpoint(MISSION_CHECKPOINT_DOCKS)
	for i = 1, 11, 1 do trigger_enable(Tss01_waypoints[i], false) end
	trigger_enable(END_ROOFTOP_TRIGGER, false)
	tss01_docks_checkpoint()
	if (run_gun == "1") then
		group_create_hidden(GROUP_RUN_GUN)
		trigger_enable(RUN_GUN_TRIGGER_4, true)
		on_trigger("tss01_run_gun", RUN_GUN_TRIGGER_4)
	end
	tss01_to_the_docks_from_checkpoint()
end
"#;

pub(crate) fn natives66(h: &ScriptHost, io: &Rc<RefCell<Io>>) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    let i = io.clone();
    // ug_lib attack(attacker, target): target nil = the closest player (retail); tss01 calls attack(guard) everywhere
    h.register("attack_do", move |_, a| {
        if let Some(n) = arg_str(&a, 0) {
            let t = arg_str(&a, 1).filter(|t| !t.is_empty()).unwrap_or_else(|| "#PLAYER1#".into());
            let l = n.to_ascii_lowercase();
            let mut s = i.borrow_mut();
            let riding = s.vehicles.values().any(|v| v.riders.contains(&l));
            if let Some(x) = s.actors.get_mut(&l) { x.attack = Some(t.clone()); x.goal = None; crate::sr2_combat::attack(&n, Some(&t)); log::info!("esc66 lua: attack {n} -> {t}{}", if riding { " (in a vehicle)" } else { "" }); }
        }
        Ok(MultiValue::new())
    })?;
    let i = io.clone();
    h.register("vehicle_exit_do", move |_, a| {
        let n = arg_str(&a, 0).unwrap_or_default().to_ascii_lowercase();
        let mut s = i.borrow_mut();
        let r = if n.starts_with('#') {
            let mut at = None;
            for v in s.vehicles.values_mut() { if v.riders.contains(&n) { v.riders.retain(|r| *r != n); at = Some(v.pos); } }
            s.player_veh = None;
            if let Some(p) = at { s.teleport = Some((p + Vec3::new(2.0, 0.0, 0.0), 0.0)); }
            at.is_some()
        } else {
            // esc69: a cop told to get out (retail vehicle_exit_do, tss01 courtyard showdown v009 / shortbus crews) goes into
            // combat with the player once out (GUESSED: retail police AI is hostile to the escaping player; user: 'the cops are
            // supposed to get out of the car and attack the player')
            let cop = crate::sr2_esc67::on() && s.chars.get(&n).is_some_and(|c| crate::sr2_esc67::is_cop(&c.0));
            let k = s.seat62.get(&n).copied().or_else(|| s.vehicles.values().find_map(|v| v.riders.iter().filter(|r| !r.starts_with('#')).position(|r| *r == n))).unwrap_or(0); // esc69: seat index -> left / right door (8203: both cops got out on the same spot)
            exit_rider(&mut s, &n, k, cop)
        };
        Ok(MultiValue::from_iter([Value::Boolean(r)]))
    })?;
    let i = io.clone();
    h.register("vehicle_chase", move |_, a| {
        if let Some(v) = arg_str(&a, 0) {
            let (v, t) = (v.to_ascii_lowercase(), arg_str(&a, 1).unwrap_or_else(|| PLAYER.into()).to_ascii_lowercase());
            let mut s = i.borrow_mut();
            if let Some(x) = s.vehicles.get_mut(&v) { x.shown = true; x.moving = false; x.path.clear(); }
            log::info!("esc66 lua: vehicle_chase {v} -> {t}");
            ST.with(|st| { let mut st = st.borrow_mut(); st.prog.remove(&v); st.chase.insert(v, t); });
        }
        Ok(MultiValue::new())
    })?;
    let i = io.clone();
    h.register("vehicle_stop_do", move |_, a| {
        if let Some(n) = arg_str(&a, 0) {
            let l = n.to_ascii_lowercase();
            if let Some(v) = i.borrow_mut().vehicles.get_mut(&l) { v.moving = false; v.path.clear(); }
            ST.with(|st| { st.borrow_mut().chase.remove(&l); });
        }
        Ok(MultiValue::new())
    })?;
    if crate::sr2_sea79::on() {
        // sea79: retail vehicle_flee(vehicle) (tss01_completed: the boats retreat) was a stub
        let i = io.clone();
        h.register("vehicle_flee", move |_, a| {
            if let Some(n) = arg_str(&a, 0) {
                let l = n.to_ascii_lowercase();
                ST.with(|st| { st.borrow_mut().chase.remove(&l); });
                let mut s = i.borrow_mut();
                let pl = s.player;
                if let Some(v) = s.vehicles.get_mut(&l) && v.shown && !v.destroyed { crate::sr2_sea79::flee(&l, v, pl); }
            }
            Ok(MultiValue::new())
        })?;
    }
    h.register("vehicle_suppress_npc_exit", move |_, a| {
        if let Some(n) = arg_str(&a, 0) {
            let l = n.to_ascii_lowercase();
            let on = boolean(&a, 1).unwrap_or(true);
            ST.with(|st| { let mut st = st.borrow_mut(); if on { st.suppress.insert(l); } else { st.suppress.remove(&l); } });
        }
        Ok(MultiValue::new())
    })?;
    h.lua().load(CATCHUP_LUA).set_name("esc66_catchup").exec()?;
    log::info!("esc66: natives registered (attack nil target, vehicle_chase, vehicle_exit, suppress exit, skip catch-up)");
    Ok(())
}

/// esc66: physics chase goals (vehicle, game pos) for sr2_missionveh65 this frame.
pub(crate) fn chase_goals() -> Vec<(String, Vec3)> { if !on() { return Vec::new(); } ST.with(|st| st.borrow().goals.clone()) }

/// esc66: simple pursuit controls (engine space). STILWATER_ESC66_STEER=-1 flips the steer sign.
pub(crate) fn pursue(pos: Vec3, fwd: Vec3, speed: f32, goal: Vec3) -> sr_vehicle::sim::Controls {
    static SIGN: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    let sign = *SIGN.get_or_init(|| std::env::var("STILWATER_ESC66_STEER").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.0));
    let to = Vec3::new(goal.x - pos.x, 0.0, goal.z - pos.z);
    let d = to.length();
    let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    let ang = to.dot(Vec3::Y.cross(f)).atan2(to.dot(f)); // > 0 = goal on the left
    let steer = (ang * 1.8 * sign).clamp(-1.0, 1.0);
    let want = if d > 35.0 { 17.0 } else { 9.0 }; // GUESSED cruise / approach speed m/s
    let (throttle, brake) = if speed > want + 1.0 { (0.0, 0.5) } else if speed > want { (0.0, 0.0) } else if ang.abs() > 1.6 && speed > 6.0 { (0.2, 0.0) } else { (0.85, 0.0) };
    sr_vehicle::sim::Controls { throttle, brake, steer, handbrake: false }
}

/// esc66: per frame (from sr2_missionveh65::frame, before its own on() check): QA teleports, skip catch-up,
/// chase steering goals, cops leaving stopped cars.
pub(crate) fn tick(io: Option<&Rc<RefCell<Io>>>, dt: f32) {
    if !on() { return; }
    let Some(io) = io else { ST.with(|st| st.borrow_mut().goals.clear()); return };
    ST.with(|st| {
        let mut st = st.borrow_mut();
        let st = &mut *st;
        let ptr = Rc::as_ptr(io) as usize;
        if ptr != st.io_ptr { *st = St { io_ptr: ptr, qa: qa_plan(), ..Default::default() }; crate::sr2_sea79::reset(); } // sea79: new mission
        st.t += dt;
        let mut sb = io.borrow_mut();
        let s = &mut *sb;
        exit71_tick(s, dt); // esc71 EXIT71
        // QA teleports
        while let Some((t, w)) = st.qa.first().cloned() && t <= st.t {
            st.qa.remove(0);
            if let Some(vn) = w.strip_prefix("chase=") { // esc69 QA: show a cts vehicle and let it chase the player (retail vehicle_chase)
                if let Some(x) = s.vehicles.get_mut(vn) { x.shown = true; x.moving = false; x.path.clear(); st.prog.remove(vn); st.chase.insert(vn.to_string(), PLAYER.into()); log::info!("esc69 QA: {t:.1} s {vn} chases the player"); } else { log::warn!("esc69 QA: unknown vehicle {vn}"); }
                continue;
            }
            if let Some(x) = w.strip_prefix("in86=") { // entern86d QA: in86=who,veh,seat - npc stands at the door point and gets in
                let v: Vec<&str> = x.split(',').collect();
                if v.len() >= 3 && let Ok(k) = v[2].parse::<usize>() && let Some((p, y)) = enter86_door(v[1], k) {
                    if let Some(a) = s.actors.get_mut(v[0]) { a.pos = p; a.yaw = y; a.goal = None; a.attack = None; }
                    if crate::sr2_combat::exists(v[0]) { crate::sr2_combat::add(v[0], Vec3::new(-p.x, p.y, p.z), -y, false, ""); }
                    let ok = enter86_start(s, v[0], v[1], k);
                    log::info!("entern86d QA: {t:.1} s {} gets in {} seat {k}: {ok}", v[0], v[1]);
                }
                continue;
            }
            if let Some(f) = w.strip_prefix("lua=") { s.fire.push((f.to_string(), Vec::new())); log::info!("esc69 QA: {t:.1} s run lua {f}()"); continue; } // esc69 QA: start a retail mission function as a thread
            if let Some((n, with_carlos)) = w.strip_prefix("tp=").map(|n| (n, false)).or_else(|| w.strip_prefix("tpc=").map(|n| (n, true))) { // copnpc78 QA: tpc= also brings Carlos (no 'abandoned' fail)
                let f: Vec<f32> = n.split(';').filter_map(|x| x.parse().ok()).collect();
                let p = if f.len() == 3 { Some(Vec3::new(f[0], f[1], f[2])) } else { s.navs.get(n).map(|x| x.0) };
                if let Some(p) = p { s.teleport = Some((p, 0.0)); log::info!("esc66 QA: {t:.1} s teleport player to {n} game {p:?}"); } else { log::warn!("esc66 QA: unknown {n}"); }
                if with_carlos && let Some(p) = p {
                    let c = p + Vec3::new(1.5, 0.0, 1.0);
                    if let Some(a) = s.actors.get_mut(CARLOS) && !a.dead { a.pos = c; a.goal = None; a.follow = true; }
                    if crate::sr2_combat::exists(CARLOS) { crate::sr2_combat::add(CARLOS, Vec3::new(-c.x, c.y, c.z), 0.0, false, ""); crate::sr2_combat::follow(CARLOS, crate::sr2_combat::PLAYER); }
                }
            }
        }
        // skip-ahead catch-up (tss01 only: the route navs exist only there)
        if !st.caught && s.ended.is_none() && st.t > 3.0 && s.navs.contains_key("tss01_$wp12") {
            let docks = s.checkpoint.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("docks") || c.eq_ignore_ascii_case("boat")) || s.triggers.get("tss01_$wp12").is_some_and(|t| t.enabled);
            if docks { st.caught = true; log::info!("esc66: docks stage reached by the script (checkpoint {:?}) - no catch-up needed", s.checkpoint); }
            else if let Some((nav, d)) = ROUTE.iter().filter_map(|(n, r)| s.navs.get(*n).map(|p| (*n, p.0.distance(s.player), *r))).find(|x| x.1 < x.2).map(|x| (x.0, x.1)) {
                st.caught = true;
                let rg = nav == "tss01_$run_gun_start";
                s.fire.push(("esc66_catchup".into(), vec![if rg { "1".into() } else { "0".into() }]));
                let p = s.player + Vec3::new(1.5, 0.0, 1.0);
                if let Some(a) = s.actors.get_mut(CARLOS) && !a.dead { a.pos = p; a.goal = None; a.follow = true; a.removed = false; a.attack = None; }
                if crate::sr2_combat::exists(CARLOS) { crate::sr2_combat::add(CARLOS, Vec3::new(-p.x, p.y, p.z), 0.0, false, ""); crate::sr2_combat::follow(CARLOS, crate::sr2_combat::PLAYER); }
                log::info!("esc66: SKIP-AHEAD player at docks route {nav} ({d:.1} m) before the docks stage (objective {:?}) -> retail docks checkpoint setup{} + Carlos joins", s.objective, if rg { " + run_gun chase" } else { "" });
            }
        }
        // chase
        st.goals.clear();
        let chase: Vec<(String, String)> = st.chase.iter().map(|(a, b)| (a.clone(), b.clone())).collect();
        let mut arrived = Vec::new();
        // sea79: target heading / speed (the player's vehicle when riding, GUESSED otherwise) + the chasing boats' positions
        let mut arm79: Vec<String> = Vec::new();
        let boats79: Vec<(String, Vec3)> = if crate::sr2_sea79::on() { chase.iter().filter_map(|(n, _)| s.vehicles.get(n).filter(|v| v.shown && !v.destroyed && v.kind.to_ascii_lowercase().contains("boat")).map(|v| (n.clone(), v.pos))).collect() } else { Vec::new() };
        let pv79 = s.player_veh.as_ref().and_then(|n| s.vehicles.get(n)).map(|v| (v.yaw, if v.moving { v.speed } else { 0.0 }));
        for (vn, tn) in chase {
            let Some(tp) = s.pos_of(&tn) else { continue };
            let Some(v) = s.vehicles.get_mut(&vn) else { st.chase.remove(&vn); continue };
            if v.destroyed || !v.shown { st.chase.remove(&vn); continue; }
            let flat = Vec3::new(tp.x - v.pos.x, 0.0, tp.z - v.pos.z);
            let d = flat.length();
            if crate::sr2_sea79::on() && v.kind.to_ascii_lowercase().contains("boat") {
                // sea79: own formation slot, speed match, turn-rate limit, facing travel, on the sea sheet (sr2_sea79.rs)
                let (tyaw, tsp) = if tn == PLAYER && let Some(x) = pv79 { x } else { (flat.x.atan2(flat.z), 0.0) };
                let others: Vec<Vec3> = boats79.iter().filter(|(n, _)| *n != vn).map(|x| x.1).collect();
                if crate::sr2_sea79::chase(&vn, v, tp, tyaw, tsp, &others, dt) && tn == PLAYER { arm79.push(vn.clone()); }
                continue;
            }
            if crate::sr2_esc67::on() && v.kind.to_ascii_lowercase().contains("boat") {
                // esc69: police boats chase ON the water (were sent 20 m up like helis): stay at their own water height and run
                // alongside the target ~18 m off its side (GUESSED retail boat-chase spacing), 20 m/s (GUESSED, boat_speed01)
                let dir = flat.normalize_or_zero();
                let side = Vec3::new(-dir.z, 0.0, dir.x);
                let side = if side.dot(v.pos - tp) >= 0.0 { side } else { -side };
                let mut g = if d > 40.0 { tp - dir * 25.0 } else { tp + side * 18.0 - dir * 4.0 };
                g.y = v.pos.y;
                v.path = vec![g]; v.moving = true; v.speed = if d > 40.0 { 20.0 } else { 12.0 };
                continue;
            }
            if air(&v.kind) && crate::sr2_sea79::fire_on() && tn == PLAYER && d < 90.0 && crate::sr2_sea79::arm_once(&vn) { arm79.push(vn.clone()); } // sea79: heli crews fight
            if air(&v.kind) && crate::sr2_flow62::rotor77_on() {
                // coord77 HELI77 (STILWATER_ROTOR77=0 old): 9688 log: heli1 + heli2 sat on the SAME point (one shared goal 15 m behind,
                // +20 m) and got a fresh 1-node path every few frames -> stacked, sliding, yaw snapping. Now each heli circles the
                // target on its own ring (radius / height / direction from its name digit), aiming 0.6 rad ahead on the ring so it
                // never 'arrives' and flies nose-first arcs (flow62 banks it). Ring sizes + speeds GUESSED.
                let k = vn.chars().rev().find(|c| c.is_ascii_digit()).and_then(|c| c.to_digit(10)).unwrap_or(0) as f32;
                let (r, h) = (24.0 + 7.0 * (k % 3.0), 16.0 + 4.0 * (k % 3.0));
                let dir = if (k as u32) % 2 == 0 { 1.0 } else { -1.0 };
                let off = Vec3::new(v.pos.x - tp.x, 0.0, v.pos.z - tp.z);
                let b = if off.length() > 0.5 { off.z.atan2(off.x) } else { k };
                let lead = if d > r * 2.0 { 0.0 } else { 0.6 * dir };
                let g = Vec3::new(tp.x + r * (b + lead).cos(), tp.y + h, tp.z + r * (b + lead).sin());
                v.path = vec![g]; v.moving = true; v.speed = if d > r * 2.0 { 24.0 } else { 13.0 };
                continue;
            }
            if air(&v.kind) {
                if d > 18.0 { v.path = vec![tp - flat.normalize_or_zero() * 15.0 + Vec3::Y * 20.0]; v.moving = true; if v.speed <= 0.0 { v.speed = 20.0; } } // GUESSED heli follow
                continue;
            }
            let pr = st.prog.entry(vn.clone()).or_insert((v.pos, 0.0));
            if pr.0.distance(v.pos) > 2.0 { *pr = (v.pos, 0.0); } else { pr.1 += dt; }
            let phys = wheeled_physics(&v.kind) && !st.kin.contains(&vn);
            let e67 = crate::sr2_esc67::on() && phys; // esc67: physics chase on the road lanes, no kinematic slide
            if phys && !e67 && pr.1 > 3.0 && d > 25.0 {
                // 7780: the run_gun cars hit the lighthouse-road kerb/fence 12 m after spawning -> keep coming kinematically
                log::info!("esc66: chase {vn} stuck as a physics car {} m from {tn} -> kinematic follow", d as i32);
                st.kin.insert(vn.clone());
                *pr = (v.pos, 0.0);
            }
            let done = if e67 { (d < 13.0 && crate::sr2_esc67::speed(&vn) < 2.0) || crate::sr2_esc67::gave_up(&vn) } else { d < 11.0 || pr.1 > 6.0 };
            if done {
                log::info!("esc66: chase {vn} ends ({} m from {tn}, stuck {:.1} s) -> cops get out", d as i32, pr.1);
                v.moving = false; v.path.clear();
                arrived.push(vn.clone());
                continue;
            }
            if wheeled_physics(&v.kind) && !st.kin.contains(&vn) { st.goals.push((vn.clone(), tp)); }
            else if crate::sr2_esc67::on() && crate::sr2_missionveh65::on() { /* esc67: wheeled car still loading as a physics car: wait (no slide) */ }
            else { let mut g = v.pos + flat.normalize_or_zero() * (d - 9.0); g.y = tp.y; v.path = vec![g]; v.moving = true; v.speed = 15.0; } // no / stuck physics car: straight line (GUESSED)
        }
        // sea79: retail set_cops_shooting_from_vehicles(true): armed passengers (not the driver) of chasing boats / helis attack the player
        if crate::sr2_sea79::fire_on() {
            for vn in &arm79 {
                let crew: Vec<String> = s.vehicles.get(vn).map(|v| v.riders.iter().skip(1).filter(|r| !r.starts_with('#')).cloned().collect()).unwrap_or_default();
                for r in &crew {
                    if let Some(a) = s.actors.get_mut(r) && !a.dead && a.attack.is_none() { a.attack = Some(PLAYER.into()); crate::sr2_combat::attack(r, Some(PLAYER)); }
                }
                log::info!("sea79: {vn} crew {crew:?} attack the player");
            }
            crate::sr2_sea79::log(s, dt);
        }
        for vn in &arrived { st.chase.remove(vn); st.prog.remove(vn); st.kin.remove(vn); crate::sr2_esc67::forget(vn); }
        // cops leave stopped cars (chase arrival now; attack-ordered riders after 0.8 s)
        let mut out: Vec<(String, bool)> = Vec::new();
        for (vn, v) in s.vehicles.iter() {
            if arrived.contains(vn) { out.extend(v.riders.iter().filter(|r| !r.starts_with('#')).map(|r| (r.clone(), true))); continue; }
            if !v.shown || v.destroyed || v.moving || air(&v.kind) || st.chase.contains_key(vn) || st.suppress.contains(vn) { st.stopped.remove(vn); continue; }
            let cops: Vec<String> = v.riders.iter().filter(|r| !r.starts_with('#') && s.actors.get(*r).is_some_and(|a| a.attack.is_some() && !a.dead)).cloned().collect();
            if cops.is_empty() { st.stopped.remove(vn); continue; }
            let t = st.stopped.entry(vn.clone()).or_insert(0.0);
            *t += dt;
            if *t > 0.8 { out.extend(cops.into_iter().map(|c| (c, true))); }
        }
        for (k, (c, att)) in out.iter().enumerate() { exit_rider(s, c, k, *att); }
        st.log_t += dt;
        if st.log_t > 2.0 && !st.chase.is_empty() {
            st.log_t = 0.0;
            let l: Vec<String> = st.chase.iter().map(|(v, t)| format!("{v}->{t} at {:?} d {:.1}", s.vehicles.get(v).map(|x| (x.pos.x as i32, x.pos.y as i32, x.pos.z as i32)), s.vehicles.get(v).zip(s.pos_of(t)).map_or(-1.0, |(x, p)| x.pos.distance(p)))).collect();
            log::info!("esc66: chasing {l:?}");
        }
    });
}
