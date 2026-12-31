// SPDX-License-Identifier: Apache-2.0
//! sr2combat57: SR2-mode melee combat + simple NPC AI (so tss01 Jailbreak can be played past the
//! doctor beatdown). STILWATER_SR2COMBAT57=0 = old (no combat).
//!
//! RETAIL DATA (read at runtime from the SR2 install, compiled-in fallback = the same numbers):
//! - melee.xtbl <MeleeMove>: unarmed chain punch1R/punch1L -> punch2R/punch2L -> finish1R/2R/1L/2L,
//!   kick1; NPCDamage (dealt to NPCs) / PlayerDamage (dealt to the player), ImpactForce, flags
//!   'always knock down', 'synched melee combo', 'melee finisher', 'unblockable'.
//! - Anim_Files.xtbl triggers (30 fps frames): 'impact start'/'impact end' = hit window,
//!   'combo window start' = next press accepted, 'start combo' = next move may begin.
//! - <preset>_pre.xtbl Spawn_Info_Rank -> spawn_info_ranks.xtbl Hit_Points / Knockdown_Points /
//!   Melee_Damage_Modifier (doctor/guards/Carlos 'Civilian - Normal' 300 / 200 / .45, Player 1000 / 300 / 1).
//! GUESSED (marked below): state-name -> clip file (by analogy with POL1.xtbl: 'punch L 2' =
//! pol1_mc_rd_atkl_b -> gml1_mc_rd_atkl_b), 'kick' clip, reach/cone hit test (retail = limb sphere
//! HitRadius), AI timings, knockdown accumulator decay, finisher victim distance, PC buttons.
//!
//! API for sr2_mission (sr2mission57 natives): free functions over a thread_local world (main thread).
//! Names are case-insensitive; "#PLAYER1#" is the player.

use glam::{Mat4, Quat, Vec3};
use sr_anim::sr2_pose::{Sr2Clip, Sr2PedClips, Sr2PedState, Sr2Player};
use std::cell::RefCell;
use std::collections::HashMap;

pub(crate) const PLAYER: &str = "#player1#";

/// STILWATER_SR2COMBAT57 (default ON; =0 = old: no SR2 combat).
pub(crate) fn enabled() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(enabled_raw146); } enabled_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn enabled_raw146() -> bool {
    !std::env::var("STILWATER_SR2COMBAT57").is_ok_and(|v| v.trim() == "0")
}

/// combat63: STILWATER_COMBAT63 (default ON; =0 = sr2combat57 behaviour): input buffer, soft lock-on + lunge,
/// hit-stop + knockback, stomp on downed enemies, grab / human shield (retail GML1_MG_* / GML1_HS_* clips).
/// fix64: ASSIST64 (default ON, =0 old) - followers (order Follow the player, e.g. Carlos in tss01) attack
/// whoever attacks the player instead of standing idle (retail followers join fights; radius GUESSED).
pub(crate) fn assist64_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(assist64_on_raw146); } assist64_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn assist64_on_raw146() -> bool { std::env::var("STILWATER_ASSIST64").map_or(true, |v| v.trim() != "0") }
/// fix64: ASSIST64 engage radius around the follower (m, GUESSED).
const ASSIST_R64: f32 = 15.0;

/// fight65: STILWATER_FIGHT65 (default ON, =0 old) - retail SR2 melee pacing so the tss01 'Kill the guards' brawl
/// is winnable: player attacks start at the retail 'start player attack anim' frame (Anim_Files.xtbl), NPC attack
/// delay by number of attackers (gameplay_constants Melee_attack_speeds), NPC combo / hit-to-attack / block odds per
/// AI rank (ai_rank_attribs.xtbl via spawn_info_ranks rank_numeric), block = 85 % less damage (Block_Percent),
/// knockdown points regen 5/s, player health regen (8 s wait, 50 hp/s), difficulty Normal damage received x0.75.
pub(crate) fn fight65_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| enabled() && std::env::var("STILWATER_FIGHT65").map_or(true, |v| v.trim() != "0"))
}
// fight65 retail numbers (VERIFIED dump _engine_scratch/s65/fight65/x, common.vpp_pc):
/// gameplay_constants.xtbl Melee_attack/Melee_attack_speeds: NPC attack delay (s) for 1 / 2 / 3+ attackers on the target.
const ATK_DELAY65: [(f32, f32); 3] = [(0.75, 1.25), (1.0, 2.0), (1.5, 2.5)];
/// gameplay_constants.xtbl Melee_attack/Block_Percent: share of the damage a block cancels.
const BLOCK_PCT65: f32 = 0.85;
/// gameplay_constants.xtbl Melee_Knockdown_Point_Regeneration (points/s).
const KD_REGEN65: f32 = 5.0;
/// gameplay_constants.xtbl player_health: restore_wait_time_ms 8000, restore_per_sec_sp 50, restore_max_pct_sp 1.
const REGEN_WAIT65: f32 = 8.0;
const REGEN_PER_S65: f32 = 50.0;
/// difficulty_levels.xtbl 'SP Difficulty Levels' level 1 (Normal) Damage_Received_Mult (Normal = default difficulty GUESSED).
const DIFF_RECV65: f32 = 0.75;
/// fight65: hits taken more than this apart start a new 'hit streak' for React_after_hits (s, GUESSED).
const STREAK_GAP65: f32 = 1.5;
/// ai_rank_attribs.xtbl <Melee> per AI rank 0..3 (VERIFIED dump; loaded from the xtbl when present).
#[derive(Clone, Copy, Debug)]
struct AiMelee65 { react_hits: f32, combo: f32, hit_to_attack: (f32, f32), block_odds: f32 }
const AI_MELEE65: [AiMelee65; 4] = [
    AiMelee65 { react_hits: 2., combo: 0.2, hit_to_attack: (0.7, 1.2), block_odds: 0.2 },
    AiMelee65 { react_hits: 2., combo: 0.3, hit_to_attack: (0.6, 0.9), block_odds: 0.3 },
    AiMelee65 { react_hits: 2., combo: 0.4, hit_to_attack: (0.5, 0.8), block_odds: 0.6 },
    AiMelee65 { react_hits: 2., combo: 0.5, hit_to_attack: (0.4, 0.7), block_odds: 0.8 },
];
/// Anim_Files.xtbl 'start player attack anim' (frames @30): the player's attack clip starts here (skips the NPC wind-up).
const PSTART_FALLBACK65: &[(&str, f32)] = &[
    ("gml1_mc_rd_atkl_a", 5.), ("gml1_mc_rd_atkl_b", 7.), ("gml1_mc_rd_atkl_c", 6.),
    ("gml1_mc_rd_atkr_a", 5.), ("gml1_mc_rd_atkr_b", 7.), ("gml1_mc_rd_atkr_c", 3.),
];

pub(crate) fn on63() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| enabled() && std::env::var("STILWATER_COMBAT63").map_or(true, |v| v.trim() != "0"))
}
/// fight66: STILWATER_FIGHT66 (default ON, =0 old) - retail SR2 PC melee controls (static_US.le_strings tutorial text):
/// LMB = ATTACK_PRIMARY = right punch, RMB = ATTACK_SECONDARY = left punch ('While unarmed, PRIMARY or SECONDARY will throw
/// a right or left punch'; 'Alternate SECONDARY and PRIMARY attacks to do different Combo Attacks'), LMB+RMB together = block
/// ('Using both ... at the same time lets you perform a block'), press and HOLD = charged power attack ('Use charged power
/// attacks by pressing and holding PRIMARY / SECONDARY') -> melee.xtbl punch3R/punch3L ('always knock down', 95 dmg; mapping GUESSED).
/// Old (=0): RMB held = block, middle mouse / Q = kick.
pub(crate) fn fight66_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_FIGHT66").map_or(true, |v| v.trim() != "0"))
}
/// fight66: STILWATER_GRAB66 (default ON, =0 old F-only grab) - retail SR2 PC grab bind = Ctrl (default PC controls:
/// 'Ctrl (tap) + direction = shove/quick throw, Ctrl (hold) = human shield, Ctrl = throw the hostage, RMB = kill the hostage';
/// tutorial text 'Tapping GRAB will perform a quick throw instead of taking a Human Shield', 'press ATTACK_SECONDARY to execute').
/// F still grabs too. Q = let the hostage go (GUESSED, retail 'hs release' key not found).
pub(crate) fn grab66_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_GRAB66").map_or(true, |v| v.trim() != "0"))
}
/// fight67: STILWATER_GRAB67 (default ON once verified, =0 = GRAB66) - retail SR2 grab rules (user c66_1 'grabbing is weird,
/// unreliable': whiff at 1.7 m, tap-throw only after the whole 1.43 s grab clip, victim slid to a GUESSED spot):
/// gameplay_constants.xtbl Grab_Offsets (Melee_Grab / Melee_Grab_Away / HS_Stand) place the victim, Anim_Files.xtbl
/// 'grab throw cutoff' (MG_Grab_Unarmd_A f13, Away f12) = Ctrl released before it = quick throw at once with the retail
/// directional MG_Thrw_Frn/Bck/Lft/Rgt(+Awy) pairs, victim facing away = MG_Grab_Unarmd_Away, throws/toss/release move the
/// victim by the clip header root motion until 'human shield thrown end', grabber free at 'free move'.
pub(crate) fn grab67_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| grab66_on() && std::env::var("STILWATER_GRAB67").map_or(true, |v| v.trim() != "0"))
}
/// fight67 retail: gameplay_constants Grab_Min_Distance_Unarmed 1.25 read as the gap between the two bodies (GUESSED:
/// + 2 x 0.35 m capsule radius -> 1.95 m centre distance) in the front half; any side within 1.25 m (GUESSED).
const GRAB_REACH67: f32 = 1.25 + 0.7;
const GRAB_CONE67: f32 = 180.0;
const MELEE_GRAB67: Vec3 = Vec3::new(-0.021, 0.0, 0.864);
const MELEE_AWAY67: Vec3 = Vec3::new(0.0, 0.0, 0.826);
const HS_STAND67: Vec3 = Vec3::new(-0.086, 0.0, 0.53);
/// Anim_Files 'grab throw cutoff' (30 fps frames)
const CUTOFF67: f32 = 13.0 / 30.0;
const CUTOFF_AWAY67: f32 = 12.0 / 30.0;
/// GUESSED: victim pulled to the Melee_Grab spot in this time (retail snap unknown); whiff clip cancellable after
const REACH_T67: f32 = 0.2;
/// look69: retail gameplay_constants Grab_Offsets Ragdoll_Grab_Faceup (0,0,0.15) / Ragdoll_Grab_Facedown (0.388,0,-0.27)
/// = victim root in the grabber frame at the pickup start. anim_pc headers (1.6 s / 1.533 s, no root turn): FceUp_A rm z
/// +0.114, FceUp_B rm z -0.448 -> a face-up victim must face the grabber (0.15 + 0.448 - 0.114 = 0.48 ~ HS_Stand 0.53);
/// FceDwn_B rm (0.024,0,0.489), victim facing the grabber's way (GUESSED reading). Victim root ends at HS_Stand (GUESSED
/// smooth curve), body pulled to the start spot in PKUP_T69 (GUESSED; retail moves the grabber).
const RAGDOLL_UP69: Vec3 = Vec3::new(0.0, 0.0, 0.15);
const RAGDOLL_DN69: Vec3 = Vec3::new(0.388, 0.0, -0.27);
const PKUP_T69: f32 = 0.35;
/// look69 COMBAT69 (STILWATER_COMBAT69, =0 old): user s69 'hard to hit who I'm going for, can't do any stomps / downed attacks'.
/// - player melee / grab target = best enemy along the AIM direction (WASD move input, camera-relative; none = body facing),
///   scored distance + strong off-angle penalty, the current lock kept while it stays in the cone (soft lock) - GUESSED weights
///   (retail melee target code is in the exe).
/// - downed attacks: any enemy lying (falling / down / first 0.4 s of the get-up) that the aim picks over the standing ones gets
///   the retail prone moves: LMB = prone_stomp_med (gml1_mc_rd_atkps_b), RMB = prone_kick_med (gml1_mc_rd_atkpk_b), melee.xtbl damage.
/// - knocked-down enemies lie DOWN69 s before getting up (was 1.2 s GUESSED; too short to reach them - GUESSED too).
pub(crate) fn combat69_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_COMBAT69").map_or(true, |v| v.trim() != "0"))
}
const DOWN69: f32 = 2.2;
/// coord72 (session 72): STILWATER_DOWN72 (default ON, =0 old) - user s72: 'if i get knocked down i'm pretty much fucked, they keep
/// attacking me and i can't get up'. Evidence (job 8542 log 14:02:26-14:02:40): knocked at kd 341/300, then 7 nightstick prone
/// attacks in 9 s from 3 guards; every one reset down_t (DOWN69 2.2 s never reached) and added to kd_acc (831/300), so the first
/// standing hit after the get-up knocked the player down again. Fix (GUESSED, retail feel): for the PLAYER a prone hit does not
/// reset the down timer nor push the player back down from the get-up, prone hits add no knockdown points, the player gets up
/// after DOWN_PLAYER72 s, has KD_IMMUNE72 s of knockdown immunity after standing up (damage still applies), and at most
/// PRONE_MAX72 prone attack lands per knockdown (other attackers wait). NPC victims keep the s69/s70 behaviour.
pub(crate) fn down72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_DOWN72").map_or(true, |v| v.trim() != "0"))
}
const DOWN_PLAYER72: f32 = 1.1; // GUESSED
/// coord72: STILWATER_RING72 (default ON, =0 old) - melee crowd: every attacker ran straight at the target's centre (a blob of
/// cops on the player, clipping, swinging through each other). Retail gameplay_constants Melee_attack_speeds lists 1..3
/// attackers -> at most RING_ACTIVE72 NPCs (the nearest) close in on one target; the others hold a ring at RING_WAIT72 m,
/// facing the fight, and step in when a slot frees up. Active attackers approach from their own side (bearing kept, spread
/// RING_SPREAD72 rad from the others) instead of the same point. GUESSED (retail AI code not decoded).
pub(crate) fn ring72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_RING72").map_or(true, |v| v.trim() != "0"))
}
const RING_ACTIVE72: usize = 3;
const RING_WAIT72: f32 = 3.4;
const RING_SPREAD72: f32 = 0.9;
const KD_IMMUNE72: f32 = 2.5; // GUESSED
const PRONE_MAX72: u8 = 1; // GUESSED
/// melee72 (session 72): STILWATER_MELEE72 (default ON, =0 old) - melee feel fixes from the tss01 yard fight (job 8720):
/// - TURN: the player's punch locks onto an NPC that is attacking him from the side / behind within MELEE_TURN_R72 m when
///   nothing is in the front cone (guard5 hit the player from the left 4x while every punch went into the air; GUESSED,
///   retail soft-lock rules not decoded - Power_Attack_Angle 360 is the only retail angle).
/// - TAKE TURNS: an NPC does not start a standing swing at a target while another NPC's swing at the same target is still
///   less than TURN_GAP72 s old - guard3 + guard4 landed 0.12 s apart = one unreadable double hit (GUESSED).
/// - BODIES: walking / standing NPCs keep CORPSE_R72 m off a lying body (capsule along the fallen body, CORPSE_LEN72 m;
///   Carlos stood on a dead guard's chest, shot 8720 a_58). Bodies lie forward for a front fall, backward for a back fall (GUESSED).
/// - SPACE: NPCs keep PLAYER_GAP72 m (body centres) from the standing player (was 0.6 m like NPC-NPC: bodies overlapped in a punch).
/// - LUA TARGET: Attack/Follow('#closest_player#' / '#player#') = the player (matched no fighter: guards stood idle).
pub(crate) fn melee72_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_MELEE72").map_or(true, |v| v.trim() != "0"))
}
const MELEE_TURN_R72: f32 = 2.0; // GUESSED
/// melee92: STILWATER_MELEE92 (default ON, =0 old): melee animation selection / blending fixes (s92 user: 'Melee combat still
/// looks off in terms of animations'). See docs/agent_notes/melee92.md.
pub(crate) fn melee92_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on63() && std::env::var("STILWATER_MELEE92").map_or(true, |v| v.trim() != "0"))
}
/// melee92 QA only: QA_KEYS61 'm92=cmd:npc' (sr2_qa55). front / back = put the NPC 1.15 m in front of the player facing him / facing
/// away (full hp, invulnerable, passive); atk = it attacks the player; idle = passive again; hp = full hp.
pub(crate) fn qa92(cmd: &str) {
    if !enabled() { return; }
    with(|w| {
        let (c, n) = cmd.split_once(':').unwrap_or((cmd, ""));
        let n = n.trim().to_ascii_lowercase();
        let Some(p) = w.idx(PLAYER) else { return };
        let Some(j) = w.fighters.iter().position(|f| !f.player && !n.is_empty() && f.name.contains(&n)) else { log::info!("melee92 QA: {cmd}: no fighter"); return };
        let (pp, py) = (w.fighters[p].pos, w.fighters[p].yaw);
        let fw = Vec3::new(py.sin(), 0., py.cos());
        let f = &mut w.fighters[j];
        match c.trim() {
            "front" | "back" => {
                f.pos = Vec3::new(pp.x, f.pos.y, pp.z) + fw * 1.15;
                f.yaw = if c.trim() == "front" { py + std::f32::consts::PI } else { py };
                f.act = Act::None; f.t = 0.; f.fade_from = None; f.hp = f.max_hp; f.invuln = true; f.ignore_ai = true; f.order = Order::Idle; f.kd_acc = 0.;
            }
            "atk" => { f.ignore_ai = false; f.order = Order::Attack(PLAYER.to_string()); f.cooldown = 0.; }
            "idle" => { f.ignore_ai = true; f.order = Order::Idle; }
            "hp" => { f.hp = f.max_hp; f.invuln = true; }
            _ => {}
        }
        log::info!("melee92 QA: {cmd} -> {} at ({:.2} {:.2} {:.2}) yaw {:.2} (player yaw {:.2})", f.name, f.pos.x, f.pos.y, f.pos.z, f.yaw, py);
    });
}
fn log92() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var("STILWATER_MELEE92_LOG").is_ok_and(|v| v.trim() == "1")) }
/// melee92 QA only: STILWATER_QA_BURST92 = "a-b@e,..." screenshot every e s while a <= t < b on the mission clock ('m' anchor, sr2_qa55).
pub(crate) fn burst92(tm: f32) -> Option<f32> {
    static B: std::sync::OnceLock<Vec<(f32, f32, f32)>> = std::sync::OnceLock::new();
    let b = B.get_or_init(|| std::env::var("STILWATER_QA_BURST92").unwrap_or_default().split(',').filter_map(|x| { let (r, e) = x.split_once('@')?; let (a, b) = r.split_once('-')?; Some((a.trim().parse().ok()?, b.trim().parse().ok()?, e.trim().parse().ok()?)) }).collect());
    b.iter().find(|(a, bb, _)| tm >= *a && tm < *bb).map(|x| x.2.max(0.02))
}
/// melee73 (s73, retail data _engine_scratch/s73/melee73, test melee73_dump): switches, each =0 = old behaviour.
/// ROOT73: combat clips move the body by their retail root motion (anim_pc motion track / header): punches step in
///   (atkl_b 0.63 m, atkr_b 1.61 m, kick 0.71 m), flinches recoil (frn -0.54 m, upl/upr -0.61 m, bhh +0.62 m), falls slide
///   (fl_bk -0.95 m, fl_fr +1.21 m), finishers + synched victims travel/turn (atkfr_a 134 deg). Was: everything in place +
///   a GUESSED knockback push (PUSH_PER_FORCE63) - bodies snapped back at the clip end. Player: via take_root73 (sr2_map).
///   Bodies do not walk through standing fighters (BODY73 centre distance, GUESSED 2 x 0.35 m capsule radius).
/// FLINCH73: retail POL1/GML1 melee flinch states 'flinch melee front/back/left/right high/low' (8 clips): foot attacks
///   (AttackLimb Right/Left foot) play the LOW variants (stm/bhl/lwl/lwr; limb->height choice GUESSED), + retail
///   Anim_Files triggers for the prone clips atkps_b / atkpk_b (were the default impact f8: stomp landed 11 frames early).
/// SYNC73: finisher victim placed at the retail melee.xtbl SynchMoveXOffset (finish1R 1.344, finish1L 1.26, finish2L 1.7,
///   finish2R 1.169 m) in front of the attacker (was SYNC_DIST 0.9 GUESSED).
/// HITWIN73: the hit test runs through the retail impact window (Anim_Files 'impact start'..'impact end'), not only on
///   its first frame (a punch that reached the body at 'furthest extent' whiffed).
/// FOLEY73: retail Anim_Files <Sounds> of the combat clips (finisher grab / slap / bodyfall / cloth foley) are played.
fn sw73(k: &str) -> bool { on63() && std::env::var(k).map_or(true, |v| v.trim() != "0") } // melee76: default ON (verified in game without GOD68: melee75 jobs 9100-9103), =0 old
/// melee76 AIM76: STILWATER_AIM76 (default OFF, =1 on): with no move input the player's melee aim is the CAMERA direction (mouse
/// look on PC: "hard to hit the one I aim at" - was the body facing, often left on the previous enemy); a punch with no target
/// turns the body to the camera direction. GUESSED (retail melee targeting is exe code).
/// melee76 FINCAM76: STILWATER_FINCAM76 (default OFF, =1 on): retail finisher camera. The SR2 finisher clips animate the rig's
/// 'Camera' (bone 53) and 'camTarget' (bone 52) bones (VERIFIED test melee76_cam: gml1_mc_rd_atkfl_a/atkfl_b/atkfr_b/atkfr_d carry
/// both tracks, atkfr_a does not); Anim_Files 'camera pos/lookat start'..'end' triggers give the window (atkfl_a f1-35, atkfl_b f1-33,
/// atkfr_b f1-49); gameplay_constants Melee_attack Finisher_Camera_Chance 0.5. The game camera sits on Camera and looks at camTarget
/// (player transform), cut in, blended back to the follow camera in FIN_OUT76 s (GUESSED); a wall between the target and the eye
/// pulls the eye in (GUESSED). STILWATER_FINCAM76_CHANCE overrides the chance (QA).
pub(crate) fn fincam76_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| on63() && std::env::var("STILWATER_FINCAM76").map_or(true, |v| v.trim() != "0") /* melee77: default ON (9622 verified), =0 old */) }
/// melee77 DOWN77: STILWATER_DOWN77 (default ON, =0 old): user s69 'can't do stomps / downed attacks'. A press (or a queued combo
/// punch) with no standing enemy in reach but an enemy lying within DOWN_R77 m (any side - knockback often throws the victim
/// behind the player) becomes the retail prone move (LMB stomp atkps_b, RMB kick atkpk_b) and turns to him. Was: the combo kept
/// punching the air over the downed enemy (9300 B: punch3L WHIFF guard10 d 1.25 Down). GUESSED (retail rule is exe code).
pub(crate) fn down77_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| on63() && combat69_on() && std::env::var("STILWATER_DOWN77").map_or(true, |v| v.trim() != "0") /* melee77: default ON (test melee77_down 9625 + game 9624/9626), =0 old */) }
const DOWN_R77: f32 = 1.9;
const VICT_T77: f32 = 1.0; // GUESSED: s into the victim clip (both finisher clips start together; the attacker clip is 1.1-1.7 s, the victim one 4.7 s lying at the end)
const FIN_CHANCE76: f32 = 0.5; // retail gameplay_constants Finisher_Camera_Chance
const FIN_OUT76: f32 = 0.35; // GUESSED blend back
pub(crate) fn aim76_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| on63() && std::env::var("STILWATER_AIM76").map_or(true, |v| v.trim() != "0") /* melee77: default ON (9622 verified), =0 old */) }
/// npc75 SEP75: STILWATER_SEP75 (npc77: default ON, =0 old): standing NPCs step out of body overlaps (animated) instead of sliding.
pub(crate) fn sep75_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_SEP75").map_or(true, |v| v.trim() != "0") /* npc77: default ON (verified 9321), =0 old */) }
/// npc75 TURN75: STILWATER_TURN75 (npc77: default ON, =0 old): NPC walk speed scaled down while the body is still turning toward the walk direction.
pub(crate) fn turn75_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_TURN75").map_or(true, |v| v.trim() != "0") /* npc77: default ON (verified 9321), =0 old */) }
/// npc76 SPD76: STILWATER_SPD76 (npc77: default ON, =0 old): NPC walk speed (anim state + playback rate) from the horizontal step only.
/// npc77 WALL77: STILWATER_WALL77 (npc77: default ON, verified 9562, =0 old): NPC faces its real (wall-slid / leash-clamped) step direction.
pub(crate) fn wall77_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_WALL77").map_or(true, |v| v.trim() != "0") /* npc77: default ON */) }
/// npc77 crab77 metric: seconds non-engaged NPCs walk (> 0.5 m/s) vs seconds they walk > 45 deg off their facing; log every 20 s of walk.
fn crab77(name: &str, dt: f32, spd: f32, off: f32) {
    thread_local! { static C77: std::cell::RefCell<(f32, f32, f32, f32, std::collections::HashMap<String, f32>)> = std::cell::RefCell::new((0., 0., 0., 0., Default::default())); }
    if spd < 0.5 { return; }
    C77.with(|c| { let c = &mut *c.borrow_mut(); c.0 += dt; if off > 0.785 { c.1 += dt; *c.4.entry(name.to_string()).or_default() += dt; } c.3 = c.3.max(off);
        if c.0 >= c.2 { let mut v: Vec<_> = c.4.iter().map(|(k, x)| (k.clone(), *x)).collect(); v.sort_by(|a, b| b.1.total_cmp(&a.1)); v.truncate(4);
            log::info!("npc77: crab77 walk {:.1} s, crab(>45deg) {:.2} s = {:.1} %, max off {:.0} deg (WALL77={}) worst {:?}", c.0, c.1, 100. * c.1 / c.0.max(1e-3), c.3.to_degrees(), wall77_on(), v.iter().map(|(k, x)| format!("{k}:{x:.1}")).collect::<Vec<_>>()); c.2 = c.0 + 20.; c.3 = 0.; } });
}
pub(crate) fn spd76_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_SPD76").map_or(true, |v| v.trim() != "0") /* npc77: default ON (verified 9321), =0 old */) }
const SEP_DEAD75: f32 = 0.06; // GUESSED: tolerated overlap (m)
const SEP_WALK75: f32 = 1.0; // GUESSED: min step speed (m/s), ~ base walk
pub(crate) fn root73_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| sw73("STILWATER_ROOT73")) }
fn flinch73_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| sw73("STILWATER_FLINCH73")) }
fn sync73_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| sw73("STILWATER_SYNC73")) }
fn hitwin73_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| sw73("STILWATER_HITWIN73")) }
fn foley73_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| sw73("STILWATER_FOLEY73")) }
const BODY73: f32 = 0.7; // GUESSED
/// melee75 FINWAIT75 (GUESSED, no retail table): NPCs do not start a swing at a fighter who is playing a synched finisher
/// (melee.xtbl 'synched melee combo' + a Victim locked to him) - job 9101: the player's finish2R was cut by a guard's
/// nightstick in the first frame twice, so a retail finisher (SYNC73) was never seen. Default OFF until verified, =1 on.
fn finwait75_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| sw73("STILWATER_FINWAIT75")) }
/// melee73 FLINCH73: low flinch clips front back left right (stm bhl lwl lwr)
const C_FLINCH_LOW73: [usize; 4] = [68, 69, 70, 71];
/// melee92: ready-walk clips fwd / back / left / right (SR2 rig local), shuffle turn left / right
const C_RDWALK92: [usize; 4] = [72, 73, 74, 75];
/// melee92 LIE92: lying-pose signature of one clip frame (SR2 model space): pelvis, head, torso normal (head-pelvis x L-R thigh).
#[derive(Clone, Copy, Debug)]
struct Lie92 { pel: Vec3, head: Vec3, n: Vec3 }
/// melee92 LIE92: clips whose frames get a Lie92 table (finisher victims, falls, downs, thrown victims) - pose-matched hand-over to Down.
const LIE_SLOTS92: &[usize] = &[9, 11, 13, 15, 22, 23, 24, 25, 36, 38, 43, 45, 47, 49, 51, 53, 54, 55, 57];
/// melee92 GUESSED: a finisher victim hands over to Down only once its pelvis is this low (lying), body separation player <-> standing NPCs (m).
const LIE_PELVIS92: f32 = 0.38;
const PSEP92: f32 = 0.7;
fn lie_at92(d: &Data, c: usize, t: f32) -> Option<Lie92> {
    let v = d.lie92.get(c)?;
    if v.is_empty() { return None; }
    Some(v[((t * 30.).round().max(0.) as usize).min(v.len() - 1)])
}
const C_STTLE_L92: usize = 76;
const C_STTLE_R92: usize = 77;
/// melee92: retail root travel per loop of the ready-walk clips (clips.txt: walk 1.684 m / 1.3 s, bck 1.532 / 1.4, lft/rgt 1.600 / 1.267)
const WALK_DIST92: [f32; 4] = [1.684, 1.532, 1.600, 1.600];
/// melee92: phase offsets that line up the 'right-foot' plant of each ready-walk clip with the forward one (retail Anim_Files foot
/// triggers: walk R f20/39, bck R f40/42, lft R f15/38, rgt R f2/38) so a diagonal blend does not cross the legs.
const WALK_OFF92: [f32; 4] = [0., 0.44, -0.12, -0.46];
/// melee92 GUESSED: stance blend in / out time (s), speed where the jog/run takes over from the ready walk (m/s), turn rate
/// where the in-place shuffle starts (rad/s). Retail blend times are engine code (not in the xtbls).
const READY_IN92: f32 = 0.25;
const READY_OUT92: f32 = 0.5;
const RUN_FROM92: f32 = 2.0;
const SHUFFLE_FROM92: f32 = 0.9;
/// melee92: ready-walk direction weights [fwd, back, left, right] for ground velocity `v` of a body at engine yaw `yaw` (SR2 rig local
/// = engine local with X mirrored, as mx67), + the blended retail root travel per loop.
fn walk_w92(v: Vec3, yaw: f32) -> ([f32; 4], f32) {
    let l = Quat::from_rotation_y(-yaw) * Vec3::new(v.x, 0., v.z);
    let (sx, sz) = (-l.x, l.z);
    let s = sx.abs() + sz.abs();
    if s < 1e-4 { return ([1., 0., 0., 0.], WALK_DIST92[0]); }
    let w = [sz.max(0.) / s, (-sz).max(0.) / s, (-sx).max(0.) / s, sx.max(0.) / s];
    (w, w.iter().zip(WALK_DIST92).map(|(a, b)| a * b).sum::<f32>().max(0.5))
}
fn rm_at73(c: &Sr2Clip, t: f32) -> Vec3 {
    let d = c.duration().max(1e-3);
    let t = t.clamp(0., d);
    c.anim.motion.as_ref().filter(|m| m.pos_times.len() >= 2).and_then(|m| m.position_at(t * sr_anim::TICKS_PER_SECOND)).unwrap_or(c.anim.root_motion_translation * (t / d))
}
fn rm_yaw73(c: &Sr2Clip) -> f32 { let (ax, a) = c.anim.root_motion_rotation.to_axis_angle(); if ax.y.abs() > 0.5 && a.is_finite() { a * ax.y.signum() } else { 0. } }
const CORPSE_R72: f32 = 0.45; // GUESSED
const PLAYER_GAP72: f32 = 0.85; // GUESSED: NPC body centre >= 0.85 m from the standing player (8721 b_55: guard5 at 0.67 m, bodies overlapping in the punch)
const TURN_GAP72: f32 = 0.6; // GUESSED: min time between two NPC swing starts on one target (8721: impact-gated token still landed 2 hits 0.14 s apart)
const CORPSE_LEN72: f32 = 1.4; // GUESSED (SR2 male ~1.8 m tall, root at the pelvis)
/// combat70: STILWATER_COMBAT70 (default ON, =0 old): retail melee weapons for NPCs (set_melee_weapon). nightstick = weapons.xtbl
/// MeleeAttacks StandingPrimary nstick_a, Hard_Primary nstick_b, MovingPrimary nstick_move_a, MovingSecondary nstick_move_b,
/// ProneAttackPrimary nstick_prone_attack (melee.xtbl NPC 60 / Player 90, prone 75 / 115, VERIFIED dump s35/sr2/x_common),
/// Melee_Range 1.8 (hit reach), AI_Range_Max 1.5 (attack start distance), NPC_Fire_Sound BBAT_MELEE, IMP_WOOD_HIT_FLESH.
/// AttackAnim state -> clip: 'attack a/b' = gml1_1h_rd_attk_a/b, 'move attack a/b' = gml1_1h_rd_attkm_a/b, 'prone attack' =
/// gml1_1h_rd_attkd_a (state->file GUESSED from the 1H group names, as anim_clip for unarmed).
pub(crate) fn combat70_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| combat69_on() && std::env::var("STILWATER_COMBAT70").map_or(true, |v| v.trim() != "0"))
}
const NSTICK_RANGE70: f32 = 1.8;
/// combat70: tweak70 COMBAT rows (value or the default when the row is missing).
pub(crate) fn tw70(key: &str, def: f32) -> f32 { crate::tweak70::index(key).map_or(def, crate::tweak70::get) }
/// combat70: retail difficulty_levels.xtbl Damage_Received_Mult by world70's GAMEPLAY Difficulty row (Casual / Normal / Hardcore,
/// values as world70's row help: 0.45 / 0.75 / 1.1); Normal = DIFF_RECV65.
fn diff_recv70() -> f32 { match tw70("difficulty", 1.0).round() as i32 { 0 => 0.45, 2 => 1.1, _ => DIFF_RECV65 } }
const NSTICK_AI_RANGE70: f32 = 1.5;
const PRONE_REACH69: f32 = 2.4;
/// look69: STILWATER_PICKUP69 (default ON, =0 = downed enemies cannot be grabbed, as fight67)
pub(crate) fn pickup69_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| grab67_on() && std::env::var("STILWATER_PICKUP69").map_or(true, |v| v.trim() != "0"))
}
const WHIFF_CANCEL67: f32 = 0.4;
/// SR2 clip / Grab_Offsets X is rig X (L bones at -X); our SR2 bodies are drawn X-mirrored (as grab36 c54).
fn mx67(v: Vec3) -> Vec3 { Vec3::new(-v.x, v.y, v.z) }
fn smooth67(x: f32) -> f32 { let a = x.clamp(0., 1.); a * a * (3. - 2. * a) }
fn lerp_angle67(a: f32, b: f32, t: f32) -> f32 { a + wrap(b - a) * t }
/// fight67: (grabber clip, victim clip, grabber 'free move' f, victim 'thrown end' f, victim header root motion, victim root yaw deg)
/// - Anim_Files.xtbl triggers + anim_pc headers (VERIFIED, _engine_scratch/s35/sr2 hs/anims).
#[derive(Clone, Copy, Debug)]
struct Throw67 { a: usize, b: usize, free: f32, end: f32, rm: Vec3, rot: f32 }
const THR_FRN67: Throw67 = Throw67 { a: 42, b: 43, free: 29., end: 41., rm: Vec3::new(-0.019, 0., -7.896), rot: 180. };
const THR_BCK67: Throw67 = Throw67 { a: 44, b: 45, free: 20., end: 24., rm: Vec3::new(-0.085, 0., 4.976), rot: 0. };
const THR_LFT67: Throw67 = Throw67 { a: 46, b: 47, free: 15., end: 12., rm: Vec3::new(4.409, 0., -0.162), rot: 0. };
const THR_RGT67: Throw67 = Throw67 { a: 48, b: 49, free: 15., end: 12., rm: Vec3::new(-4.409, 0., -0.135), rot: 0. };
const THR_FRN_AWY67: Throw67 = Throw67 { a: 50, b: 51, free: 28., end: 37., rm: Vec3::new(0.068, 0., 8.592), rot: 0. };
const THR_BCK_AWY67: Throw67 = Throw67 { a: 52, b: 53, free: 16., end: 20., rm: Vec3::new(0.021, 0., -4.765), rot: 0. };
const THR_LFT_AWY67: Throw67 = Throw67 { a: 46, b: 54, free: 15., end: 12., rm: Vec3::new(-4.239, 0., 0.137), rot: 0. };
const THR_RGT_AWY67: Throw67 = Throw67 { a: 48, b: 55, free: 15., end: 12., rm: Vec3::new(4.239, 0., 0.137), rot: 0. };
const THR_TOSS67: Throw67 = Throw67 { a: 35, b: 36, free: 26., end: 34., rm: Vec3::new(0.154, 0., 9.184), rot: 0. };
const THR_REL67: Throw67 = Throw67 { a: 39, b: 40, free: 22., end: 46., rm: Vec3::new(-0.010, 0., 1.288), rot: 0. };
/// fight67: running victim flight (world-anchored: start feet / yaw when the throw began; wall cap set on the first tick)
#[derive(Clone, Debug)]
struct Fly67 { victim: String, th: Throw67, from: Vec3, yaw: f32, cap: Option<f32> }
/// fight66 GUESSED: hold time for a charged attack, early-attack cancel into block, Ctrl tap vs hold.
const CHARGE66: f32 = 0.45;
const BLOCK_CANCEL66: f32 = 0.15;
const GRAB_TAP66: f32 = 0.3;
const FLINCH_CANCEL66: f32 = 0.25;
// combat63 GUESSED feel values (retail numbers not found): press buffer, lock reach/cone, lunge stop distance,
// hit-stop, knockback speed per ImpactForce, hostage hold offset (pair clips are root-centred = offset GUESSED).
const BUFFER63: f32 = 0.4;
const LOCK_REACH63: f32 = 3.2;
const LOCK_CONE63: f32 = 100.0;
const LUNGE_STOP63: f32 = 0.95;
const HITSTOP63: f32 = 0.06;
const PUSH_PER_FORCE63: f32 = 0.05;
const HOLD_DIST63: f32 = 0.42;
const HOLD_MAX63: f32 = 15.0;

