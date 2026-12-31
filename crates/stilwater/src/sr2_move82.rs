//! move82 (session 82): MOVE WHILE SHOOTING. User s82: "can't really walk backwards when shooting and it's like the
//! animations play in 2 FPS when shooting". STILWATER_MOVE82 (=0 old).
//! Probe + runtime helpers; hooks in sr2_player.rs (loco67 strafe) and sr2_gun70.rs (pose70 layering) marked // move82.

//!
//! CAUSES (10300 log + probe): (1) sr2_gun70 pose70 snapped the body facing to the aim every frame while loco67 turned the body
//! toward the WASD input and moved only along the facing -> S / A / D while firing = 'turn in place at speed 0' forever (S: 0.00 m/s
//! for 3 s). (2) pose70 swapped the WHOLE body to one gun clip per frame with no blend, and the stand fire clip gml1_ak_rd_fire
//! (0.2 s, VERIFIED probe) restarted from t=0 at every shot (AR200 refire 0.1 s) -> the same first 0.1 s replayed = "2 FPS".
//! (3) without WEAP75 the move clips were gml1_*_rd_runfr* = 0.067 s two-frame 'run fire' poses (frozen legs).
//! FIX: loco67 strafe mode while the gun is ready (body faces the aim, velocity follows the input in any direction, no pivot /
//! start / stop one-shots, no sprint - retail GML1 has no sprint ready state), and pose82 below: retail GML1 'walk ready' /
//! 'run ready' (+ left / back / right) direction blend with one shared phase locked to the ground speed (as npc73 cops), fire
//! clip as a looping recoil cycle (one cycle per shot, never restarted mid-cycle) layered additively on the upper body while
//! moving, retail 'walk reload' (gml1_*_rd_relmv) upper body while moving, smooth blends (lowering 0.2 s, stand/move 0.12 s).
use glam::{Quat, Vec3};
use sr_anim::sr2_pose::{blend_local, Sr2Clip};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVE82").map_or(true, |v| v.trim() != "0"))
}
/// QA A/B of the left/right clip convention (STILWATER_MOVE82_FLIP=1 swaps lft/rgt).
fn flip82() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_MOVE82_FLIP").is_ok_and(|v| v.trim() == "1")) }
/// move83 (session 83): crouch + jump while the gun is ready (retail GML1 'crouch ready' / 'crouch wlk rdy *' / 'crouch fire' /
/// 'crouch reload' / 'crouch walk reload' clips; airborne = the jump / air legs of the base pose with the ready upper body).
/// STILWATER_MOVE83 (=0 = move82: full-body stand ready pose replaced crouch / jump).
pub(crate) fn on83() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| on() && std::env::var("STILWATER_MOVE83").map_or(true, |v| v.trim() != "0")) }
/// move83: retail GML1.xtbl group -> (state / action id lowercase -> clip), loaded once on a thread.
static GML83: std::sync::OnceLock<HashMap<String, HashMap<String, String>>> = std::sync::OnceLock::new();
static GML83_START: std::sync::Once = std::sync::Once::new();
fn gml83() -> Option<&'static HashMap<String, HashMap<String, String>>> {
    GML83_START.call_once(|| { let _ = std::thread::Builder::new().name("move83gml".into()).spawn(|| {
        let mut groups: HashMap<String, HashMap<String, String>> = HashMap::new();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() && let Ok(x) = inst.xtbl("GML1") {
            for set in x.records() {
                let Some(gs) = set.child("Groups") else { continue };
                for g in gs.children_named("Group") {
                    let Some(name) = g.get("group") else { continue };
                    let m = groups.entry(name.to_ascii_lowercase()).or_default();
                    for (sec, item) in [("States", "State"), ("Actions", "Action")] {
                        let Some(s) = g.child(sec) else { continue };
                        for st in s.children_named(item) {
                            let (Some(id), Some(f)) = (st.get("ID"), st.get("Animation/Filename")) else { continue };
                            m.entry(id.trim().to_ascii_lowercase()).or_insert(f.trim().trim_end_matches(".animx").trim_end_matches(".ANIMX").to_ascii_lowercase());
                        }
                    }
                }
            }
        }
        log::info!("move83: GML1 {} anim groups", groups.len());
        let _ = GML83.set(groups);
    }); });
    GML83.get()
}
/// move83: clip of a retail GML1 state / action id for a weapon anim group (+ the weap75 parent chain).
fn clip83(group: &str, id: &str) -> Option<String> {
    let t = gml83()?;
    let g = group.to_ascii_lowercase();
    let mut chain = vec![g.as_str()];
    chain.extend(match g.as_str() { "revolver" | "smg" | "dualpistol" => vec!["pistol"], "mac10" => vec!["smg", "pistol"], "sawedoff" | "spas12" => vec!["shot gun", "ak"], "shot gun" | "sniper" | "minigun" => vec!["ak"], _ => vec![] });
    chain.iter().find_map(|c| t.get(*c).and_then(|m| m.get(id)).cloned())
}
/// move83: crouch set of a group: [crouch ready, crouch fire, crouch reload, crouch walk reload, wlk rdy fwd, left, back, right]
fn crouch83(group: &str) -> Option<[String; 8]> {
    let ids = ["crouch ready", "crouch fire", "crouch reload", "crouch walk reload", "crouch wlk rdy fwd", "crouch wlk rdy left", "crouch wlk rdy back", "crouch wlk rdy right"];
    let mut out: [String; 8] = Default::default();
    for (o, id) in out.iter_mut().zip(ids) { *o = clip83(group, id).unwrap_or_default(); }
    (!out[0].is_empty()).then_some(out)
}
/// move83: STILWATER_MOVE83_ALIGN = crouch (default: crouch walk ready clips only) | all (+ stand walk / jog ready) | 0 (none).
fn align83() -> u8 { static L: std::sync::OnceLock<u8> = std::sync::OnceLock::new(); *L.get_or_init(|| match std::env::var("STILWATER_MOVE83_ALIGN").unwrap_or_default().trim() { "0" => 0, "all" => 2, _ => 1 }) }
/// move83: yaw (rad, about +Y, atan2(x, z)) of the gun hand of `clip` relative to the `stance` clip: R-HandProp global rotation
/// of 4 clip samples times the inverse of the stance's (t = 0) applied to the model forward +Z, averaged. (10422: the shoulder line
/// was a poor measure - rifle stances are bladed; residual spine turn 62 deg.)
fn hand_yaw83(rig: &sr_anim::Rig, c: &Sr2Clip, stance: &Sr2Clip) -> Option<f32> {
    let h = rig.find("R-HandProp").or_else(|| rig.find("R-Hand"))?;
    let rot = |m: &glam::Mat4| glam::Quat::from_mat4(m).normalize();
    let gs = sr_anim::sr2_pose::global_from_local(rig, &stance.sample_local_trs(rig, 0.0));
    let rs = rot(gs.get(h)?);
    let mut acc = glam::Vec2::ZERO;
    for k in 0..4 {
        let g = sr_anim::sr2_pose::global_from_local(rig, &c.sample_local_trs(rig, c.duration() * k as f32 / 4.));
        let d = rot(g.get(h)?) * rs.inverse() * Vec3::Z;
        acc += glam::Vec2::new(d.x, d.z).normalize_or_zero();
    }
    (acc.length() > 0.1).then(|| acc.x.atan2(acc.y))
}
/// move83: yaw offset (rad) of `clip` vs `stance` (cached). Retail directional 'ready' clips are authored walking along their root
/// +Z with the body turned (crouch wlk rdy back: 10421 barrel-vs-shot 130 deg) -> the pose is turned back (turn83 by -yaw) so the
/// gun hand points where the stance clip's does; the legs then walk in the clip's direction relative to the body.
fn yaw_of83(st: &mut St, rig: &sr_anim::Rig, clip: &Sr2Clip, stance: Option<&Sr2Clip>) -> f32 {
    let key = format!("{}|{}", clip.name, stance.map_or("", |c| c.name.as_str()));
    if let Some(v) = st.yaw83.get(&key) { return *v; }
    let v = stance.and_then(|s| hand_yaw83(rig, clip, s)).map_or(0., wrap);
    log::info!("move83: clip {} gun hand yaw vs stance {} = {:.1} deg", clip.name, stance.map_or("-", |c| c.name.as_str()), v.to_degrees());
    st.yaw83.insert(key, v);
    v
}
/// move83: turn a sampled pose about Y (root bones = no parent).
fn turn83(rig: &sr_anim::Rig, p: &mut [(Quat, Vec3)], yaw: f32) {
    if yaw.abs() < 1e-3 { return; }
    let q = Quat::from_rotation_y(yaw);
    for (i, b) in rig.bones.iter().enumerate() { if b.parent.is_none() && let Some(x) = p.get_mut(i) { x.0 = (q * x.0).normalize(); x.1 = q * x.1; } }
}
fn log82() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_MOVE82_LOG").is_ok_and(|v| v.trim() == "1")) }

