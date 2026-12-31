// SPDX-License-Identifier: Apache-2.0
//! melee17: ped hit reactions (retail GML1 clips) + fight-back, driven by
//! `Peds::hit` / `Peds::take_attacks` (API agreed in COORD16: npc16 PedHit +
//! melee16 `killed` amendment). Combat keeps the health ledger; this file only
//! owns the reaction state machine and the clips.
//!
//! Retail clips (GML1.xtbl "flinch melee front high" 3309-3509, PML1.xtbl
//! 2108-2144 fall / get-up, GML1 punch R 1 / punch L 1):
//!   flinch front/back/left/right  gml1_mc_rd_flnch_frn / _bhh / gml1_mc_rd_flnfa_lft / _rgt
//!   knockdown back/front          gml1_fl_bk / GML1_FL_FR, get-up GML1_FL_BK_Getup / GML1_FL_FR_Getup
//!   fight back                    GML1_MC_RD_AtkR_A (impact frames 3-8 @30 Hz), gml1_mc_rd_atkl_a (4-9)

use glam::Vec3;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum PedHitKind { Punch, Kick, Heavy, Bullet, Vehicle, Explosion }

#[derive(Clone, Copy, Debug)]
pub(crate) struct PedHit {
    /// Attacker feet.
    pub from: Vec3,
    /// Hit direction (attacker -> victim), horizontal.
    #[allow(dead_code)]
    pub dir: Vec3,
    /// Informational (combat owns health).
    #[allow(dead_code)]
    pub damage: f32,
    pub kind: PedHitKind,
    pub knockdown: bool,
    /// Combat's receiver died: play the death clip.
    pub killed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HitOutcome { Ignored, Flinch, Knockdown, Killed }

// pedai53: U3 - who reacts to the player's melee. STILWATER_PUNCHREACT53=0 = old (every swing,
// even at the air, scared every ped within 15 m + traffic). New: an empty swing scares nobody; a landed
// hit makes the HIT ped react (on_hit) and only peds that SEE it nearby flee (witnesses).
pub(crate) fn punchreact53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PUNCHREACT53").map_or(true, |v| v.trim() != "0"))
}
/// pedai53: witness radius for a landed melee hit = retail gameplay_constants.xtbl PainSoundRadius
/// 8.0 (VERIFIED, codex s53-ped_punch_react53); the same for a kill (no retail kill radius found).
pub(crate) const WITNESS_HIT_M: f32 = 8.0;
pub(crate) const WITNESS_KILL_M: f32 = 8.0;
/// pedai53: retail ai_rank_attribs.xtbl near detection cone 8 m / 240 deg (ranks 0-3, VERIFIED) ->
/// half angle 120 deg, cos = -0.5. Using it for melee witnesses is GUESSED (no retail witness rule).
const WITNESS_COS: f32 = -0.5;
const WITNESS_HEAR_M: f32 = 0.0;

/// pedai53: what a civilian witness does - retail ai_personalities.xtbl 'civilian normal' melee
/// reaction row Attack .02 Flee .40 Watch .35 Cheer .13 DoNothing .10 (VERIFIED numbers; applying the
/// victim row to witnesses is GUESSED). Attack is folded into DoNothing (no witness fights).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Witness { Flee, Watch, Cheer, Nothing }
pub(crate) fn witness_roll(id: u64, salt: u64, preset: &str) -> Witness {
    let mut x = id ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 33; x = x.wrapping_mul(0xff51afd7ed558ccd); x ^= x >> 33;
    let r = (x & 0xFFFF) as f32 / 65536.0;
    // pedai53: the witness's own personality row (cowardly flee .60, tough .10), normal if unknown
    let w = civ_row53(preset).map_or([0.02, 0.40, 0.35, 0.13, 0.10], |c| c.1);
    let (f, wa, ch) = (w[1], w[1] + w[2], w[1] + w[2] + w[3]);
    if r < f { Witness::Flee } else if r < wa { Witness::Watch } else if r < ch { Witness::Cheer } else { Witness::Nothing }
}

/// pedai53: does a ped at `me` facing `fwd` (unit, flat) witness an attack at `at` within `radius`?
pub(crate) fn sees(me: Vec3, fwd: Vec3, at: Vec3, radius: f32) -> bool {
    let d = Vec3::new(at.x - me.x, 0.0, at.z - me.z);
    let l = d.length();
    if l > radius { return false; }
    if l < WITNESS_HEAR_M { return true; }
    (d / l).dot(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero()) >= WITNESS_COS
}