/// AI order (sr2mission57 natives map attack/party_add/npc_leash_to_nav/move_to/... onto this).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Order {
    Idle,
    Guard { at: Vec3, r: f32 },
    Attack(String),
    Follow(String),
    MoveTo { at: Vec3, speed: f32 },
    Flee(String),
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Died { name: String, killer: Option<String> },
    Damaged { name: String, amount: f32, by: Option<String> },
}

// ---------------------------------------------------------------------------------------------
// clips
// ---------------------------------------------------------------------------------------------

/// Clip slots (anims.vpp_pc names VERIFIED present, s38 anims list).
const CLIP_NAMES: &[&str] = &[
    "gml1_mc_rd",          // 0 READY stance loop
    "gml1_mc_rd_block",    // 1 BLOCK
    "gml1_mc_rd_atkl_a",   // 2 punch L 1
    "gml1_mc_rd_atkl_b",   // 3 punch L 2
    "gml1_mc_rd_atkl_c",   // 4 punch L 3
    "gml1_mc_rd_atkr_a",   // 5 punch R 1
    "gml1_mc_rd_atkr_b",   // 6 punch R 2
    "gml1_mc_rd_atkr_c",   // 7 punch R 3
    "gml1_mc_rd_atkfl_a",  // 8 finish L 1
    "gml1_mc_rd_atkfl_a_b",// 9  victim
    "gml1_mc_rd_atkfl_b",  // 10 finish L 2
    "gml1_mc_rd_atkfl_b_b",// 11 victim
    "gml1_mc_rd_atkfr_a",  // 12 finish R 1
    "gml1_mc_rd_atkfr_a_b",// 13 victim
    "gml1_mc_rd_atkfr_b",  // 14 finish R 2
    "gml1_mc_rd_atkfr_b_b",// 15 victim
    "gml1_bs_sd_kick_a",   // 16 kick (GUESSED: retail 'kick' state file not found; door kick, right foot)
    "gml1_mc_rd_flnch_frn",// 17 flinch front
    "gml1_mc_rd_flnch_bhh",// 18 flinch back
    "gml1_mc_rd_flnch_upl",// 19 flinch left
    "gml1_mc_rd_flnch_upr",// 20 flinch right
    "gml1_mc_rd_blk_flnchf",// 21 block flinch front
    "gml1_fl_bk",          // 22 fall backwards
    "gml1_fl_fr",          // 23 fall forwards
    "gml1_fl_bk_down",     // 24 lying (on back)
    "gml1_fl_fr_down",     // 25 lying (on front)
    "gml1_fl_bk_getup",    // 26
    "gml1_fl_fr_getup",    // 27
    // combat63 (anims.vpp_pc names VERIFIED present, job 7220 probe; A = grabber, B = victim GUESSED from the pair naming)
    "gml1_mc_rd_atkps_b",  // 28 prone stomp (melee.xtbl 'prone stomp med' GUESSED -> atkps_b)
    "GML1_MG_Grab_Unarmd_A", // 29 grab (grabber)
    "GML1_MG_Grab_Unarmd_B", // 30 grabbed (victim; ends in the HS_SD_B pose, VERIFIED head z -0.14 both)
    "GML1_HS_SD_A",        // 31 human shield stand (grabber)
    "GML1_HS_SD_B",        // 32 human shield stand (hostage)
    "GML1_HS_Walk_A",      // 33 human shield walk (grabber)
    "GML1_HS_Walk_B",      // 34 human shield walk (hostage)
    "GML1_HS_Toss_A",      // 35 throw (grabber)
    "GML1_HS_Toss_B",      // 36 thrown (hostage)
    "GML1_HS_NckSnp_A",    // 37 neck snap (grabber)
    "GML1_HS_NckSnp_B",    // 38 neck snap (hostage)
    "GML1_HS_Rlease_A",    // 39 release (grabber)
    "GML1_HS_Rlease_B",    // 40 released (hostage)
    "GML1_MG_Grab_Fail_A", // 41 grab whiffed
    // fight67 (anims.vpp_pc names VERIFIED in _engine_scratch/s35/sr2/anims): retail quick throws + grab from behind
    "GML1_MG_Thrw_Frn_A", "GML1_MG_Thrw_Frn_B",       // 42 43
    "GML1_MG_Thrw_Bck_A", "GML1_MG_Thrw_Bck_B",       // 44 45
    "GML1_MG_Thrw_Lft_A", "GML1_MG_Thrw_Lft_B",       // 46 47
    "gml1_mg_thrw_rgt_a", "GML1_MG_Thrw_Rgt_B",       // 48 49
    "GML1_MG_Thrw_FrtAwy_A", "GML1_MG_Thrw_FrtAwy_B", // 50 51
    "GML1_MG_Thrw_BckAwy_A", "GML1_MG_Thrw_BckAwy_B", // 52 53
    "GML1_MG_Thrw_LftAwy_B", "GML1_MG_Thrw_RgtAwy_B", // 54 55
    "GML1_MG_Grab_Unarmd_Away_A", "GML1_MG_Grab_Unarmd_Away_B", // 56 57
    // look69 (anims.vpp_pc names VERIFIED, _engine_scratch/s35/sr2/ls_anims.txt): pick up a knocked-down enemy
    "GML1_MG_Pkup_FceUp_A", "GML1_MG_Pkup_FceUp_B",   // 58 59
    "GML1_MG_Pkup_FceDwn_A", "GML1_MG_Pkup_FceDwn_B", // 60 61
    // look69 COMBAT69: melee.xtbl prone_kick_med AttackAnim 'prone stomp short' -> gml1_mc_rd_atkpk_b (pk = prone kick; Anim_Files
    // triggers impact f6-f13 VERIFIED; state->file mapping GUESSED, same as the SR1-era melee17 table)
    "gml1_mc_rd_atkpk_b",  // 62
    // combat70: nightstick (1H group) attacks, anims.vpp_pc names VERIFIED (_engine_scratch/s35/sr2/ls_anims.txt)
    "gml1_1h_rd_attk_a",   // 63 attack a
    "gml1_1h_rd_attk_b",   // 64 attack b
    "gml1_1h_rd_attkm_a",  // 65 move attack a
    "gml1_1h_rd_attkm_b",  // 66 move attack b
    "gml1_1h_rd_attkd_a",  // 67 prone attack (GUESSED d = down)
    // melee73 FLINCH73: retail POL1 'flinch melee front low / back low / left low / right low' (gml1 files, anims.vpp_pc VERIFIED)
    "gml1_mc_rd_flnch_stm", // 68
    "gml1_mc_rd_flnch_bhl", // 69
    "gml1_mc_rd_flnch_lwl", // 70
    "gml1_mc_rd_flnch_lwr", // 71
    // melee92 (anims.vpp_pc names VERIFIED in _engine_scratch/s73/melee73/anims_list.txt; POL1.xtbl Melee group 'walk ready' =
    // *_mc_rd_walk, 'stand ready shuffle left/right' = *_mc_rd_sttle_lft/rgt): fighting-stance walk (4 directions) + turn shuffle
    "gml1_mc_rd_walk",      // 72 walk ready forward
    "GML1_MC_RD_Walk_Bck",  // 73 back
    "GML1_MC_RD_Walk_Lft",  // 74 left
    "GML1_MC_RD_Walk_Rgt",  // 75 right
    "gml1_mc_rd_sttle_lft", // 76 shuffle turn left
    "gml1_mc_rd_sttle_rgt", // 77 shuffle turn right
    "gml1_ps_rd_whip",      // 78 melee110: player pistol whip (GML1.xtbl Pistol 'melee', VERIFIED name)
    "gml1_ak_rd_whip",      // 79 melee110: player rifle / shotgun butt (GML1.xtbl AK / Shot Gun 'melee')
];
const C_WHIP_PS110: usize = 78;
const C_WHIP_AK110: usize = 79;
const C_GRAB_AWAY_A: usize = 56;
const C_PKUP_UP_A: usize = 58;
const C_PKUP_UP_B: usize = 59;
const C_PKUP_DN_A: usize = 60;
const C_PKUP_DN_B: usize = 61;
const C_GRAB_AWAY_B: usize = 57;
const C_STOMP: usize = 28;
const C_PKICK69: usize = 62;
const C_GRAB_A: usize = 29;
const C_GRAB_B: usize = 30;
const C_HS_SD_A: usize = 31;
const C_HS_SD_B: usize = 32;
const C_HS_WALK_A: usize = 33;
const C_HS_WALK_B: usize = 34;
const C_TOSS_A: usize = 35;
const C_TOSS_B: usize = 36;
const C_SNAP_A: usize = 37;
const C_SNAP_B: usize = 38;
const C_REL_A: usize = 39;
const C_REL_B: usize = 40;
const C_GRAB_FAIL: usize = 41;
const C_READY: usize = 0;
const C_BLOCK: usize = 1;
const C_KICK: usize = 16;
const C_FLINCH: [usize; 4] = [17, 18, 19, 20]; // front back left right
const C_BLK_FLINCH: usize = 21;
const C_FALL_BK: usize = 22;
const C_FALL_FR: usize = 23;
const C_DOWN_BK: usize = 24;
const C_DOWN_FR: usize = 25;
const C_GETUP_BK: usize = 26;
const C_GETUP_FR: usize = 27;

/// AttackAnim state name -> (clip, victim clip). GUESSED by analogy with POL1.xtbl (pol1_mc_rd_*).
fn anim_clip(state: &str) -> Option<(usize, Option<usize>)> {
    Some(match state.to_ascii_lowercase().as_str() {
        "punch l 1" => (2, None),
        "punch l 2" => (3, None),
        "punch l 3" => (4, None),
        "punch r 1" => (5, None),
        "punch r 2" => (6, None),
        "punch r 3" => (7, None),
        "finish l 1" => (8, Some(9)),
        "finish l 2" => (10, Some(11)),
        "finish r 1" => (12, Some(13)),
        "finish r 2" => (14, Some(15)),
        "kick" => (C_KICK, None),
        "prone stomp med" => (C_STOMP, None), // combat63 (retail POL1: 'prone stomp med' = *_atkpk_b, 'prone kick med' = *_atkps_b - melee73 note, mapping kept)
        "prone stomp short" if combat69_on() => (C_PKICK69, None), // look69
        "attack a" if combat70_on() => (63, None), // combat70
        "attack b" if combat70_on() => (64, None),
        "move attack a" if combat70_on() => (65, None),
        "move attack b" if combat70_on() => (66, None),
        "prone attack" if combat70_on() => (67, None),
        _ => return None,
    })
}

/// Anim_Files.xtbl triggers (frames @30) VERIFIED dump: clip -> (impact start, impact end, combo window, start combo, free move).
const TRIG_FALLBACK: &[(&str, [f32; 5])] = &[
    ("gml1_mc_rd_atkl_a", [7., 15., 13., 14., 0.]),
    ("gml1_mc_rd_atkl_b", [9., 17., 11., 18., 19.]),
    ("gml1_mc_rd_atkl_c", [9., 16., 11., 22., 23.]),
    ("gml1_mc_rd_atkr_a", [9., 16., 14., 16., 0.]),
    ("gml1_mc_rd_atkr_b", [12., 18., 11., 25., 27.]),
    ("gml1_mc_rd_atkr_c", [4., 11., 5., 22., 18.]),
    // finishers: impact = 'camera shake' frame (no impact trigger), free move
    ("gml1_mc_rd_atkfl_a", [11., 12., 0., 0., 39.]),
    ("gml1_mc_rd_atkfl_b", [19., 20., 0., 0., 33.]),
    ("gml1_mc_rd_atkfr_a", [16., 17., 0., 0., 31.]),
    ("gml1_mc_rd_atkfr_b", [27., 28., 0., 0., 43.]),
    ("gml1_bs_sd_kick_a", [8., 12., 12., 14., 0.]),
    // combat70: GUESSED fallback frames (Anim_Files.xtbl values replace them when the install has the clip rows)
    ("gml1_1h_rd_attk_a", [9., 15., 0., 0., 0.]),
    ("gml1_1h_rd_attk_b", [10., 16., 0., 0., 0.]),
    ("gml1_1h_rd_attkm_a", [7., 13., 0., 0., 0.]),
    ("gml1_1h_rd_attkm_b", [7., 13., 0., 0., 0.]),
    ("gml1_1h_rd_attkd_a", [10., 16., 0., 0., 0.]),
    // melee73: retail Anim_Files (dump _engine_scratch/s73/melee73) - prone clips had no row here = default impact f8
    ("gml1_mc_rd_atkps_b", [19., 23., 24., 35., 0.]),
    ("gml1_mc_rd_atkpk_b", [6., 13., 14., 26., 0.]),
];

#[derive(Clone, Debug)]
struct Move {
    name: String,
    clip: usize,
    victim: Option<usize>,
    npc_dmg: f32,
    pl_dmg: f32,
    force: f32,
    knock: bool,
    unblockable: bool,
    synched: bool,
    next_p: Vec<String>,
    next_s: Vec<String>,
    /// seconds
    imp: (f32, f32),
    window: f32,
    start_combo: f32,
    /// combat63: retail 'free move' trigger (s): movement input may cancel the recovery from here
    free: f32,
    /// fight65: retail 'start player attack anim' (s): the player's clip starts here
    pstart: f32,
    /// melee73: AttackLimb is a foot (FLINCH73 low flinch), SynchMoveXOffset (SYNC73, 0 = none)
    low73: bool,
    sync73: f32,
}

/// melee.xtbl fallback (VERIFIED values, dump 14:5xZ): name, anim, npc dmg, player dmg, force, flags(knock, synched, unblockable), next P, next S.
const MOVES_FALLBACK: &[(&str, &str, f32, f32, f32, bool, bool, &[&str], &[&str])] = &[
    ("punch1L", "punch L 2", 75., 40., 15., false, false, &["punch2R"], &["punch2L"]),
    ("punch1R", "punch R 2", 75., 40., 15., false, false, &["punch2R"], &["punch2L"]),
    ("punch2L", "punch L 2", 75., 40., 30., false, false, &["finish1R", "finish2R", "finish1L", "finish2L"], &["finish1L", "finish2L", "finish1R", "finish2R"]),
    ("punch2R", "punch R 2", 75., 40., 30., false, false, &["finish1R", "finish2R", "finish1L", "finish2L"], &["finish1L", "finish2L", "finish1R", "finish2R"]),
    ("punch3L", "punch L 3", 95., 60., 65., true, false, &[], &[]),
    ("punch3R", "punch R 3", 95., 60., 65., true, false, &[], &[]),
    ("finish1L", "finish L 1", 100., 100., 60., true, true, &[], &[]),
    ("finish2L", "finish L 2", 100., 100., 50., true, true, &[], &[]),
    ("finish1R", "finish R 1", 100., 100., 60., true, true, &[], &[]),
    ("finish2R", "finish R 2", 100., 100., 60., true, true, &[], &[]),
    ("kick1", "kick", 50., 75., 40., false, false, &["punch2R"], &["punch2L"]),
    ("prone_stomp_med", "prone stomp med", 60., 40., 20., false, false, &[], &[]), // combat63: npc/pl/force GUESSED fallback (xtbl values used when found)
    ("prone_kick_med", "prone stomp short", 50., 75., 35., false, false, &[], &[]), // look69: melee.xtbl VERIFIED (NPC 50 / player 75, force 35)
    // combat70: melee.xtbl nightstick VERIFIED (NPCDamage / PlayerDamage / ImpactForce)
    ("nstick_a", "attack a", 60., 90., 50., false, false, &[], &[]),
    ("nstick_b", "attack b", 60., 90., 50., false, false, &[], &[]),
    ("nstick_move_a", "move attack a", 60., 90., 40., false, false, &[], &[]),
    ("nstick_move_b", "move attack b", 60., 90., 40., false, false, &[], &[]),
    ("nstick_prone_attack", "prone attack", 75., 115., 10., false, false, &[], &[]),
];

#[derive(Clone, Copy, Debug)]
struct Rank { hp: f32, kd: f32, mdm: f32, /** fight65: spawn_info_ranks rank_numeric (AI rank 0..3) */ ai: usize }

struct Data {
    /// melee76 FINCAM76: per clip slot (camera start s, end s, per-frame (Camera, camTarget) in clip model space @30 fps)
    cam76: Vec<Option<(f32, f32, Vec<(Vec3, Vec3)>)>>,
    /// melee73 FOLEY73: retail Anim_Files <Sounds> per clip slot: (time s, foley cue)
    foley73: Vec<Vec<(f32, String)>>,
    clips: Vec<Option<Sr2Clip>>,
    /// melee92 LIE92: per clip slot, per frame @30 (only LIE_SLOTS92, else empty)
    lie92: Vec<Vec<Lie92>>,
    moves: Vec<Move>,
    /// fight65: ai_rank_attribs.xtbl melee block per AI rank
    ai65: [AiMelee65; 4],
}

enum LoadMsg {
    Data(Box<Data>),
    Rank(String, Rank),
}

// ---------------------------------------------------------------------------------------------
// fighters
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    None,
    Attack { mv: usize, hit: bool, queued: Option<usize> },
    Block,
    Flinch,
    Fall { dead: bool },
    Down,
    GetUp,
    /// synched finisher victim (clip = victim clip); damage arrives at the attacker's impact frame
    Victim,
    /// combat63: grabber. phase 0 grab-in, 1 holding (can walk), 2 toss, 3 neck snap, 4 release
    Grab { phase: u8 },
    /// combat63: hostage (clip follows the grabber's phase)
    Held,
}

#[derive(Clone, Debug)]
struct Fighter {
    name: String,
    player: bool,
    pos: Vec3,
    /// engine yaw: forward = (sin, 0, cos) (= transform rot_y(yaw) of the +Z-facing SR2 rig)
    yaw: f32,
    speed: f32,
    fleeing: bool,
    hp: f32,
    max_hp: f32,
    kd_pts: f32,
    kd_acc: f32,
    since_hit: f32,
    mdm: f32,
    dmg_mult: f32,
    invuln: bool,
    ignore_ai: bool,
    combat: bool,
    no_flinch: bool,
    order: Order,
    leash: Option<(Vec3, f32)>,
    act: Act,
    clip: usize,
    t: f32,
    /// pose blended out after an action ended: (clip, time), weight left
    fade_from: Option<(usize, f32)>,
    fade: f32,
    cooldown: f32,
    stance: f32,
    stance_t: f32,
    down_t: f32,
    on_back: bool,
    dead: bool,
    rank_known: bool,
    last_attacker: Option<String>,
    rng: u64,
    /// combat63: soft lock target, knockback velocity, hit-stop left, grab partner (grabber <-> hostage)
    lock: Option<String>,
    push: Vec3,
    hitstop: f32,
    partner: Option<String>,
    /// fix64: ASSIST64 enemy this follower is fighting for the player
    assist64: Option<String>,
    /// fight65: AI rank (spawn_info_ranks rank_numeric), clip time the current attack started at, hits in the current streak
    ai_rank: usize,
    t0: f32,
    streak: f32,
    /// fight65: party member of the player (party_add / follow the player) - the player's punches skip it until release_to_world (GUESSED: retail lock-on ignores homies)
    friend: bool,
    /// combat70: held melee weapon (set_melee_weapon: "nightstick"), None = unarmed
    weapon70: Option<String>,
    /// coord72 DOWN72: knockdown immunity left (player, after a get-up), prone attacks taken in the current knockdown
    kd_immune72: f32,
    prone_hits72: u8,
    /// melee73: root-motion yaw applied in the current clip (ROOT73), hit test still open in the impact window (HITWIN73)
    rm73: f32,
    win73: bool,
    /// melee92: last position / yaw, smoothed ground velocity + yaw rate, stance weight (ramped), ready-walk + shuffle phases (0..1)
    last92: Vec3,
    lasty92: f32,
    vel92: Vec3,
    yawv92: f32,
    sw92: f32,
    ph92: f32,
    tph92: f32,
    /// melee92 LIE92: root correction (SR2 model yaw, translation) for the frozen fade pose after a pose-matched move of the body
    fix92: Option<(f32, Vec3)>,
}

impl Fighter {
    fn new(name: &str, player: bool, pos: Vec3, yaw: f32) -> Self {
        let r = if player { Rank { hp: 1000., kd: 300., mdm: 1.0, ai: 0 } } else { Rank { hp: 300., kd: 200., mdm: 0.45, ai: 1 } };
        Fighter {
            name: name.to_ascii_lowercase(), player, pos, yaw, speed: 0., fleeing: false,
            hp: r.hp, max_hp: r.hp, kd_pts: r.kd, kd_acc: 0., since_hit: 99., mdm: r.mdm, dmg_mult: 1.0,
            invuln: false, ignore_ai: false, combat: true, no_flinch: false, order: Order::Idle, leash: None,
            act: Act::None, clip: C_READY, t: 0., fade_from: None, fade: 0., cooldown: 0.5, stance: 0., stance_t: 0.,
            down_t: 0., on_back: true, dead: false, rank_known: player, last_attacker: None,
            rng: sr_formats::sr2_charmesh::sr2_name_crc(name) as u64 | 1,
            lock: None, push: Vec3::ZERO, hitstop: 0., partner: None, assist64: None, ai_rank: r.ai, t0: 0., streak: 0., friend: false, weapon70: None, kd_immune72: 0., prone_hits72: 0, rm73: 0., win73: false, last92: pos, lasty92: yaw, vel92: Vec3::ZERO, yawv92: 0., sw92: 0., ph92: 0., tph92: 0., fix92: None,
        }
    }
    fn fwd(&self) -> Vec3 { Vec3::new(self.yaw.sin(), 0., self.yaw.cos()) }
    /// melee92: per-frame body tracking for the stance layer (ready walk / shuffle / stance blend).
    fn track92(&mut self, dt: f32) {
        if dt <= 0. { return; }
        let d = Vec3::new(self.pos.x - self.last92.x, 0., self.pos.z - self.last92.z);
        let v = if d.length() > 3.0 { Vec3::ZERO } else { d / dt }; // teleport = no velocity
        let k = 1. - (-12. * dt).exp();
        self.vel92 = self.vel92.lerp(v, k);
        self.last92 = self.pos;
        let yr = wrap(self.yaw - self.lasty92) / dt;
        self.yawv92 += ((if yr.abs() > 30. { 0. } else { yr }) - self.yawv92) * k;
        self.lasty92 = self.yaw;
        let want = self.stance > 0. && !self.dead;
        self.sw92 = if want { (self.sw92 + dt / READY_IN92).min(1.) } else { (self.sw92 - dt / READY_OUT92).max(0.) };
        let (_, dist) = walk_w92(self.vel92, self.yaw);
        self.ph92 = (self.ph92 + self.vel92.length() * dt / dist).fract();
        self.tph92 = (self.tph92 + dt * (self.yawv92.abs() / 1.571).clamp(0.6, 1.6)).fract();
    }
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
        (self.rng >> 11) as f32 / (1u64 << 53) as f32
    }
    /// busy = cannot move / start a new attack
    fn busy(&self) -> bool { !matches!(self.act, Act::None | Act::Block | Act::Grab { phase: 1 }) || self.dead }
    fn downed(&self) -> bool { self.dead || matches!(self.act, Act::Fall { .. } | Act::Down | Act::GetUp | Act::Victim | Act::Held) }
    /// combat63: lying on the ground (stomp target)
    fn prone(&self) -> bool { matches!(self.act, Act::Fall { .. } | Act::Down) || (combat69_on() && self.act == Act::GetUp && self.t < 0.4) } // look69: + start of the get-up
    fn start(&mut self, act: Act, clip: usize) {
        if self.act != Act::None { self.fade_from = Some((self.clip, self.t)); self.fade = 1.0; self.fix92 = None; } // melee92
        self.act = act; self.clip = clip; self.t = 0.;
        self.rm73 = 0.; self.win73 = false; // melee73
    }
    fn end(&mut self) {
        self.fade_from = Some((self.clip, self.t)); self.fade = 1.0; self.fix92 = None; // melee92
        self.act = Act::None; self.t = 0.;
    }
}

