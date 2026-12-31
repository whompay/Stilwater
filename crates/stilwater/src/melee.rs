// SPDX-License-Identifier: Apache-2.0
//! Unarmed (fists) melee for the player, from the retail tables.
//!
//! - **Moves**: `melee.xtbl` `MeleeMove` records (damage NPC/player, hit
//!   range/radius, impact force, combo links `NextPrimary` /
//!   `NextSecondary` / `NextSpecial`, flags such as `always knock down`).
//! - **Clips + timing**: each move's `AttackAnim` is an Action ID of the
//!   `Default` group in `GML1.xtbl`; its `impact start` / `impact end` /
//!   `combo window start` / `start combo` triggers are frames at 60 Hz.
//! - **Chains**: idle -> primary `punch1R` / secondary `punch1L` / special
//!   `kick1` (moving: `punch_move_R` / `punch_move_L`). A press inside the
//!   combo window queues the next move from the current move's list, which
//!   starts at `start combo`.
//!
//! Hits are tested only inside the impact window, once per target per
//! move, against a cone in front of the player (half angle GUESSED 60 deg)
//! out to `HitRange` + target radius.

use crate::combat::{CombatTarget, PED_RADIUS};
use glam::Vec3;
use sr_anim::Anim;
use std::collections::{HashMap, HashSet};

