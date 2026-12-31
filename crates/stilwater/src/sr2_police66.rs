//! npc66 (session 66): SR2 police / prison guard AI for mission characters of Team Police (npc_prison, npc_cop, ...).
//! RETAIL DATA (dumps _engine_scratch/s65/fight65/x, s66/npc66/x, s64/story64/x/tss01.cts):
//! - presets npc_prison / npc_cop: Team Police, AI 'police normal' (RetaliateWhenAttacked 1, UseCover .5, MeleeReaction DoNothing),
//!   Spawn_Info_Rank Patrolman: 350 hp, police loadout melee 100 % (nightstick 50 / pepper_spray 25 / stun_gun 25),
//!   firearm 100 % (glock 70 / pump_action_shotgun 30), thrown 15 % flashbang.
//! - weapons.xtbl glock: Player_Damage 75, AI_Range_Max 50, Refire_Delay 150 ms, Magazine 12, NPC_Spread_Max 4 / Min 0.6,
//!   NPC_Combat_Ready_MS 2000, NPC_Fire_Sound GLOCK_FIRE_NPC, Reload_Sound GLOCK_RELOAD; shotgun Player_Damage 55, AI_Range_Max 7,
//!   PUMPGUN_FIRE_NPC; nightstick Melee_Range 1.8.
//! - ai_rank_attribs rank 1: detection cone far 40 m / 120 deg, near 8 m / 240 deg, Weapon_lock_on_time 6 s.
//! - tss01.cts guards: +AttackPlayerOnSight, +Leash distance, +Hit points, +Item "nightstick" (key/roof guards), +Hearing distance;
//!   tss01.lua courtyard guards wander_start r 5 + npc_weapon_spread(4.0) -> they shoot.
//! BEHAVIOUR: Calm (wander / post) -> Alert (sees the player on AttackPlayerOnSight, a colleague in combat within hearing,
//! or a player crime in sight; persona 'threat - alert') -> Combat: gunners stand + aim (PML1 Pistol group 'stand ready'
//! gml1_ps_rd) and fire bursts (gml1_ps_rd_fire + GLOCK_FIRE_NPC) inside AI_Range_Max, step in when out of range (leash
//! clamps the chase), pistol-whip / melee when the player is in melee range, reload after the magazine.
//! Melee-only cops (+Item nightstick) fight in sr2_combat melee. Lost the player 15 s -> back to post.
//! GUESSED (marked): no line of sight test (same floor |dy| < 3 m), burst cadence, hit chance from spread vs a 0.45 m body,
//! +Item = the only weapon, hearing default 30 m, no weapon mesh in the hand yet.
//! STILWATER_NPC66=0 = old (npc65 alert -> fists).
use glam::{Mat4, Quat, Vec3};
use mlua::{MultiValue, Value};
use sr_anim::sr2_pose::Sr2Clip;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NPC66").map_or(true, |v| v.trim() != "0"))
}

/// npc67 (session 67): STILWATER_NPC67 (default OFF = npc66 behaviour; =1 on, NOT yet verified in a game run). User s67: "These cops are acting weird".
/// - perception + firing by a static-world LINE OF SIGHT raycast (eye 1.6 m -> player chest) instead of 'same floor |dy| < 3 m'
///   (yard: cy02/07/08/09 stood 9-11 m below the player on the stairs and never fired, they walked at the player forever);
/// - police in combat share the target (a colleague who sees the player keeps the group in combat: no combat/lost flapping);
/// - gunners hold a firing position at a GUESSED preferred distance (glock 12 m, shotgun 5 m) instead of walking onto the
///   player, re-position when they lose LOS, strafe sideways now and then while shooting (GUESSED cadence), run-and-gun;
/// - retail npc_refire_delay (glock 400-900 ms, shotgun 1500-2500 ms), shotgun Magazine_Size 8, difficulty Normal
///   Damage_Received_Mult 0.75 (fight65 DIFF_RECV65) on police gunfire too;
/// - retail weapon meshes in the hand (cs_pistol / cs_shotgun / cs_nightstick, rig tag r-hand = R-HandProp), retail stance and
///   run-and-gun clips per weapon group, body turned at the player while moving (strafe clip by direction = no sliding);
/// - muzzle flash + tracer cards (GUESSED look: retail muzz_handgun_nl / gun_tracer effects not decoded).
pub(crate) fn on67() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_NPC67").map_or(true, |v| v.trim() != "0")) // npc69: default ON (=0 = npc66 path), verify jobs 8122/8123/8125
}
const EYE67: f32 = 1.6; // GUESSED eye height
/// npc71: STILWATER_NPC71=0 = npc69/world70 combat (single eye->chest LOS ray, cts leash also in combat, random reposition points).
/// ON: LOS = any of head / chest / hip seen from the eye or a 0.4 m side peek (a stair edge or railing hid the chest -> the yard
/// guards in user71 shot 4 never fired); firing spots chosen from tested candidates (line of fire required, cover preferred by
/// half the cops = retail 'police normal' UseCover .5, spread around the player = flanking, away from colleagues); cts +Leash
/// widened x3 (min 12 m) while in combat (GUESSED: retail leashed guards still reach a firing spot); re-evaluate when the
/// player moved > 5 m; hostile police that see the player within 15 m join in (GUESSED).
pub(crate) fn on71() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on67() && std::env::var("STILWATER_NPC71").map_or(true, |v| v.trim() != "0"))
}
/// npc72: STILWATER_NPC72 (default ON with NPC71, =0 = npc71 spot picking). User s72 'STILL weird NPC behavior especially in combat';
/// job 8560: firing spots were picked without asking whether the cop can walk there (guard5 / cy07 'no path' / 'wedged -> sidestep'
/// loops, cop standing in the hold). Now: spots that are a straight walk from the cop are preferred (+3 score for a path-only spot),
/// and a cop whose steering gives up on its spot (nav72 hold: unreachable / wedged) without a line of fire picks another spot at once
/// (the given-up spot +8) instead of standing there staring. GUESSED (retail navmesh-backed cover/firing-position search not decoded).
const NOLOS72: f32 = 5.0; // GUESSED
const UNLEASH72: f32 = 40.0; // GUESSED
pub(crate) fn on72() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on71() && std::env::var("STILWATER_NPC72").map_or(true, |v| v.trim() != "0"))
}
/// npc73: STILWATER_LOCO73 (default OFF, =1 = on; needs NPC67). User s72 'cops outside still act weird, sometimes gliding'.
/// Old: moving gunners played gml1_*_rd_runfr_* (run-and-FIRE clips) at clip speed whatever the ground speed (2.5 m/s steps on a
/// 4+ m/s clip), only the nearest of 4 clips (45 deg off on diagonals), nightstick cops played gml1_1h_rd_run in EVERY direction
/// (back-pedalling = moonwalk), a moving gunner with aim_w < 1 blended the forward base walk of the fighter yaw while the body was
/// turned at the player (side-gliding), bodies snapped to face the player in one frame.
/// Now (retail GML1.xtbl / POL1.xtbl skeleton-set states): Pistol 'walk ready'/'run ready' (+left/right/back) = gml1_ps_rd_walk*/
/// gml1_ps_rd_jog*, Shot Gun = gml1_ak_rd_walk*/gml1_ak_rd_jog*, POL1 Melee 'walk ready' = pol1_mc_rd_walk (+ gml1_mc_rd_walk_lft/
/// rgt/bck, GUESSED for the sides); direction blend of the 2 nearest clips by their real root-motion angle, walk/jog blend by speed,
/// one shared phase advanced by ground speed / blended stride (feet locked to the ground), MoveTo speeds = the clips' root speeds,
/// rendered yaw turns at 10/s (sr2_combat rate) instead of snapping, a nightstick cop running in from > 4 m uses the base run
/// (facing the run direction, retail Default 'run'). glide73 log: |ground velocity - anim root velocity| per cop (always logged).
pub(crate) fn on73() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on67() && std::env::var("STILWATER_LOCO73").map_or(true, |v| v.trim() != "0") /* coord74: ON, glide 68->44 % job 9020 */) // default OFF: not verified on the user path (wrap-up 18:2xZ)
}
/// npc73: retail ready-locomotion sets [fwd, left, back, right] (GML1.xtbl Pistol / Shot Gun, POL1.xtbl Melee 'walk ready')
const PS_WALK73: [&str; 4] = ["gml1_ps_rd_walk", "gml1_ps_rd_walk_lft", "gml1_ps_rd_walk_bck", "gml1_ps_rd_walk_rgt"];
const PS_JOG73: [&str; 4] = ["gml1_ps_rd_jog", "gml1_ps_rd_jog_lft", "gml1_ps_rd_jog_bck", "gml1_ps_rd_jog_rgt"];
const AK_WALK73: [&str; 4] = ["gml1_ak_rd_walk", "gml1_ak_rd_walk_lft", "gml1_ak_rd_walk_bck", "gml1_ak_rd_walk_rgt"];
const AK_JOG73: [&str; 4] = ["gml1_ak_rd_jog", "gml1_ak_rd_jog_lft", "gml1_ak_rd_jog_bck", "gml1_ak_rd_jog_rgt"];
const MC_WALK73: [&str; 4] = ["pol1_mc_rd_walk", "gml1_mc_rd_walk_lft", "gml1_mc_rd_walk_bck", "gml1_mc_rd_walk_rgt"];
/// npc73: sr2_combat base locomotion (Sr2PedClips male set) for the glide estimate of cops on the base path
const BASE73: [&str; 3] = ["gml1_bs_walk", "gml1_bs_run", "gml1_bs_sprint"];
const TURN73: f32 = 10.0; // GUESSED (= sr2_combat yaw rate)
const CHEST67: f32 = 1.2; // GUESSED target height
const DIFF_RECV67: f32 = 0.75; // difficulty_levels.xtbl SP Normal Damage_Received_Mult (fight65 DIFF_RECV65)
/// npc67 clip files per weapon (names from anims.vpp_pc; group -> file mapping GUESSED from the retail names)
const CLIPS67: &[&str] = &["gml1_ps_rd", "gml1_ps_rd_fire", "gml1_ps_rd_rload", "gml1_ps_rd_runfr", "gml1_ps_rd_runfr_bck", "gml1_ps_rd_runfr_lft", "gml1_ps_rd_runfr_rgt",
    "gml1_ak_rd", "gml1_sg_rd_fire", "gml1_sg_rd_rload", "gml1_ak_rd_runfr", "gml1_sg_rd_runfr_bck", "gml1_sg_rd_runfr_lft", "gml1_sg_rd_runfr_rgt",
    "gml1_1h_rd", "gml1_1h_rd_run", "gml1_1h_rd_attk_a", "gml1_1h_sd"];

/// npc86c: retail CML1 (npc_cop / snpc_guards Anim_Set) pistol / rifle / shotgun stand + crouch clips (anims.vpp_pc names, ls_anims.txt)
/// and the GML1 crouch set for GML1 gunmen.
const CLIPS86: &[&str] = &["cml1_ps_rd", "cml1_ps_rd_fire", "cml1_ps_rd_rload", "cml1_ak_rd", "cml1_sg_rd_fire", "cml1_sg_rd_rload",
    "cml1_ps_cr", "cml1_ps_cr_fire", "cml1_ps_cr_rload", "cml1_ak_cr", "cml1_sg_cr_fire", "cml1_sg_cr_rload",
    "gml1_ps_cr", "gml1_ps_cr_fire", "gml1_ak_cr", "gml1_ak_cr_fire", "gml1_ak_cr_rload",
    "gml1_ps_rd_whip", "gml1_ak_rd_whip", "cml1_ps_rd_whip", "cml1_ak_rd_whip"]; // finish86d: retail 'melee' action (pistol whip / rifle butt)
const SEE_FAR: f32 = 40.0; // ai_rank_attribs Detection_cone_length_far
const SEE_FAR_DEG: f32 = 120.0;
const SEE_NEAR: f32 = 8.0;
const LOCK_ON_T: f32 = 6.0; // Weapon_lock_on_time
const FLOOR_DY: f32 = 3.0; // GUESSED: same floor (no LOS test)
const HEAR_DEFAULT: f32 = 30.0; // GUESSED
const LOSE_T: f32 = 15.0; // GUESSED
const BODY_R: f32 = 0.25; // npc69: half body width (GUESSED)

