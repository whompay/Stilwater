//! shoot86: tss01 boat chase - enemy speedboat / police heli crews shoot at the player's yacht.
//! STILWATER_SHOOT86=0 = old (no enemy fire from the flow62 boats / helis).
//!
//! CAUSE (session 86): while the player rides a flow62 mission vehicle (the yacht) sr2_map skips
//! sr2_combat::player_input57, the only place that moved the player's combat body -> the player fighter stayed at the
//! boat checkpoint spawn ~1000 m away; every armed boat / heli rider (sea79 arms them, police66 npc67 runs their fire)
//! saw the player 940-1150 m away (c85_3 log 'COMBAT gun Glock d 1142 m', 'los0 0/0') and never fired.
//!
//! RETAIL (SR2 tss01.lua, patch.vpp_pc, dumped by shoot86_probe job 10720):
//! - Tss01_boatN_table = 2 cops per speedboat (seat 0 driver + 1 passenger), Tss01_heliN_table = pilot + gunners.
//! - every one of them: inv_item_add("m16"), npc_unholster_best_weapon, npc_weapon_spread 2.0 (boats) / 1.5 (helis);
//!   set_cops_shooting_from_vehicles(true) (l.514) .. false at cleanup; vehicle_chase(GROUP_BOAT_n, LOCAL_PLAYER).
//! - player: character_set_damage_multiplier(LOCAL_PLAYER, SINGLE_PLAYER_DAMAGE_MULTIPLIER 0.5) (already a native here).
//! - yacht HIGH_SEAS_VEHICLE: set_max_hit_points 5000, turn_vulnerable after the first waypoint, damage_indicator_on
//!   'tss01_boat_health', on_vehicle_destroyed -> mission_end_failure('tss01_yacht_destroyed').
//! - weapons.xtbl m16: Trigger_Type burst, Refire_Delay 100 ms, Magazine 30, AI_Range_Max 200, Player_Damage 40,
//!   NPC_Spread_Max 6 / Min 0.7, Movement_Multiplier_Vehicle 2.0, Target_Movement_Multiplier_Vehicle 1.65,
//!   Muzzle_Effect muzz_md, Tracer_Effect gun_tracer, Tracer_Frequency 1, NPC_Fire_Sound M16_FIRE_NPC, Reload M16_RELOAD,
//!   NPC_Combat_Ready_MS 2000.
//! - difficulty_levels.xtbl Normal: Damage_Received_Mult 0.75, Vehicle_Damage_Received_Mult 0.8;
//!   gameplay_constants vehicle_small_arms_resistance 0.5.
//! GUESSED: burst length 3-5 rounds + 0.9-2.2 s between bursts (retail burst AI not decoded), only passengers fire
//! (drivers drive, as world70), hit model = police66 npc69 disk-vs-body, yacht = its car_pc bbox, yacht damage per
//! hull hit (40 x 0.5 x 0.8), the yacht is NOT destroyed by gunfire here (hp logged; retail failure not wired), flash look.
use glam::{Mat4, Vec3};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;

pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("STILWATER_SHOOT86").map_or(true, |v| v.trim() != "0"); // shoot86: default ON, =0 old
        log::info!("shoot86: {}", if on { "on" } else { "off" });
        on
    })
}

// retail weapons.xtbl m16 (VERIFIED dump 10720)
const M16_DMG: f32 = 40.0; // Player_Damage
const M16_RANGE: f32 = 200.0; // AI_Range_Max
const M16_MAG: u32 = 30;
const M16_REFIRE: f32 = 0.10; // Refire_Delay 100 ms
const M16_SMAX: f32 = 6.0;
const M16_SMIN: f32 = 0.7;
const M16_SHOOTER_VEH: f32 = 2.0; // NPC Movement_Multiplier_Vehicle
const M16_TARGET_VEH: f32 = 1.65; // Target_Movement_Multiplier_Vehicle
const READY_T: f32 = 2.0; // NPC_Combat_Ready_MS 2000
const LOCK_ON_T: f32 = 6.0; // ai Weapon_lock_on_time (police66 LOCK_ON_T)
const YACHT_HP: f32 = 5000.0; // tss01.lua HIGH_SEAS_VEHICLE_HIT_POINTS
const VEH_RECV: f32 = 0.8; // difficulty Normal Vehicle_Damage_Received_Mult
const SMALL_ARMS: f32 = 0.5; // gameplay_constants vehicle_small_arms_resistance
const YACHT_K: f32 = 0.08; // GUESSED: 10722 had 2450 hull hits per ride (16 hp each = yacht dead in 15 s); retail keeps the 5000 hp yacht alive
const YACHT_K86: f32 = 0.3; // yacht86f GUESSED: passive run 11060 = 633 hull hits in ~90 s -> x0.3 (4.8 hp/hit) leaves ~40 % of 5000 hp; a player who shoots back takes fewer
const CHEST: f32 = 1.25; // GUESSED chest above the seat point (the player stands on the aft deck)
const BODY_HW: f32 = 0.25; // police66 npc69 body half width (GUESSED)
const BODY_H: f32 = 1.8;

#[derive(Default)]
struct Gunner { fire_age: f32, aim: Vec3, seen: f32, next: f32, burst: u32, ammo: u32, reload: f32, shots: u32, hits: u32, hull: u32, veh: String }

struct Flash { pos: Vec3, dir: Vec3, age: f32, rot: f32, who: String }

/// aim86b: enemy tracer drawn here, riding the shooter's drawn muzzle (the boats move 15-20 m/s: a world-fixed streak start
/// hung 0.5-3 m behind the gun). len = muzzle -> impact.
struct Tracer86 { pos: Vec3, dir: Vec3, len: f32, age: f32, who: String }

#[derive(Default)]
struct St {
    gunners: HashMap<String, Gunner>,
    ride: Option<(Vec3, f32)>,
    ride_t: f32,
    rng: u64,
    flashes: Vec<Flash>,
    tracers: Vec<Tracer86>,
    yacht_hp: f32,
    yacht: Option<String>,
    log_t: f32,
    shots: u32,
    hits: u32,
    hull: u32,
    water: u32,
    dmg: f32,
    cue_ok: HashMap<String, bool>,
    tex: Option<Option<String>>,
    cam: Vec3,
    on_logged: bool,
}

thread_local! { static ST: RefCell<St> = RefCell::new(St { rng: 0x9e37_79b9_7f4a_7c15, ..Default::default() }); }
fn with<R>(f: impl FnOnce(&mut St) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }

impl St {
    fn rnd(&mut self) -> f32 { let mut r = self.rng; r ^= r << 13; r ^= r >> 7; r ^= r << 17; self.rng = r; (r % 100_000) as f32 / 100_000.0 }
    fn cue(&mut self, name: &str, engine: Vec3) -> bool {
        let ok = crate::sr2_sfx61::cue61(name, Some(g(engine))).is_some();
        if self.cue_ok.insert(name.to_string(), ok).is_none() { log::info!("shoot86: cue {name} -> {}", if ok { "plays" } else { "NOT FOUND / refused" }); }
        ok
    }
}

/// engine <-> game space (x mirrored).
fn g(e: Vec3) -> Vec3 { Vec3::new(-e.x, e.y, e.z) }

/// sr2_map (player rides a flow62 vehicle): the player's combat body = his seat on the deck (was left at the spawn).
pub(crate) fn ride86(feet: Vec3, yaw: f32) {
    if !on() { return; }
    crate::sr2_combat::place_player86(feet, yaw);
    with(|s| s.ride = Some((feet, yaw)));
}

/// police66 step67 / held67: this rider's gun is driven here (police66 must not fire it too).
pub(crate) fn owns(name: &str) -> bool { on() && with(|s| s.gunners.contains_key(name)) }

/// sea79-style: retail cleanup (set_cops_shooting_from_vehicles(false)) / mission over / cutscene -> nobody fires.
fn active(io: &crate::sr2_mission::Io, cutscene: bool) -> bool {
    !cutscene && !io.cutscene_running && io.ended.is_none() && io.player_veh.is_some() && !crate::sr2_combat::is_dead(crate::sr2_combat::PLAYER)
}

fn diff_recv() -> f32 { [0.45, 0.75, 1.1][(crate::sr2_player::tw70("difficulty", 1.0).round().max(0.0) as usize).min(2)] }

