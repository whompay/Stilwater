// SPDX-License-Identifier: Apache-2.0
//! npc102 (session 102): SR2 NPC gunfight hit reactions + death hand-off like retail.
//! USER s102: "shooting is still not good, especially the animations on the NPCs when they're dying & shooting".
//! STILWATER_NPC102 (default ON, =0 = old behaviour).
//!
//! RETAIL (VERIFIED, retail xtbl dumps _engine_scratch/s65/npc65/x + s65/fight65/x):
//! - bullet flinch = the WEAPON GROUP action 'flinch front / back / left / right' (anim_actions: Blocking Anim):
//!   GML1.xtbl Pistol gml1_ps_rd_flnch_{frn,bck,lft,rgt}, AK gml1_ak_rd_flnch_*, (Shot Gun group has none - AK used, GUESSED);
//!   CML1.xtbl (npc_cop Anim_Set) Pistol cml1_ps_rd_flnch_*, Rifle 'flinch bullet *' cml1_ak_rd_flnch_*. The clips start / end in
//!   the weapon ready stance (gun stays up). OURS before: every gun hit = the MELEE flinch gml1_mc_rd_flnch_frn (fists stance, always
//!   'front') through sr2_combat, the police66 gun stance switched off for its length (pop out + pop back in).
//! - death = anim_reactions.xtbl 'ragdoll front / back / left / right' (no death clip for gunfire; 'fall dead' state gml1_fl_dead /
//!   POL1 gml1_fl_slm is the lying pose); push = weapons.xtbl Ragdoll_Force_Shoot (rag91). OURS before: 0.12 s of the melee fall
//!   clip gml1_fl_bk, ragdoll built from THAT clip pose (not the gun stance on screen) -> pop at the moment of death.
//! - weapon drop: weapons.xtbl pickup_info 'looted off a dead body, or otherwise picked up off the ground' (combat71 DROP71 / loot77).
//! NOW: armed police66 gunmen flinch with their weapon-group clip by hit side (stance blended in / out, upper body only while moving),
//! no firing during it (retail Blocking Anim); a gunfire death hands the LAST RENDERED pose + transform to the ragdoll at once.
//! GUESSED: side naming ('flinch left' = hit from the character's left), blend times, upper-body mask while moving, shotgun -> AK flinch.
use glam::{Mat4, Quat, Vec3};
use sr_anim::sr2_pose::Sr2Clip;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_NPC102").map_or(true, |v| v.trim() != "0");
        log::info!("npc102: gun-NPC flinch / death hand-off {}", if v { "ON (retail weapon-group flinch, ragdoll from the rendered pose)" } else { "OFF (STILWATER_NPC102=0)" });
        v
    })
}

/// [set][weapon][side]: set 0 = GML1, 1 = CML1; weapon 0 = pistol, 1 = rifle / shotgun; side front back left right
const FLINCH102: [[[&str; 4]; 2]; 2] = [
    [["gml1_ps_rd_flnch_frn", "gml1_ps_rd_flnch_bck", "gml1_ps_rd_flnch_lft", "gml1_ps_rd_flnch_rgt"],
     ["gml1_ak_rd_flnch_frn", "gml1_ak_rd_flnch_bck", "gml1_ak_rd_flnch_lft", "gml1_ak_rd_flnch_rgt"]],
    [["cml1_ps_rd_flnch_frn", "cml1_ps_rd_flnch_bck", "cml1_ps_rd_flnch_lft", "cml1_ps_rd_flnch_rgt"],
     ["cml1_ak_rd_flnch_frn", "cml1_ak_rd_flnch_bck", "cml1_ak_rd_flnch_lft", "cml1_ak_rd_flnch_rgt"]],
];
/// moving fire / reload (retail GML1.xtbl VERIFIED names: Pistol 'stand fire' / 'stand fire b' / 'stand fire c' gml1_ps_rd_fire(_b/_c),
/// 'walk reload' gml1_ps_rd_relmv; Shot Gun 'stand fire' gml1_sg_rd_fire, 'walk reload' gml1_sg_rd_relmv). Played on the upper body over
/// the ready walk (GUESSED: the GML1 Pistol group has no 'walk fire' action; the shotgun wlkfr clips are not phase-synced here).
const ACT102: &[&str] = &["gml1_ps_rd_fire", "gml1_ps_rd_fire_b", "gml1_ps_rd_fire_c", "gml1_ps_rd_relmv", "gml1_sg_rd_fire", "gml1_sg_rd_relmv"];
const ACT_IN102: f32 = 0.08; // GUESSED
const IN102: f32 = 0.06; // GUESSED blend in (s)
const OUT102: f32 = 0.15; // GUESSED blend out (s)
const HOLD102: f32 = 0.3; // rendered pose kept for the ragdoll start this long after a gunfire death (s)

