// SPDX-License-Identifier: Apache-2.0
//! GUNAI123 (session 123, USER priority #113 "rival gang members in a fight"): armed mission gang members fight like
//! retail gunmen instead of standing still with their arms down while tracers leave their hand.
//!
//! USER s123 (00:47 local): "Gang behavior needs to be FIXED ... it's just not fun & pretty ugly" -> enemy gangs in a fight.
//! SEEN (coord123 job render12 12602, tss02 docks, out/s123/coord/tss02_sheet.jpg): a Los Carnales gunman fires a tracer while
//! standing in the plain idle (arms down, pistol by the leg). Code before: run straight at the player (through walls) to
//! ENGAGE 12 m, then stand in Locomotion::Idle and fire; bullet hit = the MELEE flinch (fists stance).
//!
//! RETAIL CLIPS (VERIFIED names in extracted/packfiles/preload.vpp_xbox2, GML1 Pistol group): gml1_ps_rd (ready / aim stance),
//! gml1_ps_rd_fire / _b / _c, gml1_ps_rd_flnch_{frn,bck,lft,rgt}, gml1_ps_rd_walk / _bck / _lft / _rgt, gml1_ps_rd_jog,
//! gml1_ps_rd_rload. (Also there, not used yet: crouch gml1_ps_cr*, cover gml1_ps_cv, settle gml1_ps_rd_sttle_*.)
//!
//! NOW (STILWATER_GUNAI123, default ON, =0 = old):
//! - engaged gunmen hold the ready stance aimed at the player; every shot plays a retail fire clip on the upper body;
//! - they advance (jog) only while they cannot see the player or are far, then fight at 6-16 m: strafe left / right / pause
//!   with the retail ready walks by move direction, back off when the player is closer than 5 m;
//! - walls stop / deflect their steps (follow115 wall_step) - they no longer walk through the city; a blocked strafe turns round;
//! - armed gunmen keep 2 m apart (the police39 spacing, now for every gang);
//! - bullet hit = the pistol weapon-group flinch by hit side (no fire during it, no stepping);
//! - reload after MAG123 shots (retail clip, no fire meanwhile).
//! GUESSED: distances, strafe timings, magazine size, hit-side naming, the upper-body mask (Spine and below).
use glam::{Mat4, Vec3};

/// CROUCH123 (#113): gunmen holding position crouch (60 %, GUESSED) in the retail crouch stance and fire with the crouch fire clip.
/// STILWATER_CROUCH123=0 = always standing.
pub fn crouch123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CROUCH123").map_or(true, |v| v.trim() != "0"))
}

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let v = std::env::var("STILWATER_GUNAI123").map_or(true, |v| v.trim() != "0");
        log::info!("gunai123: mission gunmen {}", if v { "ON (retail pistol stance / fire / strafe / flinch, walls block)" } else { "OFF (STILWATER_GUNAI123=0, old idle shooters)" });
        v
    })
}

/// Shots before a reload (GUESSED; retail pistol magazines are 12-15, gang AI reloads earlier).
pub const MAG123: u32 = 8;
/// gang175: retail beretta / glock magazine 12 (weapons.xtbl VERIFIED).
fn mag175() -> u32 { if crate::gang175::gangfight175_on() { 12 } else { MAG123 } }
/// Fight band (m, GUESSED): closer -> back off, farther -> advance.
pub const NEAR123: f32 = 5.0;
pub const FAR123: f32 = 16.0;
const WALK123: f32 = 1.4;
const JOG123: f32 = 3.4;
const AIM_IN123: f32 = 0.2; // s to raise the gun (GUESSED)

#[derive(Clone, Default)]
pub struct GunClips {
    pub rd: Option<sr_anim::Anim>,
    pub fire: Vec<sr_anim::Anim>,
    /// front, back, left, right
    pub flinch: [Option<sr_anim::Anim>; 4],
    /// forward, back, left, right
    pub walk: [Option<sr_anim::Anim>; 4],
    pub jog: Option<sr_anim::Anim>,
    pub reload: Option<sr_anim::Anim>,
    /// crouch stance + crouch fire (retail gml1_ps_cr / gml1_ps_cr_fire, VERIFIED names)
    pub cr: Option<sr_anim::Anim>,
    pub cr_fire: Option<sr_anim::Anim>,
    /// AK123: the rifle set (None = pistol clips for every gun)
    pub ak: Option<Box<GunClips>>,
    /// mis178 NPCGUN178: rocket launcher and sniper rifle sets (retail gml1_rl_* / gml1_sr_*), mission gunmen only
    pub rl178: Option<Box<GunClips>>,
    pub sr178: Option<Box<GunClips>>,
    /// gang124 COVER124: retail cover stance gml1_{ps,ak}_cv (VERIFIED name in preload.vpp_xbox2), crouched behind cover
    pub cv: Option<sr_anim::Anim>,
    /// gang124 VAULT124: retail gml1_bs_jr_jump (followers hop a low wall after the player)
    pub hop: Option<sr_anim::Anim>,
    /// climb135 FENCE135: player climb clips for followers over a fence [grip low/med/hi, climb low/med/hi, air] (empty = off)
    pub fence135: Vec<sr_anim::Anim>,
}

impl GunClips {
    pub fn ready(&self) -> bool { self.rd.is_some() }
    /// The set for this gun (rifle -> AK set when loaded).
    /// mis178 NPCGUN178: the set for an arm kind (npcgun178::PISTOL ..).
    pub fn for178(&self, kind: u8) -> &GunClips {
        use crate::mission::npcgun178 as n;
        match kind { n::RIFLE => self.ak.as_deref(), n::ROCKET => self.rl178.as_deref(), n::SNIPER => self.sr178.as_deref(), _ => None }.unwrap_or(self)
    }
    pub fn for_gun(&self, rifle: bool) -> &GunClips { if rifle { self.ak.as_deref().unwrap_or(self) } else { self } }
}