#[derive(Default)]
struct Input {
    primary: bool,
    secondary: bool,
    block: bool,
    /// combat63: grab key edge (F) + press buffers (seconds left)
    grab: bool,
    buf_p: f32,
    buf_s: f32,
    /// fight66: mouse buttons held + held time + charged attack already fired for this press; Q = release hostage
    lmb: bool,
    rmb: bool,
    t_lmb: f32,
    t_rmb: f32,
    chg_p: bool,
    chg_s: bool,
    release: bool,
    /// fight66: grab press buffer (a Ctrl press during a flinch fires when the player is free again)
    buf_g: f32,
}

#[derive(Default)]
struct World {
    rx: Option<std::sync::mpsc::Receiver<LoadMsg>>,
    tx_rank: Option<std::sync::mpsc::Sender<(String, String)>>,
    data: Option<Box<Data>>,
    fighters: Vec<Fighter>,
    events: Vec<Event>,
    input: Input,
    qa_t: f32,
    qa_press: f32,
    /// QA: player facing follows the combat yaw even when not busy
    qa_face: bool,
    log_t: f32,
    /// combat63: player lunge direction this frame (sr2_map walk direction while attacking), hold-walk slow-down
    lunge: Option<Vec3>,
    /// melee73 ROOT73: player root motion this frame (applied to the walker by sr2_map via take_root73)
    root73_player: Vec3,
    /// melee75: throttle for the c74_2 verify log (block / no-jump)
    log75: f32,
    holding: bool,
    hold_speed63: f32,
    /// fight66: Ctrl tapped (released < GRAB_TAP66 s) during the grab-in = quick throw; Ctrl held time
    quick66: bool,
    ctrl_t66: f32,
    ctrl_press66: bool,
    /// fight67: grab key (Ctrl / F) held now, player move direction (world), grab-in from behind, victim start, flight
    key67: bool,
    move67: Vec3,
    away67: bool,
    from67: Option<(Vec3, f32)>,
    fly67: Option<Fly67>,
    /// look69: current grab-in is a pickup of a downed enemy (Some(face up))
    pick69: Option<bool>,
    /// look69 COMBAT69: player aim (world XZ unit vector from the move input; zero = none)
    aim69: Vec3,
    /// melee76: camera forward (world XZ unit, from sr2_map via cam76)
    cam76: Vec3,
    /// melee76 FINCAM76: finisher camera clip slot running, blend-out timer, last (eye, look), follow camera saved before the override
    fin76: Option<usize>,
    fin_out76: f32,
    fin_last76: Option<(Vec3, Vec3)>,
    cam_saved76: Option<(Vec3, f32, f32)>,
    /// enter91: the world is stepped by ride91 (player in / getting into / out of a vehicle) this frame
    ride91: bool,
    /// enter91: log throttle (suppressed hits on the seated player)
    log91: f32,
    /// enter91 QA clock (free roam frames, walking or riding)
    qa91: f32,
}

thread_local! {
    static WORLD: RefCell<World> = RefCell::new(World::default());
}

fn with<R>(f: impl FnOnce(&mut World) -> R) -> R { WORLD.with(|w| f(&mut w.borrow_mut())) }

fn sec(frames: f32) -> f32 { frames / 30.0 }

fn load_data(inst: Option<&sr_formats::sr2_tables::Sr2Install>, rig: &sr_anim::Rig) -> Data {
    let mut clips: Vec<Option<Sr2Clip>> = vec![None; CLIP_NAMES.len()];
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
        for (i, n) in CLIP_NAMES.iter().enumerate() {
            if let Some(e) = v.find(&format!("{n}.anim_pc")) && let Ok(d) = v.read(e) && let Ok(c) = Sr2Clip::parse(n, &d, rig) && c.anim.ticks > 0 { clips[i] = Some(c); }
        }
    }
    // retail triggers
    let mut trig: HashMap<String, [f32; 5]> = TRIG_FALLBACK.iter().map(|(n, t)| (n.to_string(), *t)).collect();
    let mut trig_src = "fallback";
    let mut foley73: Vec<Vec<(f32, String)>> = vec![Vec::new(); CLIP_NAMES.len()]; // melee73
    let mut cam_win76: Vec<Option<(f32, f32)>> = vec![None; CLIP_NAMES.len()]; // melee76
    let mut pst: HashMap<String, f32> = PSTART_FALLBACK65.iter().map(|(n, f)| (n.to_string(), *f)).collect(); // fight65
    if let Some(inst) = inst && let Ok(x) = inst.xtbl("Anim_Files") {
        let mut n = 0;
        x.root.walk(&mut |e, _| {
            if !e.name.eq_ignore_ascii_case("Anim_file") { return; }
            let Some(f) = e.get("Animation/Filename") else { return };
            let stem = f.to_ascii_lowercase().trim_end_matches(".animx").to_string();
            if let Some(ci) = CLIP_NAMES.iter().position(|c| c.eq_ignore_ascii_case(&stem)) && let Some(ss) = e.child("Sounds") && foley73[ci].is_empty() { // melee73 FOLEY73
                for so in ss.children_named("Sound") { if let (Some(fr), Some(fo)) = (so.f32("Frame"), so.get("Foley")) { foley73[ci].push((sec(fr), fo.trim().trim_end_matches('.').to_string())); } }
            }
            if let Some(ci) = CLIP_NAMES.iter().position(|c| c.eq_ignore_ascii_case(&stem)) && let Some(ts) = e.child("Triggers") && cam_win76[ci].is_none() { // melee76 FINCAM76
                let (mut a, mut b) = (None, None);
                for tr in ts.children_named("Trigger") { if let (Some(nm), Some(fr)) = (tr.get("Name"), tr.f32("Frame")) { match nm.to_ascii_lowercase().as_str() { "camera pos start" => a = Some(fr), "camera pos end" => b = Some(fr), _ => {} } } }
                if let (Some(a), Some(b)) = (a, b) && b > a { cam_win76[ci] = Some((sec(a), sec(b))); }
            }
            let Some(t) = trig.get_mut(&stem) else { return };
            let mut shake = None;
            if let Some(ts) = e.child("Triggers") {
                for tr in ts.children_named("Trigger") {
                    let (Some(name), Some(fr)) = (tr.get("Name"), tr.f32("Frame")) else { continue };
                    match name.to_ascii_lowercase().as_str() {
                        "impact start" => t[0] = fr,
                        "impact end" => t[1] = fr,
                        "combo window start" => t[2] = fr,
                        "start combo" => t[3] = fr,
                        "free move" => t[4] = fr,
                        "start player attack anim" => { pst.insert(stem.clone(), fr); } // fight65
                        "camera shake" => shake = Some(fr),
                        _ => {}
                    }
                }
            }
            if let Some(s) = shake && stem.contains("_atkf") { t[0] = s; t[1] = s + 1.; }
            n += 1;
        });
        if n > 0 { trig_src = "Anim_Files.xtbl"; }
    }
    // retail moves
    let mut moves = Vec::new();
    let mut src = "fallback";
    let want: Vec<&str> = MOVES_FALLBACK.iter().map(|m| m.0).filter(|n| combat69_on() || *n != "prone_kick_med").filter(|n| combat70_on() || !n.starts_with("nstick")).collect(); // look69 // combat70
    if let Some(inst) = inst && let Ok(x) = inst.xtbl("melee") {
        for r in x.records() {
            let Some(name) = r.get("Name") else { continue };
            if !want.iter().any(|w| w.eq_ignore_ascii_case(name)) { continue; }
            let anim = r.get("AttackAnim").unwrap_or("");
            let Some((clip, victim)) = anim_clip(anim) else { continue };
            let flags: Vec<String> = r.child("Flags").map(|f| f.children_named("Flag").map(|e| e.text().to_ascii_lowercase()).collect()).unwrap_or_default();
            let list = |p: &str| r.child(p).map(|f| f.children_named("MeleeMove").map(|e| e.text().to_string()).collect::<Vec<_>>()).unwrap_or_default();
            moves.push(Move {
                name: name.to_string(), clip, victim,
                npc_dmg: r.f32("DefaultDamage/NPCDamage").unwrap_or(75.), pl_dmg: r.f32("DefaultDamage/PlayerDamage").unwrap_or(40.),
                force: r.f32("ImpactForce").unwrap_or(30.),
                knock: flags.iter().any(|f| f == "always knock down"),
                unblockable: flags.iter().any(|f| f == "unblockable"),
                synched: flags.iter().any(|f| f == "synched melee combo") && victim.is_some(),
                next_p: list("NextPrimary"), next_s: list("NextSecondary"),
                imp: (0., 0.), window: 0., start_combo: 0., free: 0., pstart: 0.,
                low73: r.get("AttackLimb").is_some_and(|l| l.to_ascii_lowercase().contains("foot")), sync73: r.f32("SynchMoveXOffset").unwrap_or(0.), // melee73
            });
        }
        if moves.len() == want.len() { src = "melee.xtbl"; } else { moves.clear(); }
    }
    if moves.is_empty() {
        for &(name, anim, npc, pl, force, knock, synched, np, ns) in MOVES_FALLBACK {
            let Some((clip, victim)) = anim_clip(anim) else { continue };
            moves.push(Move { name: name.into(), clip, victim, npc_dmg: npc, pl_dmg: pl, force, knock, unblockable: false, synched, next_p: np.iter().map(|s| s.to_string()).collect(), next_s: ns.iter().map(|s| s.to_string()).collect(), imp: (0., 0.), window: 0., start_combo: 0., free: 0., pstart: 0., low73: name.starts_with("kick"), sync73: 0. });
        }
    }
    for m in &mut moves {
        let t = trig.get(CLIP_NAMES[m.clip]).copied().unwrap_or([8., 14., 12., 16., 0.]);
        m.imp = (sec(t[0]), sec(t[1].max(t[0] + 1.)));
        m.window = sec(t[2]);
        m.start_combo = sec(if t[3] > 0. { t[3] } else { t[1] });
        m.free = if t[4] > 0. { sec(t[4]) } else { m.imp.1 + 0.25 }; // combat63 (fallback GUESSED)
        m.pstart = pst.get(CLIP_NAMES[m.clip]).map_or(0., |f| sec(*f)).min(m.imp.0); // fight65
    }
    log::info!("sr2combat57: data: clips {}/{} moves {} ({src}) triggers ({trig_src})", clips.iter().filter(|c| c.is_some()).count(), CLIP_NAMES.len(), moves.len());
    for (i, c) in clips.iter().enumerate() { if let Some(c) = c { log::info!("sr2combat57: clip {} {:.2} s", CLIP_NAMES[i], c.duration()); } else { log::warn!("sr2combat57: clip {} MISSING", CLIP_NAMES[i]); } }
    for m in &moves { log::info!("sr2combat57: move {} clip {} victim {:?} npc {} pl {} knock {} synched {} imp {:.2}-{:.2} window {:.2} combo {:.2} next {:?}/{:?}", m.name, CLIP_NAMES[m.clip], m.victim.map(|v| CLIP_NAMES[v]), m.npc_dmg, m.pl_dmg, m.knock, m.synched, m.imp.0, m.imp.1, m.window, m.start_combo, m.next_p, m.next_s); }
    // fight65: retail AI melee attributes per rank
    let mut ai65 = AI_MELEE65;
    let mut ai_src = "fallback";
    if let Some(inst) = inst && let Ok(x) = inst.xtbl("ai_rank_attribs") {
        for r in x.records() {
            let Some(k) = r.f32("Rank").map(|v| v as usize).filter(|&k| k < 4) else { continue };
            let a = &mut ai65[k];
            let mm = |n: &str| r.f32(&format!("Melee/{n}"));
            if let (Some(a0), Some(a1)) = (mm("Hit_to_attack_time_min"), mm("Hit_to_attack_time_max")) { a.hit_to_attack = (a0, a1); }
            if let Some(v) = mm("Combo_chance") { a.combo = v; }
            if let Some(v) = mm("Block_Odds") { a.block_odds = v; }
            if let Some(v) = mm("React_after_hits_min") { a.react_hits = v; }
            ai_src = "ai_rank_attribs.xtbl";
        }
    }
    log::info!("fight65: ai melee ({ai_src}) {ai65:?}");
    // melee76 FINCAM76: sample the Camera / camTarget bones of the clips that have a camera window
    let (cb, tb) = (rig.find("Camera"), rig.find("camTarget"));
    let cam76: Vec<Option<(f32, f32, Vec<(Vec3, Vec3)>)>> = (0..CLIP_NAMES.len()).map(|ci| {
        let (a, b) = cam_win76[ci]?;
        let (cb, tb) = (cb?, tb?);
        let c = clips[ci].as_ref()?;
        if c.anim.tracks.get(cb).is_none_or(|t| t.is_none()) || c.anim.tracks.get(tb).is_none_or(|t| t.is_none()) { return None; }
        let n = (c.duration() * 30.).ceil() as usize + 1;
        let keys: Vec<(Vec3, Vec3)> = (0..n).map(|k| { let g = c.sample(rig, (k as f32 / 30.).min(c.duration())); (g[cb].w_axis.truncate(), g[tb].w_axis.truncate()) }).collect();
        log::info!("melee76: finisher camera {} f{:.0}-{:.0} eye0 {:?} look0 {:?}", CLIP_NAMES[ci], a * 30., b * 30., keys[0].0, keys[0].1);
        Some((a, b, keys))
    }).collect();
    // melee92 LIE92: lying-pose signatures (pelvis / head / torso normal per frame) for the Down hand-over
    let mut lie92: Vec<Vec<Lie92>> = vec![Vec::new(); CLIP_NAMES.len()];
    if let (Some(bp), Some(bh), Some(bl), Some(br)) = (rig.find("Pelvis"), rig.find("Head"), rig.find("L-Thigh"), rig.find("R-Thigh")) {
        for &c in LIE_SLOTS92 {
            let Some(Some(cl)) = clips.get(c) else { continue };
            let n = (cl.duration() * 30.).ceil() as usize + 1;
            for k in 0..n {
                let g = sr_anim::sr2_pose::global_from_local(rig, &cl.sample_local_trs(rig, (k as f32 / 30.).min(cl.duration() * 0.999)));
                let w = |b: usize| g.get(b).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                let (pel, head) = (w(bp), w(bh));
                lie92[c].push(Lie92 { pel, head, n: (head - pel).cross(w(bl) - w(br)).normalize_or_zero() });
            }
        }
    }
    Data { clips, lie92, moves, ai65, foley73, cam76 }
}

fn rank_of(inst: &sr_formats::sr2_tables::Sr2Install, ranks: &HashMap<String, Rank>, preset: &str) -> Option<Rank> {
    let x = inst.xtbl(&format!("{preset}_pre")).ok()?;
    let r = x.records().first()?.str("Spawn_Info_Rank")?.to_ascii_lowercase();
    ranks.get(&r).copied()
}

impl World {
    fn start_loader(&mut self) {
        if self.rx.is_some() { return; }
        let (tx, rx) = std::sync::mpsc::channel();
        let (trq, rrq) = std::sync::mpsc::channel::<(String, String)>();
        self.rx = Some(rx);
        self.tx_rank = Some(trq);
        let _ = std::thread::Builder::new().name("sr2combat57".into()).spawn(move || {
            let inst = sr_formats::sr2_tables::Sr2Install::find_default();
            let Some(rig) = crate::sr2_peds::load_rig2() else { log::warn!("sr2combat57: no SR2 rig"); return };
            let data = load_data(inst.as_ref(), &rig);
            if tx.send(LoadMsg::Data(Box::new(data))).is_err() { return; }
            let mut ranks: HashMap<String, Rank> = HashMap::new();
            if let Some(inst) = inst.as_ref() && let Ok(x) = inst.xtbl("spawn_info_ranks") {
                for r in x.records() {
                    if let (Some(n), Some(hp)) = (r.get("Name"), r.f32("Hit_Points")) {
                        ranks.insert(n.to_ascii_lowercase(), Rank { hp, kd: r.f32("Knockdown_Points").unwrap_or(200.), mdm: r.f32("Melee_Damage_Modifier").unwrap_or(1.0), ai: r.f32("rank_numeric").map_or(1, |v| (v.max(0.) as usize).min(3)) });
                    }
                }
            }
            log::info!("sr2combat57: {} spawn ranks", ranks.len());
            while let Ok((name, preset)) = rrq.recv() {
                let r = inst.as_ref().and_then(|i| rank_of(i, &ranks, &preset));
                log::info!("sr2combat57: {name} preset {preset} rank {r:?}");
                if let Some(r) = r && tx.send(LoadMsg::Rank(name, r)).is_err() { return; }
            }
        });
    }