/// GML1 trigger frames are table frames at 30 per second (melee17: was 1/60;
/// s16-melee_controls + s17-combo_feel #2; with 1/60 the finisher's "start
/// combo" 34 landed at 0.57 s of a 1.27 s clip and every punch hit in its
/// first fifth - live log motion12_1706).
const FRAME: f32 = 1.0 / 30.0;
/// Half angle of the hit cone in front of the attacker (GUESSED).
const HALF_CONE_DEG: f32 = 60.0;
/// Shoulder-to-chest offset added to `HitRange` (GUESSED).
const BODY_REACH: f32 = 0.35;
/// Auto-face: turn toward the nearest target within this range / angle
/// when an attack starts (GUESSED soft lock).
const FACE_RANGE_OLD: f32 = 2.6;
const FACE_HALF_DEG_OLD: f32 = 75.0;
/// coord29 (user s29: "retail snaps to the NPC you're closest to"): wider soft lock (GUESSED 4.5 m / 110 deg);
/// combat.rs steps the player in toward that target. STILWATER_MELEE29=0 = old.
pub(crate) fn melee29_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MELEE29").map_or(true, |v| v.trim() != "0"))
}
/// melee33: retail unarmed target lock, decoded from the recompiled exe
/// (sub_824541F8 "melee target select", called by sub_82457820 which turns the
/// body to it via sub_8244C1F0). Debug console vars `melee_target_lock_dist`
/// (float 0x827ACF00 = 1.4) and `melee_target_lock_angle` (cos at 0x827ACF04 =
/// -1.0, i.e. no angle limit). VERIFIED from code + image data:
/// - candidates: living humans within 1.4 m (3D, position to position), ANY
///   direction; 2.75 m (0x82089F5C = 7.5625 = 2.75^2) for a ped that is in a
///   melee fight with the attacker; downed/dead ones only in the front half
///   (dot >= 0) and only for the player.
/// - score = 0.9 * dot(stick dir (facing when no stick), dir to target)
///   + 0.1 * (1 - d^2/r^2) + 1.0 for the current target; best living target
///   wins, a downed one only when no living one is in range.
/// - chosen once per move start (cache reset in sub_82456550), the body turns
///   to it every frame of the move; no target -> face the stick direction.
/// - no step-in / lunge in either function: travel is the clip's root motion.
/// STILWATER_MELEE33=0 = s29 behaviour (4.5 m / 110 deg soft lock + 7 m/s snap-in).
pub(crate) fn melee33_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MELEE33").map_or(true, |v| v.trim() != "0"))
}
const LOCK_DIST: f32 = 1.4;
/// play121b #63 LIMB121: retail hit test (sub_82456550, VERIFIED structure): every frame of the attack a sphere of the move's
/// HitRadius is swept from the AttackLimb bone's previous position to its current one (MeleeMove+60 limb bits: right hand,
/// left hand, right foot, left foot -> human bone slots +2348/+2352/+2364/+2368) against the world (sub_82251878); humans
/// touched are hit. HitRange is not part of that test. Here: the attack clip is sampled at t-dt and t (impact window) on the
/// player's rig, bone R-Hand / L-Hand / R-Foot / L-Foot (GUESSED: retail bone slot = those bones; the +0.15 x (human+56)
/// offset retail adds to both ends is not applied, meaning not traced), swept vs the target capsule. Moves without a limb
/// or without a rig/clip use the old reach + cone test. STILWATER_LIMB121=0 = old (HitRange + HitRadius + 0.3 + 0.35 reach).
pub(crate) fn limb121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_LIMB121").map_or(true, |v| v.trim() != "0"))
}
/// play128 #63 MHIT128: retail melee.xtbl ImpactDir / ImpactForce drive the knock direction + strength, and
/// 'knock down from behind (NPC only)' knocks a ped down when hit from behind. STILWATER_MHIT128=0 = old.
pub(crate) fn mhit128_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MHIT128").map_or(true, |v| v.trim() != "0"))
}
fn limb_bone121(rig: &sr_anim::Rig, limb: u8) -> Option<usize> {
    let names: &[&str] = match limb { 1 => &["R-Hand", "r-wrist"], 2 => &["L-Hand", "l-wrist"], 3 => &["R-Foot", "R-Toe0"], 4 => &["L-Foot", "L-Toe0"], _ => return None };
    names.iter().find_map(|n| rig.find(n))
}
/// play121b: closest points between segments p0-p1 and q0-q1 -> (distance, point on p).
fn seg_seg121(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> (f32, Vec3) {
    let (d1, d2, r) = (p1 - p0, q1 - q0, p0 - q0);
    let (a, e, f) = (d1.dot(d1), d2.dot(d2), d2.dot(r));
    let (s, t) = if a <= 1e-8 && e <= 1e-8 { (0.0, 0.0) } else if a <= 1e-8 { (0.0, (f / e).clamp(0.0, 1.0)) } else {
        let c = d1.dot(r);
        if e <= 1e-8 { ((-c / a).clamp(0.0, 1.0), 0.0) } else {
            let b = d1.dot(d2);
            let den = a * e - b * b;
            let mut s = if den > 1e-8 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
            let mut t = (b * s + f) / e;
            if t < 0.0 { t = 0.0; s = (-c / a).clamp(0.0, 1.0); } else if t > 1.0 { t = 1.0; s = ((b - c) / a).clamp(0.0, 1.0); }
            (s, t)
        }
    };
    let cp = p0 + d1 * s;
    ((cp - (q0 + d2 * t)).length(), cp)
}
const LOCK_DIST_FIGHTING: f32 = 2.75;
const LOCK_COS: f32 = -1.0;
const SCORE_DIR: f32 = 0.9;
const SCORE_DIST: f32 = 0.1;
const SCORE_CURRENT: f32 = 1.0;

/// melee33: one retail target pick. `aim` = horizontal stick direction (zero =
/// none -> `facing`). Returns (target id, downed).
pub(crate) fn retail_select(
    me: Vec3,
    facing: f32,
    aim: Vec3,
    targets: &[CombatTarget],
    fighting: &[u64],
    downed: &[u64],
    current: Option<u64>,
) -> Option<(u64, bool)> {
    let fwd = facing_dir(facing);
    let aim = Vec3::new(aim.x, 0.0, aim.z);
    let aim = if aim.length_squared() > 1e-6 { aim.normalize() } else { fwd };
    let mut best_live: Option<(f32, u64)> = None;
    let mut best_down: Option<(f32, u64)> = None;
    for t in targets.iter().filter(|t| !t.receiver.health.is_dead()) {
        let c = t.capsule.bottom - Vec3::Y * t.capsule.radius; // feet, like the player position
        let d3 = c - me;
        let down = downed.contains(&t.id);
        let r = if !down && fighting.contains(&t.id) { LOCK_DIST_FIGHTING } else { LOCK_DIST };
        let d2 = d3.length_squared();
        if d2 > r * r {
            continue;
        }
        let h = Vec3::new(d3.x, 0.0, d3.z);
        let n = if h.length_squared() > 1e-6 { h.normalize() } else { fwd };
        let min_cos = if down { 0.0 } else { LOCK_COS };
        if fwd.dot(n) < min_cos {
            continue;
        }
        let mut score = SCORE_DIR * aim.dot(n) + SCORE_DIST * (1.0 - d2.min(r * r) / (r * r));
        if current == Some(t.id) && !down {
            score += SCORE_CURRENT;
        }
        let slot = if down { &mut best_down } else { &mut best_live };
        if slot.is_none_or(|b| score > b.0) {
            *slot = Some((score, t.id));
        }
    }
    best_live.map(|b| (b.1, false)).or(best_down.map(|b| (b.1, true)))
}

fn face_range() -> f32 { if melee29_on() { 4.5 } else { FACE_RANGE_OLD } }
fn face_half_deg() -> f32 { if melee29_on() { 110.0 } else { FACE_HALF_DEG_OLD } }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Button {
    Primary,
    Secondary,
    Special,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeleeMove {
    pub name: String,
    pub action: String,
    /// Clip name (lower case, no extension).
    pub clip: String,
    pub range: f32,
    pub radius: f32,
    pub force: f32,
    pub npc_damage: f32,
    pub player_damage: f32,
    pub next: [Vec<String>; 3],
    pub knockdown: bool,
    pub knockdown_behind: bool,
    pub moving: bool,
    /// Seconds: impact start / end, combo window start, start combo.
    pub impact: (f32, f32),
    pub combo_open: f32,
    pub combo_start: f32,
    /// audio33: retail `ImpactFoleyFlesh` / `ImpactFoleyWorld` cues.
    pub foley_flesh: String,
    pub foley_world: String,
    /// play121b LIMB121: melee.xtbl AttackLimb (0 none, 1 right hand, 2 left hand, 3 right foot, 4 left foot).
    pub limb: u8,
    /// play121b FXHIT121: melee.xtbl ImpactFX (lower case, empty = none).
    pub fx: String,
    /// play128 MHIT128: melee.xtbl ImpactDir (attacker space: X right GUESSED, Y up, Z forward; VERIFIED data).
    pub idir: Vec3,
}

/// Every move plus its clip.
#[derive(Clone, Debug, Default)]
pub struct MeleeBook {
    pub moves: HashMap<String, MeleeMove>,
    pub anims: HashMap<String, Anim>,
    /// play121 GUNWHIP121: firearm name (lower case) -> its retail gun melee moves.
    pub gun121: HashMap<String, Gun121>,
}

/// play121 GUNWHIP121: weapons.xtbl MeleeAttacks of one firearm, resolved to move names in
/// `MeleeBook::moves` (variants `<move>@<group>` carry the weapon group's GML1 clip).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gun121 {
    pub stand: String,
    pub moving: String,
    pub prone: String,
    /// Secondary_Fire_Sound (RFL_MELEE / RPG_MELEE).
    pub sound: String,
}

/// play121: GML1 trigger frames -> (impact start, impact end, combo window start, start combo) seconds
/// (same rules as `MeleeBook::from_tables`).
fn timing121(trig: &[(String, f32)]) -> ((f32, f32), f32, f32) {
    let frame = |n: &str| trig.iter().find(|(t, _)| t == n).map(|(_, f)| *f * FRAME);
    let i0 = frame("impact start").unwrap_or(6.0 * FRAME);
    let i1 = frame("impact end").unwrap_or(i0 + 6.0 * FRAME).max(i0 + FRAME);
    let open = frame("combo window start").unwrap_or(i1);
    let start = frame("start combo").unwrap_or(open + 6.0 * FRAME).max(open);
    ((i0, i1), open, start)
}

/// Action ID -> (clip, triggers (name, frame)) of one GML1 group.
fn gml_actions(gml: &sr_tables::Table, group: &str) -> HashMap<String, (String, Vec<(String, f32)>)> {
    fn walk(e: &sr_tables::Element, out: &mut HashMap<String, (String, Vec<(String, f32)>)>) {
        if e.name == "Action" {
            if let (Some(id), Some(file)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
                let clip = file.trim().to_ascii_lowercase();
                let clip = clip.trim_end_matches(".animx").to_owned();
                let mut trig = Vec::new();
                if let Some(t) = e.path("Triggers") {
                    for t in t.children.iter().filter(|c| c.name == "Trigger") {
                        if let (Some(n), Some(f)) = (t.text_at("Name"), t.f32_at("Frame")) {
                            trig.push((n.trim().to_ascii_lowercase(), f));
                        }
                    }
                }
                out.entry(id.trim().to_ascii_lowercase()).or_insert((clip, trig));
            }
            return;
        }
        for c in &e.children {
            walk(c, out);
        }
    }
    let mut out = HashMap::new();
    let sets = gml.records().iter().flat_map(|r| r.children_named("Groups")).flat_map(|g| g.children_named("Group"));
    for g in sets {
        if g.text_at("group").is_some_and(|n| n.trim().eq_ignore_ascii_case(group)) {
            walk(g, &mut out);
        }
    }
    out
}

impl MeleeBook {
    /// Moves from `melee.xtbl` whose attack action exists in the GML1
    /// `Default` (unarmed) group.
    pub fn from_tables(melee: &sr_tables::Table, gml: &sr_tables::Table) -> Self {
        let actions = gml_actions(gml, "Default");
        let mut moves = HashMap::new();
        for r in melee.records() {
            let Some(name) = r.text_at("Name") else { continue };
            let Some(action) = r.text_at("AttackAnim") else { continue };
            let Some((clip, trig)) = actions.get(&action.trim().to_ascii_lowercase()) else { continue };
            let frame = |n: &str| trig.iter().find(|(t, _)| t == n).map(|(_, f)| *f * FRAME);
            let flags: Vec<String> = r.list_at("Flags", "Flag").iter().map(|f| f.trim().to_ascii_lowercase()).collect();
            let links = |list: &str| -> Vec<String> {
                r.list_at(list, "MeleeMove").iter().map(|s| s.trim().to_ascii_lowercase()).filter(|s| !s.is_empty()).collect()
            };
            let i0 = frame("impact start").unwrap_or(6.0 * FRAME);
            let i1 = frame("impact end").unwrap_or(i0 + 6.0 * FRAME).max(i0 + FRAME);
            let open = frame("combo window start").unwrap_or(i1);
            let start = frame("start combo").unwrap_or(open + 6.0 * FRAME).max(open);
            let m = MeleeMove {
                name: name.trim().to_ascii_lowercase(),
                action: action.trim().to_owned(),
                clip: clip.clone(),
                range: r.f32_at("HitRange").unwrap_or(1.0).clamp(0.3, 3.0),
                radius: r.f32_at("HitRadius").unwrap_or(0.15).clamp(0.0, 1.0),
                force: r.f32_at("ImpactForce").unwrap_or(35.0),
                npc_damage: r.f32_at("DefaultDamage/NPCDamage").unwrap_or(50.0),
                player_damage: r.f32_at("DefaultDamage/PlayerDamage").unwrap_or(40.0),
                next: [links("NextPrimary"), links("NextSecondary"), links("NextSpecial")],
                knockdown: flags.iter().any(|f| f == "always knock down"),
                knockdown_behind: flags.iter().any(|f| f.starts_with("knock down from behind")),
                moving: flags.iter().any(|f| f == "moving attack"),
                impact: (i0, i1),
                combo_open: open,
                combo_start: start,
                foley_flesh: r.text_at("ImpactFoleyFlesh").map(|s| s.trim().to_owned()).unwrap_or_default(), // audio33
                foley_world: r.text_at("ImpactFoleyWorld").map(|s| s.trim().to_owned()).unwrap_or_default(), // audio33
                limb: match r.text_at("AttackLimb").map(|s| s.trim().to_ascii_lowercase()).as_deref() { Some("right hand") => 1, Some("left hand") => 2, Some("right foot") => 3, Some("left foot") => 4, _ => 0 }, // play121b
                fx: r.text_at("ImpactFX").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default(), // play121b
                idir: Vec3::new(r.f32_at("ImpactDir/X").unwrap_or(0.0), r.f32_at("ImpactDir/Y").unwrap_or(0.0), r.f32_at("ImpactDir/Z").unwrap_or(1.0)), // play128
            };
            moves.insert(m.name.clone(), m);
        }
        Self { moves, anims: HashMap::new(), gun121: HashMap::new() }
    }

    /// play121 GUNWHIP121: gun melee of every firearm in weapons.xtbl (Secondary_Fire_Sound set and a
    /// StandingSecondary move). The move record (damage, range, flags) comes from melee.xtbl (already in
    /// `moves` through the Default group); the clip is the weapon Animation_Group's GML1 action, looked up
    /// along arsenal::group_chain (VERIFIED: Pistol/SMG ps whip, AK ak whip, Shot Gun ak whip, RPG rl whip;
    /// chain fallbacks for Mac10/Revolver/Sniper/SawedOff/Spas12/Pimp GUESSED). Groups whose action has no
    /// triggers (Pistol, AK, SMG) take the triggers of the same clip in another group (AK whip: Shot Gun), else
    /// the Default action's (GUESSED reading: retail keeps triggers per action, these groups have none).
    pub fn load_gun121(&mut self, weapons: &sr_tables::Table, gml: &sr_tables::Table) {
        let names = ["default", "pistol", "ak", "shot gun", "smg", "mac10", "revolver", "rpg", "sniper", "sawedoff", "spas12", "pimp", "melee 1h", "melee"];
        let mut groups: HashMap<String, HashMap<String, (String, Vec<(String, f32)>)>> = HashMap::new();
        for g in names {
            groups.insert(g.to_string(), gml_actions(gml, g));
        }
        for r in weapons.records() {
            let Some(name) = r.text_at("Name") else { continue };
            let sound = r.text_at("Secondary_Fire_Sound").map(|s| s.trim().to_owned()).unwrap_or_default();
            let stand = r.text_at("MeleeAttacks/StandingSecondary").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
            if sound.is_empty() || stand.is_empty() {
                continue;
            }
            let moving = r.text_at("MeleeAttacks/MovingSecondary").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_else(|| stand.clone());
            let prone = r.text_at("MeleeAttacks/ProneAttackSecondary").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_default();
            let group = r.text_at("Animation_Group").map(|s| s.trim().to_ascii_lowercase()).unwrap_or_else(|| "pistol".into());
            let chain = crate::arsenal::group_chain(&group);
            let mut variant = |mv: &str| -> String {
                let Some(base) = self.moves.get(mv).cloned() else { return String::new() };
                let id = base.action.trim().to_ascii_lowercase();
                let Some((g, (clip, trig))) = chain.iter().find_map(|g| groups.get(g).and_then(|m| m.get(&id)).map(|a| (g.clone(), a.clone()))) else {
                    return mv.to_string();
                };
                let trig = if !trig.is_empty() { trig } else {
                    groups.values().filter_map(|m| m.get(&id)).find(|(c, t)| *c == clip && !t.is_empty()).map(|a| a.1.clone())
                        .or_else(|| groups.get("default").and_then(|m| m.get(&id)).map(|a| a.1.clone())).unwrap_or_default()
                };
                let key = format!("{mv}@{g}");
                if !self.moves.contains_key(&key) {
                    let (impact, combo_open, combo_start) = timing121(&trig);
                    let m = MeleeMove { name: key.clone(), clip, impact, combo_open, combo_start, next: [Vec::new(), Vec::new(), Vec::new()], ..base };
                    self.moves.insert(key.clone(), m);
                }
                key
            };
            let g = Gun121 { stand: variant(&stand), moving: variant(&moving), prone: if prone.is_empty() { String::new() } else { variant(&prone) }, sound };
            if !g.stand.is_empty() {
                self.gun121.insert(name.trim().to_ascii_lowercase(), g);
            }
        }
        let mut v: Vec<String> = self.gun121.iter().map(|(w, g)| format!("{w}={}/{}", g.stand, self.moves.get(&g.stand).map_or("?", |m| m.clip.as_str()))).collect();
        v.sort();
        log::info!("gunwhip121: {} firearms with gun melee: {}", v.len(), v.join(" "));
    }

    /// play121 GUNWHIP121: the gun melee move of `weapon` (lower case) for a press now.
    fn gun_move121(&self, weapon: &str, prone: bool, moving: bool) -> Option<&MeleeMove> {
        let g = self.gun121.get(weapon)?;
        let name = if prone && !g.prone.is_empty() { &g.prone } else if moving { &g.moving } else { &g.stand };
        self.moves.get(name).or_else(|| self.moves.get(&g.stand))
    }

    /// Clip names to load.
    pub fn clip_names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.moves.values().map(|m| m.clip.clone()).collect();
        v.sort();
        v.dedup();
        v
    }

    fn duration(&self, m: &MeleeMove) -> f32 {
        self.anims.get(&m.clip).map_or(m.combo_start + 0.25, |a| a.duration().max(m.impact.1 + FRAME))
    }

    /// melee17: retail prone attack on a downed NPC (primary = kick, secondary /
    /// special = stomp; the short/med/long choice is not recovered -> med, guessed).
    fn prone(&self, b: Button) -> Option<&MeleeMove> {
        self.prone_at(b, 1)
    }

    /// melee33: retail picks short / med / long by the squared distance from
    /// the attacker to the downed body's box (sub_82455BE8 vs the console
    /// vars melee_kick_*_range at 0x827ACEE0: 0.3025 / 1.69 / 6.76 = 0.55 /
    /// 1.3 / 2.6 m). `range` 0 / 1 / 2.
    fn prone_at(&self, b: Button, range: usize) -> Option<&MeleeMove> {
        let kind = if b == Button::Primary { "kick" } else { "stomp" };
        let len = ["short", "med", "long"][range.min(2)];
        self.moves.get(&format!("prone_{kind}_{len}")).or_else(|| self.moves.get(&format!("prone_{kind}_med")))
    }

    /// First move for a button press from idle.
    fn opener(&self, b: Button, moving: bool) -> Option<&MeleeMove> {
        let name = match (b, moving) {
            (Button::Primary, false) => "punch1r",
            (Button::Secondary, false) => "punch1l",
            (Button::Primary, true) => "punch_move_r",
            (Button::Secondary, true) => "punch_move_l",
            (Button::Special, _) => "kick1",
        };
        self.moves.get(name).or_else(|| self.moves.get("punch1r"))
    }
}