#[derive(Default)]
struct S {
    clock: f32,
    clips: HashMap<String, Arc<Sr2Clip>>,
    rx: Option<std::sync::mpsc::Receiver<Vec<(String, Sr2Clip)>>>,
    upper: Vec<bool>,
    loaded: bool,
    /// armed gunman -> (CML1 set, rifle/shotgun) - updated each rendered frame by police66
    armed: HashMap<String, (bool, bool, f32)>,
    /// active flinch: side, start clock
    flinch: HashMap<String, (usize, f32)>,
    /// last rendered (alive) pose + transform + clock
    last: HashMap<String, (Vec<(Quat, Vec3)>, Mat4, f32)>,
    /// gunfire death clock
    died: HashMap<String, f32>,
    // QA
    qa_i: usize,
    qa_tgt: Option<String>,
    logs: u32,
}
thread_local! { static ST: RefCell<S> = RefCell::new(S::default()); }
fn with<R>(f: impl FnOnce(&mut S) -> R) -> R { ST.with(|s| f(&mut s.borrow_mut())) }

fn ensure(s: &mut S, rig: &sr_anim::Rig) {
    if s.upper.len() != rig.bones.len() {
        // npc102: upper body = Spine and everything below it (GUESSED mask for flinch while moving)
        s.upper = (0..rig.bones.len()).map(|i| { let mut c = Some(i); while let Some(j) = c { if rig.bones[j].name.eq_ignore_ascii_case("spine") { return true; } c = rig.bones[j].parent; } false }).collect();
    }
    if s.rx.is_none() && !s.loaded {
        let (tx, rx) = std::sync::mpsc::channel();
        let rig = rig.clone();
        let _ = std::thread::Builder::new().name("npc102clips".into()).spawn(move || {
            let mut out = Vec::new();
            if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
                for f in FLINCH102.iter().flatten().flatten().chain(ACT102) {
                    match v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(f, &d, &rig).ok()).filter(|c| c.anim.ticks > 0) {
                        Some(c) => { log::info!("npc102: clip {f} dur {:.3} s", c.duration()); out.push((f.to_string(), c)); }
                        None => log::warn!("npc102: clip {f} missing"),
                    }
                }
            }
            let _ = tx.send(out);
        });
        s.rx = Some(rx);
        s.loaded = true;
    }
    if let Some(rx) = &s.rx && let Ok(v) = rx.try_recv() {
        for (n, c) in v { s.clips.insert(n, Arc::new(c)); }
        s.rx = None;
    }
}

fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }

fn clip_of(s: &S, name: &str, side: usize) -> Option<Arc<Sr2Clip>> {
    let (cml, rifle, _) = *s.armed.get(name)?;
    let n = FLINCH102[cml as usize][rifle as usize][side & 3];
    s.clips.get(n).or_else(|| s.clips.get(FLINCH102[0][rifle as usize][side & 3])).cloned()
}

/// police66::frame: advance the clock, expire flinches, run the QA driver.
pub(crate) fn tick(dt: f32) {
    let _ = on(); // QA runs with NPC102=0 too (A/B)
    tick103(); // npc103
    let qa = with(|s| {
        s.clock += dt;
        let c = s.clock;
        s.died.retain(|_, t| c - *t < 30.);
        s.armed.retain(|_, a| c - a.2 < 2.0);
        qa_next(s)
    });
    if let Some((n, kill)) = qa {
        let pp = crate::sr2_combat::pos(crate::sr2_combat::PLAYER).map(|x| x.0).unwrap_or(Vec3::ZERO);
        let p = crate::sr2_combat::pos(&n).map(|x| x.0).unwrap_or(pp);
        let d = Vec3::new(p.x - pp.x, 0., p.z - pp.z).normalize_or(Vec3::Z);
        log::info!("npc102 QA: {} on {n} at {:.1} m", if kill { "kill" } else { "hit" }, p.distance(pp));
        if kill { crate::sr2_rag91::shot91(&n, "glock", d); crate::sr2_combat::damage66(&n, 1.0e6, crate::sr2_combat::PLAYER); }
        else { crate::sr2_combat::damage66(&n, 1.0, crate::sr2_combat::PLAYER); }
    }
}