    fn receive(&mut self) {
        let Some(rx) = self.rx.as_ref() else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                LoadMsg::Data(d) => self.data = Some(d),
                LoadMsg::Rank(n, r) => {
                    if let Some(f) = self.fighters.iter_mut().find(|f| f.name == n) && !f.rank_known {
                        let k = if f.max_hp > 0. { f.hp / f.max_hp } else { 1. };
                        f.max_hp = r.hp; f.hp = r.hp * k; f.kd_pts = r.kd; f.mdm = r.mdm; f.ai_rank = r.ai; f.rank_known = true;
                    }
                }
            }
        }
    }

    fn idx(&self, name: &str) -> Option<usize> {
        self.fighters.iter().position(|f| f.name.eq_ignore_ascii_case(name)) // perfcpu70 request (done by combat70): no alloc per lookup
    }

    fn player_idx(&mut self) -> usize {
        if let Some(i) = self.idx(PLAYER) { return i; }
        self.fighters.push(Fighter::new(PLAYER, true, Vec3::ZERO, 0.));
        self.fighters.len() - 1
    }

    fn move_idx(&self, name: &str) -> Option<usize> {
        self.data.as_ref()?.moves.iter().position(|m| m.name.eq_ignore_ascii_case(name))
    }

    fn clip_dur(&self, c: usize) -> f32 {
        self.data.as_ref().and_then(|d| d.clips.get(c)?.as_ref()).map_or(0.5, |c| c.duration().max(0.05))
    }

    /// Start move `mv` for fighter `i` (finisher: pick + snap the victim, else fall back to punch3).
    fn begin_attack(&mut self, i: usize, mut mv: usize) {
        let Some(d) = self.data.as_ref() else { return };
        if self.fighters[i].player && down77_on() && !d.moves[mv].name.starts_with("prone") && self.down_any77(i).is_some() {
            // melee77 DOWN77: combo punch / finisher over a knocked-down enemy -> retail prone move
            let n = if d.moves[mv].name.ends_with('L') { "prone_kick_med" } else { "prone_stomp_med" };
            if let Some(q) = self.move_idx(n).or_else(|| self.move_idx("prone_stomp_med")) { log::info!("melee77: DOWN77 {} -> {n} (enemy down)", d.moves[mv].name); mv = q; }
        }
        let Some(d) = self.data.as_ref() else { return };
        let m = d.moves[mv].clone();
        // target facing (combat63: player soft lock - wider reach/cone, stomp picks a downed enemy)
        let target = if on63() && self.fighters[i].player {
            let t = if m.name.starts_with("prone") { self.prone_target63(i).or_else(|| self.down_any77(i)) } else { self.standing_target63(i) }; // melee77 DOWN77
            self.fighters[i].lock = t.map(|j| self.fighters[j].name.clone());
            t
        } else { self.pick_target(i, 2.2, 75f32.to_radians()) };
        if self.fighters[i].player && on63() { self.pick77(i, target, &m.name); } // melee77: target pick log
        if let Some(t) = target {
            let to = self.fighters[t].pos - self.fighters[i].pos;
            if to.length_squared() > 1e-4 { self.fighters[i].yaw = to.x.atan2(to.z); }
        } else if aim76_on() && self.fighters[i].player && self.aim69.length_squared() > 0.5 { self.fighters[i].yaw = self.aim69.x.atan2(self.aim69.z); } // melee76 AIM76: swing where the player aims
        if m.synched {
            match target.filter(|&t| !self.fighters[t].downed() && self.fighters[t].pos.distance(self.fighters[i].pos) < 1.8) {
                Some(t) => {
                    // GUESSED: victim 0.9 m in front of the attacker, facing him (retail synch offsets not in melee.xtbl for finishers)
                    let (p, y, an) = (self.fighters[i].pos, self.fighters[i].yaw, self.fighters[i].name.clone());
                    let v = &mut self.fighters[t];
                    v.pos = p + Vec3::new(y.sin(), 0., y.cos()) * if sync73_on() && m.sync73 > 0.1 { m.sync73 } else { SYNC_DIST.with(|s| *s) }; // melee73 SYNC73: retail SynchMoveXOffset
                    v.yaw = y + std::f32::consts::PI;
                    let vc = m.victim.unwrap_or(C_FALL_BK);
                    v.start(Act::Victim, vc);
                    v.last_attacker = Some(an);
                    if fincam76_on() && self.fighters[i].player && self.data.as_ref().is_some_and(|d| d.cam76.get(m.clip).is_some_and(|c| c.is_some())) { // melee76 FINCAM76
                        let ch = std::env::var("STILWATER_FINCAM76_CHANCE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(FIN_CHANCE76);
                        let r = self.fighters[i].rand();
                        if r < ch { self.fin76 = Some(m.clip); self.fin_out76 = 0.; }
                        log::info!("melee76: finisher camera {} roll {r:.2} < {ch} -> {}", CLIP_NAMES[m.clip], r < ch);
                    }
                }
                None => {
                    let alt = if m.name.ends_with('L') { "punch3L" } else { "punch3R" };
                    if let Some(a) = self.move_idx(alt) { mv = a; }
                }
            }
        }
        let (clip, pstart) = self.data.as_ref().map_or((0, 0.), |d| (d.moves[mv].clip, d.moves[mv].pstart));
        let f = &mut self.fighters[i];
        f.start(Act::Attack { mv, hit: false, queued: None }, clip);
        if fight65_on() && f.player { f.t = pstart; } // fight65: retail 'start player attack anim'
        f.t0 = f.t;
        f.stance = 4.0;
        let stick70 = combat70_on() && self.data.as_ref().is_some_and(|d| d.moves[mv].name.starts_with("nstick")); // combat70
        if stick70 { crate::sr2_sfx61::cue61("BBAT_MELEE", Some(mx67(f.pos + Vec3::Y))); } // combat70: weapons.xtbl nightstick NPC_Fire_Sound
        else if crate::sr2_sfx61::on62() { crate::sr2_sfx61::swing61(f.pos); } // sound62
        log::info!("sr2combat57: {} attack {} ({})", f.name, self.data.as_ref().map_or("", |d| d.moves[mv].name.as_str()), CLIP_NAMES[clip]);
    }

    /// Nearest standing opponent in front of `i` (player: any NPC; NPC: its attack target only).
    fn pick_target(&self, i: usize, reach: f32, cone: f32) -> Option<usize> {
        let a = &self.fighters[i];
        let only = match &a.order {
            Order::Attack(t) if !a.player => Some(t.to_ascii_lowercase()),
            _ if !a.player && fight65_on() => a.assist64.clone(), // fight65: ASSIST64 target (was: follower never found a victim)
            _ => None,
        };
        let mut best = None;
        let mut bd = f32::MAX;
        for (j, b) in self.fighters.iter().enumerate() {
            if j == i || b.dead { continue; }
            if let Some(o) = &only && &b.name != o { continue; }
            if !a.player && only.is_none() { continue; }
            if fight65_on() && a.player && b.friend { continue; } // fight65: the player's punches skip party members
            let to = b.pos - a.pos;
            let d = Vec3::new(to.x, 0., to.z).length();
            if d > reach || (to.y).abs() > 1.5 { continue; }
            let ang = if d > 1e-3 { (to.x * a.fwd().x + to.z * a.fwd().z) / d } else { 1. };
            if ang < cone.cos() { continue; }
            if d < bd { bd = d; best = Some(j); }
        }
        best
    }

    /// Apply hit of move `mv` by `a` on `v`.
    fn hit(&mut self, a: usize, v: usize, mv: usize) {
        let Some(m) = self.data.as_ref().map(|d| d.moves[mv].clone()) else { return };
        let (apos, aname, amdm, aplayer) = { let f = &self.fighters[a]; (f.pos, f.name.clone(), f.mdm, f.player) };
        let f = &mut self.fighters[v];
        if f.dead { return; }
        if self.ride91 && f.player { if self.log91 <= 0. { self.log91 = 1.0; log::info!("enter91: {} {} on the player in the vehicle - no damage (GUESSED: the car body shields melee)", aname, m.name); } return; } // enter91
        // direction of the hit relative to the victim: 0 front 1 back 2 left 3 right
        let to = apos - f.pos;
        let fw = f.fwd();
        let right = Vec3::new(-fw.z, 0., fw.x); // GUESSED handedness (engine X mirrored vs SR2)
        let side = if to.dot(fw) >= to.dot(right).abs() { 0 } else if -to.dot(fw) >= to.dot(right).abs() { 1 } else if to.dot(right) < 0. { 2 } else { 3 };
        // fight66 GRAB66: a punch from the front lands on the human shield, not on the player (GUESSED for melee;
        // retail text: 'Human Shields prevent you from getting hit by most bullets')
        if grab66_on() && f.player && side == 0 && matches!(f.act, Act::Grab { phase: 0 | 1 }) {
            log::info!("fight66: hostage soaks {} from {}", m.name, aname);
            return;
        }
        let blocked = f.act == Act::Block && side == 0 && !m.unblockable && f.act != Act::Victim;
        if blocked {
            if fight65_on() && !f.invuln {
                // fight65: retail Block_Percent - a block cancels 85 % of the damage
                let base = if f.player { m.pl_dmg * amdm * diff_recv70() } else { m.npc_dmg * if aplayer { 1.0 } else { amdm } };
                let dmg = base * (1. - BLOCK_PCT65) * f.dmg_mult;
                f.hp = (f.hp - dmg).max(1.);
                f.since_hit = 0.;
                self.events.push(Event::Damaged { name: f.name.clone(), amount: dmg, by: Some(aname.clone()) });
            }
            f.start(Act::Flinch, C_BLK_FLINCH);
            if crate::sr2_sfx61::on62() { crate::sr2_sfx61::hit61(f.pos, &f.name, true, false); } // sound62
            log::info!("sr2combat57: {} BLOCKED {} from {}", f.name, m.name, aname);
            return;
        }
        let base = if f.player { m.pl_dmg * amdm } else { m.npc_dmg * if aplayer { 1.0 } else { amdm } };
        let diff = if fight65_on() && f.player { diff_recv70() } else { 1. }; // fight65: difficulty Normal // combat70: Difficulty row
        let tw = if f.player { tw70("dmg_recv_mult", 1.0) } else if aplayer { tw70("dmg_dealt_mult", 1.0) } else { 1.0 }; // combat70: damage tweaks
        let dmg = if f.invuln { 0. } else { base * f.dmg_mult * diff * tw };
        if fight65_on() { if f.since_hit > STREAK_GAP65 { f.streak = 0.; } f.streak += 1.; }
        f.hp = (f.hp - dmg).max(0.);
        let prone_hit72 = down72_on() && m.name.contains("prone") && f.prone(); // coord72
        if !prone_hit72 { f.kd_acc += base; } // coord72 DOWN72: prone hits add no knockdown points (were 831/300 after a stomp series)
        f.since_hit = 0.;
        f.last_attacker = Some(aname.clone());
        f.stance = 6.0;
        self.events.push(Event::Damaged { name: f.name.clone(), amount: dmg, by: Some(aname.clone()) });
        let dead = f.hp <= 0.;
        if dead && crate::sr2_rag91::on() { crate::sr2_rag91::melee91(&f.name, Vec3::new(f.pos.x - apos.x, 0., f.pos.z - apos.z), m.force); } // rag91: retail ImpactForce x Ragdoll_Melee_Impulse_Multiplier
        // combat63: stomp on a downed enemy: stays down (longer), dies on the ground
        if on63() && m.name.contains("prone") && f.prone() { // combat70: + nstick_prone_attack
            let keep72 = down72_on() && f.player; // coord72 DOWN72: the player's get-up clock keeps running
            f.prone_hits72 = f.prone_hits72.saturating_add(1);
            if !keep72 { f.down_t = 0.; }
            if f.act == Act::GetUp && !keep72 { f.act = Act::Down; f.fade_from = Some((f.clip, f.t)); f.fade = 1.0; f.clip = if f.on_back { C_DOWN_BK } else { C_DOWN_FR }; f.t = 0.; } // look69: knocked back down
            f.hitstop = HITSTOP63;
            if crate::sr2_sfx61::on62() { crate::sr2_sfx61::hit61(f.pos, &f.name, false, dead); }
            log::info!("combat63: STOMP {} -> {} dmg {:.0} hp {:.0}/{:.0} dead {dead}", aname, f.name, dmg, f.hp, f.max_hp);
            if dead { f.dead = true; let dur = 99.; f.act = Act::Fall { dead: true }; f.t = dur; self.events.push(Event::Died { name: f.name.clone(), killer: Some(aname.clone()) }); }
            if let Some(af) = self.fighters.get_mut(a) { af.hitstop = HITSTOP63; }
            return;
        }
        let knock = dead || ((m.knock || f.kd_acc >= f.kd_pts) && !(down72_on() && f.player && f.kd_immune72 > 0.)); // coord72 DOWN72: knockdown immunity after a get-up
        if on63() {
            // combat63: knockback away from the attacker + a short hit-stop on both
            let away = Vec3::new(f.pos.x - apos.x, 0., f.pos.z - apos.z).normalize_or_zero();
            if !f.player && !root73_on() { f.push = away * m.force * PUSH_PER_FORCE63 * if knock { 2.0 } else { 1.0 } * tw70("melee_knockback", 1.0); } // combat70: knockback tweak
            f.hitstop = HITSTOP63;
        }
        if combat70_on() && m.name.starts_with("nstick") { crate::sr2_sfx61::cue61("IMP_WOOD_HIT_FLESH", Some(mx67(f.pos + Vec3::Y * 1.2))); } // combat70: retail nightstick impact
        else if crate::sr2_sfx61::on62() { crate::sr2_sfx61::hit61(f.pos, &f.name, false, dead); } // sound62
        log::info!("sr2combat57: HIT {} -> {} move {} dmg {:.0} hp {:.0}/{:.0} kd {:.0}/{:.0} side {side} knock {knock} dead {dead}", aname, f.name, m.name, dmg, f.hp, f.max_hp, f.kd_acc, f.kd_pts);
        let f = { if on63() && let Some(af) = self.fighters.get_mut(a) { af.hitstop = HITSTOP63; } &mut self.fighters[v] }; // combat63
        if f.act == Act::Victim {
            // synched finisher victim: keeps playing its clip; death/down handled when it ends
            if dead { f.dead = true; self.events.push(Event::Died { name: f.name.clone(), killer: Some(aname.clone()) }); }
            return;
        }
        if knock {
            f.kd_acc = 0.;
            f.down_t = 0.;
            f.prone_hits72 = 0; // coord72
            f.on_back = side != 1;
            let c = if f.on_back { C_FALL_BK } else { C_FALL_FR };
            f.start(Act::Fall { dead }, c);
            crate::sr2_audio67::fall67(f.pos, dead); // audio67
            if dead { f.dead = true; self.events.push(Event::Died { name: f.name.clone(), killer: Some(aname.clone()) }); }
        } else if !f.no_flinch {
            let mut fc = if flinch73_on() && m.low73 { C_FLINCH_LOW73[side] } else { C_FLINCH[side] }; // melee73 FLINCH73
            if melee92_on() && side == 0 && fc == C_FLINCH[0] {
                // melee92: a punch from the front snaps the head away from the fist - retail 'flinch melee right high' (flnch_upr) for the
                // attacker's LEFT hand, 'left high' (upl) for the right hand, straight 'front high' (frn) for the rest / 1 in 4 (was frn
                // every time). Both upl/upr recoil backwards in their retail root motion (-0.61 m) = frontal reactions. Hand->side GUESSED.
                let r = f.rand();
                fc = if r < 0.25 || !(m.name.ends_with('L') || m.name.ends_with('R')) || m.knock { C_FLINCH[0] } else if m.name.ends_with('L') { C_FLINCH[3] } else { C_FLINCH[2] };
            }
            f.start(Act::Flinch, fc);
        }
        // a hit NPC that is idle fights back (GUESSED for civilians: retail 'civilian normal' personality not decoded)
        if !f.player && !f.ignore_ai && f.combat && !matches!(f.order, Order::Attack(_) | Order::Flee(_) | Order::Follow(_)) {
            f.order = Order::Attack(aname);
        }
    }

    fn step(&mut self, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        self.receive();
        if self.data.is_none() { return; }
        let n = self.fighters.len();
        if down77_on() { self.free_victim77(); } // melee77 DOWN77: finisher victim left lying after the attacker's finisher ended -> Down
        // input -> player
        let pi = self.idx(PLAYER);
        if on63() && let Some(p) = pi { self.player63(p, dt); } // combat63
        if !on63() && let Some(p) = pi {
            let (prim, sec_, block) = (std::mem::take(&mut self.input.primary), std::mem::take(&mut self.input.secondary), self.input.block);
            let f = &self.fighters[p];
            let act = f.act;
            match act {
                Act::None | Act::Block if !f.dead => {
                    if prim || sec_ {
                        let first = if prim { "punch1R" } else { "kick1" };
                        if let Some(mv) = self.move_idx(first) { self.begin_attack(p, mv); }
                    } else if block && act == Act::None {
                        self.fighters[p].start(Act::Block, C_BLOCK);
                    } else if !block && act == Act::Block {
                        self.fighters[p].end();
                    }
                }
                Act::Attack { mv, hit, queued: None } if prim || sec_ => {
                    let m = &self.data.as_ref().unwrap().moves[mv];
                    if f.t >= m.window * 0.5 {
                        let list = if prim { &m.next_p } else { &m.next_s };
                        if !list.is_empty() {
                            let k = (self.fighters[p].rand() * list.len() as f32) as usize % list.len();
                            let nm = list[k].clone();
                            if let Some(q) = self.move_idx(&nm) { self.fighters[p].act = Act::Attack { mv, hit, queued: Some(q) }; }
                        }
                    }
                }
                _ => {}
            }
        }
        // AI
        crate::sr2_cars78::frame(dt); // copnpc78
        for i in 0..n {
            if self.fighters[i].player { continue; }
            self.ai(i, dt, phys);
        }
        // keep bodies apart (0.6 m, GUESSED): standing NPCs step out of the way
        for i in 0..n {
            if self.fighters[i].player || self.fighters[i].busy() { continue; }
            let mut push = Vec3::ZERO;
            for j in 0..n {
                if i == j || self.fighters[j].dead { continue; }
                let d = Vec3::new(self.fighters[i].pos.x - self.fighters[j].pos.x, 0., self.fighters[i].pos.z - self.fighters[j].pos.z);
                let l = d.length();
                let r72 = if melee72_on() && self.fighters[j].player && !self.fighters[j].downed() { PLAYER_GAP72 } else { 0.6 }; // melee72: personal space around the standing player
                if l < r72 && l > 1e-4 { push += d / l * (r72 - l); }
            }
            if melee72_on() {
                // melee72 BODIES: keep off lying bodies (capsule root -> CORPSE_LEN72 along the fallen body)
                for j in 0..n {
                    let b = &self.fighters[j];
                    if i == j || !(b.dead || matches!(b.act, Act::Down | Act::Fall { .. })) { continue; }
                    let dir = if b.on_back { -b.fwd() } else { b.fwd() };
                    let a = self.fighters[i].pos;
                    let rel = Vec3::new(a.x - b.pos.x, 0., a.z - b.pos.z);
                    let s = rel.dot(dir).clamp(0., CORPSE_LEN72);
                    let d = rel - Vec3::new(dir.x, 0., dir.z) * s;
                    let l = d.length();
                    if l < CORPSE_R72 && l > 1e-4 { push += d / l * (CORPSE_R72 - l); }
                }
            }
            if sep75_on() && self.fighters[i].speed < 0.15 {
                // npc75 SEP75: a standing NPC no longer slides out of an overlap with no anim (glide73 'standing-slide'): tiny
                // overlaps (< SEP_DEAD75) are tolerated, a real one becomes a step at walk speed with f.speed set, so the walk clip
                // (or the police ready-strafe) plays; out of a fight the body turns into the step (GUESSED, retail uses capsule avoidance)
                let ov = push.length();
                if ov > SEP_DEAD75 && phys.and_then(|p| p.raycast_static(self.fighters[i].pos + Vec3::Y * 0.5, push / ov, ov + 0.2)).is_none() {
                    let sp = (ov * 6.).clamp(SEP_WALK75, 3.5);
                    let mv = (sp * dt).min(ov);
                    let f = &mut self.fighters[i];
                    f.pos += push / ov * mv;
                    f.speed = mv / dt.max(1e-4);
                    if f.stance <= 0. && !matches!(f.order, Order::Attack(_)) { f.yaw += wrap(push.x.atan2(push.z) - f.yaw) * (1. - (-10. * dt).exp()); }
                }
            } else if sep75_on() && crate::sr2_police66::strafe86(&self.fighters[i].name) {
                // npc86c: a MOVING engaged cop also keeps 0.6 m off other bodies (10843 n_24: a strafing shotgun cop stood inside Carlos);
                // SEP75 only separated standing NPCs. Soft push, never into static collision.
                let ov = push.length();
                if ov > SEP_DEAD75 && phys.and_then(|p| p.raycast_static(self.fighters[i].pos + Vec3::Y * 0.5, push / ov, ov + 0.2)).is_none() { self.fighters[i].pos += push * (dt * 8.).min(1.); }
            } else // npc75
            if push.length_squared() > 1e-8 && phys.and_then(|p| p.raycast_static(self.fighters[i].pos + Vec3::Y * 0.5, push, push.length() + 0.2)).is_none() { self.fighters[i].pos += push * (dt * 6.).min(1.); }
        }
        // actions
        for i in 0..n {
            if root73_on() { self.root73(i, dt, phys); } // melee73 ROOT73
            if foley73_on() { self.foley73(i, dt); } // melee73 FOLEY73
            let dur = self.clip_dur(self.fighters[i].clip);
            let f = &mut self.fighters[i];
            f.since_hit += dt;
            f.kd_immune72 = (f.kd_immune72 - dt).max(0.); // coord72
            if fight65_on() {
                f.kd_acc = (f.kd_acc - KD_REGEN65 * dt).max(0.); // fight65: retail knockdown point regen
                if f.player && !f.dead && f.since_hit >= REGEN_WAIT65 && f.hp < f.max_hp { f.hp = (f.hp + REGEN_PER_S65 * dt).min(f.max_hp); } // fight65: retail player health regen
            } else if f.since_hit > 4.0 { f.kd_acc = 0.; } // GUESSED decay
            f.fade = (f.fade - dt / 0.15).max(0.);
            if f.fade <= 0. { f.fade_from = None; f.fix92 = None; }
            f.stance = (f.stance - dt).max(0.);
            f.stance_t += dt;
            if melee92_on() { f.track92(dt); } // melee92
            if !fight65_on() || f.player || f.act == Act::None { f.cooldown = (f.cooldown - dt).max(0.); } // fight65: NPC attack delay runs while standing
            if on63() && !f.player && f.push.length_squared() > 1e-4 && !matches!(f.act, Act::Held | Act::Victim) {
                // combat63: knockback slide (wall check) + decay
                let mv = f.push * dt;
                if phys.and_then(|ph| ph.raycast_static(f.pos + Vec3::Y * 0.5, mv.normalize_or_zero(), mv.length() + 0.3)).is_none() { f.pos += mv; }
                f.push *= (-6. * dt).exp();
            }
            if f.act == Act::None { continue; }
            if on63() && f.hitstop > 0. { f.hitstop -= dt; continue; } // combat63: hit-stop freezes the action clock
            f.t += dt;
            let t = f.t;
            let act = f.act;
            match act {
                Act::Attack { mv, hit, queued } => {
                    let m = self.data.as_ref().unwrap().moves[mv].clone();
                    let retry73 = hit && self.fighters[i].win73 && t <= m.imp.1; // melee73 HITWIN73: still inside the impact window
                    if hit && self.fighters[i].win73 && t > m.imp.1 { self.fighters[i].win73 = false; if self.fighters[i].player { self.whiff76(i, &m.name); } } // melee76: whiff log
                    if (!hit && t >= m.imp.0) || retry73 {
                        self.fighters[i].act = Act::Attack { mv, hit: true, queued };
                        // synched finisher: the snapped victim; else reach/cone test (GUESSED 1.35 m, 60 deg)
                        let victim = if m.synched {
                            self.fighters.iter().position(|v| v.act == Act::Victim && v.last_attacker.as_deref() == Some(self.fighters[i].name.as_str()))
                        } else if let Some(v) = self.lock_hit63(i, m.name.starts_with("prone")) { Some(v) } else { self.pick_target(i, if combat70_on() && m.name.starts_with("nstick") { NSTICK_RANGE70 } else { 1.35 }, 60f32.to_radians()) }; // combat70: nightstick Melee_Range 1.8
                        let mut landed = false;
                        if let Some(v) = victim { if !self.fighters[v].downed() || self.fighters[v].act == Act::Victim || (on63() && m.name.contains("prone") && self.fighters[v].prone() && !self.fighters[v].dead) { self.hit(i, v, mv); landed = true; } } // combat70: contains (nstick_prone_attack)
                        if hitwin73_on() && !m.synched { self.fighters[i].win73 = !landed; } // melee73 HITWIN73
                        if !landed && !m.synched && self.fighters[i].player && (!hitwin73_on() || t > m.imp.1) { self.whiff76(i, &m.name); } // melee76
                        // fight65: NPC combo = ai_rank_attribs Combo_chance after each landed hit (chain punch1 -> punch2 only; NPC finishers GUESSED off)
                        if fight65_on() && landed && !self.fighters[i].player && queued.is_none() {
                            let c = self.data.as_ref().map_or(0., |d| d.ai65[self.fighters[i].ai_rank.min(3)].combo);
                            if self.fighters[i].rand() < c && let Some(q) = m.next_p.iter().find(|n| n.starts_with("punch")).and_then(|n| self.move_idx(n)) {
                                self.fighters[i].act = Act::Attack { mv, hit: true, queued: Some(q) };
                                log::info!("fight65: {} combo -> {}", self.fighters[i].name, self.data.as_ref().map_or("", |d| d.moves[q].name.as_str()));
                            }
                        }
                    }
                    let queued = if let Act::Attack { queued, .. } = self.fighters[i].act { queued } else { queued };
                    let delay = if fight65_on() && !self.fighters[i].player && t >= dur && !(queued.is_some() && t >= m.start_combo) { Some(self.attack_delay65(i)) } else { None };
                    let f = &mut self.fighters[i];
                    if let Some(q) = queued && t >= m.start_combo {
                        self.begin_attack(i, q);
                    } else if t >= dur {
                        f.end();
                        f.cooldown = 0.2;
                        if let Some(d) = delay { f.cooldown = d; } // fight65: retail NPC attack delay
                    }
                }
                Act::Block => {}
                Act::Flinch => {
                    if t >= dur {
                        f.end();
                        if fight65_on() && !f.player && let Some(d) = self.data.as_ref() {
                            // fight65: ai_rank_attribs Hit_to_attack_time - an NPC that was hit waits this long before swinging back
                            let a = d.ai65[self.fighters[i].ai_rank.min(3)];
                            let r = self.fighters[i].rand();
                            let f = &mut self.fighters[i];
                            f.cooldown = a.hit_to_attack.0 + (a.hit_to_attack.1 - a.hit_to_attack.0) * r;
                        }
                    }
                }
                Act::Victim => {
                    if t >= dur {
                        if f.dead { f.act = Act::Fall { dead: true }; f.t = dur; } // hold the last frame
                        else if !self.lie_down92(i) { let f = &mut self.fighters[i]; f.on_back = true; f.act = Act::Down; f.down_t = 0.; f.t = 0.; f.fade_from = Some((f.clip, dur)); f.fade = 1.0; f.clip = C_DOWN_BK; } // melee92 LIE92
                    }
                }
                Act::Fall { dead } => {
                    if t >= dur {
                        if dead { f.t = dur; } // stays on the ground (last frame)
                        else { f.act = Act::Down; f.down_t = 0.; f.fade_from = Some((f.clip, dur)); f.fade = 1.0; f.clip = if f.on_back { C_DOWN_BK } else { C_DOWN_FR }; f.t = 0.; }
                    }
                }
                Act::Down => {
                    f.down_t += dt;
                    // GUESSED: 1.2 s on the ground before getting up
                    if f.down_t >= if down72_on() && f.player { DOWN_PLAYER72 } else if combat69_on() { DOWN69 } else { 1.2 } { if f.player { log::info!("coord72: player gets up (down {:.1} s, prone hits {})", f.down_t, f.prone_hits72); } let c = if f.on_back { C_GETUP_BK } else { C_GETUP_FR }; f.start(Act::GetUp, c); }
                }
                Act::GetUp => { if t >= dur { f.end(); f.cooldown = 0.8; if down72_on() && f.player { f.kd_immune72 = KD_IMMUNE72; f.kd_acc = 0.; f.prone_hits72 = 0; } } } // coord72 DOWN72
                Act::Grab { phase } => self.grab_tick63(i, phase, t, dur),
                Act::Held => {
                    if grab67_on() && self.fly67.as_ref().is_some_and(|fl| fl.victim == self.fighters[i].name) { self.fly_tick67(i, t, dur, phys); continue; } // fight67
                    let f = &mut self.fighters[i];
                    if f.clip == C_TOSS_B && t < dur {
                        // thrown: fly forward along the hostage's facing (GUESSED 2.5 m/s over the clip), stop at walls
                        let fw = f.fwd();
                        if phys.and_then(|ph| ph.raycast_static(f.pos + Vec3::Y * 0.5, fw, 2.5 * dt + 0.3)).is_none() { f.pos += fw * 2.5 * dt; }
                    } else if f.clip == C_TOSS_B && t >= dur {
                        // combat63: thrown hostage lands: damage + on the ground (GUESSED 50 dmg)
                        let by = f.partner.take();
                        let dmg = if f.invuln { 0. } else { 50. * f.dmg_mult };
                        f.hp = (f.hp - dmg).max(0.);
                        f.on_back = false; f.act = Act::Down; f.down_t = 0.; f.fade_from = Some((f.clip, dur)); f.fade = 1.0; f.clip = C_DOWN_FR; f.t = 0.;
                        let (n, dead) = (f.name.clone(), f.hp <= 0.);
                        if dead { f.dead = true; f.act = Act::Fall { dead: true }; f.t = 99.; }
                        self.events.push(Event::Damaged { name: n.clone(), amount: dmg, by: by.clone() });
                        if dead { self.events.push(Event::Died { name: n.clone(), killer: by }); }
                        log::info!("combat63: {n} thrown, landed (dmg {dmg:.0} dead {dead})");
                    } else if f.clip == C_REL_B && t >= dur {
                        let by = f.partner.take();
                        f.end();
                        if !f.ignore_ai && f.combat && let Some(b) = by { f.order = Order::Attack(b); }
                    } else {
                        let pn = f.partner.clone();
                        let gone = f.clip != C_REL_B && pn.is_some_and(|n| !self.fighters.iter().any(|g| g.name == n && matches!(g.act, Act::Grab { .. })));
                        if gone { let f = &mut self.fighters[i]; f.partner = None; f.end(); } // grabber gone
                    }
                }
                Act::None => {}
            }
        }
        if on63() { self.place_hostages63(dt); self.lunge63(dt); }
        if melee92_on() && let Some(p) = pi { self.sep92(p); } // melee92 SEP92
        // player death: GUESSED revive after 5 s (retail = mission failure / hospital)
        if let Some(p) = pi {
            let f = &mut self.fighters[p];
            if f.dead { f.down_t += dt; if f.down_t > 5.0 { f.dead = false; f.hp = f.max_hp; let c = if f.on_back { C_GETUP_BK } else { C_GETUP_FR }; f.start(Act::GetUp, c); } }
        }
    }

    // ---- melee73 -----------------------------------------------------------------------------

    /// melee73 ROOT73: move fighter `i` by its combat clip's retail root motion over [t, t + dt] (clip frame = the
    /// facing at the clip start; root yaw spread over the travelled path). Walls (knee ray) and standing bodies
    /// (BODY73) stop it. The player's share goes to root73_player (sr2_map moves the walker).
    fn root73(&mut self, i: usize, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        let f = &self.fighters[i];
        if f.hitstop > 0. || f.clip == C_GRAB_FAIL || !matches!(f.act, Act::Attack { .. } | Act::Flinch | Act::Fall { .. } | Act::GetUp | Act::Victim) { return; }
        let Some(c) = self.data.as_ref().and_then(|d| d.clips.get(f.clip)?.as_ref()) else { return };
        let dur = c.duration();
        let (t0, t1) = (f.t.min(dur), (f.t + dt).min(dur));
        if t1 <= t0 { return; }
        let d = rm_at73(c, t1) - rm_at73(c, t0);
        let total = c.anim.root_motion_translation;
        let ry = rm_yaw73(c);
        let k = |t: f32| if total.length() > 0.05 { (rm_at73(c, t).length() / total.length()).min(1.) } else { t / dur.max(1e-3) };
        let dyaw = if ry.abs() > 0.01 { -ry * (k(t1) - k(t0)) } else { 0. };
        let yaw0 = f.yaw - f.rm73;
        let mut w = Quat::from_rotation_y(yaw0) * mx67(Vec3::new(d.x, 0., d.z));
        let pos = f.pos;
        for (j, b) in self.fighters.iter().enumerate() {
            if j == i || b.dead || b.downed() || w.length_squared() < 1e-10 { continue; }
            let rel = Vec3::new(b.pos.x - pos.x, 0., b.pos.z - pos.z);
            let dist = rel.length();
            if dist < 1e-3 { continue; }
            let n = rel / dist;
            let toward = w.dot(n);
            if toward > 0. && dist - toward < BODY73 { w -= n * (toward - (dist - BODY73).max(0.).min(toward)); }
        }
        if w.length_squared() > 1e-10 && phys.and_then(|ph| ph.raycast_static(pos + Vec3::Y * 0.5, w.normalize(), w.length() + 0.3)).is_some() { w = Vec3::ZERO; }
        let f = &mut self.fighters[i];
        f.rm73 += dyaw;
        f.yaw += dyaw;
        if f.player { self.root73_player += w; } else { f.pos += w; }
    }

    /// melee73 FOLEY73: retail Anim_Files <Sounds> cues of the current combat clip crossed in [t, t + dt].
    fn foley73(&self, i: usize, dt: f32) {
        let f = &self.fighters[i];
        if f.act == Act::None || f.hitstop > 0. { return; }
        let Some(list) = self.data.as_ref().and_then(|d| d.foley73.get(f.clip)) else { return };
        for (ft, name) in list {
            if (f.t < *ft || (f.t == 0. && *ft == 0.)) && *ft <= f.t + dt {
                let r = crate::sr2_sfx61::cue61(name, Some(mx67(f.pos + Vec3::Y)));
                log::info!("melee73: foley {} {} at {:.2} s ({})", f.name, name, ft, if r.is_some() { "ok" } else { "no cue" });
            }
        }
    }

    // ---- combat63 ----------------------------------------------------------------------------

    /// Nearest standing enemy for the player soft lock (reach LOCK_REACH63, cone LOCK_CONE63; Carlos-like followers skipped).
    fn standing_target63(&self, i: usize) -> Option<usize> {
        let t = self.near63(i, tw70("melee_lock_range", LOCK_REACH63), tw70("melee_cone", LOCK_CONE63), |f| !f.downed()); // combat70: tweaks
        if t.is_some() || !melee72_on() || !self.fighters[i].player { return t; }
        // melee72 TURN: nothing in front -> the nearest NPC attacking the player from any side within MELEE_TURN_R72
        let me = self.fighters[i].name.clone();
        self.near63(i, MELEE_TURN_R72, 360., |f| !f.downed() && matches!(&f.order, Order::Attack(t) if *t == me || t == "#closest_player#"))
    }
    /// melee72 TAKE TURNS: another NPC's swing at the same target started less than TURN_GAP72 s ago.
    /// melee75 FINWAIT75: fighter `j` is the attacker of a running synched finisher (a Victim is locked to him).
    /// melee76: a player swing that hit nobody - where were the enemies (distance, angle off the body facing / off the aim)?
    /// melee77: player target pick log - picked target and its angle off the aim (camera with AIM76 / move input / body),
    /// plus the enemy closest to the aim line within lock range ('aimed'). picked != aimed = the user's complaint case.
    fn pick77(&self, i: usize, target: Option<usize>, mv: &str) {
        let a = &self.fighters[i];
        let aim = if self.aim69.length_squared() > 0.5 { self.aim69 } else { a.fwd() };
        let off = |b: &Fighter| { let to = Vec3::new(b.pos.x - a.pos.x, 0., b.pos.z - a.pos.z); let d = to.length().max(1e-3); ((to.dot(aim) / d).clamp(-1., 1.).acos().to_degrees(), d) };
        let reach = tw70("melee_lock_range", LOCK_REACH63);
        let aimed = self.fighters.iter().filter(|b| !b.player && !b.dead && !b.friend && !matches!(&b.order, Order::Follow(t) if t == &a.name)).map(|b| (off(b), b)).filter(|((_, d), _)| *d <= reach).min_by(|x, y| x.0.0.total_cmp(&y.0.0));
        let tn = target.map(|t| { let (o, d) = off(&self.fighters[t]); format!("{} off {o:.0} d {d:.2} {:?}", self.fighters[t].name, self.fighters[t].act) }).unwrap_or_else(|| "None".into());
        let an = aimed.map(|((o, d), b)| format!("{} off {o:.0} d {d:.2} {:?}", b.name, b.act)).unwrap_or_else(|| "None".into());
        let same = match (target, aimed) { (Some(t), Some((_, b))) => self.fighters[t].name == b.name, (None, None) => true, _ => false };
        log::info!("melee77: PICK {mv} aim {} -> {tn} | aimed {an} | {}", if self.aim69.length_squared() > 0.5 { if self.move67.length_squared() > 0.01 { "input" } else { "cam" } } else { "body" }, if same { "SAME" } else { "DIFF" });
    }
    fn whiff76(&self, i: usize, mv: &str) {
        let a = &self.fighters[i];
        let aim = if self.aim69.length_squared() > 0.5 { self.aim69 } else { a.fwd() };
        let mut v: Vec<(f32, String)> = self.fighters.iter().filter(|b| !b.player && !b.dead && !b.friend && !matches!(&b.order, Order::Follow(t) if t == &a.name)).map(|b| {
            let to = Vec3::new(b.pos.x - a.pos.x, 0., b.pos.z - a.pos.z); let d = to.length().max(1e-3);
            let ang = |u: Vec3| (to.dot(u) / d).clamp(-1., 1.).acos().to_degrees();
            (d, format!("{} d {:.2} off-face {:.0} off-aim {:.0} {:?}", b.name, d, ang(a.fwd()), ang(aim), b.act))
        }).collect();
        v.sort_by(|x, y| x.0.total_cmp(&y.0));
        log::info!("melee76: WHIFF {} lock {:?} aim {} | {}", mv, a.lock, if self.aim69.length_squared() > 0.5 { "input/cam" } else { "body" }, v.iter().take(3).map(|x| x.1.as_str()).collect::<Vec<_>>().join(" | "));
    }
    fn in_finisher75(&self, j: usize) -> bool { let n = &self.fighters[j].name; matches!(self.fighters[j].act, Act::Attack { mv, .. } if self.data.as_ref().is_some_and(|d| d.moves[mv].synched)) && self.fighters.iter().any(|v| v.act == Act::Victim && !v.dead && v.last_attacker.as_deref() == Some(n.as_str())) }
    fn swing_busy72(&self, i: usize, j: usize) -> bool {
        let tn = &self.fighters[j].name;
        self.fighters.iter().enumerate().any(|(k, e)| k != i && k != j && !e.dead && !e.player && matches!(e.act, Act::Attack { .. }) && e.t - e.t0 < TURN_GAP72
            && (matches!(&e.order, Order::Attack(t) if t == tn || (self.fighters[j].player && t == "#closest_player#")) || e.assist64.as_deref() == Some(tn.as_str())))
    }
    /// Nearest enemy lying on the ground (stomp), 1.8 m.
    /// melee77 DOWN77 (VICT77 part): a synched finisher victim stayed Act::Victim to the end of its (longer) clip after the
    /// attacker's finisher ended, lying on the ground but neither prone (no stomp) nor standing - the player's next standing
    /// punches 'hit' it on the ground (9622 guard5). Once the attacker is out of the finisher and the victim clip is past
    /// VICT_T77 s (GUESSED: on the ground), it goes to Down (blend) = a normal stomp target that gets up.
    /// melee92 LIE92: fighter `j` (finisher victim / thrown / fallen) goes to Down from its current clip frame: picks the retail down
    /// clip that matches the frame (face up -> fl_bk_down, face down -> fl_fr_down; was always on the back) and moves/turns the body
    /// so the down clip's pelvis + body axis land where the frame's are (was a ~1 m pop + flip, 11921 a_109 -> a_110). The frozen
    /// fade pose gets the inverse correction (fix92). False = no data (caller keeps the old hand-over).
    fn lie_down92(&mut self, j: usize) -> bool {
        if !melee92_on() { return false; }
        let Some(d) = self.data.as_ref() else { return false };
        let f = &self.fighters[j];
        let (c, t) = (f.clip, f.t.min(self.clip_dur(f.clip)));
        let (Some(e), Some(bk), Some(fr)) = (lie_at92(d, c, t), lie_at92(d, C_DOWN_BK, 0.), lie_at92(d, C_DOWN_FR, 0.)) else { return false };
        let up = e.n.y * bk.n.y > 0.;
        let s = if up { bk } else { fr };
        let h = |l: &Lie92| { let v = l.head - l.pel; v.x.atan2(v.z) };
        let (y0, p0) = (f.yaw, f.pos);
        let y1 = y0 - h(&e) + h(&s);
        let w = |y: f32, v: Vec3| Quat::from_rotation_y(y) * mx67(Vec3::new(v.x, 0., v.z));
        let p1 = p0 + w(y0, e.pel) - w(y1, s.pel);
        let tr = mx67(Quat::from_rotation_y(-y1) * Vec3::new(p0.x - p1.x, 0., p0.z - p1.z));
        let f = &mut self.fighters[j];
        f.on_back = up; f.act = Act::Down; f.down_t = 0.;
        f.fade_from = Some((c, t)); f.fade = 1.0; f.fix92 = Some((y1 - y0, tr));
        f.clip = if up { C_DOWN_BK } else { C_DOWN_FR }; f.t = 0.;
        f.pos = Vec3::new(p1.x, p0.y, p1.z); f.yaw = y1; f.last92 = f.pos; f.lasty92 = f.yaw; f.rm73 = 0.;
        log::info!("melee92: LIE92 {} {} t {:.2} -> {} (moved {:.2} m, turned {:.0} deg)", f.name, CLIP_NAMES[c], t, CLIP_NAMES[f.clip], p1.distance(p0), (y1 - y0).to_degrees());
        true
    }
    /// melee92 SEP92: the player never ends up inside a standing fighter (lunge momentum + root motion carried him through the
    /// victim, 11921 a_124..a_131: centres 0.21 m apart). Push-out goes to the walker through root73_player (sr2_map take_root73).
    fn sep92(&mut self, p: usize) {
        let f = &self.fighters[p];
        if f.dead || f.downed() || matches!(f.act, Act::Grab { .. } | Act::Held) { return; }
        if let Act::Attack { mv, .. } = f.act && self.data.as_ref().is_some_and(|d| d.moves[mv].synched) { return; }
        let (pp, pn) = (f.pos, f.name.clone());
        let mut push = Vec3::ZERO;
        for (j, b) in self.fighters.iter().enumerate() {
            if j == p || b.dead || b.downed() || matches!(b.act, Act::Grab { .. }) || b.partner.as_deref() == Some(pn.as_str()) { continue; }
            if (b.pos.y - pp.y).abs() > 1.5 { continue; }
            let rel = Vec3::new(pp.x - b.pos.x, 0., pp.z - b.pos.z);
            let dist = rel.length();
            if dist < PSEP92 && dist > 1e-3 { push += rel / dist * (PSEP92 - dist); }
        }
        if push.length_squared() > 1e-8 { self.root73_player += push; }
    }
    fn free_victim77(&mut self) {
        for j in 0..self.fighters.len() {
            let f = &self.fighters[j];
            if f.act != Act::Victim || f.dead { continue; }
            let busy = f.last_attacker.as_deref().and_then(|n| self.idx(n)).is_some_and(|a| self.in_finisher75(a));
            let dur = self.clip_dur(f.clip);
            if busy || f.t < VICT_T77.min(dur * 0.9) { continue; }
            if melee92_on() && f.t < dur * 0.9 && self.data.as_ref().and_then(|d| lie_at92(d, f.clip, f.t)).is_some_and(|l| l.pel.y > LIE_PELVIS92) { continue; } // melee92: still in the air / on the way down
            if self.lie_down92(j) { log::info!("melee77: VICT77 {} victim -> Down (melee92 matched)", self.fighters[j].name); continue; } // melee92 LIE92
            let f = &mut self.fighters[j];
            log::info!("melee77: VICT77 {} victim -> Down at t {:.2}/{:.2}", f.name, f.t, dur);
            f.on_back = true; f.act = Act::Down; f.down_t = 0.; f.fade_from = Some((f.clip, f.t)); f.fade = 1.0; f.clip = C_DOWN_BK; f.t = 0.;
        }
    }
    /// melee77 DOWN77: lying enemy within DOWN_R77 m on any side (no cone), only when nobody stands within reach.
    fn down_any77(&self, i: usize) -> Option<usize> {
        if !down77_on() || !self.fighters[i].player { return None; }
        if self.standing_target63(i).is_some_and(|j| self.fighters[j].pos.distance(self.fighters[i].pos) <= 2.2) { return None; }
        self.prone_target63(i).or_else(|| self.near63(i, DOWN_R77, 360., |f| f.prone() && !f.dead))
    }
    fn prone_target63(&self, i: usize) -> Option<usize> { if combat69_on() { return self.near63(i, PRONE_REACH69, 160., |f| f.prone() && !f.dead); } self.near63(i, 1.8, 120., |f| f.prone() && !f.dead) }
    /// look69 COMBAT69: one ranking over standing + lying enemies -> (target, lying)
    fn best69(&self, i: usize) -> Option<(usize, bool)> {
        let st = self.standing_target63(i);
        let pr = self.prone_target63(i);
        match (st, pr) {
            (Some(s), Some(q)) => {
                // re-score both with the same rule (near63 score) by asking for the best of the two
                let a = &self.fighters[i];
                let aim = if self.aim69.length_squared() > 0.5 { self.aim69 } else { a.fwd() };
                let sc = |j: usize| { let b = &self.fighters[j]; let to = Vec3::new(b.pos.x - a.pos.x, 0., b.pos.z - a.pos.z); let d = to.length(); d + (1. - if d > 1e-3 { to.dot(aim) / d } else { 1. }) * 4.0 };
                if sc(q) < sc(s) { Some((q, true)) } else { Some((s, false)) }
            }
            (Some(s), None) => Some((s, false)),
            (None, Some(q)) => Some((q, true)),
            _ => None,
        }
    }
    fn near63(&self, i: usize, reach: f32, cone_deg: f32, ok: impl Fn(&Fighter) -> bool) -> Option<usize> {
        let a = &self.fighters[i];
        let mut best: Option<(f32, usize)> = None;
        for (j, b) in self.fighters.iter().enumerate() {
            if j == i || b.dead || b.player || !ok(b) { continue; }
            if matches!(&b.order, Order::Follow(t) if t == &a.name) { continue; } // allies following the player (Carlos)
            if fight65_on() && a.player && b.friend { continue; } // fight65: party members (Carlos after follower_make_independent)
            let to = Vec3::new(b.pos.x - a.pos.x, 0., b.pos.z - a.pos.z);
            let d = to.length();
            if d > reach || (b.pos.y - a.pos.y).abs() > 1.5 { continue; }
            let c69 = combat69_on() && a.player; // look69: aim along the move input, strong angle weight, soft lock
            let aim = if c69 && self.aim69.length_squared() > 0.5 { self.aim69 } else { a.fwd() };
            let cos = if d > 1e-3 { to.dot(aim) / d } else { 1. };
            if cos < (cone_deg * 0.5).to_radians().cos() && d > 1.0 { continue; }
            // score: distance, plus a penalty for being off-centre
            let mut score = d + (1. - cos) * if c69 { 4.0 } else { 1.5 };
            if c69 && a.lock.as_deref() == Some(b.name.as_str()) && a.stance > 0. && tw70("melee_soft_lock", 1.0) >= 0.5 { score -= 0.5; } // combat70: soft lock tweak
            if best.is_none_or(|(s, _)| score < s) { best = Some((score, j)); }
        }
        best.map(|b| b.1)
    }
    /// Impact: the locked target if it is within reach in front (1.75 m, 160 deg).
    fn lock_hit63(&self, i: usize, prone: bool) -> Option<usize> {
        if !on63() || !self.fighters[i].player { return None; }
        let j = self.idx(self.fighters[i].lock.as_deref()?)?;
        let (a, b) = (&self.fighters[i], &self.fighters[j]);
        if b.dead && !prone { return None; }
        let to = Vec3::new(b.pos.x - a.pos.x, 0., b.pos.z - a.pos.z);
        let d = to.length();
        (d <= 1.75 && (d < 0.3 || to.dot(a.fwd()) / d > 80f32.to_radians().cos())).then_some(j)
    }
    /// Attack wind-up: turn toward the lock target and lunge into range (player moves via sr2_map walk direction).
    fn lunge63(&mut self, dt: f32) {
        self.lunge = None;
        let Some(p) = self.idx(PLAYER) else { return };
        if grab67_on() && self.fighters[p].act == (Act::Grab { phase: 0 }) && self.fighters[p].t < REACH_T67 && let Some((from, _)) = self.from67 {
            // fight67: step in toward a victim grabbed at the edge of the reach (meets the pull-in halfway)
            let to = Vec3::new(from.x - self.fighters[p].pos.x, 0., from.z - self.fighters[p].pos.z);
            let d = to.length();
            if d > 1.1 { self.lunge = Some(to / d); }
            return;
        }
        if tw70("melee_soft_lock", 1.0) < 0.5 { return; } // combat70: soft lock off = no lunge / turn to the lock
        let Act::Attack { hit: false, mv, .. } = self.fighters[p].act else { return };
        if sync73_on() && self.data.as_ref().is_some_and(|d| d.moves[mv].synched) { return; } // melee75: SYNC73 finisher - victim already at the retail offset, the clips' root motion moves both (lunge walked the player into the victim: 9102 0.28 m apart)
        let imp = self.data.as_ref().map_or(0.3, |d| d.moves[mv].imp.0);
        let Some(j) = self.fighters[p].lock.as_deref().and_then(|n| self.idx(n)) else { return };
        let to = Vec3::new(self.fighters[j].pos.x - self.fighters[p].pos.x, 0., self.fighters[j].pos.z - self.fighters[p].pos.z);
        let d = to.length();
        if d < 1e-3 { return; }
        let f = &mut self.fighters[p];
        f.yaw += wrap(to.x.atan2(to.z) - f.yaw) * (1. - (-14. * dt).exp());
        let stop = if self.fighters[j].prone() { 0.7 } else { LUNGE_STOP63 };
        if d > stop && d < tw70("melee_lock_range", LOCK_REACH63) + 0.4 && self.fighters[p].t < imp { self.lunge = Some(to / d); }
    }
    /// Player input with a press buffer: early presses are kept BUFFER63 s and fire as soon as the move allows.
    fn player63(&mut self, p: usize, dt: f32) {
        self.input.buf_p = (self.input.buf_p - dt).max(0.);
        self.input.buf_s = (self.input.buf_s - dt).max(0.);
        if std::mem::take(&mut self.input.primary) { self.input.buf_p = BUFFER63; }
        if std::mem::take(&mut self.input.secondary) { self.input.buf_s = BUFFER63; }
        let mut grab = std::mem::take(&mut self.input.grab);
        if grab66_on() { // fight66: buffered like the attack presses
            self.input.buf_g = if grab { BUFFER63 } else { (self.input.buf_g - dt).max(0.) };
            grab = self.input.buf_g > 0.;
        }
        let release = std::mem::take(&mut self.input.release); // fight66
        let f66 = fight66_on();
        if self.input.lmb { self.input.t_lmb += dt; }
        if self.input.rmb { self.input.t_rmb += dt; }
        // fight66: LMB + RMB held together = block (retail); the punch the first press started is cancelled early
        let block = self.input.block || (f66 && self.input.lmb && self.input.rmb);
        if f66 && block {
            self.input.buf_p = 0.; self.input.buf_s = 0.; self.input.chg_p = true; self.input.chg_s = true;
            let f = &self.fighters[p];
            if !f.dead && matches!(f.act, Act::Attack { hit: false, .. }) && f.t < BLOCK_CANCEL66.max(0.25) { self.fighters[p].start(Act::Block, C_BLOCK); log::info!("fight66: block (LMB+RMB)"); }
        }
        let (bp, bs) = (self.input.buf_p > 0., self.input.buf_s > 0.);
        let f = &self.fighters[p];
        if f.dead { return; }
        let mut act = f.act;
        // fight66: a press after FLINCH_CANCEL66 s of a light flinch cancels it (2 guards chain-flinched the player:
        // job 7744 the player never landed a punch; GUESSED - retail player flinch rules not found)
        if f66 && act == Act::Flinch && (f.clip != C_GRAB_FAIL || (grab67_on() && f.t >= WHIFF_CANCEL67)) && f.t >= FLINCH_CANCEL66 && (bp || bs || grab || block || self.input.lmb || self.input.rmb) {
            act = Act::None; self.fighters[p].act = Act::None; log::info!("fight66: flinch cancelled by input");
        }
        // fight66: press and hold = charged power attack (punch3R / punch3L, always knock down)
        if f66 && !block && !matches!(act, Act::Grab { .. }) {
            // (the charge waits while the player flinches; fires once he can act again, button still held)
            let chg = if self.input.lmb && !self.input.chg_p && self.input.t_lmb >= CHARGE66 { Some((true, "punch3R")) }
                else if self.input.rmb && !self.input.chg_s && self.input.t_rmb >= CHARGE66 { Some((false, "punch3L")) } else { None };
            if let Some((prim, n)) = chg && let Some(q) = self.move_idx(n) && matches!(act, Act::None | Act::Block | Act::Attack { .. }) {
                if prim { self.input.chg_p = true; } else { self.input.chg_s = true; }
                self.input.buf_p = 0.; self.input.buf_s = 0.;
                if let Act::Attack { mv, hit, .. } = act { self.fighters[p].act = Act::Attack { mv, hit, queued: Some(q) }; log::info!("fight66: charged {n} queued"); }
                else { self.begin_attack(p, q); log::info!("fight66: charged {n}"); }
                return;
            }
        }
        match act {
            Act::None | Act::Block => {
                if grab { self.input.buf_g = 0.; self.try_grab63(p); return; }
                if bp || bs {
                    self.input.buf_p = 0.; self.input.buf_s = 0.;
                    if combat69_on() && (matches!(self.best69(p), Some((_, true))) || self.down_any77(p).is_some()) { // melee77 DOWN77: + lying enemy behind
                        // look69: downed attack on the enemy the player aims at (retail prone moves)
                        let n = if bp { "prone_stomp_med" } else { "prone_kick_med" };
                        if let Some(mv) = self.move_idx(n).or_else(|| self.move_idx("prone_stomp_med")) { log::info!("look69: downed attack {n}"); self.begin_attack(p, mv); return; }
                    }
                    let stomp = bp && self.standing_target63(p).is_none_or(|j| self.fighters[j].pos.distance(self.fighters[p].pos) > 2.2) && self.prone_target63(p).is_some();
                    let first = if stomp && self.move_idx("prone_stomp_med").is_some() { "prone_stomp_med" } else if bp { "punch1R" } else if f66 { "punch1L" } else { "kick1" }; // fight66: secondary = left punch (retail)
                    if let Some(mv) = self.move_idx(first) { self.begin_attack(p, mv); }
                } else if block && act == Act::None {
                    self.fighters[p].start(Act::Block, C_BLOCK);
                } else if !block && act == Act::Block {
                    self.fighters[p].end();
                }
            }
            Act::Grab { phase: 0 } if grab67_on() => { self.input.buf_g = 0.; } // fight67: mashing during the grab-in is not a throw later
            Act::Attack { mv, hit: true, .. } if grab && grab67_on() && self.data.as_ref().is_some_and(|d| self.fighters[p].t >= d.moves[mv].imp.1) => {
                // fight67: grab out of a punch's recovery (after its impact window; GUESSED, retail cancel rule not found)
                self.input.buf_g = 0.; self.input.buf_p = 0.; self.input.buf_s = 0.;
                log::info!("fight67: grab cancels the punch recovery");
                self.try_grab63(p);
            }
            Act::Attack { mv, hit, queued: None } if bp || bs => {
                let m = &self.data.as_ref().unwrap().moves[mv];
                if self.fighters[p].t >= m.window * 0.5 {
                    let list = if bp { m.next_p.clone() } else { m.next_s.clone() };
                    self.input.buf_p = 0.; self.input.buf_s = 0.;
                    if !list.is_empty() {
                        let mut k = (self.fighters[p].rand() * list.len() as f32) as usize % list.len();
                        if let Ok(q) = std::env::var("STILWATER_QA_FIN77") { // melee77 QA: force the finisher (cycles a comma list) to see every finisher camera
                            let qs: Vec<&str> = q.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()).collect();
                            let n = QA_FIN77.with(|c| { let v = c.get(); c.set(v + 1); v });
                            if !qs.is_empty() && let Some(kk) = list.iter().position(|x| x.eq_ignore_ascii_case(qs[n % qs.len()])) { k = kk; } else { QA_FIN77.with(|c| c.set(n)); }
                        }
                        if let Some(q) = self.move_idx(&list[k]) { self.fighters[p].act = Act::Attack { mv, hit, queued: Some(q) }; log::info!("combat63: combo queued {} at t {:.2}", list[k], self.fighters[p].t); }
                    }
                }
            }
            Act::Grab { phase: 1 } => {
                // holding a hostage: F = throw, LMB = neck snap, Q / middle mouse = let go (GUESSED PC binding)
                // fight66 GRAB66: retail PC = Ctrl throw, RMB (ATTACK_SECONDARY) execute, Q let go (GUESSED)
                let g66 = grab66_on();
                let next = if grab { Some((2, C_TOSS_A, C_TOSS_B)) } else if (g66 && bs) || (!g66 && bp) { Some((3, C_SNAP_A, C_SNAP_B)) } else if (g66 && release) || (!g66 && bs) { Some((4, C_REL_A, C_REL_B)) } else { None };
                if let Some((ph, ca, cb)) = next {
                    self.input.buf_p = 0.; self.input.buf_s = 0.; self.input.buf_g = 0.;
                    let v = self.fighters[p].partner.clone().and_then(|n| self.idx(&n));
                    if grab67_on() && ph != 3 && let Some(v) = v { self.start_throw67(p, v, if ph == 2 { THR_TOSS67 } else { THR_REL67 }); log::info!("fight67: {}", if ph == 2 { "toss the hostage" } else { "let the hostage go" }); } // fight67
                    else { self.grab_phase63(p, ph, ca, cb); }
                }
            }
            _ => {}
        }
    }
    fn grab_phase63(&mut self, g: usize, phase: u8, ca: usize, cb: usize) {
        let f = &mut self.fighters[g];
        f.act = Act::Grab { phase }; f.clip = ca; f.t = 0.;
        let pn = f.partner.clone();
        if let Some(v) = pn.and_then(|n| self.idx(&n)) { let h = &mut self.fighters[v]; h.clip = cb; h.t = 0.; h.fade = 0.; h.fade_from = None; }
        log::info!("combat63: {} grab phase {phase} ({})", self.fighters[g].name, CLIP_NAMES[ca]);
    }
    /// F: grab the enemy in front (1.5 m) into a human shield; nothing there = whiff clip.
    fn try_grab63(&mut self, p: usize) {
        if grab67_on() { self.try_grab67(p); return; } // fight67
        // fight66: a buffered Ctrl press may already be released (tap) when the grab starts -> quick throw
        self.quick66 = grab66_on() && std::mem::take(&mut self.ctrl_press66) && !CDOWN66.with(|c| c.get()) && self.ctrl_t66 < GRAB_TAP66;
        let cone = if grab66_on() { 160. } else { 120. }; // fight66: wider grab cone (GUESSED; retail grab dist 1.25 m kept at our 1.5)
        let v = self.near63(p, 1.5, cone, |f| !f.downed() && f.act != Act::Block);
        match v {
            Some(v) => {
                let vn = self.fighters[v].name.clone();
                let pn = self.fighters[p].name.clone();
                let to = self.fighters[v].pos - self.fighters[p].pos;
                let f = &mut self.fighters[p];
                if to.length_squared() > 1e-4 { f.yaw = to.x.atan2(to.z); }
                f.start(Act::Grab { phase: 0 }, C_GRAB_A); f.partner = Some(vn.clone()); f.stance = 6.0;
                let h = &mut self.fighters[v];
                h.start(Act::Held, C_GRAB_B); h.partner = Some(pn); h.push = Vec3::ZERO; h.last_attacker = Some(PLAYER.into());
                log::info!("combat63: GRAB {vn} (dist {:.2})", Vec3::new(to.x, 0., to.z).length());
            }
            None => { self.fighters[p].start(Act::Flinch, C_GRAB_FAIL); log::info!("combat63: grab whiffed (nobody in reach)"); }
        }
    }
    fn grab_tick63(&mut self, g: usize, phase: u8, t: f32, dur: f32) {
        if grab67_on() && self.fighters[g].player && phase != 3 { self.grab_tick67(g, phase, t, dur); return; } // fight67
        let pv = self.fighters[g].partner.clone().and_then(|n| self.idx(&n));
        let Some(v) = pv else { let f = &mut self.fighters[g]; f.partner = None; f.end(); return };
        match phase {
            0 if t >= dur && grab66_on() && self.fighters[g].player && std::mem::take(&mut self.quick66) => {
                // fight66: Ctrl tapped = quick throw (grab-in straight into the toss, GUESSED chain of the retail clips)
                log::info!("fight66: quick throw");
                self.grab_phase63(g, 2, C_TOSS_A, C_TOSS_B);
            }
            0 if t >= dur => {
                let f = &mut self.fighters[g]; f.act = Act::Grab { phase: 1 }; f.clip = C_HS_SD_A; f.t = 0.;
                let h = &mut self.fighters[v]; h.clip = C_HS_SD_B; h.t = 0.;
            }
            1 if t > HOLD_MAX63 || self.fighters[v].dead => self.grab_phase63(g, 4, C_REL_A, C_REL_B), // hostage struggles free (GUESSED 15 s)
            3 => {
                // neck snap kills at the clip middle (GUESSED), hostage slumps (last frame held)
                if t >= (if grab67_on() { 34.0 / 30.0 } else { dur * 0.5 }) && !self.fighters[v].dead { // fight67: GML1_HS_NckSnp_B 'ragdoll start' f34
                    let gn = self.fighters[g].name.clone();
                    let h = &mut self.fighters[v];
                    if !h.invuln {
                        h.hp = 0.; h.dead = true;
                        let n = h.name.clone();
                        self.events.push(Event::Damaged { name: n.clone(), amount: h.max_hp, by: Some(gn.clone()) });
                        self.events.push(Event::Died { name: n.clone(), killer: Some(gn) });
                        log::info!("combat63: neck snap kills {n}");
                    }
                }
                if t >= dur {
                    let h = &mut self.fighters[v];
                    h.partner = None;
                    if h.dead { h.act = Act::Fall { dead: true }; h.clip = C_SNAP_B; h.t = 99.; } else { h.end(); }
                    let f = &mut self.fighters[g]; f.partner = None; f.end();
                }
            }
            2 | 4 if t >= dur => { let f = &mut self.fighters[g]; f.partner = None; f.end(); }
            _ => {}
        }
    }
    /// fight67: retail grab (see grab67_on): reach/cone, front or from-behind clip pair, victim start kept for the pull-in.
    fn try_grab67(&mut self, p: usize) {
        self.quick66 = false;
        // front half out to GRAB_REACH67, any side within Grab_Min_Distance 1.25 m (job 7901: 4 whiffs at 1.0-1.4 m when the
        // body still faced the last throw direction - the QA/user turned the camera, not the body)
        // look69: knocked-down (alive, lying / getting up) enemies are picked up (retail MG_Pkup pairs) when nobody stands in reach
        let pick = |f: &Fighter| pickup69_on() && !f.dead && matches!(f.act, Act::Down | Act::GetUp | Act::Fall { dead: false });
        let standing = self.near63(p, GRAB_REACH67, GRAB_CONE67, |f| !f.downed()).or_else(|| self.near63(p, 1.25, 360., |f| !f.downed()));
        let picked = if standing.is_none() { self.near63(p, GRAB_REACH67 + 0.3, GRAB_CONE67, pick).or_else(|| self.near63(p, 1.25, 360., pick)) } else { None };
        self.pick69 = None;
        if let Some(v) = picked { self.try_pickup69(p, v); return; }
        let Some(v) = standing else {
            self.fighters[p].start(Act::Flinch, C_GRAB_FAIL);
            log::info!("fight67: grab whiffed (nobody within {GRAB_REACH67:.2} m / {GRAB_CONE67} deg)");
            return;
        };
        let vn = self.fighters[v].name.clone();
        let pn = self.fighters[p].name.clone();
        let to = self.fighters[v].pos - self.fighters[p].pos;
        let d = Vec3::new(to.x, 0., to.z).length();
        if d > 1e-3 { self.fighters[p].yaw = to.x.atan2(to.z); }
        let gy = self.fighters[p].yaw;
        // victim facing away from the grabber (within 90 deg of his facing) = retail MG_Grab_Unarmd_Away
        let away = wrap(self.fighters[v].yaw - gy).abs() < std::f32::consts::FRAC_PI_2;
        let (ca, cb) = if away { (C_GRAB_AWAY_A, C_GRAB_AWAY_B) } else { (C_GRAB_A, C_GRAB_B) };
        self.away67 = away;
        self.from67 = Some((self.fighters[v].pos, self.fighters[v].yaw));
        self.fly67 = None;
        let prev = format!("{:?}", self.fighters[v].act);
        let f = &mut self.fighters[p];
        f.start(Act::Grab { phase: 0 }, ca); f.partner = Some(vn.clone()); f.stance = 6.0;
        let h = &mut self.fighters[v];
        h.start(Act::Held, cb); h.partner = Some(pn); h.push = Vec3::ZERO; h.last_attacker = Some(PLAYER.into());
        crate::sr2_audio67::grab67(self.fighters[v].pos); // audio67
        log::info!("fight67: GRAB {vn} (dist {d:.2}, {}, victim was {prev}, key held {})", if away { "from behind" } else { "front" }, self.key67);
    }
    /// look69: pick a downed enemy up into the human shield (retail GML1_MG_Pkup_FceUp/FceDwn pair, Grab_Offsets Ragdoll_Grab_*).
    fn try_pickup69(&mut self, p: usize, v: usize) {
        let up = self.fighters[v].on_back;
        let vn = self.fighters[v].name.clone();
        let pn = self.fighters[p].name.clone();
        let to = self.fighters[v].pos - self.fighters[p].pos;
        let d = Vec3::new(to.x, 0., to.z).length();
        if d > 1e-3 { self.fighters[p].yaw = to.x.atan2(to.z); }
        let (ca, cb) = if up { (C_PKUP_UP_A, C_PKUP_UP_B) } else { (C_PKUP_DN_A, C_PKUP_DN_B) };
        self.pick69 = Some(up);
        self.away67 = false;
        self.from67 = Some((self.fighters[v].pos, self.fighters[v].yaw));
        self.fly67 = None;
        let prev = format!("{:?}", self.fighters[v].act);
        let f = &mut self.fighters[p];
        f.start(Act::Grab { phase: 0 }, ca); f.partner = Some(vn.clone()); f.stance = 6.0;
        let h = &mut self.fighters[v];
        h.start(Act::Held, cb); h.partner = Some(pn); h.push = Vec3::ZERO; h.last_attacker = Some(PLAYER.into()); h.down_t = 0.;
        crate::sr2_audio67::grab67(self.fighters[v].pos); // audio67
        log::info!("look69: PICK UP {vn} (dist {d:.2}, {}, victim was {prev})", if up { "face up" } else { "face down" });
    }
    /// fight67: Ctrl tap + direction -> retail MG_Thrw pair (character's left = rig -X).
    fn throw_dir67(&self, g: usize) -> Throw67 {
        let gy = self.fighters[g].yaw;
        let fw = Vec3::new(gy.sin(), 0., gy.cos());
        let left = Quat::from_rotation_y(gy) * mx67(Vec3::new(-1., 0., 0.));
        let m = self.move67;
        let (f, l) = (m.dot(fw), m.dot(left));
        let dir = if m.length_squared() < 0.01 || f >= l.abs() { 0 } else if -f >= l.abs() { 1 } else if l > 0. { 2 } else { 3 };
        match (self.away67, dir) {
            (false, 0) => THR_FRN67, (false, 1) => THR_BCK67, (false, 2) => THR_LFT67, (false, _) => THR_RGT67,
            (true, 0) => THR_FRN_AWY67, (true, 1) => THR_BCK_AWY67, (true, 2) => THR_LFT_AWY67, (true, _) => THR_RGT_AWY67,
        }
    }
    /// fight67: start a throw / toss / release pair; the victim flies by the clip root motion (Held tick).
    fn start_throw67(&mut self, g: usize, v: usize, th: Throw67) {
        if th.a != C_REL_A { crate::sr2_audio67::throw67(self.fighters[v].pos); } // audio67
        let (og, ogt, ov, ovt) = (self.fighters[g].clip, self.fighters[g].t, self.fighters[v].clip, self.fighters[v].t);
        self.grab_phase63(g, if th.a == C_REL_A { 4 } else { 2 }, th.a, th.b);
        { let f = &mut self.fighters[g]; f.fade_from = Some((og, ogt)); f.fade = 1.0; }
        let h = &mut self.fighters[v];
        h.fade_from = Some((ov, ovt)); h.fade = 1.0;
        self.fly67 = Some(Fly67 { victim: h.name.clone(), th, from: h.pos, yaw: h.yaw, cap: None });
    }
    fn grab_tick67(&mut self, g: usize, phase: u8, t: f32, dur: f32) {
        let pv = self.fighters[g].partner.clone().and_then(|n| self.idx(&n));
        let Some(v) = pv else { let f = &mut self.fighters[g]; f.partner = None; f.end(); return };
        match phase {
            0 => {
                let cutoff = if self.away67 { CUTOFF_AWAY67 } else { CUTOFF67 };
                if t <= cutoff && !self.key67 && self.pick69.is_none() { // look69: pickup has no 'grab throw cutoff' trigger
                    let th = self.throw_dir67(g);
                    log::info!("fight67: quick throw {} at {t:.2} s (grab key released before the cutoff {cutoff:.2} s)", CLIP_NAMES[th.a]);
                    self.start_throw67(g, v, th);
                } else if t >= dur {
                    let f = &mut self.fighters[g]; f.act = Act::Grab { phase: 1 }; f.clip = C_HS_SD_A; f.t = 0.;
                    let h = &mut self.fighters[v]; h.clip = C_HS_SD_B; h.t = 0.;
                    self.input.buf_g = 0.;
                    self.pick69 = None; // look69
                    log::info!("fight67: human shield on {}", self.fighters[v].name);
                }
            }
            1 if t > HOLD_MAX63 || self.fighters[v].dead => { log::info!("fight67: hostage breaks free"); self.start_throw67(g, v, THR_REL67) } // GUESSED 15 s
            2 | 4 => {
                let free = self.fly67.as_ref().map_or(dur, |f| f.th.free / 30.);
                if t >= free.min(dur) { let f = &mut self.fighters[g]; f.partner = None; f.end(); }
            }
            _ => {}
        }
    }
    /// fight67: thrown / released victim: header root motion from the throw start (linear to 'thrown end', GUESSED curve),
    /// capped at the first wall; lands on the ground at the clip end (retail melee.xtbl throw NPCDamage 0).
    fn fly_tick67(&mut self, i: usize, t: f32, dur: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        let Some(mut fl) = self.fly67.clone() else { return };
        let total = Quat::from_rotation_y(fl.yaw) * mx67(fl.th.rm);
        let len = total.length();
        if fl.cap.is_none() {
            let dir = total.normalize_or_zero();
            // look69: wall test at chest height 1.1 m (was 0.6 = knee/counter height: job 7902 throws in the ward stopped
            // at 0.00 / 0.42 m against low counters/beds; a thrown body flies over them - GUESSED, retail = ragdoll)
            let hgt = if pickup69_on() { 1.1 } else { 0.6 };
            let cap = phys.and_then(|ph| ph.raycast_static(fl.from + Vec3::Y * hgt, dir, len + 0.4)).map_or(len, |h| (h.distance - 0.4).max(0.));
            fl.cap = Some(cap);
            log::info!("fight67: {} flies {:.2} m of {:.2} ({})", fl.victim, cap, len, CLIP_NAMES[fl.th.b]);
            self.fly67 = Some(fl.clone());
        }
        let end = (fl.th.end / 30.).min(dur).max(0.05);
        let k = (t / end).min(1.);
        let frac = if len > 1e-3 { (fl.cap.unwrap_or(len) / len).min(1.) } else { 1. };
        let f = &mut self.fighters[i];
        f.pos = fl.from + total * (k * frac);
        f.yaw = fl.yaw - fl.th.rot.to_radians() * k;
        if t >= dur {
            self.fly67 = None;
            if pickup69_on() && let Some(h) = phys.and_then(|ph| ph.raycast_static(f.pos + Vec3::Y * 0.45, Vec3::NEG_Y, 3.0)) { f.pos.y = h.point.y; } // look69: land on the floor (step 0.45; +1.0 put the doctor on a counter top 1.6 m up = ungrabbable, job 8221)
            let by = f.partner.take();
            if fl.th.a == C_REL_A {
                f.end();
                if !f.ignore_ai && f.combat && let Some(b) = by { f.order = Order::Attack(b); }
                log::info!("fight67: {} released", f.name);
            } else {
                f.on_back = true; // GUESSED (last frame of the thrown clips not classified)
                f.t = dur;
                if !self.lie_down92(i) { let f = &mut self.fighters[i]; f.act = Act::Down; f.down_t = 0.; f.fade_from = Some((f.clip, dur)); f.fade = 1.0; f.clip = C_DOWN_BK; f.t = 0.; } // melee92 LIE92: face up/down from the landing frame
                let f = &mut self.fighters[i];
                log::info!("fight67: {} thrown, lands at ({:.1} {:.1} {:.1}) {:.2} m from the start", f.name, f.pos.x, f.pos.y, f.pos.z, f.pos.distance(fl.from));
            }
        }
    }
    /// Hostage follows the grabber: in front of him, same facing (pair clips are root-centred; HOLD_DIST63 GUESSED).
    fn place_hostages63(&mut self, dt: f32) {
        for g in 0..self.fighters.len() {
            let Act::Grab { phase } = self.fighters[g].act else { continue };
            let Some(v) = self.fighters[g].partner.clone().and_then(|n| self.idx(&n)) else { continue };
            if self.fighters[v].act != Act::Held { continue; }
            let (gp, gy) = (self.fighters[g].pos, self.fighters[g].yaw);
            if grab67_on() && self.fighters[g].player {
                // fight67: retail Grab_Offsets - Melee_Grab facing the grabber, spun (+180, MG_Grab_B header) into HS_Stand
                // (u curve = sr2_40 hand-neck fit, grab36 entry_place40); from behind: Melee_Grab_Away -> HS_Stand
                let rot = Quat::from_rotation_y(gy);
                let (tg, cg) = (self.fighters[g].t, self.fighters[g].clip);
                let snap_t = self.fighters[v].t;
                let (spot, yaw) = match phase {
                    0 if self.pick69.is_some() => {
                        let up = self.pick69.unwrap_or(true);
                        // look69: pickup - from the Ragdoll_Grab spot to HS_Stand over the clip (face up: facing the grabber, turning)
                        let k = smooth67(tg / self.clip_dur(cg).max(0.05));
                        let start = if up { RAGDOLL_UP69 } else { RAGDOLL_DN69 };
                        let turn = if up { std::f32::consts::PI * (1. - k) } else { 0. };
                        (gp + rot * mx67(start.lerp(HS_STAND67, k)), gy + turn)
                    }
                    0 => {
                        let k = tg / self.clip_dur(cg).max(0.05);
                        if self.away67 { (gp + rot * mx67(MELEE_AWAY67.lerp(HS_STAND67, smooth67(k))), gy) }
                        else { let u = smooth67((k - 0.15) / 0.175); (gp + rot * mx67(MELEE_GRAB67.lerp(HS_STAND67, u)), gy + std::f32::consts::PI * (1. - u)) }
                    }
                    1 => (gp + rot * mx67(HS_STAND67), gy),
                    3 => (gp + rot * mx67(HS_STAND67 + Vec3::Z * 0.525 * (snap_t / self.clip_dur(C_SNAP_B).max(0.05)).min(1.)), gy), // NckSnp_B header rm z 0.525
                    _ => continue, // 2 / 4: flight in the Held tick
                };
                let from = self.from67;
                let reach_t = if self.pick69.is_some() { PKUP_T69 } else { REACH_T67 }; // look69
                let h = &mut self.fighters[v];
                if phase == 0 && tg < reach_t && let Some((fp, fy)) = from {
                    let a = smooth67(tg / reach_t);
                    h.pos = fp.lerp(spot, a); h.yaw = lerp_angle67(fy, yaw, a);
                } else { h.pos = spot; h.yaw = yaw; }
                continue;
            }
            let fw = Vec3::new(gy.sin(), 0., gy.cos());
            let h = &mut self.fighters[v];
            h.yaw = gy;
            if phase == 2 && h.clip == C_TOSS_B {
                // thrown: flight is in the Held tick (continues after the grabber's shorter clip ends)
            } else {
                let spot = Vec3::new(gp.x + fw.x * HOLD_DIST63, gp.y, gp.z + fw.z * HOLD_DIST63);
                let k = if phase == 0 { 1. - (-12. * dt).exp() } else { 1. };
                h.pos = h.pos.lerp(spot, k);
            }
        }
        self.holding = self.idx(PLAYER).is_some_and(|p| self.fighters[p].act == Act::Grab { phase: 1 });
    }

    /// fix64: ASSIST64 - nearest living, standing NPC attacking the player within ASSIST_R64 of follower `i`.
    fn assist_target64(&self, i: usize) -> Option<String> {
        let me = self.fighters[i].pos;
        self.fighters.iter().enumerate()
            .filter(|(j, e)| *j != i && !e.player && !e.dead && (!fight65_on() || (!e.ignore_ai && e.combat)) && matches!(&e.order, Order::Attack(t) if t == PLAYER) && e.pos.distance(me) < ASSIST_R64)
            .min_by(|a, b| a.1.pos.distance(me).total_cmp(&b.1.pos.distance(me)))
            .map(|(_, e)| e.name.clone())
    }

    /// fight65: retail NPC attack delay (gameplay_constants Melee_attack_speeds) by the number of NPCs fighting the same target.
    fn attack_delay65(&mut self, i: usize) -> f32 {
        let tgt = match &self.fighters[i].order { Order::Attack(t) => Some(t.clone()), _ => self.fighters[i].assist64.clone() };
        let n = tgt.map_or(1, |t| self.fighters.iter().filter(|e| !e.dead && !e.player && (matches!(&e.order, Order::Attack(x) if *x == t) || e.assist64.as_deref() == Some(t.as_str()))).count().max(1));
        let (lo, hi) = ATK_DELAY65[(n - 1).min(2)];
        lo + (hi - lo) * self.fighters[i].rand()
    }

    /// coord72 RING72: (rank of `i` among the NPCs fighting target `j` by distance, approach point for `i` at distance `r` from `j`).
    fn ring72(&self, i: usize, j: usize, r: f32) -> (usize, Vec3) {
        let pj = self.fighters[j].pos;
        let tname = self.fighters[j].name.clone();
        let mine = |e: &Fighter| !e.dead && !e.player && !e.downed() && matches!(&e.order, Order::Attack(t) if *t == tname);
        let di = self.fighters[i].pos.distance(pj);
        let others: Vec<(usize, f32)> = self.fighters.iter().enumerate().filter(|(k, e)| *k != i && *k != j && mine(e)).map(|(k, e)| (k, e.pos.distance(pj))).collect();
        let rank = others.iter().filter(|(k, d)| *d < di - 0.05 || ((*d - di).abs() <= 0.05 && *k < i)).count();
        let bear = |p: Vec3| (p.x - pj.x).atan2(p.z - pj.z);
        let mut a = bear(self.fighters[i].pos);
        // push my bearing away from the closer attackers' bearings (a few relaxation steps)
        for _ in 0..3 {
            let mut nudge = 0.;
            for (k, d) in &others {
                if *d > di + 0.05 { continue; }
                let da = wrap(a - bear(self.fighters[*k].pos));
                if da.abs() < RING_SPREAD72 { nudge += (RING_SPREAD72 - da.abs()) * if da >= 0. { 0.5 } else { -0.5 }; }
            }
            a += nudge;
        }
        (rank, pj + Vec3::new(a.sin(), 0., a.cos()) * r)
    }

    /// coord72 DOWN72: another fighter is already swinging a prone attack at fighter `j` (one at a time on a downed player).
    fn prone_busy72(&self, i: usize, j: usize) -> bool {
        let Some(d) = self.data.as_ref() else { return false };
        let pj = self.fighters[j].pos;
        self.fighters.iter().enumerate().any(|(k, e)| k != i && k != j && !e.dead && e.pos.distance(pj) < 2.6
            && matches!(e.act, Act::Attack { mv, .. } if d.moves.get(mv).is_some_and(|m| m.name.contains("prone"))))
    }

    fn ai(&mut self, i: usize, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
        let f = &self.fighters[i];
        if f.dead || f.ignore_ai || f.busy() { self.fighters[i].speed = 0.; return; }
        let target_pos = |w: &World, n: &str| w.idx(n).map(|j| (j, w.fighters[j].pos, w.fighters[j].dead));
        let mut want: Option<(Vec3, f32)> = None; // (point, speed)
        let mut face: Option<Vec3> = None;
        let mut flee = false;
        let (mut raw92, mut tp92): (bool, Option<Vec3>) = (false, None); // follow92: trail point (no nav71 re-plan) / catch-up warp
        // fix64: ASSIST64 - a follower of the player (Carlos in tss01) fights whoever is attacking the player
        // (nearest attacker within ASSIST_R64 of the follower) and goes back to following when none is left.
        let order = match f.order.clone() {
            Order::Follow(t) if assist64_on() && t == PLAYER && f.combat => match self.assist_target64(i) {
                Some(e) => {
                    if self.fighters[i].assist64.as_deref() != Some(e.as_str()) { log::info!("fix64 assist64: {} assists the player vs {e}", self.fighters[i].name); }
                    self.fighters[i].assist64 = Some(e.clone());
                    Order::Attack(e)
                }
                None => {
                    if let Some(e) = self.fighters[i].assist64.take() { log::info!("fix64 assist64: {} back to following (was vs {e})", self.fighters[i].name); }
                    Order::Follow(t)
                }
            },
            o => o,
        };
        let f = &self.fighters[i];
        match order {
            Order::Idle => {}
            Order::Guard { at, r } => { if f.pos.distance(at) > r.max(0.3) { want = Some((at, 1.3)); } }
            Order::MoveTo { at, speed } => {
                let d86 = Vec3::new(at.x - f.pos.x, 0., at.z - f.pos.z).length();
                let speed = if crate::sr2_police66::strafe86(&f.name) { speed.min((2.0 * DEC86 * d86).sqrt().max(0.6)) } else { speed }; // npc86c: brake into the firing spot (was 4.6 m/s -> 0 in one frame = legs still cycling after the stop)
                if d86 > 0.3 { want = Some((at, speed.max(0.5))); } else { self.fighters[i].order = Order::Idle; }
            }
            Order::Follow(t) => {
                if let Some((j92, p, _)) = target_pos(self, &t) {
                    if crate::sr2_follow92::on92() && self.fighters[j92].player { // follow92: retail-like homie follow (sr2_follow92.rs)
                        let r = crate::sr2_follow92::follow92(&f.name, f.pos, f.yaw, f.speed, p, phys, dt);
                        want = r.want; face = r.face; raw92 = r.raw; tp92 = r.tp;
                    } else {
                    if self.fighters[j92].player { crate::sr2_follow92::log92(&f.name, f.pos, f.speed, p, dt); } // follow92: A/B log only
                    let d = p.distance(f.pos);
                    if d > 2.5 { want = Some((p, if d > 6. { 4.5 } else { 1.6 })); }
                    }
                }
            }
            Order::Flee(t) => {
                if let Some((_, p, _)) = target_pos(self, &t) {
                    let away = Vec3::new(f.pos.x - p.x, 0., f.pos.z - p.z).normalize_or_zero();
                    if p.distance(f.pos) < 25. { want = Some((f.pos + away * 3., 5.0)); flee = true; }
                }
            }
            Order::Attack(t) => {
                match target_pos(self, &t) {
                    Some((j, p, dead)) if !dead && f.combat => {
                        let d = Vec3::new(p.x - f.pos.x, 0., p.z - f.pos.z).length();
                        face = Some(p);
                        self.fighters[i].stance = 3.0;
                        let stick70 = combat70_on() && self.fighters[i].weapon70.as_deref() == Some("nightstick"); // combat70
                        let tprone70 = stick70 && self.fighters[j].prone() && !self.fighters[j].dead
                            && !(down72_on() && self.fighters[j].player && (self.fighters[j].prone_hits72 >= PRONE_MAX72 || self.prone_busy72(i, j))); // coord72 DOWN72
                        // combat70: nightstick moving attack (retail MovingPrimary/Secondary) when running in from just outside AI_Range_Max (GUESSED trigger)
                        let fw75 = finwait75_on() && self.in_finisher75(j); // melee75 FINWAIT75
                        if fw75 && self.fighters[i].cooldown <= 0. && d <= NSTICK_AI_RANGE70 + 0.8 { self.fighters[i].cooldown = 0.25; log::info!("melee75: FINWAIT75 {} waits ({} in a finisher)", self.fighters[i].name, self.fighters[j].name); } // GUESSED short re-check
                        if !fw75 && stick70 && d > NSTICK_AI_RANGE70 && d < 2.3 && self.fighters[i].speed > 2.5 && self.fighters[i].cooldown <= 0. && !self.fighters[j].downed() {
                            let mv70 = if self.fighters[i].rand() < 0.5 { "nstick_move_a" } else { "nstick_move_b" };
                            if let Some(mv) = self.move_idx(mv70) { self.begin_attack(i, mv); self.fighters[i].speed = 0.; return; }
                        }
                        let reach72 = if stick70 { NSTICK_AI_RANGE70 } else { 1.05 };
                        let ring72 = ring72_on().then(|| self.ring72(i, j, (reach72 - 0.1).max(0.8))); // coord72 RING72
                        if let Some((rank, _)) = ring72 && rank >= RING_ACTIVE72 {
                            // coord72 RING72: wait on the outer ring (walk there, face the fight), step in when a slot frees up
                            let (_, wp) = self.ring72(i, j, RING_WAIT72);
                            if (d - RING_WAIT72).abs() > 0.6 { want = Some((wp, if d > 6. { 3.5 } else { 1.3 })); }
                        } else if d > reach72 { want = Some((ring72.filter(|_| d < 4.5).map_or(p, |(_, ap)| ap), if d > reach72 + 0.8 { 3.5 } else { 1.4 })); } // coord74: run until ~0.8 m outside reach, then the short walk-in (user s74: cops slowed to a walk 4 m out) // GUESSED approach speeds (coord72 RING72: own side of the target near it)
                        else if melee72_on() && self.fighters[i].cooldown <= 0. && !tprone70 && !self.fighters[j].downed() && self.swing_busy72(i, j) {} // melee72 TAKE TURNS: wait (facing the target)
                        else if stick70 && self.fighters[i].cooldown <= 0. && (tprone70 || !self.fighters[j].downed()) {
                            // combat70: retail nightstick StandingPrimary nstick_a / Hard_Primary nstick_b (50/50 GUESSED), ProneAttackPrimary on a downed target
                            let n70 = if tprone70 { "nstick_prone_attack" } else if self.fighters[i].rand() < 0.5 { "nstick_a" } else { "nstick_b" };
                            if let Some(mv) = self.move_idx(n70) {
                                self.begin_attack(i, mv);
                                if !fight65_on() { let r2 = self.fighters[i].rand(); self.fighters[i].cooldown = 1.0 + r2; }
                                return;
                            }
                        }
                        else if self.fighters[i].cooldown <= 0. && !self.fighters[j].downed() {
                            // GUESSED: attack interval 1.0-2.0 s, 35 % combo follow-up
                            let r = self.fighters[i].rand();
                            let first = if r < 0.4 { "punch1R" } else if r < 0.8 { "punch1L" } else { "kick1" };
                            if let Some(mv) = self.move_idx(first) {
                                self.begin_attack(i, mv);
                                if fight65_on() { return; } // fight65: combo decided at impact, delay set when the attack ends
                                if self.fighters[i].rand() < 0.35 && let Some(m) = self.data.as_ref().map(|d| d.moves[mv].clone()) && !m.next_p.is_empty() {
                                    // NPCs do not do synched finishers (GUESSED): follow-up = the punch2 of the chain
                                    let q = m.next_p.iter().find(|n| n.starts_with("punch")).and_then(|n| self.move_idx(n));
                                    if let Some(q) = q { self.fighters[i].act = Act::Attack { mv, hit: false, queued: Some(q) }; }
                                }
                                let r2 = self.fighters[i].rand();
                                self.fighters[i].cooldown = 1.0 + r2;
                                return;
                            }
                        } else if j < self.fighters.len() && self.fighters[j].player {
                            // GUESSED: 25 % chance to block a player attack that starts in front
                            let pa = self.fighters[j].act;
                            // fight65: ai_rank_attribs Block_Odds, only after React_after_hits hits in the current streak (GUESSED reading)
                            let odds = if fight65_on() { self.data.as_ref().map_or(0.25, |d| { let a = d.ai65[self.fighters[i].ai_rank.min(3)]; if self.fighters[i].streak >= a.react_hits && self.fighters[i].since_hit < STREAK_GAP65 { a.block_odds } else { 0. } }) } else { 0.25 };
                            if matches!(pa, Act::Attack { hit: false, .. }) && self.fighters[j].t - self.fighters[j].t0 < dt * 1.5 && self.fighters[i].rand() < odds {
                                self.fighters[i].start(Act::Block, C_BLOCK);
                                self.fighters[i].down_t = 0.;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(tp) = tp92 { let n92 = self.fighters[i].name.clone(); self.fighters[i].pos = tp; self.fighters[i].speed = 0.; crate::sr2_nav65::release72(&n92); } // follow92: catch-up warp (out of view)
        let f = &mut self.fighters[i];
        // block held by an NPC lasts 0.7 s (GUESSED)
        if f.act == Act::Block { f.down_t += dt; if f.down_t > 0.7 { f.end(); } f.speed = 0.; return; }
        f.fleeing = flee;
        match want {
            Some((p, s)) => {
                let p = if flee || raw92 /* follow92 */ { p } else { crate::sr2_nav65::steer71(&f.name, f.pos, crate::sr2_nav65::leash72(p, f.leash), s, phys, dt) }; // npc72: steer target inside the leash (clamped below anyway) // npc71: path corners around walls / through doorways, unstick
                let mut to = Vec3::new(p.x - f.pos.x, 0., p.z - f.pos.z);
                let d = to.length();
                to /= d.max(1e-4);
                let strafe86 = crate::sr2_police66::strafe86(&f.name); // npc86c
                let s = if strafe86 { s.min(f.speed.max(0.6) + ACC86 * dt) } else { s }; // npc86c: engaged gun cop accelerates into a move (was 0 -> 4.6 m/s in one frame = feet sliding at every start)
                let mut step = (s * dt).min(d);
                if turn75_on() && !flee && !strafe86 { // npc86c: engaged gun cops strafe / back off facing the player (loco73 clips) - TURN75 braked them to 0-17 %
                    // npc75 TURN75: turn toward the walk direction before stepping off (glide73 8 of 10 base-path samples in 9120: calm cops
                    // walked off sideways / backwards at full speed while the body still swung round at 10/s). GUESSED ramp.
                    let dy = wrap(to.x.atan2(to.z) - f.yaw).abs();
                    step *= ((dy.cos() + 0.2) / 1.2).clamp(0., 1.);
                }
                // static collision (knee-height ray, slide along the wall) + ground snap
                let probe = |from: Vec3, dir: Vec3, dist: f32| phys.and_then(|p| p.raycast_static(from + Vec3::Y * 0.5, dir, dist + 0.3)).map(|h| h.normal);
                let mut mv = to * step;
                if let Some(n) = probe(f.pos, to, step) {
                    let nh = Vec3::new(n.x, 0., n.z).normalize_or_zero();
                    let slide = mv - nh * mv.dot(nh);
                    mv = if slide.length() > 1e-4 && probe(f.pos, slide.normalize_or_zero(), slide.length()).is_none() { slide } else { Vec3::ZERO };
                }
                let mut np = f.pos + mv;
                // npc69: leash clamp BEFORE the ground snap (snapping first took the height of the unclamped point, e.g. a stair
                // below the landing, then moved back to the leash edge = hovering / sunk guards, user s67 yard shot)
                if let Some((c, r)) = f.leash && Vec3::new(np.x - c.x, 0., np.z - c.z).length() > r.max(0.5) {
                    let off = Vec3::new(np.x - c.x, 0., np.z - c.z).normalize_or_zero() * r.max(0.5);
                    np = Vec3::new(c.x + off.x, np.y, c.z + off.z);
                }
                if crate::sr2_cars78::on() && let Some(ph) = phys { np = crate::sr2_cars78::step(ph, &f.name, f.pos, np, to, step, if f.name.len() % 2 == 0 { 1.0 } else { -1.0 }, dt); } // copnpc78 CARS78: walk round car bodies (was straight through); after the leash clamp (a leash circle overlapping a car pulled c037 back in)
                if let Some(h) = phys.and_then(|p| p.raycast_static(np + Vec3::Y * 0.45, Vec3::NEG_Y, 2.05)) { np.y = h.point.y; } // look69: step up <= 0.45 m (player CharacterConfig step_height; was 0.9 -> guards climbed counters/walls step by step, job 7902 guard1 at y +4.5 m = ungrabbable)
                f.speed = if spd76_on() { Vec3::new(np.x - f.pos.x, 0., np.z - f.pos.z).length() } else { (np - f.pos).length() } / dt.max(1e-4); // npc76 SPD76: ground speed only (a 0.45 m stair snap in one frame read as 32 m/s = sprint clip)
                // npc77 WALL77: face the REAL step direction when the wall slide / leash clamp deflected it (crab walk: body moved along
                // the wall while facing the target, npc76 9321c dg03 68 deg off). Blocked (tiny real step) = keep facing the target.
                let real = Vec3::new(np.x - f.pos.x, 0., np.z - f.pos.z);
                let rl = real.length();
                let want_yaw = if wall77_on() && rl > 0.3 * step.max(1e-4) && rl > 1e-4 && real.dot(to) < 0.94 * rl { real.x.atan2(real.z) } else { to.x.atan2(to.z) };
                f.pos = np;
                if let Some(ph) = phys { crate::sr2_cars78::probe78(ph, &f.name, np, dt); } // copnpc78: metric (inside a car body after the step)
                f.yaw += wrap(want_yaw - f.yaw) * (1. - (-10. * dt).exp());
                if rl > 1e-4 && !crate::sr2_police66::engaged(&f.name) { crab77(&f.name, dt, rl / dt.max(1e-4), wrap(real.x.atan2(real.z) - f.yaw).abs()); } // npc77: engaged cops strafe on purpose (loco73)
            }
            None => {
                f.speed = 0.;
                // copnpc78 CARS78: a standing NPC inside a car body (spawned in the V of crossed roadblock cars) walks out
                if crate::sr2_cars78::on() && let Some(ph) = phys {
                    let q = crate::sr2_cars78::step(ph, &f.name, f.pos, f.pos, Vec3::ZERO, 0., 1., dt);
                    let d = Vec3::new(q.x - f.pos.x, 0., q.z - f.pos.z).length();
                    if d > 1e-4 { f.pos = Vec3::new(q.x, f.pos.y, q.z); f.speed = d / dt.max(1e-4); }
                }
            }
        }
        if let Some(p) = face && want.is_none() {
            let to = p - f.pos;
            if to.length_squared() > 1e-4 { f.yaw += wrap(to.x.atan2(to.z) - f.yaw) * (1. - (-10. * dt).exp()); }
        }
    }

    /// Combat overlay on top of `base` (and the combat stance) for fighter `i`.
    fn pose(&self, i: usize, rig: &sr_anim::Rig, base: Vec<(Quat, Vec3)>, speed: f32) -> Vec<(Quat, Vec3)> {
        let Some(d) = self.data.as_ref() else { return base };
        let f = &self.fighters[i];
        let sample = |c: usize, t: f32| d.clips.get(c).and_then(|c| c.as_ref()).map(|c| c.sample_local_trs(rig, t.min(c.duration() * 0.999)));
        let mut pose = base;
        // stance: ready loop instead of idle while in a fight and standing
        if melee92_on() {
            // melee92: fighting stance layer = retail ready loop, ready WALK (4 directions by the body-local move direction) while
            // walking in a fight (was the casual walk with the fists down), in-place shuffle while turning; ramps in/out (was a pop).
            let sw = smooth67(f.sw92);
            if sw > 0.001 && f.act == Act::None && !f.dead && let Some(mut r) = sample(C_READY, f.stance_t % self.clip_dur(C_READY)) {
                let jog = smooth67((speed - RUN_FROM92) / 0.6);
                let ww = smooth67((speed - 0.25) / 0.25);
                let tw = (1. - ww) * smooth67((f.yawv92.abs() - SHUFFLE_FROM92) / 1.2);
                if tw > 0.01 { let c = if f.yawv92 > 0. { C_STTLE_L92 } else { C_STTLE_R92 }; if let Some(s) = sample(c, f.tph92 * self.clip_dur(c)) { r = sr_anim::sr2_pose::blend_local(&r, &s, tw); } }
                if ww > 0.01 && jog < 0.99 {
                    let (w, _) = walk_w92(if f.vel92.length() > 0.1 { f.vel92 } else { f.fwd() }, f.yaw);
                    let mut ix = [0usize, 1, 2, 3];
                    ix.sort_by(|a, b| w[*b].total_cmp(&w[*a]));
                    let (a, b) = (ix[0], ix[1]);
                    let ph = |k: usize| (f.ph92 + WALK_OFF92[k]).rem_euclid(1.) * self.clip_dur(C_RDWALK92[k]);
                    if let Some(mut wp) = sample(C_RDWALK92[a], ph(a)) {
                        if w[b] > 0.05 && let Some(pb) = sample(C_RDWALK92[b], ph(b)) { wp = sr_anim::sr2_pose::blend_local(&wp, &pb, w[b] / (w[a] + w[b])); }
                        r = sr_anim::sr2_pose::blend_local(&r, &wp, ww);
                    }
                }
                pose = sr_anim::sr2_pose::blend_local(&pose, &r, sw * (1. - jog));
            }
        } else if f.stance > 0. && speed < 0.3 && f.act == Act::None && let Some(r) = sample(C_READY, f.stance_t % self.clip_dur(C_READY)) {
            let w = (f.stance / 0.3).min(1.0);
            pose = sr_anim::sr2_pose::blend_local(&pose, &r, w);
        }
        if let Some((c, t)) = f.fade_from && f.fade > 0. && let Some(mut p) = sample(c, t) {
            if let Some((a, tr)) = f.fix92 && let Some(r) = p.first_mut() { let q = Quat::from_rotation_y(a); *r = (q * r.0, q * r.1 + tr); } // melee92 LIE92
            pose = sr_anim::sr2_pose::blend_local(&pose, &p, f.fade);
        }
        // combat63: human shield loops (stand / walk by the grabber's speed)
        let mut clip = f.clip;
        let mut ct = f.t;
        if on63() && matches!(clip, C_HS_SD_A | C_HS_SD_B | C_HS_WALK_A | C_HS_WALK_B) {
            let walking = self.hold_speed63 > 0.3;
            clip = match clip { C_HS_SD_A | C_HS_WALK_A => if walking { C_HS_WALK_A } else { C_HS_SD_A }, _ => if walking { C_HS_WALK_B } else { C_HS_SD_B } };
            ct = f.t % self.clip_dur(clip);
        }
        if f.act != Act::None && let Some(p) = sample(clip, ct) {
            let w = if matches!(f.act, Act::Fall { .. } | Act::Down | Act::Victim | Act::GetUp | Act::Grab { .. } | Act::Held) || f.fade_from.is_some() { 1.0 } else { (f.t / 0.08).min(1.0) };
            pose = sr_anim::sr2_pose::blend_local(&pose, &p, w);
        }
        pose
    }
}

thread_local! {
    static QDOWN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FDOWN63: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static QA_FIN77: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; // melee77
    static RDOWN63: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CDOWN66: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SYNC_DIST: f32 = std::env::var("STILWATER_SR2COMBAT57_SYNC").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.9);
}

const DEC86: f32 = 6.0; // npc86c GUESSED arrival deceleration m/s^2
const ACC86: f32 = 9.0; // npc86c GUESSED start acceleration m/s^2 (~0.5 s to a 4.6 m/s jog)
fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }


// ---------------------------------------------------------------------------------------------
// public API (sr2mission57 natives)
// ---------------------------------------------------------------------------------------------

/// Mission start: forget every NPC (the player keeps nothing either: full health).
/// melee73 ROOT73: sr2_map adds this to the walker position after the walker update (player combat root motion).
/// melee76 FINCAM76: sr2_map, before the walk input uses the camera: put back the follow camera saved under last frame's override.
pub(crate) fn cam_restore76(cam: &mut sr_render::FlyCamera) { if !enabled() { return; } with(|w| if let Some((p, y, pi)) = w.cam_saved76.take() { cam.pos = p; cam.yaw_deg = y; cam.pitch_deg = pi; }); }
/// melee76 FINCAM76: sr2_map, after the follow camera: the retail finisher camera (Camera bone eye, camTarget look) overrides it.
pub(crate) fn fin_cam76(cam: &mut sr_render::FlyCamera, phys: Option<&sr_physics::PhysicsWorld>, dt: f32) {
    if !fincam76_on() { return; }
    with(|w| {
        w.cam_saved76 = None;
        let Some(p) = w.idx(PLAYER) else { w.fin76 = None; return };
        let (pos, yaw, act, clip, t) = { let f = &w.fighters[p]; (f.pos, f.yaw, f.act, f.clip, f.t) };
        let mut want: Option<(Vec3, Vec3)> = None;
        if let Some(c) = w.fin76 {
            let live = matches!(act, Act::Attack { .. }) && clip == c && !w.fighters[p].dead;
            let key = w.data.as_ref().and_then(|d| d.cam76.get(c).and_then(|x| x.as_ref())).and_then(|(_, b, keys)| {
                if !live || t > *b || keys.is_empty() { return None; }
                let x = (t * 30.).clamp(0., (keys.len() - 1) as f32);
                let (k0, k1) = (x.floor() as usize, (x.ceil() as usize).min(keys.len() - 1));
                let u = x - k0 as f32;
                Some((keys[k0].0.lerp(keys[k1].0, u), keys[k0].1.lerp(keys[k1].1, u)))
            });
            match key {
                Some((ce, ct)) => {
                    let q = Quat::from_rotation_y(yaw);
                    let look = pos + q * mx67(ct);
                    let mut eye = pos + q * mx67(ce);
                    let d = eye - look;
                    if let Some(h) = phys.and_then(|ph| ph.raycast_static(look, d, d.length())) { eye = look + d.normalize_or_zero() * (h.distance - 0.25).max(0.3); } // GUESSED wall pull-in
                    want = Some((eye, look));
                    w.fin_last76 = want;
                }
                None => { w.fin76 = None; w.fin_out76 = FIN_OUT76; log::info!("melee76: finisher camera end (t {t:.2})"); }
            }
        }
        if want.is_none() && w.fin_out76 > 0. && let Some((le, ll)) = w.fin_last76 {
            w.fin_out76 = (w.fin_out76 - dt).max(0.);
            let k = smooth67(w.fin_out76 / FIN_OUT76);
            let dist = le.distance(ll).max(0.5);
            want = Some((cam.pos.lerp(le, k), (cam.pos + cam.forward() * dist).lerp(ll, k)));
        }
        if let Some((e, l)) = want {
            w.cam_saved76 = Some((cam.pos, cam.yaw_deg, cam.pitch_deg));
            cam.pos = e;
            cam.look_at(l);
        }
    });
}
/// melee76: sr2_map passes the camera forward every frame (AIM76 melee aim).
pub(crate) fn cam76(fwd: Vec3) { if !enabled() { return; } with(|w| { let f = Vec3::new(fwd.x, 0., fwd.z); w.cam76 = f.normalize_or_zero(); }); }
/// shoot86: the player rides a flow62 vehicle (player_input57 is skipped) -> his combat body = his seat (enemy boat / heli fire).
pub(crate) fn place_player86(pos: Vec3, yaw: f32) { if !enabled() { return; } with(|w| { let p = w.player_idx(); w.fighters[p].pos = pos; w.fighters[p].yaw = yaw; }); } // shoot86
pub(crate) fn take_root73() -> Vec3 { if !root73_on() { return Vec3::ZERO; } with(|w| std::mem::take(&mut w.root73_player)) }
pub(crate) fn reset() { with(|w| { w.fighters.clear(); w.events.clear(); }); }

/// Register a mission NPC at its spawn (engine position, engine yaw as the Sr2Npcs transform rot_y(yaw)).
pub(crate) fn add(name: &str, pos_engine: Vec3, yaw: f32, _female: bool, preset: &str) {
    if !enabled() { return; }
    with(|w| {
        w.start_loader();
        if let Some(i) = w.idx(name) { w.fighters[i].pos = pos_engine; w.fighters[i].yaw = yaw; return; }
        w.fighters.push(Fighter::new(name, false, pos_engine, yaw));
        if let Some(t) = &w.tx_rank { let _ = t.send((name.to_ascii_lowercase(), preset.to_string())); }
        log::info!("sr2combat57: add {name} preset {preset} at {pos_engine:?}");
    });
}
pub(crate) fn remove(name: &str) { with(|w| { if let Some(i) = w.idx(name) { w.fighters.remove(i); } }); }
pub(crate) fn order(name: &str, o: Order) {
    // melee72: lua '#closest_player#' / '#player#' = the player (sr2_mission resolves them; here Attack("#closest_player#") matched
    // no fighter, job 8720 guard3/guard4 stood idle until sr2_police66 re-ordered them)
    let o = match o { Order::Attack(t) if melee72_on() && (t == "#closest_player#" || t == "#player#") => Order::Attack(PLAYER.to_string()), Order::Follow(t) if melee72_on() && (t == "#closest_player#" || t == "#player#") => Order::Follow(PLAYER.to_string()), o => o };
    with(|w| { if let Some(i) = w.idx(name) { log::info!("sr2combat57: order {name} {o:?}"); if matches!(&o, Order::Follow(t) if t == PLAYER) { w.fighters[i].friend = true; } w.fighters[i].order = o; } }); // fight65: friend
}
/// Convenience: npc attacks `target` (None = the player).
pub(crate) fn attack(name: &str, target: Option<&str>) { order(name, Order::Attack(target.unwrap_or(PLAYER).to_ascii_lowercase())); }
pub(crate) fn follow(name: &str, target: &str) { order(name, Order::Follow(target.to_ascii_lowercase())); }
pub(crate) fn flee(name: &str, from: &str) { order(name, Order::Flee(from.to_ascii_lowercase())); }
pub(crate) fn go_idle(name: &str) { order(name, Order::Idle); }
/// npc_leash_to_nav: keep the NPC inside `r` m of `at_engine`.
pub(crate) fn leash(name: &str, at_engine: Vec3, r: f32) { with(|w| { if let Some(i) = w.idx(name) { w.fighters[i].leash = Some((at_engine, r)); } }); }
pub(crate) fn leash_remove(name: &str) { with(|w| { if let Some(i) = w.idx(name) { w.fighters[i].leash = None; } }); }
fn set(name: &str, f: impl FnOnce(&mut Fighter)) {
    with(|w| { let i = if name.eq_ignore_ascii_case(PLAYER) { Some(w.player_idx()) } else { w.idx(name) }; if let Some(i) = i { f(&mut w.fighters[i]); } });
}
pub(crate) fn set_combat_enabled(name: &str, on: bool) { set(name, |f| f.combat = on); }
pub(crate) fn set_ignore_ai(name: &str, on: bool) { set(name, |f| f.ignore_ai = on); }
pub(crate) fn set_invulnerable(name: &str, on: bool) { let on = if name.eq_ignore_ascii_case(PLAYER) { crate::app::trainer184::player_invuln2(on) } else { on }; set(name, |f| f.invuln = on); } // trainer184: god mode keeps the player's flag on
/// trainer184: the player's flag itself.
pub(crate) fn raw_invuln184(on: bool) { with(|w| { if let Some(i) = w.idx(PLAYER) { w.fighters[i].invuln = on; } }) }
pub(crate) fn player_invuln184() -> bool { with(|w| w.idx(PLAYER).is_some_and(|i| w.fighters[i].invuln)) }
pub(crate) fn set_prevent_flinch(name: &str, on: bool) { set(name, |f| f.no_flinch = on); }
pub(crate) fn set_damage_multiplier(name: &str, k: f32) { set(name, |f| f.dmg_mult = k.max(0.)); }
pub(crate) fn set_health(name: &str, hp: f32) { set(name, |f| { f.hp = hp.clamp(0., f.max_hp.max(hp)); }); }
pub(crate) fn set_max_health(name: &str, hp: f32) { set(name, |f| { f.max_hp = hp.max(1.); f.hp = f.hp.min(f.max_hp); f.rank_known = true; }); }
/// release_to_world: the NPC forgets its orders (idle, no leash).
pub(crate) fn release(name: &str) { set(name, |f| { f.order = Order::Idle; f.leash = None; f.ignore_ai = false; f.friend = false; }); }
pub(crate) fn is_dead(name: &str) -> bool { with(|w| w.idx(name).is_some_and(|i| w.fighters[i].dead)) }
pub(crate) fn exists(name: &str) -> bool { with(|w| w.idx(name).is_some()) }
pub(crate) fn health(name: &str) -> Option<f32> { with(|w| w.idx(name).map(|i| w.fighters[i].hp)) }
pub(crate) fn max_health(name: &str) -> Option<f32> { with(|w| w.idx(name).map(|i| w.fighters[i].max_hp)) }
/// Engine position + yaw of a combat-controlled NPC.
pub(crate) fn pos(name: &str) -> Option<(Vec3, f32)> { with(|w| w.idx(name).map(|i| (w.fighters[i].pos, w.fighters[i].yaw))) }
/// Deaths / damage since the last call (Lua on_death / on_damage callbacks).
pub(crate) fn take_events() -> Vec<Event> { with(|w| std::mem::take(&mut w.events)) }
pub(crate) fn walkers69() -> Vec<(String, Vec3, f32, bool)> { with(|w| w.fighters.iter().map(|f| (f.name.clone(), f.pos, f.speed, f.downed())).collect()) } // audio69 (added by coord69: NPC footsteps)

/// Sr2Npcs::update per NPC: local pose + transform (None = not a combat NPC / data not loaded yet).
pub(crate) fn npc_frame(name: &str, rig: &sr_anim::Rig, set: &Sr2PedClips, anim: &mut Sr2Player, dt: f32) -> Option<(Vec<(Quat, Vec3)>, Mat4)> {
    if !enabled() { return None; }
    with(|w| {
        w.receive();
        w.data.as_ref()?;
        let i = w.idx(name)?;
        let f = &w.fighters[i];
        let speed = if f.busy() { 0. } else { f.speed };
        let st = if speed < 0.15 { Sr2PedState::Idle } else { set.state_for_speed(speed, f.fleeing) };
        let base = anim.advance(set, rig, st, speed, dt);
        let pose = w.pose(i, rig, base, speed);
        let f = &w.fighters[i];
        let hold102 = if f.dead && !f.player { crate::sr2_npc102::death_pose(name) } else { None }; // npc102: gunfire death -> ragdoll from the pose on screen, at once
        if !f.player && crate::sr2_rag91::on92() { // rag92: car-hit ragdolls (alive: knockdown -> get up), death ragdolls (rag91)
            let phase = match f.act { Act::Fall { .. } | Act::Down => 1u8, Act::GetUp => 2, _ => 0 };
            let ready = f.dead && match f.act { Act::Fall { .. } => f.t >= crate::sr2_rag91::delay91(), Act::Victim | Act::Held => false, _ => true };
            let ready = ready || hold102.is_some(); // npc102
            let apos = f.last_attacker.as_deref().and_then(|a| w.idx(a)).map(|j| w.fighters[j].pos);
            let (dead, pos, push, model) = (f.dead, f.pos, f.push, Mat4::from_rotation_translation(Quat::from_rotation_y(f.yaw), f.pos));
            let model = hold102.as_ref().map_or(model, |h| h.1); // npc102
            let o = crate::sr2_rag91::pose92(name, rig, dead, phase, ready, pos, apos, push, hold102.as_ref().map_or(&pose[..], |h| &h.0[..]), model); // npc102: + held pose
            let f = &mut w.fighters[i];
            if o.hold { f.down_t = 0.; f.push = Vec3::ZERO; if let Some(t) = o.track { f.pos.x = t.x; f.pos.z = t.z; } }
            if let Some(back) = o.down { f.on_back = back; if !f.dead { f.act = Act::Down; f.down_t = 0.; f.t = 0.; f.fade_from = None; f.clip = if back { C_DOWN_BK } else { C_DOWN_FR }; } }
            if let Some((d, dy)) = o.shift { f.pos += d; f.yaw += dy; }
            if let Some(r) = o.pose { return Some(r); }
            if let Some(h) = hold102 { return Some(h); } // npc102: ragdoll not built yet -> keep the last rendered pose (no 1-frame fall clip)
            let f = &w.fighters[i];
            return Some((pose, Mat4::from_rotation_translation(Quat::from_rotation_y(f.yaw), f.pos)));
        }
        if !f.player && crate::sr2_rag91::on() { // rag91: dead fighter -> physics ragdoll pose (sr2_rag91.rs, STILWATER_RAG91=0 = old clip)
            let ready = f.dead && match f.act { Act::Fall { .. } => f.t >= crate::sr2_rag91::delay91(), Act::Victim | Act::Held => false, _ => true };
            let apos = f.last_attacker.as_deref().and_then(|a| w.idx(a)).map(|j| w.fighters[j].pos);
            let model = hold102.as_ref().map_or(Mat4::from_rotation_translation(Quat::from_rotation_y(f.yaw), f.pos), |h| h.1); // npc102
            if let Some(r) = crate::sr2_rag91::pose91(name, rig, f.dead, ready || hold102.is_some(), f.pos, apos, f.push, hold102.as_ref().map_or(&pose[..], |h| &h.0[..]), model) { return Some(r); }
            if let Some(h) = hold102 { return Some(h); } // npc102
        }
        Some((pose, Mat4::from_rotation_translation(Quat::from_rotation_y(f.yaw), f.pos)))
    })
}

/// app.rs (SR2 mode): mouse buttons. GUESSED PC binding: left = attack (primary), middle = kick
/// (secondary), right held = block.
pub(crate) fn mouse57(button: winit::event::MouseButton, pressed: bool) {
    if !enabled() { return; }
    if pressed && crate::sr2_hud59::modal67() { return; } // ui67: blocking retail prompt up = no attacks (retail all_unassigned)
    if crate::sr2_wheel82::click82(button, pressed) { return; } // wheel82: weapon radial open = LMB equips, no attack
    if crate::sr2_gun70::mouse70(button, pressed) { return; } // combat70: gun in hand = LMB fire / RMB fine aim
    if fight66_on() {
        // fight66: retail PC LMB = primary (right punch), RMB = secondary (left punch), both = block, hold = charged
        with(|w| match button {
            winit::event::MouseButton::Left => { w.input.lmb = pressed; if pressed { w.input.primary = true; w.input.t_lmb = 0.; w.input.chg_p = false; } }
            winit::event::MouseButton::Right => { w.input.rmb = pressed; if pressed { w.input.secondary = true; w.input.t_rmb = 0.; w.input.chg_s = false; } }
            winit::event::MouseButton::Middle => { if pressed { w.input.secondary = true; } }
            _ => {}
        });
        return;
    }
    with(|w| match button {
        winit::event::MouseButton::Left => { if pressed { w.input.primary = true; } }
        winit::event::MouseButton::Middle => { if pressed { w.input.secondary = true; } }
        winit::event::MouseButton::Right => w.input.block = pressed,
        _ => {}
    });
}

/// sr2_map walk input: steps the combat world once per frame; while the player is attacking /
/// flinching / down, movement is blocked. Q = kick (secondary) as a keyboard alternative.
/// QA autopilot: STILWATER_SR2COMBAT57_QA=<npc name part> walks to that NPC and punches.
/// coord74: no jump while knocked down / getting up / attacking / flinching / blocking (user s74: jumped while lying down).
static NOJUMP74: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn player_no_jump74() -> bool { enabled() && NOJUMP74.load(std::sync::atomic::Ordering::Relaxed) }
pub(crate) fn player_input57(keys: &std::collections::HashSet<winit::keyboard::KeyCode>, feet: Vec3, facing: f32, direction: &mut Vec3, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
    if !enabled() { return; }
    with(|w| {
        w.start_loader();
        let p = w.player_idx();
        w.fighters[p].pos = feet;
        w.fighters[p].yaw = facing + std::f32::consts::PI;
        // fight66: retail 'While sprinting you run faster than normal, but can not attack' (static_US.le_strings)
        if fight66_on() && (keys.contains(&winit::keyboard::KeyCode::ShiftLeft) || keys.contains(&winit::keyboard::KeyCode::ShiftRight)) && direction.length_squared() > 0.01 {
            w.input.primary = false; w.input.secondary = false; w.input.t_lmb = 0.; w.input.t_rmb = 0.;
        }
        w.move67 = Vec3::new(direction.x, 0., direction.z); // fight67: throw direction
        w.aim69 = if w.move67.length_squared() > 0.01 { w.move67.normalize() } else if aim76_on() && w.cam76.length_squared() > 0.5 { w.cam76 } else { Vec3::ZERO }; // look69 // melee76 AIM76
        w.key67 = [winit::keyboard::KeyCode::ControlLeft, winit::keyboard::KeyCode::ControlRight, winit::keyboard::KeyCode::KeyF].iter().filter(|k| !(crate::sr2_jack77::on87() && **k == winit::keyboard::KeyCode::KeyF)).any(|k| keys.contains(k)); // enter87: F = enter vehicle only (retail ACTION), grab = Ctrl
        let q = keys.contains(&winit::keyboard::KeyCode::KeyQ);
        QDOWN.with(|c| { if q && !c.get() { if grab66_on() && w.holding { w.input.release = true; } else { w.input.secondary = true; } } c.set(q); }); // fight66: Q = let the hostage go
        // fight66 GRAB66: retail PC grab = Ctrl (press = grab, released within GRAB_TAP66 s = quick throw, Ctrl again = throw)
        if grab66_on() {
            let ck = keys.contains(&winit::keyboard::KeyCode::ControlLeft) || keys.contains(&winit::keyboard::KeyCode::ControlRight);
            CDOWN66.with(|c| {
                if ck && !c.get() { w.input.grab = true; w.ctrl_t66 = 0.; w.ctrl_press66 = true; log::info!("fight66: Ctrl grab press (holding {})", w.holding); }
                if !ck && c.get() && w.ctrl_t66 < GRAB_TAP66 { w.quick66 = true; }
                c.set(ck);
            });
            if ck { w.ctrl_t66 += dt; }
        }
        let fk = keys.contains(&winit::keyboard::KeyCode::KeyF); // combat63: F = grab / throw
        FDOWN63.with(|c| { if fk && !c.get() && on63() && !crate::sr2_jack77::on87() { w.input.grab = true; } c.set(fk); }); // enter87: retail F = enter/exit vehicle (ACTION), never grab (GRAB = Ctrl)
        // combat63: R = throw while holding a hostage (second key for the same action, GUESSED)
        let rk = keys.contains(&winit::keyboard::KeyCode::KeyR);
        RDOWN63.with(|c| { if rk && !c.get() && on63() && w.holding { w.input.grab = true; } c.set(rk); });
        // QA autopilot
        if let Ok(tn) = std::env::var("STILWATER_SR2COMBAT57_QA") && !tn.trim().is_empty() && w.data.is_some() {
            w.qa_t += dt;
            let tn = tn.trim().to_ascii_lowercase();
            if w.qa_t > 1.0 && let Some(j) = w.fighters.iter().position(|f| !f.player && f.name.contains(&tn)) {
                if w.qa_t < 1.5 && let Ok(o) = std::env::var("STILWATER_SR2COMBAT57_QA_NPC") && o.trim() == "1" && !matches!(w.fighters[j].order, Order::Attack(_)) {
                    w.fighters[j].order = Order::Attack(PLAYER.into()); w.fighters[j].ignore_ai = false;
                    log::info!("sr2combat57 QA: {} attacks the player", w.fighters[j].name);
                }
                let blk = std::env::var("STILWATER_SR2COMBAT57_QA_BLOCK").ok().map(|v| v.split_whitespace().filter_map(|x| x.parse::<f32>().ok()).collect::<Vec<_>>()).filter(|v| v.len() == 2);
                let blocking = blk.as_ref().is_some_and(|b| w.qa_t >= b[0] && w.qa_t < b[1]);
                w.input.block = blocking;
                let to = w.fighters[j].pos - feet;
                let d = Vec3::new(to.x, 0., to.z).length();
                let passive = std::env::var("STILWATER_SR2COMBAT57_QA_PASSIVE").is_ok_and(|v| v.trim() == "1");
                if passive && d < 2.5 { w.fighters[p].yaw = to.x.atan2(to.z); w.qa_face = true; }
                if !w.fighters[j].dead && !blocking && !passive {
                    if d > 1.0 { *direction = Vec3::new(to.x, 0., to.z).normalize_or_zero(); }
                    else {
                        w.qa_press -= dt;
                        if w.qa_press <= 0. { w.qa_press = 0.3; w.input.primary = true; }
                        w.fighters[p].yaw = to.x.atan2(to.z);
                    }
                }
            }
        }
        if enter91_on() { qa91(w, dt, None); } // enter91 QA
        w.step(dt, phys);
        // fight67: walking out of a whiffed grab after WHIFF_CANCEL67 s
        if grab67_on() && direction.length_squared() > 0.01 && w.fighters[p].act == Act::Flinch && w.fighters[p].clip == C_GRAB_FAIL && w.fighters[p].t >= WHIFF_CANCEL67 { w.fighters[p].end(); }
        // combat63: moving cancels an attack's recovery after its 'free move' frame (retail trigger) when no follow-up is queued
        if on63() && direction.length_squared() > 0.01 && w.input.buf_p <= 0. && w.input.buf_s <= 0.
            && let Act::Attack { mv, hit: true, queued: None } = w.fighters[p].act
            && w.data.as_ref().is_some_and(|d| w.fighters[p].t >= d.moves[mv].free) {
            w.fighters[p].end();
        }
        let dir_in75 = direction.length(); // melee75
        if w.fighters[p].busy() { *direction = Vec3::ZERO; }
        if w.fighters[p].act == Act::Block { *direction = Vec3::ZERO; } // coord74: retail - no walking while blocking (user s74)
        NOJUMP74.store(w.fighters[p].busy() || w.fighters[p].downed() || w.fighters[p].act == Act::Block, std::sync::atomic::Ordering::Relaxed); // coord74
        { // melee75: c74_2 verify log - move input dropped while blocking, jump key held while busy / downed / blocking
            w.log75 -= dt;
            let space = keys.contains(&winit::keyboard::KeyCode::Space);
            let f = &w.fighters[p];
            let why = if f.act == Act::Block && dir_in75 > 0.1 { Some("BLOCK: move input dropped") } else if space && (f.busy() || f.downed() || f.act == Act::Block) { Some("NOJUMP74: jump key ignored") } else { None };
            if let Some(why) = why && w.log75 <= 0. { w.log75 = 0.5; log::info!("melee75: {why} (act {:?} clip {} downed {} feet ({:.2} {:.2} {:.2}))", f.act, CLIP_NAMES[f.clip], f.downed(), feet.x, feet.y, feet.z); }
        }
        if on63() {
            if let Some(l) = w.lunge { *direction = l * 0.8; } // combat63: step into the punch
            if w.holding { *direction *= 0.3; } // combat63: walk slowly with a hostage (HS_Walk root speed 1.09 m/s)
        }
        if log92() { // melee92 QA: per-frame anim state of the player + the QACAM NPC
            let tn = std::env::var("STILWATER_MELEE92_QACAM").unwrap_or_default().trim().to_ascii_lowercase();
            let s: Vec<String> = w.fighters.iter().filter(|f| f.player || (!tn.is_empty() && f.name.contains(&tn))).map(|f| format!("{} {:?} {} t {:.2} fade {:.2} stance {:.1} spd {:.2} yaw {:.2} pos ({:.2} {:.2})", if f.player { "P" } else { "N" }, f.act, CLIP_NAMES[f.clip], f.t, f.fade, f.stance, f.speed, f.yaw, f.pos.x, f.pos.z)).collect();
            log::info!("melee92: {}", s.join(" | "));
        }
        w.log_t += dt;
        if w.log_t >= 1.0 {
            w.log_t = 0.;
            let s: Vec<String> = w.fighters.iter().map(|f| format!("{} hp {:.0}/{:.0} {:?} {} pos ({:.1} {:.1} {:.1}) spd {:.1} order {:?}", f.name, f.hp, f.max_hp, f.act, CLIP_NAMES[f.clip], f.pos.x, f.pos.y, f.pos.z, f.speed, f.order)).collect();
            log::info!("sr2combat57: state {}", s.join(" | "));
        }
    });
}

/// enter91: STILWATER_ENTER91 (default ON, =0 old): the combat world keeps running while the player gets into / sits in /
/// gets out of a vehicle (user s91: "If NPC's are trying to hit me when I enter a vehicle, they get frozen").
pub(crate) fn enter91_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ENTER91").map_or(true, |v| v.trim() != "0"))
}

/// enter91: the player's car this frame: physics world transform, chassis box (car-local centre + half extents), world velocity.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Car91 { pub w: Mat4, pub center: Vec3, pub half: Vec3, pub vel: Vec3 }

/// enter91 QA only: STILWATER_ENTER91_QA_ATTACK="t1,t2" = at t s (qa91 clock) the 3 nearest living NPC fighters within 60 m
/// are placed 2.2-3.2 m round the player and attack him (combat on). Unset = nothing.
fn qa91(w: &mut World, dt: f32, car: Option<Car91>) {
    let t0 = w.qa91; w.qa91 += dt;
    let Ok(spec) = std::env::var("STILWATER_ENTER91_QA_ATTACK") else { return };
    for at in spec.split([',', ' ']).filter_map(|x| x.trim().parse::<f32>().ok()) {
        if !(t0 < at && w.qa91 >= at) { continue; }
        let Some(p) = w.idx(PLAYER) else { continue };
        let pp = w.fighters[p].pos;
        let mut c: Vec<(usize, f32)> = w.fighters.iter().enumerate().filter(|(_, f)| !f.player && !f.dead).map(|(i, f)| (i, f.pos.distance(pp))).filter(|x| x.1 < 60.).collect();
        c.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (k, (i, d)) in c.into_iter().take(3).enumerate() {
            let a = k as f32 * 2.1 + 0.6;
            let f = &mut w.fighters[i];
            f.pos = pp + Vec3::new(a.sin(), 0., a.cos()) * (2.2 + k as f32 * 0.5);
            if let Some(c) = car { let q = c.w.transform_point3(Vec3::new((k as f32 - 1.) * 0.9, 0., c.center.z + c.half.z + 6.0 + k as f32 * 0.8)); f.pos = Vec3::new(q.x, pp.y - 0.6, q.z); } // riding: in front of the car (knock test)
            f.combat = true; f.ignore_ai = false; f.order = Order::Attack(PLAYER.into());
            log::info!("enter91 QA: {at} s {} ({d:.1} m) placed by the player and attacks", f.name);
        }
    }
}

/// enter91: car speed (m/s) above which a fighter inside the car's box is knocked down (GUESSED; slower = pushed aside)
const KNOCK91: f32 = 3.0;
/// enter91: margin round the chassis box for the body (m, GUESSED ~ ped capsule radius)
const PAD91: f32 = 0.35;

/// enter91: sr2_map while the player rides (jack77 enter / seated / exit; instead of player_input57): the player fighter sits at
/// the seat (no attack input), every NPC keeps its AI / clips (chase, attack, flee, get up), melee hits on the player are
/// suppressed while inside (GUESSED), and the player's car pushes fighters out of its box / knocks them down when moving.
pub(crate) fn ride91(feet: Vec3, facing: f32, car: Option<Car91>, dt: f32, phys: Option<&sr_physics::PhysicsWorld>) {
    if !enabled() || !enter91_on() { return; }
    with(|w| {
        w.start_loader();
        if w.data.is_none() { return; }
        let p = w.player_idx();
        w.fighters[p].pos = feet;
        w.fighters[p].yaw = facing + std::f32::consts::PI;
        w.input.primary = false; w.input.secondary = false; w.input.block = false; w.input.grab = false;
        w.input.buf_p = 0.; w.input.buf_s = 0.; w.input.lmb = false; w.input.rmb = false; w.input.t_lmb = 0.; w.input.t_rmb = 0.;
        w.move67 = Vec3::ZERO; w.aim69 = Vec3::ZERO; w.key67 = false; w.lunge = None;
        w.log91 -= dt;
        qa91(w, dt, car);
        w.ride91 = true;
        w.step(dt, phys);
        w.ride91 = false;
        let _ = std::mem::take(&mut w.root73_player); // no player root motion while seated
        let Some(c) = car else { return };
        let rag92 = crate::sr2_rag91::on92(); // rag92: retail hit_by_car thresholds/damage + ragdoll for every struck fighter
        if rag92 { crate::sr2_rag91::car92(c); }
        let inv = c.w.inverse();
        let speed = Vec3::new(c.vel.x, 0., c.vel.z).length();
        let rot = Quat::from_mat4(&c.w);
        for i in 0..w.fighters.len() {
            let f = &mut w.fighters[i];
            if f.player || matches!(f.act, Act::Held | Act::Victim) { continue; }
            let l = inv.transform_point3(f.pos + Vec3::Y * 0.9) - c.center;
            let (hx, hz) = (c.half.x + PAD91, c.half.z + PAD91);
            let inside = !(l.x.abs() >= hx || l.z.abs() >= hz || l.y.abs() >= c.half.y + 0.9);
            let ahead92 = rag92 && { let l2 = inv.transform_point3(f.pos + Vec3::Y * 0.9 - c.vel * crate::sr2_rag91::lead92()) - c.center; l2.x.abs() < hx && l2.z.abs() < hz && l2.y.abs() < c.half.y + 0.9 }; // rag92: the car reaches it within the lead time
            if !inside && !ahead92 { continue; }
            if speed > if rag92 { crate::sr2_rag91::knock_speed92() } else { KNOCK91 } && !f.dead && !matches!(f.act, Act::Fall { .. } | Act::Down) {
                // knocked down by the car (GUESSED damage 4 hp per m/s; fall away from the car, slide with ~60 % of its velocity)
                let dmg = if f.invuln { 0. } else if rag92 { let (d, kill) = crate::sr2_rag91::car_damage92(speed, f.max_hp); if kill { f.hp.max(1.) } else { d * f.dmg_mult } } else { speed * 4.0 * f.dmg_mult }; // rag92: retail 15 % / dead >= 40 mph
                f.hp = (f.hp - dmg).max(0.);
                let dead = f.hp <= 0.;
                f.kd_acc = 0.; f.down_t = 0.; f.prone_hits72 = 0; f.since_hit = 0.;
                f.on_back = c.vel.dot(f.fwd()) < 0.; // hit from the front -> falls on the back
                let away = Vec3::new(f.pos.x - (c.w.w_axis.x), 0., f.pos.z - c.w.w_axis.z).normalize_or_zero();
                f.push = if rag92 { Vec3::ZERO } else { Vec3::new(c.vel.x, 0., c.vel.z) * 0.6 + away * 1.5 }; // rag92: the ragdoll moves the body
                if rag92 { crate::sr2_rag91::car_hit92(&f.name, c.vel); }
                let cl = if f.on_back { C_FALL_BK } else { C_FALL_FR };
                f.start(Act::Fall { dead }, cl);
                f.last_attacker = Some(PLAYER.into());
                crate::sr2_audio67::fall67(f.pos, dead);
                let name = f.name.clone();
                if dead { f.dead = true; }
                log::info!("enter91: player's car ({speed:.1} m/s = {:.0} km/h) knocks {name} down, dmg {dmg:.0} dead {dead} (rag92 {rag92}, ahead {ahead92})", speed * 3.6);
                w.events.push(Event::Damaged { name: name.clone(), amount: dmg, by: Some(PLAYER.into()) });
                if dead { w.events.push(Event::Died { name, killer: Some(PLAYER.into()) }); }
            } else if inside && !(rag92 && (f.dead || matches!(f.act, Act::Fall { .. } | Act::Down))) { // rag92: ragdolls / corpses are not shoved
                // pushed out of the box along the shallower side (bodies never stand inside the car)
                let (px, pz) = (hx - l.x.abs(), hz - l.z.abs());
                let d = if px < pz { Vec3::new(l.x.signum() * px, 0., 0.) } else { Vec3::new(0., 0., l.z.signum() * pz) };
                let mv = rot * d;
                f.pos += Vec3::new(mv.x, 0., mv.z);
            }
        }
    });
}

/// sr2_player update: combat overlay on the player pose; the facing may be turned to the target.
/// True = facing changed (recompute the transform).
pub(crate) fn player_frame57(rig: &sr_anim::Rig, facing: &mut f32, local: &mut Vec<(Quat, Vec3)>, speed: f32) -> bool {
    if !enabled() { return false; }
    with(|w| {
        let Some(p) = w.idx(PLAYER) else { return false };
        w.hold_speed63 = speed; // combat63
        let base = std::mem::take(local);
        *local = w.pose(p, rig, base, speed);
        // melee110: attacking with a firearm in the hand plays the retail whip / butt clip over the attack time (as the
        // finish86d gun cops do) instead of a fist punch with the gun pointing anywhere.
        if crate::sr2_gun70::melee110_on() && matches!(w.fighters[p].act, Act::Attack { .. }) && let Some(ps) = crate::sr2_gun70::pistol110() {
            let ci = if ps { C_WHIP_PS110 } else { C_WHIP_AK110 };
            let alen = w.clip_dur(w.fighters[p].clip);
            if let Some(cl) = w.data.as_ref().and_then(|d| d.clips.get(ci)?.as_ref()) {
                let t = (w.fighters[p].t / alen.max(1e-3)).clamp(0., 0.999) * cl.duration().max(1e-3);
                *local = cl.sample_local_trs(rig, t);
            }
        }
        if !w.fighters[p].busy() && crate::sr2_gun70::pose70(rig, facing, local, speed) { w.fighters[p].yaw = *facing + std::f32::consts::PI; return true; } // combat70: gun aim pose + facing
        let want = w.fighters[p].yaw - std::f32::consts::PI;
        if wrap(want - *facing).abs() > 1e-3 && (w.fighters[p].busy() || w.qa_face) { *facing = want; return true; }
        false
    })
}

/// QA side camera (STILWATER_SR2COMBAT57_QACAM=1 with the QA autopilot): (eye, look-at) beside the
/// player and the QA target so both are in view.
pub(crate) fn qa_camera57() -> Option<(Vec3, Vec3)> {
    let m92 = std::env::var("STILWATER_MELEE92_QACAM").ok().filter(|v| !v.trim().is_empty()); // melee92 QA: side camera on <npc> without the autopilot
    if !enabled() || (m92.is_none() && !std::env::var("STILWATER_SR2COMBAT57_QACAM").is_ok_and(|v| v.trim() == "1")) { return None; }
    let tn = match m92 { Some(v) => v.trim().to_ascii_lowercase(), None => std::env::var("STILWATER_SR2COMBAT57_QA").ok()?.trim().to_ascii_lowercase() };
    with(|w| {
        let p = w.idx(PLAYER)?;
        let j = w.fighters.iter().position(|f| !f.player && f.name.contains(&tn))?;
        let (a, b) = (w.fighters[p].pos, w.fighters[j].pos);
        let mid = (a + b) * 0.5;
        let d = Vec3::new(b.x - a.x, 0., b.z - a.z);
        if d.length() > 6.0 { return None; }
        let side = Vec3::new(-d.z, 0., d.x).normalize_or_zero();
        let k: f32 = std::env::var("STILWATER_SR2COMBAT57_QACAM_SIDE").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(2.6);
        let hgt: f32 = std::env::var("STILWATER_SR2COMBAT57_QACAM_H").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(1.5);
        Some((mid + side * k + Vec3::Y * hgt, mid + Vec3::Y * 0.6))
    })
}

/// SR2 HUD: player health bar + the nearest damaged NPC's bar (simple GUESSED layout).
pub(crate) fn draw_ui57(out: &mut Vec<sr_ui::UiQuad>, font: &sr_ui::FontAtlas, w: f32, h: f32) {
    if !enabled() { return; }
    with(|wd| {
        let Some(p) = wd.idx(PLAYER) else { return };
        let f = &wd.fighters[p];
        if f.hp < f.max_hp || f.stance > 0. {
            bar(out, w * 0.04, h * 0.92, w * 0.18, h * 0.014, f.hp / f.max_hp.max(1.), [0.85, 0.15, 0.1, 0.9]);
        }
        let pp = f.pos;
        if let Some(t) = wd.fighters.iter().filter(|g| !g.player && g.hp < g.max_hp && g.pos.distance(pp) < 8.).min_by(|a, b| a.pos.distance(pp).total_cmp(&b.pos.distance(pp))) {
            bar(out, w * 0.41, h * 0.06, w * 0.18, h * 0.012, t.hp / t.max_hp.max(1.), [0.9, 0.75, 0.1, 0.9]);
            sr_ui::text(out, font, if t.dead { "dead" } else { "" }, w * 0.5, h * 0.035, (h * 0.02).max(10.), [1., 1., 1., 0.9], sr_ui::Align::Center);
        }
    });
}

fn bar(out: &mut Vec<sr_ui::UiQuad>, x: f32, y: f32, bw: f32, bh: f32, k: f32, col: [f32; 4]) {
    out.push(sr_ui::UiQuad::solid(x - 2., y - 2., bw + 4., bh + 4., [0., 0., 0., 0.6]));
    out.push(sr_ui::UiQuad::solid(x, y, bw * k.clamp(0., 1.), bh, col));
}

#[cfg(test)]
mod tests {
    use super::*;
    /// sr2combat57: retail data load + headless fight (player punches the doctor to death; then a
    /// guard attacks the player who blocks 2-4 s). Prints moves, hits, events.
    /// combat63: retail anim names for grabs / human shield / throws + melee.xtbl move list + Anim_Files states.
    #[test]
    fn combat63_probe() {
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("combat63: no install"); return };
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let keys = ["grab", "_hs", "hs_", "shield", "throw", "toss", "takedown", "_gr_", "grp", "hostage", "_mc_"];
        let mut n = 0;
        for e in &v.entries {
            let l = e.name.to_ascii_lowercase();
            if l.starts_with("gml1") && keys.iter().any(|k| l.contains(k)) && !l.contains("_mc_rd") { println!("combat63 anim {}", e.name); n += 1; }
        }
        for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.starts_with("gml1_mc") { println!("combat63 mc {}", e.name); } }
        println!("combat63 anims matched {n} of {}", v.entries.len());
        // pair alignment: pelvis (model space) of grabber _A vs victim _B clips at a few times
        if let Some(rig) = crate::sr2_peds::load_rig2() {
            let pel = rig.find("Pelvis").or_else(|| rig.find("pelvis")).unwrap_or(0);
            let head = rig.find("Head").or_else(|| rig.find("head")).unwrap_or(0);
            for n in ["GML1_MG_Grab_Unarmd_A", "GML1_MG_Grab_Unarmd_B", "GML1_HS_SD_A", "GML1_HS_SD_B", "GML1_HS_Walk_A", "GML1_HS_Walk_B", "GML1_HS_Toss_A", "GML1_HS_Toss_B", "GML1_HS_NckSnp_A", "GML1_HS_NckSnp_B", "GML1_HS_Rlease_A", "GML1_HS_Rlease_B", "GML1_MG_ToHS_A", "GML1_MG_ToHS_B", "gml1_mc_rd_atkps_b", "gml1_mc_rd_atkfr_a", "gml1_mc_rd_atkfr_a_B"] {
                let Some(e) = v.find(&format!("{n}.anim_pc")) else { println!("combat63 pair {n} NOT FOUND"); continue };
                let Ok(c) = sr_anim::sr2_pose::Sr2Clip::parse(n, &v.read(e).unwrap(), &rig) else { println!("combat63 pair {n} parse fail"); continue };
                let d = c.duration();
                let s: Vec<String> = [0.0, d * 0.5, d].iter().map(|&t| { let g = c.sample(&rig, t); format!("t{t:.2} pel {:?} head {:?}", (g[pel].w_axis.truncate() * 100.).round() / 100., (g[head].w_axis.truncate() * 100.).round() / 100.) }).collect();
                println!("combat63 pair {n} dur {d:.2} rootspeed {:.2} {}", c.root_speed, s.join(" | "));
            }
        }
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for t in ["melee", "Anim_Files"] {
                if let Ok(x) = inst.xtbl(t) {
                    for r in x.records() {
                        let name = r.get("Name").unwrap_or("");
                        let ln = name.to_ascii_lowercase();
                        if t == "melee" || ln.contains("grab") || ln.contains("shield") || ln.contains("hostage") || ln.contains("throw") { println!("combat63 {t} {name} | {}", r.get("AttackAnim").or(r.get("Filename")).unwrap_or("")); }
                    }
                }
            }
        }
    }

    /// fight65: dump the retail melee / AI / reaction tables to _engine_scratch/s65/fight65/x (evidence for FIGHT65).
    #[test]
    fn fight65_dump() {
        let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() else { println!("fight65: no install"); return };
        let out = std::path::PathBuf::from("../../_engine_scratch/s65/fight65/x");
        std::fs::create_dir_all(&out).unwrap();
        let mut n = 0;
        for f in ["melee.xtbl", "melee_styles.xtbl", "ai_rank_attribs.xtbl", "difficulty_levels.xtbl", "anim_reactions.xtbl", "ai_personalities.xtbl", "spawn_info_ranks.xtbl", "homies.xtbl", "human_firehose.xtbl", "character_types.xtbl", "combat_tricks_mp.xtbl", "weapon_class.xtbl", "anim_actions.xtbl", "Anim_Files.xtbl", "gameplay_constants.xtbl", "game.xtbl", "rank_reactions.xtbl", "stats.xtbl", "panic_reactions.xtbl", "damage_regions.xtbl", "pushback_general.xtbl", "anim_states.xtbl", "anim_triggers.xtbl"] {
            if let Some(d) = inst.read(f) { std::fs::write(out.join(f), d).unwrap(); n += 1; } else { println!("fight65: {f} missing"); }
        }
        println!("fight65 dump: {n} files");
    }

    /// melee73: retail evidence dump -> SaintsRow/_engine_scratch/s73/melee73: anim set tables (GML1/POL1/...), every
    /// combat clip's duration + root motion curve + limb extension (hands / feet in model space) every 2 frames.
    #[test]
    #[ignore]
    fn melee73_dump() {
        use std::fmt::Write as _;
        let out = std::path::PathBuf::from("../../../_engine_scratch/s73/melee73");
        std::fs::create_dir_all(&out).unwrap();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["GML_Life.xtbl", "effects.xtbl", "camera_shake.xtbl", "audio_banks.xtbl", "weapons.xtbl", "game_audio.xtbl"] {
                match inst.read(f) { Some(d) => { std::fs::write(out.join(f), d).unwrap(); println!("melee73 dump {f}"); } None => println!("melee73 dump {f} MISSING") }
            }
        }
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("melee73: no install"); return };
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let mut ls = String::new();
        for e in &v.entries { let l = e.name.to_ascii_lowercase(); if l.starts_with("gml1_mc") || l.starts_with("gml1_fl") || l.starts_with("gml1_1h") || l.contains("flnch") || l.contains("stgr") || l.contains("stag") || l.contains("_hit") || l.contains("react") || l.starts_with("gml1_mg") || l.starts_with("pol1") { let _ = writeln!(ls, "{}", e.name); } }
        std::fs::write(out.join("anims_list.txt"), ls).unwrap();
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("melee73: no rig"); return };
        let mut bl = String::new();
        for (i, b) in rig.bones.iter().enumerate() { let _ = writeln!(bl, "{i} {}", b.name); }
        std::fs::write(out.join("rig_bones.txt"), bl).unwrap();
        let find = |ns: &[&str]| ns.iter().find_map(|n| rig.find(n));
        let lh = find(&["L-Hand"]);
        let rh = find(&["R-Hand"]);
        let lf = find(&["L-Foot"]);
        let rf = find(&["R-Foot"]);
        let pel = find(&["Bip01 Pelvis", "Pelvis", "pelvis"]);
        println!("melee73 bones lh {lh:?} rh {rh:?} lf {lf:?} rf {rf:?} pel {pel:?}");
        let mut s = String::new();
        let extra = ["gml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_bhh", "gml1_mc_rd_flnch_upl", "gml1_mc_rd_flnch_upr"];
        let mut names: Vec<String> = CLIP_NAMES.iter().map(|s| s.to_string()).collect();
        for e in &v.entries { let l = e.name.to_ascii_lowercase(); if (l.starts_with("gml1_mc_rd") || l.starts_with("gml1_fl")) && l.ends_with(".anim_pc") { let n = e.name[..e.name.len() - 8].to_string(); if !names.iter().any(|x| x.eq_ignore_ascii_case(&n)) { names.push(n); } } }
        let _ = extra;
        for n in &names {
            let Some(e) = v.find(&format!("{n}.anim_pc")) else { let _ = writeln!(s, "CLIP {n} NOT FOUND"); continue };
            let Ok(c) = Sr2Clip::parse(n, &v.read(e).unwrap(), &rig) else { let _ = writeln!(s, "CLIP {n} PARSE FAIL"); continue };
            let d = c.duration();
            let (ax, ang) = c.anim.root_motion_rotation.to_axis_angle();
            let _ = writeln!(s, "CLIP {n} dur {d:.3} frames {:.1} rm {:?} rmrot {:.1} deg axis {:?} motion_keys {}", d * 30., c.anim.root_motion_translation, ang.to_degrees(), ax, c.anim.motion.as_ref().map_or(0, |m| m.pos_times.len()));
            let mut fr = 0.;
            while fr <= d * 30. + 0.01 {
                let t = fr / 30.;
                let m = c.anim.motion.as_ref().filter(|m| m.pos_times.len() >= 2).and_then(|m| m.position_at(t * sr_anim::TICKS_PER_SECOND)).unwrap_or(c.anim.root_motion_translation * (t / d.max(1e-3)));
                let g = c.sample(&rig, t);
                let p = |b: Option<usize>| b.map_or(Vec3::ZERO, |b| g[b].w_axis.truncate());
                let fm = |v: Vec3| format!("({:.2} {:.2} {:.2})", v.x, v.y, v.z);
                let _ = writeln!(s, "  f{fr:>4.0} rm {} pel {} lh {} rh {} lf {} rf {}", fm(m), fm(p(pel)), fm(p(lh)), fm(p(rh)), fm(p(lf)), fm(p(rf)));
                fr += 2.;
            }
        }
        std::fs::write(out.join("clips.txt"), s).unwrap();
        println!("melee73 dump done: {} clips", names.len());
    }

    /// melee76: retail finisher camera - do the combat clips animate the rig's Camera (53) / camTarget (52) bones?
    #[test]
    #[ignore]
    fn melee76_cam() {
        use std::fmt::Write as _;
        let out = std::path::PathBuf::from("../../../_engine_scratch/s76/melee76");
        std::fs::create_dir_all(&out).unwrap();
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("melee76: no install"); return };
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("melee76: no rig"); return };
        let cam = rig.find("Camera"); let tgt = rig.find("camTarget"); let pel = rig.find("Pelvis");
        println!("melee76 bones Camera {cam:?} camTarget {tgt:?}");
        let mut s = String::new();
        let mut names: Vec<String> = Vec::new();
        for e in &v.entries { let l = e.name.to_ascii_lowercase(); if (l.contains("_atkf") || l.contains("_mg_") || l.contains("_hs_") || l.contains("atkp")) && l.ends_with(".anim_pc") { names.push(e.name[..e.name.len() - 8].to_string()); } }
        names.sort();
        for n in &names {
            let Some(e) = v.find(&format!("{n}.anim_pc")) else { continue };
            let Ok(c) = Sr2Clip::parse(n, &v.read(e).unwrap(), &rig) else { let _ = writeln!(s, "CLIP {n} PARSE FAIL"); continue };
            let tb: Vec<usize> = c.anim.tracks.iter().enumerate().filter(|t| t.1.is_some()).map(|t| t.0).collect();
            let has = |b: Option<usize>| b.is_some_and(|b| tb.contains(&b));
            let d = c.duration();
            let _ = writeln!(s, "CLIP {n} dur {d:.3} frames {:.1} tracks {} cam_track {} tgt_track {}", d * 30., tb.len(), has(cam), has(tgt));
            if !(has(cam) || has(tgt)) { continue; }
            let mut fr = 0.;
            while fr <= d * 30. + 0.01 {
                let g = c.sample(&rig, fr / 30.);
                let p = |b: Option<usize>| b.map_or(Vec3::ZERO, |b| g[b].w_axis.truncate());
                let fm = |v: Vec3| format!("({:.2} {:.2} {:.2})", v.x, v.y, v.z);
                let _ = writeln!(s, "  f{fr:>4.0} cam {} tgt {} pel {}", fm(p(cam)), fm(p(tgt)), fm(p(pel)));
                fr += 3.;
            }
        }
        std::fs::write(out.join("cam.txt"), s).unwrap();
        println!("melee76 cam dump done: {} clips", names.len());
    }

    #[test]
    fn sr2combat57_sim() {
        let _ = env_logger::builder().is_test(true).try_init();
        let inst = sr_formats::sr2_tables::Sr2Install::find_default();
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("sr2combat57 sim: no rig"); return };
        let data = load_data(inst.as_ref(), &rig);
        println!("sr2combat57 sim: clips {}/{} moves {}", data.clips.iter().filter(|c| c.is_some()).count(), CLIP_NAMES.len(), data.moves.len());
        for (i, c) in data.clips.iter().enumerate() { println!("sr2combat57 sim: clip {} {:?}", CLIP_NAMES[i], c.as_ref().map(|c| (c.duration(), c.root_speed))); }
        for m in &data.moves { println!("sr2combat57 sim: move {} {} npc {} pl {} knock {} synched {} imp {:.3}-{:.3} window {:.3} combo {:.3} P {:?} S {:?}", m.name, CLIP_NAMES[m.clip], m.npc_dmg, m.pl_dmg, m.knock, m.synched, m.imp.0, m.imp.1, m.window, m.start_combo, m.next_p, m.next_s); }
        let mut w = World { data: Some(Box::new(data)), ..Default::default() };
        if let Some(inst) = inst.as_ref() && let Ok(x) = inst.xtbl("spawn_info_ranks") {
            let mut ranks = HashMap::new();
            for r in x.records() { if let (Some(n), Some(hp)) = (r.get("Name"), r.f32("Hit_Points")) { ranks.insert(n.to_ascii_lowercase(), Rank { hp, kd: r.f32("Knockdown_Points").unwrap_or(200.), mdm: r.f32("Melee_Damage_Modifier").unwrap_or(1.), ai: r.f32("rank_numeric").map_or(1, |v| v as usize) }); } }
            for p in ["snpc_doctor", "snpc_guards", "snpc_Carlos_Jail", "npc_doctor"] { println!("sr2combat57 sim: preset {p} rank {:?}", rank_of(inst, &ranks, p)); }
        }
        let p = w.player_idx();
        w.fighters.push(Fighter::new("tss01_$doctor", false, Vec3::new(0., 0., 0.9), std::f32::consts::PI));
        let dt = 1.0 / 60.0;
        let mut t = 0.0;
        let mut press = 0.0;
        while t < 12.0 {
            w.fighters[p].pos = Vec3::ZERO;
            press -= dt;
            if press <= 0.0 { press = 0.3; w.input.primary = true; }
            w.step(dt, None);
            for e in w.events.drain(..) { println!("sr2combat57 sim: t {t:.2} {e:?}"); }
            if w.fighters[1].dead && matches!(w.fighters[1].act, Act::Fall { .. }) && w.fighters[1].t >= w.clip_dur(w.fighters[1].clip) { break; }
            t += dt;
        }
        println!("sr2combat57 sim: doctor dead {} hp {} at t {t:.2}", w.fighters[1].dead, w.fighters[1].hp);
        // guard attacks the player
        w.fighters.push(Fighter::new("tss01_$guard", false, Vec3::new(3., 0., 0.), -std::f32::consts::FRAC_PI_2));
        let g = w.fighters.len() - 1;
        w.fighters[g].order = Order::Attack(PLAYER.into());
        t = 0.0;
        while t < 10.0 {
            w.fighters[p].pos = Vec3::ZERO;
            w.input.block = (2.0..4.0).contains(&t);
            w.step(dt, None);
            for e in w.events.drain(..) { println!("sr2combat57 sim: guard t {t:.2} {e:?}"); }
            t += dt;
        }
        println!("sr2combat57 sim: player hp {} guard pos {:?}", w.fighters[p].hp, w.fighters[g].pos);
    }
}