/// retail GML1.xtbl (VERIFIED probe 10300) 'walk ready' / 'run ready' [fwd, left, back, right]
const AK_WALK: [&str; 4] = ["gml1_ak_rd_walk", "gml1_ak_rd_walk_lft", "gml1_ak_rd_walk_bck", "gml1_ak_rd_walk_rgt"];
const AK_JOG: [&str; 4] = ["gml1_ak_rd_jog", "gml1_ak_rd_jog_lft", "gml1_ak_rd_jog_bck", "gml1_ak_rd_jog_rgt"];
const PS_WALK: [&str; 4] = ["gml1_ps_rd_walk", "gml1_ps_rd_walk_lft", "gml1_ps_rd_walk_bck", "gml1_ps_rd_walk_rgt"];
const PS_JOG: [&str; 4] = ["gml1_ps_rd_jog", "gml1_ps_rd_jog_lft", "gml1_ps_rd_jog_bck", "gml1_ps_rd_jog_rgt"];

#[derive(Default)]
struct St {
    dt: f32,
    clips: HashMap<String, Arc<Sr2Clip>>,
    tried: std::collections::HashSet<String>,
    rx: Option<std::sync::mpsc::Receiver<HashMap<String, Arc<Sr2Clip>>>>,
    rw: f32,       // ready (gun raised) weight: 1 at once on ready, lowered over 0.2 s
    mw: f32,       // move weight (stand ready <-> ready locomotion)
    sw: f32,       // unready stand clip weight (was a snap at 0.3 m/s)
    ph: f32,       // shared locomotion phase 0..1
    fc: f32,       // fire clip clock
    fw: f32,       // fire layer weight
    last_fire_t: f32,
    log_t: f32,
    upper: Vec<bool>,
    crouched83: bool, // move83: sr2_player loco67 crouched
    air83: bool,      // move83: sr2_player airborne
    cw: f32,          // move83: crouch weight (stand ready <-> crouch ready, 0.15 s)
    aw: f32,          // move83: airborne weight (ready locomotion legs <-> base jump / air legs, 0.1 s)
    yaw83: HashMap<String, f32>, // move83: clip -> body (shoulder line) yaw offset vs its stance clip (rad)
    uw84: f32,        // move84: unready armed locomotion upper-body weight
    base84: (u8, f32), // move84: base locomotion state (1 walk 2 run 3 sprint, 0 other) + phase 0..1 (sr2_player)
    log84_t: f32,
    face84: Option<f32>, // move84: last body facing (turn-in-place rate)
    rate84: f32,      // move84: smoothed facing rate (rad/s, world)
    tw84: f32,        // move84: turn shuffle weight
    tph84: f32,       // move84: turn shuffle phase 0..1
    tdir84: f32,      // move84: shuffle clip direction (+1 / -1)
}
thread_local! { static S: RefCell<St> = RefCell::new(St { fc: 99., last_fire_t: 99., ..Default::default() }); }