/// npc69 hit model: shot uniform inside a disk of radius r at the target -> body box hit?
fn ray_box(o: Vec3, d: Vec3, inv: Mat4, lo: Vec3, hi: Vec3, max_t: f32) -> Option<f32> {
    let lo_o = inv.transform_point3(o);
    let ld = inv.transform_vector3(d);
    let (mut t0, mut t1) = (0.0f32, max_t);
    for a in 0..3 {
        let (oa, da, l, h) = (lo_o[a], ld[a], lo[a], hi[a]);
        if da.abs() < 1e-6 { if oa < l || oa > h { return None; } continue; }
        let (mut ta, mut tb) = ((l - oa) / da, (h - oa) / da);
        if ta > tb { std::mem::swap(&mut ta, &mut tb); }
        t0 = t0.max(ta); t1 = t1.min(tb);
        if t0 > t1 { return None; }
    }
    Some(t0)
}

/// Per frame (sr2_map, after boatsnd85): pick the armed passengers of the chasing boats / helis and fire their m16 bursts.
pub(crate) fn frame86(io: Option<&crate::sr2_mission::Io>, cutscene: bool, dt: f32) {
    if !on() { return; }
    use crate::sr2_combat as c;
    with(|s| {
        if !s.on_logged { s.on_logged = true; log::info!("shoot86: ON (enemy boat / heli crews fire m16 bursts at the player's yacht; =0 old)"); }
        for f in s.flashes.iter_mut() { f.age += dt; }
        s.flashes.retain(|f| f.age < 0.06);
        for t in s.tracers.iter_mut() { t.age += dt; }
        s.tracers.retain(|t| t.age * TRACER_V < t.len + TRACER_L);
        let ride = s.ride.take();
        s.ride_t = if ride.is_some() { s.ride_t + dt } else { 0.0 };
        let Some(io) = io else { s.gunners.clear(); return };
        let Some((feet, _)) = ride.filter(|_| active(io, cutscene)) else { s.gunners.clear(); return };
        let pveh = io.player_veh.clone().unwrap_or_default();
        if s.yacht.as_deref() != Some(pveh.as_str()) { s.yacht = Some(pveh.clone()); s.yacht_hp = YACHT_HP; }
        let yv = io.vehicles.get(&pveh.to_ascii_lowercase()).or_else(|| io.vehicles.get(&pveh));
        let yinv = yv.map(|v| crate::sr2_flow62::xform62(v).inverse());
        let chest = feet + Vec3::Y * CHEST;
        // 1) gunners = passengers (not seat 0) of shown, live, chasing boats / helis
        let mut now: Vec<(String, String)> = Vec::new();
        for (vn, v) in io.vehicles.iter() {
            if !v.shown || v.destroyed || v.riders.iter().any(|r| r.starts_with('#')) { continue; }
            let k = v.kind.to_ascii_lowercase();
            if !(k.contains("boat") || k.contains("heli")) { continue; }
            if crate::sr2_sea79::fleeing86(vn) { continue; }
            for (i, r) in v.riders.iter().enumerate() {
                if r.starts_with('#') || !c::exists(r) || c::is_dead(r) { continue; }
                // crew86c: retail heli_4dr_police01_veh ProhibitedGunfireSeats = every seat but Extra 1 / Extra 2 (car_pc passenger_4 / _5,
                // the floor door seats, anim_police_4d 'ride left/right ready' POLI_RD_*): only the two door gunners fire. Boats: shooters
                // 'Everybody' but anim_boats has no AK 'drive' state -> the driver drives, the passenger fires.
                match crew86().then(|| seat_k86(r)).flatten() {
                    Some((k, heli)) => { if if heli { !(k == 4 || k == 5) } else { k == 0 } { continue; } }
                    None => { if i == 0 { continue; } }
                }
                now.push((r.clone(), vn.clone()));
            }
        }
        s.gunners.retain(|n, _| now.iter().any(|x| &x.0 == n));
        for (n, vn) in &now { s.gunners.entry(n.clone()).or_insert_with(|| Gunner { ammo: M16_MAG, next: 0.0, veh: vn.clone(), ..Default::default() }); }
        let engaged = now.iter().filter(|(n, _)| c::pos(n).is_some_and(|p| p.0.distance(chest) < M16_RANGE)).count();
        // gameplay_constants Attacker_advantage (police66 npc69): attackers minus the player's group (Carlos) -> min spread mult
        let adv = engaged.saturating_sub(1);
        let adv_mult = if adv >= 8 { 2.0 } else if adv >= 6 { 1.6 } else if adv >= 4 { 1.4 } else { 1.0 };
        let names: Vec<String> = now.iter().map(|x| x.0.clone()).collect();
        for n in names {
            let Some((p, _)) = c::pos(&n) else { continue };
            // seated gunners never take a combat Attack order (sea79 arms them; it would walk / melee the fighter)
            if let Some((c::Order::Attack(_), false)) = c::state66(&n) { c::go_idle(&n); }
            let hand = crate::sr2_police66::hand86(&n).filter(|h| h.distance(p) < 2.5);
            let m = hand.unwrap_or(p + Vec3::Y * 1.0 + (chest - p).with_y(0.0).normalize_or_zero() * 0.5);
            let to = chest - m;
            let dist = to.length();
            let (r1, r2, r3, r4) = (s.rnd(), s.rnd(), s.rnd(), s.rnd());
            let gu = s.gunners.get_mut(&n).unwrap();
            if crew86() { gu.aim = chest; } // crew86c: the ready stance tracks the yacht also out of m16 range
            if dist > M16_RANGE { gu.seen = 0.0; continue; }
            gu.seen += dt;
            gu.fire_age += dt;
            gu.aim = chest;
            if gu.reload > 0.0 { gu.reload -= dt; if gu.reload <= 0.0 { gu.ammo = M16_MAG; } continue; }
            gu.next -= dt;
            if gu.seen < READY_T || gu.next > 0.0 { continue; }
            if blocked86(&n) { gu.burst = 0; continue; } // crew86c: heli door gunner, target on the far side of the cabin
            if gu.burst == 0 { gu.burst = 3 + (r1 * 3.0) as u32; } // GUESSED burst 3-5 rounds
            // ---- one m16 round
            gu.burst -= 1;
            gu.fire_age = 0.0;
            gu.ammo = gu.ammo.saturating_sub(1);
            gu.shots += 1;
            let lock = ((gu.seen - READY_T) / LOCK_ON_T).clamp(0.0, 1.0);
            let base = M16_SMAX + (M16_SMIN * adv_mult - M16_SMAX) * lock;
            let spread = base * crate::sr2_police66::spread86(&n).unwrap_or(1.0).max(0.1) * M16_SHOOTER_VEH * M16_TARGET_VEH;
            let miss_r = (dist * spread.to_radians().tan()).max(1e-3);
            // uniform point in the miss disk around the chest (plane facing the shooter)
            let dirc = to / dist.max(1e-3);
            let side = Vec3::new(dirc.z, 0.0, -dirc.x).normalize_or_zero();
            let up = side.cross(dirc).normalize_or_zero();
            let (rr, aa) = (miss_r * r2.sqrt(), r3 * std::f32::consts::TAU);
            let (mut ox, mut oy) = (rr * aa.cos(), rr * aa.sin());
            let flesh = ox.abs() < BODY_HW && oy > -(BODY_H - 0.55) && oy < 0.55; // body box: head top 0.55 above the chest, feet 1.25 below
            if !flesh && aim86() {
                // aim86b: the hit / miss draw above is unchanged (same damage); a MISS is drawn as a near miss around the player
                // (0.5-6.5 m off the chest, keeps its direction in the disk) instead of anywhere in the 39 deg cone (c86_1: early
                // tracers went 25 m wide = 'shooting at the sky'). GUESSED: retail AI misses pass near the target.
                let r86 = 0.5 + (rr / miss_r).clamp(0.0, 1.0) * miss_r.min(6.0);
                let k = r86 / rr.max(1e-4);
                ox *= k; oy *= k;
                if ox.abs() < BODY_HW + 0.15 && oy > -(BODY_H - 0.55) - 0.1 && oy < 0.65 { ox = (BODY_HW + 0.15 + r1 * 0.3).copysign(if ox == 0.0 { 1.0 } else { ox }); }
            }
            let aim = chest + side * ox + up * oy;
            let dir = (aim - m).normalize_or_zero();
            let mut hull_t = match (yv, yinv) { (Some(_), Some(inv)) if !flesh => ray_box(m, dir, inv, Vec3::new(-3.3, -2.5, -12.1), Vec3::new(3.3, 5.3, 12.1), dist + 30.0), _ => None };
            // aim86b: the 5.3 m tall box top / sides above the deck are air (10801 plain run: sparks + grey smoke puffs floating
            // around the player). Hull hit only where the ray meets the box below the rail (deck + 1.0 m, GUESSED).
            if aim86() && let (Some(t), Some(inv)) = (hull_t, yinv) { let deck = inv.transform_point3(feet).y; if inv.transform_point3(m + dir * t).y > deck + 1.0 { hull_t = None; } }
            let gun_name = gu.veh.clone();
            let (hit, end_t) = if flesh { (crate::sr2_gun79::Hit79::Flesh, (aim - m).length()) } else if let Some(t) = hull_t { (crate::sr2_gun79::Hit79::Vehicle, t) } else { (crate::sr2_gun79::Hit79::Miss, dist + 40.0) };
            match hit {
                crate::sr2_gun79::Hit79::Flesh => { gu.hits += 1; }
                crate::sr2_gun79::Hit79::Vehicle => { gu.hull += 1; }
                _ => {}
            }
            let (gshots, ghits) = (gu.shots, gu.hits);
            if gu.ammo == 0 { gu.reload = 2.0; gu.burst = 0; gu.next = 0.0; } // GUESSED reload time
            else if gu.burst == 0 { gu.next = 0.9 + 1.3 * r4; } // GUESSED pause between bursts
            else { gu.next = M16_REFIRE; }
            let reload_now = gu.ammo == 0;
            // effects + damage
            s.shots += 1;
            s.cue("M16_FIRE_NPC", m);
            if reload_now { s.cue("M16_RELOAD", m); }
            crate::sr2_civ67::gunshot67(m);
            let rot = r1 * std::f32::consts::TAU;
            s.flashes.push(Flash { pos: m, dir, age: 0.0, rot, who: n.clone() });
            if aim86() { s.tracers.push(Tracer86 { pos: m, dir, len: end_t, age: 0.0, who: n.clone() }); }
            let water = matches!(hit, crate::sr2_gun79::Hit79::Miss) && crate::sr2_gun79::water_t79(m, dir, end_t).is_some();
            crate::sr2_gun79::bullet79(m, m, dir, end_t, hit, !aim86(), "", "", None); // aim86b: tracer drawn by cards86 (rides the muzzle)
            let mut what = "miss";
            match hit {
                crate::sr2_gun79::Hit79::Flesh => {
                    let dmg = M16_DMG * diff_recv();
                    let before = c::health(c::PLAYER).unwrap_or(0.0);
                    c::damage66(c::PLAYER, dmg, &n);
                    let after = c::health(c::PLAYER).unwrap_or(0.0);
                    s.dmg += before - after;
                    s.hits += 1;
                    crate::sr2_audio67::shot69(false, m, chest, aim, true);
                    what = "HIT player";
                }
                crate::sr2_gun79::Hit79::Vehicle => {
                    s.hull += 1;
                    let yn = s.yacht.clone().unwrap_or_default();
                    if let Some(hp) = crate::sr2_yacht86::hit(&yn, M16_DMG * SMALL_ARMS * VEH_RECV * YACHT_K86) { s.yacht_hp = hp; } // yacht86f: real yacht hp (HUD meter, failure at 0)
                    else { s.yacht_hp = (s.yacht_hp - M16_DMG * SMALL_ARMS * VEH_RECV * YACHT_K).max(1.0); } // GUESSED: retail failure at 0 not wired (log only)
                    what = "hull";
                }
                _ => { if water { s.water += 1; what = "water"; } }
            }
            log::info!("shoot86: {n} ({gun_name}) m16 d {dist:.1} spread {spread:.2} miss_r {miss_r:.2} -> {what} (shots {gshots} hits {ghits}) hand {} dy {:.2} player hp {:.0} yacht {:.0}", hand.is_some(), m.y - p.y, c::health(c::PLAYER).unwrap_or(-1.0), s.yacht_hp);
        }
        s.log_t += dt;
        if s.log_t > 5.0 {
            s.log_t = 0.0;
            let g: Vec<String> = s.gunners.iter().map(|(n, k)| format!("{n}@{}:{}/{}/{}", k.veh, k.hits, k.hull, k.shots)).collect();
            log::info!("shoot86: stat gunners {} engaged {engaged} shots {} player hits {} hull {} water {} player dmg {:.0} hp {:?} yacht {:.0}/{YACHT_HP} {g:?}", s.gunners.len(), s.shots, s.hits, s.hull, s.water, s.dmg, c::health(c::PLAYER), s.yacht_hp);
        }
    });
}