/// pedai53: U3 victim rule (codex s53-ped_victim53, VERIFIED table values): ai_rank_attribs.xtbl
/// React_after_hits_min/max = 2 (ranks 0-3): the first melee hit is a flinch / damage only, the
/// ped decides on the 2nd hit by its character.xtbl AI_Personality row (ai_personalities.xtbl):
/// RetaliateWhenAttacked, then MeleeReaction Attack/Flee/Watch/Cheer/DoNothing. Gang / police rows
/// keep the old fight logic. Roll order (retaliate first, then reaction) GUESSED.
pub(crate) const REACT_AFTER_HITS: u8 = 2;
static PERS53: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
fn base53(preset: &str) -> String {
    preset.split('@').next().unwrap_or("").split('#').next().unwrap_or("").trim().to_ascii_lowercase()
}
/// pedai53: remember the preset's character.xtbl AI_Personality (loader thread).
pub(crate) fn note_personality(tables: &sr_tables::TableSet, preset: &str) {
    let base = base53(preset);
    let p = tables.get("character").ok().and_then(|t| t.get(&base).and_then(|r| r.text_at("AI_Personality")).map(|s| s.trim().to_ascii_lowercase())).unwrap_or_default();
    log::info!("punchreact53: preset {base} AI_Personality '{p}'");
    PERS53.get_or_init(Default::default).lock().unwrap().insert(base, p);
}
/// (RetaliateWhenAttacked, [Attack, Flee, Watch, Cheer, DoNothing]) of a civilian personality.
fn civ_row53(preset: &str) -> Option<(f32, [f32; 5])> {
    let p = PERS53.get()?.lock().ok()?.get(&base53(preset)).cloned()?;
    match p.as_str() {
        "civilian normal" => Some((0.45, [0.02, 0.40, 0.35, 0.13, 0.10])),
        "civilian cowardly" => Some((0.20, [0.01, 0.60, 0.25, 0.04, 0.10])),
        "civilian tough" => Some((0.70, [0.05, 0.10, 0.40, 0.40, 0.05])),
        _ => None,
    }
}
fn roll53(id: u64, k: u64) -> f32 {
    let mut x = id ^ k.wrapping_mul(0xD6E8_FEB8_6659_FD93);
    x ^= x >> 33; x = x.wrapping_mul(0xff51afd7ed558ccd); x ^= x >> 33;
    (x & 0xFFFF) as f32 / 65536.0
}
/// pedai53: count a melee hit on a civilian victim and decide (2nd hit). None = not a civilian
/// personality (old logic). Some(fights). After it, `r.decided53`: 0 undecided (calm), 1 fight,
/// 2 flee, 3 watch, 4 cheer, 5 nothing; `r.calm53` = do not flee after the flinch.
pub(crate) fn victim53(r: &mut React, preset: &str, id: u64) -> Option<bool> {
    let (ret, w) = civ_row53(preset)?;
    r.hits53 = r.hits53.saturating_add(1);
    if r.decided53 == 0 && r.hits53 >= REACT_AFTER_HITS {
        r.decided53 = if roll53(id, 1) < ret { 1 } else {
            let x = roll53(id, 2);
            let mut acc = 0.0;
            let mut k = 5u8;
            for (i, p) in w.iter().enumerate() { acc += p; if x < acc { k = [1, 2, 3, 4, 5][i]; break; } }
            k
        };
    }
    r.calm53 = r.decided53 != 2;
    Some(r.decided53 == 1)
}

/// pedai53: STILWATER_GUNFIRE53=0 = old gun/blast scare (weapon Sound_Radius min 10 m, every blast
/// 40 m, every throw/launch 15 m at the player). New (codex s53-ped_gunfire53, VERIFIED fields):
/// shots use weapons.xtbl Sound_Radius as authored (0 / missing = silent), a throw/launch scares
/// only with a positive Sound_Radius (RPG 100), a blast uses explosions.xtbl AI_Sound_Radius
/// (100 typical, 0 for bottle shatters). Every hearer flees (GUESSED: no retail selection rule).
pub(crate) fn gunfire53_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUNFIRE53").map_or(true, |v| v.trim() != "0"))
}
static HEAR53: std::sync::OnceLock<std::collections::HashMap<String, f32>> = std::sync::OnceLock::new();
/// pedai53: load explosions.xtbl AI_Sound_Radius per profile (loader thread, once).
pub(crate) fn note_hearing(tables: &sr_tables::TableSet) {
    let mut m = std::collections::HashMap::new();
    if let Ok(t) = tables.get("explosions") {
        for r in t.records() {
            if let Some(n) = r.text_at("Name") { m.insert(n.trim().to_ascii_lowercase(), r.f32_at("AI_Sound_Radius").unwrap_or(0.0)); }
        }
    }
    log::info!("gunfire53: {} explosion hearing radii, e.g. rpg {:?} 40oz shatter {:?}", m.len(), m.get("rpg"), m.get("40oz shatter"));
    let _ = HEAR53.set(m);
}
/// pedai53: AI hearing radius of an explosion profile (None = unknown profile).
pub(crate) fn blast_hearing(name: &str) -> Option<f32> {
    HEAR53.get()?.get(&name.trim().to_ascii_lowercase()).copied()
}