/// sr2_player update: frame dt for pose82 (pose70 has none).
pub(crate) fn set_dt82(dt: f32) { S.with(|s| s.borrow_mut().dt = dt.clamp(0., 1. / 15.)); }
/// move83: sr2_player update: crouched (loco67) / airborne state for pose82.
/// gun103: player crouched (move83 crouch ready set in use) -> crouch spread multiplier / crouch fire clip.
pub(crate) fn crouched103() -> bool { on83() && S.with(|s| s.borrow().crouched83) }
/// gun103: the retail 'crouch fire' clip of `group` while crouched (the fire layer plays it), else None.
pub(crate) fn crouch_fire103(group: &str) -> Option<String> { if crouched103() { clip83(group, "crouch fire").filter(|c| !c.is_empty()) } else { None } }
pub(crate) fn set_st83(crouched: bool, airborne: bool) { S.with(|s| { let mut s = s.borrow_mut(); s.crouched83 = crouched; s.air83 = airborne; }); }

fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }
fn ang(i: usize) -> f32 { [0., std::f32::consts::FRAC_PI_2, std::f32::consts::PI, -std::f32::consts::FRAC_PI_2][i & 3] }

/// load missing clips on a thread (anims.vpp_pc), result picked up next frames
fn want(st: &mut St, rig: &sr_anim::Rig, names: &[String]) {
    if let Some(rx) = st.rx.as_ref() && let Ok(m) = rx.try_recv() { log::info!("move82: {} clips loaded", m.len()); st.clips.extend(m); st.rx = None; }
    if st.rx.is_some() { return; }
    let miss: Vec<String> = names.iter().filter(|n| !n.is_empty() && !st.clips.contains_key(*n) && !st.tried.contains(*n)).cloned().collect();
    if miss.is_empty() { return; }
    for n in &miss { st.tried.insert(n.clone()); }
    let (tx, rx) = std::sync::mpsc::channel();
    st.rx = Some(rx);
    let rig = rig.clone();
    let _ = std::thread::Builder::new().name("move82clips".into()).spawn(move || {
        let mut m = HashMap::new();
        if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
            for n in &miss { if let Some(e) = v.find(&format!("{n}.anim_pc")) && let Ok(d) = v.read(e) && let Ok(c) = Sr2Clip::parse(n, &d, &rig) { m.insert(n.clone(), Arc::new(c)); } else { log::warn!("move82: clip {n} MISSING"); } }
        }
        let _ = tx.send(m);
    });
}

/// 2 clips of `set` around local direction `rel` (+ = left) with angular weights (npc73 dir73).
fn dir2(st: &St, set: &[&str], rel: f32) -> Vec<(Arc<Sr2Clip>, f32, f32)> {
    let v: Vec<(Arc<Sr2Clip>, f32)> = set.iter().enumerate().filter_map(|(i, n)| st.clips.get(*n).map(|c| (c.clone(), ang(i)))).filter(|c| c.0.root_speed > 0.05).collect();
    if v.len() < 4 { return v.into_iter().take(1).map(|(c, a)| (c, 1.0, a)).collect(); }
    let tau = std::f32::consts::TAU;
    // angles sorted: fwd 0, left +90, back 180, right -90 (= 270)
    let order = [0usize, 1, 2, 3];
    for k in 0..4 {
        let (a, b) = (order[k], order[(k + 1) % 4]);
        let (aa, ba) = (ang(a).rem_euclid(tau), ang(b).rem_euclid(tau));
        let gap = (ba - aa).rem_euclid(tau);
        let off = (rel - aa).rem_euclid(tau);
        if off <= gap { let t = off / gap; return vec![(v[a].0.clone(), 1. - t, v[a].1), (v[b].0.clone(), t, v[b].1)]; }
    }
    vec![(v[0].0.clone(), 1.0, v[0].1)]
}

/// sr2_gun70 pose70 state of the held gun (one frame).
pub(crate) struct G82<'a> {
    pub ready: bool,
    pub reload: f32,
    pub fire_t: f32,
    pub refire: f32,
    pub anim_t: f32,
    pub vel: Vec3,
    pub cs: &'a [String; 8],
    pub group: &'a str, // move83: weapon Animation_Group (retail GML1 group)
    pub gun_clips: &'a HashMap<String, Sr2Clip>,
    pub semi102: bool, // gun102: single-shot trigger (retail Trigger_Type single): one fire clip per shot at retail speed, no loop
}