/// sr2_mission Sr2Npcs (after the SEAT70 seated pose): an owned gunner keeps the seated legs / pelvis, takes the retail rifle
/// ready stance (gml1_ak_rd, police66 clips) above the Spine and twists the spine to the player (retail gunners lean / turn
/// and fire out of the boat / heli; the exact retail in-vehicle shooting clips are not decoded -> GUESSED blend).
pub(crate) fn pose86(name: &str, rig: &sr_anim::Rig, local: Vec<(glam::Quat, Vec3)>, transform: &Mat4, mirror: bool) -> Vec<(glam::Quat, Vec3)> {
    if !on() { return local; }
    let Some((age, aim)) = with(|s| s.gunners.get(name).map(|g| (g.fire_age, g.aim))) else { return local };
    if aim == Vec3::ZERO { return local; }
    if crew86() && seat_k86(name).is_some() && let Some(sp) = rig.find("Spine") {
        // crew86c: crew_clip86 already posed the whole body with the retail in-vehicle AK clip -> only the residual aim + recoil
        let mut out = local;
        if seat_k86(name).is_some_and(|(_, heli)| heli) { align86(name, rig, &mut out); }
        if blocked86(name) { lhand_ik86(name, rig, &mut out); return out; } // crew86c: heli door gunner, target on the far side: ready pose, no twist through the cabin
        aim_fix86(name, rig, &mut out, sp, transform, mirror, aim);
        recoil86(name, rig, &mut out, age);
        lhand_ik86(name, rig, &mut out);
        return out;
    }
    let Some(stance) = crate::sr2_police66::clip86(rig, "gml1_ak_rd", age) else { return local };
    if stance.len() != local.len() { return local; }
    thread_local! { static UPPER: RefCell<Vec<bool>> = const { RefCell::new(Vec::new()) }; }
    let sp = rig.find("Spine");
    let Some(sp) = sp else { return local };
    let upper = UPPER.with(|u| {
        let mut u = u.borrow_mut();
        if u.len() != rig.bones.len() {
            *u = (0..rig.bones.len()).map(|b| { let mut c = Some(b); let mut n = 0; while let Some(i) = c { if i == sp { return true; } n += 1; if n > 64 { break; } c = rig.bones.get(i).and_then(|x| x.parent); } false }).collect();
        }
        u.clone()
    });
    let mut out = local;
    for (i, up) in upper.iter().enumerate() { if *up && i < out.len() { out[i].0 = stance[i].0; } }
    if aim86() { aim_fix86(name, rig, &mut out, sp, transform, mirror, aim); return out; }
    // twist the spine toward the target (model space, +Z forward; x mirrored when the peds are drawn mirrored)
    let mut d = transform.inverse().transform_vector3(aim - transform.w_axis.truncate());
    if mirror { d.x = -d.x; }
    if d.x * d.x + d.z * d.z > 1e-4 && let Some(par) = rig.bones[sp].parent {
        let delta = d.x.atan2(d.z).clamp(-2.4, 2.4);
        let gl = sr_anim::sr2_pose::global_from_local(rig, &out);
        let (_, pr, _) = gl[par].to_scale_rotation_translation();
        out[sp].0 = (pr.inverse() * glam::Quat::from_rotation_y(delta) * pr * out[sp].0).normalize();
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------
// crew86c (s86 round 3, user c86_2: "the cops in the boat are like laying down"). CAUSE: every boat / heli rider played the
// retail CAR seat loops (SEAT70 AUTO_Drv / AUTO_RideR / AUTO_RideL: head 0.28 m behind the pelvis, reclined car seat) and the
// boat passenger sat on a made-up seat behind the driver (flow62 skipped seat 1 on every vehicle while the player rides ->
// boat_speed01 'passenger_2' does not exist -> mirrored driver point 0.9 m back, low in the hull). shoot86 / aim86b then only bent
// the spine. RETAIL (VERIFIED, crew86c probe 10820: common.vpp_pc anim_boats.xtbl / anim_police_4d.xtbl, anims.vpp_pc clips):
// - boat_speed01_veh Character_Animation_Set anim_boats: 'drive' boat_drv, 'ride left' / 'ride right' boat_ridel,
//   AK group 'ride left ready forward/back/left/right' boat_ridel_ak_aim{frwd,bck,lft,rgt} (pelvis 0.62 m above the seat:
//   the gunner rises up braced in the boat, rifle shouldered), 'ride left reload' boat_ridel_ak_rload.
// - heli_4dr_police01_veh anim_police_4d: 'drive' poli_drv, 'ride right' poli_rider, 'ride left back' / 'ride right back'
//   poli_ridel_bck / poli_rider_bck, 'ride left ready left' / 'ride right ready right' poli_rd_ridel / poli_rd_rider (+ _fire,
//   _rload) = the door gunners on the floor seats (car_pc passenger_4 / passenger_5); ProhibitedGunfireSeats = all but Extra 1/2.
// GUESSED: seat index -> left/right clip side, 4-way yaw blend of the AK aim states, boat recoil kick (no boat AK fire clip in
// anim_boats), heli seats 6+ use poli_ride.
pub(crate) fn crew86() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| { let on = on() && std::env::var("STILWATER_CREW86").map_or(true, |v| v.trim() != "0"); log::info!("crew86c: {}", if on { "on (retail BOAT_* / POLI_* rider clips, braced AK gunners, real boat passenger seat)" } else { "off" }); on })
}