// ---- npc66 hooks (sr2_police66.rs police / guard AI; fight66 owns this file - keep tiny) ----
/// npc66: ranged hit (police gunfire): damage (no melee knockdown), NPC victims flinch, Damaged/Died events.
pub(crate) fn damage66(victim: &str, amount: f32, by: &str) {
    if victim == PLAYER && std::env::var("STILWATER_QA_GOD68").is_ok_and(|v| v.trim() == "1") { return; } // s68: QA only - player takes no gun damage (route tests)
    with(|w| {
        let Some(v) = w.idx(victim) else { return };
        let by = by.to_ascii_lowercase();
        let w_apos91 = w.idx(&by).map(|j| w.fighters[j].pos); // rag91
        let f = &mut w.fighters[v];
        if f.dead || f.invuln { return; }
        let dmg = amount * f.dmg_mult * if f.player { tw70("dmg_recv_mult", 1.0) } else { 1.0 }; // combat70: damage received tweak (gunfire)
        f.hp = (f.hp - dmg).max(0.);
        f.since_hit = 0.;
        f.last_attacker = Some(by.clone());
        let dead = f.hp <= 0.;
        let back91 = if crate::sr2_rag91::on() { let fw = f.fwd(); let ap = w_apos91; ap.is_none_or(|a| Vec3::new(a.x - f.pos.x, 0., a.z - f.pos.z).dot(fw) >= 0.) } else { true }; // rag91: shot from behind -> falls forward (was always back)
        let h102 = !f.player && crate::sr2_npc102::hit(&f.name, w_apos91, f.pos, f.yaw, dead); // npc102: armed gunman -> retail weapon-group bullet flinch
        if dead { f.dead = true; f.on_back = back91; f.start(Act::Fall { dead: true }, if back91 { C_FALL_BK } else { C_FALL_FR }); }
        else if !f.player && !f.no_flinch && !f.busy() && !h102 { f.start(Act::Flinch, C_FLINCH[0]); }
        let name = f.name.clone();
        w.events.push(Event::Damaged { name: name.clone(), amount: dmg, by: Some(by.clone()) });
        if dead { w.events.push(Event::Died { name, killer: Some(by) }); }
    });
}
/// npc66: turn a fighter (engine yaw) - police aiming at the player.
pub(crate) fn face66(name: &str, yaw: f32) { set(name, |f| f.yaw = yaw); }
/// npc66: current AI order + whether the fighter is busy (attack/flinch/down) or dead.
/// npc69: (clip time, clip length) while this NPC plays a melee attack (police66 swaps the punch for the retail nightstick swing).
pub(crate) fn attack69(name: &str) -> Option<(f32, f32)> { with(|w| w.idx(name).and_then(|i| { let f = &w.fighters[i]; matches!(f.act, Act::Attack { .. }).then(|| (f.t, w.clip_dur(f.clip))) })) } // npc69
/// combat70: API for world70 (sr2_police66) / mission natives: the melee weapon an NPC fights with ("nightstick"; "" / "unarmed" = fists).
/// Unknown weapons fall back to fists (only the nightstick melee.xtbl set is wired). Call after sr2_combat::add.
pub(crate) fn set_melee_weapon(name: &str, weapon: &str) {
    let w = weapon.trim().to_ascii_lowercase();
    let w = (combat70_on() && w == "nightstick").then_some(w);
    set(name, |f| { if f.weapon70 != w { log::info!("combat70: {} melee weapon {:?}", f.name, w); } f.weapon70 = w; });
}
/// combat70: current melee weapon of a fighter.
pub(crate) fn melee_weapon70(name: &str) -> Option<String> { with(|w| w.idx(name).and_then(|i| w.fighters[i].weapon70.clone())) }
/// combat70: API for story70 (retail inv_weapon_add_temporary / inv_weapon_add): put a weapons.xtbl gun in the player's hands
/// (e.g. "AR200_ss03" on the tss01 boat, "glock"). "" / "unarmed" = holster. True = accepted (STILWATER_GUN70 on).
pub(crate) fn give_player_gun69(name: &str) -> bool { crate::sr2_gun70::give(name, true) }
/// combat70: permanent weapon (reserve ammo 4 magazines GUESSED) / remove / current.
pub(crate) fn give_player_gun70(name: &str) -> bool { crate::sr2_gun70::give(name, false) }
pub(crate) fn remove_player_gun70() { crate::sr2_gun70::remove(); }
pub(crate) fn player_gun70() -> Option<String> { crate::sr2_gun70::current() }
/// combat70: living non-player fighters for the gun hit test: (name, engine feet, party member of the player).
pub(crate) fn targets70() -> Vec<(String, Vec3, bool)> { with(|w| w.fighters.iter().filter(|f| !f.player && !f.dead).map(|f| (f.name.clone(), f.pos, f.friend)).collect()) }
pub(crate) fn state66(name: &str) -> Option<(Order, bool)> { with(|w| w.idx(name).map(|i| (w.fighters[i].order.clone(), w.fighters[i].busy()))) }