/// sr2_combat::damage66 (non-player victim, combat world borrowed - must not call back into sr2_combat): true = npc102 plays the
/// bullet flinch (sr2_combat skips its melee flinch). A gunfire death is remembered for the ragdoll hand-off.
pub(crate) fn hit(name: &str, from: Option<Vec3>, pos: Vec3, yaw: f32, dead: bool) -> bool {
    if !on() { return false; }
    with(|s| {
        let key = name.to_ascii_lowercase();
        if dead { s.died.insert(key, s.clock); s.flinch.remove(name); return false; }
        if !s.armed.contains_key(name) { return false; }
        // side of the shooter relative to the facing (engine yaw: fwd = (sin, 0, cos); + = character left, as police66 ang73 - GUESSED)
        let side = from.map_or(0, |a| {
            let r = wrap((a.x - pos.x).atan2(a.z - pos.z) - yaw);
            if r.abs() < std::f32::consts::FRAC_PI_4 { 0 } else if r.abs() > 3. * std::f32::consts::FRAC_PI_4 { 1 } else if r > 0. { 2 } else { 3 }
        });
        // retail Blocking Anim: a hit during a running flinch restarts it only after its first half (GUESSED, no jitter under auto fire)
        if let Some((_, t0)) = s.flinch.get(name) && let Some(c) = clip_of(s, name, side) && s.clock - t0 < c.duration() * 0.5 { return true; }
        if s.logs < 40 { s.logs += 1; log::info!("npc102: {name} bullet flinch {} ({:?})", ["front", "back", "left", "right"][side], clip_of(s, name, side).map(|c| c.duration())); }
        s.flinch.insert(name.to_string(), (side, s.clock));
        true
    })
}

/// police66 step67: no firing while the flinch plays (retail Blocking Anim).
pub(crate) fn flinching(name: &str) -> bool { on() && with(|s| s.flinch.contains_key(name)) }

/// police66::pose (after pose67 / aim86c): flinch clip over the stance; remembers the rendered pose for the death hand-off.
/// `armed` = (CML1 set, rifle/shotgun) for a gun-holding engaged cop, `moving` = upper body only.
pub(crate) fn pose(name: &str, rig: &sr_anim::Rig, out: Vec<(Quat, Vec3)>, transform: Mat4, armed: Option<(bool, bool)>, moving: bool) -> Vec<(Quat, Vec3)> {
    let dead = crate::sr2_combat::is_dead(name);
    with(|s| {
        let c = s.clock;
        if let Some((a, b)) = armed && !dead { s.armed.insert(name.to_string(), (a, b, c)); } // (QA target pick works with NPC102=0 too)
        if !on() { return out; }
        ensure(s, rig);
        if dead { s.flinch.remove(name); return out; }
        let mut out = out;
        if let Some(&(side, t0)) = s.flinch.get(name) {
            match clip_of(s, name, side) {
                Some(cl) if armed.is_some() && c - t0 < cl.duration() => {
                    let t = c - t0;
                    let dur = cl.duration().max(1e-3);
                    let w = (t / IN102).min((dur - t) / OUT102).clamp(0., 1.);
                    let w = w * w * (3. - 2. * w);
                    let p = cl.sample_local_trs(rig, t.min(dur * 0.999));
                    if p.len() == out.len() {
                        for (i, (o, q)) in out.iter_mut().zip(p).enumerate() {
                            if moving && !s.upper.get(i).copied().unwrap_or(false) { continue; }
                            *o = (o.0.slerp(q.0, w), o.1.lerp(q.1, w));
                        }
                    }
                }
                _ => { s.flinch.remove(name); }
            }
        }
        s.last.insert(name.to_string(), (out.clone(), transform, c));
        out
    })
}