/// move82: the player pose while armed (replaces pose70's single full-body clip). `base` = locomotion pose (move67 layers),
/// `facing` = body facing (0 = -Z), `speed` = walker horizontal speed. Returns the final local pose.
pub(crate) fn pose82(rig: &sr_anim::Rig, g: &G82, facing: f32, base: Vec<(Quat, Vec3)>, speed: f32, mirror: bool) -> Vec<(Quat, Vec3)> {
    S.with(|s| {
        let st = &mut *s.borrow_mut();
        let dt = st.dt;
        let ps = g.cs[0].contains("_ps_") || g.cs[0].contains("_smg");
        let (walk, jog) = if ps { (&PS_WALK, &PS_JOG) } else { (&AK_WALK, &AK_JOG) };
        let relmv = g.cs[2].replace("_rload", "_relmv");
        let mut names: Vec<String> = walk.iter().chain(jog.iter()).map(|n| n.to_string()).collect();
        names.push(relmv.clone());
        // move83: retail GML1 crouch ready set of the group (loaded with the other clips)
        let cset = if on83() { crouch83(g.group) } else { None };
        if let Some(c) = cset.as_ref() { names.extend(c.iter().filter(|n| !n.is_empty()).cloned()); }
        let ucr_n = if on83() { clip83(g.group, "crouch") } else { None };
        if let Some(n) = ucr_n.as_ref() { names.push(n.clone()); }
        want(st, rig, &names);
        let cc: [Option<Arc<Sr2Clip>>; 8] = std::array::from_fn(|i| cset.as_ref().and_then(|c| st.clips.get(&c[i]).cloned()));
        let cgoal = if on83() && st.crouched83 && cc[0].is_some() { 1. } else { 0. };
        st.cw += (cgoal - st.cw).clamp(-dt / 0.15, dt / 0.15);
        let agoal = if on83() && st.air83 { 1. } else { 0. };
        st.aw += (agoal - st.aw).clamp(-dt / 0.1, dt / 0.1);
        let cw = st.cw;
        let ucr = ucr_n.as_ref().and_then(|n| st.clips.get(n).cloned());
        if st.upper.len() != rig.bones.len() {
            let sp = rig.find("Spine");
            st.upper = (0..rig.bones.len()).map(|b| { let mut c = Some(b); let mut n = 0; while let Some(i) = c { if Some(i) == sp { return true; } n += 1; if n > 64 { break; } c = rig.bones.get(i).and_then(|x| x.parent); } false }).collect();
        }
        // ---- weights
        if g.ready { st.rw = 1.0; } else { st.rw = (st.rw - dt / 0.2).max(0.); }
        let moving = speed > 0.3;
        let mgoal = ((speed - 0.3) / 0.6).clamp(0., 1.);
        st.mw += (mgoal - st.mw).clamp(-dt / 0.12, dt / 0.12);
        // ---- fire layer: one recoil cycle per shot, a new shot never restarts a running cycle (seam 0.2 deg VERIFIED probe)
        let fire = g.gun_clips.get(&g.cs[1]);
        let fdur = fire.map_or(0.2, |c| c.duration().max(0.05));
        let shot = g.fire_t + 1e-4 < st.last_fire_t;
        st.last_fire_t = g.fire_t;
        if crate::sr2_gun102::on() && g.semi102 {
            // gun102: single-shot weapons play the retail fire clip ONCE per shot at 1x (pump shotgun gml1_sg_rd_fire 1.53 s = recoil + pump;
            // old: sped up x1.53 and looped while fire_t < 2 x refire -> 2-3 recoil/pump cycles per click, pistols 2+ kicks per click)
            if shot { st.fc = 0.; if crate::sr2_gun102::log102() { log::info!("gun102 layer: shot -> fire clip {} restart (1x, {fdur:.2} s)", g.cs[1]); } }
            st.fc += dt;
        } else {
        if shot && (st.fc >= fdur * 0.85 || st.fw < 0.01) { st.fc = 0.; if crate::sr2_gun102::log102() { log::info!("gun102 layer(old): shot -> fire clip {} restart", g.cs[1]); } }
        let rate = (fdur / g.refire.max(0.05)).max(1.0);
        st.fc += dt * rate;
        let held = g.fire_t < g.refire * 2.0 + 0.05; // still shooting: keep cycling
        if held && st.fc >= fdur { st.fc = st.fc.rem_euclid(fdur); if crate::sr2_gun102::log102() { log::info!("gun102 layer(old): fire clip {} WRAP (rate {rate:.2}, fire_t {:.2}) = extra recoil cycle", g.cs[1], g.fire_t); } }
        }
        let fgoal = if st.fc < fdur && g.reload <= 0. { 1. } else { 0. };
        st.fw = if fgoal > st.fw { 1. } else { (st.fw - dt / 0.1).max(0.) };
        let fpose = fire.map(|c| c.sample_local_trs(rig, st.fc.min(fdur * 0.999)));
        if !g.ready && st.rw <= 0. {
            // unready: stand clip of the held weapon only when still (was a snap at 0.3 m/s)
            let crouched = on83() && st.crouched83; // move83: crouched + gun lowered = retail 'crouch' state of the group (else the base crouch)
            let sgoal = if speed < 0.3 && (!crouched || ucr.is_some()) { 1. } else { 0. };
            st.sw += (sgoal - st.sw).clamp(-dt / 0.2, dt / 0.2);
            if crouched {
                if st.sw > 0. && let Some(c) = ucr.as_ref() { let p = c.sample_local_trs(rig, g.anim_t % c.duration().max(1e-3)); return blend_local(&base, &p, st.sw); }
                return base;
            }
            let mut base = base;
            st.face84 = None; st.tw84 = 0.; // move84
            if on84() { base = unready84(st, rig, g.group, base, speed, dt); } // move84: retail group walk / run / sprint upper body (was: unarmed arms swinging the gun)
            if st.sw > 0. && let Some(c) = g.gun_clips.get(&g.cs[7]) {
                let p = c.sample_local_trs(rig, g.anim_t % c.duration().max(1e-3));
                return blend_local(&base, &p, st.sw);
            }
            return base;
        }
        st.sw = 0.;
        st.uw84 = 0.;
        // ---- stand ready (+ fire / reload)
        let mut stand = match g.gun_clips.get(&g.cs[0]) { Some(c) => c.sample_local_trs(rig, g.anim_t % c.duration().max(1e-3)), None => base.clone() };
        if g.reload > 0. && let Some(c) = g.gun_clips.get(&g.cs[2]) {
            let d = c.duration().max(1e-3);
            stand = c.sample_local_trs(rig, (d - g.reload.min(d)).clamp(0., d * 0.999));
        } else if let Some(fp) = fpose.as_ref() && st.fw > 0. { stand = blend_local(&stand, fp, st.fw); }
        // move83: crouched = retail 'crouch ready' (+ 'crouch fire' cycle on the same clock / 'crouch reload')
        if cw > 0. && let Some(c) = cc[0].as_ref() {
            let mut cp = c.sample_local_trs(rig, g.anim_t % c.duration().max(1e-3));
            if g.reload > 0. && let Some(r) = cc[2].as_ref() {
                let d = r.duration().max(1e-3);
                cp = r.sample_local_trs(rig, (d - g.reload.min(d)).clamp(0., d * 0.999));
            } else if st.fw > 0. && let Some(f) = cc[1].as_ref() {
                let p = f.sample_local_trs(rig, (st.fc / fdur).clamp(0., 0.999) * f.duration());
                cp = blend_local(&cp, &p, st.fw);
            }
            stand = blend_local(&stand, &cp, cw);
        }
        // ---- ready locomotion: walk / run ready direction blend, one phase locked to the ground speed
        let mut pose = stand;
        if on84() && turn84_on() && cw < 0.5 { pose = turn84(st, rig, g.group, pose, facing, mirror, dt); } // move84: turn in place = retail 'stand ready shuffle left/right' legs
        if st.mw > 0. {
            let model_yaw = facing + std::f32::consts::PI;
            let v = if g.vel.length() > 0.2 { g.vel } else { Vec3::new(-facing.sin(), 0., -facing.cos()) };
            let mut rel = wrap(v.x.atan2(v.z) - model_yaw);
            if !mirror ^ flip82() { rel = -rel; } // mirror51 body: model +X = the body's left (GUESSED from the handedness flip)
            let wv = dir2(st, walk, rel);
            let jv = dir2(st, jog, rel);
            // move83: crouch walk ready direction blend ('crouch wlk rdy fwd/left/back/right')
            let cv = match cset.as_ref() { Some(c) if cw > 0. => dir2(st, &[c[4].as_str(), c[5].as_str(), c[6].as_str(), c[7].as_str()], rel), _ => Vec::new() };
            let cw = if cv.is_empty() { 0. } else { cw };
            if !wv.is_empty() {
                let spd = |v: &[(Arc<Sr2Clip>, f32, f32)]| v.iter().map(|(c, w, _)| c.root_speed * w).sum::<f32>();
                let (ws, js) = (spd(&wv), spd(&jv));
                let gk = if jv.is_empty() || js <= ws + 0.05 { 0. } else { ((speed - ws) / (js - ws)).clamp(0., 1.) };
                let mut samples: Vec<(Arc<Sr2Clip>, f32, f32)> = wv.iter().map(|(c, w, a)| (c.clone(), w * (1. - gk), *a)).collect();
                samples.extend(jv.iter().map(|(c, w, a)| (c.clone(), w * gk, *a)));
                samples.retain(|x| x.1 > 1e-3);
                let mut rootv = Vec3::ZERO;
                for (c, w, a) in &samples { rootv += Vec3::new(a.sin(), 0., a.cos()) * c.root_speed * c.duration() * *w; }
                let mut r = if moving { speed / rootv.length().max(0.2) } else { 0.5 };
                if cw > 0. { // move83: crouch cycle rate mixed in
                    let mut cr = Vec3::ZERO;
                    for (c, w, a) in &cv { cr += Vec3::new(a.sin(), 0., a.cos()) * c.root_speed * c.duration() * *w; }
                    let rc = if moving { speed / cr.length().max(0.2) } else { 0.5 };
                    r = r * (1. - cw) + rc * cw;
                }
                st.ph = (st.ph + dt * r).rem_euclid(1.0);
                let mut mv: Option<Vec<(Quat, Vec3)>> = None;
                let mut acc = 0.;
                let stance0 = g.gun_clips.get(&g.cs[0]);
                for (c, w, _) in &samples {
                    let mut p = c.sample_local_trs(rig, st.ph * c.duration() * 0.999);
                    if on84() { let y = yaw_of83(st, rig, c, stance0); turn83(rig, &mut p, -card84(y)); } // move84: legs run along the move, gun back on the aim
                    else if on83() && align83() >= 2 { let y = yaw_of83(st, rig, c, stance0); turn83(rig, &mut p, -y); } // move83
                    acc += w;
                    mv = Some(match mv { None => p, Some(q) => blend_local(&q, &p, w / acc) });
                }
                if cw > 0. { // move83
                    let mut cm: Option<Vec<(Quat, Vec3)>> = None;
                    let mut acc = 0.;
                    for (c, w, _) in &cv {
                        let mut p = c.sample_local_trs(rig, st.ph * c.duration() * 0.999);
                        if align83() >= 1 { let y = yaw_of83(st, rig, c, cc[0].as_deref()); turn83(rig, &mut p, if on84() { -card84(y) } else { -y }); } // move83: body back onto the aim (move84: cardinal = legs exactly along the move)
                        acc += w;
                        cm = Some(match cm { None => p, Some(q) => blend_local(&q, &p, w / acc) });
                    }
                    if let (Some(a), Some(b)) = (mv.as_ref(), cm.as_ref()) { mv = Some(blend_local(a, b, cw)); }
                }
                let crf = if cw > 0.5 { (cc[3].clone(), cc[1].clone()) } else { (None, None) }; // move83: crouch walk reload / crouch fire
                if let Some(mut mv) = mv {
                    // upper body: reload while moving = retail 'walk reload' (relmv) clip; fire = additive recoil cycle
                    if g.reload > 0. && let Some(c) = crf.0.as_ref().or(st.clips.get(&relmv)) {
                        let d = c.duration().max(1e-3);
                        let p = c.sample_local_trs(rig, (d - g.reload.min(d)).clamp(0., d * 0.999));
                        for (i, (m, q)) in mv.iter_mut().zip(&p).enumerate() { if st.upper.get(i).copied().unwrap_or(false) { m.0 = q.0; } }
                    } else if let Some(cf) = crf.1.as_ref() && st.fw > 0. { // move83: crouch fire recoil cycle on the fire clock
                        let f0 = cf.sample_local_trs(rig, 0.0);
                        let fp = cf.sample_local_trs(rig, (st.fc / fdur).clamp(0., 0.999) * cf.duration());
                        for (i, ((m, q), q0)) in mv.iter_mut().zip(&fp).zip(&f0).enumerate() {
                            if !st.upper.get(i).copied().unwrap_or(false) { continue; }
                            let d = (q0.0.inverse() * q.0).normalize();
                            m.0 = (m.0 * Quat::IDENTITY.slerp(d, st.fw)).normalize();
                        }
                    } else if let (Some(fp), Some(c)) = (fpose.as_ref(), fire) && st.fw > 0. {
                        let f0 = c.sample_local_trs(rig, 0.0);
                        for (i, ((m, q), q0)) in mv.iter_mut().zip(fp).zip(&f0).enumerate() {
                            if !st.upper.get(i).copied().unwrap_or(false) { continue; }
                            let d = (q0.0.inverse() * q.0).normalize();
                            m.0 = (m.0 * Quat::IDENTITY.slerp(d, st.fw)).normalize();
                        }
                    }
                    pose = blend_local(&pose, &mv, st.mw);
                }
            }
        }
        if log82() {
            st.log_t += dt;
            if st.log_t >= 0.1 { st.log_t = 0.; log::info!("move82 pose: ready {} rw {:.2} mw {:.2} speed {speed:.2} vel ({:.2} {:.2}) facing {:.0} ph {:.2} fire fc {:.3}/{fdur:.2} fw {:.2} reload {:.2} clips {} | move83 crouch {} cw {:.2} air {} aw {:.2} cset {:?}", g.ready, st.rw, st.mw, g.vel.x, g.vel.z, facing.to_degrees(), st.ph, st.fc, st.fw, g.reload, st.clips.len(), st.crouched83, st.cw, st.air83, st.aw, cset.as_ref().map(|c| [c[0].as_str(), c[1].as_str(), c[4].as_str()])); }
        }
        // move83: airborne = jump / air legs of the base pose (sr2_player jump + move67 air loops), ready upper body (Spine subtree)
        if st.aw > 0. {
            let mut ap = base.clone();
            for (i, (a, p)) in ap.iter_mut().zip(&pose).enumerate() { if st.upper.get(i).copied().unwrap_or(false) { *a = *p; } }
            pose = blend_local(&pose, &ap, st.aw);
        }
        if st.rw >= 1. { pose } else { blend_local(&base, &pose, st.rw) }
    })
}