pub fn load(assets: &sr_character::Assets) -> GunClips {
    let mut g = load_with(|n| match assets.anim(n) {
        Ok(a) => Some(a),
        Err(e) => { log::warn!("gunai123: clip {n}: {e}"); None }
    });
    if on() && crate::mission::npcgun178::on() {
        let mut get = |n: &str| assets.anim(n).ok();
        for (w, slot) in [("rl", &mut g.rl178), ("sr", &mut g.sr178)] { let s = load_set(&mut get, w); if s.ready() { *slot = Some(Box::new(s)); } }
    }
    if vault124_on() { g.hop = assets.anim("gml1_bs_jr_jump").ok(); log::info!("vault124: hop clip gml1_bs_jr_jump {}", g.hop.is_some()); } // gang124
    if crate::fence135::on() { // climb135 FENCE135
        let n = ["gml1_bs_jm_to_gr_low", "gml1_bs_jm_to_gr_med", "gml1_bs_jm_to_gr_hi", "gml1_bs_gr_sd_low", "gml1_bs_gr_sd_med", "gml1_bs_gr_sd_hi", "gml1_bs_jm_air"];
        let v: Vec<sr_anim::Anim> = n.iter().filter_map(|c| assets.anim(c).ok()).collect();
        log::info!("fence135: follower climb clips {}/{}", v.len(), n.len());
        if v.len() == n.len() { g.fence135 = v; }
    }
    g
}

/// Same with any clip source (street peds: ped_react::Clips::load).
pub fn load_with(mut get: impl FnMut(&str) -> Option<sr_anim::Anim>) -> GunClips {
    if !on() { return GunClips::default(); }
    let mut g = load_set(&mut get, "ps");
    // AK123: rifle gunmen (street ak47 gang members) use the retail GML1 Rifle set (VERIFIED names in preload.vpp_xbox2).
    if ak123_on() { let a = load_set(&mut get, "ak"); if a.ready() { g.ak = Some(Box::new(a)); } }
    g
}

/// AK123 (#113): street rifle gunmen in the retail AK stance (STILWATER_AK123=0 = the pistol stance for every gun).
pub fn ak123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AK123").map_or(true, |v| v.trim() != "0"))
}

fn load_set(get: &mut impl FnMut(&str) -> Option<sr_anim::Anim>, w: &str) -> GunClips {
    let mut g = GunClips::default();
    let mut n = |s: &str| get(&format!("gml1_{w}_{s}"));
    g.rd = n("rd");
    g.fire = ["rd_fire", "rd_fire_b", "rd_fire_c"].iter().filter_map(|s| n(s)).collect();
    for (i, s) in ["rd_flnch_frn", "rd_flnch_bck", "rd_flnch_lft", "rd_flnch_rgt"].iter().enumerate() { g.flinch[i] = n(s); }
    for (i, s) in ["rd_walk", "rd_walk_bck", "rd_walk_lft", "rd_walk_rgt"].iter().enumerate() { g.walk[i] = n(s); }
    g.jog = n("rd_jog");
    g.reload = n("rd_rload");
    if crouch123_on() { g.cr = n("cr"); g.cr_fire = n("cr_fire"); }
    if cover124_on() { g.cv = n("cv"); } // gang124 COVER124
    log::info!("gunai123: {w} clips ready {} fire {} flinch {} walk {} jog {} reload {} crouch {} crouch fire {}", g.rd.is_some(), g.fire.len(), g.flinch.iter().flatten().count(), g.walk.iter().flatten().count(), g.jog.is_some(), g.reload.is_some(), g.cr.is_some(), g.cr_fire.is_some());
    g
}

/// Per-actor gunfight state.
#[derive(Clone, Debug, Default)]
pub struct G123 {
    /// in the gunfight this frame (set by the AI pass, read by the pose pass)
    pub engaged: bool,
    /// stance weight 0..1
    w: f32,
    /// stance / walk clock
    t: f32,
    /// upper-body overlay: (clip kind 0 fire / 1 reload, index, t)
    over: Option<(u8, usize, f32)>,
    pub shots: u32,
    /// mis178 NPCGUN178: magazine of his own weapon (0 = the pistol rule)
    pub mag178: u32,
    /// reload seconds left (no fire)
    pub reload: f32,
    /// strafe: -1 left, 0 hold, +1 right; seconds until the next pick
    strafe: f32,
    strafe_t: f32,
    /// CROUCH123: holding position crouched this strafe pick
    crouch: bool,
    /// crouch weight 0..1
    cw: f32,
    /// world move direction of this frame (pose picks the walk clip)
    pub mv: Vec3,
    /// cached line of sight + its age
    pub los: bool,
    pub los_t: f32,
    logged: bool,
    /// gang124 COVER124: cover spot (feet), phase 0 run there / 1 hidden / 2 popped up to fire, phase clock, search clock,
    /// hide pose weight, re-check clock
    pub cover: Option<Vec3>,
    pub cphase: u8,
    pub ct: f32,
    pub clook: f32,
    hw: f32,
    pub ccheck: f32,
    /// gang124 STREET124: street gunman's own move direction this frame (strafe / back off; None = walker heading)
    pub smv: Option<Vec3>,
}