/// A move in progress.
#[derive(Clone, Debug)]
pub struct Active {
    pub mv: String,
    pub clip: String,
    pub t: f32,
    pub len: f32,
    queued: Option<Button>,
    hit: HashSet<u64>,
}

/// One landed hit (damage already applied to the target's receiver by the
/// caller through [`MeleeFrame::hits`]).
#[derive(Clone, Debug, PartialEq)]
pub struct MeleeHit {
    pub target: u64,
    pub damage: f32,
    pub knockdown: bool,
    /// Horizontal direction attacker -> target.
    pub dir: Vec3,
    pub force: f32,
    pub at: Vec3,
    pub mv: String,
    /// play128 MHIT128: retail ImpactDir in world space (unit, may point up / down).
    pub idir: Vec3,
    /// play128 MHIT128: the move has 'knock down from behind (NPC only)'.
    pub kd_behind: bool,
}

#[derive(Clone, Debug, Default)]
pub struct MeleeFrame {
    /// Move started this frame.
    pub started: Option<String>,
    pub hits: Vec<MeleeHit>,
    /// Facing (radians, 0 = -Z) the body should turn to.
    pub face: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct MeleeState {
    pub active: Option<Active>,
    /// melee17: a knocked-down NPC lies in reach in front (set by combat before
    /// `step`): openers become the retail prone kicks / stomps (melee.xtbl 426-580).
    pub prone_target: bool,
    /// melee33: set by combat before `step`: stick direction (world, zero =
    /// none), peds fighting the player, downed peds; `lock` = target of the
    /// current move (retail caches it per move).
    pub aim: Vec3,
    pub fighting: Vec<u64>,
    pub downed: Vec<u64>,
    pub lock: Option<u64>,
    /// play121 GUNWHIP121: set by combat before `step`: the held firearm (lower case) -> presses start its gun melee.
    pub gun121: Option<String>,
    /// play121: live harness secondary press (STILWATER_MELEE_ALT121=1); gun melee pose weight + last pose (fade out).
    pub live_alt121: bool,
    pub gw121_w: f32,
    pub gw121_hold: Vec<glam::Mat4>,
    /// play121b LIMB121: the player's rig (set by combat before `step`), for the limb sweep.
    pub rig121: Option<std::sync::Arc<sr_anim::Rig>>,
    counter: u32,
    /// Moves started / hits landed since start (logging, tests).
    pub swings: u32,
    pub landed: u32,
}

/// play128 MHIT128: retail ImpactDir (attacker space X right / Y up / Z forward) -> world, around the attacker -> target
/// direction `dn` (the attacker faces the target during the impact). `fwd` unused when `dn` is set. Non-finite -> `dn`.
pub fn idir128(local: Vec3, fwd: Vec3, dn: Vec3) -> Vec3 {
    let f = Vec3::new(dn.x, 0.0, dn.z).normalize_or(Vec3::new(fwd.x, 0.0, fwd.z).normalize_or(Vec3::Z));
    let right = Vec3::new(-f.z, 0.0, f.x);
    let w = (f * local.z + right * local.x + Vec3::Y * local.y).normalize_or(f);
    if w.is_finite() { w } else { f }
}

fn facing_dir(f: f32) -> Vec3 {
    Vec3::new(-f.sin(), 0.0, -f.cos())
}

fn dir_facing(d: Vec3) -> f32 {
    (-d.x).atan2(-d.z)
}

impl MeleeState {
    pub fn busy(&self) -> bool {
        self.active.is_some()
    }