#[derive(Clone, Copy, Debug, PartialEq)]
enum Gun { None, Glock, Shotgun }
impl Gun {
    // (Player_Damage, AI_Range_Max, magazine, fire cue, reload cue, spread max, spread min)
    fn stats(self) -> (f32, f32, u32, &'static str, &'static str, f32, f32) {
        match self {
            Gun::Glock => (75., 50., 12, "GLOCK_FIRE_NPC", "GLOCK_RELOAD", 4.0, 0.6),
            Gun::Shotgun => (55., 7., 8, "PUMPGUN_FIRE_NPC", "PUMPGUN_RELOAD", 2.0, 1.0), // weapons.xtbl Magazine_Size 8
            Gun::None => (0., 0., 0, "", "", 0., 0.),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum St { Calm, Alert(f32), Combat }

#[derive(Clone, Debug)]
struct Cop {
    gun: Gun,
    melee: String,
    st: St,
    post: Vec3,
    seen_t: f32,
    combat_t: f32,
    burst: u32,
    next: f32,
    ammo: u32,
    reload: f32,
    fire_t: f32,
    aim_w: f32,
    shots: u32,
    hits: u32,
    applied: bool,
    // npc67
    move_t: f32,
    anim_t: f32,
    vel: Vec3,
    last: Option<Vec3>,
    los: bool,
    // npc69: cts +Leash distance (firing positions stay inside it), colleague re-alert cooldown after 'lost the player'
    leash: Option<f32>,
    cool: f32,
    // npc71: cts leash (not a script npc_leash_to_nav) -> widened while in combat; prefers cover spots (retail UseCover .5);
    // candidate firing spots (physics answers), player position at the last reposition decision, chosen spot
    cts_leash: bool,
    leash71: bool,
    cover71: bool,
    cand_t: f32,
    pp71: Vec3,
    spot71: Option<Vec3>,
    nolos_t: f32,
    /// npc72: firing spot the steering gave up on (unreachable / wedged) -> scored down at the next pick
    bad72: Option<Vec3>,
    /// npc72: leash dropped to UNLEASH72 m after NOLOS72 s in combat without a line of fire (advance instead of staring)
    unleash72: bool,
    /// npc73: ready-locomotion phase (0..1), rendered yaw, anim root velocity this frame (None = base path), glide sample pos
    ph73: f32,
    yaw73: Option<f32>,
    av73: Option<Vec3>,
    gl_last: Option<Vec3>,
    /// npc75: smoothed ground velocity for glide73 (per-frame zigzag of the steering = same lag as k.vel / the anim)
    pv75: Vec3,
    av75: Vec3, // npc76: anim root velocity smoothed like pv75 (fair compare: a walk start/stop is not a glide)
    /// npc86c AIM86C: smoothed measured spine / chest corrections (rig model space) that put the drawn barrel on the player
    aim86c: Option<(Quat, Quat)>,
    /// npc86c: chosen firing spot has low cover toward the player; crouch weight (0 stand .. 1 crouched behind it)
    cov86: bool,
    cw86: f32,
}

#[derive(Clone, Debug, Default)]
struct Flags { on_sight: bool, leash: Option<f32>, hp: Option<f32>, item: Option<String>, hear: Option<f32> }

struct Loaded {
    teams: HashMap<String, String>,
    sets75: HashMap<String, String>, // npc75: preset -> retail character Anim_Set (npc_cop -> CML1)
    flags: HashMap<String, Flags>,
    clips: HashMap<&'static str, Arc<Sr2Clip>>,
}

#[derive(Default)]
struct World {
    rx: Option<std::sync::mpsc::Receiver<Loaded>>,
    data: Option<Loaded>,
    cops: HashMap<String, Cop>,
    spread: HashMap<String, f32>,
    crimes: Vec<String>,
    last_player: Option<Vec3>,
    player_speed: f32,
    /// GUESSED: AttackPlayerOnSight only once the player is a known hostile (first police fight / crime / scripted attack);
    /// otherwise the ward guards would open fire at mission start before the doctor scene.
    hostile: bool,
    rng: u64,
    log_t: f32,
    // npc67: LOS answers (physics pass), requests for the next one, muzzle flashes / tracers, weapon matrices (engine)
    los: HashMap<String, bool>,
    los_req: Vec<(String, Vec3, Vec3)>,
    fx: Vec<Fx67>,
    hands: HashMap<String, Mat4>,
    group_seen: bool,
    t67: f32,
    // npc69: cops riding a mission vehicle (riders[0] = driver, GUESSED proxy for retail seat 0) -> no walking; drivers don't shoot
    riders: HashMap<String, bool>,
    /// world70: player's group size (player + live followers) for the retail Attacker_advantage = attackers - group
    party70: usize,
    /// npc71: firing-spot candidates to test (cop, candidate feet points, player feet) and the answers (point, los, cover)
    cand_req: Vec<(String, Vec<Vec3>, Vec3)>,
    cand: HashMap<String, (f32, Vec<(Vec3, bool, bool, bool)>)>, // npc72: + straight-walk reachable from the cop
    /// npc73: frame dt for pose(), glide73 stats (window, total): moving time, glide time (|dv| > 0.5), sum |dv| dt, max, standing-slide time
    dt73: f32,
    gl73: [Gl73; 2],
    gl_cop73: HashMap<String, f32>,
    dbg_t73: f32,
    /// npc75: cops whose character Anim_Set is CML1
    cml75: std::collections::HashSet<String>,
    /// npc76 SET76: mission NPC name -> retail character Anim_Set (io.chars count when built, map)
    set76: (usize, HashMap<String, String>),
    /// npc77 RELOAD77: (Io address, chars count) last checked, mission|presets key of the loaded data
    id77: (usize, usize),
    key77: String,
    /// npc86c: diag per cop (stuck / aim) + QA cam state
    d86: HashMap<String, D86>,
    d86_t: f32,
    cam86: (f32, usize),
}

/// npc86c diag: last progress sample, stuck time, aim error sums
#[derive(Default, Clone)]
struct D86 { at: Vec3, t: f32, stuck: f32, mov: f32, aim_n: u32, aim_sum: f32, aim_max: f32, yaw_sum: f32, pit_sum: f32, fired: u32, reloads: u32 }

#[derive(Default, Clone, Copy)]
struct Gl73 { mov: f32, bad: f32, sum: f32, max: f32, slide: f32, n: u32, busy75: f32, base75: f32, loco75: f32 } // npc75: glide time by source (busy action / base set / loco73)

#[derive(Clone, Debug)]
struct Fx67 { a: Vec3, b: Vec3, age: f32, flash: bool, sg: bool, rot: f32 } // npc86c: + shotgun, card rotation

thread_local! { static W: RefCell<World> = RefCell::new(World { rng: 0x2545f4914f6cdd1d, ..Default::default() }); }
fn with<R>(f: impl FnOnce(&mut World) -> R) -> R { W.with(|w| f(&mut w.borrow_mut())) }
impl World {
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13; self.rng ^= self.rng >> 7; self.rng ^= self.rng << 17;
        (self.rng >> 11) as f32 / (1u64 << 53) as f32
    }
}

fn load(rig: sr_anim::Rig, presets: Vec<String>, mission: String) -> Loaded {
    let mut teams = HashMap::new();
    let mut flags = HashMap::new();
    let mut sets75 = HashMap::new();
    if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
        for p in &presets {
            // npc75: <preset>_pre Character -> <character>_cha Anim_Set (retail npc_cop / snpc_guards = CML1)
            let ch = inst.xtbl(&format!("{p}_pre")).ok().and_then(|x| x.records().first().and_then(|r| r.str("Character").map(|s| s.to_string()))).unwrap_or_else(|| p.clone());
            if let Ok(x) = inst.xtbl(&format!("{ch}_cha")) && let Some(set) = x.records().first().and_then(|r| r.str("Anim_Set").map(|s| s.trim().to_ascii_uppercase())) {
                log::info!("npc75: preset {p} character {ch} Anim_Set {set}");
                sets75.insert(p.to_ascii_lowercase(), set);
            }
        }
        if set76() { load_sets76(&inst, &rig, &sets75); } // npc76
        for p in presets {
            if let Ok(x) = inst.xtbl(&format!("{p}_pre")) && let Some(r) = x.records().first() {
                teams.insert(p.to_ascii_lowercase(), r.str("Team").unwrap_or("").to_ascii_lowercase());
            }
        }
        if let Some(d) = inst.read(&format!("{mission}.cts")) && let Ok(c) = sr_cutscene::parse(&d) {
            for ch in c.scene().characters {
                let mut f = Flags::default();
                for dv in ch.extra.attributes.iter().chain(&ch.extra.fields) {
                    let k = dv.key.to_ascii_lowercase();
                    let num = dv.value.as_number().or_else(|| dv.value.as_text().and_then(|t| t.trim().parse().ok()));
                    match k.as_str() {
                        "attackplayeronsight" => f.on_sight = true,
                        "leash distance" => f.leash = num,
                        "hit points" => f.hp = num,
                        "item" => f.item = dv.value.as_text().map(|t| t.to_ascii_lowercase()),
                        "hearing distance" => f.hear = num,
                        _ => {}
                    }
                }
                flags.insert(ch.name.to_ascii_lowercase(), f);
            }
        }
    }
    let mut clips = HashMap::new();
    if let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
        for (k, f) in [("ready", "gml1_ps_rd"), ("fire", "gml1_ps_rd_fire"), ("reload", "gml1_ps_rd_rload")] {
            let c = v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(f, &d, &rig).ok()).filter(|c| c.anim.ticks > 0);
            if let Some(c) = c { clips.insert(k, Arc::new(c)); }
        }
        if on67() {
            for f in CLIPS67.iter().chain(if npc86() { CLIPS86 } else { &[] }) { // npc86c: + retail CML1 stand / crouch weapon clips
                let c = v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(f, &d, &rig).ok()).filter(|c| c.anim.ticks > 0);
                match c { Some(c) => { clips.insert(*f, Arc::new(c)); } None => log::warn!("npc67: clip {f} missing") }
            }
        }
        if on67() {
            // npc73: retail ready-locomotion clips (+ base set for the glide estimate), root-motion vectors logged
            for f in PS_WALK73.iter().chain(&PS_JOG73).chain(&AK_WALK73).chain(&AK_JOG73).chain(&MC_WALK73).chain(&BASE73) {
                let c = v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(f, &d, &rig).ok()).filter(|c| c.anim.ticks > 0);
                match c {
                    Some(c) => {
                        let r = c.anim.root_motion_translation;
                        log::info!("npc73: clip {f} dur {:.3} s root ({:.3} {:.3} {:.3}) speed {:.2} m/s", c.duration(), r.x, r.y, r.z, c.root_speed);
                        clips.insert(*f, Arc::new(c));
                    }
                    None => log::warn!("npc73: clip {f} missing"),
                }
            }
        }
    }
    let os = flags.values().filter(|f| f.on_sight).count();
    log::info!("npc66: police data: {} presets {:?}, {mission}.cts {} chars ({os} AttackPlayerOnSight), clips {:?}", teams.len(), teams, flags.len(), clips.keys().collect::<Vec<_>>());
    if cml75() && let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() && let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) {
        // npc75: retail CML1 base set (Sr2PedClips for sr2_mission / sr2_combat npc_frame) + the ready-locomotion clips
        use sr_anim::sr2_pose::Sr2PedState as S;
        let get = |f: &str| v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(f, &d, &rig).ok()).filter(|c| c.anim.ticks > 0);
        let mut set = sr_anim::sr2_pose::Sr2PedClips::default();
        for (st, f) in [(S::Idle, CML_SD75), (S::Walk, CML_BASE75[0]), (S::Run, CML_BASE75[1]), (S::Sprint, CML_BASE75[2])] {
            match get(f) { Some(c) => { log::info!("npc75: base {st:?} = {f} speed {:.2} m/s dur {:.2}", c.root_speed, c.duration()); set.clips.insert(st, vec![c]); } None => log::warn!("npc75: clip {f} missing") }
        }
        let _ = CML_SET75.set(set);
        for f in CML_BASE75.iter().chain(&CML_PS_WALK75).chain(&CML_PS_JOG75).chain(&CML_AK_WALK75).chain(&CML_AK_JOG75).chain(&CML_MC_WALK75) {
            if clips.contains_key(f) { continue; }
            match get(f) { Some(c) => { log::info!("npc75: clip {f} dur {:.3} speed {:.2} m/s", c.duration(), c.root_speed); clips.insert(*f, Arc::new(c)); } None => log::warn!("npc75: clip {f} missing") }
        }
    }
    Loaded { teams, sets75, flags, clips }
}

static SPREAD69: std::sync::Mutex<Option<HashMap<String, f32>>> = std::sync::Mutex::new(None);
/// shoot86: npc_weapon_spread multiplier + last drawn muzzle (engine) for the boat / heli gunners (sr2_shoot86).
pub(crate) fn spread86(n: &str) -> Option<f32> { spread_of(n) } // shoot86
pub(crate) fn clip86(rig: &sr_anim::Rig, clip: &str, t: f32) -> Option<Vec<(Quat, Vec3)>> { with(|w| { let c = w.data.as_ref()?.clips.get(clip)?; Some(c.sample_local_trs(rig, t % c.duration().max(1e-3))) }) } // shoot86: retail rifle ready stance for the seated gunners
pub(crate) fn hand86(n: &str) -> Option<Vec3> { with(|w| w.hands.get(n).map(|m| m.w_axis.truncate())) } // shoot86
fn spread_of(n: &str) -> Option<f32> { SPREAD69.lock().unwrap().as_ref().and_then(|m| m.get(n).copied()) }

type Reg<'a> = &'a dyn Fn(&str, Box<dyn Fn(&mlua::Lua, MultiValue) -> mlua::Result<MultiValue>>) -> mlua::Result<()>;

/// Lua natives (registered from sr2_npc65::natives): npc_weapon_spread(npc, spread).
pub(crate) fn natives(reg: Reg) -> mlua::Result<()> {
    if !on() { return Ok(()); }
    with(|w| { w.cops.clear(); w.spread.clear(); w.crimes.clear(); w.hostile = false; });
    *SPREAD69.lock().unwrap() = None;
    reg("npc_weapon_spread", Box::new(|_, a| {
        let who = match a.get(0) { Some(Value::String(s)) => Some(s.to_string_lossy().to_string()), _ => None };
        let v = match a.get(1) { Some(Value::Number(n)) => Some(*n as f32), Some(Value::Integer(n)) => Some(*n as f32), _ => None };
        // npc69: global, not the thread-local World (8122: cy01 fired with the base spread although tss01_courtyard_setup ran)
        if let (Some(who), Some(v)) = (who, v) { log::info!("npc69: npc_weapon_spread {who} {v}"); SPREAD69.lock().unwrap().get_or_insert_with(HashMap::new).insert(who.to_ascii_lowercase(), v); }
        Ok(MultiValue::new())
    }))?;
    Ok(())
}

/// npc65 hook: police `who` saw the player commit a crime (melee hit) -> alert.
pub(crate) fn crime(who: &str) { with(|w| w.crimes.push(who.to_ascii_lowercase())); }

/// npc65 hook: this cop is driven by police66 (no wander / node orders).
pub(crate) fn engaged(who: &str) -> bool { on() && with(|w| w.cops.get(who).is_some_and(|c| c.st != St::Calm)) }

fn g(e: Vec3) -> Vec3 { Vec3::new(-e.x, e.y, e.z) }

pub(crate) fn frame(io: &crate::sr2_mission::Io, rig: &sr_anim::Rig, dt: f32) {
    if !on() { return; }
    crate::sr2_npc102::tick(dt); // npc102: flinch clock + QA
    with(|w| {
        // npc77 RELOAD77: the data (teams, <mission>.cts flags, preset -> Anim_Set + SET76 base sets) was loaded ONCE per process from
        // the first mission's presets -> a later mission (or presets spawned later) had no flags / teams / base set. Reload in the
        // background when the mission or its preset set changes (old data stays in use until the new one arrives).
        let id77 = (io as *const crate::sr2_mission::Io as usize, io.chars.len());
        let mut key77 = None;
        if reload77() && w.data.is_some() && w.rx.is_none() && w.id77 != id77 {
            w.id77 = id77;
            let mut p: Vec<String> = io.chars.values().map(|c| c.0.to_ascii_lowercase()).collect::<std::collections::HashSet<_>>().into_iter().collect();
            p.sort();
            let m = io.chars.keys().find_map(|k| k.split_once("_$").map(|x| x.0.to_string())).unwrap_or_else(|| "tss01".into());
            let k = format!("{m}|{}", p.join(","));
            if k != w.key77 { log::info!("npc77: RELOAD77 police66 data for {m} ({} presets; was {:?})", p.len(), w.key77.split('|').next()); key77 = Some(k); }
        }
        if (w.data.is_none() && w.rx.is_none()) || key77.is_some() {
            let (tx, rx) = std::sync::mpsc::channel();
            let rig = rig.clone();
            let presets: Vec<String> = io.chars.values().map(|c| c.0.clone()).collect::<std::collections::HashSet<_>>().into_iter().collect();
            let mission = io.chars.keys().find_map(|k| k.split_once("_$").map(|x| x.0.to_string())).unwrap_or_else(|| "tss01".into());
            if key77.is_none() { // npc77: key of the first load
                let mut p: Vec<String> = presets.iter().map(|x| x.to_ascii_lowercase()).collect::<std::collections::HashSet<_>>().into_iter().collect();
                p.sort();
                w.key77 = format!("{mission}|{}", p.join(","));
                w.id77 = id77;
            } else if let Some(k) = key77 { w.key77 = k; }
            let _ = std::thread::Builder::new().name("police66load".into()).spawn(move || { let _ = tx.send(load(rig, presets, mission)); });
            w.rx = Some(rx);
        }
        if let Some(rx) = &w.rx && let Ok(l) = rx.try_recv() { w.data = Some(l); w.rx = None; w.set76.0 = usize::MAX; /* npc77: rebuild the SET76 name map */ }
        if w.data.is_none() { return; }
        step(w, io, dt);
    });
}