/// police66::pose (between pose67 and aim86c): a MOVING gunman's shot / reload = retail stand-fire / walk-reload clip on the upper
/// body (before: the ready walk kept going - no recoil, magazine refilled with the gun still aimed). `shots` picks the pistol
/// fire variant (retail stand fire / b / c), `fire_t` = time since the shot, `reload` = reload time left (police66 k.reload).
pub(crate) fn act(name: &str, rig: &sr_anim::Rig, out: Vec<(Quat, Vec3)>, rifle: bool, moving: bool, fire_t: f32, reload: f32, reload_len: f32, shots: u32) -> Vec<(Quat, Vec3)> {
    if !on() || !moving { return out; }
    with(|s| {
        ensure(s, rig);
        let (clip, t, len) = if reload > 0. {
            let c = if rifle { "gml1_sg_rd_relmv" } else { "gml1_ps_rd_relmv" };
            let Some(cl) = s.clips.get(c) else { return out };
            let dur = cl.duration().max(1e-3);
            // map the police66 reload window onto the clip (GUESSED: clip played over the whole window)
            (cl.clone(), ((reload_len - reload) / reload_len.max(1e-3)).clamp(0., 0.999) * dur, dur)
        } else {
            let c = if rifle { "gml1_sg_rd_fire" } else { ["gml1_ps_rd_fire", "gml1_ps_rd_fire_b", "gml1_ps_rd_fire_c"][(shots % 3) as usize] };
            let Some(cl) = s.clips.get(c).or_else(|| s.clips.get(if rifle { "gml1_sg_rd_fire" } else { "gml1_ps_rd_fire" })) else { return out };
            let dur = cl.duration().max(1e-3);
            if fire_t >= dur { return out; }
            (cl.clone(), fire_t, dur)
        };
        let w = (t / ACT_IN102).min((len - t) / ACT_IN102).clamp(0., 1.);
        let w = w * w * (3. - 2. * w);
        if t < 0.04 && s.logs < 80 { s.logs += 1; log::info!("npc102: {name} moving {} (len {len:.2} s)", if reload > 0. { "reload relmv" } else { "fire" }); }
        let p = clip.sample_local_trs(rig, t.min(len * 0.999));
        if p.len() != out.len() { return out; }
        let mut out = out;
        for (i, (o, q)) in out.iter_mut().zip(p).enumerate() {
            if !s.upper.get(i).copied().unwrap_or(false) { continue; }
            *o = (o.0.slerp(q.0, w), o.1.lerp(q.1, w));
        }
        out
    })
}

/// sr2_combat::npc_frame (dead fighter): the pose + transform on screen just before a gunfire death -> ragdoll start (no pop).
pub(crate) fn death_pose(name: &str) -> Option<(Vec<(Quat, Vec3)>, Mat4)> {
    if !on() { return None; }
    with(|s| {
        let key = name.to_ascii_lowercase();
        let t = *s.died.get(&key)?;
        if s.clock - t > HOLD102 { return None; }
        if crate::sr2_rag91::failed102(name) { return None; } // no ragdoll (12824: NPC 674 m from the player, no collision patch) -> old death clip
        let (p, m, lt) = s.last.get(name)?;
        (t - lt < 0.3).then(|| (p.clone(), *m))
    })
}