impl G123 {
    pub fn can_fire(&self, acting: bool) -> bool { !acting && self.reload <= 0.0 && !matches!(self.over, Some((1, _, _))) && !(self.cover.is_some() && self.cphase != 2) } // gang124: no shots while running to / hidden in cover
}

/// Where an engaged gunman wants to go: (direction, speed). `to_p` flat vector to the player.
pub fn steer(g: &mut G123, name: &str, to_p: Vec3, los: bool, leash_ok: bool, home_dir: Vec3, r1: f32, dt: f32) -> (Vec3, f32) {
    g.engaged = true;
    if qa_on() { QA_ENGAGED123.store(true, std::sync::atomic::Ordering::Relaxed); }
    if !g.logged { g.logged = true; log::info!("gunai123: {name} engages ({:.1} m, los {los})", to_p.length()); }
    let flat = to_p.length();
    let fwd = to_p.normalize_or_zero();
    if !leash_ok { g.crouch = false; return (home_dir.normalize_or_zero(), WALK123); }
    if !los || flat > FAR123 {
        g.crouch = false;
        return (fwd, if flat > FAR123 + 6.0 || !los { JOG123 } else { WALK123 });
    }
    if flat < NEAR123 { g.crouch = false; return (-fwd, WALK123); }
    g.strafe_t -= dt;
    if g.strafe_t <= 0.0 {
        g.strafe_t = 1.4 + 2.2 * r1;
        let k = (r1 * 997.0).fract();
        g.strafe = if k < 0.3 { 0.0 } else if k < 0.65 { -1.0 } else { 1.0 };
        g.crouch = g.strafe == 0.0 && crouch123_on() && (r1 * 7.0).fract() < 0.6; // GUESSED: 60 % of the holds are crouched
    }
    let side = Vec3::new(fwd.z, 0.0, -fwd.x);
    (side * g.strafe, if g.strafe == 0.0 { 0.0 } else { WALK123 })
}

/// gang175: walking to the player (no crouch / strafe pick).
pub fn advance175(g: &mut G123) { g.crouch = false; g.strafe_t = 0.0; }

/// A strafe step was blocked by a wall: go the other way next frame.
pub fn blocked(g: &mut G123) { if g.strafe != 0.0 { g.strafe = -g.strafe; g.strafe_t = g.strafe_t.max(0.8); } }

/// play137 MOVEFIRE137 (#189): a party member stops shooting to move: drop the fire overlay and the aim stance at once (no
/// shoot pose blended with a plain walk / run while it fades). A running reload is kept (its own timer).
pub fn drop_fire137(g: &mut G123) {
    if matches!(g.over, Some((0, _, _)) | Some((2, _, _))) { g.over = None; }
    g.w = g.w.min(0.3);
}

/// A shot was fired: start a fire clip; reload after MAG123.
pub fn fired(g: &mut G123, clips: &GunClips, r: f32) {
    g.shots += 1;
    if g.shots >= if g.mag178 > 0 { g.mag178 } else { mag175() } /* mis178 */ && let Some(rl) = &clips.reload {
        g.shots = 0;
        g.reload = rl.duration().max(0.5) + 0.3;
        g.over = Some((1, 0, 0.0));
        return;
    }
    if g.crouch && g.cw > 0.5 && clips.cr_fire.is_some() { g.over = Some((2, 0, 0.0)); return; }
    if !clips.fire.is_empty() { g.over = Some((0, ((r * 7919.0) as usize) % clips.fire.len(), 0.0)); }
}

/// Bullet hit from `from`: the weapon-group flinch by hit side (None = no clip).
pub fn flinch(clips: &GunClips, pos: Vec3, yaw: f32, from: Vec3) -> Option<sr_anim::Anim> {
    let to = Vec3::new(from.x - pos.x, 0.0, from.z - pos.z).normalize_or_zero();
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    let right = Vec3::new(fwd.z, 0.0, -fwd.x);
    let (f, r) = (to.dot(fwd), to.dot(right));
    let side = if f.abs() >= r.abs() { if f >= 0.0 { 0 } else { 1 } } else if r < 0.0 { 2 } else { 3 }; // GUESSED naming
    clips.flinch[side].clone().or_else(|| clips.flinch[0].clone())
}

fn upper_mask(rig: &sr_anim::Rig) -> Vec<bool> {
    (0..rig.bones.len()).map(|i| {
        let mut c = Some(i);
        while let Some(j) = c { if rig.bones[j].name.eq_ignore_ascii_case("spine") { return true; } c = rig.bones[j].parent; }
        false
    }).collect()
}

fn to_local(rig: &sr_anim::Rig, global: &[Mat4]) -> Vec<Mat4> {
    global.iter().enumerate().map(|(i, g)| match rig.bones.get(i).and_then(|b| b.parent) { Some(p) if p < global.len() => global[p].inverse() * *g, _ => *g }).collect()
}

fn mix(a: &Mat4, b: &Mat4, w: f32) -> Mat4 {
    let (sa, ra, ta) = a.to_scale_rotation_translation();
    let (sb, rb, tb) = b.to_scale_rotation_translation();
    Mat4::from_scale_rotation_translation(sa.lerp(sb, w), ra.slerp(rb, w), ta.lerp(tb, w))
}

/// aim126 GANGWALK126 (#135): STILWATER_GANGWALK126=0 = old (mirrored strafe clips, fixed clip rate).
pub fn gangwalk126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GANGWALK126").map_or(true, |v| v.trim() != "0"))
}