fn step(w: &mut World, io: &crate::sr2_mission::Io, dt: f32) {
    use crate::sr2_combat as c;
    w.dt73 = dt; // npc73
    w.dbg_t73 -= dt; // npc77: glide73 dbg cooldown per frame
    if set76() && w.set76.0 != io.chars.len() && let Some(d) = w.data.as_ref() { // npc76: name -> Anim_Set for every mission NPC
        let m: HashMap<String, String> = io.chars.iter().filter_map(|(n, c)| d.sets75.get(&c.0.to_ascii_lowercase()).map(|s| (n.clone(), s.clone()))).collect();
        log::info!("npc76: SET76 {} of {} mission NPCs have an Anim_Set: {:?}", m.len(), io.chars.len(), m.iter().map(|(n, s)| format!("{n}={s}")).collect::<Vec<_>>());
        w.set76 = (io.chars.len(), m);
    }
    let Some((pp, _)) = c::pos(c::PLAYER) else { return };
    let pdead = c::is_dead(c::PLAYER);
    if let Some(l) = w.last_player { w.player_speed = Vec3::new(pp.x - l.x, 0., pp.z - l.z).length() / dt.max(1e-3); }
    w.last_player = Some(pp);
    // 1) police roster
    let d = w.data.as_ref().unwrap();
    let mut roster: Vec<String> = Vec::new();
    for (n, a) in &io.actors {
        if a.removed || a.dead || !c::exists(n) || c::is_dead(n) { continue; }
        let Some(ch) = io.chars.get(n) else { continue };
        if d.teams.get(&ch.0.to_ascii_lowercase()).map(String::as_str) != Some("police") { continue; }
        roster.push(n.clone());
    }
    roster.sort();
    for n in &roster {
        if w.cops.contains_key(n) { continue; }
        let f = w.data.as_ref().unwrap().flags.get(n).cloned().unwrap_or_default();
        let (r1, r2) = (w.rand(), w.rand());
        // +Item = its weapon (GUESSED: a scripted item replaces the rank loadout); else Patrolman: firearm 100 % glock 70 / shotgun 30, melee nightstick 50 / pepper 25 / stun 25
        let (gun, melee) = match f.item.as_deref() {
            Some("glock") => (Gun::Glock, "nightstick".to_string()),
            Some("pump_action_shotgun") => (Gun::Shotgun, "nightstick".to_string()),
            Some(it) => (Gun::None, it.to_string()),
            None => (if r1 < 0.7 { Gun::Glock } else { Gun::Shotgun }, if r2 < 0.5 { "nightstick" } else if r2 < 0.75 { "pepper_spray" } else { "stun_gun" }.to_string()),
        };
        // QA only: STILWATER_NPC66_GUN=npc,npc gives these (e.g. the ward nightstick guards) a glock to test gunplay on the user path
        let gun = if std::env::var("STILWATER_NPC66_GUN").is_ok_and(|v| v.split(',').any(|x| x.trim().replace('%', "$").eq_ignore_ascii_case(n))) { Gun::Glock } else { gun };
        let post = c::pos(n).map(|x| x.0).unwrap_or(pp);
        if let Some(hp) = f.hp { c::set_max_health(n, hp); c::set_health(n, hp); }
        if let Some(r) = f.leash && io.actors.get(n).is_some_and(|a| a.leash.is_none()) { c::leash(n, post, r); }
        log::info!("npc66: cop {n} ({}) gun {gun:?} melee {melee} on_sight {} leash {:?} hp {:?} hear {:?} spread {:?}", io.chars.get(n).map_or("", |c| c.0.as_str()), f.on_sight, f.leash, f.hp, f.hear, spread_of(n));
        let mag = gun.stats().2;
        if io.chars.get(n).and_then(|c| w.data.as_ref().unwrap().sets75.get(&c.0.to_ascii_lowercase())).is_some_and(|s| s == "CML1") { w.cml75.insert(n.clone()); } // npc75
        if gun == Gun::None { c::set_melee_weapon(n, &melee); } // world70: combat70 API - nightstick guards fight with retail nstick_* moves
let cov71 = w.rand() < 0.5; // combat71: compile fix (E0499)
                w.cops.insert(n.clone(), Cop { gun, melee, st: St::Calm, post, seen_t: 0., combat_t: 0., burst: 0, next: 0.5, ammo: mag, reload: 0., fire_t: 9., aim_w: 0., shots: 0, hits: 0, applied: true, move_t: 0., anim_t: 0., vel: Vec3::ZERO, last: None, los: false, leash: f.leash, cool: 0., cts_leash: f.leash.is_some() && io.actors.get(n).is_some_and(|a| a.leash.is_none()), leash71: false, cover71: cov71, cand_t: 0., pp71: pp, spot71: None, nolos_t: 0., bad72: None, unleash72: false, ph73: 0., yaw73: None, av73: None, gl_last: None, pv75: Vec3::ZERO, av75: Vec3::ZERO, aim86c: None, cov86: false, cw86: 0. });
    }
    w.cops.retain(|n, _| roster.contains(n));
    // 2) alerts: crimes (npc65), retaliation (combat order), sight, colleagues
    let crimes = std::mem::take(&mut w.crimes);
    let hostile0 = w.hostile || io.checkpoint.as_deref().is_some_and(|c| !c.is_empty() && c != "start") || w.cops.keys().any(|n| io.actors.get(n).is_some_and(|a| a.attack.is_some()));
    // npc69: only colleagues who (or whose group) saw the player in the last 2 s raise an alert (a cop who lost the player no longer re-alerts the others)
    let fighting: Vec<(String, Vec3)> = w.cops.iter().filter(|(_, k)| k.st == St::Combat && k.seen_t < 2.0).filter_map(|(n, _)| c::pos(n).map(|p| (n.clone(), p.0))).collect();
    let names: Vec<String> = w.cops.keys().cloned().collect();
    // npc67: LOS requests for the physics pass (eye -> player chest), shared target knowledge
    let w67_los = std::mem::take(&mut w.los);
    let group_seen = w.group_seen;
    if on67() {
        w.los_req.clear();
        for n in &names { if let Some((p, _)) = c::pos(n) {
            if on71() && w.cops.get(n).is_some_and(|k| k.st == St::Calm) && p.distance(pp) > SEE_FAR + 5. { continue; } // npc71: far calm cops: no rays (los stays false)
            w.los_req.push((n.clone(), p + Vec3::Y * EYE67, pp + Vec3::Y * CHEST67));
        } }
    }
    let mut seers = 0usize; // npc69: cops in combat that see the player themselves this frame (group knowledge source)
    for n in &names {
        let Some((p, yaw)) = c::pos(n) else { continue };
        let fl = w.data.as_ref().unwrap().flags.get(n).cloned().unwrap_or_default();
        let ord = c::state66(n);
        let ignore = io.actors.get(n).is_some_and(|a| a.ignore_ai);
        let r = w.rand();
        let k = w.cops.get_mut(n).unwrap();
        if ignore || pdead { if k.st != St::Calm { k.st = St::Calm; } continue; }
        let to = pp - p;
        let dist = Vec3::new(to.x, 0., to.z).length();
        let same_floor = to.y.abs() < FLOOR_DY;
        let ang = wrap(to.x.atan2(to.z) - yaw).abs().to_degrees();
        let sees = if on67() {
            // npc67: static-world line of sight (physics answer from the last frame; none yet = old floor test)
            let los = w67_los.get(n).copied().unwrap_or(same_floor && !(on71() && dist > SEE_FAR + 5.));
            k.los = los;
            los && (dist < SEE_NEAR || (dist < SEE_FAR && (ang < SEE_FAR_DEG * 0.5 || k.st == St::Combat)))
        } else { same_floor && (dist < SEE_NEAR || (dist < SEE_FAR && ang < SEE_FAR_DEG * 0.5)) };
        k.cool = (k.cool - dt).max(0.);
        if sees && k.st == St::Combat { seers += 1; }
        if sees { k.seen_t = 0.; } else if on67() && k.st == St::Combat && group_seen && dist < fl.hear.unwrap_or(HEAR_DEFAULT).max(SEE_FAR) { k.seen_t = 0.; } else { k.seen_t += dt; }
        if k.st == St::Calm {
            let attacked = ord.as_ref().is_some_and(|(o, _)| matches!(o, c::Order::Attack(t) if t == c::PLAYER));
            let hear = fl.hear.unwrap_or(HEAR_DEFAULT);
            let mate = if k.cool > 0. { None } else { fighting.iter().find(|(m, mp)| m != n && mp.distance(p) < hear && (mp.y - p.y).abs() < 8.0).map(|x| x.0.clone()) };
            let why = if attacked { Some("attacked / ordered".to_string()) } else if crimes.contains(n) { Some("saw a crime".into()) } else if fl.on_sight && sees && hostile0 { Some(format!("AttackPlayerOnSight d {dist:.1} m")) } else if on71() && sees && hostile0 && w.hostile && dist < 15. && k.cool <= 0. { Some(format!("npc71: sees the hostile player d {dist:.1} m")) } else { mate.map(|m| format!("colleague {m} fighting")) };
            if let Some(why) = why {
                // retail NPC_Combat_Ready_MS 2000 = weapon draw window; GUESSED alert -> attack 0.4-0.9 s
                k.st = if attacked { St::Combat } else { St::Alert(0.4 + 0.5 * r) };
                k.seen_t = 0.; k.combat_t = 0.; // npc69: seen_t ran up while Calm -> the cop 'lost the player' the frame it entered combat (s68 log: 750x flip-flop per cop)
                log::info!("npc66: {n} ALERT ({why}) -> {:?}", k.st);
                if !hostile0 { log::info!("npc66: player is now hostile to the police ({n})"); }
                crate::sr2_sfx61::persona61(n, if fighting.is_empty() { "threat - alert (solo attack)" } else { "threat - alert (group attack)" }, Some(g(p)));
            }
        }
        if let St::Alert(t) = k.st {
            let t = t - dt;
            k.st = if t <= 0. { St::Combat } else { St::Alert(t) };
            if !w.riders.contains_key(n) { c::face66(n, to.x.atan2(to.z)); } // world70: seated riders keep the seat
            if k.st == St::Combat { k.combat_t = 0.; log::info!("npc66: {n} COMBAT gun {:?} d {dist:.1} m", k.gun); }
        }
        // retail attack(npc) = hunt the player: a scripted attacker never gives up (only perception-driven alerts do)
        let scripted = io.actors.get(n).is_some_and(|a| a.attack.is_some());
        if k.st == St::Combat && k.seen_t > LOSE_T && !scripted {
            k.st = St::Calm;
            k.cool = 10.0; // npc69 GUESSED: no colleague re-alert for 10 s (own sight still alerts)
            log::info!("npc66: {n} lost the player -> back to post");
            if !w.riders.contains_key(n) { c::order(n, c::Order::MoveTo { at: k.post, speed: 1.3 }); } // world70
        }
    }
    if w.cops.values().any(|k| k.st != St::Calm) { w.hostile = true; }
    w.los = w67_los;
    w.group_seen = seers > 0; // npc69: real sight only (seen_t == 0 also came from group knowledge -> self-sustaining)
    w.riders = io.vehicles.values().flat_map(|v| v.riders.iter().enumerate().map(|(i, r)| (r.clone(), i == 0))).collect();
    w.party70 = 1 + io.actors.values().filter(|a| a.follow && !a.dead && !a.removed).count(); // world70
    if on67() { step67(w, pp, pdead, dt); return; }
    // 3) combat
    let pspeed = w.player_speed;
    for n in &names {
        let Some((p, _)) = c::pos(n) else { continue };
        let spread_ovr = spread_of(n);
        let (r1, r2, r3) = (w.rand(), w.rand(), w.rand());
        let k = w.cops.get_mut(n).unwrap();
        let fire_dt = dt;
        k.fire_t += fire_dt;
        if k.st != St::Combat || (w70_rider(&w.riders, n) && rider_ok70()) { k.aim_w = (k.aim_w - dt * 4.).max(0.); continue; } // world70: seated riders
        k.combat_t += dt;
        let (order, busy) = c::state66(n).unwrap_or((c::Order::Idle, true));
        let busy = busy || crate::sr2_npc102::flinching(n); // npc102: retail flinch = Blocking Anim (no shot during it)
        let to = pp - p;
        let dist = Vec3::new(to.x, 0., to.z).length();
        let (dmg, range, mag, cue, rcue, smax, smin) = k.gun.stats();
        let melee_r = if k.gun == Gun::None { 99. } else { 1.8 }; // nightstick Melee_Range 1.8 / glock 1.4 (GUESSED switch distance)
        if dist < melee_r || k.gun == Gun::None {
            if !matches!(order, c::Order::Attack(ref t) if t == c::PLAYER) { c::attack(n, Some(c::PLAYER)); }
            k.aim_w = (k.aim_w - dt * 4.).max(0.);
            continue;
        }
        if dist > range * 0.9 || to.y.abs() > 6.0 {
            // step in (sr2_combat leash clamps the chase to the post)
            if !matches!(order, c::Order::MoveTo { .. }) || r1 < dt { c::order(n, c::Order::MoveTo { at: pp, speed: 3.5 }); }
            k.aim_w = (k.aim_w - dt * 4.).max(0.);
            continue;
        }
        if !matches!(order, c::Order::Idle) { c::go_idle(n); }
        c::face66(n, to.x.atan2(to.z));
        k.aim_w = (k.aim_w + dt * 4.).min(1.0);
        if busy { continue; }
        if k.reload > 0. { k.reload -= dt; if k.reload <= 0. { k.ammo = mag; } continue; }
        k.next -= dt;
        if k.next > 0. || k.aim_w < 0.9 { continue; }
        // fire one shot
        k.ammo = k.ammo.saturating_sub(1);
        k.shots += 1;
        k.fire_t = 0.;
        crate::sr2_sfx61::cue61(cue, Some(g(p + Vec3::Y * 1.3)));
        crate::sr2_audio67::attack67(n, Some(g(p))); // audio67: retail tss01 COP_PERSONAS POT_ATTACK override line
        crate::sr2_civ67::gunshot67(p); // civ67: civilians panic at gunfire
        // spread: retail NPC_Spread_Max -> Min over Weapon_lock_on_time; npc_weapon_spread overrides (deg, GUESSED unit); moving target x1.5 (Target_Movement_Multiplier_Run)
        let lock = (k.combat_t / LOCK_ON_T).min(1.0);
        let mut spread = spread67(smax, smin, lock, spread_ovr);
        if pspeed > 2.5 { spread *= 1.5; } else if pspeed > 0.5 { spread *= 1.25; }
        let miss_r = (dist * spread.to_radians().tan()).max(1e-3);
        let p_hit = hit67(miss_r);
        let hit = r2 < p_hit;
        if hit { k.hits += 1; c::damage66(c::PLAYER, dmg * diff_recv70(), n); } // s68: retail SP Normal Damage_Received_Mult 0.75 on the default (police66) path too
        crate::sr2_audio67::shot69(k.gun == Gun::Shotgun, p + Vec3::Y * 1.35, pp + Vec3::Y * 1.3, pp + Vec3::Y * 1.3 + (pp - p).normalize_or_zero() * 15.0, hit); // audio69: bullet impact + shell casing (sound only)
        log::info!("npc66: {n} fires {:?} d {dist:.1} m spread {spread:.2} p_hit {p_hit:.2} -> {} (shots {} hits {})", k.gun, if hit { "HIT" } else { "miss" }, k.shots, k.hits);
        if k.ammo == 0 {
            k.reload = 1.6; // GUESSED ~ gml1_ps_rd_rload length
            crate::sr2_sfx61::cue61(rcue, Some(g(p)));
            k.burst = 0;
            k.next = 0.3;
        } else if k.burst + 1 < 1 + (r3 * 3.) as u32 {
            k.burst += 1;
            k.next = 0.15 + 0.2 * r1; // Refire_Delay 150 ms (+ GUESSED jitter)
        } else {
            k.burst = 0;
            k.next = 0.9 + 1.1 * r1; // GUESSED pause between bursts
        }
    }
    w.log_t += dt;
    if w.log_t > 5.0 {
        w.log_t = 0.;
        let s: Vec<String> = w.cops.iter().map(|(n, k)| format!("{n}:{:?}:{:?}:{}/{}", k.st, k.gun, k.hits, k.shots)).collect();
        log::info!("npc66: cops {s:?} player hp {:?}", c::health(c::PLAYER));
    }
}

/// npc69: melee slot per melee cop in combat: (engine point, inner ring?).
fn melee_slots69(w: &World, pp: Vec3) -> HashMap<String, (Vec3, bool)> {
    use crate::sr2_combat as c;
    let mut m: Vec<(String, f32, f32)> = w.cops.iter().filter(|(_, k)| k.st == St::Combat && k.gun == Gun::None)
        .filter_map(|(n, _)| c::pos(n).map(|(p, _)| (n.clone(), (p.x - pp.x).atan2(p.z - pp.z), Vec3::new(p.x - pp.x, 0., p.z - pp.z).length()))).collect();
    let mut out = HashMap::new();
    if m.is_empty() { return out; }
    m.sort_by(|a, b| a.2.total_cmp(&b.2).then(a.0.cmp(&b.0)));
    let (inner, outer) = m.split_at(m.len().min(3));
    for (group, r, step, is_inner) in [(inner, 1.3f32, 120f32.to_radians(), true), (outer, 3.2, 45f32.to_radians(), false)] {
        if group.is_empty() { continue; }
        // keep the cops' order around the player (no crossing paths), centred on their mean bearing
        let (sx, sz) = group.iter().fold((0., 0.), |a, g| (a.0 + g.1.sin(), a.1 + g.1.cos()));
        let mean = sx.atan2(sz);
        let mut g: Vec<&(String, f32, f32)> = group.iter().collect();
        g.sort_by(|a, b| wrap(a.1 - mean).total_cmp(&wrap(b.1 - mean)));
        let k = g.len() as f32;
        for (i, (n, _, _)) in g.iter().map(|x| (&x.0, x.1, x.2)).enumerate() {
            let a = mean + (i as f32 - (k - 1.) * 0.5) * step;
            out.insert(n.clone(), (pp + Vec3::new(a.sin(), 0., a.cos()) * r, is_inner));
        }
    }
    out
}

/// npc69: NPC spread in degrees (weapons.xtbl NPC_Spread_Max -> Min over Weapon_lock_on_time; degree unit GUESSED).
/// npc_weapon_spread(npc, v) is a MULTIPLIER on it: retail tss01_get_weapon_spread() maps v to 1 + 0.5 (v - 1) in coop,
/// i.e. it is anchored at 1.0 = normal (so 4.0 = 4x the normal spread = "these guys can't hit shit", tss01.lua comment).
fn spread67(smax: f32, smin: f32, lock: f32, mult: Option<f32>) -> f32 {
    let base = smax + (smin - smax) * lock;
    if std::env::var("STILWATER_NPC69_SPREAD").is_ok_and(|v| v.trim() == "0") { return mult.unwrap_or(base); } // old: override in degrees
    base * mult.unwrap_or(1.0).max(0.1)
}

/// npc69: chance that a shot inside a cone of radius `miss_r` (m, at the target) hits a 0.45 m x 1.8 m body (GUESSED area model;
/// npc66 used the width only, which made 4-deg shots hit 1 in 3 at 30 m).
fn hit67(miss_r: f32) -> f32 {
    // npc69: uniform shot inside a disk of radius R vs a 0.5 m x 1.8 m torso+legs box (GUESSED body size): overlap / disk area
    let r = miss_r.max(1e-3);
    let (w, h) = ((2. * BODY_R).min(2. * r), 1.8f32.min(2. * r));
    (w * h / (std::f32::consts::PI * r * r)).clamp(if lock76_on() { 0.0 } else { 0.03 }, 0.95) // story76 LOCK76: no GUESSED 3 % floor (30 cops x 3 % = a hit per second at any range)
}