// ---------------------------------------------------------------------------------------------- QA
/// STILWATER_NPC102_QA = "t:hit|kill,..." (npc102 clock s): hit (1 hp, flinch) / kill (glock ragdoll push) the locked target = the
/// armed cop nearest the player at the first event (STILWATER_NPC102_QA_WHO = name overrides).
fn qa_next(s: &mut S) -> Option<(String, bool)> {
    static CFG: std::sync::OnceLock<Vec<(f32, bool)>> = std::sync::OnceLock::new();
    let cfg = CFG.get_or_init(|| std::env::var("STILWATER_NPC102_QA").ok().map(|v| v.split(',').filter_map(|p| { let (t, k) = p.split_once(':')?; Some((t.trim().parse().ok()?, k.trim() == "kill")) }).collect()).unwrap_or_default());
    let (t, kill) = *cfg.get(s.qa_i)?;
    if s.clock < t { return None; }
    s.qa_i += 1;
    if s.qa_tgt.as_ref().is_none_or(|n| crate::sr2_combat::is_dead(n)) { s.qa_tgt = qa_pick(s); }
    let n = s.qa_tgt.clone();
    if n.is_none() { log::info!("npc102 QA {t}: no armed target (armed {:?})", s.armed.keys().map(|k| (k.clone(), crate::sr2_combat::pos(k).map(|p| p.0))).collect::<Vec<_>>()); }
    Some((n?, kill))
}
fn qa_pick(s: &S) -> Option<String> {
    if let Ok(w) = std::env::var("STILWATER_NPC102_QA_WHO") && !w.trim().is_empty() { return Some(w.trim().to_ascii_lowercase()); }
    let pp = crate::sr2_combat::pos(crate::sr2_combat::PLAYER)?.0;
    s.armed.keys().filter(|n| !crate::sr2_combat::is_dead(n)).filter_map(|n| crate::sr2_combat::pos(n).map(|p| (n.clone(), p.0.distance(pp))))
        .filter(|x| x.1 < 40.).min_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0)
}
/// STILWATER_NPC102_QA_CAM=1: side camera on the QA target (kept on the body after death), =2 from the player side.
pub(crate) fn qa_cam() -> Option<(Vec3, Vec3)> {
    static MODE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let mode = *MODE.get_or_init(|| std::env::var("STILWATER_NPC102_QA_CAM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    if mode == 0 { return None; }
    let n = with(|s| { if s.qa_tgt.is_none() { s.qa_tgt = qa_pick(s); } s.qa_tgt.clone() })?;
    let cp = crate::sr2_combat::pos(&n)?.0;
    let pp = crate::sr2_combat::pos(crate::sr2_combat::PLAYER)?.0;
    let d = Vec3::new(pp.x - cp.x, 0., pp.z - cp.z);
    let f = d / d.length().max(0.5);
    let side = Vec3::new(-f.z, 0., f.x);
    if mode == 2 { return Some((cp + f * 4.0 + side * 1.2 + Vec3::Y * 1.6, cp + Vec3::Y * 0.9)); }
    Some((cp + side * 3.6 + f * 0.6 + Vec3::Y * 1.5, cp + f * 0.6 + Vec3::Y * 0.9))
}

// ---------------------------------------------------------------------------------------------- npc103
// npc103 (session 103): STILWATER_NPC103 (default ON, =0 = old). (1) DROP71 dropped gun: game-clock physics, hand velocity
// limited (12826 ck: the shotgun was flung ~1 m up over the head, landed standing upright ~0.5 s and only then fell flat),
// end-point floor contact + topple about the touching end. (2) police66: an engaged gunman keeps facing / aiming at the player
// while he repositions (retail GML1/CML1 'walk/run ready left/right/back' clips for every gun group = strafe / back-pedal).
// (3) ragdoll.rs: elbows can straighten on a gunfire death (the hinge limits were relative to the aim pose -> arms stayed bent forward).
pub(crate) fn on103() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_NPC103").map_or(true, |v| v.trim() != "0");
        log::info!("npc103: gun drop physics / aim while repositioning / limp ragdoll elbows {}", if v { "ON" } else { "OFF (STILWATER_NPC103=0)" });
        v
    })
}

thread_local! { static D103: RefCell<(HashMap<String, (f32, f32)>, Option<std::time::Instant>)> = RefCell::new((HashMap::new(), None)); }

/// police66 tick: the game clock is running (drop physics use it; wall time only if the clock stalls).
pub(crate) fn tick103() { D103.with(|d| d.borrow_mut().1 = Some(std::time::Instant::now())); }

/// police66 combat loop: keep the gun up + face the player while moving inside this range even without a shot (GUESSED 35 m;
/// retail has ready strafe / back clips for every weapon group, VERIFIED GML1/CML1.xtbl 'walk ready back' etc.).
pub(crate) fn keep_aim103(dist: f32, moving: bool) -> bool { on103() && moving && dist < 35.0 }

/// DROP71 start velocity (npc103): the hand's last motion, horizontal <= 1.5 m/s, vertical -1..+0.4 m/s, + a small side push
/// (GUESSED; old = hand velocity clamped to 4 m/s + push with 0.72 m/s up -> guns flew over the head after recoil frames).
pub(crate) fn drop_v103(v0: Vec3, push: Vec3) -> Vec3 {
    let h = Vec3::new(v0.x, 0., v0.z).clamp_length_max(1.5) + Vec3::new(push.x, 0., push.z) * 0.4;
    h + Vec3::Y * (v0.y.clamp(-1.0, 0.4) + 0.15)
}