// melee77: DOWN77 checks on the real retail data (run with env STILWATER_DOWN77=1): cargo test melee77_down -- --ignored --nocapture
#[cfg(test)]
mod melee77_tests {
    use super::*;
    fn world77() -> Option<World> {
        let inst = sr_formats::sr2_tables::Sr2Install::find_default();
        let rig = crate::sr2_peds::load_rig2()?;
        let mut w = World::default();
        w.data = Some(Box::new(load_data(inst.as_ref(), &rig)));
        w.fighters.push(Fighter::new(PLAYER, true, Vec3::ZERO, 0.));
        Some(w)
    }
    fn run(w: &mut World, secs: f32) { let mut t = 0.; while t < secs { w.step(1. / 30., None); t += 1. / 30.; } }
    #[test]
    #[ignore]
    fn melee77_down() {
        println!("melee77 down77_on {} combat69_on {}", down77_on(), combat69_on());
        let Some(mut w) = world77() else { println!("melee77: no data"); return };
        // 1) LMB with an enemy lying BEHIND the player (1.2 m) -> prone stomp lands
        let mut e = Fighter::new("e1", false, Vec3::new(0., 0., -1.2), 0.); e.act = Act::Down; e.clip = C_DOWN_BK; w.fighters.push(e);
        w.input.primary = true;
        run(&mut w, 1.2);
        let e = &w.fighters[1];
        println!("melee77 T1 behind: player yaw {:.0} e1 hp {:.0} act {:?}", w.fighters[0].yaw.to_degrees(), e.hp, e.act);
        // 2) combo punch over a lying enemy (nobody standing) -> begin_attack swaps to the prone move
        let mut w = world77().unwrap();
        let mut e = Fighter::new("e2", false, Vec3::new(0.5, 0., 1.0), 0.); e.act = Act::Down; e.clip = C_DOWN_BK; w.fighters.push(e);
        let p2 = w.move_idx("punch2R").unwrap();
        w.begin_attack(0, p2);
        let nm = match w.fighters[0].act { Act::Attack { mv, .. } => w.data.as_ref().unwrap().moves[mv].name.clone(), a => format!("{a:?}") };
        run(&mut w, 1.2);
        println!("melee77 T2 combo: player move {nm} e2 hp {:.0} act {:?}", w.fighters[1].hp, w.fighters[1].act);
        // 3) VICT77: a finisher victim whose attacker is idle, 70 % into its clip -> Down
        let mut w = world77().unwrap();
        let vc = w.data.as_ref().unwrap().moves[w.move_idx("finish1L").unwrap()].victim.unwrap_or(C_FALL_BK);
        let mut e = Fighter::new("e3", false, Vec3::new(0., 0., 0.9), 0.); e.act = Act::Victim; e.clip = vc; e.last_attacker = Some(PLAYER.into()); w.fighters.push(e);
        let d = w.clip_dur(vc); w.fighters[1].t = VICT_T77 + 0.05;
        run(&mut w, 0.1);
        println!("melee77 T3 victim: clip dur {d:.2} e3 act {:?}", w.fighters[1].act);
        let ok3 = w.fighters[1].act == Act::Down || !down77_on();
        assert!(ok3, "VICT77 failed");
    }
}