/// world70: STILWATER_RIDER70=0 = old (seated cops got melee / walk orders while their car drove).
fn rider_ok70() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_RIDER70").map_or(true, |v| v.trim() != "0")) }
fn w70_rider(r: &HashMap<String, bool>, n: &str) -> bool { r.contains_key(n) }
/// world70: STILWATER_ADV70=0 = old (advantage = number of attackers, player group ignored).
fn adv70() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_ADV70").map_or(true, |v| v.trim() != "0")) }
/// world70: GAMEPLAY Difficulty (tweak 'difficulty' 0 Casual / 1 Normal / 2 Hardcore; default Normal) ->
/// difficulty_levels.xtbl SP Damage_Received_Mult 0.45 / 0.75 / 1.1 (VERIFIED table; Normal = DIFF_RECV67).
fn diff_recv70() -> f32 { [0.45, DIFF_RECV67, 1.1][(crate::sr2_player::tw70("difficulty", 1.0).round() as usize).min(2)] }
/// world70: COMBAT 'Police Accuracy' (GUESSED knob, 1.0 = retail spread): spread / accuracy.
fn aim70() -> f32 { crate::sr2_player::tw70("cop_aim", 1.0).clamp(0.1, 4.0) }
fn wrap(a: f32) -> f32 { (a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI }

/// Aim / fire / reload pose over the combat pose (gunners standing in combat).
pub(crate) fn pose(name: &str, rig: &sr_anim::Rig, base: Vec<(Quat, Vec3)>, _transform: &mut Mat4) -> Vec<(Quat, Vec3)> {
    if !on() { return base; }
    if on67() {
        let out = pose67(name, rig, base, _transform);
        let a102 = with(|w| w.cops.get(name).filter(|k| k.gun != Gun::None && k.st == St::Combat && !w.riders.contains_key(name) && !crate::sr2_shoot86::owns(name) && !c_busy(name)).map(|k| (k.gun == Gun::Shotgun, k.vel.length() > 0.4, k.fire_t, k.reload, if k.gun == Gun::Shotgun { 2.4 } else { 1.6 }, k.shots))); // npc102
        let out = match a102 { Some((rifle, moving, ft, rl, rlen, shots)) => crate::sr2_npc102::act(name, rig, out, rifle, moving, ft, rl, rlen, shots), None => out }; // npc102: moving fire / reload clip (upper body)
        let out = aim86c(name, rig, out, _transform); // npc86c AIM86C: drawn barrel onto the player (yaw + pitch)
        glide73(name, _transform);
        let (armed, moving) = with(|w| w.cops.get(name).filter(|k| k.gun != Gun::None && k.st == St::Combat && !w.riders.contains_key(name) && !crate::sr2_shoot86::owns(name)).map(|k| (Some((is_cml75(w, name), k.gun == Gun::Shotgun)), k.vel.length() > 0.4)).unwrap_or((None, false))); // npc102
        let out = crate::sr2_npc102::pose(name, rig, out, *_transform, armed, moving); // npc102: retail weapon-group bullet flinch + rendered pose for the death hand-off
        return out;
    }
    with(|w| {
        let (Some(d), Some(k)) = (w.data.as_ref(), w.cops.get(name)) else { return base };
        if k.aim_w <= 0.01 || k.gun == Gun::None { return base; }
        if c_busy(name) { return base; }
        let (clip, t) = if k.reload > 0. { ("reload", 1.6 - k.reload) } else if d.clips.get("fire").is_some_and(|c| k.fire_t < c.duration()) { ("fire", k.fire_t) } else { ("ready", k.fire_t) };
        let Some(c) = d.clips.get(clip).or_else(|| d.clips.get("ready")) else { return base };
        let t = if clip == "ready" { t % c.duration().max(1e-3) } else { t.clamp(0., c.duration() * 0.999) };
        let p = c.sample_local_trs(rig, t);
        if k.aim_w >= 1.0 { p } else { sr_anim::sr2_pose::blend_local(&base, &p, k.aim_w) }
    })
}

fn c_busy(name: &str) -> bool { crate::sr2_combat::state66(name).is_none_or(|(_, b)| b) }

// ------------------------------------------------------------------------------------------------
// npc67: combat movement / firing, physics LOS pass, weapon meshes, muzzle flash + tracer cards
// ------------------------------------------------------------------------------------------------

/// npc67 combat (replaces the npc66 section 3 when on67()).
fn step67(w: &mut World, pp: Vec3, pdead: bool, dt: f32) {
    use crate::sr2_combat as c;
    w.t67 += dt;
    for f in w.fx.iter_mut() { f.age += dt; }
    w.fx.retain(|f| f.age < if f.flash { 0.06 } else { 0.09 });
    let pspeed = w.player_speed;
    let names: Vec<String> = w.cops.keys().cloned().collect();
    // npc69: gameplay_constants.xtbl Firearm_attack Min_spread_multipliers by Attacker_advantage (2 -> 1.0, 4 -> 1.4, 6 -> 1.6,
    // 8 -> 2.0): the more gunmen on the player, the worse each one's best accuracy (reading 'advantage = number of attackers' GUESSED)
    let attackers = w.cops.values().filter(|k| k.st == St::Combat && k.gun != Gun::None && k.los).count();
    let adv = if adv70() { attackers.saturating_sub(w.party70) } else { attackers }; // world70: retail 'attackers outnumber the player's group by N'
    let adv_mult = if adv >= 8 { 2.0 } else if adv >= 6 { 1.6 } else if adv >= 4 { 1.4 } else { 1.0 };
    let slots = melee_slots69(w, pp);
    // npc73: MoveTo speeds = retail clip root speeds (feet match the ground; old GUESSED 1.6 / 2.5 / 3.5 m/s)
    let sp73 = |w: &World, f: &str, old: f32| -> f32 { if on73() { w.data.as_ref().and_then(|d| d.clips.get(f)).map_or(old, |c| c.root_speed.clamp(0.6, 6.0)) } else { old } };
    let (mc_walk73, bs_run73) = (sp73(w, MC_WALK73[0], 1.6), sp73(w, BASE73[1], 3.5));
    let (ps_walk73, ps_jog73, ak_walk73, ak_jog73) = (sp73(w, PS_WALK73[0], 2.5), sp73(w, PS_JOG73[0], 3.5), sp73(w, AK_WALK73[0], 2.5), sp73(w, AK_JOG73[0], 3.5));
    let cmlsp75 = (sp73(w, CML_MC_WALK75[0], 1.6), sp73(w, CML_BASE75[1], 3.5), sp73(w, CML_PS_WALK75[0], 2.5), sp73(w, CML_PS_JOG75[0], 3.5), sp73(w, CML_AK_WALK75[0], 2.5), sp73(w, CML_AK_JOG75[0], 3.5)); // npc75
    // npc71: where the other gunners stand / are heading (spread + flank scoring)
    let others71: Vec<(String, Vec3)> = if on71() { w.cops.iter().filter(|(_, k)| k.st == St::Combat && k.gun != Gun::None).filter_map(|(n, k)| k.spot71.or_else(|| c::pos(n).map(|x| x.0)).map(|p| (n.clone(), p))).collect() } else { Vec::new() };
    let t67 = w.t67;
    for n in &names {
        let Some((p, _)) = c::pos(n) else { continue };
        let (mc_walk73, bs_run73, ps_walk73, ps_jog73, ak_walk73, ak_jog73) = if is_cml75(w, n) { cmlsp75 } else { (mc_walk73, bs_run73, ps_walk73, ps_jog73, ak_walk73, ak_jog73) }; // npc75
        let spread_ovr = spread_of(n);
        let (r1, r2, r3, r4) = (w.rand(), w.rand(), w.rand(), w.rand());
        let muzzle = w.hands.get(n).map(|m| m.w_axis.truncate());
        let k = w.cops.get_mut(n).unwrap();
        if let Some(l) = k.last { let v = (p - l) / dt.max(1e-3); k.vel = k.vel.lerp(Vec3::new(v.x, 0., v.z), (dt * 10.).min(1.)); }
        k.last = Some(p);
        k.anim_t += dt;
        k.fire_t += dt;
        if crate::sr2_shoot86::owns(n) { k.aim_w = (k.aim_w + dt * 4.).min(1.); continue; } // shoot86: boat / heli gunners fire their m16 in sr2_shoot86
        if k.st != St::Combat || pdead {
            k.aim_w = (k.aim_w - dt * 4.).max(0.);
            if k.leash71 { k.leash71 = false; k.unleash72 = false; k.spot71 = None; if let Some(r) = k.leash { c::leash(n, k.post, r); } } // npc71: back to the cts leash
            continue;
        }
        k.combat_t += dt;
        let (order, busy) = c::state66(n).unwrap_or((c::Order::Idle, true));
        let busy = busy || crate::sr2_npc102::flinching(n); // npc102: retail flinch = Blocking Anim (no shot during it)
        let to = pp - p;
        let dist = Vec3::new(to.x, 0., to.z).length();
        let (dmg, range, mag, cue, rcue, smax, smin) = k.gun.stats();
        let rider = w.riders.get(n).copied(); // Some(true) = driver
        if on71() && k.cts_leash && !k.leash71 && rider.is_none() && let Some(r) = k.leash && !(npc86() && (r < POST86 || to.y.abs() > 4.0)) { // npc86c: a retail cts post (+Leash < 2.5 m: roof / hill / booth snipers) is held
            // npc71 (GUESSED): a cts-leashed guard in combat may leave its post far enough to reach a firing spot / the stairs
            k.leash71 = true;
            c::leash(n, k.post, (r * 3.).max(12.));
            log::info!("npc71: {n} combat leash {r:.1} -> {:.1} m", (r * 3.).max(12.));
        }
        if on72() && k.leash71 && !k.unleash72 && k.nolos_t > NOLOS72 && rider.is_none() && !(npc86() && to.y.abs() > 4.0) { // npc86c: not off a roof / cliff top (no walk down there: wedged for 20-40 s in 10840)
            // npc72 (GUESSED): a guard with no line of fire for NOLOS72 s leaves its post radius to engage (user71 shot 4: yard guards
            // stood at their 12 m leash edge below the laundry landing, aiming at the slab, never advancing up the stairs)
            k.unleash72 = true;
            c::leash(n, k.post, UNLEASH72);
            k.move_t = k.move_t.min(0.3);
            log::info!("npc72: {n} no line of fire for {:.1} s -> leash {UNLEASH72} m (advance)", k.nolos_t);
        }
        // world70: seated riders (esc69 8202: c039/c040 got MoveTo while v009 drove) never walk / melee until vehicle_exit_do;
        // retail tss01 set_cops_shooting_from_vehicles(true) -> armed passengers may fire from the seat (below, x1.75 spread)
        if rider.is_some() && rider_ok70() && (rider == Some(true) || k.gun == Gun::None || dist < 1.4) {
            k.aim_w = (k.aim_w - dt * 4.).max(0.);
            if !matches!(order, c::Order::Idle) && !busy { c::go_idle(n); }
            continue;
        }
        if k.gun == Gun::None {
            // npc69: nightstick / melee cops spread around the player instead of a conga line (user s69 shot 1): the 3 nearest
            // (retail gameplay_constants Melee_attack_speeds covers 1-3 attackers) take inner slots 120 deg apart and attack
            // (sr2_combat melee, swing clip from pose67); the rest wait on a 3.2 m ring in the nightstick stance (GUESSED).
            k.aim_w = (k.aim_w + dt * 4.).min(1.0);
            let (slot, inner) = slots.get(n).copied().unwrap_or((pp, true));
            let to_slot = Vec3::new(slot.x - p.x, 0., slot.z - p.z).length();
            let attacking = matches!(order, c::Order::Attack(ref t) if t == c::PLAYER);
            if inner && (dist < if on72() { 1.8 } else { 1.2 } || to_slot < 0.8 || attacking && dist < 2.0) { // npc72: nightstick Melee_Range 1.8 (melee72 8700: inner guards stood 1.3 m away re-walking to the slot, never swung) // attack from the slot (no bunching on one side)
                if !attacking { c::attack(n, Some(c::PLAYER)); }
            } else if to_slot > 0.6 {
                if attacking || !matches!(order, c::Order::MoveTo { .. }) || r1 < dt * 4. { c::order(n, c::Order::MoveTo { at: slot, speed: if inner && dist > 1.4 || to_slot > 4. { bs_run73 } else { mc_walk73 } }); } // npc73 // coord74: attackers RUN all the way into melee range (user s74: slowed to a walk near the player); only ring waiters shuffle
            } else {
                if !matches!(order, c::Order::Idle) && !busy { c::go_idle(n); }
                c::face66(n, to.x.atan2(to.z));
            }
            continue;
        }
        let (walk73, jog73) = if k.gun == Gun::Shotgun { (ak_walk73, ak_jog73) } else { (ps_walk73, ps_jog73) }; // npc73
        if dist < 1.4 {
            // glock / shotgun Melee_Range 1.4: pistol-whip range -> melee
            if !matches!(order, c::Order::Attack(ref t) if t == c::PLAYER) { c::attack(n, Some(c::PLAYER)); }
            k.aim_w = (k.aim_w - dt * 4.).max(0.);
            continue;
        }
        if matches!(order, c::Order::Attack(_)) { c::go_idle(n); }
        if rider == Some(true) { k.aim_w = (k.aim_w - dt * 4.).max(0.); continue; } // npc69: the heli pilot flew AND shot 33/46 hits (8125) - drivers drive
        // ---- movement: firing position (GUESSED preferred distance), re-position without LOS, occasional strafe
        let want: f32 = if k.gun == Gun::Shotgun { 5.0f32 } else { 12.0 }; // ui67: f32 (E0689 build fix)
        let fire_r: f32 = if k.gun == Gun::Shotgun { 18.0 } else { range }; // GUESSED: a leashed shotgun cop still fires beyond AI_Range_Max 7 (pellets miss more)
        let can_fire = k.los && dist <= fire_r;
        if !can_fire { k.move_t = k.move_t.min(6.0); } // npc69: lost the shot -> Cant_Fire_Reposition window (<= 6 s)
        k.move_t -= dt;
        let moving = matches!(order, c::Order::MoveTo { .. });
        // npc69: retail +Leash distance keeps the guard near its post: firing positions are clamped inside the leash
        // (sr2_combat clamps the walk anyway; an unclamped target = walking into the leash wall = standing/sliding, user s67 shot)
        let (post, leash) = (k.post, if k.unleash72 { Some(UNLEASH72) } else if k.leash71 { k.leash.map(|r| (r * 3.).max(12.)) } else { k.leash }); // npc72: unleash72
        let clamp = |at: Vec3| -> Vec3 {
            match leash {
                Some(r) => { let o = Vec3::new(at.x - post.x, 0., at.z - post.z); let r = (r - 0.3).max(0.3); if o.length() > r { Vec3::new(post.x, at.y, post.z) + o.normalize() * r } else { at } }
                None => at,
            }
        };
        // ---- npc71: tested firing spots (line of fire, cover, spread / flank), react to the player moving
        let mut done71 = false;
        if on71() && rider.is_none() {
            if Vec3::new(pp.x - k.pp71.x, 0., pp.z - k.pp71.z).length() > 5.0 && k.move_t > 1.2 { k.move_t = 0.6 + 0.6 * r2; k.pp71 = pp; }
            k.nolos_t = if k.los { 0. } else { k.nolos_t + dt };
            k.cand_t -= dt;
            if k.move_t < 0.8 && k.cand_t <= 0. {
                k.cand_t = 0.7;
                let mut pts = Vec::new();
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_4 + r3;
                    let dv = Vec3::new(a.sin(), 0., a.cos());
                    for r in [2.5f32, 5.0] { pts.push(clamp(p + dv * r)); }
                    for r in [want, want * 0.6] { pts.push(clamp(Vec3::new(pp.x, pp.y, pp.z) + dv * r)); }
                }
                w.cand_req.push((n.clone(), pts, pp));
            }
            if on72() && !can_fire && k.spot71.is_some() && crate::sr2_nav65::holding72(n) {
                // npc72: the steering gave up on this spot -> pick another one now (no staring at a wall)
                k.bad72 = k.spot71.take();
                k.move_t = 0.;
                k.cand_t = k.cand_t.min(0.);
                log::info!("npc72: {n} spot unreachable -> re-pick");
            }
            let stay = can_fire && r3 >= 0.5; // half of the decisions keep the current spot (strafe / hold below, npc67)
            if k.move_t <= 0. && !stay && let Some((ct, cs)) = w.cand.get(n) && t67 - *ct < 1.5 {
                let my_b = (p.x - pp.x).atan2(p.z - pp.z);
                let _ = my_b;
                let best = cs.iter().filter(|c| c.1).filter(|c| Vec3::new(c.0.x - p.x, 0., c.0.z - p.z).length() > 1.0).map(|&(f, _, cover, reach)| {
                    let df = Vec3::new(f.x - pp.x, 0., f.z - pp.z).length();
                    let mut sc = Vec3::new(f.x - p.x, 0., f.z - p.z).length() * 0.4 + (df - want).abs() * 0.3 + (f.y - pp.y).abs() * 0.2;
                    if on72() { if !reach { sc += 3.0; } if k.bad72.is_some_and(|b| b.distance(f) < 2.0) { sc += 8.0; } } // npc72
                    if cover && k.cover71 { sc -= 4.0; }
                    if df < 3.0 && k.gun == Gun::Glock { sc += 6.0; }
                    let b = (f.x - pp.x).atan2(f.z - pp.z);
                    for (on, op) in &others71 {
                        if on == n { continue; }
                        if Vec3::new(op.x - f.x, 0., op.z - f.z).length() < 2.5 { sc += 5.0; }
                        if wrap(b - (op.x - pp.x).atan2(op.z - pp.z)).abs() < 25f32.to_radians() { sc += 2.0; }
                    }
                    (f, cover, sc)
                }).min_by(|a, b| a.2.total_cmp(&b.2));
                if let Some((f, cover, sc)) = best {
                    done71 = true;
                    k.move_t = if can_fire { 6.0 + 4.0 * r1 } else { 2.5 + 3.5 * r1 }; // retail Gun Reposition / Cant_Fire_Reposition
                    k.pp71 = pp;
                    k.spot71 = Some(f);
                    k.cov86 = cover; // npc86c
                    c::order(n, c::Order::MoveTo { at: f, speed: if can_fire { walk73 } else { jog73 } }); // npc73
                    if on72() && k.bad72.is_some() { crate::sr2_nav65::release72(n); } // npc72: new spot after a hold
                    log::info!("npc71: {n} -> spot {:.1} {:.1} {:.1} (los {} cover {cover} score {sc:.1}, d player {:.1})", f.x, f.y, f.z, k.los as u8, Vec3::new(f.x - pp.x, 0., f.z - pp.z).length());
                }
            }
        }
        if !done71 && k.move_t <= 0. && rider.is_none() { // npc69: passengers keep their seat
            // gameplay_constants.xtbl Combat_AI Gun: Reposition 6000-10000 ms, Cant_Fire_Reposition 2500-6000 ms (npc69, was GUESSED 1.5-3.5 s)
            k.move_t = if can_fire { 6.0 + 4.0 * r1 } else { 2.5 + 3.5 * r1 };
            let away = Vec3::new(p.x - pp.x, 0., p.z - pp.z).normalize_or_zero();
            let side = Vec3::new(away.z, 0., -away.x);
            if !k.los || dist > fire_r {
                // close in to the preferred distance, sideways offset to find a line of sight (GUESSED)
                let d = want.min(dist - 0.5).max(2.0);
                let at = clamp(pp + away * d + side * ((r2 - 0.5) * if k.los { 3.0 } else { 8.0 }));
                // npc69: already there (leash edge) -> hold the post aiming instead of re-walking into the leash
                if Vec3::new(at.x - p.x, 0., at.z - p.z).length() > 0.6 { c::order(n, c::Order::MoveTo { at, speed: jog73 }); } else if moving { c::go_idle(n); } // npc73
            } else if dist < want * 0.5 && k.gun == Gun::Glock {
                // too close for a pistol: back off a few metres while shooting (GUESSED)
                let at = clamp(p + away * 3.0 + side * (r2 - 0.5) * 2.0);
                if Vec3::new(at.x - p.x, 0., at.z - p.z).length() > 0.6 { c::order(n, c::Order::MoveTo { at, speed: walk73 }); } // npc73
            } else if r3 < 0.4 {
                // strafe step while shooting (GUESSED cadence: retail 'strafe' anims gml1_*_rd_runfr_lft/rgt)
                let at = clamp(p + side * if r2 < 0.5 { 2.5 } else { -2.5 });
                if Vec3::new(at.x - p.x, 0., at.z - p.z).length() > 0.6 { c::order(n, c::Order::MoveTo { at, speed: walk73 }); } // npc73
            } else if moving { c::go_idle(n); }
        }
        if npc86() { // npc86c: crouch behind the low cover of the reached firing spot (stand up to move)
            let near = k.spot71.is_some_and(|s| Vec3::new(s.x - p.x, 0., s.z - p.z).length() < 0.9);
            let want_c = if k.cov86 && near && k.vel.length() < 0.4 && !matches!(c::state66(n), Some((c::Order::MoveTo { .. }, _))) { 1.0 } else { 0.0 };
            k.cw86 = if want_c > k.cw86 { (k.cw86 + dt * 3.).min(1.) } else { (k.cw86 - dt * 5.).max(0.) };
        }
        c::face66(n, to.x.atan2(to.z));
        let target_aim = if can_fire || dist < fire_r * 1.5 || crate::sr2_npc102::keep_aim103(dist, k.vel.length() > 0.4 || matches!(c::state66(n), Some((c::Order::MoveTo { .. }, _)))) { 1.0 } else { 0.0 }; // npc103: keep aiming / facing the player while repositioning (retail ready strafe + back clips)
        k.aim_w = if target_aim > k.aim_w { (k.aim_w + dt * 4.).min(1.0) } else { (k.aim_w - dt * 2.).max(0.) };
        if busy { continue; }
        if k.reload > 0. { k.reload -= dt; if k.reload <= 0. { k.ammo = mag; } continue; }
        k.next -= dt;
        if !can_fire || k.next > 0. || k.aim_w < 0.9 { continue; }
        // ---- fire one shot
        let sg86 = k.gun == Gun::Shotgun; // npc86c
        k.ammo = k.ammo.saturating_sub(1);
        k.shots += 1;
        k.fire_t = 0.;
        crate::sr2_sfx61::cue61(cue, Some(g(p + Vec3::Y * 1.3)));
        crate::sr2_audio67::attack67(n, Some(g(p))); // audio67: retail tss01 COP_PERSONAS POT_ATTACK override line
        crate::sr2_civ67::gunshot67(p); // npc69: civilians panic at gunfire (was only on the npc66 path)
        let lock = (k.combat_t / LOCK_ON_T).min(1.0);
        let mut spread = spread67(smax, smin * adv_mult, lock, spread_ovr) / aim70(); // world70: Police Accuracy
        if lock76_on() { spread = lock76(n, t67, smin * adv_mult, spread_ovr) / aim70(); } // story76 LOCK76: retail lock-on angle
        // weapons.xtbl NPC spread: Target_Movement_Multiplier walk 1.25 / run 1.5 / sprint 2.0, own Movement_Multiplier_Run 1.1
        if pspeed > 5.0 { spread *= 2.0; } else if pspeed > 2.5 { spread *= 1.5; } else if pspeed > 0.5 { spread *= 1.25; }
        if rider == Some(false) { spread *= 1.75; } else if k.vel.length() > 0.5 { spread *= 1.1; } // npc69: weapons.xtbl glock NPC Movement_Multiplier_Vehicle 1.75 (heli spotters)
        if k.gun == Gun::Shotgun && dist > range { spread *= dist / range; } // GUESSED pellet fall-off past AI_Range_Max
        let miss_r = (dist * spread.to_radians().tan()).max(1e-3);
        let p_hit = hit67(miss_r);
        let hit = r4 < p_hit;
        if hit { k.hits += 1; c::damage66(c::PLAYER, dmg * diff_recv70(), n); }
        // muzzle flash + tracer (engine space). Muzzle = weapon matrix from last frame, else hand height
        let m = muzzle.unwrap_or(p + Vec3::Y * 1.35 + Vec3::new(to.x, 0., to.z).normalize_or_zero() * 0.5);
        let chest = pp + Vec3::Y * CHEST67;
        let dirv = (chest - m).normalize_or_zero();
        let end = if hit { chest } else {
            let side = Vec3::new(dirv.z, 0., -dirv.x);
            chest + side * ((r1 - 0.5) * 2.0 * miss_r.min(3.0)) + Vec3::Y * ((r2 - 0.5) * miss_r.min(2.0)) + dirv * 15.0
        };
        w.fx.push(Fx67 { a: m, b: m + dirv * 0.4, age: 0., flash: true, sg: sg86, rot: r2 * std::f32::consts::TAU });
        if crate::sr2_gun70::log83() { log::info!("aim83: npc67 {n} flash at {m:.2} (from hand {}) player {pp:.2} dist {:.1} rider {rider:?}", muzzle.is_some(), m.distance(pp)); } // aim83
        // npc69: tracer = a short 2.5 m streak somewhere along the path (a bullet in one frame), not a 15-30 m laser line (8121 shots)
        let path = end - (m + dirv * 0.6);
        let len = path.length();
        let tdir = path / len.max(1e-3);
        let t0 = (r3 * (len - 2.5).max(0.)).min(len);
        w.fx.push(Fx67 { a: m + dirv * 0.6 + tdir * t0, b: m + dirv * 0.6 + tdir * (t0 + 2.5).min(len), age: 0., flash: false, sg: false, rot: 0. });
        let k = w.cops.get_mut(n).unwrap();
        crate::sr2_audio67::shot69(k.gun == Gun::Shotgun, m, chest, end, hit); // audio69: bullet impact / IMP_BULLET_PLAYER + shell casing (sound only)
        log::info!("npc67: {n} fires {:?} d {dist:.1} m dy {:.1} los {} spread {spread:.2} adv {attackers} p_hit {p_hit:.2} -> {} (shots {} hits {})", k.gun, to.y, k.los, if hit { "HIT" } else { "miss" }, k.shots, k.hits);
        if k.ammo == 0 {
            k.reload = if k.gun == Gun::Shotgun { 2.4 } else { 1.6 }; // GUESSED ~ reload clip length
            crate::sr2_sfx61::cue61(rcue, Some(g(p)));
            k.next = 0.3;
        } else {
            // weapons.xtbl npc_refire_delay: glock 400-900 ms, shotgun 1500-2500 ms
            k.next = if k.gun == Gun::Shotgun { 1.5 + 1.0 * r3 } else { 0.4 + 0.5 * r3 };
        }
    }
    diag86(w, pp, dt); // npc86c
    w.log_t += dt;
    if w.log_t > 5.0 {
        w.log_t = 0.;
        let s: Vec<String> = w.cops.iter().map(|(n, k)| format!("{n}:{:?}:{:?}:los{}:{}/{}", k.st, k.gun, k.los as u8, k.hits, k.shots)).collect();
        log::info!("npc67: cops {s:?} player hp {:?}", c::health(c::PLAYER));
        // npc73: glide73 = cop ground velocity vs anim root velocity (window 5 s + run total)
        for (i, g) in w.gl73.iter().enumerate() {
            let mut worst: Vec<(&String, &f32)> = w.gl_cop73.iter().filter(|x| *x.1 > 0.05).collect();
            worst.sort_by(|a, b| b.1.total_cmp(a.1));
            let worst: Vec<String> = worst.iter().take(4).map(|(n, t)| format!("{n}:{t:.1}")).collect();
            log::info!("glide73: {} loco73 {} moving {:.1} s, glide(|dv|>0.5) {:.1} s = {:.0} %, mean |dv| {:.2} m/s, max {:.2}, standing-slide {:.1} s, samples {}, glide src busy {:.1} base {:.1} loco {:.1} s, cml75 {} sep75 {} turn75 {} set76 {} spd76 {}{}",
                if i == 0 { "5s" } else { "TOTAL" }, on73() as u8, g.mov, g.bad, 100. * g.bad / g.mov.max(1e-3), g.sum / g.mov.max(1e-3), g.max, g.slide, g.n, g.busy75, g.base75, g.loco75, cml75() as u8, crate::sr2_combat::sep75_on() as u8, crate::sr2_combat::turn75_on() as u8, set76() as u8, crate::sr2_combat::spd76_on() as u8,
                if i == 1 { format!(" worst {worst:?}") } else { String::new() });
        }
        w.gl73[0] = Gl73::default();
    }
}