/// Model-space pose of a gunman: `base` = its locomotion pose. Returns `base` untouched when not engaged and lowered.
pub fn pose(clips: &GunClips, rig: &sr_anim::Rig, g: &mut G123, speed: f32, yaw: f32, base: Vec<Mat4>, dt: f32) -> Vec<Mat4> {
    let dt = dt.clamp(0.0, 0.1);
    g.reload = (g.reload - dt).max(0.0);
    let target = if g.engaged { 1.0 } else { 0.0 };
    g.w = if target > g.w { (g.w + dt / AIM_IN123).min(1.0) } else { (g.w - dt / 0.35).max(0.0) };
    if g.w <= 0.0 || base.is_empty() { g.over = None; return base; }
    let Some(rd) = &clips.rd else { return base };
    // stance / directional ready walk
    let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
    // aim126 GANGWALK126 (#135 USER s125b 'gang members moonwalk when backing off / strafing while shooting'): the model is
    // Ry(yaw) x the rig X mirror (actors.rs l.2002 '-v.x'), so the character's RIGHT is (-fwd.z, 0, fwd.x); the old vector was his
    // LEFT -> a gunman stepping right played rd_walk_lft (feet stepping the other way). The clip rate now follows the clip's own
    // root-motion speed (as the player's ready walk, combat.rs ready_pose33) instead of fixed 1.4 / 3.4 m/s for every direction.
    // STILWATER_GANGWALK126=0 = old.
    let gw = gangwalk126_on();
    let right = if gw { Vec3::new(-fwd.z, 0.0, fwd.x) } else { Vec3::new(fwd.z, 0.0, -fwd.x) };
    let (f, r) = (g.mv.dot(fwd), g.mv.dot(right));
    let clip = if speed < 0.1 { rd } else if speed > 2.5 && f > 0.5 { clips.jog.as_ref().unwrap_or(rd) } else {
        let k = if f.abs() >= r.abs() { if f >= 0.0 { 0 } else { 1 } } else if r < 0.0 { 2 } else { 3 };
        clips.walk[k].as_ref().or(clips.walk[0].as_ref()).unwrap_or(rd)
    };
    let cs = clip.root_motion_translation.length() / clip.duration().max(1e-3);
    // verify127 (#135 measure, QA env STILWATER_GANGWALK127_QA only): angle between the gunman's real move direction and the chosen
    // clip's root motion in world (model = Ry(yaw) x rig X mirror, actors.rs). cos ~ +1 = feet step the way he moves, ~ -1 = moonwalk.
    if speed > 0.3 && g.mv.length() > 0.1 && std::env::var("STILWATER_GANGWALK127_QA").is_ok_and(|v| v.trim() == "1") {
        let rm = clip.root_motion_translation;
        let wv = glam::Quat::from_rotation_y(yaw) * Vec3::new(-rm.x, 0.0, rm.z);
        if wv.length() > 1e-3 {
            let c = wv.normalize().dot(g.mv.with_y(0.0).normalize_or_zero());
            static ST127: std::sync::Mutex<(u32, f32, u32, [u32; 5])> = std::sync::Mutex::new((0, 0.0, 0, [0; 5]));
            if let Ok(mut st) = ST127.lock() {
                let k = if speed < 0.1 { 4 } else if speed > 2.5 && f > 0.5 { 4 } else if f.abs() >= r.abs() { if f >= 0.0 { 0 } else { 1 } } else if r < 0.0 { 2 } else { 3 };
                st.0 += 1; st.1 += c; if c < 0.0 { st.2 += 1; } st.3[k] += 1;
                if st.0 % 300 == 0 { log::info!("gangwalk127 QA: {} moving samples, mean cos(move, clip root) {:.2}, backwards {:.0}%, clips fwd/bck/lft/rgt/jog {:?}", st.0, st.1 / st.0 as f32, 100.0 * st.2 as f32 / st.0 as f32, st.3); }
            }
        }
    }
    let rate = if speed < 0.1 { 1.0 } else if gw && cs > 0.1 { (speed / cs).clamp(0.5, 2.0) } else { (speed / if speed > 2.5 { JOG123 } else { WALK123 }).clamp(0.6, 1.6) };
    g.t = (g.t + dt * rate).rem_euclid(clip.duration().max(0.05));
    let mut stance = clip.sample(rig, g.t);
    if stance.len() != base.len() { return base; }
    let want_c = if g.crouch && speed < 0.1 && g.engaged { 1.0 } else { 0.0 };
    g.cw = if want_c > g.cw { (g.cw + dt / 0.25).min(1.0) } else { (g.cw - dt / 0.2).max(0.0) };
    if g.cw > 0.0 && let Some(cr) = &clips.cr {
        // legs + hips from the crouch, upper body stays in the aimed ready stance (the retail crouch idle holds the gun low)
        let c = cr.sample(rig, (g.t).rem_euclid(cr.duration().max(0.05)));
        if c.len() == stance.len() {
            let mask = upper_mask(rig);
            let mut ls = to_local(rig, &stance);
            let lc = to_local(rig, &c);
            for i in 0..ls.len() { if !mask[i] { ls[i] = mix(&ls[i], &lc[i], g.cw); } }
            stance = sr_anim::to_global(rig, &ls);
        }
    }
    // gang124 COVER124: hidden in cover = the whole body in the retail cover stance (cv, else the crouch), popped up = aimed stance
    let want_h = if g.engaged && g.cover.is_some() && g.cphase == 1 && speed < 0.1 { 1.0 } else { 0.0 };
    g.hw = if want_h > g.hw { (g.hw + dt / 0.22).min(1.0) } else { (g.hw - dt / 0.18).max(0.0) };
    if g.hw > 0.0 && let Some(hc) = cover_clip124(clips) {
        let h = hc.sample(rig, g.t.rem_euclid(hc.duration().max(0.05)));
        if h.len() == stance.len() { stance = stance.iter().zip(&h).map(|(a, b)| mix(a, b, g.hw)).collect(); }
    }
    let mut global: Vec<Mat4> = base.iter().zip(&stance).map(|(a, b)| mix(a, b, g.w)).collect();
    // upper-body fire / reload overlay
    if let Some((kind, idx, t)) = g.over.as_mut() {
        *t += dt;
        let an = match *kind { 0 => clips.fire.get(*idx), 2 => clips.cr_fire.as_ref(), _ => clips.reload.as_ref() };
        match an {
            Some(an) if *t < an.duration().max(0.05) => {
                let d = an.duration().max(0.05);
                let w = ((*t / 0.05).min((d - *t) / 0.08)).clamp(0.0, 1.0) * g.w;
                let over = an.sample(rig, *t);
                if over.len() == global.len() {
                    let mask = upper_mask(rig);
                    let mut lb = to_local(rig, &global);
                    let lo = to_local(rig, &over);
                    for i in 0..lb.len() { if mask[i] { lb[i] = mix(&lb[i], &lo[i], w); } }
                    global = sr_anim::to_global(rig, &lb);
                }
            }
            _ => g.over = None,
        }
    }
    global
}