/// wheel83: player holds a hostage (Q then lets go instead of opening the weapon radial). try_borrow: never panics mid-frame.
pub(crate) fn holding83() -> bool { WORLD.with(|w| w.try_borrow().is_ok_and(|w| w.holding)) } // wheel83

// buddy86d: party member downed / revive (retail follower_is_unconscious: a follower at 0 hp lies unconscious and can be revived;
// bleed-out -> real death). Called by sr2_buddy86 only.
/// buddy86d: a party member just died -> unconscious instead (not dead, invulnerable, stays lying). false = no such fighter.
pub(crate) fn down86(name: &str) -> bool {
    with(|w| {
        let Some(i) = w.idx(name) else { return false };
        let f = &mut w.fighters[i];
        f.dead = false; f.invuln = true; f.hp = 0.;
        match f.act { Act::Fall { .. } | Act::Down | Act::Victim => f.act = Act::Fall { dead: true }, _ => { f.on_back = true; f.start(Act::Fall { dead: true }, C_FALL_BK); } }
        true
    })
}
/// buddy86d: player revived the unconscious party member: gets up with half health (GUESSED).
pub(crate) fn revive86(name: &str) { set(name, |f| { f.invuln = false; f.dead = false; f.hp = (f.max_hp * 0.5).max(1.); let c = if f.on_back { C_GETUP_BK } else { C_GETUP_FR }; f.start(Act::GetUp, c); }); }
/// buddy86d: unconscious party member bled out -> dead (stays lying; sr2_mission sees is_dead -> on_death).
pub(crate) fn kill86(name: &str) { set(name, |f| { f.invuln = false; f.dead = true; f.hp = 0.; f.act = Act::Fall { dead: true }; }); }
/// grab89: the fighter is a hostage (grabbed / held / being thrown).
pub(crate) fn held89(name: &str) -> bool { with(|w| w.idx(name).is_some_and(|i| w.fighters[i].act == Act::Held)) } // grab89