/// A ped's punch that landed its impact window.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PedAttack {
    #[allow(dead_code)]
    pub ped: u64,
    /// Attacker feet.
    pub at: Vec3,
    pub damage: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Clip { FlinchFront, FlinchBack, FlinchLeft, FlinchRight, FallBack, FallFront, GetupBack, GetupFront, AttackR, AttackL, /* npc152 CHASE152: retail GML1 "punch move r / l" (the running punch) */ AttackMR, AttackML, /* fix178 HIT178: hit178::CLIPS slot */ Fl(u8) }

const NAMES: &[(Clip, &[&str])] = &[
    (Clip::FlinchFront, &["gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_stm"]),
    (Clip::FlinchBack, &["gml1_mc_rd_flnch_bhh", "gml1_mc_rd_flnch_bhl"]),
    (Clip::FlinchLeft, &["gml1_mc_rd_flnfa_lft", "gml1_mc_rd_flnch_upl"]),
    (Clip::FlinchRight, &["gml1_mc_rd_flnfa_rgt", "gml1_mc_rd_flnch_upr"]),
    (Clip::FallBack, &["gml1_fl_bk", "GML1_FL_BK"]),
    (Clip::FallFront, &["GML1_FL_FR", "gml1_fl_fr", "gml1_fl_ft"]),
    (Clip::GetupBack, &["GML1_FL_BK_Getup", "gml1_fl_bk_getup"]),
    (Clip::GetupFront, &["GML1_FL_FR_Getup", "gml1_fl_fr_getup"]),
    (Clip::AttackR, &["GML1_MC_RD_AtkR_A", "gml1_mc_rd_atkr_a"]),
    (Clip::AttackL, &["gml1_mc_rd_atkl_a", "GML1_MC_RD_AtkL_A"]),
    (Clip::AttackMR, &["gml1_mc_rd_attkm_rgt"]), // npc152
    (Clip::AttackML, &["gml1_mc_rd_attkm_lft"]), // npc152
];

/// Seconds a knocked-down ped lies before the get-up clip (no retail
/// duration field exists - s16-melee_controls; guessed).
const DOWN_SECONDS: f32 = 1.6;
/// Fighters keep fighting this long after the last hit (guessed).
const FIGHT_SECONDS: f32 = 14.0;
/// Punch reach (melee.xtbl punch HitRange 0.95..1.1 + capsule radii).
pub(crate) const REACH: f32 = 1.5;
/// melee.xtbl punch1R/1L damage to the player (40).
const PUNCH_DAMAGE: f32 = 40.0;
/// Seconds between a fighter's punches (guessed).
const PUNCH_GAP: f32 = 1.3;

#[derive(Default)]
pub(crate) struct Clips {
    pub map: HashMap<Clip, sr_anim::Anim>,
    /// gunai123 (#113): retail pistol stance / fire clips for armed street gang members.
    pub gun123: crate::mission::gunai123::GunClips,
}

impl Clips {
    pub fn load(mut get: impl FnMut(&str) -> Option<sr_anim::Anim>) -> Self {
        let mut map = HashMap::new();
        let mut missing = Vec::new();
        for (c, names) in NAMES {
            match names.iter().find_map(|n| get(n)) {
                Some(a) => {
                    map.insert(*c, a);
                }
                None => missing.push(names[0]),
            }
        }
        log::info!("melee17: ped reaction clips {}/{} loaded, missing {:?}", map.len(), NAMES.len(), missing);
        if crate::hit178::on() { for (i, n) in crate::hit178::CLIPS.iter().enumerate() { if let Some(a) = get(n) { map.insert(Clip::Fl(i as u8), a); } } } // fix178
        for c in [Clip::AttackR, Clip::AttackL, Clip::AttackMR, Clip::AttackML] { if let Some(a) = map.get(&c) { log::info!("chase152: {c:?} dur {:.2} s root {:.2?}", a.duration(), a.root_motion_translation); } } // npc152
        let gun123 = crate::mission::gunai123::load_with(|n| get(n)); // gunai123
        Self { map, gun123 }
    }
    pub fn get(&self, c: Clip) -> Option<&sr_anim::Anim> {
        self.map.get(&c)
    }
    fn dur(&self, c: Clip) -> f32 {
        self.map.get(&c).map_or(0.6, |a| a.duration().max(0.1))
    }
}