/// npc67 (sr2_map, once per frame): answer the police LOS requests with static-world raycasts.
pub(crate) fn phys67(ph: &sr_physics::PhysicsWorld) {
    if !on67() { return; }
    with(|w| {
        let free = |a: Vec3, b: Vec3| { let d = b - a; let len = d.length(); len < 1e-3 || ph.raycast_static(a, d / len, (len - 0.3).max(0.)).is_none() };
        for (n, a, b) in std::mem::take(&mut w.los_req) {
            let clear = if on71() { los71(&free, a, b) } else { free(a, b) };
            w.los.insert(n, clear);
        }
        // npc71: firing-spot candidates: floor under the point, line of fire from its eye, low cover toward the player
        let t = w.t67;
        for (n, pts, pp) in std::mem::take(&mut w.cand_req) {
            let chest = pp + Vec3::Y * CHEST67;
            let cp72 = if on72() { crate::sr2_combat::pos(&n).map(|x| x.0) } else { None }; // npc72
            let mut out = Vec::new();
            for c in pts {
                let Some(h) = ph.raycast_static(c + Vec3::Y * 1.5, Vec3::NEG_Y, 4.0) else { continue };
                let f = Vec3::new(c.x, h.point.y, c.z);
                if (f.y - c.y).abs() > 2.5 { continue; }
                // standing room (no wall within 0.3 m at chest height)
                if [Vec3::X, Vec3::NEG_X, Vec3::Z, Vec3::NEG_Z].iter().any(|d| ph.raycast_static(f + Vec3::Y * 1.2, *d, 0.3).is_some()) { continue; }
                if crate::sr2_cars78::on() && crate::sr2_cars78::inside(ph, f, crate::sr2_cars78::BODY_R78 + 0.1) { continue; } // copnpc78 CARS78: no firing spot inside / against a car body
                let los = los71(&free, f + Vec3::Y * EYE67, chest);
                let to = Vec3::new(chest.x - f.x, 0., chest.z - f.z);
                let cover = to.length() > 2.0 && (ph.raycast_static(f + Vec3::Y * 0.8, to.normalize_or_zero(), 1.6).is_some() || (crate::sr2_cars78::on() && crate::sr2_cars78::car_between(ph, f, to.normalize_or_zero(), 2.5, 0.8))); // copnpc78 CARS78: a car is cover too
                let reach = cp72.is_none_or(|cp| crate::sr2_nav65::walk_clear72(ph, cp, f)); // npc72
                out.push((f, los, cover, reach));
            }
            w.cand.insert(n, (t, out));
        }
    });
}

/// npc71: line of sight = head, chest or hip visible from the eye, or from a 0.4 m side peek (GUESSED: retail perception rays not decoded).
fn los71(free: &dyn Fn(Vec3, Vec3) -> bool, eye: Vec3, chest: Vec3) -> bool {
    let (head, hip) = (chest + Vec3::Y * 0.45, chest - Vec3::Y * 0.35);
    if free(eye, chest) || free(eye, head) || free(eye, hip) { return true; }
    let d = Vec3::new(chest.x - eye.x, 0., chest.z - eye.z).normalize_or_zero();
    let side = Vec3::new(-d.z, 0., d.x) * 0.4;
    // the peek origin must itself be free (not inside a wall)
    (free(eye, eye + side) && (free(eye + side, head) || free(eye + side, chest))) || (free(eye, eye - side) && (free(eye - side, head) || free(eye - side, chest)))
}

/// npc67 (sr2_marker66 particle pass): muzzle flashes + tracers (GUESSED look; retail muzz_handgun_nl / gun_tracer not decoded).
pub(crate) fn cards67() -> Vec<sr_render::ParticleCard> {
    if !on67() { return Vec::new(); }
    let tex86 = if npc86() { TEX86C.with(|t| t.borrow().clone()) } else { None }; // npc86c: retail muzz_handgun_nl / muzz_md flash + gun_tracer bitmaps
    with(|w| w.fx.iter().map(|f| {
        if let Some((fp, fs, tr)) = tex86.as_ref() && !crate::sr2_gun70::tint83() {
            if f.flash && let Some(t) = if f.sg { fs.as_ref().or(fp.as_ref()) } else { fp.as_ref() } {
                // as the player's gun76 flash (0.16 billboard of the retail card at the barrel); short fade over the 0.06 s life (GUESSED)
                let k = 1.0 - (f.age / 0.06).clamp(0., 1.) * 0.6;
                let size = if f.sg { 0.22 } else { 0.15 };
                return sr_render::ParticleCard { pos: f.a + (f.b - f.a).normalize_or_zero() * size * 0.35, axis: Vec3::ZERO, size, rotation: f.rot, colour: [2.2 * k, 1.8 * k, 1.4 * k, 1.0], texture: Some(t.clone()), additive: true, soft: false, uv: [0., 0., 1., 1.], ..Default::default() };
            }
            if !f.flash && let Some(t) = tr.as_ref() {
                return sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: 0.03, colour: [2.0, 1.8, 1.4, 0.8], texture: Some(t.clone()), additive: true, soft: false, swap_uv: true, uv: [0., 0., 1., 1.], ..Default::default() };
            }
        }
        if crate::sr2_gun70::tint83() { return sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: if f.flash { 0.12 } else { 0.03 }, colour: [0.3, 0.6, 4.0, 1.0], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() }; } // aim83 QA: npc67 shots blue
        if f.flash {
            sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: 0.12, colour: [4.0, 2.6, 1.0, 1.0], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() }
        } else {
            sr_render::ParticleCard { pos: f.a, axis: f.b - f.a, size: 0.015, colour: [3.0, 2.4, 1.2, 0.8], additive: true, soft: true, uv: [0., 0., 1., 1.], ..Default::default() }
        }
    }).collect())
}

/// npc67: which retail weapon mesh this cop holds right now (None = holstered / calm).
fn held67(w: &World, name: &str) -> Option<&'static str> {
    let k = w.cops.get(name)?;
    if crate::sr2_shoot86::owns(name) { return Some(crate::sr2_shoot86::gun86()); } // shoot86: retail tss01 inv_item_add("m16") -> long gun (cs_shotgun prop GUESSED stand-in)
    if k.st == St::Calm { return None; }
    match k.gun {
        Gun::Glock => Some("cs_pistol"),
        Gun::Shotgun => Some("cs_shotgun"),
        Gun::None => (k.melee == "nightstick").then_some("cs_nightstick"),
    }
}

/// npc67: retail weapon props (cutscene versions of the weapons: cs_pistol / cs_shotgun / cs_nightstick, meshes.vpp_pc)
/// drawn at the rig tag r-hand (bone R-HandProp). Lives in Sr2Npcs (sr2_mission.rs, 3 hook lines // npc67).
#[derive(Default)]
pub(crate) struct Weap67 {
    rx: Option<std::sync::mpsc::Receiver<(String, Option<crate::sr2_peds::CpuBody>)>>,
    bodies: HashMap<String, crate::sr2_peds::GpuBody>,
    inst: Vec<(String, Mat4, Vec<Vec<Mat4>>)>,
    logged: bool,
}

impl Weap67 {
    /// Before the npc loop: load / upload the props, clear last frame's instances.
    pub(crate) fn begin(&mut self, renderer: &mut sr_render::Renderer, rig: &sr_anim::Rig) {
        self.inst.clear();
        if !on67() { return; }
        if npc86() && TEX86C.with(|t| t.borrow().is_none()) && with(|w| !w.fx.is_empty()) { // npc86c: load the retail effect bitmaps at the first cop shot
            let mut load = |stem: &str| -> Option<String> {
                let bs = effect_bitmaps86c(stem);
                let got = bs.iter().find(|b| crate::sr2_assets::ensure_gpu(renderer, b, &[stem]).is_some()).map(|b| crate::sr2_assets::key(b));
                log::info!("npc86c: effect {stem} bitmaps {bs:?} -> {got:?}");
                got
            };
            let v = (load("muzz_handgun_nl"), load("muzz_md"), load("gun_tracer"));
            TEX86C.with(|t| *t.borrow_mut() = Some(v));
        }
        if self.rx.is_none() && self.bodies.is_empty() {
            let (tx, rx) = std::sync::mpsc::channel();
            let rig = rig.clone();
            let _ = std::thread::Builder::new().name("npc67weap".into()).spawn(move || {
                for m in ["cs_pistol", "cs_shotgun", "cs_nightstick", "cs_ak47"] { if m == "cs_ak47" && !crate::sr2_shoot86::crew86() { continue; } let b = crate::sr2_peds::load_named_body(&rig, m, "", 1); if m == "cs_ak47" && let Some(b) = b.as_ref() { crate::sr2_shoot86::measure_muzzle86(m, b); } let _ = tx.send((m.to_string(), b)); } // crew86c: + cs_ak47 (tss01 m16 crews)
            });
            self.rx = Some(rx);
        }
        if let Some(rx) = &self.rx {
            while let Ok((m, b)) = rx.try_recv() {
                match b.and_then(|b| crate::sr2_peds::upload_body(renderer, b)) {
                    Some(g) => { log::info!("npc67: weapon mesh {m} loaded ({} parts)", g.lods.first().map_or(0, |l| l.len())); self.bodies.insert(m, g); }
                    None => log::warn!("npc67: weapon mesh {m} MISSING"),
                }
            }
        }
    }