/// QA (STILWATER_GUNAI123_QA set): nearest engaged gunman this frame (pos, player pos) -> render camera beside him.
static QACAM123: std::sync::Mutex<Option<(Vec3, Vec3, f32)>> = std::sync::Mutex::new(None);
pub fn qa_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUNAI123_QA").is_ok_and(|v| v.trim().parse::<f32>().is_ok_and(|x| x > 0.0)))
}
/// Called by the AI for every engaged gunman (QA only).
pub fn qa_note(pos: Vec3, ppos: Vec3) {
    if !qa_on() || ally_qa124() { return; } // gang124: STILWATER_ALLY124_QA=1 -> camera on allies only
    qa_push124(pos, ppos);
}
/// gang124 QA: STILWATER_ALLY124_QA=1 -> the QA camera watches an ally firing (from behind his target).
fn ally_qa124() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALLY124_QA").is_ok_and(|v| v.trim() == "1"))
}
pub fn qa_note_ally124(ally: Vec3, target: Vec3) {
    if !qa_on() || !ally_qa124() { return; }
    QA_ENGAGED123.store(true, std::sync::atomic::Ordering::Relaxed);
    qa_push124(ally, target);
}
fn qa_push124(pos: Vec3, ppos: Vec3) {
    let d = (pos - ppos).length();
    if let Ok(mut c) = QACAM123.lock() && c.is_none_or(|x| d < x.2 || x.0.distance(pos) < 0.5) { *c = Some((pos, ppos, d)); }
}
/// Render camera (pos, yaw deg, pitch deg) 3.5 m beside the nearest engaged gunman, looking at him; clears the note.
pub fn qa_cam() -> Option<(Vec3, f32, f32)> {
    if !qa_on() { return None; }
    // loot125 QA (STILWATER_ALLY125_QA=1): camera behind a Saint fighting an NPC (attack(npc, npc)), looking past him at the target
    if std::env::var("STILWATER_ALLY125_QA").is_ok_and(|v| v.trim() == "1") && let Some((a, t)) = QA_ALLY125.lock().ok().and_then(|mut x| x.take()) {
        let to = Vec3::new(t.x - a.x, 0.0, t.z - a.z).normalize_or(Vec3::Z);
        let cam = a - to * 3.0 + Vec3::new(to.z, 0.0, -to.x) * 1.0 + Vec3::Y * 2.2;
        let look = (a + to * 6.0 + Vec3::Y * 1.0) - cam;
        return Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees()));
    }
    if let Some(pel) = QA_RAG123.lock().ok().and_then(|mut r| r.take()) { // a live death ragdoll first
        let cam = pel + Vec3::new(0.6, 3.2, 1.6);
        let look = pel - cam;
        return Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees()));
    }
    let (g, p, _) = QACAM123.lock().ok()?.take()?;
    // verify127 (#135 look): STILWATER_GANGWALK127_QA=1: camera low beside the nearest engaged gunman, side-on to the way he moves
    // (motion from his previous noted spot, smoothed), 3.2 m out at hip height, looking at his legs.
    if std::env::var("STILWATER_GANGWALK127_QA").is_ok_and(|v| v.trim() == "1") {
        static M127: std::sync::Mutex<(Vec3, Vec3)> = std::sync::Mutex::new((Vec3::ZERO, Vec3::ZERO));
        let mut m = M127.lock().ok()?;
        let step = Vec3::new(g.x - m.0.x, 0.0, g.z - m.0.z);
        if step.length() < 0.5 { if step.length() > 1e-3 { m.1 = (m.1 * 0.9 + step.normalize() * 0.1).normalize_or_zero(); } } else { m.1 = Vec3::ZERO; }
        m.0 = g;
        let dir = if m.1.length() > 0.5 { m.1 } else { Vec3::new(p.x - g.x, 0.0, p.z - g.z).normalize_or(Vec3::Z) };
        let side = Vec3::new(dir.z, 0.0, -dir.x);
        let cam = g + side * 3.2 + Vec3::Y * 1.0;
        let look = (g + Vec3::Y * 0.55) - cam;
        return Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees()));
    }
    // gang124 COVER124_QA=1: camera on the player's side of the gunman's cover, 3.2 m out, 2.3 m up, looking down at him
    if std::env::var("STILWATER_COVER124_QA").is_ok_and(|v| v.trim() == "1") {
        let to = Vec3::new(p.x - g.x, 0.0, p.z - g.z).normalize_or(Vec3::Z);
        let cam = g + to * 3.2 + Vec3::new(to.z, 0.0, -to.x) * 0.8 + Vec3::Y * 2.3;
        let look = (g + Vec3::Y * 0.8) - cam;
        return Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees()));
    }
    // over the player's shoulder, looking at the gunman (the player's side is usually open; beside the gunman was often a wall)
    let to = Vec3::new(p.x - g.x, 0.0, p.z - g.z).normalize_or(Vec3::Z);
    let side = Vec3::new(to.z, 0.0, -to.x);
    let cam = p + to * 2.2 + side * 0.8 + Vec3::Y * 2.0;
    let look = (g + Vec3::Y * 1.1) - cam;
    let yaw = (-look.x).atan2(-look.z).to_degrees();
    let pitch = (look.y / look.length().max(1e-3)).asin().to_degrees();
    Some((cam, yaw, pitch))
}
/// QA: any gunman engaged right now (bot holds fire).
pub static QA_ENGAGED123: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// DEATHRAG123 (#113 "gang fights ugly"): killed mission actors (gang members, mission cops) fall as a physics ragdoll from the
/// pose they were in, pushed away from the shooter (ragdoll.rs extra bodies, max 3 at once with bike riders; the rest keep the old
/// one death clip gml1_fl_bk for everyone). Rests after >= 1.4 s still or 6 s, then lies in its last pose. GUESSED push 2.5 m/s
/// (~ glock Ragdoll_Force_Shoot 150 / 77 kg). STILWATER_DEATHRAG123=0 = old.
pub fn deathrag123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DEATHRAG123").map_or(true, |v| v.trim() != "0") && crate::ragdoll::enabled())
}
pub const RAG_PUSH123: f32 = 2.5;