/// Per-ped reaction state (lives on `peds::Member`).
#[derive(Clone, Debug, Default)]
pub(crate) struct React {
    /// Clip playing (reaction or punch), seconds into it.
    pub clip: Option<Clip>,
    pub t: f32,
    /// Knocked down: seconds left lying at the end of the fall clip.
    pub down: f32,
    /// Seconds left fighting the attacker (0 = not fighting).
    pub fight: f32,
    pub attacker: Vec3,
    /// npc152 CHASE152: the player's velocity and this ped's speed (set before `step`), run speed, holding at punch distance.
    pub pv152: Vec3,
    pub sp152: f32,
    pub near152: bool,
    /// fix178 HIT178: height of the last hit point (world), this ped's yaw (set before `step`), the flinch step of this frame.
    pub hit_y178: Option<f32>,
    pub yaw178: f32,
    pub step178: Vec3,
    /// fix178 BUMP178: seconds left of a sprint bump (stumble, then the look + line); no fleeing meanwhile.
    pub bump178: f32,
    hit_done: bool,
    cooldown: f32,
    punches: u32,
    /// Walk speed before chasing (restored afterwards).
    pub cruise0: f32,
    /// melee18: pose blending (last shown reaction pose, cross-fade source +
    /// weight, the clip shown, reaction-over-locomotion weight).
    pose_hold: Vec<glam::Mat4>,
    pose_from: Vec<glam::Mat4>,
    xfade: f32,
    shown: Option<Clip>,
    w: f32,
    /// npc23: physics ragdoll in charge of the body (rag23 ragdoll.rs drives it via
    /// `Peds::ragdoll_pose` / `ragdoll_settled`). AI, nav, life and clips are frozen.
    pub rag: Option<Rag>,
    /// npc23: cross-fade length for the next clip change (0 = POSE_XFADE).
    xfade_len: f32,
    /// npc24: gang gun in the right hand (world transform) while fighting, next-shot timer, shots fired.
    pub gun: Option<glam::Mat4>,
    pub gun_cd: f32,
    pub gun_n: u32,
    /// pedai53: melee hits taken, victim decision (see victim53), no flee after the flinch.
    pub hits53: u8,
    pub decided53: u8,
    pub calm53: bool,
    /// gunai123 (#113): gunfight stance / fire overlay state.
    pub g123: crate::mission::gunai123::G123,
    /// gang175 GANGFIGHT175: street gunman's sight / obstacle state; armed175 = keeps fighting out to RANGE175.
    pub b175: crate::gang175::Brain175,
    pub armed175: bool,
}

/// npc23: ragdoll state of one ped (see `Peds::take_ragdoll_starts`).
#[derive(Clone, Debug, Default)]
pub(crate) struct Rag {
    /// Seconds in the ragdoll.
    pub t: f32,
    /// The ragdoll sent at least one pose.
    pub posed: bool,
    /// Killed: stays down (posed as dead) after settling.
    pub killed: bool,
    /// Settled (only kept for killed peds).
    pub settled: bool,
    /// Clip knockdown used when the ragdoll never answers / is cancelled.
    pub fallback: Option<Clip>,
    /// Rig-space pose shown (relative to the ped root) - same space as `Anim::sample`.
    pub pose: Vec<glam::Mat4>,
    /// Last world bone matrices from the ragdoll.
    pub world: Vec<glam::Mat4>,
    /// Pelvis bone index and the pelvis-local direction that was the ped's forward
    /// at the hit (front/back get-up choice).
    pub pelvis: usize,
    pub head: usize,
    pub local_fwd: Vec3,
}

/// npc23: ragdoll gave no pose within this time -> old clip knockdown.
pub(crate) const RAG_WAIT: f32 = 0.4;
/// npc23: ragdoll never settled -> get up anyway.
pub(crate) const RAG_MAX: f32 = 10.0;
/// npc23: ragdoll pose -> get-up clip cross-fade (s).
const RAG_XFADE: f32 = 0.3;

/// melee18: reaction pose blend times (s): in over locomotion, out back to
/// it, cross-fade between reaction clips (flinch -> fall -> get-up, punches).
const POSE_IN: f32 = 0.1;
const POSE_OUT: f32 = 0.2;
const POSE_XFADE: f32 = 0.12;