    /// Per npc after its global pose: weapon instance at the r-hand tag (+ muzzle position for the tracer).
    pub(crate) fn hand(&mut self, name: &str, rig: &sr_anim::Rig, global: &[Mat4], transform: Mat4, mirror: bool, hidden: bool) {
        if !on67() || hidden { return; }
        let dead77 = crate::sr2_combat::is_dead(name); // story77 LOOT77: a dead NPC drops its weapon (+ retail cts +Loot)
        if dead77 && let Some(lm) = crate::sr2_loot77::loot77(name) && let Some(lb) = self.bodies.get(lm) && let Some((lt, lp)) = crate::sr2_gun70::place71(&crate::sr2_loot77::key77(name), lm, rig, global, transform, mirror, true) { let pals = lb.lods[0].iter().map(|p| vec![lp; p.slots.len()]).collect(); self.inst.push((lm.to_string(), lt, pals)); } // story77
        if !dead77 { crate::sr2_loot77::warm77(name); } // story77
        let Some(m) = crate::sr2_loot77::held77(name, with(|w| prop77(w, name)), with(|w| held67(w, name)), dead77) else { with(|w| { w.hands.remove(name); }); return }; // story77: was held67 only
        let Some(body) = self.bodies.get(m) else { return };
        let tag = rig.tags.iter().find(|t| t.name.eq_ignore_ascii_case("r-hand"));
        let Some(bone) = tag.map(|t| t.bone).or_else(|| rig.find("R-HandProp")) else { return };
        let tv = 1;
        let Some((transform, pal)) = crate::sr2_gun70::place71(name, m, rig, global, transform, mirror, crate::sr2_combat::is_dead(name)) else { return }; // combat71: shared hand placement (HAND71) + drop on death (DROP71)
        // muzzle (prop space): cs_pistol tag muzzle (0, 0.077, 0.191); shotgun GUESSED (0, 0.05, 0.62)
        let mz = match m { "cs_ak47" => crate::sr2_shoot86::muzzle86(m), /* crew86c */ "cs_pistol" => Vec3::new(0., 0.077, 0.191), "cs_shotgun" => if crate::sr2_shoot86::aim86() { Vec3::new(0., 0.055, 0.416) } else { Vec3::new(0., 0.05, 0.62) }, /* aim86b: retail cs_shotgun mesh barrel tip (vertex max z 0.416, y 0.055; = p_shotgun tip z 0.694 in the grip frame) - 0.62 put flash / tracer 0.2 m past the barrel */ _ => Vec3::ZERO };
        let wm = transform * pal * Mat4::from_translation(mz);
        with(|w| { w.hands.insert(name.to_string(), wm); });
        if !self.logged { self.logged = true; log::info!("npc67: {name} holds {m} at {:?} (tag {:?} bone {bone} tv {tv})", wm.w_axis.truncate(), tag.map(|t| (t.translation, t.rotation))); }
        let pals = body.lods[0].iter().map(|p| vec![pal; p.slots.len()]).collect();
        self.inst.push((m.to_string(), transform, pals));
    }

    pub(crate) fn push<'a>(&'a self, out: &mut Vec<sr_render::EntityInstance<'a>>) {
        for (m, t, pals) in &self.inst {
            let Some(b) = self.bodies.get(m) else { continue };
            for (p, pal) in b.lods[0].iter().zip(pals) {
                out.push(sr_render::EntityInstance { model: &p.model, transform: *t, palette: Some(pal), paint: [1.0; 3] });
            }
        }
    }
}

/// npc67: retail weapon-group stance / fire / reload / run-and-gun clip over the combat pose, body turned at the player.
fn pose67(name: &str, rig: &sr_anim::Rig, base: Vec<(Quat, Vec3)>, transform: &mut Mat4) -> Vec<(Quat, Vec3)> {
    with(|w| {
        if let Some(k) = w.cops.get_mut(name) { k.av73 = None; } // npc73: base path unless loco73 says otherwise
        let (Some(_), Some(k), Some(pp)) = (w.data.as_ref(), w.cops.get(name), w.last_player) else { return base };
        let combat73 = on73() && k.st == St::Combat && k.gun != Gun::None || on73() && k.st == St::Combat && k.melee == "nightstick";
        if !combat73 && (k.st == St::Calm || k.aim_w <= 0.01) { return base; }
        if c_busy(name) {
            if let Some(k) = w.cops.get_mut(name) { k.yaw73 = None; }
            // finish86d: a gun cop inside Melee_Range 1.4 attacks through sr2_combat (fists clip gml1_mc_rd_atkr_* with the gun in the hand,
            // d_user_16: shotgun pointed at the sky). Retail weapons.xtbl glock/pump MeleeAttacks StandingSecondary pistol_stand_ns /
            // sg_stand_ns -> AttackAnim 'melee' -> GML1.xtbl Pistol 'melee' = gml1_ps_rd_whip, Shot Gun / AK 'melee' = gml1_ak_rd_whip
            // (CML1 set: cml1_*_rd_whip). VERIFIED names; clip time = sr2_combat attack time scaled to the whip length (GUESSED).
            if npc86() && let (Some(d), Some(k)) = (w.data.as_ref(), w.cops.get(name)) && k.gun != Gun::None && let Some((at, alen)) = crate::sr2_combat::attack69(name) {
                let g = if k.gun == Gun::Glock { "ps" } else { "ak" };
                let cml = is_cml75(w, name);
                let nm = format!("{}_{g}_rd_whip", if cml { "cml1" } else { "gml1" });
                if let Some(cl) = d.clips.get(nm.as_str()).or_else(|| d.clips.get(format!("gml1_{g}_rd_whip").as_str())) {
                    let dur = cl.duration().max(1e-3);
                    let t = (at / alen.max(1e-3)).clamp(0., 0.999) * dur;
                    if at < 0.05 { log::info!("finish86d: {name} {:?} melee -> {nm} (attack {at:.2}/{alen:.2} s, whip {dur:.2} s)", k.gun); }
                    return cl.sample_local_trs(rig, t);
                }
            }
            return base;
        }
        let pos = transform.w_axis.truncate();
        let to = pp - pos;
        let face = to.x.atan2(to.z);
        if on73() && let Some(out) = loco73(w, name, rig, &base, transform, face) { return out; } // npc73
        let (Some(d), Some(k)) = (w.data.as_ref(), w.cops.get(name)) else { return base };
        if !on73() && Vec3::new(to.x, 0., to.z).length_squared() > 0.01 { *transform = Mat4::from_rotation_translation(Quat::from_rotation_y(face), pos); }
        let sp = k.vel.length();
        let moving = sp > 0.4;
        let (rd, fire, rload, f, b, l, r) = match k.gun {
            Gun::Glock => ("gml1_ps_rd", "gml1_ps_rd_fire", "gml1_ps_rd_rload", "gml1_ps_rd_runfr", "gml1_ps_rd_runfr_bck", "gml1_ps_rd_runfr_lft", "gml1_ps_rd_runfr_rgt"),
            Gun::Shotgun => ("gml1_ak_rd", "gml1_sg_rd_fire", "gml1_sg_rd_rload", "gml1_ak_rd_runfr", "gml1_sg_rd_runfr_bck", "gml1_sg_rd_runfr_lft", "gml1_sg_rd_runfr_rgt"),
            Gun::None if k.melee == "nightstick" => ("gml1_1h_rd", "", "", "gml1_1h_rd_run", "gml1_1h_rd_run", "gml1_1h_rd_run", "gml1_1h_rd_run"),
            Gun::None => return base,
        };
        let clip = if moving {
            // strafe clip by the move direction relative to the facing (engine space: +rel = character's left, GUESSED; STILWATER_NPC67_LR=1 swaps)
            let rel = wrap(k.vel.x.atan2(k.vel.z) - face);
            let lr = std::env::var("STILWATER_NPC67_LR").is_ok_and(|v| v.trim() == "1");
            let a = rel.abs();
            if a < std::f32::consts::FRAC_PI_4 { f } else if a > 3. * std::f32::consts::FRAC_PI_4 { b } else if (rel > 0.) != lr { l } else { r }
        } else if k.reload > 0. && !rload.is_empty() { rload } else if !fire.is_empty() && d.clips.get(fire).is_some_and(|c| k.fire_t < c.duration()) { fire } else { rd };
        let Some(c) = d.clips.get(clip).or_else(|| d.clips.get(rd)) else { return base };
        let dur = c.duration().max(1e-3);
        let t = if clip == fire { k.fire_t.min(dur * 0.999) } else if clip == rload { (dur - k.reload.min(dur)).clamp(0., dur * 0.999) } else { k.anim_t % dur };
        let p = c.sample_local_trs(rig, t);
        // npc86c: retail CML1 stand set for CML1 cops + crouch behind the low cover of the chosen firing spot (GUESSED trigger: standing
        // within 0.9 m of a cover spot; retail UseCover / crouch states, clips VERIFIED names in anims.vpp_pc)
        let p = if npc86() && !moving && k.gun != Gun::None { stand86(d, k, name, is_cml75(w, name), pos, rig).unwrap_or(p) } else { p };
        if k.aim_w >= 1.0 { p } else { sr_anim::sr2_pose::blend_local(&base, &p, k.aim_w) }
    })
}

// ------------------------------------------------------------------------------------------------
// npc73: retail ready locomotion (direction + gait blend, ground-speed phase) and the glide73 metric
// ------------------------------------------------------------------------------------------------

/// Move direction of set entry i [fwd, lft, bck, rgt] in the character frame, radians, + = character left (engine +X).
/// 8942: the clip headers of gml1_ps/ak_rd_* carry the root distance on +Z for every direction (only gml1_mc_rd_walk_* have a real
/// vector) -> the direction comes from the retail state / file name, the magnitude from the header.
fn ang73(i: usize) -> f32 { [0., std::f32::consts::FRAC_PI_2, std::f32::consts::PI, -std::f32::consts::FRAC_PI_2][i & 3] }

/// The 2 clips of `set` around local direction `rel` with angular weights.
fn dir73<'a>(d: &'a Loaded, set: &[&'static str; 4], rel: f32) -> Vec<(&'a Arc<Sr2Clip>, f32, f32)> {
    let mut v: Vec<(&Arc<Sr2Clip>, f32)> = set.iter().enumerate().filter_map(|(i, n)| d.clips.get(n).map(|c| (c, ang73(i)))).filter(|c| c.0.root_speed > 0.05).collect();
    if v.is_empty() { return Vec::new(); }
    if v.len() == 1 { return vec![(v[0].0, 1.0, v[0].1)]; }
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    let tau = std::f32::consts::TAU;
    for i in 0..v.len() {
        let (a, b) = (v[i], v[(i + 1) % v.len()]);
        let gap = (b.1 - a.1).rem_euclid(tau);
        let off = (rel - a.1).rem_euclid(tau);
        if gap > 1e-3 && off <= gap { let t = off / gap; return vec![(a.0, 1. - t, a.1), (b.0, t, b.1)]; }
    }
    vec![(v[0].0, 1.0, v[0].1)]
}

/// npc73: moving cop in combat -> retail ready-locomotion pose; standing -> None (npc67 stance / fire / reload path with a
/// smoothed body turn). Sets k.av73 (anim root velocity, engine world) for glide73.
fn loco73(w: &mut World, name: &str, rig: &sr_anim::Rig, base: &[(Quat, Vec3)], transform: &mut Mat4, face: f32) -> Option<Vec<(Quat, Vec3)>> {
    let dt = w.dt73;
    let (Some(d), Some(k)) = (w.data.as_ref(), w.cops.get(name)) else { return None };
    let pos = transform.w_axis.truncate();
    let fz = transform.z_axis;
    let fy = fz.x.atan2(fz.z); // fighter yaw (sr2_combat: move direction while walking, face66 at the player)
    let vel = Vec3::new(k.vel.x, 0., k.vel.z);
    let sp = vel.length();
    let moving = sp > 0.4;
    let cml = is_cml75(w, name); // npc75: retail CML1 cop set
    let (walk, jog): (&[&'static str; 4], Option<&[&'static str; 4]>) = match (k.gun, cml) {
        (Gun::Glock, false) => (&PS_WALK73, Some(&PS_JOG73)),
        (Gun::Shotgun, false) => (&AK_WALK73, Some(&AK_JOG73)),
        (Gun::None, false) => (&MC_WALK73, None),
        (Gun::Glock, true) => (&CML_PS_WALK75, Some(&CML_PS_JOG75)),
        (Gun::Shotgun, true) => (&CML_AK_WALK75, Some(&CML_AK_JOG75)),
        (Gun::None, true) => (&CML_MC_WALK75, None),
    };
    let mc_walk = d.clips.get(MC_WALK73[0]).map_or(1.6, |c| c.root_speed);
    // nightstick cop running in from afar: retail Default 'run' facing the run direction = base path
    // 8942: pol1_mc_rd_walk (POL1 Melee walk/run ready) is a 0.51 m/s shuffle -> forward approach = base walk/run facing the
    // move direction; the ready shuffle only for slow side / back steps around the target (GUESSED split)
    let relp = wrap(vel.x.atan2(vel.z) - face);
    let base_run = k.gun == Gun::None && moving && (relp.abs() < 1.0 || sp > 1.6);
    let _ = mc_walk;
    let aiming = k.gun == Gun::None || k.aim_w > 0.5;
    let target = if base_run || !aiming && moving { if moving { vel.x.atan2(vel.z) } else { fy } } else { face };
    let y0 = k.yaw73.unwrap_or(fy);
    let yaw = y0 + wrap(target - y0) * (1. - (-TURN73 * dt).exp());
    if base_run {
        // base walk/run of the fighter yaw: keep the rendered yaw on it (no snap when the ready walk takes over)
        if let Some(k) = w.cops.get_mut(name) { k.yaw73 = Some(fy); }
        return Some(base.to_vec());
    }
    *transform = Mat4::from_rotation_translation(Quat::from_rotation_y(yaw), pos);
    if !moving {
        if let Some(k) = w.cops.get_mut(name) { k.yaw73 = Some(yaw); k.av73 = Some(Vec3::ZERO); }
        return None;
    }
    let rel = wrap(vel.x.atan2(vel.z) - yaw);
    let wv = dir73(d, walk, rel);
    if wv.is_empty() { return None; }
    let jv = jog.map(|j| dir73(d, j, rel)).unwrap_or_default();
    let spd = |v: &[(&Arc<Sr2Clip>, f32, f32)]| v.iter().map(|(c, w, _)| c.root_speed * w).sum::<f32>();
    let (ws, js) = (spd(&wv), spd(&jv));
    let g = if jv.is_empty() || js <= ws + 0.05 { 0. } else { ((sp - ws) / (js - ws)).clamp(0., 1.) };
    let mut samples: Vec<(&Arc<Sr2Clip>, f32, f32)> = wv.iter().map(|&(c, w, a)| (c, w * (1. - g), a)).collect();
    samples.extend(jv.iter().map(|&(c, w, a)| (c, w * g, a)));
    samples.retain(|s| s.1 > 1e-3);
    let stride: f32 = samples.iter().map(|(c, w, _)| c.root_speed * c.duration() * w).sum::<f32>().max(0.2); // m per cycle
    let mut rootv = Vec3::ZERO; // blended root displacement per cycle, character local (+Z fwd, +X left)
    for (c, w, a) in &samples {
        let a = *a;
        rootv += Vec3::new(a.sin(), 0., a.cos()) * c.root_speed * c.duration() * *w;
    }
    // npc75 DIAG75: blending two direction clips 90 deg apart shortens the blended step (|rootv| = 0.71 stride at 45 deg) -> the cycle
    // rate follows the blended displacement, so the feet cover the real ground distance on diagonals (old: stride = weighted length)
    let rate = if diag75() { sp / rootv.length().max(0.2) } else { sp / stride }; // cycles / s: feet locked to the ground
    let ph = (k.ph73 + dt * rate).rem_euclid(1.0);
    let mut pose: Option<Vec<(Quat, Vec3)>> = None;
    let mut acc = 0.;
    for (c, w, _) in &samples {
        let p = c.sample_local_trs(rig, ph * c.duration() * 0.999);
        acc += w;
        pose = Some(match pose { None => p, Some(q) => sr_anim::sr2_pose::blend_local(&q, &p, w / acc) });
    }
    let av = Quat::from_rotation_y(yaw) * (rootv * rate);
    if let Some(k) = w.cops.get_mut(name) { k.ph73 = ph; k.yaw73 = Some(yaw); k.av73 = Some(av); }
    pose
}