thread_local! {
    static SEATS86: RefCell<HashMap<String, (usize, bool)>> = RefCell::new(HashMap::new());
    static CENTRE86: RefCell<HashMap<String, Vec3>> = RefCell::new(HashMap::new());
    static BLOCKED86: RefCell<std::collections::HashSet<String>> = RefCell::new(Default::default());
    static CLIPS86: RefCell<HashMap<&'static str, Option<sr_anim::sr2_pose::Sr2Clip>>> = RefCell::new(HashMap::new());
    static VPP86: RefCell<Option<Option<sr_formats::sr2_vpp::Sr2Vpp>>> = const { RefCell::new(None) };
}

/// sr2_mission flow62 seat loop (// crew86c): enemy boats / helis keep their real seat 1 (only the player's own vehicle skips it).
pub(crate) fn keep_seat1_86(vn: &str, kind: &str, player_veh: Option<&str>) -> bool {
    if !crew86() || player_veh.is_some_and(|p| p.eq_ignore_ascii_case(vn)) { return false; }
    let k = kind.to_ascii_lowercase();
    k.contains("boat") || k.contains("heli")
}

/// sr2_mission flow62 seat loop (// crew86c): rider `r` sits in seat `k` of a vehicle of `kind` this frame.
pub(crate) fn seat_of86(r: &str, kind: &str, k: usize, centre: Vec3) {
    if !crew86() { return; }
    CENTRE86.with(|m| { m.borrow_mut().insert(r.to_string(), centre); });
    let l = kind.to_ascii_lowercase();
    let heli = if l.contains("heli") { true } else if l.contains("boat") && !l.contains("yacht") { false } else { SEATS86.with(|m| { m.borrow_mut().remove(r); }); return };
    SEATS86.with(|m| { m.borrow_mut().insert(r.to_string(), (k, heli)); });
}
fn seat_k86(r: &str) -> Option<(usize, bool)> { SEATS86.with(|m| m.borrow().get(r).copied()) }
fn blocked86(r: &str) -> bool { crew86() && BLOCKED86.with(|b| b.borrow().contains(r)) }

fn clip86(rig: &sr_anim::Rig, n: &'static str) -> bool {
    CLIPS86.with(|c| {
        let mut c = c.borrow_mut();
        if !c.contains_key(n) {
            let d = VPP86.with(|v| {
                let mut v = v.borrow_mut();
                let vpp = v.get_or_insert_with(|| sr_formats::sr2_vpp::find_sr2_install().and_then(|d| sr_formats::sr2_vpp::Sr2Vpp::open(d.join("anims.vpp_pc")).ok()));
                let vpp = vpp.as_ref()?;
                let f = format!("{n}.anim_pc");
                vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok())
            });
            let clip = d.and_then(|d| sr_anim::sr2_pose::Sr2Clip::parse(n, &d, rig).ok()).filter(|c| c.anim.ticks > 0);
            log::info!("crew86c: clip {n}: {}", clip.as_ref().map_or("NOT FOUND".into(), |c| format!("{:.2} s", c.duration())));
            c.insert(n, clip);
        }
        c.get(n).is_some_and(|x| x.is_some())
    })
}
fn sample86(rig: &sr_anim::Rig, n: &'static str, t: f32, wrap: bool) -> Option<Vec<(glam::Quat, Vec3)>> {
    if !clip86(rig, n) { return None; }
    CLIPS86.with(|c| { let c = c.borrow(); let c = c.get(n)?.as_ref()?; let d = c.duration().max(1e-3); Some(c.sample_local_trs(rig, if wrap { t % d } else { t.clamp(0.0, d - 1e-3) })) })
}
fn blend86(a: &[(glam::Quat, Vec3)], b: &[(glam::Quat, Vec3)], w: f32) -> Vec<(glam::Quat, Vec3)> {
    a.iter().zip(b).map(|(x, y)| { let q = if x.0.dot(y.0) < 0.0 { -y.0 } else { y.0 }; (x.0.slerp(q, w).normalize(), x.1.lerp(y.1, w)) }).collect()
}