impl React {
    /// melee18: this frame's reaction pose and its weight over locomotion
    /// (None = locomotion only). `sample(clip, t)` = model-space pose.
    /// Clip changes cross-fade from the pose shown last frame; when the
    /// reaction ends the last pose fades out (no 1-frame pops).
    pub fn pose(&mut self, clips: &Clips, dt: f32, sample: impl Fn(&sr_anim::Anim, f32) -> Vec<glam::Mat4>) -> Option<(Vec<glam::Mat4>, f32)> {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        // npc23: the ragdoll owns the body - show its pose at full weight.
        if let Some(r) = &self.rag
            && !r.pose.is_empty()
        {
            self.pose_hold = r.pose.clone();
            self.shown = None;
            self.w = 1.0;
            return Some((self.pose_hold.clone(), 1.0));
        }
        let cur = self.clip.and_then(|c| clips.get(c).map(|a| (c, sample(a, self.t.min(a.duration())))));
        let Some((c, g)) = cur else {
            self.shown = None;
            self.w = (self.w - dt / POSE_OUT).max(0.0);
            if self.w <= 0.0 || self.pose_hold.is_empty() {
                self.w = 0.0;
                self.pose_hold.clear();
                self.pose_from.clear();
                return None;
            }
            return Some((self.pose_hold.clone(), smooth01(self.w)));
        };
        self.w = (self.w + dt / POSE_IN).min(1.0);
        if self.shown != Some(c) {
            if !self.pose_hold.is_empty() && self.pose_hold.len() == g.len() {
                self.pose_from = std::mem::take(&mut self.pose_hold);
                self.xfade = 0.0;
            } else {
                self.xfade = 1.0;
            }
            self.shown = Some(c);
        }
        let mut g = g;
        if self.xfade < 1.0 && self.pose_from.len() == g.len() {
            let len = if self.xfade_len > 0.0 { self.xfade_len } else { POSE_XFADE }; // npc23
            self.xfade = (self.xfade + dt / len).min(1.0);
            if self.xfade >= 1.0 {
                self.xfade_len = 0.0;
            }
            g = crate::entities::blend_global(&self.pose_from, &g, smooth01(self.xfade));
        }
        self.pose_hold = g.clone();
        Some((g, smooth01(self.w)))
    }

    /// melee18: the last reaction pose shown (death clip cross-fade source).
    pub fn last_pose(&self) -> &[glam::Mat4] {
        &self.pose_hold
    }
}