// ---------------------------------------------------------------- move84 (session 84)

/// move84: nearest multiple of 90 deg of a measured clip yaw. Retail directional ready clips (GML1 'walk/run ready left/right/back',
/// 'crouch wlk rdy *') all travel along their root +Z (probe 10300: root_t z only) with the body turned (gun hand yaw vs the stance
/// clip: lft +84..87, rgt -86..-89, bck -163..171 deg, VERIFIED 10423 log). Turning the clip by exactly -90 / +90 / 180 makes the
/// legs travel along the move direction relative to the aim (dir2 angles) and puts the gun back within a few deg of the stance
/// (residual: aim81/aim83 spine turn). move83 ALIGN=all turned by the measured yaw = legs 3-17 deg off the move (foot slip).
fn card84(y: f32) -> f32 { (y / std::f32::consts::FRAC_PI_2).round() * std::f32::consts::FRAC_PI_2 }
/// move84: STILWATER_MOVE84_TURN=1 (OPT-IN, default OFF): retail 'stand ready shuffle' legs while turning in place. 10562: the shuffle
/// clips turn the pelvis only 9.6 (lft) / 0.1 (rgt) deg per cycle = settle steps, not turn clips -> driven by the turn rate they jitter
/// (planted-foot slip 6-8 m/s vs 0.3-0.5 m/s with the plain rigid turn). Kept for experiments only.
fn turn84_on() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_MOVE84_TURN").is_ok_and(|v| v.trim() == "1")) }
/// move84: yaw (rad, rig space) of the Pelvis at `t` relative to t = 0 of `c` (shuffle clips turn the body while stepping).
fn pelvis_yaw84(rig: &sr_anim::Rig, c: &Sr2Clip, t: f32) -> f32 {
    let Some(pb) = rig.find("Pelvis") else { return 0. };
    let y = |t: f32| { let g = sr_anim::sr2_pose::global_from_local(rig, &c.sample_local_trs(rig, t)); g.get(pb).map_or(0., |m| { let d = Quat::from_mat4(m).normalize() * Vec3::Z; d.x.atan2(d.z) }) };
    wrap(y(t) - y(0.))
}
/// move84: aiming and turning the mouse while standing: the body facing follows the aim every frame (pose70), which rotated the
/// planted feet rigidly (foot slide). Retail GML1 'stand ready shuffle left / right' (ak: gml1_ak_rd_sttle_lft / _rgt) steps
/// the legs: phase advances by the turned angle / the clip's own pelvis turn, the pelvis turn of the clip is taken back out of the
/// root (the body yaw comes from the facing), legs + pelvis blended in by the turn rate (0.6 -> 1.6 rad/s, GUESSED).
fn turn84(st: &mut St, rig: &sr_anim::Rig, group: &str, mut pose: Vec<(Quat, Vec3)>, facing: f32, mirror: bool, dt: f32) -> Vec<(Quat, Vec3)> {
    let df = st.face84.map_or(0., |f| wrap(facing - f));
    st.face84 = Some(facing);
    if dt <= 0. { return pose; }
    let r = (df / dt).clamp(-12., 12.);
    st.rate84 += (r - st.rate84) * (dt * 12.).min(1.);
    let names = [clip83(group, "stand ready shuffle left"), clip83(group, "stand ready shuffle right")];
    let ns: Vec<String> = names.iter().flatten().cloned().collect();
    if !ns.is_empty() { want(st, rig, &ns); }
    let rig_rate = if mirror { -st.rate84 } else { st.rate84 }; // mirror51: rig X flipped -> rig yaw turns the other way
    let moving = st.mw > 0.3;
    let goal = if moving { 0. } else { ((rig_rate.abs() - 0.6) / 1.0).clamp(0., 1.) };
    // pick the clip whose own pelvis turn has the sign of the rig-space turn
    let mut pick: Option<(Arc<Sr2Clip>, f32)> = None;
    for n in names.iter().flatten() {
        let Some(c) = st.clips.get(n).cloned() else { continue };
        let k = format!("{n}|turn84");
        let th = match st.yaw83.get(&k) { Some(v) => *v, None => { let v = pelvis_yaw84(rig, &c, c.duration() * 0.999); log::info!("move84: shuffle clip {n} dur {:.2} pelvis turn {:.1} deg", c.duration(), v.to_degrees()); st.yaw83.insert(k, v); v } };
        if th.abs() > 0.05 && th.signum() == rig_rate.signum() && rig_rate.abs() > 0.05 { pick = Some((c, th)); }
    }
    if pick.is_none() && st.tw84 <= 0. { st.tw84 = 0.; return pose; }
    let tg = if pick.is_some() { goal } else { 0. };
    st.tw84 += (tg - st.tw84).clamp(-dt / 0.15, dt / 0.15);
    if let Some((c, th)) = pick.as_ref() {
        st.tdir84 = th.signum();
        st.tph84 = (st.tph84 + (rig_rate * dt / th).max(0.)).rem_euclid(1.);
        if log84() { st.log84_t += dt; if st.log84_t >= 0.25 { st.log84_t = 0.; log::info!("move84 turn: rate {:.2} rad/s (rig {:.2}) clip {} th {:.0} ph {:.2} w {:.2}", st.rate84, rig_rate, c.name, th.to_degrees(), st.tph84, st.tw84); } }
        if st.tw84 > 0. {
            let t = st.tph84 * c.duration() * 0.999;
            let mut p = c.sample_local_trs(rig, t);
            turn83(rig, &mut p, -pelvis_yaw84(rig, c, t));
            for (i, (a, b)) in pose.iter_mut().zip(&p).enumerate() {
                if st.upper.get(i).copied().unwrap_or(false) { continue; }
                a.0 = a.0.slerp(b.0, st.tw84).normalize(); a.1 = a.1.lerp(b.1, st.tw84);
            }
        }
    }
    pose
}