/// sr2_mission SEAT70 (// crew86c): retail rider clip for a boat / heli seat (None = keep the SEAT70 car clip).
/// `xf` = the seat transform (engine), t = seat clock.
pub(crate) fn crew_clip86(name: &str, rig: &sr_anim::Rig, xf0: &Mat4, t: f32) -> Option<(Vec<(glam::Quat, Vec3)>, Mat4)> {
    if !crew86() { return None; }
    let (k, heli) = seat_k86(name)?;
    let mut xf1 = *xf0;
    let xf = xf0;
    let g = with(|s| s.gunners.get(name).map(|g| (g.aim, g.fire_age, g.reload)));
    let out = if heli {
        // door side from the seat itself (seat point vs heli centre in rig space): 'ride left ready left' = rig -x door (GUESSED mapping)
        let mir = crate::sr2_peds::mirror51();
        let inv = xf.inverse();
        let side = CENTRE86.with(|m| m.borrow().get(name).copied()).map(|c| { let mut o = inv.transform_point3(c); if mir { o.x = -o.x; } -o.x }).unwrap_or(if k == 4 { -1.0 } else { 1.0 });
        let left = side < 0.0;
        let (rd, fire, rl) = match k { 4 | 5 if left => ("POLI_RD_RideL", "POLI_RD_RideL_Fire", "POLI_RD_RideL_Rload"), 4 | 5 => ("POLI_RD_RideR", "POLI_RD_RideR_Fire", "POLI_RD_RideR_Rload"), _ => ("", "", "") };
        if !rd.is_empty() && let Some(c) = CENTRE86.with(|m| m.borrow().get(name).copied()) {
            // the floor seats (car_pc passenger_4 / _5 at the doors, 0.3 m under the bench seats) face OUT of the door: retail
            // 'change seat to floor left/right' (poli_ride*_bck_to_*) then 'ride left/right ready' = sitting in the door, legs
            // hanging out, rifle forward = outward (GUESSED: seat facing from the seat point vs heli centre; car_pc seat
            // orientations are not decoded).
            let p = xf0.w_axis.truncate();
            let o = (p - c).with_y(0.0).normalize_or_zero();
            if o != Vec3::ZERO {
                // GUESSED 0.3 m out onto the door sill (passenger_4/5 x 0.40 vs door plane ~0.70: the leaning torso cut the closed door)
                xf1 = Mat4::from_rotation_translation(glam::Quat::from_rotation_y(o.x.atan2(o.z)), p + o * 0.3);
                if let Some((aim, _, _)) = g.filter(|g| g.0 != Vec3::ZERO) {
                    // retail AI cannot fire through the cabin: the door gunner fires only at targets outside his door (GUESSED margin)
                    let d = (aim - p).normalize_or_zero();
                    let ok = d.dot(o) > 0.2;
                    BLOCKED86.with(|b| { let mut b = b.borrow_mut(); if ok { b.remove(name); } else { b.insert(name.to_string()); } });
                }
            }
        }
        if rd.is_empty() {
            let n = match k { 0 => "POLI_Drv", 1 => "POLI_RideR", 2 => "POLI_RideL_Bck", 3 => "POLI_RideR_Bck", _ => "POLI_Ride" };
            sample86(rig, n, t, true)?
        } else {
            match g {
                Some((_, _, r)) if r > 0.0 => sample86(rig, rl, 2.0 - r, false).or_else(|| sample86(rig, rd, t, true))?,
                Some((_, a, _)) if a < 0.13 => sample86(rig, fire, a, false).or_else(|| sample86(rig, rd, t, true))?,
                _ => sample86(rig, rd, t, true)?,
            }
        }
    } else if k == 0 {
        sample86(rig, "BOAT_Drv", t, true)?
    } else {
        match g {
            Some((aim, _, r)) if aim != Vec3::ZERO => {
                if r > 0.0 && let Some(l) = sample86(rig, "BOAT_RideL_AK_Rload", 2.0 - r, false) { l } else {
                    // 4-way blend of the retail 'ride left ready forward / right / back / left' states by the target yaw (rig space)
                    let mut tt = xf.inverse().transform_point3(aim);
                    if crate::sr2_peds::mirror51() { tt.x = -tt.x; }
                    let yaw = tt.x.atan2(tt.z).to_degrees(); // 0 = forward, +90 = rig +x (right), -90 = left
                    const D: [(&str, f32); 5] = [("BOAT_RideL_AK_AimBck", -180.0), ("BOAT_RideL_AK_AimLft", -90.0), ("BOAT_RideL_AK_AimFrwd", 0.0), ("BOAT_RideL_AK_AimRgt", 90.0), ("BOAT_RideL_AK_AimBck", 180.0)];
                    let i = D.windows(2).position(|w| yaw >= w[0].1 && yaw <= w[1].1).unwrap_or(2);
                    let w = ((yaw - D[i].1) / 90.0).clamp(0.0, 1.0);
                    let a = sample86(rig, D[i].0, 0.0, false)?;
                    let b = sample86(rig, D[i + 1].0, 0.0, false)?;
                    blend86(&a, &b, w)
                }
            }
            _ => sample86(rig, "BOAT_RideL", t, true)?,
        }
    };
    if out.len() != rig.bones.len() { return None; }
    log_seat86(name, k, heli, g.is_some());
    Some((out, xf1))
}

fn log_seat86(name: &str, k: usize, heli: bool, gun: bool) {
    thread_local! { static L: RefCell<std::collections::HashSet<String>> = RefCell::new(Default::default()); }
    if L.with(|l| l.borrow_mut().insert(format!("{name}/{gun}"))) { log::info!("crew86c: {name} {} seat {k} gunner {gun}", if heli { "heli" } else { "boat" }); }
}

/// crew86c: rifle onto the arms. The retail POLI_RD_* door-gunner clips hold the rifle with the left hand 0.4 m ahead of the right
/// (probe 10822), but the cs_ak47 prop on the R-HandProp tag pointed 40-90 deg off that line (10823 log) -> after the aim fix the
/// barrel pointed at the yacht but the left hand was off the gun. Rotate the R-HandProp bone (prop only) so the barrel runs from the
/// right hand along the right->left hand line; the aim fix then turns the chest, so both hands stay on the rifle.
fn align86(name: &str, rig: &sr_anim::Rig, out: &mut [(glam::Quat, Vec3)]) {
    let (Some(rh), Some(lh), Some(rp)) = (rig.find("R-Hand"), rig.find("L-Hand"), rig.find("R-HandProp")) else { return };
    let gl = sr_anim::sr2_pose::global_from_local(rig, out);
    let Some(h) = crate::sr2_gun70::hand_pal71(name, rig, &gl, false, gun86()) else { return };
    let b = h.transform_vector3(Vec3::Z).normalize_or_zero();
    let line = gl[lh].w_axis.truncate() - gl[rh].w_axis.truncate();
    if line.length() < 0.2 || b == Vec3::ZERO { return; }
    // the barrel points away from the body: RD_RideR holds the rifle with the right hand in front (left-shouldered) -> flip
    let chest = rig.find("Spine1").map_or(Vec3::ZERO, |c| gl[c].w_axis.truncate());
    let mid = (gl[lh].w_axis.truncate() + gl[rh].w_axis.truncate()) * 0.5;
    let line = if line.dot(mid - chest) < 0.0 { -line } else { line };
    let want = line.normalize();
    let ang = b.angle_between(want).to_degrees();
    if !(2.0..120.0).contains(&ang) { return; }
    let Some(par) = rig.bones.get(rp).and_then(|x| x.parent) else { return };
    let (_, pr, _) = gl[par].to_scale_rotation_translation();
    let q = (pr.inverse() * glam::Quat::from_rotation_arc(b, want) * pr * out[rp].0).normalize();
    if q.is_finite() { out[rp].0 = q; }
    thread_local! { static T: RefCell<HashMap<String, std::time::Instant>> = RefCell::new(HashMap::new()); }
    let due = T.with(|m| { let mut m = m.borrow_mut(); let now = std::time::Instant::now(); match m.get(name) { Some(x) if now.duration_since(*x).as_secs_f32() < 4.0 => false, _ => { m.insert(name.to_string(), now); true } } });
    if due { log::info!("crew86c: {name} rifle -> arms line {ang:.1} deg"); }
}