#[derive(Clone, Default)]
pub struct Rag123 {
    /// last rendered alive pose (rig space) + its model matrix
    pub last_global: Vec<Mat4>,
    pub last_model: Mat4,
    /// shooter -> victim (flat), set on the killing hit
    pub hit_dir: Vec3,
    pub tried: bool,
    pub live: bool,
    /// ragdoll pose being drawn (rig space) + model matrix; empty = not a ragdoll
    pub global: Vec<Mat4>,
    pub model: Mat4,
    pub t: f32,
    pub still: f32,
    pub last_pel: Option<Vec3>,
    /// phys131 JIT131: pelvis + time at the start of the current 0.4 s rest window (jitter = moving fast but going nowhere)
    pub anchor131: Option<(Vec3, f32)>,
}
/// QA: pelvis of a live death ragdoll this frame (camera + bot shots).
pub static QA_RAG123: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);
/// loot125 QA: (Saint pos, his NPC target pos) of the last NPC-vs-NPC fighter this frame.
pub static QA_ALLY125: std::sync::Mutex<Option<(Vec3, Vec3)>> = std::sync::Mutex::new(None);
pub static QA_RAGLIVE123: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
mod tests {
    /// gunai123 / AK123 / CROUCH123: every retail clip the gunmen use loads from the real packs (SR1_PACKFILES).
    #[test]
    fn gunai123_retail_clips_load() {
        let Ok(dir) = std::env::var("SR1_PACKFILES") else { return };
        let Ok(packs) = sr_formats::vpp::PackSet::open_dir(dir) else { return };
        let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
        let g = super::load(&assets);
        let ak = g.ak.as_deref().expect("AK set");
        println!("gunai123 test: ps fire {} walk {} cr {} cr_fire {} | ak rd {} fire {} walk {} jog {} reload {}", g.fire.len(), g.walk.iter().flatten().count(), g.cr.is_some(), g.cr_fire.is_some(), ak.rd.is_some(), ak.fire.len(), ak.walk.iter().flatten().count(), ak.jog.is_some(), ak.reload.is_some());
        assert!(g.ready() && g.fire.len() == 3 && g.walk.iter().all(|w| w.is_some()) && g.reload.is_some() && g.cr.is_some() && g.cr_fire.is_some());
        assert!(ak.ready() && !ak.fire.is_empty() && ak.walk.iter().all(|w| w.is_some()) && ak.reload.is_some());
        // #117 USER 'invisible AK gang members': the AK / pistol stance on the real VK_X_M_AK47 body must stay a sane pose
        let c = crate::entities::load_char(&assets, "VK_X_M_AK47").expect("VK_X_M_AK47");
        let rig = &c.ch.rig;
        for pr in ["VK_X_M_AK47", "VK_X_M_Thug1-02", "LC_X_M_Thug1-01"] {
            let Ok(cc) = crate::entities::load_char(&assets, pr) else { println!("gunai123 test body {pr}: LOAD FAILED"); continue };
            println!("gunai123 test body {pr}: rig {} ({} bones) parts {}", cc.ch.rig_name, cc.ch.rig.bones.len(), cc.ch.parts.len());
            for pt in &cc.ch.parts {
                let maxj = pt.vertices.iter().flat_map(|v| v.joints).max().unwrap_or(0);
                let lo = pt.vertices.iter().fold([f32::MAX; 3], |a, v| [a[0].min(v.position[0]), a[1].min(v.position[1]), a[2].min(v.position[2])]);
                let hi = pt.vertices.iter().fold([f32::MIN; 3], |a, v| [a[0].max(v.position[0]), a[1].max(v.position[1]), a[2].max(v.position[2])]);
                println!("   part {} verts {} tris {} draws {} max joint {maxj} unmatched {} bounds {lo:.2?}..{hi:.2?}", pt.mesh, pt.vertices.len(), pt.indices.len() / 3, pt.draws.len(), pt.unmatched_bones);
            }
        }
        let idle = assets.anim("gml1_bs_sd").or_else(|_| assets.anim("gml1_bs_stand")).expect("idle clip");
        for (name, set) in [("ps", &g), ("ak", ak)] {
            let mut st = super::G123::default();
            st.engaged = true;
            for (k, speed) in [(0, 0.0f32), (1, 0.0), (2, 1.4), (3, 3.4), (4, 0.0)] {
                if k == 1 { super::fired(&mut st, set, 0.3); }
                st.mv = glam::Vec3::Z;
                let base = idle.sample(rig, 0.1 * k as f32);
                let out = super::pose(set, rig, &mut st, speed, 0.0, base, 0.1);
                let pal = c.ch.palette_from_global(&out);
                let bad = out.iter().chain(pal.iter()).filter(|m| !m.is_finite()).count();
                let spread = out.iter().map(|m| m.w_axis.truncate().length()).fold(0.0f32, f32::max);
                let minscale = out.iter().map(|m| m.to_scale_rotation_translation().0.min_element()).fold(f32::MAX, f32::min);
                println!("gunai123 test pose {name} step {k}: bones {} non-finite {bad} spread {spread:.2} m min scale {minscale:.3}", out.len());
                assert!(bad == 0 && spread < 2.5 && minscale > 0.5, "{name} stance pose broken at step {k}");
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// gang124 (s124, #113 USER priority 'gang behaviour'): cover, street gunmen movement, ally fire, follower wall hop.

/// COVER124 (#113 b): engaged gunmen look for low cover (a car, a low wall, a crate) between them and the player, run there,
/// hide in the retail cover stance (gml1_ps_cv / gml1_ak_cv, VERIFIED names; else the crouch) and pop up in the aimed ready
/// stance to fire, then duck again. GUESSED: search radius 1.5-6.5 m, cover heights (blocked at 0.75 m, clear at 1.55 m),
/// hide 1.0-2.6 s, up 1.4-2.6 s. STILWATER_COVER124=0 = old (strafe / crouch in the open only).
pub fn cover124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COVER124").map_or(true, |v| v.trim() != "0"))
}
/// QA: STILWATER_COVER124_CLIP=cr uses the crouch clip for the hidden pose instead of cv (look test).
fn cover_clip124(c: &GunClips) -> Option<&sr_anim::Anim> {
    static CR: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *CR.get_or_init(|| std::env::var("STILWATER_COVER124_CLIP").is_ok_and(|v| v.trim() == "cr")) { return c.cr.as_ref().or(c.cv.as_ref()); }
    c.cv.as_ref().or(c.cr.as_ref())
}

/// COVER124: a cover spot near `pos` against a threat at `threat` (feet). `ray(o, dir, max)` = distance of the first hit.
/// `taken` = spots / positions of the other gunmen (keep 1.6 m apart).
pub fn find_cover124(ray: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>, pos: Vec3, threat: Vec3, taken: &[Vec3], seed: f32) -> Option<Vec3> {
    let tchest = threat + Vec3::Y * 1.3;
    let mut best: Option<(f32, Vec3)> = None;
    for ring in [1.5f32, 3.0, 4.5, 6.5] {
        for k in 0..12 {
            let ang = (k as f32 + seed) * std::f32::consts::TAU / 12.0;
            let s = pos + Vec3::new(ang.sin(), 0.0, ang.cos()) * ring;
            let flat = Vec3::new(threat.x - s.x, 0.0, threat.z - s.z).length();
            if !(7.0..=24.0).contains(&flat) || taken.iter().any(|t| Vec3::new(t.x - s.x, 0.0, t.z - s.z).length() < 1.6) { continue; }
            let lo = s + Vec3::Y * 0.75;
            let dl = tchest - lo;
            let ll = dl.length();
            let Some(hl) = ray(lo, dl / ll, ll) else { continue };
            if !(0.3..=1.8).contains(&hl) { continue; } // something low right in front of the spot
            let hi = s + Vec3::Y * 1.55;
            let dh = tchest - hi;
            let lh = dh.length();
            if ray(hi, dh / lh, lh).is_some_and(|h| h < lh - 0.6) { continue; } // can fire over it standing
            let a0 = pos + Vec3::Y * 0.9;
            let to = s + Vec3::Y * 0.9 - a0;
            let lt = to.length();
            if lt > 0.05 && ray(a0, to / lt, lt + 0.35).is_some() { continue; } // straight run there, spot not inside something
            let score = ring + flat * 0.05;
            if best.is_none_or(|b| score < b.0) { best = Some((score, s)); }
        }
        if best.is_some() { break; }
    }
    best.map(|b| b.1)
}

/// COVER124: still covered from the threat? (low ray from the spot blocked close in front)
pub fn cover_ok124(ray: &dyn Fn(Vec3, Vec3, f32) -> Option<f32>, spot: Vec3, threat: Vec3) -> bool {
    let lo = spot + Vec3::Y * 0.75;
    let d = threat + Vec3::Y * 1.3 - lo;
    let l = d.length();
    l > 0.1 && ray(lo, d / l, l).is_some_and(|h| h <= 2.2)
}

/// COVER124: steer of a gunman that has a cover spot: run there, then hide / pop up. None = no cover (use `steer`).
pub fn cover_steer124(g: &mut G123, name: &str, pos: Vec3, flat_p: f32, r1: f32, dt: f32) -> Option<(Vec3, f32)> {
    let c = g.cover?;
    g.engaged = true;
    if qa_on() { QA_ENGAGED123.store(true, std::sync::atomic::Ordering::Relaxed); }
    if flat_p < NEAR123 { g.cover = None; g.clook = 2.0; return None; }
    let d = Vec3::new(c.x - pos.x, 0.0, c.z - pos.z);
    if g.cphase == 0 {
        if d.length() > 0.35 {
            g.ct += dt;
            if g.ct > 5.0 { g.cover = None; g.clook = 3.0; return None; } // could not get there
            g.crouch = false;
            return Some((d.normalize(), JOG123));
        }
        g.cphase = 1;
        g.ct = 1.0 + 1.6 * r1;
        log::info!("cover124: {name} in cover at ({:.1},{:.1},{:.1}), {:.1} m from the player", c.x, c.y, c.z, flat_p);
    }
    g.ct -= dt;
    if g.ct <= 0.0 {
        if g.cphase == 1 { g.cphase = 2; g.ct = 1.4 + 1.2 * r1; } else { g.cphase = 1; g.ct = 1.0 + 1.6 * r1; }
        if qa_on() { log::info!("cover124: {name} {}", if g.cphase == 2 { "pops up to fire" } else { "ducks into cover" }); }
    }
    g.crouch = false;
    Some((Vec3::ZERO, 0.0))
}
/// COVER124: give up the cover spot (exposed / player moved), look again after `wait` s.
pub fn leave_cover124(g: &mut G123, wait: f32) { if g.cover.take().is_some() { g.cphase = 0; g.ct = 0.0; } g.clook = wait; }
/// COVER124: take a found spot.
pub fn take_cover124(g: &mut G123, spot: Vec3) { g.cover = Some(spot); g.cphase = 0; g.ct = 0.0; g.ccheck = 0.5; }
/// COVER124: QA camera prefers gunmen in cover.
pub fn qa_note124(pos: Vec3, ppos: Vec3, in_cover: bool) {
    if !qa_on() { return; }
    static COVQA: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *COVQA.get_or_init(|| std::env::var("STILWATER_COVER124_QA").is_ok_and(|v| v.trim() == "1")) && !in_cover { return; }
    qa_note(pos, ppos);
}

/// STREET124 (#113 a): street gang gunmen (npc24) strafe / hold / crouch / back off while they shoot, with the retail ready
/// walks (was: froze on the spot and fired). STILWATER_STREET124=0 = old.
pub fn street124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_STREET124").map_or(true, |v| v.trim() != "0"))
}

/// ALLY124 (#113 c, #69): mission party members (Troy etc.) and team Playas mission NPCs shoot the mission enemies that are
/// attacking the player, in the retail ready stance (was: stood by / followed and never fired). GUESSED: range 28 m, hit
/// chance 0.45 close .. 0.15 far, 0.9-1.7 s between shots, followers fight only within 12 m of the player.
/// STILWATER_ALLY124=0 = old.
pub fn ally124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALLY124").map_or(true, |v| v.trim() != "0"))
}
pub const ALLY_RANGE124: f32 = 28.0;
pub fn ally_hit_chance124(d: f32) -> f32 { (0.45 - d * 0.012).clamp(0.15, 0.45) }

/// NPCSND124 (#58 'no sound when gang members shoot'): mission / police NPC pistol shots play the retail NPC fire cue
/// GLOCK_FIRE_NPC (foley.xtbl, as the street gang + homie shots). STILWATER_NPCSND124=0 = old (silent).
pub fn npcsnd124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NPCSND124").map_or(true, |v| v.trim() != "0"))
}