/// move84: sr2_player: base locomotion state (Sr2PedState Walk / Run / Sprint) + its clip phase for the unready armed upper body.
pub(crate) fn set_base84(kind: u8, phase: f32) { S.with(|s| s.borrow_mut().base84 = (kind, phase)); }
/// move84: gun held but lowered + moving: retail GML1 group 'walk' / 'run' / 'sprint' (ak: gml1_ak_walk / gml1_ak_jog / gml1_ak_sprint,
/// pistol: run gml1_ps_jog) upper body (Spine subtree) at the base locomotion phase; legs / pelvis / start-stop layers stay the base.
fn unready84(st: &mut St, rig: &sr_anim::Rig, group: &str, mut base: Vec<(Quat, Vec3)>, speed: f32, dt: f32) -> Vec<(Quat, Vec3)> {
    let (kind, ph) = st.base84;
    let id = match kind { 1 => "walk", 2 => "run", 3 => "sprint", _ => "" };
    let name = if id.is_empty() { None } else { clip83(group, id) };
    if let Some(n) = name.as_ref() { want(st, rig, std::slice::from_ref(n)); }
    let c = name.as_ref().and_then(|n| st.clips.get(n).cloned());
    let goal = if c.is_some() && speed > 0.3 { 1. } else { 0. };
    st.uw84 += (goal - st.uw84).clamp(-dt / 0.2, dt / 0.2);
    if log84() { st.log84_t += dt; if st.log84_t >= 0.5 { st.log84_t = 0.; log::info!("move84 unready: base kind {kind} ph {ph:.2} clip {:?} loaded {} uw {:.2} speed {speed:.2}", name, c.is_some(), st.uw84); } }
    if st.uw84 <= 0. { return base; }
    let Some(c) = c else { return base };
    let p = c.sample_local_trs(rig, ph.rem_euclid(1.) * c.duration() * 0.999);
    for (i, (b, q)) in base.iter_mut().zip(&p).enumerate() {
        if st.upper.get(i).copied().unwrap_or(false) { b.0 = b.0.slerp(q.0, st.uw84).normalize(); b.1 = b.1.lerp(q.1, st.uw84); }
    }
    base
}
/// move84: STILWATER_MOVE84 (=0 = move83 behaviour). See docs/agent_notes/move84.md.
pub(crate) fn on84() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| on() && std::env::var("STILWATER_MOVE84").map_or(true, |v| v.trim() != "0")) }
/// move84 QA: STILWATER_MOVE84_LOG=1 = foot slip / torso twist log every 0.5 s (sr2_player after aim81).
pub(crate) fn vel84() -> Vec3 { crate::sr2_gun70::vel84() }
pub(crate) fn log84() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_MOVE84_LOG").is_ok_and(|v| v.trim() == "1")) }
/// move84 QA: STILWATER_QA_BURST84 = "a-b@e,c-d@f" -> screenshot every e s while a <= t < b (sr2_qa55, 1 line).
pub(crate) fn burst84(t: f32) -> Option<f32> {
    static B: std::sync::OnceLock<Vec<(f32, f32, f32)>> = std::sync::OnceLock::new();
    let b = B.get_or_init(|| std::env::var("STILWATER_QA_BURST84").unwrap_or_default().split(',').filter_map(|x| { let (r, e) = x.split_once('@')?; let (a, b) = r.split_once('-')?; Some((a.trim().parse().ok()?, b.trim().parse().ok()?, e.trim().parse().ok()?)) }).collect());
    b.iter().find(|(a, bb, _)| t >= *a && t < *bb).map(|x| x.2.max(0.02))
}
#[derive(Default)]
struct Slip84 { prev: [Option<Vec3>; 2], low: usize, t: f32, n: f32, spd: f32, slip: f32, slip_n: f32, slip_max: f32, tw: f32, tw_max: f32, hv: f32, hv_n: f32, sa: f32 }
thread_local! { static SL84: RefCell<Slip84> = RefCell::new(Slip84::default()); }
/// move84 QA: planted (lower) foot world slip speed, shoulder-line vs hip-line twist, hip forward vs velocity, shoulders vs facing.
pub(crate) fn slip84(rig: &sr_anim::Rig, g: &[glam::Mat4], transform: glam::Mat4, mirror: bool, dt: f32, vel: Vec3, facing: f32) {
    if dt <= 0. { return; }
    let w = |n: &str| -> Option<Vec3> { let b = rig.find(n)?; let mut p = g.get(b)?.w_axis.truncate(); if mirror { p.x = -p.x; } Some(transform.transform_point3(p)) };
    let (Some(lf), Some(rf), Some(lt), Some(rt), Some(ls), Some(rs)) = (w("L-Foot"), w("R-Foot"), w("L-Thigh"), w("R-Thigh"), w("L-UpperArmTwist1"), w("R-UpperArmTwist1")) else { return };
    let yaw = |v: Vec3| v.x.atan2(v.z);
    let hip = yaw(Vec3::new(rt.x - lt.x, 0., rt.z - lt.z));
    let sh = yaw(Vec3::new(rs.x - ls.x, 0., rs.z - ls.z));
    SL84.with(|s| {
        let s = &mut *s.borrow_mut();
        let feet = [lf, rf];
        let low = if lf.y <= rf.y { 0 } else { 1 };
        if low == s.low && let Some(p) = s.prev[low] { let d = Vec3::new(feet[low].x - p.x, 0., feet[low].z - p.z).length() / dt; s.slip += d * dt; s.slip_n += dt; s.slip_max = s.slip_max.max(d); }
        s.low = low; s.prev = [Some(lf), Some(rf)];
        let tw = wrap(sh - hip).abs().to_degrees();
        s.tw += tw * dt; s.tw_max = s.tw_max.max(tw);
        let hv = Vec3::new(vel.x, 0., vel.z);
        if hv.length() > 0.5 { // hip line perpendicular (either side) vs the velocity: 0 = legs run along the move, 90 = sideways
            let d = wrap(yaw(hv) - hip).abs().to_degrees(); let d = (d - 90.).abs(); s.hv += (90. - d).abs() * dt; s.hv_n += dt; }
        let fdir = facing + std::f32::consts::FRAC_PI_2; // facing 0 = -Z; shoulder line perpendicular to the facing
        let a = wrap(sh - fdir).abs().to_degrees(); s.sa += a.min(180. - a) * dt;
        s.spd += hv.length() * dt; s.t += dt; s.n += 1.;
        if s.t >= 0.5 {
            log::info!("move84 slip: speed {:.2} planted-foot slip mean {:.2} max {:.2} m/s | twist sh-hip mean {:.0} max {:.0} deg | hips-vs-vel {:.0} deg | shoulders-vs-aim {:.0} deg", s.spd / s.t, s.slip / s.slip_n.max(1e-3), s.slip_max, s.tw / s.t, s.tw_max, if s.hv_n > 0. { s.hv / s.hv_n } else { -1. }, s.sa / s.t);
            *s = Slip84 { prev: s.prev, low: s.low, ..Default::default() };
        }
    });
}