/// crew86c: left-arm two-bone IK onto the rifle forend (midway grip -> muzzle of the drawn prop). The aim fix / recoil turn the
/// chest so the right hand + prop follow; the retail clips' left hand only matches the prop when the prop sits as authored
/// (heli door gunners firing steeply down had the left hand off the gun, 10825). Rig model space; elbow keeps its bend plane.
fn lhand_ik86(name: &str, rig: &sr_anim::Rig, out: &mut [(glam::Quat, Vec3)]) {
    use glam::Quat;
    thread_local! { static ARM: RefCell<Option<Option<(usize, usize, usize)>>> = const { RefCell::new(None) }; }
    let arm = ARM.with(|a| *a.borrow_mut().get_or_insert_with(|| {
        let hand = rig.find("L-Hand")?;
        let by = |k: &str| rig.bones.iter().position(|b| { let n = b.name.to_ascii_lowercase(); n.starts_with("l-") && n.contains(k) && !n.contains("twist") });
        // finish86d: SR2 pc.rig arm = L-Clavicle > L-UpperArmTwist1 (shoulder) > .. > L-ForeTwist (elbow) > L-ForeTwist1 > L-Hand
        // (rag23 / polish56 / bike.rs chain). The old name search found no 'forearm' / non-twist 'upperarm' bone and fell back to the
        // hand's parents = ForeTwist1 / ForeTwist (both on the forearm, 10880 log) -> the 'IK' bent the forearm in the middle.
        let fore = rig.find("L-ForeTwist").or_else(|| by("forearm")).or_else(|| rig.bones[hand].parent)?;
        let upper = rig.find("L-UpperArmTwist1").or_else(|| by("upperarm")).or_else(|| rig.bones[fore].parent)?;
        log::info!("crew86c: left arm IK bones {} / {} / {}", rig.bones[upper].name, rig.bones[fore].name, rig.bones[hand].name);
        Some((upper, fore, hand))
    }));
    let Some((up, fo, ha)) = arm else { return };
    let gl = sr_anim::sr2_pose::global_from_local(rig, out);
    let Some(h) = crate::sr2_gun70::hand_pal71(name, rig, &gl, false, gun86()) else { return };
    // finish86d: target from the RIGHT WRIST (R-Hand bone) toward the drawn muzzle (GUESSED 0.42 = forend; the wrist line runs ~5 cm
    // under the barrel axis = where the left wrist sits under the forend). Was prop origin -> muzzle midpoint (prop origin is not the grip).
    let grip = rig.find("R-Hand").map_or(h.w_axis.truncate(), |r| gl[r].w_axis.truncate());
    let t = grip + (h.transform_point3(mz86()) - grip) * 0.42;
    let (a, b, c) = (gl[up].w_axis.truncate(), gl[fo].w_axis.truncate(), gl[ha].w_axis.truncate());
    let before = c.distance(t);
    if c.distance(t) < 0.03 { return; }
    let (l1, l2) = (a.distance(b), b.distance(c));
    if l1 < 0.05 || l2 < 0.05 { return; }
    let d = a.distance(t).clamp(0.05, l1 + l2 - 1e-3);
    let mut n = (b - a).cross(c - b);
    if n.length_squared() < 1e-8 { n = (b - a).cross(Vec3::Y); }
    let n = n.normalize_or_zero();
    if n == Vec3::ZERO { return; }
    let interior = |b: Vec3, c: Vec3| (a - b).normalize_or_zero().angle_between((c - b).normalize_or_zero());
    let want = ((l1 * l1 + l2 * l2 - d * d) / (2.0 * l1 * l2)).clamp(-1.0, 1.0).acos();
    let delta = want - interior(b, c);
    // 1) elbow: rotate the forearm about the bend axis (sign picked by the result)
    let r1 = [Quat::from_axis_angle(n, delta), Quat::from_axis_angle(n, -delta)].into_iter()
        .min_by(|p, q| (interior(b, b + *p * (c - b)) - want).abs().total_cmp(&(interior(b, b + *q * (c - b)) - want).abs())).unwrap_or(Quat::IDENTITY);
    let set = |out: &mut [(Quat, Vec3)], gl: &[Mat4], bone: usize, r: Quat| {
        let Some(par) = rig.bones[bone].parent else { return };
        let (_, pr, _) = gl[par].to_scale_rotation_translation();
        let q = (pr.inverse() * r * pr * out[bone].0).normalize();
        if q.is_finite() { out[bone].0 = q; }
    };
    set(out, &gl, fo, r1);
    // 2) shoulder: swing the whole arm so the hand lands on the forend
    let gl = sr_anim::sr2_pose::global_from_local(rig, out);
    let c2 = gl[ha].w_axis.truncate();
    let r2 = Quat::from_rotation_arc((c2 - a).normalize_or_zero(), (t - a).normalize_or_zero());
    set(out, &gl, up, r2);
    // finish86d: evidence (per gunner every 4 s): left wrist -> forend target before / after
    let after = sr_anim::sr2_pose::global_from_local(rig, out)[ha].w_axis.truncate().distance(t);
    thread_local! { static T: RefCell<HashMap<String, std::time::Instant>> = RefCell::new(HashMap::new()); }
    let due = T.with(|m| { let mut m = m.borrow_mut(); let now = std::time::Instant::now(); match m.get(name) { Some(x) if now.duration_since(*x).as_secs_f32() < 4.0 => false, _ => { m.insert(name.to_string(), now); true } } });
    if due { log::info!("finish86d: {name} left wrist -> forend {before:.3} m -> {after:.3} m (reach {:.2})", l1 + l2); }
}

/// crew86c: boat gunner recoil (anim_boats has no AK fire state; GUESSED 4 deg muzzle climb decaying in ~60 ms, on the chest).
fn recoil86(name: &str, rig: &sr_anim::Rig, out: &mut [(glam::Quat, Vec3)], age: f32) {
    if seat_k86(name).is_some_and(|(_, heli)| heli) || age > 0.3 { return; }
    let Some(c) = rig.find("Spine1") else { return };
    let gl = sr_anim::sr2_pose::global_from_local(rig, out);
    let Some(h) = crate::sr2_gun70::hand_pal71(name, rig, &gl, false, gun86()) else { return };
    let b = h.transform_vector3(Vec3::Z).normalize_or_zero();
    let axis = b.cross(Vec3::Y).normalize_or_zero();
    let Some(par) = rig.bones.get(c).and_then(|x| x.parent) else { return };
    if axis == Vec3::ZERO { return; }
    let ang = 4.0f32.to_radians() * (-age / 0.06).exp();
    let (_, pr, _) = gl[par].to_scale_rotation_translation();
    let q = (pr.inverse() * glam::Quat::from_axis_angle(axis, ang) * pr * out[c].0).normalize();
    if q.is_finite() { out[c].0 = q; }
}

/// crew86c: the prop the tss01 m16 crews hold. Retail weapons.xtbl m16 = Animation_Group 'AK' (no own cs_ mesh; the player path
/// sr2_gun70 maps m16 -> cs_ak47 too) -> cs_ak47 with the AK in-vehicle clips; =0 / CREW86=0 keeps the cs_shotgun stand-in.
pub(crate) fn gun86() -> &'static str { if crew86() { "cs_ak47" } else { "cs_shotgun" } }
static MUZZLE86: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);
/// npc67 load thread: muzzle = the front-most vertex of the prop mesh (lod 0, prop space; aim86b measured cs_shotgun the same way).
pub(crate) fn measure_muzzle86(m: &str, b: &crate::sr2_peds::CpuBody) {
    let mut best: Option<Vec3> = None;
    for p in b.lods.first().into_iter().flatten() { for v in &p.verts { let q = Vec3::from(v.position); if best.is_none_or(|b| q.z > b.z) { best = Some(q); } } }
    log::info!("crew86c: {m} muzzle (front-most vertex) {best:?}");
    if let (Ok(mut g), Some(b)) = (MUZZLE86.lock(), best) { *g = Some(Vec3::new(0.0, b.y, b.z)); }
}
pub(crate) fn muzzle86(_m: &str) -> Vec3 { MUZZLE86.lock().ok().and_then(|g| *g).unwrap_or(Vec3::new(0.0, 0.05, 0.62)) }
fn mz86() -> Vec3 { if crew86() { muzzle86("cs_ak47") } else { MZ86 } }