/// npc73: glide73 sample for one cop (after its pose): ground velocity (fighter position) vs anim root velocity.
fn glide73(name: &str, transform: &Mat4) {
    let pos = transform.w_axis.truncate();
    let fwd = { let z = transform.z_axis; Vec3::new(z.x, 0., z.z).normalize_or_zero() };
    // base path estimate: sr2_combat npc_frame plays the male Sr2PedClips loop at clamp(speed / root, 0.3, 2) along the fighter yaw
    let walker = crate::sr2_combat::walkers69().into_iter().find(|x| x.0 == name).map(|x| (x.2, x.3));
    let busy = c_busy(name);
    let roots76: Option<Vec<f32>> = if set76() { base_set75(name).map(|s| [sr_anim::sr2_pose::Sr2PedState::Walk, sr_anim::sr2_pose::Sr2PedState::Run, sr_anim::sr2_pose::Sr2PedState::Sprint].iter().map(|st| s.get(*st, 0).map_or(0., |c| c.root_speed)).collect()) } else { None }; // npc76
    with(|w| {
        let dt = w.dt73;
        let roots: Vec<f32> = roots76.unwrap_or_else(|| (if is_cml75(w, name) { &CML_BASE75 } else { &BASE73 }).iter().map(|n| w.data.as_ref().and_then(|d| d.clips.get(n)).map_or(0., |c| c.root_speed)).collect());
        let rider76 = w.riders.contains_key(name); // npc76: seated riders move with their vehicle (shortbus c039/c040 = 8-10 m/s 'glide')
        let Some(k) = w.cops.get_mut(name) else { return };
        if rider76 { k.gl_last = None; k.pv75 = Vec3::ZERO; k.av75 = Vec3::ZERO; return; }
        let last = k.gl_last.replace(pos);
        let Some(l) = last else { return };
        if dt <= 1e-4 { return; }
        let pv = Vec3::new(pos.x - l.x, 0., pos.z - l.z) / dt;
        if pv.length() > 12. { return; } // teleport / seat / exit clip
        k.pv75 = k.pv75.lerp(pv, (dt * 10.).min(1.)); // npc75: 0.1 s smoothing (a per-frame steering zigzag is not visible, a lasting mismatch is)
        let pv = k.pv75;
        let src75 = if busy { 0usize } else if k.av73.is_some() { 2 } else { 1 }; // npc75: glide source
        let av = match k.av73.take() {
            Some(v) => v,
            None => {
                let s = match walker { Some((s, down)) if !busy && !down => s, _ => 0. };
                if s < 0.15 || roots.len() < 3 || roots[0] <= 0. { Vec3::ZERO } else {
                    let walk = roots[0].max(0.5);
                    let run = roots[1].max(walk + 0.5);
                    let r = if s < (walk + run) * 0.5 { roots[0] } else if s < run * 1.3 { roots[1] } else { roots[2].max(roots[1]) };
                    fwd * r * (s / r.max(1e-3)).clamp(0.3, 2.0)
                }
            }
        };
        let av_raw76 = av;
        k.av75 = k.av75.lerp(av, (dt * 10.).min(1.)); // npc76: same 0.1 s smoothing as pv75
        let av = k.av75;
        let dv = (pv - av).length();
        let moving = pv.length() > 0.2 || av.length() > 0.2;
        let slide = av.length() < 0.05 && pv.length() > 0.3;
        for g in w.gl73.iter_mut() {
            g.n += 1;
            if moving { g.mov += dt; g.sum += dv * dt; g.max = g.max.max(dv); if dv > 0.5 { g.bad += dt; match src75 { 0 => g.busy75 += dt, 2 => g.loco75 += dt, _ => g.base75 += dt } } }
            if slide { g.slide += dt; }
        }
        if moving && dv > 0.5 { *w.gl_cop73.entry(name.to_string()).or_default() += dt; }
        // npc77: dbg_t73 counts down once per frame in step() (was per cop sample = many lines/s with many cops)
        if dv > 1.0 && w.dbg_t73 <= 0. {
            w.dbg_t73 = 1.0;
            let k = &w.cops[name];
            log::info!("glide73 dbg: {name} {:?} gun {:?} aim {:.2} pv {:.2} ({:.2} {:.2}) av {:.2} ({:.2} {:.2}) vel {:.2} walker {:?} busy {busy} yaw73 {:?} raw av {:.2} fwd ({:.2} {:.2})",
                k.st, k.gun, k.aim_w, pv.length(), pv.x, pv.z, av.length(), av.x, av.z, k.vel.length(), walker, k.yaw73, av_raw76.length(), fwd.x, fwd.z);
        }
    });
}

// ------------------------------------------------------------------------------------------------
// npc75: retail cop anim set (npc_cop / snpc_guards Anim_Set = CML1, character xtbl) + evidence dump
// ------------------------------------------------------------------------------------------------

/// npc75: STILWATER_CML75 (npc77: default ON, =0 old). Retail npc_cop and snpc_guards characters carry Anim_Set = CML1
/// (body72 dumps npc_cop_cha / snpc_guards_cha), not GML1: cops walk / run / stand with cml1_bs_* and move ready with cml1_*_rd_*.
pub(crate) fn cml75() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on67() && std::env::var("STILWATER_CML75").map_or(true, |v| v.trim() != "0") /* npc77: default ON (verified 9321), =0 old */)
}

#[cfg(test)]
mod npc75_tests {
    use std::fmt::Write as _;
    /// npc75: retail CML1 / Life tables + root motion of cop locomotion clips -> SaintsRow/_engine_scratch/s75/npc75
    #[test]
    #[ignore]
    fn npc75_dump() {
        let out = std::path::PathBuf::from("../../../_engine_scratch/s75/npc75");
        std::fs::create_dir_all(&out).unwrap();
        if let Some(inst) = sr_formats::sr2_tables::Sr2Install::find_default() {
            for f in ["CML1.xtbl", "CML_Life.xtbl", "POL_Life.xtbl", "GML_Life.xtbl", "character.xtbl"] {
                match inst.read(f) { Some(d) => { std::fs::write(out.join(f), d).unwrap(); println!("npc75 dump {f}"); } None => println!("npc75 dump {f} MISSING") }
            }
        }
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { println!("npc75: no install"); return };
        let v = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).unwrap();
        let Some(rig) = crate::sr2_peds::load_rig2() else { println!("npc75: no rig"); return };
        let mut s = String::new();
        for e in &v.entries {
            let l = e.name.to_ascii_lowercase();
            if !l.ends_with(".anim_pc") { continue; }
            let keep = l.starts_with("cml1_") || l.starts_with("pol1_bs_walk") || l.starts_with("pol1_bs_run") || l.starts_with("pol1_bs_sd.") || l.starts_with("pol1_mc_rd_walk")
                || l.starts_with("gml1_bs_walk") || l.starts_with("gml1_bs_run") || l.starts_with("gml1_bs_sprint") || l.starts_with("gml1_bs_sd") && (l.contains("trn") || l.contains("sttle"))
                || l.starts_with("gml1_ps_rd_walk") || l.starts_with("gml1_ps_rd_jog") || l.starts_with("gml1_ak_rd_walk") || l.starts_with("gml1_ak_rd_jog") || l.starts_with("gml1_mc_rd_walk") || l.starts_with("gml1_mc_rd_sttle");
            if !keep { continue; }
            let n = &e.name[..e.name.len() - 8];
            if let Ok(d) = v.read(e) && let Ok(c) = super::Sr2Clip::parse(n, &d, &rig) {
                let r = c.anim.root_motion_translation;
                let _ = writeln!(s, "{n} dur {:.3} root ({:.3} {:.3} {:.3}) speed {:.2} mapped {}", c.duration(), r.x, r.y, r.z, c.root_speed, c.mapped);
            }
        }
        std::fs::write(out.join("clips75.txt"), &s).unwrap();
        println!("npc75 dump clips75: {} lines", s.lines().count());
    }
}

/// npc75: retail CML1 clip names (anims.vpp_pc VERIFIED present). Base: stand / walk / run; sprint = cml1_bs_run (CML1.xtbl, npc76).
const CML_SD75: &str = "cml1_bs_sd";
const CML_BASE75: [&str; 3] = ["cml1_bs_walk", "cml1_bs_run", "cml1_bs_run"]; // npc76: CML1.xtbl Default sprint = cml1_bs_run VERIFIED (was gml1_bs_sprint GUESSED)
/// npc75: ready locomotion [fwd, left, back, right] (CML1.xtbl VERIFIED: Pistol walk ready = cml1_ps_rd_walk*, run ready = cml1_ps_run*;
/// Shot Gun walk ready = cml1_ak_rd_walk*, run ready = cml1_ak_rd_run*; Default 'walk ready' = cml1_mc_rd_walk (sides: gml1, GUESSED))
const CML_PS_WALK75: [&str; 4] = ["cml1_ps_rd_walk", "cml1_ps_rd_walk_lft", "cml1_ps_rd_walk_bck", "cml1_ps_rd_walk_rgt"];
const CML_PS_JOG75: [&str; 4] = ["cml1_ps_run", "cml1_ps_run_lft", "cml1_ps_run_bck", "cml1_ps_run_rgt"]; // CML1.xtbl Pistol 'run ready*' VERIFIED
const CML_AK_WALK75: [&str; 4] = ["cml1_ak_rd_walk", "cml1_ak_rd_walk_lft", "cml1_ak_rd_walk_bck", "cml1_ak_rd_walk_rgt"];
const CML_AK_JOG75: [&str; 4] = ["cml1_ak_rd_run", "cml1_ak_rd_run_lft", "cml1_ak_rd_run_bck", "cml1_ak_rd_run_rgt"];
const CML_MC_WALK75: [&str; 4] = ["cml1_mc_rd_walk", "gml1_mc_rd_walk_lft", "gml1_mc_rd_walk_bck", "gml1_mc_rd_walk_rgt"];
static CML_SET75: std::sync::OnceLock<sr_anim::sr2_pose::Sr2PedClips> = std::sync::OnceLock::new();

/// npc75 (sr2_mission Sr2Npcs::update): base clip set of a mission NPC - Some(CML1 set) for a CML1 cop when STILWATER_CML75=1.
pub(crate) fn base_set75(name: &str) -> Option<&'static sr_anim::sr2_pose::Sr2PedClips> {
    if set76() && let Some(s) = with(|w| w.set76.1.get(name).cloned()) && let Some(c) = SETS76.lock().unwrap().as_ref().and_then(|m| m.get(&s).copied()) { return Some(c); } // npc76
    if !cml75() { return None; }
    let set = CML_SET75.get()?;
    with(|w| w.cml75.contains(name)).then_some(set)
}
fn is_cml75(w: &World, name: &str) -> bool { cml75() && w.cml75.contains(name) }

/// npc75 DIAG75: STILWATER_DIAG75 (npc77: default ON, verified 9562 loco glide 32->23 s, =0 old): loco73 cycle rate from the blended root displacement (diagonal strafes).
fn diag75() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_DIAG75").map_or(true, |v| v.trim() != "0") /* npc77: default ON */) }

/// npc76 SET76: STILWATER_SET76 (npc77: default ON, =0 old). Every mission NPC uses the retail base set of its character's
/// Anim_Set (<preset>_pre Character -> <character>_cha Anim_Set -> <SET>.xtbl Skeleton_Set, group Default: stand / walk + 'walk variant N'
/// / run / sprint; a state missing there comes from the Parent_Skeleton chain) instead of the generic gml1/gfl1 ambient set.
/// npc_cop / snpc_guards = CML1, snpc_doctor = PML1 (npc75 finding) etc. A set without stand + walk is not used (old set).
/// npc77 RELOAD77: STILWATER_RELOAD77 (default OFF until verified, =1 on): reload the police66 data when the mission / preset set changes.
fn reload77() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_RELOAD77").is_ok_and(|v| v.trim() == "1")) }
pub(crate) fn set76() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on67() && std::env::var("STILWATER_SET76").map_or(true, |v| v.trim() != "0") /* npc77: default ON (verified 9321), =0 old */)
}
/// npc76: Anim_Set name -> its base set (leaked once per set and process: a handful of sets, each a few clips).
static SETS76: std::sync::Mutex<Option<HashMap<String, &'static sr_anim::sr2_pose::Sr2PedClips>>> = std::sync::Mutex::new(None);

/// npc76: base-state clip names of a retail Skeleton_Set (+ parent chain), Default group, by our state.
fn set76_names(inst: &sr_formats::sr2_tables::Sr2Install, set: &str) -> Vec<(sr_anim::sr2_pose::Sr2PedState, Vec<String>)> {
    use sr_anim::sr2_pose::Sr2PedState as S;
    let mut out: Vec<(S, Vec<String>)> = Vec::new();
    let mut cur = set.to_string();
    for _ in 0..6 {
        let Ok(x) = inst.xtbl(&cur) else { break };
        let Some(r) = x.records().first() else { break };
        if let Some(gs) = r.child("Groups") {
            for g in gs.children_named("Group").filter(|g| g.get("group").is_some_and(|n| n.eq_ignore_ascii_case("Default"))) {
                let Some(sts) = g.child("States") else { continue };
                for st in sts.children_named("State") {
                    let id = st.get("ID").unwrap_or("").to_ascii_lowercase();
                    let s = match id.as_str() { "stand" => S::Idle, "walk" => S::Walk, "run" => S::Run, "sprint" => S::Sprint, x if x.starts_with("walk variant") => S::Walk, _ => continue };
                    if out.iter().any(|(o, _)| *o == s) && cur != set { continue; } // parent only fills missing states
                    let files: Vec<String> = st.children_named("Animation").filter_map(|a| a.str("Filename")).map(|f| f.trim_end_matches(".animx").trim_end_matches(".ANIMX").to_ascii_lowercase()).collect();
                    match out.iter_mut().find(|(o, _)| *o == s) {
                        Some((_, v)) => { for f in files { if !v.contains(&f) { v.push(f); } } }
                        None => out.push((s, files)),
                    }
                }
            }
        }
        match r.str("Parent_Skeleton") { Some(p) if !p.eq_ignore_ascii_case(&cur) => cur = p.to_string(), _ => break }
    }
    out
}

fn load_sets76(inst: &sr_formats::sr2_tables::Sr2Install, rig: &sr_anim::Rig, sets75: &HashMap<String, String>) {
    let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { return };
    let Ok(v) = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")) else { return };
    let mut want: Vec<&String> = sets75.values().collect();
    want.sort(); want.dedup();
    for set in want {
        if SETS76.lock().unwrap().as_ref().is_some_and(|m| m.contains_key(set)) { continue; }
        let mut out = sr_anim::sr2_pose::Sr2PedClips::default();
        let mut desc = Vec::new();
        for (st, files) in set76_names(inst, set) {
            let clips: Vec<Sr2Clip> = files.iter().filter_map(|f| v.find(&format!("{f}.anim_pc")).and_then(|e| v.read(e).ok()).and_then(|d| Sr2Clip::parse(f, &d, rig).ok())).filter(|c| c.anim.ticks > 0).collect();
            desc.push(format!("{st:?} {}/{} {:?} {:.2} m/s", clips.len(), files.len(), files.first(), clips.first().map_or(0., |c| c.root_speed)));
            if !clips.is_empty() { out.clips.insert(st, clips); }
        }
        let ok = out.clips.contains_key(&sr_anim::sr2_pose::Sr2PedState::Idle) && out.clips.contains_key(&sr_anim::sr2_pose::Sr2PedState::Walk);
        log::info!("npc76: SET76 {set} base set {} : {}", if ok { "USED" } else { "incomplete -> old set" }, desc.join(", "));
        if ok { SETS76.lock().unwrap().get_or_insert_with(HashMap::new).insert(set.clone(), Box::leak(Box::new(out))); }
    }
}

// ------------------------------------------------------------------------------------------------
// story76 LOCK76: retail ai_rank_attribs.xtbl <Firearms> Weapon_lock_on_constant ("Weapon spread lock-on angle", degrees) +
// Weapon_lock_on_time (s): Rank 0..3 = 13/6, 12/6, 11/5, 10/5 (VERIFIED dump _engine_scratch/s65/fight65/x). Before s76 the constant
// was ignored and the spread ran NPC_Spread_Max -> Min over the lock time from the cop's combat start (all cops fully locked 6 s
// after the alarm, even on a player they had never seen). LOCK76: spread = NPC_Spread_Min x attacker advantage x npc_weapon_spread
// + lock-on angle x (1 - lock), lock = time since this cop acquired the player / lock time. GUESSED: cops use Rank 1 (Patrolman
// spawn_info_ranks rank_numeric 1), the lock restarts when the cop has not fired at the player for LOST76 s (lost sight / target),
// the npc_weapon_spread multiplier scales the weapon spread only (not the lock-on angle). STILWATER_LOCK76=1 on (default OFF).
// ------------------------------------------------------------------------------------------------
const LOCKC76: f32 = 12.0; // Rank 1 Weapon_lock_on_constant (deg)
const LOCKT76: f32 = 6.0; // Rank 1 Weapon_lock_on_time (s)
const LOST76: f32 = 3.0; // GUESSED: no shot for this long = target lost, lock-on starts over
fn lock76_on() -> bool { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *ON.get_or_init(|| std::env::var("STILWATER_LOCK76").is_ok_and(|v| v.trim() == "1")) }
thread_local! { static LOCK76: RefCell<HashMap<String, (f32, f32)>> = RefCell::new(HashMap::new()); }
/// story76: spread (deg) of this shot under the retail lock-on model; `t` = police clock (s), called once per shot.
fn lock76(n: &str, t: f32, smin_adv: f32, mult: Option<f32>) -> f32 {
    let start = LOCK76.with(|m| {
        let mut m = m.borrow_mut();
        let e = m.entry(n.to_string()).or_insert((t, t));
        if t - e.1 > LOST76 { e.0 = t; log::info!("lock76: {n} lock-on starts over (no shot for {:.1} s)", t - e.1); }
        e.1 = t;
        e.0
    });
    let l = ((t - start) / LOCKT76).clamp(0.0, 1.0);
    smin_adv * mult.unwrap_or(1.0).max(0.1) + LOCKC76 * (1.0 - l)
}