fn smooth01(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl React {
    /// Movement is owned by the reaction (no walking).
    pub fn busy(&self) -> bool {
        self.clip.is_some() || self.rag.is_some() // npc23: ragdoll freezes AI/nav/life too
    }

    /// npc23: the ped is a ragdoll right now.
    #[allow(dead_code)]
    pub fn ragdolled(&self) -> bool {
        self.rag.is_some()
    }

    /// npc23: turn a clip knockdown (after `on_hit` returned Knockdown) into a ragdoll
    /// starting from rig-space pose `pose`. The fall clip is kept as the fallback.
    pub fn start_ragdoll(&mut self, pose: Vec<glam::Mat4>, pelvis: usize, head: usize, local_fwd: Vec3, killed: bool) {
        let fallback = self.clip.take().filter(|c| matches!(c, Clip::FallBack | Clip::FallFront));
        self.t = 0.0;
        self.rag = Some(Rag { t: 0.0, posed: false, killed, settled: false, fallback, pose, world: Vec::new(), pelvis, head, local_fwd });
    }

    /// npc23: ragdoll cancelled / never answered -> the old clip knockdown (or the death clip).
    pub fn cancel_ragdoll(&mut self) {
        if let Some(r) = self.rag.take() {
            if !r.killed {
                self.clip = Some(r.fallback.unwrap_or(Clip::FallBack));
                self.t = 0.0;
                self.down = self.down.max(DOWN_SECONDS);
                self.xfade_len = RAG_XFADE;
            }
        }
    }

    /// npc23: ragdoll settled (alive): cross-fade from `pose` (rig space, already
    /// re-rooted at the get-up root) into the back / front get-up clip; afterwards the
    /// usual flee / fight-back runs (step()).
    pub fn ragdoll_getup(&mut self, pose: Vec<glam::Mat4>, face_up: bool) {
        self.rag = None;
        self.pose_hold = pose;
        self.shown = None;
        self.w = 1.0;
        self.down = 0.0;
        self.clip = Some(if face_up { Clip::GetupBack } else { Clip::GetupFront });
        self.t = 0.0;
        self.xfade_len = RAG_XFADE;
    }
    pub fn fighting(&self) -> bool {
        self.fight > 0.0
    }

    /// npc24: start fighting `from` without being hit first (rival gang member spotting the player).
    pub fn provoke(&mut self, from: Vec3) {
        self.fight = FIGHT_SECONDS;
        self.attacker = from;
        self.cooldown = self.cooldown.max(0.6);
        self.armed175 = crate::gang175::gangfight175_on(); // gang176: shot at from beyond 25 m: he still comes (gang_guns175 corrects it next frame)
    }
}

/// Fight back or flee? Gangs / cops / tough presets fight; about a third of
/// the male civilians fight too (SR1 street peds do throw punches back).
/// Guessed: retail uses persona / AI tables we have not decoded yet.
pub(crate) fn fighter(preset: &str, id: u64) -> bool {
    // STILWATER_PEDS_FIGHT=1: every ped fights back (live harness / testing).
    static ALL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ALL.get_or_init(|| std::env::var("STILWATER_PEDS_FIGHT").is_ok_and(|v| v == "1")) {
        return true;
    }
    let p = preset.to_ascii_lowercase();
    if p.starts_with("lc_") || p.starts_with("vk_") || p.starts_with("wr_") { // npc24: gang team models (VK_X_M_AK47, *_Killa*)
        return true;
    }
    if ["thug", "gang", "gng", "carnal", "vice", "roller", "westside", "saint", "police", "cop", "tough", "construction", "dock"].iter().any(|k| p.contains(k)) {
        return true;
    }
    let male = p.contains("_m_") || (p.contains("male") && !p.contains("female"));
    male && (id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) % 3 == 0
}

/// Which side the attacker is on, relative to the ped's facing `fwd`.
fn side(fwd: Vec3, me: Vec3, from: Vec3) -> (bool, bool, bool) {
    let to = Vec3::new(from.x - me.x, 0.0, from.z - me.z).normalize_or_zero();
    let f = Vec3::new(fwd.x, 0.0, fwd.z).normalize_or_zero();
    let d = f.dot(to);
    let cross = f.z * to.x - f.x * to.z;
    (d > 0.5, d < -0.5, cross > 0.0)
}

/// Start a reaction for a (non-lethal) hit. Returns the outcome.
pub(crate) fn on_hit(r: &mut React, fwd: Vec3, me: Vec3, h: &PedHit, fights: bool) -> HitOutcome {
    if r.rag.is_some() || r.down > 0.0 || matches!(r.clip, Some(Clip::FallBack | Clip::FallFront | Clip::GetupBack | Clip::GetupFront)) {
        return HitOutcome::Ignored; // already on the ground / getting up
    }
    let (front, back, left) = side(fwd, me, h.from);
    r.attacker = h.from;
    r.t = 0.0;
    r.hit_done = false;
    if fights {
        r.fight = FIGHT_SECONDS;
        r.cooldown = r.cooldown.max(0.5);
    }
    let heavy = h.knockdown || matches!(h.kind, PedHitKind::Vehicle | PedHitKind::Explosion);
    if heavy {
        // Hit from the front -> falls on the back.
        r.clip = Some(if back { Clip::FallFront } else { Clip::FallBack });
        r.down = DOWN_SECONDS;
        return HitOutcome::Knockdown;
    }
    if crate::hit178::on() { // fix178 HIT178: retail pick by side + height
        let y = r.hit_y178.take();
        r.clip = Some(Clip::Fl(crate::hit178::pick(fwd, me, h.from, y, h.kind == PedHitKind::Bullet) as u8));
        return HitOutcome::Flinch;
    }
    r.clip = Some(if front {
        Clip::FlinchFront
    } else if back {
        Clip::FlinchBack
    } else if left {
        Clip::FlinchLeft
    } else {
        Clip::FlinchRight
    });
    HitOutcome::Flinch
}

/// What the ped should do this frame besides its clip.
#[derive(Default, Debug)]
pub(crate) struct Out {
    pub attack: Option<PedAttack>,
    /// Run to this point (fighters closing in).
    pub chase: Option<Vec3>,
    /// npc152 CHASE152: run speed for `chase` (None = full run): keep up with a player who walks / runs away.
    pub pace: Option<f32>,
    /// npc152 CHASE152: move on at this speed while the punch clip plays (no dead stop).
    pub lunge: Option<f32>,
    /// Turn to face this point.
    pub face: Option<Vec3>,
    /// Reaction over and not a fighter: run away from the attacker.
    pub flee: Option<Vec3>,
    /// Stand still (in reach, waiting to punch).
    pub hold: bool,
    /// npc23: the ragdoll ran RAG_MAX without settling -> caller settles it (get-up).
    pub rag_timeout: bool,
}

/// Advance one ped's reaction by `dt`. `target` = the player's feet (the
/// only attacker today) when on foot.
pub(crate) fn step(r: &mut React, clips: &Clips, id: u64, dt: f32, me: Vec3, target: Option<Vec3>) -> Out {
    let mut out = Out::default();
    let dt = dt.clamp(0.0, 0.1);
    r.cooldown = (r.cooldown - dt).max(0.0);
    // npc23: ragdoll in charge - wait for it (fallbacks: no answer -> clip knockdown,
    // never settles -> the caller gets the ped up).
    if let Some(g) = &mut r.rag {
        g.t += dt;
        if !g.posed && g.t > RAG_WAIT {
            r.cancel_ragdoll();
        } else if g.t > RAG_MAX && !g.killed {
            out.rag_timeout = true;
        }
        if r.rag.is_some() {
            out.hold = true;
            return out;
        }
    }
    if let Some(c) = r.clip {
        r.t += dt;
        let dur = clips.dur(c);
        match c {
            Clip::FallBack | Clip::FallFront => {
                if r.t >= dur {
                    r.t = dur;
                    r.down -= dt;
                    if r.down <= 0.0 {
                        r.down = 0.0;
                        r.clip = Some(if c == Clip::FallBack { Clip::GetupBack } else { Clip::GetupFront });
                        r.t = 0.0;
                    }
                }
            }
            Clip::AttackR | Clip::AttackL | Clip::AttackMR | Clip::AttackML => {
                // GML1 impact windows (30 Hz table frames): R 3-8, L 4-9.
                let (a, b) = match c { Clip::AttackR => (3.0 / 30.0, 8.0 / 30.0), Clip::AttackL => (4.0 / 30.0, 9.0 / 30.0), _ => (11.0 / 30.0, 18.0 / 30.0) /* npc152: GML1 punch move r impact 11-18 VERIFIED */ };
                if crate::chase152::on() && let Some(p) = target { // npc152
                    let to = Vec3::new(p.x - me.x, 0.0, p.z - me.z);
                    out.lunge = Some(crate::chase152::pace(to.length(), 1.0, r.pv152.dot(to.normalize_or_zero()), r.sp152.max(r.pv152.dot(to.normalize_or_zero()).min(5.0))));
                }
                if let Some(p) = target {
                    out.face = Some(p);
                    if !r.hit_done && r.t >= a && r.t <= b + 0.05 {
                        r.hit_done = true;
                        let d = Vec3::new(p.x - me.x, 0.0, p.z - me.z).length();
                        if d <= REACH && (p.y - me.y).abs() < 1.5 {
                            out.attack = Some(PedAttack { ped: id, at: me, damage: PUNCH_DAMAGE });
                        }
                    }
                }
                if r.t >= dur {
                    r.clip = None;
                    r.t = 0.0;
                }
            }
            _ => {
                if let (Clip::Fl(_), Some(a)) = (c, clips.get(c)) { r.step178 += crate::hit178::travel(a, r.t - dt, r.t, r.yaw178); } // fix178 HIT178: he staggers back as in the clip
                if r.t >= dur {
                    r.clip = None;
                    r.t = 0.0;
                    if !r.fighting() && !r.calm53 && r.bump178 <= 0.0 { // pedai53: calm civilians (1st hit / watch / cheer) do not run
                        out.flee = Some(r.attacker);
                    }
                }
            }
        }
        return out;
    }
    if r.fight > 0.0 {
        r.fight -= dt;
        let Some(p) = target else {
            r.fight = 0.0;
            return out;
        };
        let d = Vec3::new(p.x - me.x, 0.0, p.z - me.z).length();
        if d > if r.armed175 { crate::gang175::RANGE175 + 5.0 } else { 25.0 } { // gang175
            r.fight = 0.0; // got away
            return out;
        }
        if crate::chase152::on() { // npc152 CHASE152
            let dir = Vec3::new(p.x - me.x, 0.0, p.z - me.z).normalize_or_zero();
            let away = r.pv152.dot(dir);
            let closing = r.sp152 - away;
            let runs = r.sp152 > 2.5;
            if r.cooldown <= 0.0 && (d <= REACH * 0.85 || (runs && d <= if away > crate::chase152::FLEES { crate::chase152::punch_start(closing) } else { 1.2 + 0.1 * closing.max(0.0) /* short punch, impact at 0.1 s */ })) {
                r.punches += 1;
                let mv = runs && away > crate::chase152::FLEES && clips.get(Clip::AttackMR).is_some() && clips.get(Clip::AttackML).is_some();
                r.clip = Some(match (r.punches % 2 == 1, mv) { (true, false) => Clip::AttackR, (false, false) => Clip::AttackL, (true, true) => Clip::AttackMR, (false, true) => Clip::AttackML });
                r.t = 0.0;
                r.hit_done = false;
                r.cooldown = PUNCH_GAP;
                r.near152 = true;
                out.face = Some(p);
                out.lunge = Some(r.sp152);
                return out;
            }
            // Waiting for the next punch: next to a standing player stay put (until he is 1.9 m away); a player who walks / runs
            // away is followed at his own speed. Ready to punch: run in.
            if r.cooldown > 0.0 && r.pv152.length() < crate::chase152::AWAY && d < if r.near152 { 1.9 } else { REACH * 0.85 } {
                r.near152 = true;
                out.face = Some(p);
                out.hold = true;
            } else {
                r.near152 = false;
                out.chase = Some(p);
                if r.cooldown > 0.0 && d < 4.0 { out.pace = Some(crate::chase152::pace(d, crate::chase152::PACE_DIST, away, f32::MAX)); }
            }
            return out;
        }
        out.face = Some(p);
        if d > REACH * 0.85 {
            out.chase = Some(p);
        } else {
            out.hold = true;
            if r.cooldown <= 0.0 {
                r.punches += 1;
                r.clip = Some(if r.punches % 2 == 1 { Clip::AttackR } else { Clip::AttackL });
                r.t = 0.0;
                r.hit_done = false;
                r.cooldown = PUNCH_GAP;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(from: Vec3, knockdown: bool) -> PedHit {
        PedHit { from, dir: Vec3::Z, damage: 40.0, kind: PedHitKind::Punch, knockdown, killed: false }
    }

    #[test]
    fn flinch_direction_and_recovery() {
        let clips = Clips::default();
        let mut r = React::default();
        assert_eq!(on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::new(0.0, 0.0, 1.0), false), false), HitOutcome::Flinch);
        assert!(matches!(r.clip, Some(Clip::FlinchFront | Clip::Fl(0..=5)))); // fix178
        let mut fled = false;
        for _ in 0..60 {
            fled |= step(&mut r, &clips, 1, 1.0 / 60.0, Vec3::ZERO, Some(Vec3::Z)).flee.is_some();
        }
        assert!(fled && r.clip.is_none());
        on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::new(0.0, 0.0, -1.0), false), false);
        assert!(matches!(r.clip, Some(Clip::FlinchBack | Clip::Fl(6..=7)))); // fix178
    }

    #[test]
    fn knockdown_lies_then_gets_up() {
        let clips = Clips::default();
        let mut r = React::default();
        assert_eq!(on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::Z, true), false), HitOutcome::Knockdown);
        assert_eq!(r.clip, Some(Clip::FallBack));
        let mut got_up = false;
        for _ in 0..(4 * 60) {
            step(&mut r, &clips, 1, 1.0 / 60.0, Vec3::ZERO, None);
            got_up |= r.clip == Some(Clip::GetupBack);
        }
        assert!(got_up && r.clip.is_none());
    }

    #[test]
    fn ragdoll_fallback_and_getup() {
        let clips = Clips::default();
        let mut r = React::default();
        assert_eq!(on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::Z, true), false), HitOutcome::Knockdown);
        r.start_ragdoll(vec![glam::Mat4::IDENTITY; 3], 0, 0, Vec3::Z, false);
        assert!(r.busy() && r.clip.is_none());
        assert_eq!(on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::Z, true), false), HitOutcome::Ignored);
        for _ in 0..30 {
            step(&mut r, &clips, 1, 1.0 / 60.0, Vec3::ZERO, None);
        }
        assert!(r.rag.is_none() && r.clip == Some(Clip::FallBack), "no ragdoll answer -> clip knockdown");
        let mut r = React::default();
        on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::Z, true), true);
        r.start_ragdoll(vec![glam::Mat4::IDENTITY; 3], 0, 0, Vec3::Z, false);
        r.rag.as_mut().unwrap().posed = true;
        for _ in 0..60 {
            step(&mut r, &clips, 1, 1.0 / 60.0, Vec3::ZERO, None);
        }
        assert!(r.rag.is_some());
        r.ragdoll_getup(vec![glam::Mat4::IDENTITY; 3], false);
        assert_eq!(r.clip, Some(Clip::GetupFront));
        assert!(r.fighting());
    }

    #[test]
    fn fighter_chases_and_punches_at_any_fps() {
        for hz in [30.0f32, 60.0, 240.0] {
            let clips = Clips::default();
            let mut r = React::default();
            on_hit(&mut r, Vec3::Z, Vec3::ZERO, &hit(Vec3::Z, false), true);
            let mut attacks = 0;
            let mut chased = false;
            for _ in 0..(6.0 * hz) as usize {
                let o = step(&mut r, &clips, 1, 1.0 / hz, Vec3::ZERO, Some(Vec3::new(0.0, 0.0, 1.0)));
                attacks += o.attack.is_some() as u32;
                chased |= o.chase.is_some();
            }
            assert!(!chased, "in reach: no chase");
            assert!((3..=6).contains(&attacks), "{hz} Hz: {attacks} punches in 6 s");
            let o = step(&mut React { fight: 5.0, ..Default::default() }, &clips, 1, 0.016, Vec3::ZERO, Some(Vec3::new(0.0, 0.0, 5.0)));
            assert!(o.chase.is_some());
        }
    }
}