/// long-axis extent of the held prop in its grip frame (m, along `axis`): GUESSED from the cs_* meshes (pistol tip z 0.19,
/// shotgun barrel tip 0.42-0.69 in the grip frame, stock behind the grip).
fn ends103(item: &str) -> (Vec3, f32, f32) {
    let i = item.to_ascii_lowercase();
    if i.contains("nightstick") { (Vec3::Y, -0.15, 0.40) }
    else if i.contains("shotgun") || i.contains("ak47") || i.contains("m16") || i.contains("rifle") { (Vec3::Z, -0.30, 0.65) }
    else if i.contains("pistol") || i.contains("glock") { (Vec3::Z, -0.06, 0.20) }
    else { (Vec3::Z, -0.10, 0.30) }
}

/// DROP71 one step (npc103). `m` = prop grip frame in the world, `wall_dt` = real time since the last call (used only when the game
/// clock is not ticking). Free fall + spin; the lower END of the prop touches the floor (not the grip point); after the last bounce
/// it topples about the touching end until it lies flat (no standing upright).
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_step103(who: &str, item: &str, m: &mut Mat4, vel: &mut Vec3, spin: &mut Vec3, floor: f32, landed: &mut bool, wall_dt: f32) {
    let (dt, om) = D103.with(|d| {
        let mut d = d.borrow_mut();
        let ticking = d.1.is_some_and(|t| t.elapsed().as_secs_f32() < 0.25);
        let c = with(|s| s.clock);
        let e = d.0.entry(who.to_string()).or_insert((c, 0.));
        let dt = if ticking { (c - e.0).clamp(0., 0.1) } else { wall_dt.clamp(0., 0.0667) };
        e.0 = c;
        (dt, e.1)
    });
    if dt <= 0. { return; }
    let (ax, a0, a1) = ends103(item);
    let (sc, mut q, mut p) = m.to_scale_rotation_translation();
    let low = |q: Quat, p: Vec3| -> (f32, f32) { let z = q * ax; let (y0, y1) = (z.y * a0, z.y * a1); if y0 < y1 { (p.y + y0, a0) } else { (p.y + y1, a1) } };
    let mut om = om;
    if !*landed {
        vel.y -= 9.81 * dt;
        p += *vel * dt;
        q = (Quat::from_scaled_axis(*spin * dt) * q).normalize();
        let (ly, _) = low(q, p);
        if ly < floor {
            p.y += floor - ly;
            if vel.y < -1.5 { *vel = Vec3::new(vel.x * 0.35, -vel.y * 0.25, vel.z * 0.35); *spin *= 0.4; } // GUESSED bounce
            else { *landed = true; om = spin.length().clamp(1.5, 4.0); *vel = Vec3::ZERO; *spin = Vec3::ZERO; }
        }
    }
    if *landed {
        let z = q * ax;
        let tilt = z.y.abs().clamp(0., 1.).asin(); // angle above the floor plane
        if tilt > 0.01 && om > 0. {
            let (_, ae) = low(q, p);
            let contact = p + z * ae;
            let mut flat = Vec3::new(z.x, 0., z.z);
            if flat.length_squared() < 1e-4 { let h = sr_formats::sr2_charmesh::sr2_name_crc(who) as f32; flat = Vec3::new(h.sin(), 0., h.cos()); }
            // rod about its touching end: angular acceleration ~ 1.5 g / L cos(tilt) (GUESSED L = prop length)
            let len = (a1 - a0).abs().max(0.2);
            om += 1.5 * 9.81 / len * tilt.cos().max(0.2) * dt;
            let step = (om * dt).min(tilt);
            // rotate z toward the floor plane, keeping its horizontal heading
            let target = flat.normalize();
            let axis = z.cross(target).normalize_or_zero();
            if axis.length_squared() > 0.5 {
                let r = Quat::from_axis_angle(axis, step);
                q = (r * q).normalize();
                p = contact + r * (p - contact);
            }
            if step >= tilt - 1e-4 { om = 0.; }
        } else { om = 0.; }
        let (ly, _) = low(q, p);
        if ly < floor { p.y += floor - ly; }
    }
    D103.with(|d| { if let Some(e) = d.borrow_mut().0.get_mut(who) { e.1 = om; } });
    *m = Mat4::from_scale_rotation_translation(sc, q, p);
}
/// DROP71 new drop (npc103): forget the old topple state of this holder.
pub(crate) fn drop_new103(who: &str) { D103.with(|d| { d.borrow_mut().0.remove(who); }); }