/// story77 LOOT77: the cop's weapon prop regardless of combat state (a cop killed while calm still drops his gun).
fn prop77(w: &World, name: &str) -> Option<&'static str> {
    let k = w.cops.get(name)?;
    match k.gun { Gun::Glock => Some("cs_pistol"), Gun::Shotgun => Some("cs_shotgun"), Gun::None => (k.melee == "nightstick").then_some("cs_nightstick") }
}

// ------------------------------------------------------------------------------------------------
// npc86c: on-foot combat diagnostics (barrel -> player aim error, stuck walkers, spacing) + QA side cam
// ------------------------------------------------------------------------------------------------

fn diag86(w: &mut World, pp: Vec3, dt: f32) {
    use crate::sr2_combat as c;
    let chest = pp + Vec3::Y * CHEST67;
    let names: Vec<String> = w.cops.iter().filter(|(n, k)| k.st == St::Combat && !crate::sr2_shoot86::owns(n) && !w.riders.contains_key(*n)).map(|(n, _)| n.clone()).collect();
    let mut pos: Vec<(String, Vec3)> = Vec::new();
    for n in &names {
        let Some((p, _)) = c::pos(n) else { continue };
        if c::is_dead(n) { continue; }
        pos.push((n.clone(), p));
        let moving = matches!(c::state66(n), Some((c::Order::MoveTo { .. }, _)));
        let hand = w.hands.get(n).copied();
        let (gun, shots, reload, aim_w) = { let k = &w.cops[n]; (k.gun, k.shots, k.reload, k.aim_w) };
        let d = w.d86.entry(n.clone()).or_default();
        d.t += dt;
        if moving { d.mov += dt; }
        if d.t >= 1.5 {
            if moving && Vec3::new(p.x - d.at.x, 0., p.z - d.at.z).length() < 0.4 { d.stuck += d.t; }
            d.t = 0.; d.at = p;
        }
        if shots > d.fired { d.fired = shots; }
        if reload > 0. && d.reloads == 0 { d.reloads = 1; }
        if gun != Gun::None && aim_w > 0.9 && reload <= 0. && !c::state66(n).is_none_or(|x| x.1) && let Some(m) = hand { // aiming only (not lowered / reloading / melee)
            let mz = m.w_axis.truncate();
            let to = chest - mz;
            if to.length() > 2.0 {
                let bz = m.z_axis.truncate().normalize_or_zero();
                let tn = to.normalize();
                let e = bz.dot(tn).clamp(-1., 1.).acos().to_degrees();
                let ye = wrap(bz.x.atan2(bz.z) - tn.x.atan2(tn.z)).to_degrees().abs();
                let pe = (bz.y.asin() - tn.y.asin()).to_degrees();
                d.aim_n += 1; d.aim_sum += e; d.aim_max = d.aim_max.max(e); d.yaw_sum += ye; d.pit_sum += pe;
            }
        }
    }
    w.d86_t += dt;
    if w.d86_t < 5.0 { return; }
    w.d86_t = 0.;
    let mut close = 0; let mut minp = f32::MAX;
    for i in 0..pos.len() { for j in i + 1..pos.len() { let dd = Vec3::new(pos[i].1.x - pos[j].1.x, 0., pos[i].1.z - pos[j].1.z).length(); minp = minp.min(dd); if dd < 1.5 { close += 1; } } }
    let mut rows = Vec::new();
    for (n, p) in &pos {
        let Some(d) = w.d86.get_mut(n) else { continue };
        let k = &w.cops[n];
        let fy = c::pos(n).map_or(0., |x| x.1);
        let face_err = wrap(fy - (pp.x - p.x).atan2(pp.z - p.z)).to_degrees().abs();
        rows.push(format!("{n}:{:?} d{:.1} aim {:.0}/{:.0}max (yaw {:.0} pitch {:+.0}) face {face_err:.0} stuck {:.1}/{:.1}s shots {} los {}",
            k.gun, Vec3::new(pp.x - p.x, 0., pp.z - p.z).length(), d.aim_sum / d.aim_n.max(1) as f32, d.aim_max, d.yaw_sum / d.aim_n.max(1) as f32, d.pit_sum / d.aim_n.max(1) as f32, d.stuck, d.mov, k.shots, k.los as u8));
        d.aim_n = 0; d.aim_sum = 0.; d.aim_max = 0.; d.yaw_sum = 0.; d.pit_sum = 0.;
    }
    if !rows.is_empty() { log::info!("npc86c diag: {} combat cops, pairs<1.5m {close}, min gap {:.1} | {}", pos.len(), if minp == f32::MAX { 0. } else { minp }, rows.join(" | ")); }
}

/// npc86c QA-only (STILWATER_NPC86_QA_CAM=1, unset = nothing): side view of an engaged on-foot cop (cycles every 6 s) with the
/// player in frame; =2 = behind-the-cop view toward the player.
pub(crate) fn qa_cam86c() -> Option<(Vec3, Vec3)> {
    static MODE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let mode = *MODE.get_or_init(|| std::env::var("STILWATER_NPC86_QA_CAM").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0));
    if mode == 0 || !on() { return None; }
    with(|w| {
        let pp = w.last_player?;
        let mut v: Vec<(String, Vec3)> = w.cops.iter().filter(|(n, k)| k.st == St::Combat && !crate::sr2_shoot86::owns(n) && !w.riders.contains_key(*n) && !crate::sr2_combat::is_dead(n))
            .filter_map(|(n, _)| crate::sr2_combat::pos(n).map(|x| (n.clone(), x.0))).filter(|(_, p)| p.distance(pp) < if mode == 1 { 18. } else { 30. } && (p.y - pp.y).abs() < 4.).collect();
        if v.is_empty() { return None; }
        v.sort_by(|a, b| a.0.cmp(&b.0));
        w.cam86.0 += w.dt73;
        if w.cam86.0 > 6.0 { w.cam86.0 = 0.; w.cam86.1 += 1; }
        let (_, cp) = &v[w.cam86.1 % v.len()];
        let d = Vec3::new(pp.x - cp.x, 0., pp.z - cp.z);
        let len = d.length().max(0.5);
        let f = d / len;
        if mode == 2 { return Some((*cp - f * 3.0 + Vec3::Y * 1.9 + Vec3::new(f.z, 0., -f.x) * 0.8, *cp + f * 6.0 + Vec3::Y * 1.2)); }
        let side = Vec3::new(-f.z, 0., f.x);
        if mode == 3 { return Some((*cp + side * 3.2 + f * 0.8 + Vec3::Y * 1.5, *cp + f * 1.0 + Vec3::Y * 1.2)); } // close side view along the cop -> player line
        let k = (len * 0.75 + 2.0).clamp(3.5, 14.0);
        let mid = (*cp + pp) * 0.5;
        Some((mid + side * k + Vec3::Y * 2.0, mid + Vec3::Y * 0.9))
    })
}

/// npc86c: STILWATER_NPC86 (default ON, =0 old): engaged gun cops strafe at full speed (no TURN75 brake), cts posts with a
/// small leash are held, AIM86C barrel aim.
pub(crate) fn npc86() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| { let on = std::env::var("STILWATER_NPC86").map_or(true, |v| v.trim() != "0"); log::info!("npc86c: {}", if on { "on (strafe without TURN75 brake, cts posts held, measured barrel aim)" } else { "off" }); on })
}
const POST86: f32 = 2.5; // GUESSED: retail cts +Leash below this = "stand here" post (tss01 docks: 0.75-2.38 m roof / hill / booth cops)
const AIM86C_SP: f32 = 40.0; // GUESSED max correction on Spine (deg)
const AIM86C_CH: f32 = 50.0; // GUESSED max correction on Spine1 (deg)

/// npc86c: an engaged gun cop moves while facing the player (strafe / back-off / reposition with the retail ready-locomotion clips,
/// loco73) -> sr2_combat must not slow the step by the angle between the walk direction and the body (TURN75 is for calm walkers).
/// 10840: TURN75 multiplied a backward step by 0 and a side step by 0.17 while police66 face66'd the body at the player every
/// frame -> 'stuck' 30-60 % of every MoveTo (diag), nav71 'wedged -> sidestep' / nav72 'hold' loops, re-picks.
pub(crate) fn strafe86(who: &str) -> bool { on() && on67() && npc86() && with(|w| w.cops.get(who).is_some_and(|c| c.st == St::Combat && c.gun != Gun::None && !w.riders.contains_key(who))) }

/// npc86c AIM86C: the retail stand / fire / strafe clips point the gun along the clip's own forward at chest height; the cop's
/// body only yaws at the player (smoothed, TURN73) -> barrel 15-50 deg off the player (10840 diag: mean yaw 5-40, pitch +5..+50
/// i.e. above a player below / beside the cop). Measure the DRAWN barrel (sr2_gun70::hand_pal71 = the prop frame, item +Z = barrel,
/// combat72 VERIFIED) in rig space and rotate Spine (half) then Spine1 by the shortest arc to the player's chest (aim86b method,
/// on-foot). Recomputed every frame except while the fire clip plays (stored correction kept = the clip's recoil still shows).
fn aim86c(name: &str, rig: &sr_anim::Rig, mut out: Vec<(Quat, Vec3)>, transform: &Mat4) -> Vec<(Quat, Vec3)> {
    if !npc86() { return out; }
    let Some((gun, aim_w, firing, reload, pp, dt)) = with(|w| {
        let k = w.cops.get(name)?;
        if k.st != St::Combat || k.gun == Gun::None || w.riders.contains_key(name) || crate::sr2_shoot86::owns(name) { return None; }
        let fire = if k.gun == Gun::Shotgun { "gml1_sg_rd_fire" } else { "gml1_ps_rd_fire" };
        let fd = w.data.as_ref().and_then(|d| d.clips.get(fire)).map_or(0.3, |c| c.duration());
        Some((k.gun, k.aim_w, k.fire_t < fd, k.reload > 0., w.last_player?, w.dt73))
    }) else { return out };
    if c_busy(name) || reload || aim_w < 0.05 {
        with(|w| if let Some(k) = w.cops.get_mut(name) { k.aim86c = None; });
        return out;
    }
    let (Some(sp), Some(ch)) = (rig.find("Spine"), rig.find("Spine1")) else { return out };
    if sp == ch || out.len() != rig.bones.len() { return out; }
    let item = if gun == Gun::Shotgun { "cs_shotgun" } else { "cs_pistol" };
    let mirror = crate::sr2_peds::mirror51();
    let mut t = transform.inverse().transform_point3(pp + Vec3::Y * CHEST67);
    if mirror { t.x = -t.x; }
    let apply = |out: &mut Vec<(Quat, Vec3)>, bone: usize, r: Quat| {
        let gl = sr_anim::sr2_pose::global_from_local(rig, out);
        let Some(par) = rig.bones.get(bone).and_then(|b| b.parent) else { return };
        let (_, pr, _) = gl[par].to_scale_rotation_translation();
        let q = (pr.inverse() * r * pr * out[bone].0).normalize();
        if q.is_finite() { out[bone].0 = q; }
    };
    let clampq = |r: Quat, max: f32| { let (ax, a) = r.to_axis_angle(); let a = if a > std::f32::consts::PI { a - std::f32::consts::TAU } else { a }; if !a.is_finite() || ax.length_squared() < 0.5 { Quat::IDENTITY } else { Quat::from_axis_angle(ax, a.clamp(-max.to_radians(), max.to_radians())) } };
    let stored = with(|w| w.cops.get(name).and_then(|k| k.aim86c));
    let (mut e0, mut e1) = (-1.0f32, -1.0f32);
    let new = if firing && stored.is_some() { stored.unwrap() } else {
        // measure on a scratch copy: spine takes half of the first arc, the chest finishes (3 passes)
        let mut tmp = out.clone();
        let (mut rs, mut rc) = (Quat::IDENTITY, Quat::IDENTITY);
        for pass in 0..4 {
            let gl = sr_anim::sr2_pose::global_from_local(rig, &tmp);
            let Some(h) = crate::sr2_gun70::hand_pal71(name, rig, &gl, false, item) else { break };
            let mz = h.transform_point3(Vec3::ZERO);
            let cur = h.transform_vector3(Vec3::Z).normalize_or_zero();
            let want = (t - mz).normalize_or_zero();
            if cur == Vec3::ZERO || want == Vec3::ZERO { break; }
            let err = cur.angle_between(want).to_degrees();
            if pass == 0 { e0 = err; }
            e1 = err;
            if err < 0.5 || pass == 3 { break; }
            let arc = Quat::from_rotation_arc(cur, want);
            if pass == 0 {
                let r = clampq(Quat::IDENTITY.slerp(arc, 0.5), AIM86C_SP);
                rs = r; apply(&mut tmp, sp, r);
            } else {
                let r = clampq(arc * rc, AIM86C_CH);
                let inc = r * rc.inverse();
                rc = r; apply(&mut tmp, ch, inc);
            }
        }
        match stored { Some((s0, c0)) => { let a = 1. - (-14. * dt).exp(); (s0.slerp(rs, a), c0.slerp(rc, a)) } None => (rs, rc) }
    };
    with(|w| if let Some(k) = w.cops.get_mut(name) { k.aim86c = Some(new); });
    let wgt = aim_w.clamp(0., 1.);
    apply(&mut out, sp, Quat::IDENTITY.slerp(new.0, wgt));
    apply(&mut out, ch, Quat::IDENTITY.slerp(new.1, wgt));
    if e0 >= 0. { log86c(name, e0, e1); }
    out
}

fn log86c(name: &str, before: f32, after: f32) {
    thread_local! { static T: RefCell<HashMap<String, std::time::Instant>> = RefCell::new(HashMap::new()); }
    let due = T.with(|m| { let mut m = m.borrow_mut(); let now = std::time::Instant::now(); match m.get(name) { Some(x) if now.duration_since(*x).as_secs_f32() < 5.0 => false, _ => { m.insert(name.to_string(), now); true } } });
    if due { log::info!("npc86c aim: {name} barrel {before:.1} deg -> {after:.1} deg (clip pose -> measured)"); }
}

thread_local! { static TEX86C: RefCell<Option<(Option<String>, Option<String>, Option<String>)>> = const { RefCell::new(None) }; }
/// npc86c: bitmaps named inside a retail effect file (effect_pc + g_effect_pc), as sr2_gun70::effect_bitmaps76.
fn effect_bitmaps86c(stem: &str) -> Vec<String> {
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

/// npc86c: stand / crouch pose for a standing gun cop (None = keep the npc67 gml1 stand path). Uses the crouch weight cw86 (pose67 side).
fn stand86(d: &Loaded, k: &Cop, _name: &str, cml: bool, pos: Vec3, rig: &sr_anim::Rig) -> Option<Vec<(Quat, Vec3)>> {
    let sg = k.gun == Gun::Shotgun;
    // 10845 LOOKED: the CML1 stand clips hold the pistol raised up by the head (cml1_ps_rd = 'ready, muzzle up'; the retail aim blend that
    // lowers it is not decoded) -> standing cops keep the GML1 stand / fire / reload set; CML1 only for the crouch below
    let (rd, fire, rl) = if sg { ("gml1_ak_rd", "gml1_sg_rd_fire", "gml1_sg_rd_rload") } else { ("gml1_ps_rd", "gml1_ps_rd_fire", "gml1_ps_rd_rload") };
    let (crd, cfire, crl) = match (cml, sg) {
        (true, false) => ("cml1_ps_cr", "cml1_ps_cr_fire", "cml1_ps_cr_rload"),
        (true, true) => ("cml1_ak_cr", "cml1_sg_cr_fire", "cml1_sg_cr_rload"),
        (false, false) => ("gml1_ps_cr", "gml1_ps_cr_fire", "cml1_ps_cr_rload"),
        (false, true) => ("gml1_ak_cr", "gml1_ak_cr_fire", "gml1_ak_cr_rload"),
    };
    let pick = |rd: &str, fire: &str, rl: &str| -> Option<Vec<(Quat, Vec3)>> {
        let base = d.clips.get(rd)?;
        let (c, t) = if k.reload > 0. && let Some(c) = d.clips.get(rl) { let dur = c.duration().max(1e-3); (c, (dur - k.reload.min(dur)).clamp(0., dur * 0.999)) }
            else if let Some(c) = d.clips.get(fire).filter(|c| k.fire_t < c.duration()) { (c, k.fire_t.min(c.duration() * 0.999)) }
            else { (base, k.anim_t % base.duration().max(1e-3)) };
        Some(c.sample_local_trs(rig, t))
    };
    let _ = pos;
    if k.cw86 <= 0.01 { return None; }
    let crouch = pick(crd, cfire, crl)?;
    let stand = pick(rd, fire, rl)?;
    Some(if k.cw86 >= 0.99 { crouch } else { sr_anim::sr2_pose::blend_local(&stand, &crouch, k.cw86) })
}