#[cfg(test)]
mod probe {
    use sr_anim::sr2_pose::Sr2Clip;
    /// move82: offline probe (cargo test -p stilwater move82_probe -- --ignored --nocapture): retail GML1 gun anim states
    /// (ak / pistol groups), clip durations, root speeds, animated bones (upper body only?), loop seam.
    #[test]
    #[ignore = "requires the retail SR2 PC install"]
    fn move82_probe() {
        let rig = crate::sr2_peds::load_rig2().expect("rig");
        for (i, b) in rig.bones.iter().enumerate() { println!("move82 bone {i} {} parent {:?}", b.name, b.parent); }
        let inst = sr_formats::sr2_tables::Sr2Install::find_default().expect("install");
        let mut names: Vec<String> = Vec::new();
        if let Ok(x) = inst.xtbl("GML1") {
            for set in x.records() {
                let Some(gs) = set.child("Groups") else { continue };
                for g in gs.children_named("Group") {
                    let Some(name) = g.get("group") else { continue };
                    let ln = name.to_ascii_lowercase();
                    if !matches!(ln.as_str(), "ak" | "pistol" | "smg" | "shot gun") { continue; }
                    for (sec, item) in [("States", "State"), ("Actions", "Action")] {
                        let Some(s) = g.child(sec) else { continue };
                        for st in s.children_named(item) {
                            let (Some(id), Some(f)) = (st.get("ID"), st.get("Animation/Filename")) else { continue };
                            let clip = f.trim().trim_end_matches(".animx").trim_end_matches(".ANIMX").to_ascii_lowercase();
                            println!("move82 gml1 {ln} {item} '{}' -> {clip} | blend {:?} upper {:?} layer {:?}", id.trim(), st.get("Blend_Time").or(st.get("Animation/Blend_Time")), st.get("Upper_Body").or(st.get("Animation/Upper_Body")), st.get("Layer").or(st.get("Animation/Layer")));
                            if !names.contains(&clip) { names.push(clip); }
                        }
                    }
                }
            }
        } else { println!("move82: GML1 MISSING"); }
        let dir = sr_formats::sr2_vpp::find_sr2_install().expect("SR2 install");
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("anims");
        for n in ["gml1_ak_rd", "gml1_ak_rd_fire", "gml1_ak_rd_runfr", "gml1_ak_rd_runfr_bck", "gml1_ak_rd_runfr_lft", "gml1_ak_rd_runfr_rgt", "gml1_ps_rd", "gml1_ps_rd_fire", "gml1_ps_rd_runfr", "gml1_ps_rd_runfr_bck"] { if !names.iter().any(|x| x == n) { names.push(n.to_string()); } }
        for n in &names {
            if !(n.contains("_ak_") || n.contains("_ps_") || n.contains("_ar_") || n.contains("_smg") || n.contains("_sg_")) { continue; }
            let Some(e) = v.find(&format!("{n}.anim_pc")) else { println!("move82 clip {n}: MISSING"); continue };
            let d = v.read(e).unwrap();
            let Ok(c) = Sr2Clip::parse(n, &d, &rig) else { println!("move82 clip {n}: PARSE FAIL"); continue };
            let dur = c.duration();
            let anim: Vec<&str> = c.anim.tracks.iter().enumerate().filter(|(_, t)| t.as_ref().is_some_and(|t| t.rotations.len() > 1 || t.positions.len() > 1)).map(|(i, _)| rig.bones[i].name.as_str()).collect();
            let a = c.sample_local_trs(&rig, 0.0);
            let b = c.sample_local_trs(&rig, dur * 0.999);
            let seam = a.iter().zip(&b).map(|(x, y)| x.0.angle_between(y.0)).fold(0f32, f32::max).to_degrees();
            let t = c.anim.root_motion_translation;
            println!("move82 clip {n}: dur {dur:.3} root_speed {:.2} root_t ({:.2},{:.2},{:.2}) mapped {} animated {} seam {seam:.1} deg | {:?}", c.root_speed, t.x, t.y, t.z, c.mapped, anim.len(), anim.iter().take(80).collect::<Vec<_>>());
        }
    }
}