/// aim86b QA only: STILWATER_AIM86_QA_CAM=1 - side view of the nearest firing gunner (eye 3.5 m beside the gun, looking along
/// the muzzle -> player line) so the rifle direction can be checked in a shot. Unset = nothing.
pub(crate) fn qa_cam86() -> Option<(Vec3, Vec3)> {
    static Q: OnceLock<u8> = OnceLock::new();
    let mode = *Q.get_or_init(|| std::env::var("STILWATER_AIM86_QA_CAM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    if !on() || mode == 0 { return None; } // 1 = nearest gunner, 2 = heli gunners only
    thread_local! { static PICK: RefCell<(String, f32)> = RefCell::new((String::new(), 0.0)); }
    let now = with(|s| s.ride_t);
    let cands: Vec<(String, Vec3, Vec3)> = with(|s| s.gunners.iter().filter(|(_, g)| g.aim != Vec3::ZERO && g.shots > 0 && (mode < 2 || g.veh.to_ascii_lowercase().contains("heli"))).filter_map(|(n, g)| crate::sr2_police66::hand86(n).map(|h| (n.clone(), h, g.aim))).collect());
    let keep = PICK.with(|p| { let p = p.borrow(); (now - p.1 < 4.0 && now >= p.1).then(|| p.0.clone()) });
    let pick = keep.and_then(|k| cands.iter().find(|c| c.0 == k).cloned()).or_else(|| {
        let c = cands.iter().filter(|c| c.1.distance(c.2) < if mode >= 2 { 250.0 } else { 90.0 }).min_by(|a, b| a.1.distance(a.2).total_cmp(&b.1.distance(b.2))).cloned()?;
        PICK.with(|p| *p.borrow_mut() = (c.0.clone(), now));
        Some(c)
    })?;
    if mode == 3 && let Some(c) = CENTRE86.with(|m| m.borrow().get(&pick.0).copied()) {
        // crew86c QA: outside the gunner's door, 4 m out + 1 m up, looking back at him
        let out = (pick.1 - c).with_y(0.0).normalize_or_zero();
        return Some((pick.1 + out * 4.0 + Vec3::Y * 1.0, pick.1 - Vec3::Y * 0.3));
    }
    let to = (pick.2 - pick.1).normalize_or_zero();
    let side = to.cross(Vec3::Y).normalize_or_zero();
    let back = if mode == 2 { 2.0 } else { 0.0 }; // heli: also a bit behind the gunner (rotor / fuselage)
    Some((pick.1 + side * 3.5 + Vec3::Y * 0.6 + to * (1.0 - back), pick.1 + to * 1.2))
}

/// aim86b: STILWATER_AIM86 (default ON, =0 = shoot86 yaw-only twist + round flash cards).
pub(crate) fn aim86() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_AIM86").map_or(true, |v| v.trim() != "0"); log::info!("aim86b: {}", if on { "on (measured barrel aim + retail muzz_orient flash)" } else { "off" }); on })
}

/// cs_shotgun muzzle in prop mesh space (VERIFIED vertex max z of _engine_scratch/s72/combat72/cs_shotgun.g_cmesh_pc; police66 Weap67::hand uses it too).
const TRACER_V: f32 = 320.0; // as gun79 (GUESSED retail gun_tracer speed)
const TRACER_L: f32 = 7.0;
const MZ86: Vec3 = Vec3::new(0.0, 0.055, 0.416); // cs_shotgun mesh barrel tip (combat72 mesh dump, max z)

/// aim86b (user c86_1: "the gunners point their guns up at the sky"). CAUSE: the gml1_ak_rd upper body is a standing clip; copied
/// over the seated SEAT70 pelvis (reclined in the seat, + the boat's pitch / roll in n.transform) and only YAW-twisted on the
/// assumption that the clip's rifle points along model +Z, the barrel ended up raised ~45-70 deg. FIX: measure where the drawn
/// rifle really points (sr2_gun70::hand_pal71 = the same r-hand tag / grip72 frame the prop is drawn with, barrel = item +Z,
/// combat72 VERIFIED retail item frames) in rig model space and rotate Spine then Spine1 (chest) by the shortest arc from the
/// barrel direction to (target - muzzle): yaw AND pitch, any seat / boat tilt / mirror included. 4 passes (the muzzle moves
/// when the chest turns). Limits GUESSED: no more than 75 deg of pitch correction in total.
fn aim_fix86(name: &str, rig: &sr_anim::Rig, out: &mut [(glam::Quat, Vec3)], sp: usize, transform: &Mat4, mirror: bool, aim: Vec3) {
    use glam::Quat;
    let mut t = transform.inverse().transform_point3(aim);
    if mirror { t.x = -t.x; }
    let chest = rig.find("Spine1").filter(|&c| c != sp);
    let mut first_err = -1.0f32;
    let mut err = 0.0f32;
    for pass in 0..4 {
        let gl = sr_anim::sr2_pose::global_from_local(rig, out);
        let Some(h) = crate::sr2_gun70::hand_pal71(name, rig, &gl, false, gun86()) else { return };
        let mz = h.transform_point3(mz86());
        let cur = h.transform_vector3(Vec3::Z).normalize_or_zero();
        let want = (t - mz).normalize_or_zero();
        if cur == Vec3::ZERO || want == Vec3::ZERO { return; }
        err = cur.angle_between(want).to_degrees();
        if pass == 0 { first_err = err; }
        if err < 0.3 { break; }
        // pass 0 = half on the lower spine, then the chest finishes (a single bone bends the trunk unnaturally)
        let (bone, k) = match (pass, chest) { (0, Some(_)) => (sp, 0.5), (_, Some(c)) => (c, 1.0), _ => (sp, 1.0) };
        let Some(par) = rig.bones.get(bone).and_then(|b| b.parent) else { return };
        let (_, pr, _) = gl[par].to_scale_rotation_translation();
        let r = Quat::IDENTITY.slerp(Quat::from_rotation_arc(cur, want), k);
        let q = (pr.inverse() * r * pr * out[bone].0).normalize();
        if !q.is_finite() { return; }
        out[bone].0 = q;
    }
    log86(name, first_err, err, t);
}

/// aim86b: per gunner every 4 s: barrel error before / after the fix (deg) + target in rig space.
fn log86(name: &str, before: f32, after: f32, t: Vec3) {
    thread_local! { static T: RefCell<HashMap<String, std::time::Instant>> = RefCell::new(HashMap::new()); }
    let due = T.with(|m| { let mut m = m.borrow_mut(); let now = std::time::Instant::now(); match m.get(name) { Some(x) if now.duration_since(*x).as_secs_f32() < 4.0 => false, _ => { m.insert(name.to_string(), now); true } } });
    if due { log::info!("aim86b: {name} barrel error {before:.1} deg -> {after:.1} deg, target (rig) {t:.2}"); }
}

/// sr2_marker66: enemy muzzle flashes (retail m16 Muzzle_Effect muzz_md bitmap when it loads; look numbers GUESSED).
pub(crate) fn cards86(renderer: &mut sr_render::Renderer, eye: Vec3) -> Vec<sr_render::ParticleCard> {
    if !on() { return Vec::new(); }
    let need = with(|s| { s.cam = eye; s.tex.is_none() && !s.flashes.is_empty() });
    if need {
        let mut got = None;
        let bs = effect_bitmaps("muzz_md");
        for b in &bs { if crate::sr2_assets::ensure_gpu(renderer, b, &["muzz_md"]).is_some() { got = Some(crate::sr2_assets::key(b)); break; } }
        log::info!("shoot86: effect muzz_md bitmaps {bs:?} -> {got:?}");
        with(|s| s.tex = Some(got));
    }
    with(|s| {
        let tex = s.tex.clone().flatten();
        let mut out = Vec::new();
        if aim86() {
            for t in &s.tracers {
                let m = crate::sr2_police66::hand86(&t.who).filter(|h| h.distance(t.pos) < 4.0).unwrap_or(t.pos);
                let head = t.age * TRACER_V;
                let (a, b) = ((head - TRACER_L).clamp(0.0, t.len), head.clamp(0.0, t.len));
                if b - a < 0.05 { continue; }
                let mid = m + t.dir * (a + b) * 0.5;
                let d = (mid - eye).length();
                out.push(sr_render::ParticleCard { pos: m + t.dir * a, axis: t.dir * (b - a), size: 0.02 + d * 0.0016, colour: [2.6, 2.2, 1.4, 0.95], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() });
            }
        }
        for f in &s.flashes {
            let fpos = if aim86() { crate::sr2_police66::hand86(&f.who).filter(|h| h.distance(f.pos) < 4.0).unwrap_or(f.pos) } else { f.pos };
            let f = &Flash { pos: fpos, dir: f.dir, age: f.age, rot: f.rot, who: String::new() };
            let d = (f.pos - eye).length();
            if aim86() {
                // aim86b: retail m16 Muzzle_Effect muzz_md = muzz_orient.tga flame card (as the player's gun76 flash, VERIFIED gun77
                // 'flash at the barrel'), short additive, no soft round glow (c86_1 user: round puffs / discs around the boats).
                let k = 1.0 - (f.age / 0.06).clamp(0.0, 1.0) * 0.6;
                let size = 0.16 + d * 0.0016; // GUESSED: player flash 0.16 at ~1 m; grows a little so a 40 m flash is still a few px
                if let Some(t) = tex.as_ref() {
                    out.push(sr_render::ParticleCard { pos: f.pos + f.dir * size * 0.4, axis: Vec3::ZERO, size, rotation: f.rot, colour: [2.2 * k, 1.8 * k, 1.4 * k, 1.0], texture: Some(t.clone()), additive: true, soft: false, uv: [0., 0., 1., 1.], ..Default::default() });
                } else {
                    out.push(sr_render::ParticleCard { pos: f.pos, axis: f.dir * size * 2.5, size: size * 0.25, colour: [2.5 * k, 1.8 * k, 0.8 * k, 1.0], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() });
                }
                continue;
            }
            let k = 1.0 - (f.age / 0.06).clamp(0.0, 1.0) * 0.5;
            // GUESSED: rifle flash ~0.25 m core, a little larger far away so it still reads at 30-60 m (10722: 0.28 + d*0.004 = 1.5 m blob)
            let size = 0.10 + d * 0.0022;
            let _ = &tex; // muzz_md names muzz_orient.tga (an oriented side-view card) - a billboard of it was a round blob (10722)
            out.push(sr_render::ParticleCard { pos: f.pos + f.dir * size * 0.5, axis: Vec3::ZERO, size, rotation: f.rot, colour: [5.0 * k, 3.4 * k, 1.4 * k, 1.0], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() });
            // forward flame tongue
            out.push(sr_render::ParticleCard { pos: f.pos, axis: f.dir * size * 3.0, size: size * 0.4, colour: [4.0 * k, 2.4 * k, 0.8 * k, 1.0], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() });
        }
        out
    })
}

/// bitmaps named inside a retail effect file (effect_pc + g_effect_pc in meshes.vpp_pc), as sr2_gun70::effect_bitmaps76.
fn effect_bitmaps(stem: &str) -> Vec<String> {
    let mut out = Vec::new();
    for ext in ["effect_pc", "g_effect_pc"] {
        let Some(d) = crate::sr2_assets::mesh_file(&format!("{stem}.{ext}")) else { continue };
        let mut cur = Vec::new();
        for &b in d.iter().chain(std::iter::once(&0u8)) {
            if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
            if cur.len() >= 5 {
                let s = String::from_utf8_lossy(&cur).to_string();
                let l = s.to_ascii_lowercase();
                if (l.ends_with(".tga") || l.ends_with(".dds")) && !out.contains(&s) { out.push(s); }
            }
            cur.clear();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// crew86c probe: retail boat / heli rider anim sets + clip heights (pelvis / head / r-hand at t=0 and mid, model space).
    #[test]
    #[ignore]
    fn crew86_probe() {
        let Some(i) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("crew86p: no SR2 install"); return };
        let out = std::path::Path::new("../../../_engine_scratch/s86/crew86c");
        let _ = std::fs::create_dir_all(out);
        for n in ["anim_boats.xtbl", "anim_boats_sped1.xtbl", "anim_boats_craft.xtbl", "anim_police_4d.xtbl", "anim_helifighter.xtbl", "heli_standard_2.xtbl", "npc_boat_cop_pre.xtbl", "anim_vehicles.xtbl", "anim_auto.xtbl"] {
            if let Some(b) = i.read(n) { println!("crew86p dump {n} {} bytes", b.len()); let _ = std::fs::write(out.join(n), &b); } else { println!("crew86p missing {n}"); }
        }
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("crew86p: no rig"); return };
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { return };
        let Ok(vpp) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) else { println!("crew86p no anims vpp"); return };
        let bones = ["Pelvis", "Head", "R-Hand", "L-Hand", "R-HandProp", "L-Foot", "R-Foot"];
        let idx: Vec<Option<usize>> = bones.iter().map(|b| rig.find(b)).collect();
        println!("crew86p bones {:?}", idx);
        for n in ["POLI_Drv", "POLI_Ride", "POLI_RideR", "POLI_RideL", "POLI_RideL_Bck", "POLI_RideR_Bck", "POLI_RD_RideL", "POLI_RD_RideR", "POLI_RD_RideL_Fire", "POLI_RD_RideR_Rload", "AUTO_Drv", "AUTO_RideR", "AUTO_RideL", "BOAT_Drv", "BOAT_RideL", "BOAT_RideLBck", "BOAT_Ride_BM", "BOAT_RideL_AK_AimFrwd", "BOAT_RideL_AK_AimLft", "BOAT_RideL_AK_AimRgt", "BOAT_RideL_AK_AimBck", "BOAT_RideL_AK_Rload",
                  "BOAT_RideR_AK_AimFrwd", "BOAT_RideR_AK_AimLft", "BOAT_RideR_AK_AimRgt", "BOAT_RideR_AK_AimBck", "BOAT_RideLBck_AK_AimFrwd", "BOAT_RideLBck_AK_AimLft", "BOAT_RideLBck_AK_AimRgt", "BOAT_RideLBck_AK_AimBck",
                  "GML1_Heli_AK_RD_A", "GML1_Heli_AK_RD_B", "GML1_Heli_AK_Fire_A", "GML1_Heli_AK_Fire_B", "GML1_Heli_AK_Rload_A", "AUTO_RideR_AK_Aim_Frwd", "AUTO_RideR_AK_Fire_Frwd", "gml1_ak_rd", "BOAT_Drv_BM_Thrw_Lft", "BOAT_Ride_BM_Thrw_Lft"] {
            let f = format!("{n}.anim_pc");
            let d = vpp.find(&f).or_else(|| vpp.find(&f.to_ascii_lowercase())).and_then(|e| vpp.read(e).ok());
            let Some(d) = d else { println!("crew86p clip {n}: NOT FOUND"); continue };
            let Ok(c) = sr_anim::sr2_pose::Sr2Clip::parse(n, &d, &rig) else { println!("crew86p clip {n}: parse fail"); continue };
            for t in [0.0, c.duration() * 0.5] {
                let l = c.sample_local_trs(&rig, t);
                let gl = sr_anim::sr2_pose::global_from_local(&rig, &l);
                let ps: Vec<String> = idx.iter().zip(bones).map(|(i, b)| i.map_or(format!("{b}=-"), |i| { let m = gl[i]; let z = m.transform_vector3(glam::Vec3::Z); format!("{b}=({:.2},{:.2},{:.2})fz({:.2},{:.2},{:.2})", m.w_axis.x, m.w_axis.y, m.w_axis.z, z.x, z.y, z.z) })).collect();
                println!("crew86p clip {n} dur {:.2} t {t:.2}: {}", c.duration(), ps.join(" "));
            }
        }
    }

    /// shoot86 probe: dump retail SR2 tss01.lua + the weapon / vehicle / difficulty tables the boat chase uses.
    #[test]
    #[ignore]
    fn shoot86_probe() {
        let Some(i) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("shoot86p: no SR2 install"); return };
        let out = std::path::Path::new("../../../_engine_scratch/s86/shoot86");
        let _ = std::fs::create_dir_all(out);
        let mut names: Vec<String> = Vec::new();
        for v in &i.vpps {
            for e in &v.entries {
                let n = e.name.to_ascii_lowercase();
                if n.ends_with(".xtbl") || n.ends_with(".lua") { names.push(e.name.clone()); }
            }
        }
        names.sort(); names.dedup();
        let _ = std::fs::write(out.join("names.txt"), names.join("\n"));
        let want = |n: &str| {
            let l = n.to_ascii_lowercase();
            l == "tss01.lua" || l == "mission_globals.lua" || l == "ug_lib.lua" || l.contains("weapon") || l.contains("difficult") || l.contains("gameplay_constants")
                || l.contains("boat_speed01") || l.contains("heli_4dr_police01") || l.contains("boat_yacht02") || l.starts_with("ai_") || l.contains("npc_attack")
                || l.contains("spawn_info") || l.contains("vehicle_combat") || l.contains("effects.xtbl") || l.contains("tracer") || l.contains("muzzle") || l.contains("impact")
        };
        for n in names.iter().filter(|n| want(n)) {
            if let Some(b) = i.read(n) { println!("shoot86p dump {n} {} bytes", b.len()); let _ = std::fs::write(out.join(n), &b); }
        }
    }
}

/// aim86b QA only: STILWATER_AIM86_TINT=1 paints every particle card of one sr2_marker66 source in one flat colour
/// (0 esc67 light bars blue, 1 police66 red, 2 shoot86 yellow, 3 gun70/gun79 cyan, 4 carfx73 magenta, 5 smoke80 green,
/// 6 sea79 wake/spray orange, 7 wreck80 purple) to find which source draws the grey discs around the enemy boats.
pub(crate) fn tint86(cards: &mut [sr_render::ParticleCard], src: usize) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_AIM86_TINT").is_ok_and(|v| v.trim() == "1")) { return; }
    const C: [[f32; 3]; 8] = [[0.1, 0.2, 1.0], [1.0, 0.05, 0.05], [1.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.5, 0.0], [0.5, 0.0, 1.0]];
    let c = C[src % 8];
    for k in cards.iter_mut() { k.colour = [c[0], c[1], c[2], k.colour[3].max(0.7)]; k.lit = false; k.additive = false; k.texture = None; }
}