    /// melee18: movement input cancels the move once its retail cancel
    /// window opened (the GML1 combo 'start' frame, after the impact) and no
    /// follow-up is queued; true when it was cancelled.
    pub fn cancel_to_move(&mut self, book: &MeleeBook) -> bool {
        let Some(a) = &self.active else { return false };
        let Some(m) = book.moves.get(&a.mv) else { return false };
        if a.queued.is_none() && a.t >= m.combo_start.max(m.impact.1) {
            self.active = None;
            return true;
        }
        false
    }

    fn start(&mut self, book: &MeleeBook, m: &MeleeMove, out: &mut MeleeFrame) {
        self.swings += 1;
        self.counter = self.counter.wrapping_add(1);
        out.started = Some(m.name.clone());
        self.active = Some(Active {
            mv: m.name.clone(),
            clip: m.clip.clone(),
            t: 0.0,
            len: book.duration(m),
            queued: None,
            hit: HashSet::new(),
        });
    }

    /// One frame. `press` = attack button pressed this frame; `me` =
    /// player feet, `facing` = body facing (radians), `view` = camera yaw
    /// direction (horizontal) used when nothing is in reach.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        book: &MeleeBook,
        dt: f32,
        press: Option<Button>,
        moving: bool,
        me: Vec3,
        facing: f32,
        view: Vec3,
        targets: &[CombatTarget],
    ) -> MeleeFrame {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let mut out = MeleeFrame::default();
        // Advance / chain.
        let mut next: Option<MeleeMove> = None;
        let mut done = false;
        if let Some(a) = self.active.as_mut() {
            a.t += dt;
            if let Some(m) = book.moves.get(&a.mv) {
                // melee17: retail buffers the next press only from the GML1
                // "combo window start" trigger (s17-combo_feel #2), small grace.
                if let Some(b) = press
                    && a.queued.is_none()
                    && a.t >= m.combo_open.min(m.combo_start) - 2.0 * FRAME
                {
                    a.queued = Some(b);
                }
                if let Some(b) = a.queued
                    && a.t >= m.combo_start
                {
                    let list = &m.next[b as usize];
                    if !list.is_empty() {
                        next = book.moves.get(&list[self.counter as usize % list.len()]).cloned();
                    }
                }
            }
            done = next.is_none() && a.t >= a.len;
        }
        if let Some(n) = next {
            self.start(book, &n, &mut out);
        } else if done {
            self.active = None;
        }
        let r33 = melee33_on();
        let mut pick: Option<(u64, bool)> = None;
        if r33 && (out.started.is_some() || (press.is_some() && self.active.is_none())) {
            pick = retail_select(me, facing, self.aim, targets, &self.fighting, &self.downed, self.lock);
        }
        let prone = if r33 { pick.is_some_and(|p| p.1) } else { self.prone_target };
        if press.is_some() && self.gun121.is_some() && self.active.is_none() { log::info!("prone138: gun melee press: pick {:?} prone {prone} downed {:?} prone move {:?}", pick, self.downed, self.gun121.as_ref().and_then(|g| book.gun121.get(g)).map(|g| g.prone.clone())); } // play138 #183 diag
        // melee33: body-box distance approximated as feet distance - 0.3 m (GUESSED; no body box here).
        let prone_range = pick.filter(|p| p.1).and_then(|p| targets.iter().find(|t| t.id == p.0)).map_or(1, |t| {
            let c = t.capsule.bottom;
            let d = (Vec3::new(c.x - me.x, 0.0, c.z - me.z).length() - 0.3).max(0.0);
            if d * d <= 0.3025 { 0 } else if d * d <= 1.69 { 1 } else { 2 }
        });
        if self.active.is_none()
            && let Some(b) = press
            && out.started.is_none()
            && let Some(m) = (if let Some(g) = &self.gun121 { book.gun_move121(g, prone, moving) } // play121 GUNWHIP121
                else { (if prone { if r33 { book.prone_at(b, prone_range) } else { book.prone(b) } } else { None }).or_else(|| book.opener(b, moving)) }).cloned()
        {
            self.start(book, &m, &mut out);
        }
        if r33 {
            if out.started.is_some() {
                self.lock = pick.map(|p| p.0);
            } else if self.active.is_none() {
                self.lock = None;
            }
        }
        // Soft lock: face the nearest target in front when a move starts.
        let mut face = facing;
        if r33 {
            // melee33: face the move's target every frame; no target -> the
            // stick direction at the move start, else keep the facing.
            let tgt = self.lock.and_then(|id| targets.iter().find(|t| t.id == id)).map(|t| t.capsule.bottom);
            if let Some(c) = tgt {
                let d = Vec3::new(c.x - me.x, 0.0, c.z - me.z);
                if d.length() > 0.05 {
                    face = dir_facing(d.normalize());
                }
                out.face = Some(face);
            } else if out.started.is_some() {
                let a = Vec3::new(self.aim.x, 0.0, self.aim.z);
                if a.length_squared() > 1e-6 {
                    face = dir_facing(a.normalize());
                }
                out.face = Some(face);
            }
        } else if out.started.is_some() {
            let v = Vec3::new(view.x, 0.0, view.z).normalize_or(facing_dir(facing));
            let best = targets
                .iter()
                .filter(|t| !t.receiver.health.is_dead())
                .filter_map(|t| {
                    let c = t.capsule.bottom;
                    let d = Vec3::new(c.x - me.x, 0.0, c.z - me.z);
                    let l = d.length();
                    (l < face_range() && l > 0.05 && v.angle_between(d / l).to_degrees() <= face_half_deg()).then_some((l, d / l)) // coord29
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            face = dir_facing(best.map_or(v, |b| b.1));
            out.face = Some(face);
        }
        // Hits inside the impact window.
        if let Some(a) = self.active.as_mut()
            && let Some(m) = book.moves.get(&a.mv)
            && a.t >= m.impact.0
            && a.t - dt <= m.impact.1
        {
            let fwd = facing_dir(face);
            let reach = m.range + m.radius + PED_RADIUS + BODY_REACH;
            // play121b LIMB121: limb sweep (t-dt -> t, inside the impact window) in world space.
            let sweep = if limb121_on() && m.limb != 0 { self.rig121.as_ref().and_then(|rig| {
                let clip = book.anims.get(&a.clip)?;
                let bone = limb_bone121(rig, m.limb)?;
                let t1 = a.t.min(m.impact.1);
                let t0 = (a.t - dt).max(m.impact.0).min(t1);
                let model = glam::Mat4::from_rotation_translation(glam::Quat::from_rotation_y(face + std::f32::consts::PI), me);
                let at = |t: f32| -> Option<Vec3> { let g = clip.sample(rig, t); let q = g.get(bone)?.w_axis.truncate(); let w = model.transform_point3(Vec3::new(-q.x, q.y, q.z)); w.is_finite().then_some(w) };
                let ahead178 = if crate::hit178::on() { fwd * crate::hit178::AHEAD } else { Vec3::ZERO }; // fix178 HIT178: retail pushes both ends 0.15 m along the attacker's forward (the hand bone is the wrist)
                Some((at(t0)? + ahead178, at(t1)? + ahead178))
            }) } else { None };
            for t in targets {
                if t.receiver.health.is_dead() || a.hit.contains(&t.id) {
                    continue;
                }
                let c = t.capsule.bottom;
                let d = Vec3::new(c.x - me.x, 0.0, c.z - me.z);
                let l = d.length();
                /* play138 PRONE138 (#183): a prone kick / stomp on a LYING target: the body lies flat around its position, not a standing
                   capsule, so the limb-vs-standing-capsule sweep misses it (13356: foot passed beside the body, no hit) -> use the reach + cone
                   test below (retail HitRange 0.8 m VERIFIED melee.xtbl; the flat-body geometry is GUESSED). */
                let flat138 = crate::combat::prone138_on() && m.name.contains("prone") && self.downed.contains(&t.id);
                if !flat138 && let Some((p0, p1)) = sweep { // play121b LIMB121
                    // play128 MHIT128: a downed (lying) ped is low - a standing punch / finisher swings over it (retail limb sphere
                    // vs the human's body; lying body = sphere r 0.3 at 0.3 m, top 0.6 m GUESSED). Prone kicks / stomps keep the old capsule.
                    let top128 = if mhit128_on() && self.downed.contains(&t.id) && !m.name.contains("prone") { t.capsule.bottom } else { t.capsule.top };
                    let (dist, cp) = seg_seg121(p0, p1, t.capsule.bottom, top128);
                    let rel = p1 - me; let side = Vec3::new(-fwd.z, 0.0, fwd.x); // play121b diag: limb in the attacker frame (fwd, side, up)
                    if l < 3.0 { log::debug!("limb121: {} t {:.2} target {} dist {:.2} need {:.2} horiz {:.2} limb fwd {:.2} side {:.2} up {:.2} target top {:.2}", m.name, a.t, t.id, dist, m.radius + t.capsule.radius, l, rel.dot(fwd), rel.dot(side), rel.y, t.capsule.top.y - me.y); }
                    if dist > m.radius + t.capsule.radius { continue; }
                    let dn = if l > 0.05 { d / l } else { fwd };
                    a.hit.insert(t.id);
                    self.landed += 1;
                    log::info!("limb121: HIT {} with {} limb {} at {:.2} m (sweep {:.2} m)", t.id, m.name, m.limb, l, (p1 - p0).length());
                    out.hits.push(MeleeHit { target: t.id, damage: m.npc_damage, knockdown: m.knockdown, dir: dn, force: m.force, at: cp, mv: m.name.clone(), idir: idir128(m.idir, fwd, dn), kd_behind: m.knockdown_behind });
                    continue;
                }
                let dy = c.y - t.capsule.radius - me.y;
                if l > reach || dy.abs() > 1.2 {
                    continue;
                }
                let dn = if l > 0.05 { d / l } else { fwd };
                if fwd.angle_between(dn).to_degrees() > HALF_CONE_DEG && l > 0.4 {
                    continue;
                }
                a.hit.insert(t.id);
                self.landed += 1;
                out.hits.push(MeleeHit {
                    target: t.id,
                    damage: m.npc_damage,
                    knockdown: m.knockdown,
                    dir: dn,
                    force: m.force,
                    at: Vec3::new(c.x, me.y + 1.4, c.z),
                    mv: m.name.clone(),
                    idir: idir128(m.idir, fwd, dn), // play128
                    kd_behind: m.knockdown_behind,
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::Capsule;
    use sr_gameplay::{DamageReceiver, Health};

    fn book() -> MeleeBook {
        let mk = |name: &str, p: &[&str], i0: f32, i1: f32, cs: f32, kd: bool| MeleeMove {
            name: name.into(),
            action: name.into(),
            clip: format!("clip_{name}"),
            range: 1.0,
            radius: 0.15,
            force: 35.0,
            npc_damage: 75.0,
            player_damage: 40.0,
            next: [p.iter().map(|s| s.to_string()).collect(), vec![], vec![]],
            knockdown: kd,
            knockdown_behind: false,
            moving: false,
            impact: (i0 * FRAME, i1 * FRAME),
            combo_open: i1 * FRAME,
            combo_start: cs * FRAME,
            foley_flesh: String::new(), // audio33
            foley_world: String::new(),
            limb: 0, // play121b
            fx: String::new(),
            idir: Vec3::Z, // play128
        };
        let mut b = MeleeBook::default();
        for m in [
            mk("punch1r", &["punch2r"], 3.0, 8.0, 13.0, false),
            mk("punch1l", &["punch2r"], 4.0, 9.0, 15.0, false),
            mk("punch2r", &["finish1r"], 4.0, 11.0, 19.0, false),
            mk("finish1r", &[], 9.0, 17.0, 32.0, true),
            mk("kick1", &[], 6.0, 12.0, 20.0, false),
        ] {
            b.moves.insert(m.name.clone(), m);
        }
        b
    }

    fn target(id: u64, at: Vec3) -> CombatTarget {
        CombatTarget { id, capsule: Capsule::standing(at), faction: None, receiver: DamageReceiver::new(Health::with_maximum(150.0)) }
    }

    #[test]
    fn press_starts_punch_and_hits_once_in_window() {
        let b = book();
        let mut s = MeleeState::default();
        let ts = [target(7, Vec3::new(0.0, 0.0, -1.0)), target(8, Vec3::new(0.0, 0.0, 3.0))];
        let f = s.step(&b, 1.0 / 60.0, Some(Button::Primary), false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &ts);
        assert_eq!(f.started.as_deref(), Some("punch1r"));
        let mut hits = 0;
        for _ in 0..30 {
            hits += s.step(&b, 1.0 / 60.0, None, false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &ts).hits.len();
        }
        assert_eq!(hits, 1, "one hit on the ped in front, none behind");
    }

    #[test]
    fn combo_chain_to_finisher_at_any_fps() {
        for hz in [30.0f32, 60.0, 240.0] {
            let b = book();
            let mut s = MeleeState::default();
            let mut seen = Vec::new();
            let mut t = 0.0f32;
            while t < 2.0 {
                // Mash the button every 0.1 s.
                let press = ((t * 10.0).fract() < 1.0 / hz * 10.0).then_some(Button::Primary);
                let f = s.step(&b, 1.0 / hz, press, false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &[]);
                if let Some(m) = f.started {
                    seen.push(m);
                }
                t += 1.0 / hz;
            }
            assert!(seen.starts_with(&["punch1r".to_string(), "punch2r".into(), "finish1r".into()]), "{hz}: {seen:?}");
        }
    }

    #[test]
    fn faces_target_when_attacking() {
        let b = book();
        let mut s = MeleeState::default();
        let ts = [target(1, Vec3::new(0.9, 0.0, -0.9))];
        let f = s.step(&b, 1.0 / 60.0, Some(Button::Primary), false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &ts);
        let face = f.face.unwrap();
        assert!((facing_dir(face) - Vec3::new(1.0, 0.0, -1.0).normalize()).length() < 1e-3);
    }

    /// melee33: retail lock (sub_824541F8): 1.4 m any direction, 2.75 m for a
    /// ped fighting the player, stick direction decides, current target sticks.
    #[test]
    fn retail_select_rules() {
        let me = Vec3::ZERO;
        // Behind at 1.2 m locks (no angle limit); 2 m ahead does not.
        let ts = [target(1, Vec3::new(0.0, 0.0, 1.2)), target(2, Vec3::new(0.0, 0.0, -2.0))];
        assert_eq!(retail_select(me, 0.0, Vec3::ZERO, &ts, &[], &[], None), Some((1, false)));
        // Nothing within 1.4 m -> no lock; a fighter at 2.5 m locks.
        let ts = [target(3, Vec3::new(0.0, 0.0, -2.5))];
        assert_eq!(retail_select(me, 0.0, Vec3::ZERO, &ts, &[], &[], None), None);
        assert_eq!(retail_select(me, 0.0, Vec3::ZERO, &ts, &[3], &[], None), Some((3, false)));
        // Two in range: the stick picks.
        let ts = [target(4, Vec3::new(1.0, 0.0, 0.0)), target(5, Vec3::new(-1.0, 0.0, 0.0))];
        assert_eq!(retail_select(me, 0.0, Vec3::X, &ts, &[], &[], None), Some((4, false)));
        assert_eq!(retail_select(me, 0.0, Vec3::NEG_X, &ts, &[], &[], None), Some((5, false)));
        // +1.0 for the current target beats a side target the stick points at
        // (0.9 + 0.05 vs 0 + 0.05 + 1.0), not one straight opposite the stick.
        let ts2 = [target(4, Vec3::new(1.0, 0.0, 0.0)), target(5, Vec3::new(0.0, 0.0, -1.0))];
        assert_eq!(retail_select(me, 0.0, Vec3::X, &ts2, &[], &[], Some(5)), Some((5, false)));
        assert_eq!(retail_select(me, 0.0, Vec3::X, &ts, &[], &[], Some(5)), Some((4, false)));
        // Downed: front half only, and only when no living target is in range.
        let ts = [target(6, Vec3::new(0.0, 0.0, 1.0))];
        assert_eq!(retail_select(me, 0.0, Vec3::ZERO, &ts, &[], &[6], None), None);
        let ts = [target(6, Vec3::new(0.0, 0.0, -1.0)), target(7, Vec3::new(1.0, 0.0, 0.0))];
        assert_eq!(retail_select(me, 0.0, Vec3::ZERO, &ts, &[], &[6], None), Some((7, false)));
        assert_eq!(retail_select(me, 0.0, Vec3::ZERO, &ts[..1], &[], &[6], None), Some((6, true)));
    }

    /// play121 GUNWHIP121: with a firearm held, a secondary press starts the gun's melee move (no combo chain),
    /// the hit lands in its impact window; unarmed presses are unchanged.
    #[test]
    fn gunwhip121_gun_move() {
        let mut b = book();
        let mut whip = b.moves["kick1"].clone();
        whip.name = "pistol_stand@pistol".into();
        whip.clip = "gml1_ps_rd_whip".into();
        whip.knockdown = true;
        b.moves.insert(whip.name.clone(), whip);
        b.gun121.insert("glock".into(), Gun121 { stand: "pistol_stand@pistol".into(), moving: "pistol_stand@pistol".into(), prone: String::new(), sound: "RFL_MELEE".into() });
        let mut st = MeleeState { gun121: Some("glock".into()), ..Default::default() };
        let ts = [target(1, Vec3::new(0.0, 0.0, -1.0))];
        let f = st.step(&b, 1.0 / 60.0, Some(Button::Secondary), false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &ts);
        assert_eq!(f.started.as_deref(), Some("pistol_stand@pistol"));
        let mut hits = 0;
        for i in 0..120 {
            let f = st.step(&b, 1.0 / 60.0, (i < 40).then_some(Button::Secondary), false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &ts);
            assert!(f.started.is_none(), "gun melee has no combo chain");
            hits += f.hits.iter().filter(|h| h.knockdown).count();
        }
        assert_eq!(hits, 1);
        st.gun121 = None;
        let f = st.step(&b, 1.0 / 60.0, Some(Button::Secondary), false, Vec3::ZERO, 0.0, Vec3::NEG_Z, &ts);
        assert_eq!(f.started.as_deref(), Some("punch1l"));
    }
}