/// VAULT124 (#96 USER s122 shot 08 'follower cannot follow over the wall, starts tweaking'): a follower that makes no
/// progress for 1.5 s while the player is out of clear line hops a LOW obstacle (top <= 2.2 m above his feet) to a spot on
/// the player's trail with the retail jump clip (gml1_bs_jr_jump) on an arc (was: CLIMB120 only fired when the follower
/// reached a trail point within 0.6 m in 3D - a point recorded on the wall TOP is never 'reached' -> he walked into the wall
/// face / wall-followed back and forth; the old 4 s stuck rescue needs > 8 m). GUESSED: 1.5 s, 2.2 m, arc timing.
/// STILWATER_VAULT124=0 = old.
pub fn vault124_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_VAULT124").map_or(true, |v| v.trim() != "0"))
}
/// VAULT124: highest ground / obstacle top on the straight line a -> b (down rays every 0.15 m). None = no ground seen.
pub fn top124(down: &dyn Fn(Vec3) -> Option<f32>, a: Vec3, b: Vec3) -> Option<f32> {
    let flat = Vec3::new(b.x - a.x, 0.0, b.z - a.z).length();
    let n = ((flat / 0.15).ceil() as usize).clamp(2, 80);
    let y0 = a.y.max(b.y) + 3.0;
    (0..=n).filter_map(|i| { let p = a.lerp(b, i as f32 / n as f32); down(Vec3::new(p.x, y0, p.z)) }).reduce(f32::max)
}
/// VAULT124: position on the hop arc at s 0..1 (peak `peak` m above the straight line).
pub fn hop_pos124(from: Vec3, to: Vec3, peak: f32, s: f32) -> Vec3 {
    let s = s.clamp(0.0, 1.0);
    from.lerp(to, s) + Vec3::Y * (4.0 * peak * s * (1.0 - s))
}
