// SPDX-License-Identifier: Apache-2.0
//! Mission NPCs: the `.cts` humans of the groups a mission script creates,
//! drawn with the shared character code, walking to script navpoints
//! (`move_to`), attacking the player (`attack`, `+AttackPlayerOnSight`) and
//! shootable through combat.rs (they are handed to it as extra targets, so
//! hit points, cash drops and gang notoriety come from the same tables as
//! for ambient peds).
//!
//! AI (ours, guessed numbers): an NPC that attacks on sight notices the
//! player within [`SIGHT`] m with a clear line of sight, when shot, or when
//! the player fires within [`HEAR`] m. Attacking NPCs face the player, close
//! in to [`ENGAGE`] m (not beyond their leash from the spawn point) and fire
//! a pistol every 0.8-1.6 s when the line of sight is clear; a hit takes
//! [`DAMAGE`] hp (player 1000 hp). Movement follows the ground under the NPC
//! (collision ray) and ignores walls.

use crate::entities::{Anim, GpuChar, LoadedChar, advance_global, load_char, palette_of, upload_char};
use crate::peds::PedView;
use crate::player::Player;
use glam::{Mat4, Quat, Vec3};
use sr_character::Locomotion;
use sr_render::{EntityInstance, GpuModel, Renderer};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
pub(crate) mod car128; /* follow129: pub(crate) for SEATS129 */ // follow128 CAR128 (#62): party members get in / ride visible / get out of the player's car
pub(crate) mod homie188; // homie188: the party can be shot, goes down, is revived, fights back
pub(crate) use car128::{In128, car128_on};

/// Sight / hearing / engagement distances (metres).
pub const SIGHT: f32 = 28.0;
pub const HEAR: f32 = 40.0;
pub const ENGAGE: f32 = 12.0;
/// Farthest shot (metres).
pub const RANGE: f32 = 45.0;
/// Damage per NPC pistol hit (player has 1000 hp; guess).
pub const DAMAGE: f32 = 30.0;
const WALK: f32 = 1.4;
const RUN: f32 = 3.4;
/// mission21: a follower stands still within this distance of the player (m, GUESSED).
const FOLLOW_NEAR: f32 = 2.5;
/// mission21: a follower runs beyond this distance (m, GUESSED).
const FOLLOW_RUN: f32 = 6.0;
/// mission21: a follower left this far behind is put back behind the player (m, GUESSED).
const FOLLOW_TELEPORT: f32 = 60.0;
/// play16: unarmed (fists) mission fighters, tss01: close-in distance, reach
/// and damage per landed punch (player 1000 hp; GUESSED until melee16 has the
/// retail unarmed table values).
pub const MELEE_ENGAGE: f32 = 1.0;
pub const MELEE_REACH: f32 = 1.7;
pub const MELEE_DAMAGE: f32 = 25.0;
/// Released NPCs farther than this from the player are removed.
const RELEASE_DESPAWN: f32 = 150.0;
/// Bodies stay this long.
const DEAD_SECONDS: f32 = 30.0;
/// Ids above this are mission NPCs (ambient peds count up from 1).
pub const ID_BASE: u64 = 1 << 48;

enum Msg {
    Death(sr_anim::Anim),
    /// play17: retail GML1 unarmed clips for fist fighters.
    Melee(Box<FightClips>),
    Char(String, Box<LoadedChar>),
    Failed(String),
}

/// play17: one retail unarmed attack (melee.xtbl move + its GML1 clip).
#[derive(Clone)]
struct FightMove {
    name: String,
    anim: sr_anim::Anim,
    /// Seconds into the clip where the fist lands (GML1 `impact start`).
    impact: f32,
    player_damage: f32,
    knockdown: bool,
}

/// play17: the clips mission fist fighters play (loaded on the worker).
#[derive(Clone, Default)]
pub struct FightClips {
    moves: Vec<FightMove>,
    flinch: Vec<sr_anim::Anim>,
    flinch_back: Vec<sr_anim::Anim>,
    /// Second punch of a retail combo for each opener index (punch1r -> punch2r, punch1l -> punch2l).
    combo: Vec<Option<usize>>,
    /// police40: retail enter-vehicle clips (GML1_Vehicles open_out / getin_med, driver + passenger side).
    enter40: Vec<(String, sr_anim::Anim)>,
    /// kd114: retail GML1 get-up clips (back, front) for thrown actors.
    getup114: Vec<(bool, sr_anim::Anim)>,
    /// mission126 #137 WHIPKD126: retail GML1 fall-backwards clip (gml1_fl_bk) played before a gun-melee knockdown lies + gets up.
    fall126: Option<sr_anim::Anim>,
    /// gunai123 (#113): retail pistol stance / fire / strafe / flinch clips for armed gunmen.
    pub gun123: crate::mission::gunai123::GunClips,
    /// follow128 CAR128 (#62): retail GML1_Vehicles door / seat clips for party members (car128::CLIPS128).
    car128: Vec<(String, sr_anim::Anim)>,
}

/// play17: the action a fighter is playing over its locomotion.
#[derive(Clone)]
struct Act {
    anim: sr_anim::Anim,
    t: f32,
    /// Some(impact s, damage, knockdown) for attacks, until the impact frame passed.
    strike: Option<(f32, f32, bool)>,
    hit: bool,
}

/// play17: chance a thug punch that reaches the player connects (GUESSED;
/// retail has block / dodge - Codex cxu_play17_thug_melee_review).
pub const MELEE_HIT_CHANCE: f32 = 0.6;
/// play17: retail ai_rank_attribs.xtbl rank 0 (Thug) Combo_chance.
pub const COMBO_CHANCE: f32 = 0.2;

#[derive(Clone)]
pub struct Actor {
    pub name: String,
    pub preset: String,
    pub group: String,
    pub id: u64,
    pub pos: Vec3,
    pub yaw: f32,
    pub home: Vec3,
    pub leash: Option<f32>,
    pub attack_on_sight: bool,
    pub alive: bool,
    pub dead_t: f32,
    pub released: bool,
    pub aware: bool,
    /// mission36: an ally the script protects (vk05 Tanya: set_dont_attack_me_on_sight_flag / icon_green):
    /// never turns on the player when a friend nearby is shot or when hit herself.
    pub friendly36: bool,
    /// gang124 ALLY124: team Playas mission NPC (shoots the player's attackers)
    pub ally124: bool,
    goal: Option<(Vec3, f32)>,
    speed: f32,
    cooldown: f32,
    anim: Anim,
    palette: Vec<Mat4>,
    /// World transform of the pistol in the right hand (None = dead / not posed).
    gun: Option<Mat4>,
    /// play16: seconds since this fighter's last punch (anim hook).
    pub punch_t: f32,
    /// play17: punch / flinch clip playing now.
    act: Option<Act>,
    /// play17: queued second punch (index into the fight moves).
    combo: Option<usize>,
    /// mission21: in the player's party (retail party_add): follows the player, rides along.
    pub follow: bool,
    /// mission21: riding in the player's vehicle (hidden, kept at the player).
    pub in_car: bool,
    /// police40: clip queued after the current action (open door -> get in).
    next40: Option<sr_anim::Anim>,
    /// mission40: seated in a mission vehicle by the script (vehicle_enter / character_add_vehicle, seats35): the
    /// vehicle's live position, set every frame by Mission. The actor rides hidden at the car (like a party member).
    pub seat40: Option<Vec3>,
    /// kd114: last human-shield pose while held (world pelvis, world head - pelvis, chest-normal y in rig space).
    hs114: Option<(Vec3, Vec3, f32)>,
    /// kd114: thrown -> resolve the lying pose next pose pass.
    kd_pending114: bool,
    /// kd114: seconds left lying on the ground (> 0 = down, holding the get-up clip's first frame).
    kd114: f32,
    /// kd114: the get-up clip chosen (back / front by the landing pose); `getup114` = it is playing now.
    kd_clip114: Option<sr_anim::Anim>,
    getup114: bool,
    /// gunai123 (#113): gunfight state.
    pub g123: crate::mission::gunai123::G123,
    pub b175: crate::gang175::Brain175, // gang175 GANGMIS175
    /// DEATHRAG123 (#113): death ragdoll state.
    pub rag123: crate::mission::gunai123::Rag123,
    /// homie188: downed / target state.
    pub h188: homie188::Mind,
}

/// Inventory slot of the weapon model mission NPCs hold (the pistol, GUESSED:
/// lc01's gangsters carry pistols; their real loadout is in the char tables).
pub const NPC_GUN_SLOT: usize = 0;
/// mission52: retail gameplay_constants.xtbl <vehicle_small_arms_resistance>0.5 (pistol/SMG fire on the player's vehicle).
pub const SMALL_ARMS_RESIST52: f32 = 0.5;

pub struct Actors {
    tx: Option<Sender<String>>,
    rx: Option<Receiver<Msg>>,
    chars: HashMap<String, GpuChar>,
    requested: HashMap<String, bool>,
    death: Option<sr_anim::Anim>,
    fight: FightClips, // play17
    pub list: Vec<Actor>,
    next_id: u64,
    seed: u64,
    /// Shots fired at the player this frame (for logs / tests).
    pub shots: u32,
    pub hits: u32,
    pub car_hits37: u32, // police37: of `hits`, bullets that hit the player's car
    /// play16: fighters use fists (tss01 strips everyone's weapons), no pistol.
    pub unarmed: bool,
    /// play16: punches thrown / landed on the player (logs, tests).
    pub punches: u32,
    pub punch_hits: u32,
    /// play16: a mission cutscene / fade owns the scene: nobody attacks.
    pub hold: bool,
    /// loot125 (#133 DROP125): NPC id -> retail cts `+Item` (lower case); queued body drops (weapon, feet, seed) for combat.
    pub items125: HashMap<u64, String>,
    drops125: Vec<(String, Vec3, u64)>,
    /// loot125 (#129 ALLY125): retail attack(npc, other_npc) orders (attacker id -> target id), Saints allies (TS_ char type
    /// without AttackPlayerOnSight); invuln125 = character_hide'd actor ids (mission/mod.rs fills it each frame; name kept).
    pub npcfight125: HashMap<u64, u64>,
    pub saints125: std::collections::HashSet<u64>,
    /// vk154 CIV154 (#285): civilian mission NPCs: no weapon, never hostile (until the script arms them).
    pub civ154: std::collections::HashSet<u64>,
    pub invuln125: std::collections::HashSet<u64>,
    /// mission126 #141 ALLY126: Saints running at their rival target (their a.goal is ours, cleared when they fire / lose it).
    pub seek126: std::collections::HashSet<u64>,
    /// mission126 #137 WHIPKD126: actors playing the fall clip after a pistol whip (id -> clip time).
    fall126: HashMap<u64, f32>,
    /// mis178 NPCGUN178: weapon table -> arms, and the arm of each armed mission NPC.
    arms178: crate::mission::npcgun178::Arms,
    pub arm178: HashMap<u64, std::sync::Arc<crate::mission::npcgun178::Arm>>,
    burst178: HashMap<u64, u32>,
}

fn key(s: &str) -> String {
    // fix168b VARIANT168: `type#Variant@seed` presets keep their variant (the plain '#' cut made both vk01 hos share the
    // first-loaded body: 'White Ho' drawn + portrait for the Hispanic Ho too). Seeded presets are distinct looks anyway.
    static V168: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if s.contains('#') && s.contains('@') && *V168.get_or_init(|| std::env::var("STILWATER_VARIANT168").map_or(true, |v| v.trim() != "0")) { return s.trim().to_ascii_lowercase(); }
    s.split('#').next().unwrap_or("").trim().to_ascii_lowercase()
}

impl Actors {
    /// `packs_dir`: packfiles folder (None: logic only, nothing is drawn).
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        let (mut tx_out, mut rx_out) = (None, None);
        if let Some(dir) = packs_dir {
            let (tx, rx_req) = channel::<String>();
            let (tx_msg, rx) = channel::<Msg>();
            let ok = std::thread::Builder::new()
                .name("mission-npcs".into())
                .spawn(move || loader(dir, rx_req, tx_msg))
                .is_ok();
            if ok {
                tx_out = Some(tx);
                rx_out = Some(rx);
            }
        }
        Self {
            tx: tx_out,
            rx: rx_out,
            chars: HashMap::new(),
            requested: HashMap::new(),
            death: None,
            fight: FightClips::default(), // play17
            list: Vec::new(),
            next_id: ID_BASE,
            seed: 0x1C01_5EED,
            shots: 0,
            hits: 0,
            car_hits37: 0, // police37
            unarmed: false,
            punches: 0,
            punch_hits: 0,
            hold: false,
            items125: HashMap::new(), drops125: Vec::new(), arms178: Default::default(), arm178: HashMap::new(), burst178: HashMap::new(), npcfight125: HashMap::new(), saints125: Default::default(), civ154: Default::default(), invuln125: Default::default(), seek126: Default::default(), fall126: HashMap::new(), // loot125 + mission126
        }
    }

    /// adopt7: another id range (police cops use their own `Actors`).
    pub fn with_id_base(mut self, base: u64) -> Self {
        self.next_id = base;
        self
    }

    fn rand(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.seed = x;
        (x >> 40) as f32 / (1u64 << 24) as f32
    }

    /// Add an NPC (logical at once; drawn when its preset is loaded).
    #[allow(clippy::too_many_arguments)]
    /// coord34: start loading a preset without spawning anyone (police drivers).
    pub fn preload(&mut self, preset: &str) {
        let k = key(preset);
        if !self.requested.contains_key(&k) {
            self.requested.insert(k, false);
            if let Some(tx) = &self.tx { let _ = tx.send(preset.to_owned()); }
        }
    }
    /// coord34: the uploaded body of a preset (None while loading).
    pub fn gpu_char(&self, preset: &str) -> Option<&GpuChar> { self.chars.get(&key(preset)) }

    pub fn spawn(&mut self, name: &str, preset: &str, group: &str, pos: Vec3, yaw: f32, leash: Option<f32>, attack_on_sight: bool) {
        self.list.retain(|a| !a.name.eq_ignore_ascii_case(name));
        let k = key(preset);
        if !self.requested.contains_key(&k) {
            self.requested.insert(k.clone(), false);
            if let Some(tx) = &self.tx {
                let _ = tx.send(preset.to_owned());
            }
        }
        self.next_id += 1;
        log::info!("follow126: spawn {name} ({preset}) at ({:.2},{:.2},{:.2})", pos.x, pos.y, pos.z); /* follow126: where mission NPCs start */
        fresh122_mark(self.next_id); // cine122 #95
        // follow125 SAINTS125 (#123): a new mission NPC of a body that a finished mission released to the world (tss01_troy -> tss01a_troy)
        // replaces the old one (was: two Troys / Juliuses in the church yard); idle clips start at a random phase (was: everybody
        // spawned at t 0 = the same pose).
        if saints125_on() {
            let n0 = self.list.len();
            self.list.retain(|a| !(a.released && a.alive && a.seat40.is_none() && a.preset.eq_ignore_ascii_case(preset)));
            if self.list.len() < n0 { log::info!("saints125: {name} ({preset}) replaces {} released NPC(s) of the same body", n0 - self.list.len()); }
        }
        let phase125 = if saints125_on() { self.rand() * 7.0 } else { 0.0 };
        self.list.push(Actor {
            name: name.to_owned(),
            preset: preset.to_owned(),
            group: group.to_ascii_lowercase(),
            id: self.next_id,
            pos,
            yaw,
            home: pos,
            leash,
            attack_on_sight,
            alive: true,
            dead_t: 0.0,
            released: false,
            aware: false,
            friendly36: false, // mission36
            ally124: false, // gang124
            goal: None,
            speed: 0.0,
            cooldown: 1.0,
            anim: Anim::new(Locomotion::Idle, phase125), // follow125 SAINTS125: random idle phase
            palette: Vec::new(),
            gun: None,
            punch_t: 10.0,
            act: None, // play17
            combo: None,
            follow: false, // mission21
            in_car: false,
            next40: None, // police40
            seat40: None, // mission40
            hs114: None, kd_pending114: false, kd114: 0.0, kd_clip114: None, getup114: false, // kd114
            g123: Default::default(), // gunai123
            b175: Default::default(), // gang175
            rag123: Default::default(), // deathrag123
            h188: Default::default(), // homie188
        });
    }

    /// mission21: party_add / party_dismiss.
    pub fn set_follow(&mut self, name: &str, on: bool) {
        if let Some(a) = self.find_mut(name) {
            a.follow = on;
            a.aware = false;
            a.goal = None;
            if !on {
                a.in_car = false;
            }
            log::info!("mission21: {name} {} the party", if on { "joins" } else { "leaves" });
        }
    }

    pub fn find_mut(&mut self, name: &str) -> Option<&mut Actor> {
        self.list.iter_mut().find(|a| a.name.eq_ignore_ascii_case(name))
    }

    pub fn remove_group(&mut self, group: &str) {
        let g = group.to_ascii_lowercase();
        let n = self.list.len();
        self.list.retain(|a| a.group != g);
        if n != self.list.len() { log::info!("ally131: destroy group {group}: {} actors removed", n - self.list.len()); } // ally131 QA (#123)
    }

    pub fn release_group(&mut self, group: &str) {
        let g = group.to_ascii_lowercase();
        for a in self.list.iter_mut().filter(|a| a.group == g) {
            a.released = true;
        }
    }

    pub fn clear(&mut self) {
        self.list.clear();
    }

    pub fn move_to(&mut self, name: &str, target: Vec3, speed: f32) {
        if let Some(a) = self.find_mut(name) {
            log::info!("follow126: move_to {name} from ({:.2},{:.2},{:.2}) to ({:.2},{:.2},{:.2}) speed {speed:.1}", a.pos.x, a.pos.y, a.pos.z, target.x, target.y, target.z);
            a.goal = Some((target, if speed > 1.5 { RUN } else { WALK * speed.clamp(0.5, 1.5) }));
            goal_reset126(a.id); // follow126 MOVE126: new goal, new stuck clock
        }
    }

    /// police40: play the retail enter-vehicle clips (`<prefix>_open_out` then `<prefix>_getin_med`,
    /// prefix gml1_dr / gml1_pa) in place; stops walking. Returns (open, getin) lengths, None if not loaded.
    pub fn enter40(&mut self, name: &str, prefix: &str) -> Option<(f32, f32)> {
        let find = |c: &str| self.fight.enter40.iter().find(|(n, _)| n == c).map(|(_, a)| a.clone());
        let (open, getin) = (find(&format!("{prefix}_open_out"))?, find(&format!("{prefix}_getin_med"))?);
        let lens = (open.duration(), getin.duration());
        let a = self.find_mut(name)?;
        a.goal = None;
        a.speed = 0.0;
        a.combo = None;
        a.act = Some(Act { anim: open, t: 0.0, strike: None, hit: false });
        a.next40 = Some(getin);
        Some(lens)
    }

    /// act178: one of the `enter40` clips in place, facing `yaw`; its length (0 = not loaded).
    pub fn clip178(&mut self, name: &str, clip: &str, yaw: f32) -> f32 {
        let Some(c) = self.fight.enter40.iter().find(|(n, _)| n == clip).map(|(_, a)| a.clone()) else { return 0.0 };
        let len = c.duration();
        let Some(a) = self.find_mut(name) else { return 0.0 };
        a.goal = None;
        a.speed = 0.0;
        a.yaw = yaw;
        a.act = Some(Act { anim: c, t: 0.0, strike: None, hit: false });
        len
    }

    /// police40: still playing an action clip (or one is queued).
    pub fn acting40(&self, name: &str) -> bool {
        self.list.iter().any(|a| a.name == name && (a.act.is_some() || a.next40.is_some()))
    }

    /// vk154 CIV154: the script arms a civilian / orders him to attack -> an ordinary mission NPC again.
    pub fn arm154(&mut self, name: &str, why: &str) {
        let Some(id) = self.find_mut(name).map(|a| a.id) else { return };
        if self.civ154.remove(&id) { log::info!("civ154: {name} armed ({why})"); }
    }

    pub fn attack(&mut self, name: &str) {
        if let Some(a) = self.find_mut(name) {
            a.aware = true;
        }
    }

    /// play16: everyone stops attacking (tss01 lose path: the beating is over).
    pub fn calm_all(&mut self) {
        for a in &mut self.list {
            a.aware = false;
            a.attack_on_sight = false;
        }
    }

    /// tss139 HIDE139 (#195): a character_hide'd tss01_fighters member (invuln125 = hidden ids) is not drawn / hit.
    pub(crate) fn hid139(&self, a: &Actor) -> bool { crate::tss139::hide139_on() && a.group == "tss01_fighters" && self.invuln125.contains(&a.id) }

    /// Living NPCs as combat targets.
    pub fn targets(&self) -> Vec<PedView> {
        self.list
            .iter()
            .filter(|a| a.alive && (!a.in_car || car128::seated158(a.id).is_some())) // mission21 // car131b KILL158: + script-seated NPCs (visible in the seat)
            .filter(|a| !self.hid139(a)) // tss139 HIDE139 (#195): hidden tss01 actors are not hittable
            .map(|a| PedView { id: a.id, feet: if a.in_car { car128::seated158(a.id).map_or(a.pos, |p| p - Vec3::Y * car128::SEAT_DROP158) } else { a.pos }, alive: true, preset: a.preset.clone() })
            .collect()
    }

    /// play138 #183 QA: knockdown state of actor `id`: 0 standing, 1 falling (fall126 / pending), 2 lying (kd114), 3 getting up.
    pub fn down138(&self, id: u64) -> u8 {
        self.list.iter().find(|a| a.id == id).map_or(0, |a| if a.getup114 { 3 } else if a.kd114 > 0.0 { 2 } else if a.kd_pending114 || self.fall126.contains_key(&a.id) { 1 } else { 0 })
    }
    /// combat.rs reported damage: `killed` or just hit.
    pub fn on_hit(&mut self, id: u64, killed: bool, from: Vec3) {
        let Some(i) = self.list.iter().position(|a| a.id == id && a.alive) else { return };
        let pos = self.list[i].pos;
        if killed {
            let a = &mut self.list[i];
            a.alive = false;
            a.dead_t = 0.0;
            a.rag123.hit_dir = Vec3::new(a.pos.x - from.x, 0.0, a.pos.z - from.z).normalize_or_zero(); // deathrag123
            a.goal = None;
            if crate::corpse188::on() { a.kd_pending114 = false; a.kd114 = 0.0; a.getup114 = false; a.kd_clip114 = None; self.fall126.remove(&id); }
            let to = from - a.pos;
            if to.x.abs() + to.z.abs() > 1e-3 {
                a.yaw = to.x.atan2(to.z);
            }
            log::info!("mission: {} killed", a.name);
            // loot125 (#133 DROP125): retail armed NPCs leave their weapon at the body (cts +Item; armed NPC without one = the
            // pistol they are drawn with, MODEL_WEAPONS glock, GUESSED). Party members (Troy etc.) drop nothing.
            if drop125_on() && !self.civ154.contains(&a.id) && !a.follow && !(a.in_car && car128::kill158_on()) { /* car131b KILL158: killed in a car seat -> no weapon pickup (+ its glow) inside the cabin, GUESSED */
                let w = self.items125.get(&a.id).cloned().or_else(|| self.arm178.get(&a.id).map(|x| x.name.clone())).or_else(|| (!self.unarmed).then(|| crate::combat::MODEL_WEAPONS[NPC_GUN_SLOT].0.to_owned()));
                if let Some(w) = w { self.drops125.push((w, a.pos, a.id)); }
            }
        } else {
            if self.unarmed && crate::beat140::on() { // play140 #199 BEAT140: retail rank 0 Hit_to_attack_time 0.7-1.2 s after the player's hit
                let r = self.rand();
                let a = &mut self.list[i];
                a.cooldown = a.cooldown.max(crate::beat140::hit_to_attack(r));
                a.combo = None;
            }
            if !self.list[i].follow && !self.list[i].friendly36 && !self.list[i].ally124 { crate::ped_audio::actor_hit128(id); } // gang128 BARK128 (#79)
            self.list[i].aware = !self.list[i].follow && !self.list[i].friendly36 && !self.list[i].ally124 && !self.civ154.contains(&id) /* vk154 */; // gang124: + team Playas allies // mission21 / mission36: party member or protected ally never turns on the player
            // play17: retail GML1 'flinch melee front/back high/low' by hit side
            // (interrupts a punch: no damage from it).
            // gunai123 (#113): armed gunmen flinch with the retail pistol clip by hit side (was the fists flinch)
            let lying138 = { let a = &self.list[i]; crate::combat::prone138_on() && (a.kd_pending114 || a.kd114 > 0.0 || a.getup114 || self.fall126.contains_key(&a.id)) }; // play138 PRONE138: a lying / falling / getting-up actor plays no standing flinch (kept the get-up / fall pose)
            if lying138 { log::info!("prone138: {} hit while down -> no flinch", self.list[i].name); } else {
            let gfl = if !self.unarmed && !self.civ154.contains(&id) && crate::mission::gunai123::on() { let a = &self.list[i]; crate::mission::gunai123::flinch(self.fight.gun123.for178(self.arm178.get(&id).map_or(0, |x| x.kind)) /* mis178 */, a.pos, a.yaw, from) } else { None };
            let h178 = if gfl.is_none() { let a = &self.list[i]; crate::hit178::actor_flinch(id, a.pos, a.yaw, from) } else { crate::hit178::take(id); crate::hit178::mark_actor(id); None }; // fix178 HIT178: retail pick
            if let Some(fl) = gfl.or(h178) { self.list[i].act = Some(Act { anim: fl, t: 0.0, strike: None, hit: false }); } else {
            let a = &self.list[i];
            let to = Vec3::new(from.x - a.pos.x, 0.0, from.z - a.pos.z).normalize_or_zero();
            let front = to.dot(Vec3::new(a.yaw.sin(), 0.0, a.yaw.cos())) >= 0.0;
            let set = if front { &self.fight.flinch } else { &self.fight.flinch_back };
            let set = if set.is_empty() { &self.fight.flinch } else { set };
            if !set.is_empty() {
                let k = (id as usize).wrapping_add(self.punches as usize) % set.len();
                self.list[i].act = Some(Act { anim: set[k].clone(), t: 0.0, strike: None, hit: false });
            }
            }
            } // play138 lying138
        }
        // play17: a fist fight (tss01) is one-on-one waves inside a ring of
        // spectators: only the one who was hit joins in (retail tss01_stop_exploit).
        if self.unarmed {
            return;
        }
        // Friends nearby notice.
        let civ154 = &self.civ154; // vk154 (#285): civilians never turn on the player
        for a in self.list.iter_mut().filter(|a| a.alive && !a.follow && !a.friendly36 && !a.ally124 && !civ154.contains(&a.id) && (a.pos - pos).length() < 30.0) { // gang124: allies never turn on the player // mission36: not allies
            a.aware = true;
        }
    }

    fn receive(&mut self, renderer: &mut Renderer) {
        let Some(rx) = &self.rx else { return };
        while let Ok(m) = rx.try_recv() {
            match m {
                Msg::Death(d) => self.death = Some(d),
                Msg::Melee(f) => {
                    log::info!("play17: fighter clips: {} attacks, {} flinches", f.moves.len(), f.flinch.len());
                    self.fight = *f;
                }
                Msg::Char(preset, c) => {
                    if let Some(g) = upload_char(renderer, *c) {
                        log::info!("mission: npc preset {preset} ready");
                        self.chars.insert(key(&preset), g);
                    }
                    self.requested.insert(key(&preset), true);
                }
                Msg::Failed(preset) => {
                    self.requested.insert(key(&preset), true);
                }
            }
        }
    }

    /// Presets still loading.
    pub fn loading(&self) -> bool {
        self.requested.values().any(|done| !done)
    }

    /// One frame: AI, movement, shooting at the player, animation.
    /// `player_fired`: the player shot this frame.
    pub fn update(&mut self, dt: f32, player: &Player, player_fired: bool, combat: &mut crate::combat::Combat, renderer: Option<&mut Renderer>) {
        if let Some(r) = renderer {
            self.receive(r);
        }
        let ppos = player.position();
        if crate::ped_audio::bark128_on() { let v: Vec<(u64, String, Vec3, bool, bool)> = self.list.iter().filter(|a| !a.follow && !a.friendly36 && !a.ally124 && !a.in_car).map(|a| (a.id, a.preset.clone(), a.pos, a.alive, a.aware)).collect(); crate::ped_audio::reloading178(self.list.iter().filter(|a| a.alive && a.g123.reload > 0.0).map(|a| a.id)); /* gang178 */ crate::ped_audio::actors_frame128(dt, ppos, &v); } // gang128 BARK128 (#79)
        if crate::ped_audio::comp168_on() { // fix168b COMP168: companions say the missions' override lines (congratulate / alert)
            let host: Vec<(u64, Vec3, bool)> = self.list.iter().filter(|a| !(a.follow || a.friendly36 || a.ally124) && (a.aware || a.attack_on_sight)).map(|a| (a.id, a.pos, a.alive)).collect();
            crate::ped_audio::hostiles168(&host); // mission + police Actors both report their hostiles' deaths
            let comps: Vec<(u64, String, String, Vec3, bool, bool)> = self.list.iter().filter(|a| (a.follow || a.friendly36 || a.ally124) && a.alive).map(|a| (a.id, a.name.clone(), a.preset.clone(), if a.in_car { ppos } else { a.pos }, a.g123.engaged && !a.in_car, a.h188.hurt)).collect();
            for a in self.list.iter_mut() { a.h188.hurt = false; }
            if !comps.is_empty() { crate::ped_audio::companions168(dt, ppos, player_fired, !self.hold, &comps); }
        }
        for (w, p, seed) in std::mem::take(&mut self.drops125) { combat.drop_weapon125(&w, p, seed); } // loot125 (#133)
        self.whip_kd125(); // loot125 (#131)
        if crate::combat::prone138_on() && let Ok(mut d) = crate::combat::DOWNED138.lock() { d.retain(|id| !self.list.iter().any(|a| a.id == *id)); d.extend(self.list.iter().filter(|a| a.alive && (a.kd_pending114 || a.kd114 > 0.0 || a.getup114 || self.fall126.contains_key(&a.id))).map(|a| a.id)); } // play138 PRONE138 (#183): this instance's ids only (mission + police Actors both publish)
        let walking = player.active && !player.in_vehicle();
        let target_ok = player.active && !combat.ctl.health.health.is_dead() && !self.hold; // play16: hold
        crate::los188::set_crouched(player.crouched()); // los188
        self.tick188(dt, combat); // homie188
        let party188 = self.party188();
        let mut marks188: std::collections::HashSet<u64> = Default::default();
        let pchest = ppos + Vec3::Y * if crate::los188::on() { crate::los188::heights(player.crouched() && !player.in_vehicle())[0] } else { 1.3 };
        for (id, killed, from) in crate::grab36::take_actor_hits113(|id| self.list.iter().any(|a| a.id == id)) { self.on_hit(id, killed, from); } // grab113: thrown / executed / shot as a shield
        for id in crate::grab36::take_actor_kd114(|id| self.list.iter().any(|a| a.id == id && a.alive)) { // kd114: thrown -> knockdown + get-up
            if let Some(a) = self.list.iter_mut().find(|a| a.id == id) { a.kd_pending114 = !self.fight.getup114.is_empty(); a.act = None; a.combo = None; }
        }
        let phys = player.physics();
        if follow125_on() { crate::sr2_nav65::frame125(); } // follow125: path plan budget frame
        if follow115_on() && walking && player.on_ground() { trail_push115(ppos); } // follow115: the player's footpath (followers path around walls on it)
        let mut shots: Vec<(Vec3, Vec3, bool, u64)> = Vec::new(); // mis178: + shooter
        let mut punches: Vec<(Vec3, bool, f32, bool)> = Vec::new(); // play16 (+play17 damage, knockdown)
        let fight_moves = std::mem::take(&mut self.fight.moves); // play17 (put back below)
        let fight_combo = std::mem::take(&mut self.fight.combo);
        let unarmed = self.unarmed;
        let c152 = unarmed && crate::chase152::on(); // npc152 CHASE152 (#278)
        let pv152 = crate::chase152::pvel(1, ppos, dt);
        let gun_clips = std::mem::take(&mut self.fight.gun123); // gunai123 (put back below)
        let gun123 = !unarmed && crate::mission::gunai123::on() && gun_clips.ready();
        // play140 #199 BEAT140: NPCs in a fist fight with the player now (retail Melee_attack_speeds Num_attackers)
        let melee_n140 = if unarmed && crate::beat140::on() { self.list.iter().filter(|a| a.alive && a.aware && !a.follow && !a.friendly36 && !a.ally124 && !a.in_car && (a.pos - ppos).length() < 4.0).count() } else { 0 };
        // play16: crowd spacing for fist fighters (snapshot of living positions).
        let others: Vec<(u64, Vec3)> =
            if unarmed || gun123 || (crate::police::spread39_on() && self.list.iter().any(|a| a.group == "police")) { self.list.iter().filter(|a| a.alive).map(|a| (a.id, a.pos)).collect() } else { Vec::new() }; // police39: + cops
        // Muzzle of the NPC pistol in weapon-mesh space (from combat's model).
        let gun_muzzle = combat.weapon_model(NPC_GUN_SLOT).map(|(_, m)| m);
        // gang124 ALLY124 / COVER124: the player's attackers (allies shoot them), taken cover spots, ray helper
        let ally124 = gun123 && crate::mission::gunai123::ally124_on();
        let foes124: Vec<(u64, Vec3)> = if ally124 { self.list.iter().filter(|a| a.alive && a.aware && !a.follow && !a.ally124 && !a.friendly36 && !a.in_car).map(|a| (a.id, a.pos)).collect() } else { Vec::new() };
        let mut ally_shots124: Vec<(u64, Vec3, Vec3, bool, u64)> = Vec::new();
        // loot125 #129 ALLY125: NPC-vs-NPC fights (retail attack(npc, npc)); living actors for target lookup
        let ally125 = gun123 && ally125_on();
        let npcf125 = if ally125 { self.npcfight125.clone() } else { HashMap::new() };
        let alive125: Vec<(u64, Vec3)> = if ally125 && !npcf125.is_empty() { self.list.iter().filter(|a| a.alive && !a.in_car).map(|a| (a.id, a.pos)).collect() } else { Vec::new() };
        let mut npc_shooters125: std::collections::HashSet<u64> = Default::default();
        // retail +AttackEnemiesOnSight (VERIFIED tss02_ts1/ts2): Saints allies shoot visible rival gang members (LC_/VK_/WR_ presets), shown ones only
        let saints125 = if ally125 { self.saints125.clone() } else { Default::default() };
        let enemies125: Vec<(u64, Vec3)> = if ally125 && !saints125.is_empty() { self.list.iter().filter(|a| a.alive && !a.in_car && !a.follow && !a.ally124 && !a.friendly36
            && !self.invuln125.contains(&a.id) && { let p = a.preset.to_ascii_lowercase(); p.starts_with("lc_") || p.starts_with("vk_") || p.starts_with("wr_") }).map(|a| (a.id, a.pos)).collect() } else { Vec::new() };
        let cover124 = gun123 && crate::mission::gunai123::cover124_on();
        let taken124: Vec<(u64, Vec3)> = if cover124 { self.list.iter().filter(|a| a.alive).map(|a| (a.id, a.g123.cover.unwrap_or(a.pos))).collect() } else { Vec::new() };
        let rayf124 = |o: Vec3, d: Vec3, m: f32| ray123(phys, o, d, m).map(|h| h.distance);
        if gun123 && crate::mission::npcgun178::on() {
            let new178: Vec<(u64, String)> = self.list.iter().filter(|a| a.alive && a.group != "police" && !self.arm178.contains_key(&a.id) && !self.civ154.contains(&a.id)).map(|a| (a.id, a.preset.clone())).collect();
            for (id, preset) in new178 {
                let item = self.items125.get(&id).cloned().or_else(|| combat.firearm178(&preset, (id.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40) as f32 / 16_777_216.0));
                if let Some(x) = item.and_then(|i| self.arms178.get(&i, &combat.catalog)) { self.arm178.insert(id, x); }
            }
        }
        let muzzles178: HashMap<String, Vec3> = if self.arm178.is_empty() { HashMap::new() } else { self.arm178.values().filter_map(|x| combat.models178().get(&x.name).map(|m| (x.name.clone(), m.1))).collect() };
        let list178: Vec<(String, u64, Vec3)> = if crate::mission::nat178::on() { self.list.iter().filter(|a| a.alive).map(|a| (a.name.clone(), a.id, a.pos)).collect() } else { Vec::new() }; // mis178 force_fire targets
        let n = self.list.len();
        for i in 0..n {
            let r1 = self.rand();
            let r2 = self.rand();
            let a = &mut self.list[i];
            if !a.alive {
                a.dead_t += dt;
                continue;
            }
            if crate::grab36::held_id() == Some(a.id) { a.speed = 0.0; a.goal = None; a.act = None; a.combo = None; continue; } // grab113: held as a human shield (grab36 places + poses it)
            if a.kd_pending114 || a.kd114 > 0.0 || a.getup114 || self.fall126.contains_key(&a.id) || a.h188.down.is_some() /* homie188: lies until revived */ { // kd114: lying (+ mission126 fall126 falling) after a throw, then the retail get-up; no AI meanwhile
                a.speed = 0.0;
                a.goal = None;
                if a.h188.down.is_some() && a.kd114 > 0.0 { a.kd114 = a.kd114.max(0.5); } else if a.kd114 > 0.0 {
                    a.kd114 -= dt.max(0.0);
                    if a.kd114 <= 0.0 && let Some(g) = a.kd_clip114.clone() {
                        a.act = Some(Act { anim: g, t: 0.08, strike: None, hit: false }); // t 0.08 = full weight at once (lying frame)
                        a.getup114 = true;
                        log::info!("kd114: {} gets up", a.name);
                    }
                } else if a.getup114 {
                    let done = a.act.as_mut().map_or(true, |act| { act.t += dt.max(0.0); act.t >= act.anim.duration().max(0.05) });
                    if done { a.act = None; a.getup114 = false; a.kd_clip114 = None; log::info!("kd114: {} up", a.name); }
                }
                continue;
            }
            // mis178 NPCGUN178: his own weapon (cts +Item, else a firearm of his rank)
            let arm178 = self.arm178.get(&a.id).cloned();
            let k178 = arm178.as_ref().map_or(0, |x| x.kind);
            a.g123.mag178 = arm178.as_ref().map_or(0, |x| x.mag);
            let gun_muzzle = arm178.as_ref().and_then(|x| muzzles178.get(&x.name)).copied().or(gun_muzzle);
            // mis178 NAT178: combat_disable'd = no fight at all; force_fire = one shot at the script's point / character; wander_start
            let nf178 = crate::mission::nat178::flags(&a.name);
            if nf178.combat_off && a.aware { a.aware = false; }
            if !unarmed && a.seat40.is_none() && !a.in_car && let Some((at, t178)) = crate::mission::nat178::fire_order(&a.name) {
                use crate::mission::nat178::FireAt;
                let (tid, tp) = match &at { FireAt::Pos(p) => (0, *p - Vec3::Y * 1.2), FireAt::Player => (0, ppos), FireAt::Actor(n) => list178.iter().find(|x| x.0.eq_ignore_ascii_case(n)).map_or((0, ppos), |x| (x.1, x.2)) };
                let n0 = (ally_shots124.len(), shots.len());
                if t178 < 0.45 { a.yaw = (tp.x - a.pos.x).atan2(tp.z - a.pos.z); a.speed = 0.0; a.g123.engaged = true; continue; } // raise the gun first
                a.cooldown = 0.0;
                ally_fire124(a, tid, tp, gun_muzzle, gun_clips.for178(k178), r1, if at == FireAt::Player || tid == 0 { 0.99 } else { r2 }, dt, &mut ally_shots124);
                if at == FireAt::Player && ally_shots124.len() > n0.0 && let Some(s) = ally_shots124.pop() {
                    shots.push((s.1, pchest, target_ok && (nf178.perfect || r2 < 0.35), a.id));
                }
                if (ally_shots124.len(), shots.len()) != n0 { crate::mission::nat178::fired(&a.name); log::info!("nat178: {} fires at {at:?}", a.name); }
                continue;
            }
            if let Some((c, r)) = nf178.wander && !a.aware && !a.follow && a.goal.is_none() && a.seat40.is_none() {
                a.cooldown -= dt;
                if a.cooldown <= 0.0 { // GUESSED: a new spot every 3-8 s, walking
                    a.cooldown = 3.0 + 5.0 * r1;
                    let (s, cs) = (r2 * std::f32::consts::TAU).sin_cos();
                    a.goal = Some((c + Vec3::new(s, 0.0, cs) * r * r1.sqrt(), WALK));
                    goal_reset126(a.id);
                }
            }
            let to_p = Vec3::new(ppos.x - a.pos.x, 0.0, ppos.z - a.pos.z);
            let dist = (ppos - a.pos).length();
            let chest = a.pos + Vec3::Y * 1.4;
            let aim188 = || if crate::los188::on() { crate::los188::aim(phys, chest, ppos, player.crouched(), player.in_vehicle()) } else { None }; // los188
            let los = || {
                if crate::los188::on() { return aim188().is_some(); }
                let d = pchest - chest;
                let len = d.length();
                len > 0.1 && (if crate::police::on33() { phys.raycast_static(chest, d, len) } else { phys.raycast(chest, d, len) }).is_none_or(|h| h.distance >= len - 0.6) // police33: only the static city blocks NPC sight (corpse ragdolls, soft props, cars stopped behind the cops did)
            };
            // mission21: party member (retail party_add). Rides along in the player's vehicle (hidden at
            // the player), gets out beside the player, walks/runs after the player on foot and is put
            // back behind the player when left far behind (GUESSED distances).
            // mission40: seated by the script in a mission vehicle: ride along hidden at the car (was: the actor stood
            // where it boarded - vk05 Tanya stayed at the studio while the limo drove off). Getting out
            // (vehicle_exit_do) places it beside the car. GUESSED: hidden, no seated pose drawn.
            if !a.follow && car128_on() && car128::npc131_on() && car128::mode(a.id) == 1 { a.speed = 0.0; a.goal = None; continue; } // car131 NPC131 (#157/#161): seated visible / getting out (Actors::car128)
            if !a.follow && !car128::jacked137(a.id) /* car137 JACK137 */ && let Some(p) = a.seat40 {
                a.in_car = true;
                a.pos = p;
                a.speed = 0.0;
                a.goal = None;
                continue;
            }
            if !a.follow && a.in_car { a.in_car = false; } // mission40: got out
            if a.follow {
                a.aware = false;
                let m128 = if car128_on() { car128::mode(a.id) } else { 0 }; // follow128 CAR128 (#62)
                if m128 == 1 { a.speed = 0.0; continue; } // follow128: getting in / riding visible / getting out (Actors::car128)
                if m128 == 3 { /* fix154 SEAT132 (#154 v2): no seat in the player's car -> wait on foot, facing the player (GUESSED) */
                    a.in_car = false;
                    a.speed = 0.0;
                    a.goal = None;
                    if to_p.length() > 0.1 { a.yaw = to_p.x.atan2(to_p.z); }
                    continue;
                }
                // homie145 BOARD145 (#240): no board state this very frame (just joined the party / a script put the player in the car):
                // not onto the player at once - car128 gives him a door next frame; only bikes / helis (no doors) take him after GRACE s.
                let grace145 = crate::board145::on() && car128_on() && !a.in_car && if m128 == 0 && player.active && player.in_vehicle() { jackwait151() || !crate::board145::grace_over(a.id, dt) } /* life151 JACKWAIT151 */ else { crate::board145::grace_reset(a.id); false };
                // homie145 BOARD145 (#245): on the way to his door of the player's car
                if m128 == 2 && crate::board145::on() && crate::fence135::step(a.id, 0.0).is_none() && let Some(dist) = crate::board145::get(a.id).map(|w| (w.goal - a.pos).with_y(0.0).length()) {
                    a.in_car = false;
                    a.act = None;
                    a.g123.engaged = false;
                    let mut speed = crate::board145::gait(a.id, dist);
                    let (tgt, dist) = crate::board145::steer(a.id, &a.name, a.pos, speed, phys, dt).unwrap_or((ppos, dist));
                    let tv = (tgt - a.pos).with_y(0.0);
                    let want = if dist > 0.35 && tv.length() > 0.05 { tv.normalize() } else { Vec3::ZERO };
                    if want == Vec3::ZERO { speed = 0.0; } else { speed = speed.min(tv.length() / dt.max(1e-3)).max(0.5); a.yaw = want.x.atan2(want.z); }
                    if speed > 0.0 {
                        let (mv, blocked) = detour123(phys, a.id, a.pos, want * speed * dt);
                        if mv.length() > 1e-4 && want.dot(mv.normalize()) < 0.95 { a.yaw = mv.x.atan2(mv.z); }
                        let next = a.pos + mv;
                        a.pos = match ground35(phys, next) { Some(h) => h.point, None => next };
                        if blocked && mv.length() < speed * dt * 0.25 { speed = 0.0; }
                        if blocked && crate::board145::dbg173() && log115(a.id ^ 0x0173_D8C5, dt * 4.0) { // play173 QA (#245): what blocks the board walk
                            let p0 = a.pos;
                            let hs: Vec<String> = [0.1f32, 0.2, 0.3, 0.55, 0.8, 1.05, 1.4].iter().map(|&h| {
                                let f = |r: Option<sr_physics::RayHit>| r.map_or("-".to_string(), |x| format!("{:.2}@({:.1},{:.2},{:.1})n({:.2},{:.2},{:.2})", x.distance, x.point.x, x.point.y, x.point.z, x.normal.x, x.normal.y, x.normal.z));
                                format!("h{h}: all {} static {}", f(phys.raycast(p0 + Vec3::Y * h, want, 1.0)), f(phys.raycast_static(p0 + Vec3::Y * h, want, 1.0)))
                            }).collect();
                            let push = phys.overlap_push130(p0, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE);
                            let g = ground35(phys, p0 + want * 0.5).map(|h| h.point.y);
                            log::info!("board173dbg: {} BLOCKED at ({:.2},{:.2},{:.2}) want ({:.2},{:.2}) mv {:.3} tgt ({:.1},{:.1}) ground+0.5 {:?} push {:?} | {}", a.name, p0.x, p0.y, p0.z, want.x, want.z, mv.length(), tgt.x, tgt.z, g, push, hs.join(" | "));
                        }
                    }
                    a.speed = speed;
                    if log115(a.id ^ 0xB0A2_D145, dt) { log::info!("board145: {} {dist:.1} m to his door, speed {speed:.1} at ({:.1},{:.1},{:.1}) -> ({:.1},{:.1})", a.name, a.pos.x, a.pos.y, a.pos.z, tgt.x, tgt.z); }
                    continue;
                }
                if m128 != 2 && !grace145 && player.active && player.in_vehicle() { // follow128: m128 2 = walking to the player's car // homie145: + grace145
                    if !a.in_car && log115(a.id ^ 0x1AC4_0151, 0.0) { log::info!("jackwait151: {} hidden in the player's vehicle at ({:.1},{:.1},{:.1}) (m128 {m128}, jacking {})", a.name, ppos.x, ppos.y, ppos.z, crate::sr2_cars::jacking56()); } // life151 diag
                    a.in_car = true;
                    a.pos = ppos;
                    a.speed = 0.0;
                    continue;
                }
                if a.in_car {
                    a.in_car = false;
                    a.pos = ppos + Vec3::new(1.5, 0.0, 0.0);
                }
                let flat = to_p.length();
                // cine122 SPAWN122 (#95): a party member just spawned at a start nav with a wall between him and the player
                // (tss01a Troy at tss01a_troy on the church front, 14.9 m) stood hidden 4 s, then follow115 popped him behind
                // the player ("Troy spawns in ~5 s into mission 2"). Now he is put there on his first follow frame.
                if follow115_on() && fresh122_take(a.id) && spawn122_on() && flat > 3.5 && !clear115(phys, a.pos, ppos) {
                    if let Some(p) = trail_behind115(phys, ppos).or_else(|| follow116_spot(phys, ppos)) {
                        log::info!("spawn122: {} spawned behind a wall {:.1} m from the player -> placed beside him at once ({:.1},{:.1},{:.1})", a.name, flat, p.x, p.y, p.z);
                        a.pos = p;
                        let d = ppos - p;
                        if d.length() > 0.1 { a.yaw = d.x.atan2(d.z); }
                    }
                }
                let to_p = Vec3::new(ppos.x - a.pos.x, 0.0, ppos.z - a.pos.z);
                let flat = to_p.length();
                // climb135 FENCE135: mid-climb over the fence the player climbed (player grip/climb/air clips, fence135.rs)
                if let Some(st) = crate::fence135::step(a.id, dt) {
                    a.pos = st.pos;
                    a.yaw = st.yaw;
                    a.speed = 0.0;
                    if let Some(clip) = gun_clips.fence135.get(st.clip) {
                        let d = clip.duration().max(0.2);
                        let ct = if st.clip >= 3 { st.t.max(0.08) } else { st.t }.min(d - 0.08);
                        if st.new_clip || a.act.is_none() { a.act = Some(Act { anim: clip.clone(), t: ct, strike: None, hit: false }); }
                        else if let Some(act) = &mut a.act { act.t = ct; }
                    }
                    if !st.done { continue; }
                    a.act = None;
                }
                // gang124 VAULT124 (#96): mid-hop over a low wall after the player
                if let Some((hp, done)) = hop_step124(a.id, dt) {
                    a.pos = hp;
                    a.speed = 0.0;
                    if let Some(act) = &mut a.act { act.t += dt.max(0.0); }
                    if !done { continue; }
                    a.act = None;
                }
                // gang124 ALLY124 (#113 c): a party member near the player shoots the player's attackers
                a.g123.engaged = false;
                let mut mf137: Option<(u64, Vec3, Vec3)> = None; // play137 MOVEFIRE137 (#189): (target, its feet, follower feet before the step)
                if ally124 && flat < if homie188::on() { homie188::FIGHT_R } else { 12.0 } && !self.civ154.contains(&a.id) /* vk154 */ && let Some((tid, tp)) = foe124(phys, &foes124, a.pos) {
                    // homie188: the player is close and not running off -> stand and fight instead of trailing him
                    let stand188 = homie188::on() && flat < 12.0 && player.horizontal_speed() < 3.0;
                    if movefire137_on() && !stand188 { mf137 = Some((tid, tp, a.pos)); } else {
                    ally_fire124(a, tid, tp, gun_muzzle, gun_clips.for178(k178), r1, r2, dt, &mut ally_shots124);
                    continue;
                    }
                }
                let (mut want, mut speed) = (Vec3::ZERO, 0.0);
                if flat <= FOLLOW_NEAR { stop126(a.id); } // follow126 DEAD126
                if flat > FOLLOW_TELEPORT && (!follow125_on() || !seen125(phys, a.pos) || flat > 120.0) { // follow125: only out of view
                    let back = if flat > 1e-3 { -to_p / flat } else { Vec3::Z };
                    a.pos = if follow125_on() && let Some(p) = spot125(phys, ppos) { p } else { ppos + back * 3.0 }; // follow125: out-of-view trail spot
                } else if flat > FOLLOW_NEAR && (!dead126_on() || go126(a.id, flat, player.horizontal_speed(), dt)) { // follow126 DEAD126 (#140): dead zone
                    if follow115_on() && follow125_on() {
                        // follow125 (#124 #125 USER s125): walk ROUND obstacles on a grid A* path (sr2_nav65 steer71: straight walk checked
                        // with the body width, budgeted plans on the static collision, stuck -> re-plan / sidestep / hold). No hop over
                        // walls (VAULT124 / CLIMB120 off), no pop in view (rescue125 below only out of the camera view).
                        speed = if gait120_on() { follow_gait120(a.id, flat, player.horizontal_speed(), dt) } else { follow_gait115(flat, player.horizontal_speed()) };
                        // climb135 FENCE135: stuck on the near side of a fence the player climbed -> walk to its foot, climb it
                        let goal135 = crate::fence135::goal(a.id, &a.name, a.pos, ppos, dt);
                        if goal135.is_some() && crate::fence135::try_start(a.id, &a.name, a.pos, ppos, &gun_clips.fence135) { a.speed = 0.0; continue; }
                        let tgt = crate::sr2_nav65::steer125(&a.name, a.pos, goal135.unwrap_or(ppos), speed, phys, dt);
                        let tv = Vec3::new(tgt.x - a.pos.x, 0.0, tgt.z - a.pos.z);
                        want = if tv.length() > 0.05 { tv.normalize() } else { Vec3::ZERO };
                        if want == Vec3::ZERO { speed = 0.0; } else { a.yaw = want.x.atan2(want.z); }
                        if log115(a.id, dt) { log::info!("follow125: {} flat {:.1} m speed {:.2} (player {:.2}) target {}", a.name, flat, speed, player.horizontal_speed(), if tgt.distance(ppos) < 0.01 { "player".to_string() } else { format!("path ({:.1},{:.1},{:.1})", tgt.x, tgt.y, tgt.z) }); }
                    } else if follow115_on() {
                        // follow115 (#19): head for the player, or around walls along the player's own trail; retail gaits.
                        // play120 CLIMB120 (#80): the newest reachable trail point reached but the trail goes on over a
                        // wall the player climbed -> stand (no back-and-forth to older points) and vault after 0.8 s.
                        let (tgt, dead) = if climb120_on() { follow_target120(phys, a.pos, ppos) } else { (follow_target115(phys, a.pos, ppos), None) };
                        if dead.is_none() { dead_reset120(a.id); }
                        let mut hop124 = false;
                        let tgt = match dead.and_then(|land| dead_end120(a.id, land, dt)) {
                            Some(land) => {
                                let land = ground35(phys, land).map_or(land, |h| h.point);
                                log::info!("climb120: {} dead end at ({:.1},{:.1},{:.1}) {:.1} m from the player (player climbed) -> over to ({:.1},{:.1},{:.1})", a.name, a.pos.x, a.pos.y, a.pos.z, flat, land.x, land.y, land.z);
                                hop124 = crate::mission::gunai123::vault124_on() && hop_start124(phys, a, land, gun_clips.hop.as_ref()); // gang124 VAULT124: hop, not a pop
                                if !hop124 { a.pos = land; }
                                ppos
                            }
                            None => tgt,
                        };
                        if hop124 { continue; }
                        let tv = Vec3::new(tgt.x - a.pos.x, 0.0, tgt.z - a.pos.z);
                        want = if dead.is_some() && tgt.distance(ppos) > 0.01 { Vec3::ZERO } else { tv.normalize_or_zero() };
                        // play120 GAIT120 (#81): gait with hysteresis + 0.5 s hold (was a per-frame sprint/run flip at 6 m).
                        speed = if gait120_on() { follow_gait120(a.id, flat, player.horizontal_speed(), dt) } else { follow_gait115(flat, player.horizontal_speed()) };
                        if climb120_on() && want == Vec3::ZERO { speed = 0.0; }
                        if want != Vec3::ZERO { a.yaw = want.x.atan2(want.z); }
                        if log115(a.id, dt) { log::info!("follow115: {} flat {:.1} m speed {:.2} (player {:.2}) target {}", a.name, flat, speed, player.horizontal_speed(), if tgt.distance(ppos) < 0.01 { "player".to_string() } else { format!("trail ({:.1},{:.1},{:.1})", tgt.x, tgt.y, tgt.z) }); }
                    } else {
                    want = to_p / flat;
                    speed = if flat > FOLLOW_RUN { RUN } else { WALK };
                    a.yaw = to_p.x.atan2(to_p.z);
                    }
                }
                if a.speed <= 0.0 && speed > 0.0 { log::info!("move127: {} starts following ({:.2} m from the player, player {:.1} m/s)", a.name, flat, player.horizontal_speed()); } /* follow127 QA (#140) */
                a.speed = speed;
                if speed > 0.0 && follow115_on() {
                    // follow115: walls stop / deflect the step (static city), stuck > 4 s far away -> back behind the player
                    let (mv, blocked) = if detour123_on() { detour123(phys, a.id, a.pos, want * speed * dt) } else { wall_step115(phys, a.pos, want * speed * dt) }; // coord123 DETOUR123 (#112)
                    if detour123_on() && mv.length() > 1e-4 && want.dot(mv.normalize()) < 0.95 { a.yaw = mv.x.atan2(mv.z); }
                    if blocked && log115(a.id ^ 0xB10C, dt) { log::info!("follow115: {} wall at ({:.1},{:.1},{:.1}) -> {}", a.name, a.pos.x, a.pos.y, a.pos.z, if mv.length() > 1e-4 { "slides along it" } else { "stops" }); }
                    let next = a.pos + mv;
                    a.pos = match ground35(phys, next) { Some(h) => h.point, None => next };
                    if blocked && mv.length() < speed * dt * 0.25 { a.speed = 0.0; }
                    if !follow125_on() && follow_stuck115(a.id, (blocked && mv.length() < speed * dt * 0.5) || (detour123_on() && noprog123(a.id, blocked, flat, dt)), flat, dt) { // coord123: + wall-following without getting closer
                        // eng116 FOLLOW116: job render12 11704 (player teleported onto a raised church floor y 0.39): no trail and
                        // no free spot at +-0.6 m -> None -> Troy stood at the wall 14.8 m away for good. Now wider rings
                        // (1.5 / 2.5 / 4 m, +-1.0 m) and last the player's own spot (GUESSED). DEFAULT OFF at the s116 wrap: STILWATER_FOLLOW116=1 opts in.
                        if let Some(p) = trail_behind115(phys, ppos).or_else(|| follow116_spot(phys, ppos)) {
                            log::info!("follow115: {} stuck behind a wall {:.1} m from the player -> put on the trail behind the player ({:.1},{:.1},{:.1})", a.name, flat, p.x, p.y, p.z);
                            a.pos = p;
                        }
                    }
                } else if speed > 0.0 {
                    let next = a.pos + want * speed * dt;
                    a.pos = match ground35(phys, next) { // peds35
                        Some(h) => h.point,
                        None => next,
                    };
                }
                // gang124 VAULT124 (#96): no progress for 1.5 s, player out of clear line, low obstacle -> hop it
                // follow125: stuck (no 1 m progress for 5 s, > 4 m away) -> put on the player's trail only while both the follower and
                // the spot are out of the camera view (USER: 'teleport only out of view as last resort')
                if follow125_on() && follow115_on() && let Some(p) = rescue125(phys, a.id, a.pos, ppos, flat, dt) {
                    log::info!("follow125: {} stuck {:.1} m from the player, out of view -> trail spot out of view ({:.1},{:.1},{:.1})", a.name, flat, p.x, p.y, p.z);
                    a.pos = p;
                }
                if crate::mission::gunai123::vault124_on() && follow115_on() && !follow125_on() { // follow125: no hops
                    if flat > FOLLOW_NEAR && flat < 14.0 && vault_wait124(a.id, flat, dt) && !clear115(phys, a.pos, ppos)
                        && let Some(land) = trail_behind115(phys, ppos).or_else(|| follow116_spot(phys, ppos))
                        && Vec3::new(land.x - a.pos.x, 0.0, land.z - a.pos.z).length() < 9.0
                        && hop_start124(phys, a, land, gun_clips.hop.as_ref()) {
                        continue;
                    }
                    if flat <= FOLLOW_NEAR { vault_reset124(a.id); }
                }
                if follow108_on() && (!follow125_on() || !seen125(phys, a.pos)) && let Some(p) = follow_floor108(phys, a.pos, ppos) { // follow125: no lift in view // follow108: back up onto the player's floor
                    log::info!("follow108: {} lifted {:.2} m onto the player's floor at ({:.1},{:.1},{:.1})", a.name, p.y - a.pos.y, p.x, p.y, p.z);
                    a.pos = p;
                }
                if let Some((tid, tp, p0)) = mf137 { movefire137(a, tid, tp, p0, gun_muzzle, gun_clips.for178(k178), r1, r2, dt, &mut ally_shots124); } // play137 #189
                continue;
            }
            // gang124 ALLY124 (#69 'the Saints who should help do nothing'): team Playas mission NPCs shoot the player's attackers
            if ally124 && !nf178.combat_off /* mis178 */ && a.ally124 && !a.aware && a.seat40.is_none() && let Some((tid, tp)) = foe124(phys, &foes124, a.pos) {
                ally_fire124(a, tid, tp, gun_muzzle, gun_clips.for178(k178), r1, r2, dt, &mut ally_shots124);
                continue;
            }
            if target_ok && !a.aware && a.attack_on_sight && !nf178.combat_off /* mis178 */ {
                if (dist < SIGHT && los()) || (player_fired && dist < HEAR) {
                    a.aware = true;
                    log::info!("mission: {} attacks the player ({dist:.0} m)", a.name);
                }
            }
            // loot125 #129 ALLY125: a Saint shoots the nearest visible rival gang member (+AttackEnemiesOnSight) within ALLY_RANGE124,
            // else his attack(npc, npc) target within 45 m (GUESSED); the player must be within 70 m (no fights before he arrives).
            // ally131 ALLY131 (#141/#129): retail tss02.lua start_fight = combat_enable + attack(ts1/ts2, wr1) with no player-distance
            // condition (VERIFIED); the 70 m gate stopped the dock Saints as soon as the player drove off. Now 150 m (GUESSED ~ actor
            // streaming range; hidden Saints still never fight). STILWATER_ALLY131=0 = old 70 m.
            if ally125 && !nf178.combat_off /* mis178 */ && !a.aware && !a.follow && a.seat40.is_none() && (a.pos - ppos).length() < if ally131_on() { 150.0 } else { 70.0 } && !self.invuln125.contains(&a.id) {
                let pick = if saints125.contains(&a.id) { foe124(phys, &enemies125, a.pos) } else { None }
                    .or_else(|| npcf125.get(&a.id).and_then(|t| alive125.iter().find(|x| x.0 == *t)).filter(|x| (x.1 - a.pos).length() < if ally126_on() { FIRE126 } else { 45.0 }).copied());
                if let Some((tid, tp)) = pick {
                    if a.ally124 && let Ok(mut q) = crate::mission::gunai123::QA_ALLY125.lock() { *q = Some((a.pos, tp)); } // QA cam only
                    if log115(a.id ^ 0xB117, dt / 3.0) { /* coord125: was 3.0 = logged every frame */ log::info!("ally125: {} fights actor {tid} ({:.1} m)", a.name, (tp - a.pos).length()); }
                    if self.seek126.remove(&a.id) { a.goal = None; } // mission126: in range -> stop running, fire
                    ally_fire124(a, tid, tp, gun_muzzle, gun_clips.for178(k178), r1, r2, dt, &mut ally_shots124);
                    npc_shooters125.insert(a.id);
                    continue;
                }
                // mission126 #141 ALLY126: retail +Blitz Saints with attack(npc, npc) / +AttackEnemiesOnSight do not wait out of range:
                // tss02_ts1/ts2 (385,366) stood idle at the gate, wr1 55 m and the wr group 42-46 m away (ALLY125 fires < 28 / 45 m only).
                // They run at the target until the fire rule above takes over (SEEK126 m reach GUESSED; never over a scripted move_to).
                if ally126_on() && saints125.contains(&a.id) {
                    let near = |x: &(u64, Vec3)| (x.1 - a.pos).length() < SEEK126 && (x.1.y - a.pos.y).abs() < 2.0; // same level (tss02_camper stays on his roof)
                    let tgt = npcf125.get(&a.id).and_then(|t| alive125.iter().find(|x| x.0 == *t)).copied().filter(near)
                        .or_else(|| enemies125.iter().copied().filter(near).min_by(|p, q| (p.1 - a.pos).length().total_cmp(&(q.1 - a.pos).length())));
                    if let Some((tid, tp)) = tgt && (a.goal.is_none() || self.seek126.contains(&a.id)) {
                        let flat = Vec3::new(tp.x - a.pos.x, 0.0, tp.z - a.pos.z);
                        if flat.length() > 12.0 {
                            a.goal = Some((a.pos + flat.normalize() * (flat.length() - 10.0), RUN_RETAIL115));
                            if self.seek126.insert(a.id) { log::info!("ally126: {} runs at actor {tid} ({:.1} m)", a.name, flat.length()); }
                        }
                    } else if tgt.is_none() && self.seek126.remove(&a.id) { a.goal = None; }
                }
            }
            // homie188: this gunman's target: the player or a party member he can see (everything below is about `ppos` / `dist`)
            let mark188 = if gun123 && a.aware && target_ok && a.group != "police" && !a.ally124 && !a.friendly36 && !party188.is_empty() {
                a.h188.target(&party188, a.pos, dist, || los(), |p| crate::los188::clear(phys, chest, p + Vec3::Y * 1.3), (r1 * 7919.0 + r2 * 31.7).fract(), dt)
            } else { None };
            let player188 = ppos;
            let ppos = mark188.map_or(ppos, |m| m.1);
            let to_p = Vec3::new(ppos.x - a.pos.x, 0.0, ppos.z - a.pos.z);
            let dist = (ppos - a.pos).length();
            let los = || match mark188 { Some((_, p)) => crate::los188::clear(phys, chest, p + Vec3::Y * 1.3), None => los() };
            let mut want = Vec3::ZERO;
            let mut speed = 0.0;
            a.g123.engaged = false; // gunai123
            if a.aware && target_ok && dist < 120.0 {
                if to_p.length() > 1e-3 {
                    a.yaw = to_p.x.atan2(to_p.z);
                }
                let leash_ok = a.leash.is_none_or(|l| (a.pos - a.home).length() < l.max(2.0));
                if unarmed {
                    // play16: fist fight - run in, keep apart from the other fighters, punch.
                    if to_p.length() > MELEE_ENGAGE {
                        want = to_p.normalize_or_zero();
                        speed = if run115_on() { if to_p.length() > RUN115_SLOW { RUN_RETAIL115 } else { WALK } } else if to_p.length() > 4.0 { RUN } else { WALK }; // run115 (#18)
                        if log115(a.id, dt) { log::info!("run115: {} closes in at {:.2} m/s, {:.1} m from the player", a.name, speed, to_p.length()); }
                    }
                    for (id, o) in &others {
                        let d = Vec3::new(a.pos.x - o.x, 0.0, a.pos.z - o.z);
                        if *id != a.id && d.length() < 0.9 && d.length() > 1e-3 {
                            want += d.normalize() * 0.8;
                            speed = speed.max(WALK);
                        }
                    }
                    want = want.normalize_or_zero();
                    a.cooldown -= dt;
                    let (d152, dir152) = (to_p.length(), to_p.normalize_or_zero()); // npc152
                    let away152 = pv152.dot(dir152);
                    if c152 && a.act.is_none() {
                        // npc152 CHASE152 (#278): run right up to the punch, keep up with a player who moves away (was: run / 1.4 m/s
                        // walk flip at 1.8 m + full stops at 1.0 m), speed changes eased.
                        use crate::chase152 as c5;
                        let leaves = pv152.length() >= c5::AWAY;
                        let v = if a.cooldown > 0.0 && d152 < 4.0 && (leaves || d152 < MELEE_REACH) { if leaves { c5::pace(d152, c5::PACE_DIST, away152, RUN_RETAIL115) } else { speed.min(WALK) } }
                            else if d152 > MELEE_ENGAGE { RUN_RETAIL115 } else { speed };
                        speed = c5::ease(a.id, v, dt);
                        if speed < 0.05 { speed = 0.0; } else if want == Vec3::ZERO { want = dir152; }
                    }
                    let runs152 = c152 && speed > 2.5;
                    if a.act.is_some() {
                        // play17: no stepping while a punch / flinch clip plays.
                        want = Vec3::ZERO;
                        speed = 0.0;
                        if c152 { // npc152: a punch thrown on the run goes on at the player's pace; a flinch stops him
                            let punch = a.punch_t < a.act.as_ref().map_or(0.0, |x| x.anim.duration()) + 0.05;
                            let v = if punch && d152 > 0.8 { crate::chase152::pace(d152, 1.0, away152, crate::chase152::eased(a.id).max(away152.min(RUN_RETAIL115))) } else { 0.0 };
                            let v = crate::chase152::ease(a.id, v, dt);
                            if punch && v > 0.05 && d152 > 0.8 { want = dir152; speed = v; }
                        }
                    } else if a.cooldown <= 0.0 && to_p.length() < if runs152 && away152 > crate::chase152::FLEES { MELEE_REACH.max(crate::chase152::punch_start(speed - away152)) } else { MELEE_REACH } /* npc152 */ && (ppos.y - a.pos.y).abs() < 1.5 {
                        a.cooldown = 1.1 + 0.9 * r1;
                        a.punch_t = 0.0;
                        if fight_moves.is_empty() {
                            punches.push((a.pos + Vec3::Y * 1.4, walking && r2 < 0.55, MELEE_DAMAGE, false));
                        } else {
                            // play17: retail clip; the damage lands at its impact frame (below).
                            let openers = fight_moves.iter().filter(|m| m.name.starts_with("punch1")).count().max(1);
                            let mi = ((r1 * 7919.0) as usize) % openers.min(fight_moves.len());
                            let mi = if runs152 && away152 > crate::chase152::FLEES { fight_moves.iter().position(|m| m.name == if r1 < 0.5 { "punch_move_r" } else { "punch_move_l" }).unwrap_or(mi) } else { mi }; // npc152: retail running punch
                            a.combo = if r2 * 7.0 % 1.0 < COMBO_CHANCE { fight_combo.get(mi).copied().flatten() } else { None };
                            let m = &fight_moves[mi];
                            a.act = Some(Act { anim: m.anim.clone(), t: 0.0, strike: Some((m.impact, m.player_damage, m.knockdown)), hit: r2 < MELEE_HIT_CHANCE });
                            log::info!("play17: {} throws {} at {:.1} m", a.name, m.name, to_p.length());
                            if crate::beat140::on() { a.cooldown = m.anim.duration() + crate::beat140::attack_delay(melee_n140, r1); log::info!("beat140: {} next attack in {:.2} s ({} attackers)", a.name, a.cooldown, melee_n140); } // play140 #199 BEAT140
                        }
                    }
                } else if gun123 {
                    // gunai123 (#113): advance while out of sight / far, else strafe / back off at 6-16 m (was: run in to 12 m, stand)
                    a.g123.los_t -= dt;
                    if a.g123.los_t <= 0.0 { a.g123.los = los(); a.g123.los_t = 0.25; }
                    let home_dir = Vec3::new(a.home.x - a.pos.x, 0.0, a.home.z - a.pos.z);
                    let los123 = a.g123.los;
                    // gang124 COVER124 (#113 b): find low cover between him and the player, run there, hide / pop up to fire
                    let mut cs124 = None;
                    if cover124 && leash_ok {
                        use crate::mission::gunai123 as g4;
                        if let Some(c) = a.g123.cover {
                            a.g123.ccheck -= dt;
                            if a.g123.ccheck <= 0.0 { a.g123.ccheck = 0.5; if !g4::cover_ok124(&rayf124, c, ppos) { g4::leave_cover124(&mut a.g123, 1.5); } }
                        } else {
                            a.g123.clook -= dt;
                            if a.g123.clook <= 0.0 && los123 && to_p.length() >= 7.0 {
                                a.g123.clook = 1.5 + r2;
                                let taken: Vec<Vec3> = taken124.iter().filter(|t| t.0 != a.id).map(|t| t.1).collect();
                                if let Some(sp) = g4::find_cover124(&rayf124, a.pos, ppos, &taken, r1 * 12.0) { g4::take_cover124(&mut a.g123, sp); }
                            }
                        }
                        cs124 = g4::cover_steer124(&mut a.g123, &a.name, a.pos, to_p.length(), r1, dt);
                    }
                    let (w, s) = match cs124 { Some(x) => x, None => crate::mission::gunai123::steer(&mut a.g123, &a.name, to_p, los123, leash_ok, home_dir, r1, dt) };
                    // gang175 GANGMIS175 (#58): out of sight -> round the corner instead of pushing against the wall
                    let (w, s) = if !los123 && leash_ok && s > 0.0 && a.group != "police" && crate::gang175::gangmis175_on() { let d = crate::gang175::feel175(&mut a.b175, &rayf124, a.pos, a.g123.cover.unwrap_or(ppos), r1, dt); if d == Vec3::ZERO { (w, s) } else { (d, s) } } else { (w, s) };
                    want = w;
                    speed = s;
                    if a.act.is_some() { want = Vec3::ZERO; speed = 0.0; } // flinch: no stepping
                    crate::mission::gunai123::qa_note124(a.pos, ppos, a.g123.cover.is_some()); // QA camera only
                } else if dist > ENGAGE && leash_ok {
                    want = to_p.normalize_or_zero();
                    speed = RUN;
                }
                // police39: armed officers keep 2 m apart (job 3813: two cops ran to the same 12 m spot and stood in
                // one body). GUESSED spacing; retail cops fan out around the player.
                if !unarmed && (a.group == "police" || gun123) && !others.is_empty() && a.g123.cover.is_none() { // gunai123: every gang keeps 2 m apart // gang124: not off a cover spot
                    let mut push = Vec3::ZERO;
                    for (id, o) in &others {
                        if *id == a.id { continue; }
                        let d = Vec3::new(a.pos.x - o.x, 0.0, a.pos.z - o.z);
                        if d.length() < 2.0 {
                            let side = if d.length() > 1e-3 { d.normalize() } else {
                                let k = if a.id > *id { 1.0 } else { -1.0 };
                                Vec3::new(-to_p.z, 0.0, to_p.x).normalize_or(Vec3::X) * k
                            };
                            push += side;
                        }
                    }
                    if push != Vec3::ZERO {
                        want = (want * speed.min(1.0) + push.normalize_or_zero()).normalize_or_zero();
                        speed = speed.max(WALK);
                    }
                }
                if !unarmed {
                    a.cooldown -= dt;
                }
                if !unarmed && a.cooldown <= 0.0 && dist < arm178.as_ref().map_or(RANGE, |x| x.range.max(RANGE)) && (!gun123 || a.g123.can_fire(a.act.is_some())) { // gunai123: no shot while flinching / reloading
                    let fast175 = gun123 && a.group != "police" && crate::gang175::gangmis175_on(); // gang175: retail beretta 500-750 ms
                    a.cooldown = if fast175 { 0.5 + 0.25 * r1 } else { 0.8 + 0.8 * r1 };
                    if let Some(x) = &arm178 { a.cooldown = arm_next178(&mut self.burst178, a.id, x, r1); }
                    if let Some((tid, tp)) = mark188 { // homie188
                        if los() {
                            let muzzle = a.gun.zip(gun_muzzle).map(|(g, m)| g.transform_point3(m)).unwrap_or(chest + Vec3::new(a.yaw.sin(), 0.0, a.yaw.cos()) * 0.45);
                            ally_shots124.push((a.id, muzzle, tp + Vec3::Y * 1.2, r2 < homie188::chance_on_party(dist), tid));
                            npc_shooters125.insert(a.id);
                            marks188.insert(a.id);
                            crate::mission::gunai123::fired(&mut a.g123, gun_clips.for178(k178), r2);
                        }
                    } else if los() && !crate::grab36::hold_fire(&a.group, chest, pchest) { // sr2grab37: cops hold fire at a civilian human shield at low notoriety
                        let chance = if nf178.perfect { 1.0 } /* mis178 set_perfect_aim */ else { (0.4 - dist * 0.01).clamp(0.1, 0.35) * if fast175 { 0.6 } else { 1.0 } }; // gang175
                        let car37 = !walking && player.active && player.in_vehicle() && crate::police::carfire37_on(); // police37
                        let hit = if car37 { r2 < crate::police::car_hit_chance37(dist) } else if a.group == "police" && crate::police::footaim38_on() { walking && crate::police::foot_hit38(&a.name, dist, speed, r2, (r1 * 7919.0 + r2 * 104.7).fract()) } else { walking && r2 < chance }; // police37: shots hit the player's car; police38: retail spread cone for cops
                        let muzzle = a
                            .gun
                            .zip(gun_muzzle)
                            .map(|(g, m)| g.transform_point3(m))
                            .unwrap_or(chest + Vec3::new(a.yaw.sin(), 0.0, a.yaw.cos()) * 0.45);
                        shots.push((muzzle, if car37 { player188 + Vec3::Y * 0.4 } else { aim188().unwrap_or(pchest) }, hit, a.id)); // police37: aim at the car body
                        if gun123 { crate::mission::gunai123::fired(&mut a.g123, gun_clips.for178(k178), r2); } // gunai123: retail fire clip / reload
                    }
                }
            } else if let Some((g, v)) = a.goal {
                if log115(a.id ^ 0x60A1, dt / 5.0) { /* follow127: coord127 asked: every 5 s, was every 1 s per patrolling NPC */ log::info!("follow126: {} goal walk at ({:.2},{:.2},{:.2}) -> ({:.2},{:.2},{:.2})", a.name, a.pos.x, a.pos.y, a.pos.z, g.x, g.y, g.z); }
                let d = Vec3::new(g.x - a.pos.x, 0.0, g.z - a.pos.z);
                if d.length() < 0.3 {
                    a.goal = None;
                    if move126_on() { goal_reset126(a.id); }
                } else if move126_on() {
                    // follow126 MOVE126 (#139 USER s125b: Troy walks out of the church, down the stairs and STRAIGHT INTO the stone block):
                    // script move_to (tss02_start: Troy (751.4,-2.1,85.7) -> (724.5,-3.9,88.1)) walked a straight line with no wall test
                    // (job 12902 log: dropped into the block at x 734). Now the goal walk plans round walls (steer125 A*) and the step is
                    // wall-checked below; stuck (no 1 m progress) 6 s out of view / 15 s in view -> put at the goal (script must go on).
                    let tgt = crate::sr2_nav65::steer125(&a.name, a.pos, g, v, phys, dt);
                    let tv = Vec3::new(tgt.x - a.pos.x, 0.0, tgt.z - a.pos.z);
                    if tv.length() > 0.05 { want = tv.normalize(); speed = v; a.yaw = want.x.atan2(want.z); }
                    if goal_stuck126(a.id, d.length(), dt, seen125(phys, a.pos)) {
                        log::info!("follow126: {} goal walk stuck {:.1} m from the goal -> placed at the goal ({:.1},{:.1},{:.1})", a.name, d.length(), g.x, g.y, g.z);
                        a.pos = ground35(phys, g).map_or(g, |h| h.point);
                        a.goal = None;
                        want = Vec3::ZERO; speed = 0.0;
                    }
                } else {
                    want = d.normalize();
                    speed = v;
                    a.yaw = d.x.atan2(d.z);
                }
            }
            // play17: advance the action clip; a punch lands at its impact frame
            // if the player is still in reach in front of the thug.
            if let Some(act) = &mut a.act {
                let t0 = act.t;
                act.t += dt.max(0.0);
                if act.strike.is_none() && let Some(v) = crate::hit178::actor_step(a.id, &act.anim, t0, act.t, a.yaw, dt) { want = v.normalize_or_zero(); speed = v.length(); } // fix178 HIT178: the flinch clip's stagger step (walls block it below)
                if !a.aware || !target_ok {
                    act.strike = None; // cutscene / calm: finish the clip without a hit
                }
                if let Some((imp, dmg, kd)) = act.strike
                    && t0 < imp
                    && act.t >= imp
                {
                    act.strike = None;
                    let fwd = Vec3::new(a.yaw.sin(), 0.0, a.yaw.cos());
                    let reach = to_p.length() < MELEE_REACH + 0.3 && to_p.normalize_or_zero().dot(fwd) > 0.3;
                    let hit = act.hit && reach && (ppos.y - a.pos.y).abs() < 1.5;
                    punches.push((a.pos + Vec3::Y * 1.4, walking && hit, dmg, kd));
                }
                if act.t >= act.anim.duration().max(0.05) {
                    a.act = None;
                    crate::hit178::clear_actor(a.id); // fix178
                    if let Some(n) = a.next40.take() { a.act = Some(Act { anim: n, t: 0.0, strike: None, hit: false }); } // police40: open door -> get in
                    // play17: retail combo follow-up (punch1 -> punch2) if still in reach.
                    if let Some(ci) = a.combo.take()
                        && let Some(m) = fight_moves.get(ci)
                        && a.aware
                        && target_ok
                        && to_p.length() < MELEE_REACH
                    {
                        a.act = Some(Act { anim: m.anim.clone(), t: 0.0, strike: Some((m.impact, m.player_damage, m.knockdown)), hit: r1 < MELEE_HIT_CHANCE });
                        log::info!("play17: {} combo {}", a.name, m.name);
                    }
                }
            }
            a.speed = speed;
            if gun123 { a.g123.mv = want; } // gunai123: pose picks the ready walk by direction
            if speed > 0.0 {
                let mut step = want * speed * dt;
                if (gun123 && a.g123.engaged) || (c152 && a.aware) /* npc152: fist fighters ran through walls / fences after the player */ || (move126_on() && a.goal.is_some() && !a.aware) { // gunai123: walls stop / deflect the step (was: walked through the city) /* follow126 MOVE126: + script goal walks */
                    let (mv, blk) = if detour123_on() { detour123(phys, a.id, a.pos, step) } else { wall_step115(phys, a.pos, step) }; // coord123 DETOUR123
                    if blk && mv.length() < step.length() * 0.5 && gun123 && a.g123.engaged { crate::mission::gunai123::blocked(&mut a.g123); } /* follow126: only engaged gunmen */
                    step = mv;
                }
                let next = a.pos + step;
                // Follow the ground when collision is loaded there.
                a.pos = match ground35(phys, next) { // peds35
                    Some(h) => h.point,
                    None => next,
                };
            }
        }
        if follow125_on() { sep125(&mut self.list, phys, ppos, dt); } // follow125 (#130): followers / allies keep apart
        if crate::tss139::stair139_on() { /* tss139 STAIR139 (#194): a standing tss01 crowd / story member stands on the step under it (Dex nav y -2.44 lies 0.18 m inside the step above, VERIFIED log 14802) */
            for a in self.list.iter_mut().filter(|a| a.alive && !a.follow && !a.aware && !a.in_car && a.goal.is_none() && a.group == "tss01_fighters") {
                if let Some(h) = phys.raycast_static(a.pos + Vec3::Y * 0.5, Vec3::NEG_Y, 1.0) && (h.point.y - a.pos.y).abs() < 0.3 && (h.point.y - a.pos.y).abs() > 0.01 {
                    log::info!("stair139: {} y {:.2} -> step {:.2}", a.name, a.pos.y, h.point.y);
                    a.pos.y = h.point.y;
                }
            }
        }
        if inside130_on() { inside130(&mut self.list, phys); } // phys130 INSIDE130 (#159)
        self.fight.moves = fight_moves; // play17
        self.fight.gun123 = gun_clips; // gunai123
        self.fight.combo = fight_combo;
        // play16: punches at the player. play17: through combat.player_hits
        // (melee16 API: health + player hit-react in Combat::update).
        for (from, hit, dmg, kd) in punches {
            self.punches += 1;
            if hit {
                self.punch_hits += 1;
                combat.player_hits.push(crate::combat::PlayerHit { from, damage: dmg, knockdown: kd });
                let dir = (pchest - from).normalize_or_zero();
                combat.fx.blood(pchest, dir);
            }
        }
        // Gunfire at the player.
        for (from, to, hit, sid) in shots {
            let arm178 = self.arm178.get(&sid).cloned(); // mis178 NPCGUN178
            if let Some(x) = arm178.as_ref().filter(|x| x.rocket) {
                let miss = Vec3::new(self.rand() - 0.5, 0.25 * self.rand(), self.rand() - 0.5) * if hit { 0.6 } else { 5.0 }; // GUESSED: off by up to 2.5 m
                if combat.npc_rocket178(&x.name, from, to + miss) {
                    self.shots += 1;
                    crate::sfx::weapon(&x.sound, from);
                    combat.fx.muzzle_flash(from, (to - from).normalize_or_zero());
                    log::info!("npcgun178: actor {sid} fires a rocket at the player ({:.0} m)", (to - from).length());
                    continue;
                }
            }
            let dmg178 = DAMAGE * arm178.as_ref().map_or(1.0, |x| x.dmg);
            self.shots += 1;
            let dir = (to - from).normalize_or_zero();
            combat.fx.muzzle_flash(from, dir);
            if crate::mission::gunai123::npcsnd124_on() { crate::sfx::weapon(arm178.as_ref().map_or("GLOCK_FIRE_NPC", |x| x.sound.as_str()), from); } // gang124 NPCSND124 (#58): NPC shots were silent
            if let Some((at, n)) = crate::los188::bullet(phys, from, to, player.in_vehicle()) { // los188: something solid is in the way
                combat.fx.impact(at, n, dir);
                combat.fx.tracer(from, at);
                continue;
            }
            if hit && crate::los188::qa() { // los188 QA: independent look at every hit
                let d = to - from;
                let wall = phys.raycast_static(from, dir, (d.length() - 0.1).max(0.1)).map(|h| h.distance);
                log::info!("los188 qa: hit from {:.1} m, wall between {wall:?}", d.length());
            }
            if hit && player.active && player.in_vehicle() && crate::police::carfire37_on() {
                // police37: the bullet hits the car (vehicle damage via drive.apply_damage), not the driver
                self.hits += 1;
                self.car_hits37 += 1;
                // mission52: retail gameplay_constants.xtbl vehicle_small_arms_resistance 0.5 ('Fraction of damage reduced when
                // the player's vehicle takes small-arms (pistol, SMG) fire'); these NPCs shoot the pistol (NPC_GUN_SLOT).
                crate::police::push_car_hit37(to, crate::police::CAR_SHOT_DAMAGE37 * arm178.as_ref().map_or(1.0, |x| x.dmg) * if crate::mission::script::on52() { 1.0 - SMALL_ARMS_RESIST52 } else { 1.0 });
                combat.fx.impact(to, -dir, dir);
                combat.fx.tracer(from, to);
                continue;
            }
            let end = if hit && !crate::grab36::absorb(from, to) { // sr2grab36: the hostage takes shots from the front
                self.hits += 1;
                combat.ctl.health.health.damage(dmg178, sr_gameplay::DeathCause::Damage);
                combat.fx.blood(to, dir);
                to
            } else {
                let side = Vec3::new(-dir.z, 0.0, dir.x) * (0.6 + self.rand());
                to + side + dir * 6.0
            };
            combat.fx.tracer(from, end);
        }
        // gang124 ALLY124: allies' shots at the player's attackers (damage through combat's receivers; the hit / kill comes
        // back next frame through combat.extra_hits like the player's own hits, so retail invulnerable NPCs stay alive)
        for (sid, from, to, hit, tid) in ally_shots124 {
            let arm178 = self.arm178.get(&sid).cloned(); // mis178 NPCGUN178
            if !marks188.contains(&sid) && let Some(x) = &arm178 { let c = arm_next178(&mut self.burst178, sid, x, 0.5); if let Some(a) = self.list.iter_mut().find(|a| a.id == sid) { a.cooldown = c; } }
            if let Some(x) = arm178.as_ref().filter(|x| x.rocket) && combat.npc_rocket178(&x.name, from, to) {
                crate::sfx::weapon(&x.sound, from);
                combat.fx.muzzle_flash(from, (to - from).normalize_or_zero());
                log::info!("npcgun178: actor {sid} fires a rocket at {} ({:.0} m)", if tid == 0 { "the script's point".to_string() } else { format!("actor {tid}") }, (to - from).length());
                continue;
            }
            let dir = (to - from).normalize_or_zero();
            combat.fx.muzzle_flash(from, dir);
            if crate::mission::gunai123::npcsnd124_on() { crate::sfx::weapon(arm178.as_ref().map_or("GLOCK_FIRE_NPC", |x| x.sound.as_str()), from); }
            if tid != 0 && let Some((at, n)) = crate::los188::bullet(phys, from, to, false) { // los188
                combat.fx.impact(at, n, dir);
                combat.fx.tracer(from, at);
                continue;
            }
            let mut end = to + Vec3::new(-dir.z, 0.0, dir.x) * (0.5 + self.rand()) + dir * 6.0;
            let party = marks188.contains(&sid); // homie188
            if hit && let Some(killed) = combat.npc_shot124(tid, DAMAGE * arm178.as_ref().map_or(1.0, |x| x.dmg_npc) * if party { homie188::TAKE } else { 1.0 }) {
                if party { self.hurt188(tid); log::info!("homie188: gunman {sid} hits party member {tid}"); }
                let killed = killed && !self.knock188(tid, from); // homie188: down, not dead
                combat.fx.blood(to, dir);
                end = to;
                if killed || !npc_shooters125.contains(&sid) { combat.extra_hits.push((tid, killed)); } // loot125: an NPC-vs-NPC wound does not turn the target on the player
                if killed { log::info!("ally124: actor {sid} killed actor {tid}"); }
            }
            combat.fx.tracer(from, end);
        }
        // Despawn released NPCs far away and old bodies.
        self.list.retain(|a| {
            !(a.released && (a.pos - ppos).length() > RELEASE_DESPAWN) && !(!a.alive && a.dead_t > DEAD_SECONDS && a.released)
                // follow125 SAINTS125 (#123): released mission NPCs leave once the camera does not see them (retail release_to_world hands
                // them to the ambient crowd, which culls out of view - GUESSED); not drivers / passengers, not party members
                && !(saints125_on() && a.released && a.alive && !a.follow && !a.in_car && a.seat40.is_none() && (a.pos - ppos).length() > 6.0 && !seen125(phys, a.pos))
        });
        // Animation.
        for a in &mut self.list {
            let Some(c) = self.chars.get(&key(&a.preset)) else { continue };
            if (a.alive || car128::kill158_on()) && car128_on() && let Some((n, t, lp, _)) = car128::pose(a.id) { /* car131b KILL158: + killed in the seat */ // follow128 CAR128 (#62): door / seat clip in or at the car
                if let Some((_, an)) = self.fight.car128.iter().find(|(k, _)| *k == n) {
                    let d = an.duration().max(1e-3);
                    a.palette = c.ch.palette_from_global(&an.sample(&c.ch.rig, if lp { t.rem_euclid(d) } else { t.min(d) }));
                }
                a.gun = None;
                continue;
            }
            if a.alive && let Some((p, y, g)) = crate::grab36::victim_pose(a.id, ppos, player.facing(), &c.ch.rig, None) { a.pos = p; a.yaw = y; if kd114_on() { a.hs114 = body114(&c.ch.rig, &g).map(|(pel, head, fy)| (w114(a.yaw, a.pos, pel), w114(a.yaw, Vec3::ZERO, head - pel), fy)); } crate::corpse188::note(&mut a.rag123, &g, a.yaw, a.pos); a.palette = c.ch.palette_from_global(&g); a.gun = None; continue; } // grab113: human shield slot + SR2 HS clip
            if a.alive && a.rag123.live && carhit139_on() && a.rag123.global.len() == c.ch.rig.bones.len() { a.palette = c.ch.palette_from_global(&a.rag123.global); a.gun = None; continue; } // car139 CARHIT139: live knock ragdoll
            if a.alive && let Some(t0) = self.fall126.get(&a.id).copied() { // mission126 #137 WHIPKD126: fall clip, then lie + get up (kd114)
                let Some(fc) = &self.fight.fall126 else { self.fall126.remove(&a.id); continue };
                let (t, d) = (t0 + dt.max(0.0), fc.duration().max(0.05));
                let g = fc.sample(&c.ch.rig, t.min(d));
                crate::corpse188::note(&mut a.rag123, &g, a.yaw, a.pos);
                a.palette = c.ch.palette_from_global(&g);
                a.gun = None;
                if t >= d {
                    self.fall126.remove(&a.id);
                    if let Some((pel, head, fy)) = body114(&c.ch.rig, &g) {
                        a.hs114 = Some((w114(a.yaw, a.pos, pel), w114(a.yaw, Vec3::ZERO, head - pel), fy));
                        a.kd_pending114 = true;
                        log::info!("whipkd126: {} landed after {d:.2} s (back {})", a.name, fy > 0.0);
                    }
                } else { self.fall126.insert(a.id, t); }
                continue;
            }
            if a.alive && a.kd_pending114 { // kd114: pick the get-up clip whose lying pose matches the landing (back / front), line it up
                a.kd_pending114 = false;
                let pick = a.hs114.and_then(|(pel_w, head_w, fy)| {
                    let mut best: Option<(f32, &sr_anim::Anim)> = None;
                    for (_, an) in &self.fight.getup114 {
                        let g0 = an.sample(&c.ch.rig, 0.0);
                        let Some((_, _, gy)) = body114(&c.ch.rig, &g0) else { continue };
                        let score = if (gy > 0.0) == (fy > 0.0) { gy.abs() } else { -1.0 };
                        if best.is_none_or(|b| score > b.0) { best = Some((score, an)); }
                    }
                    best.map(|(_, an)| (pel_w, head_w, an.clone()))
                });
                if let Some((pel_w, head_w, an)) = pick && let Some((pel0, head0, _)) = body114(&c.ch.rig, &an.sample(&c.ch.rig, 0.0)) {
                    let (yaw, feet) = align114(pel_w, head_w, pel0, head0, a.pos.y); // head-to-pelvis line of the clip on the landed body
                    log::info!("kd114: {} thrown -> lies {} s, get-up clip (yaw {:.0} -> {:.0} deg, feet {:.2?} -> {:.2?})", a.name, KD_DOWN114, a.yaw.to_degrees(), yaw.to_degrees(), a.pos, feet);
                    a.yaw = yaw;
                    a.pos = feet;
                    a.kd114 = KD_DOWN114;
                    a.kd_clip114 = Some(an);
                } else {
                    log::info!("kd114: {} thrown, no landing pose / get-up clip -> stands (old)", a.name);
                }
            }
            if a.alive && a.h188.down.is_some() && a.kd114 <= 0.0 && let Some(d) = &self.death { // homie188: no landing pose -> lies like a dead man
                a.palette = c.ch.palette_from_global(&d.sample(&c.ch.rig, d.duration()));
                a.gun = None;
                continue;
            }
            if a.alive && a.kd114 > 0.0 && let Some(g) = &a.kd_clip114 { // kd114: lying = the get-up clip's first frame
                let g = g.sample(&c.ch.rig, 0.0);
                crate::corpse188::note(&mut a.rag123, &g, a.yaw, a.pos);
                a.palette = c.ch.palette_from_global(&g);
                a.gun = None;
                continue;
            }
            if !a.alive {
                a.gun = None; // dropped
                crate::corpse188::hold(&mut a.rag123, a.in_car);
                if !a.rag123.global.is_empty() && a.rag123.global.len() == c.ch.rig.bones.len() { a.palette = c.ch.palette_from_global(&a.rag123.global); continue; } // deathrag123
                if let Some(d) = &self.death {
                    a.palette = c.ch.palette_from_global(&d.sample(&c.ch.rig, a.dead_t.min(d.duration())));
                }
                continue;
            }
            let state = if a.speed > 7.0 && follow115_on() {
                Locomotion::Sprint // follow115: a follower sprinting after the player
            } else if a.speed > 2.5 {
                Locomotion::Run
            } else if a.speed > 0.1 {
                Locomotion::Walk
            } else {
                Locomotion::Idle
            };
            if self.unarmed && a.aware && crate::chase152::on() { a.anim.keep_phase152(c, state); } // npc152 CHASE152
            let mut global = advance_global(c, &mut a.anim, state, a.speed, dt);
            if self.unarmed && a.aware && crate::chase152::log_on() { // npc152 QA (#278)
                let (st, t) = a.anim.qa131();
                crate::chase152::row("actor", a.id, &a.name, a.pos, a.yaw, ppos, crate::chase152::pvel(1, ppos, 0.0).length(), a.speed, RUN_RETAIL115, if a.act.is_some() { 1024 } else { 0 }, if a.act.is_some() { "act" } else { "-" }, &format!("sr1,{st:?},{t:.3}"));
            }
            if a.follow && let Some(q) = gait131_cam() { /* ally131 QA (#53): follower clip log every 0.25 s + side camera target */
                if a.name.to_ascii_lowercase().contains(&q.0) && let Ok(mut g) = QA_GAIT131.lock() { *g = Some(a.pos); }
                if log115(a.id ^ 0x6A17_0131, dt * 4.0) { let (st, t) = a.anim.qa131(); log::info!("gait131: {} speed {:.2} state {:?} clip t {:.2}", a.name, a.speed, st, t); }
            }
            let civ154 = self.civ154.contains(&a.id); // vk154 (#285): no gun stance, no gun
            if !self.unarmed && !civ154 && crate::mission::gunai123::on() && self.fight.gun123.ready() { global = crate::mission::gunai123::pose(self.fight.gun123.for178(self.arm178.get(&a.id).map_or(0, |x| x.kind)) /* mis178 */, &c.ch.rig, &mut a.g123, a.speed, a.yaw, global, dt); } // gunai123
            // play17: punch / flinch clip over the locomotion pose (0.08 s fades).
            if let Some(act) = &a.act {
                let d = act.anim.duration().max(0.05);
                let w = (act.t / 0.08).min((d - act.t) / 0.08).clamp(0.0, 1.0);
                let pose = act.anim.sample(&c.ch.rig, act.t.min(d));
                if pose.len() == global.len() {
                    global = blend_global(&global, &pose, w);
                }
            }
            a.palette = palette_of(c, &global);
            if crate::mission::gunai123::deathrag123_on() { a.rag123.last_global.clone_from(&global); a.rag123.last_model = Mat4::from_rotation_translation(Quat::from_rotation_y(a.yaw), a.pos); } // deathrag123
            a.punch_t += dt; // play16
            if self.unarmed || civ154 {
                a.gun = None; // play16: fists
                continue;
            }
            let model = Mat4::from_rotation_translation(Quat::from_rotation_y(a.yaw), a.pos);
            a.gun = crate::combat::hand_transform(&c.ch, &global, model, crate::combat::Hand::Right);
        }
    }

    /// traffic124 CARACT124 (#97 #66 #68): car bodies `cars` (centre, rotation, half, velocity; traffic + physics cars) push
    /// living on-foot actors out; >= 5 mph closing = knockdown (lie on the back along the push, retail kd114 get-up), enemies
    /// >= 40 mph killed (death ragdoll). Followers / protected allies are never killed by a car. Before: cars drove through.
    /// car137 CARHIT137 (#187): returns the knock / kill hits (car box centre, unit push on the actor, closing m/s) for the car side.
    pub(crate) fn car_hits124(&mut self, cars: &[(Vec3, glam::Quat, Vec3, Vec3)]) -> Vec<(Vec3, Vec3, f32)> {
        let mut hits137 = Vec::new(); // car137 CARHIT137
        if cars.is_empty() || !crate::traffic::caract124_on() { return hits137; }
        let chars = &self.chars;
        let getup = &self.fight.getup114;
        for a in self.list.iter_mut() {
            if diag140() && a.name.starts_with("cop") && let Some(b) = cars.iter().min_by(|x, y| (x.0 - a.pos).length().total_cmp(&(y.0 - a.pos).length())) && (b.0 - a.pos).with_y(0.0).length() < 4.0 { /* car140 diag (#201a) */
                static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                if N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 60 {
                    let l = b.1.inverse() * (a.pos - b.0);
                    log::info!("carhit140 diag: {} pos {:.2?} box c {:.2?} half {:.2?} v {:.1?} local {:.2?} alive {} in_car {} seat40 {} kdp {} kd {:.2} getup {} fall {} rag {} hit {:?}", a.name, a.pos, b.0, b.2, b.3, l,
                        a.alive, a.in_car, a.seat40.is_some(), a.kd_pending114, a.kd114, a.getup114, self.fall126.contains_key(&a.id), a.rag123.live, crate::traffic::body_box_hit124(a.pos, Vec3::ZERO, 0.35, b).map(|h| h.1));
                }
            }
            if !a.alive || a.in_car || a.seat40.is_some() || a.kd_pending114 || a.kd114 > 0.0 || a.getup114 || crate::grab36::held_id() == Some(a.id) { continue; }
            if carhit139_on() && (self.fall126.contains_key(&a.id) || a.rag123.live) { continue; } // car139 CARHIT139: thrown / falling
            let mut best: Option<(Vec3, f32, Vec3, Vec3)> = None; // car137: + box centre
            for b in cars {
                if let Some((push, imp)) = crate::traffic::body_box_hit124(a.pos, Vec3::ZERO, 0.35, b) && best.is_none_or(|x| imp > x.1) { best = Some((push, imp, b.3, b.0)); }
            }
            let Some((push, imp, cv, bc)) = best else { continue };
            a.pos += push;
            if imp < crate::traffic::CARACT124_KNOCK { continue; }
            hits137.push((bc, push.normalize_or_zero(), imp)); // car137 CARHIT137
            if !a.follow && !a.friendly36 { crate::combat::car_hit142(bc, &a.preset, imp >= crate::traffic::CARACT124_KILL, None); } // phys142 NOTOR142 (#228): notoriety if the player's car (decided in Combat::update)
            let dir = (cv.with_y(0.0).normalize_or_zero() * 0.7 + push.normalize_or_zero() * 0.3).normalize_or_zero();
            a.goal = None; a.speed = 0.0; a.act = None; a.combo = None;
            if imp >= crate::traffic::CARACT124_KILL && !a.follow && !a.friendly36 {
                a.alive = false;
                a.dead_t = 0.0;
                a.rag123.hit_dir = if carhit139_on() { dir * (imp * KRAG139_K / crate::mission::gunai123::RAG_PUSH123).max(1.0) } else { dir }; // car139 CARHIT139: thrown at the car's speed
                if carhit140_on() { /* car140 CARHIT140 (#201a): the killed body leaves on the car-hit ragdoll (vehicle kind, bumper height, thrown ahead of the car) */
                    let v = Vec3::new(cv.x, 0.0, cv.z);
                    let d = if v.length() > 0.5 { v / v.length() } else { dir };
                    let sp = v.length().max(imp);
                    let throw = (d * 0.8 + push.with_y(0.0).normalize_or_zero() * 0.2).normalize_or(d) * sp * krag_k140() + Vec3::Y * (0.12 * sp).min(2.0);
                    if let Ok(mut q) = KILL140.lock() { q.retain(|e| e.0 != a.id); q.push((a.id, throw, a.pos)); }
                }
                log::info!("traffic124 CARACT124: {} run over at {imp:.1} m/s -> killed", a.name);
                continue;
            }
            if carhit139_on() && imp >= KRAG139_NPC && self.fight.fall126.is_some() { /* car139 CARHIT139 (#187): retail ragdoll thrown by the car, then kd114 get-up */
                let v = Vec3::new(cv.x, 0.0, cv.z);
                let d = if v.length() > 0.5 { v / v.length() } else { dir };
                let sp = v.length().max(imp);
                let throw = (d * 0.8 + push.with_y(0.0).normalize_or_zero() * 0.2).normalize_or(d) * sp * krag_k140() + Vec3::Y * (0.12 * sp).min(2.0); // car140: K 0.85 -> 1.15 (CARHIT140)
                if let Ok(mut q) = KRAG139.lock() { q.retain(|e| e.0 != a.id); q.push((a.id, throw)); }
                a.yaw = (-dir.x).atan2(-dir.z); /* no ragdoll slot -> the retail fall clip (gml1_fl_bk, as WHIPKD126) along the hit */
                self.fall126.insert(a.id, 0.0);
                log::info!("carhit139: {} hit by a car at {imp:.1} m/s -> ragdoll throw {:.1?}", a.name, throw);
                continue;
            }
            // lying on the back = the retail back get-up clip's first frame (its chest sign), head along the push
            let fy = chars.get(&key(&a.preset)).and_then(|c| getup.iter().find(|g| g.0).and_then(|g| body114(&c.ch.rig, &g.1.sample(&c.ch.rig, 0.0)).map(|b| b.2)));
            if kd114_on() && let Some(fy) = fy {
                a.hs114 = Some((a.pos + Vec3::Y * 0.15, dir * 0.65, fy));
                a.kd_pending114 = true;
                log::info!("traffic124 CARACT124: {} hit by a car at {imp:.1} m/s -> knocked down", a.name);
            } else {
                log::info!("traffic124 CARACT124: {} hit by a car at {imp:.1} m/s -> pushed (no get-up clip)", a.name);
            }
        }
        hits137
    }

    /// loot125 #131 WHIPKD125: a gun-melee hit with the retail 'always knock down' flag (melee.xtbl, VERIFIED play122 #102) lays the
    /// actor down on its back like a car knock (car_hits124 / kd114 get-up after KD_DOWN114). Before: mission actors only flinched.
    fn whip_kd125(&mut self) {
        let mine: Vec<(u64, Vec3)> = match crate::combat::WHIPKD125.lock() {
            Ok(mut q) if !q.is_empty() => { let (m, r): (Vec<_>, Vec<_>) = q.drain(..).partition(|(id, _)| self.list.iter().any(|a| a.id == *id)); *q = r; m }
            _ => return,
        };
        let chars = &self.chars;
        let getup = &self.fight.getup114;
        for (id, d) in mine {
            let Some(a) = self.list.iter_mut().find(|a| a.id == id) else { continue };
            if !a.alive || a.in_car || a.seat40.is_some() || a.kd_pending114 || a.kd114 > 0.0 || a.getup114 || a.follow || a.ally124 || a.friendly36 || self.fall126.contains_key(&id) { continue; } // mission126: + falling
            let dir = Vec3::new(d.x, 0.0, d.z).normalize_or(Vec3::new(-a.yaw.sin(), 0.0, -a.yaw.cos()));
            let fy = chars.get(&key(&a.preset)).and_then(|c| getup.iter().find(|g| g.0).and_then(|g| body114(&c.ch.rig, &g.1.sample(&c.ch.rig, 0.0)).map(|b| b.2)));
            let Some(fy) = fy else { log::info!("whipkd125: {} no get-up clip -> flinch only", a.name); continue };
            a.goal = None; a.speed = 0.0; a.act = None; a.combo = None;
            if whipkd126_on() && self.fight.fall126.is_some() {
                // mission126 #137 WHIPKD126: no snap to the lying pose - the victim falls backwards (retail gml1_fl_bk, facing the hit),
                // the landed body then lines up the retail get-up exactly like a throw (kd114, animation pass).
                a.yaw = (-dir.x).atan2(-dir.z);
                if whiprag147_on() && carhit139_on() && crate::mission::gunai123::deathrag123_on() {
                    // cops147 WHIPRAG147 (#243): ragdoll like an ambient ped (peds.rs npc23 Punch impulse dir*3 + up 0.15*3), via the
                    // car-knock ragdoll queue (rag123 extra_start92, then kd114 get-up); the fall clip stays as the no-slot fallback.
                    let throw = dir * 3.0 + Vec3::Y * 0.45;
                    if let Ok(mut q) = KRAG139.lock() { q.retain(|e| e.0 != a.id); q.push((a.id, throw)); }
                    log::info!("whiprag147: {} pistol-whipped -> ragdoll {:.1?}", a.name, throw);
                }
                self.fall126.insert(a.id, 0.0);
                log::info!("whipkd126: {} pistol-whipped -> falls (gml1_fl_bk)", a.name);
                continue;
            }
            a.hs114 = Some((a.pos + Vec3::Y * 0.15, dir * 0.65, fy));
            a.kd_pending114 = true;
            log::info!("whipkd125: {} pistol-whipped -> knocked down", a.name);
        }
    }

    /// DEATHRAG123 (#113): start / step the death ragdolls of killed actors (called by the app after the AI / pose pass).
    pub(crate) fn rag123(&mut self, ragdolls: &mut crate::ragdoll::Ragdolls, phys: &mut sr_physics::PhysicsWorld, dt: f32) {
        wallx150(&self.list, phys); // life150 QA diag (#244)
        if !crate::mission::gunai123::deathrag123_on() { return; }
        for a in self.list.iter_mut() {
            if a.alive && carhit139_on() { /* car139 CARHIT139 (#187): knocked by a car -> live ragdoll, at rest -> kd114 get-up */
                let pend = KRAG139.lock().ok().and_then(|mut q| q.iter().position(|e| e.0 == a.id).map(|i| q.remove(i).1));
                if pend.is_some() || a.rag123.live {
                    let Some(c) = self.chars.get(&key(&a.preset)) else { continue };
                    let rig = &c.ch.rig;
                    if let Some(throw) = pend && !a.rag123.live {
                        let r = &mut a.rag123;
                        if r.last_global.len() != rig.bones.len() || a.in_car { continue; }
                        let mut model = r.last_model;
                        let low = r.last_global.iter().map(|m| (model * *m).w_axis.y).fold(f32::INFINITY, f32::min);
                        let base = model.w_axis.truncate();
                        if let Some(gy) = phys.raycast_static(base + Vec3::Y * 0.8, Vec3::NEG_Y, 4.0).map(|h| h.point.y) && low.is_finite() { model.w_axis.y += (gy + 0.12 - low).max(0.0); }
                        let sp = throw.with_y(0.0).length();
                        let d = throw.with_y(0.0).normalize_or_zero();
                        let half = (6.0 + sp).clamp(8.0, 26.0);
                        let centre = base + d * (half - 6.0);
                        if ragdolls.extra_start92(a.id, rig, phys, model, &r.last_global, throw, 0.55, centre, half, crate::corpse188::slots()) {
                            r.tried = true; r.live = true; r.model = model; r.global = r.last_global.clone(); r.t = 0.0; r.still = 0.0; r.last_pel = None;
                            log::info!("carhit139: {} ragdoll start {:.1?}", a.name, throw);
                        } else { log::info!("carhit139: {} no ragdoll slot -> fall clip", a.name); }
                        continue;
                    }
                    let pi = rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("pelvis")).unwrap_or(0);
                    match ragdolls.extra_pose(a.id, dt) {
                        Some(w) if w.len() > pi => {
                            let r = &mut a.rag123;
                            let pel = w[pi].w_axis.truncate();
                            let sp = r.last_pel.map_or(0.0, |p| (pel - p).length() / dt.max(1e-4));
                            r.still = if r.last_pel.is_some() && sp < 0.35 { r.still + dt } else { 0.0 };
                            r.last_pel = Some(pel);
                            let mut model = r.model;
                            model.w_axis = (pel - Vec3::Y * 0.9).extend(1.0);
                            r.global = crate::peds::rag_global(model, &w);
                            r.model = model;
                            r.t += dt;
                            let np148 = Vec3::new(pel.x, a.pos.y, pel.z);
                            a.pos = if wallout148_on() { wall_clamp148(phys, a.pos, np148, &a.name) } else { np148 }; // look148 WALLOUT148 (#244)
                            if r.t >= 4.0 || (r.t >= 1.0 && r.still >= 0.35 && !ragdolls.car_near141(pel)) { // car141: no get-up under a moving car
                                ragdolls.extra_stop(a.id);
                                let (g, m, t) = (std::mem::take(&mut r.global), r.model, r.t);
                                a.rag123 = Default::default();
                                if crate::corpse188::on() { a.rag123.last_global.clone_from(&g); a.rag123.last_model = m; }
                                if let Some(gy) = phys.raycast_static(pel + Vec3::Y * 0.5, Vec3::NEG_Y, 3.0).map(|h| h.point.y) { a.pos.y = gy; }
                                if wallout148_on() { a.pos = wall_push148(phys, a.pos, &a.name); } // look148 WALLOUT148 (#244)
                                if let Some((pl, hd, fy)) = body114(rig, &g) { a.hs114 = Some((m.transform_point3(pl), m.transform_vector3(hd - pl), fy)); a.kd_pending114 = true; }
                                self.fall126.remove(&a.id);
                                log::info!("carhit139: {} ragdoll at rest after {t:.1} s at ({:.1},{:.1},{:.1}) -> get-up", a.name, a.pos.x, a.pos.y, a.pos.z);
                            }
                        }
                        _ => { ragdolls.extra_stop(a.id); crate::corpse188::reset(&mut a.rag123); log::info!("carhit139: {} ragdoll dropped -> fall clip", a.name); }
                    }
                    continue;
                }
            }
            if a.alive { if a.rag123.tried { crate::corpse188::reset(&mut a.rag123); } continue; }
            let Some(c) = self.chars.get(&key(&a.preset)) else { continue };
            let rig = &c.ch.rig;
            let r = &mut a.rag123;
            if !r.tried {
                r.tried = true;
                if r.last_global.len() != rig.bones.len() || a.dead_t > 0.3 || a.in_car { if crate::corpse188::on() { r.global.clear(); } continue; }
                let kill140 = KILL140.lock().ok().and_then(|mut q| q.iter().position(|e| e.0 == a.id).map(|i| q.remove(i)));
                if let Some((_, throw, at)) = kill140 { /* car140 CARHIT140 (#201a): run over -> car-hit ragdoll at the pushed-out spot (was: bullet-kind death ragdoll at chest height from the pose inside the car box -> body under / behind the car) */
                    let mut model = r.last_model;
                    model.w_axis = Vec3::new(at.x, model.w_axis.y, at.z).extend(1.0);
                    let low = r.last_global.iter().map(|m| (model * *m).w_axis.y).fold(f32::INFINITY, f32::min);
                    let base = model.w_axis.truncate();
                    if let Some(gy) = phys.raycast_static(base + Vec3::Y * 0.8, Vec3::NEG_Y, 4.0).map(|h| h.point.y) && low.is_finite() { model.w_axis.y += (gy + 0.12 - low).max(0.0); }
                    let sp = throw.with_y(0.0).length();
                    let d = throw.with_y(0.0).normalize_or_zero();
                    let half = (6.0 + sp).clamp(8.0, 26.0);
                    if ragdolls.extra_start92(a.id, rig, phys, model, &r.last_global, throw, 0.55, base + d * (half - 6.0), half, crate::corpse188::slots()) {
                        r.live = true; r.model = model; r.global = r.last_global.clone();
                        log::info!("carhit140: {} run over -> car-hit death ragdoll {:.1?}", a.name, throw);
                        continue;
                    }
                    log::info!("carhit140: {} run over -> no ragdoll slot, old death ragdoll", a.name);
                }
                let mut imp = r.hit_dir * crate::mission::gunai123::RAG_PUSH123 + Vec3::Y * 0.6;
                // as bike53: lift the start pose so the lowest bone clears the ground (bodies starting inside the ground blow apart)
                let mut model = r.last_model;
                if let Some((p131, d131)) = rag131_at() { /* phys131 QA only (STILWATER_RAG131_AT=x,y,z,dx,dz): the death happens at a set spot, pushed along (dx,dz) */
                    model.w_axis = p131.extend(1.0); imp = d131 * crate::mission::gunai123::RAG_PUSH123 + Vec3::Y * 0.6;
                    log::info!("phys131 rag131 QA: {} death moved to {:.1?} push {:.1?}", a.name, p131, imp);
                } else if std::env::var("STILWATER_RAG131_AT").is_ok_and(|v| v.trim() == "wall") { /* phys131 QA only: nearest wall within 4 m -> die 0.45 m from it, thrown into it */
                    let base = model.w_axis.truncate();
                    let best = (0..16).filter_map(|k| { let t = k as f32 * std::f32::consts::TAU / 16.0; let d = Vec3::new(t.sin(), 0.0, t.cos());
                        phys.raycast_static(base + Vec3::Y * 1.0, d, 4.0).filter(|h| h.normal.y.abs() < 0.5).map(|h| (h.distance, d)) }).min_by(|x, y| x.0.total_cmp(&y.0));
                    if let Some((dist, d)) = best { model.w_axis = (base + d * (dist - 0.45).max(0.0)).extend(1.0); imp = d * crate::mission::gunai123::RAG_PUSH123 * 1.5 + Vec3::Y * 0.6;
                        log::info!("phys131 rag131 QA: {} dies {:.2} m from a wall at {:.1?} thrown into it {:.1?}", a.name, (dist - 0.45).max(0.0), model.w_axis.truncate(), imp); }
                }
                let low = r.last_global.iter().map(|m| (model * *m).w_axis.y).fold(f32::INFINITY, f32::min);
                let base = model.w_axis.truncate();
                if let Some(gy) = phys.raycast_static(base + Vec3::Y * 0.8, Vec3::NEG_Y, 4.0).map(|h| h.point.y) && low.is_finite() {
                    let lift = (gy + 0.12 - low).max(0.0);
                    model.w_axis.y += lift;
                }
                if ragdolls.extra_start(a.id, rig, phys, model, &r.last_global, imp) {
                    r.live = true;
                    r.model = model;
                    r.global = r.last_global.clone();
                    log::info!("deathrag123: {} killed -> ragdoll (push {:.1?}, start lifted {:.2} m)", a.name, imp, model.w_axis.y - r.last_model.w_axis.y);
                } else {
                    log::info!("deathrag123: {} killed -> no ragdoll slot / rig, death clip", a.name);
                    if crate::corpse188::on() {
                        if crate::corpse188::upright(rig, &r.last_global) { r.global.clear(); a.yaw = crate::corpse188::fall_yaw(phys, a.pos, a.yaw); } // not backwards into a wall
                        else { r.global = r.last_global.clone(); r.model = r.last_model; log::info!("corpse188: {} killed while down -> stays as he lies", a.name); }
                    }
                }
                continue;
            }
            if !r.live && crate::ragdoll::corpse141_on() && !a.in_car && r.global.len() == rig.bones.len() { // car141b CORPSE141 (#201): a car reaches the resting corpse -> ragdoll again
                let pi = rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("pelvis")).unwrap_or(0);
                let pel = (r.model * r.global[pi]).w_axis.truncate();
                crate::blood176::body(0x1_0000_0000 + a.id, pel); // blood176: pool (Gore Extra)
                let hit150 = ragdolls.corpse_hit141(pel); /* life150 FLOAT150 (#223): or it hangs in the air (car / prop under it gone) */
                let float150 = hit150.is_none() && ragdolls.corpse_float150(a.id, phys, pel);
                if let Some(v) = hit150.or(float150.then_some(Vec3::ZERO)) {
                    let throw = if float150 { Vec3::ZERO } else { Vec3::new(v.x, 0.0, v.z) * 0.6 + Vec3::Y * 1.0 };
                    let base = r.model.w_axis.truncate();
                    let half = (6.0 + v.length()).clamp(8.0, 26.0);
                    let d = throw.with_y(0.0).normalize_or_zero();
                    let (m0, g0) = (r.model, r.global.clone());
                    if ragdolls.extra_start92(a.id, rig, phys, m0, &g0, throw, 0.55, base + d * (half - 6.0), half, crate::corpse188::slots()) {
                        r.live = true; r.t = 0.0; r.still = 0.0; r.last_pel = None; r.anchor131 = None;
                        ragdolls.note_corpse141(&a.name, pel, v);
                    }
                }
            }
            if !r.live { continue; }
            let pi = rig.bones.iter().position(|b| b.name.eq_ignore_ascii_case("pelvis")).unwrap_or(0);
            match ragdolls.extra_pose(a.id, dt) {
                Some(w) if w.len() > pi => {
                    let pel = w[pi].w_axis.truncate();
                    let sp = r.last_pel.map_or(0.0, |p| (pel - p).length() / dt.max(1e-4));
                    r.still = if r.last_pel.is_some() && sp < 0.35 { r.still + dt } else { 0.0 };
                    r.last_pel = Some(pel);
                    let mut model = r.model;
                    model.w_axis = (pel - Vec3::Y * 0.9).extend(1.0);
                    r.global = crate::peds::rag_global(model, &w);
                    r.model = model;
                    a.pos = Vec3::new(pel.x, a.pos.y.min(pel.y), pel.z);
                    if crate::mission::gunai123::qa_on() { if let Ok(mut q) = crate::mission::gunai123::QA_RAG123.lock() { *q = Some(pel); } crate::mission::gunai123::QA_RAGLIVE123.store(true, std::sync::atomic::Ordering::Relaxed); }
                    r.t += dt;
                    let jit131 = crate::ragdoll::jit131_rest(&mut r.anchor131, pel, r.t, crate::ragdoll::JIT131_MIN_T); /* phys131 JIT131 (#155): jittering in place = at rest */
                    if r.t >= 6.0 || (!ragdolls.car_near141(pel) && ((r.t >= 1.4 && r.still >= 0.35) || jit131)) { // car141: a moving car on the body keeps it a body
                        ragdolls.extra_stop(a.id);
                        r.live = false;
                        log::info!("deathrag123: {} ragdoll at rest after {:.1} s{} pelvis ({:.1},{:.1},{:.1})", a.name, r.t, if jit131 && !(r.t >= 1.4 && r.still >= 0.35) { " (phys131 jit131: pelvis still, bodies moving)" } else { "" }, pel.x, pel.y, pel.z);
                    }
                }
                other => { log::info!("deathrag123: {} ragdoll dropped after {:.2} s (pose {:?} bones, pelvis idx {pi})", a.name, r.t, other.map(|w| w.len())); r.live = false; ragdolls.extra_stop(a.id);
                    if crate::corpse188::on() && crate::corpse188::upright(rig, &r.global) { r.global.clear(); a.dead_t = 0.0; } } // not frozen on his feet: death clip
            }
        }
    }

    /// NPC bodies, plus `gun` (the pistol model) in the hand of the living ones.
    pub(crate) fn instances178<'a>(&'a self, gun: Option<&'a GpuModel>, models: &'a HashMap<String, (GpuModel, Vec3)>) -> Vec<EntityInstance<'a>> { // mis178 NPCGUN178
        self.instances_arm178(gun, None, Some(models))
    }
    pub fn instances<'a>(&'a self, gun: Option<&'a GpuModel>) -> Vec<EntityInstance<'a>> {
        self.instances_sr2_44(gun, None)
    }

    /// sr2peds44: posed actors (id, SR1 preset, SR1 rig, palette, position) for SR2 role bodies.
    pub(crate) fn posed44(&self) -> impl Iterator<Item = (u64, &str, &sr_anim::Rig, &[Mat4], Vec3)> + '_ {
        self.list.iter().filter(|a| !a.in_car && !a.palette.is_empty() && !self.hid139(a)).filter_map(|a| self.chars.get(&key(&a.preset)).map(|c| (a.id, a.preset.as_str(), &c.ch.rig, a.palette.as_slice(), a.pos)))
    }

    /// sr2peds44: like `instances`, an actor the SR2 role layer draws (sr2_peds::push_actor) skips its SR1 models.
    pub(crate) fn instances_sr2_44<'a>(&'a self, gun: Option<&'a GpuModel>, sr2: Option<&'a crate::sr2_peds::Sr2Peds>) -> Vec<EntityInstance<'a>> {
        self.instances_arm178(gun, sr2, None)
    }
    fn instances_arm178<'a>(&'a self, gun: Option<&'a GpuModel>, sr2: Option<&'a crate::sr2_peds::Sr2Peds>, arms: Option<&'a HashMap<String, (GpuModel, Vec3)>>) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        for a in self.list.iter().filter(|a| !a.in_car || (car128_on() && car128::mode(a.id) == 1)) { // mission21: riding in the player's car // follow128: + visible in the car
            if self.hid139(a) { continue; } // tss139 HIDE139 (#195)
            let gun = arms.and_then(|m| m.get(&self.arm178.get(&a.id)?.name)).map(|m| &m.0).or(gun); // mis178 NPCGUN178
            let Some(c) = self.chars.get(&key(&a.preset)) else { continue };
            if a.palette.is_empty() {
                continue;
            }
            let p128 = if car128_on() { car128::pose(a.id).map(|p| p.3) } else { None }; // follow128 CAR128: car-space body (seat / door)
            if let Some(t) = p128 && std::env::var("STILWATER_DRV139_DIAG").is_ok_and(|v| v.trim() == "1") { /* car139 #157 diag (env only) */
                static T139: std::sync::Mutex<Vec<(u64, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
                if let Ok(mut l) = T139.lock() && l.iter().find(|e| e.0 == a.id).is_none_or(|e| e.1.elapsed().as_secs_f32() > 2.0) {
                    l.retain(|e| e.0 != a.id); l.push((a.id, std::time::Instant::now()));
                    let pal = a.palette.iter().map(|m| m.w_axis.truncate().length()).fold(0.0f32, f32::max);
                    log::info!("drv139 draw: {} in_car {} models {} palette {} (max bone offset {pal:.2}) at {:.2?} pose {:?}", a.name, a.in_car, c.models.len(), a.palette.len(), t.w_axis.truncate(), car128::pose(a.id).map(|p| (p.0, p.1)));
                }
            }
            let p128 = p128.map(|t| { let l = std::env::var("STILWATER_DRV139_LIFT").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0); if l != 0.0 && !a.follow { Mat4::from_translation(Vec3::Y * l) * t } else { t } }); // car139 #157 diag (env only): lift seated NPCs
            if let Some(t) = p128 { for model in &c.models { out.push(EntityInstance { model, transform: t, palette: Some(&a.palette), paint: [1.0; 3] }); } continue; }
            let t = if (!a.alive || (a.rag123.live && carhit139_on())) && !a.rag123.global.is_empty() { a.rag123.model } else { Mat4::from_rotation_translation(Quat::from_rotation_y(a.yaw), a.pos) }; // deathrag123
            if let Some(s) = sr2 && s.push_actor(a.id, t, &mut out) {
                if let (Some(g), Some(m)) = (a.gun, gun) { out.push(EntityInstance { model: m, transform: g, palette: None, paint: [1.0; 3] }); }
                continue;
            }
            for model in &c.models {
                out.push(EntityInstance { model, transform: t, palette: Some(&a.palette), paint: [1.0; 3] });
            }
            if let (Some(g), Some(m)) = (a.gun, gun) {
                out.push(EntityInstance { model: m, transform: g, palette: None, paint: [1.0; 3] });
            }
        }
        out
    }
}

/// play17: per-bone blend of two model-space poses.
fn blend_global(a: &[Mat4], b: &[Mat4], w: f32) -> Vec<Mat4> {
    if w <= 0.0 {
        return a.to_vec();
    }
    if w >= 1.0 {
        return b.to_vec();
    }
    a.iter()
        .zip(b)
        .map(|(ma, mb)| {
            let (sa, ra, ta) = ma.to_scale_rotation_translation();
            let (sb, rb, tb) = mb.to_scale_rotation_translation();
            Mat4::from_scale_rotation_translation(sa.lerp(sb, w), ra.slerp(rb, w), ta.lerp(tb, w))
        })
        .collect()
}

/// play17: thug attacks = the retail unarmed openers (melee.xtbl + GML1
/// Default group, the same book the player uses) + GML1 flinch clips.
fn fight_clips(assets: &sr_character::Assets) -> FightClips {
    let mut out = FightClips::default();
    if car128::car128_on() { // follow128 CAR128 (#62): party member door / seat clips
        for clip in car128::CLIPS128 {
            match assets.anim(clip) {
                Ok(a) => out.car128.push((clip.to_string(), a)),
                Err(e) => log::warn!("follow128 car128: clip {clip}: {e}"),
            }
        }
        log::info!("follow128 car128: {} of {} clips loaded", out.car128.len(), car128::CLIPS128.len());
    }
    // police40: GML1_Vehicles 'vehicle open door' / 'vehicle enter' clips for officers boarding their car.
    for clip in ["gml1_dr_open_out", "gml1_dr_getin_med", "gml1_pa_open_out", "gml1_pa_getin_med", "gml1_bs_sd_situ_ssh", "gml1_bs_sd_situ_bsh"] { // act178: + the hand-over pair (gml1.xtbl sit Deal / React Drugs)
        match assets.anim(clip) {
            Ok(a) => out.enter40.push((clip.to_string(), a)),
            Err(e) => log::warn!("police40: enter clip {clip}: {e}"),
        }
    }
    // kd114: retail GML1 get-up (ped_react: PML1.xtbl 2108-2144 fall / get-up; GML1_FL_BK_Getup on the back, GML1_FL_FR_Getup face down)
    if kd114_on() {
        for (clip, back) in [("gml1_fl_bk_getup", true), ("gml1_fl_fr_getup", false)] {
            match assets.anim(clip) {
                Ok(a) => out.getup114.push((back, a)),
                Err(e) => log::warn!("kd114: get-up clip {clip}: {e}"),
            }
        }
        if whipkd126_on() { // mission126 #137: retail fall clip (combat.rs DEATH_CLIPS / bike_traffic knockdown use the same GML1 clip)
            match assets.anim("gml1_fl_bk") { Ok(a) => out.fall126 = Some(a), Err(e) => log::warn!("whipkd126: fall clip gml1_fl_bk: {e}") }
        }
    }
    out.gun123 = crate::mission::gunai123::load(assets); // gunai123 (#113)
    let book = match (assets.tables.get("melee"), assets.tables.get("GML1")) {
        (Ok(m), Ok(g)) => crate::melee::MeleeBook::from_tables(&m, &g),
        _ => {
            log::warn!("play17: melee.xtbl / GML1 missing - thugs punch without clips");
            return out;
        }
    };
    for name in ["punch1r", "punch1l", "punch2r", "punch2l", "punch_move_r", "punch_move_l"] { // npc152: + the retail running punch
        let Some(m) = book.moves.get(name) else { continue };
        match assets.anim(&m.clip) {
            Ok(anim) => out.moves.push(FightMove { name: name.into(), anim, impact: m.impact.0, player_damage: m.player_damage, knockdown: m.knockdown }),
            Err(e) => log::warn!("play17: clip {} ({name}): {e}", m.clip),
        }
    }
    // Retail GML1 Default 'flinch melee front high/low', 'back high/low'
    // (s17-thug_melee_review: GML1.xtbl:3309-3438).
    for (clip, back) in [("gml1_mc_rd_flnch_frn", false), ("gml1_mc_rd_flnch_stm", false), ("gml1_mc_rd_flnch_bhh", true), ("gml1_mc_rd_flnch_bhl", true)] {
        match assets.anim(clip) {
            Ok(a) if back => out.flinch_back.push(a),
            Ok(a) => out.flinch.push(a),
            Err(e) => log::warn!("play17: flinch {clip}: {e}"),
        }
    }
    let idx = |n: &str| out.moves.iter().position(|m| m.name == n);
    out.combo = out.moves.iter().map(|m| match m.name.as_str() { "punch1r" => idx("punch2r"), "punch1l" => idx("punch2l"), _ => None }).collect();
    for m in &out.moves {
        log::info!("play17: thug move {} impact {:.2}s player dmg {:.0} kd {} dur {:.2}", m.name, m.impact, m.player_damage, m.knockdown, m.anim.duration());
    }
    out
}

/// Background thread: the death clip, then every requested preset.
fn loader(dir: PathBuf, rx: Receiver<String>, tx: Sender<Msg>) {
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => {
            log::error!("mission: cannot open {}: {e}", dir.display());
            return;
        }
    };
    let assets = sr_character::Assets::from_packset(packs);
    if let Some(d) = crate::combat::DEATH_CLIPS.iter().find_map(|n| assets.anim(n).ok())
        && tx.send(Msg::Death(d)).is_err()
    {
        return;
    }
    if tx.send(Msg::Melee(Box::new(fight_clips(&assets)))).is_err() {
        return; // play17
    }
    while let Ok(preset) = rx.recv() {
        let msg = match load_char(&assets, &preset) {
            Ok(c) => Msg::Char(preset, Box::new(c)),
            Err(e) => {
                log::warn!("mission: npc {preset}: {e}");
                Msg::Failed(preset)
            }
        };
        if tx.send(msg).is_err() {
            return;
        }
    }
}

/// run115 (#18): tss01 / unarmed mission fighters RUN in at the player (retail: attack("tss01_thugN", "#PLAYER#"), USER: retail thugs
/// run at you) at the GML1 run clip's root speed (gml1_bs_run 4.50 m/s VERIFIED, stilwater-move VERIFIED_RUN_ROOT_SPEED_MPS) and
/// walk only the last RUN115_SLOW m (GUESSED). Was: 3.4 m/s beyond 4 m, walk 1.4 m/s inside 4 m. STILWATER_RUN115=0 = old.
fn run115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RUN115").as_deref() != Ok("0"))
}
const RUN_RETAIL115: f32 = stilwater_move::sr1::VERIFIED_RUN_ROOT_SPEED_MPS;
const RUN115_SLOW: f32 = 1.8;

/// follow115 (#19): followers keep up with a running / sprinting player and do not walk through walls.
/// Speeds = the SR1 player clip root speeds (VERIFIED walk 1.11 / run 4.50 / sprint 10.59 m/s); gait thresholds GUESSED
/// (retail has no follower distances in gameplay_constants.xtbl, follow92). Walls: knee + chest rays against the static city,
/// slide along the wall; around corners the follower walks the player's own footpath (trail). STILWATER_FOLLOW115=0 = old.
fn follow115_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOLLOW115").as_deref() != Ok("0"))
}
static TRAIL115: std::sync::Mutex<std::collections::VecDeque<Vec3>> = std::sync::Mutex::new(std::collections::VecDeque::new());
static STUCK115: std::sync::Mutex<Vec<(u64, f32)>> = std::sync::Mutex::new(Vec::new());
fn trail_push115(p: Vec3) {
    let Ok(mut t) = TRAIL115.lock() else { return };
    if let Some(l) = t.back() { if l.distance(p) > 25.0 { t.clear(); } else if l.distance(p) < 0.8 { return; } } // teleport -> new trail
    t.push_back(p);
    while t.len() > 120 { t.pop_front(); }
}
/// follow115: thigh (0.8 m, over stairs / kerbs) + chest clear from `a` to `b` (static city).
fn clear115(phys: &sr_physics::PhysicsWorld, a: Vec3, b: Vec3) -> bool {
    [0.8f32, 1.4].iter().all(|&h| {
        let (o, e) = (a + Vec3::Y * h, b + Vec3::Y * h);
        let d = e - o;
        let len = d.length();
        len < 0.05 || phys.raycast_static(o, d / len, len).is_none_or(|x| x.distance <= 0.01)
    })
}
/// follow115: where to walk: the player if in clear line, else the newest trail point in clear line (at most 24 ray pairs).
fn follow_target115(phys: &sr_physics::PhysicsWorld, pos: Vec3, ppos: Vec3) -> Vec3 {
    if clear115(phys, pos, ppos) { return ppos; }
    let Ok(t) = TRAIL115.lock() else { return ppos };
    let n = t.len();
    let step = (n / 24).max(1);
    let mut i = n;
    while i > 0 {
        i = i.saturating_sub(step);
        let p = t[i];
        if (p - pos).length() < 0.6 { continue; }
        if clear115(phys, pos, p) { return p; }
        if i == 0 { break; }
    }
    ppos
}
/// run115 / follow115: one log line per actor per second.
fn log115(id: u64, dt: f32) -> bool {
    static T: std::sync::Mutex<Vec<(u64, f32)>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut t) = T.lock() else { return false };
    let i = match t.iter().position(|e| e.0 == id) { Some(i) => i, None => { t.push((id, 1.0)); t.len() - 1 } };
    t[i].1 += dt;
    if t[i].1 >= 1.0 { t[i].1 = 0.0; true } else { false }
}
/// follow115: gait speed for a follower `flat` m from the player moving at `pspeed` m/s.
fn follow_gait115(flat: f32, pspeed: f32) -> f32 {
    use stilwater_move::sr1::{VERIFIED_RUN_ROOT_SPEED_MPS as R, VERIFIED_SPRINT_ROOT_SPEED_MPS as S, VERIFIED_WALK_ROOT_SPEED_MPS as W};
    if flat > 14.0 || (flat > FOLLOW_RUN && pspeed > R + 0.5) { S } // player sprints away / far behind: sprint
    else if flat > FOLLOW_RUN || pspeed > 2.5 { R } // player runs: run
    else { W }
}
/// play120 GAIT120 (#81): STILWATER_GAIT120=0 = old follow_gait115 (flipped sprint 10.59 / run 4.50 every frame at the
/// 6 m FOLLOW_RUN line while the player sprinted: each flip restarted the clip at t 0, USER log 15:23:38 / 17:03:05).
fn gait120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GAIT120").map_or(true, |v| v.trim() != "0"))
}
static GAIT120: std::sync::Mutex<Vec<(u64, u8, f32)>> = std::sync::Mutex::new(Vec::new());
/// play120 GAIT120: same gaits / retail root speeds as follow_gait115, but with hysteresis (GUESSED bands: leave sprint
/// below 4 m unless the player still sprints, enter sprint from run beyond 7 m, leave run below 4 m) and a 0.5 s minimum
/// hold per gait (GUESSED), so the Locomotion clip is not restarted every frame.
fn follow_gait120(id: u64, flat: f32, pspeed: f32, dt: f32) -> f32 {
    use stilwater_move::sr1::{VERIFIED_RUN_ROOT_SPEED_MPS as R, VERIFIED_SPRINT_ROOT_SPEED_MPS as S, VERIFIED_WALK_ROOT_SPEED_MPS as W};
    let Ok(mut g) = GAIT120.lock() else { return follow_gait115(flat, pspeed) };
    let i = match g.iter().position(|e| e.0 == id) { Some(i) => i, None => { g.push((id, 0, 1.0)); g.len() - 1 } };
    let (cur, hold) = (g[i].1, g[i].2 + dt.max(0.0));
    let sprinting = pspeed > R + 0.5;
    let want = match cur {
        2 => if flat > 8.0 || (flat > 4.0 && sprinting) { 2 } else if flat > 4.0 || pspeed > 1.5 { 1 } else { 0 },
        1 => if flat > 14.0 || (flat > FOLLOW_RUN + 1.0 && sprinting) { 2 } else if flat > 4.0 || pspeed > 1.5 { 1 } else { 0 },
        _ => if flat > 14.0 || (flat > FOLLOW_RUN && sprinting) { 2 } else if flat > FOLLOW_RUN || pspeed > 2.5 { 1 } else { 0 },
    };
    g[i] = if want != cur && hold >= 0.5 { (id, want, 0.0) } else { (id, cur, hold) };
    // sprint: match the player's pace (close in / drop back round 5 m) inside the sprint clip band (Locomotion sprint
    // above 7 m/s, entities.rs), so a player who sprints slower than the reported speed (turns) is not overrun -> no
    // sprint/run cycling either (GUESSED gain 1.5 /s and band 7.5 .. 1.1 x sprint root speed).
    if g[i].1 == 2 { return (pspeed.max(R) + 1.5 * (flat - 5.0)).clamp(7.5, S * 1.1); }
    [W, R, S][g[i].1 as usize]
}
/// play120 CLIMB120 (#80): STILWATER_CLIMB120=0 = old follow_target115 (skipped the reached wall-foot trail point and walked
/// back to older points, then forward again: the USER's 'runs back and forth' after the player jumped a wall).
fn climb120_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CLIMB120").map_or(true, |v| v.trim() != "0"))
}
/// play120 CLIMB120: follow_target115 + dead end. The newest trail point in clear line already reached (< 0.6 m) while the
/// next newer one is not in clear line = the player went over something (trail_push115 records ground points only, a
/// climb / jump leaves a gap) -> (that point, Some(first trail point past it) = where to land).
fn follow_target120(phys: &sr_physics::PhysicsWorld, pos: Vec3, ppos: Vec3) -> (Vec3, Option<Vec3>) {
    if clear115(phys, pos, ppos) { return (ppos, None); }
    let Ok(t) = TRAIL115.lock() else { return (ppos, None) };
    let n = t.len();
    let step = (n / 24).max(1);
    let mut i = n;
    while i > 0 {
        i = i.saturating_sub(step);
        let p = t[i];
        if clear115(phys, pos, p) {
            if (p - pos).length() >= 0.6 { return (p, None); }
            // reached it: walk on to the next newer point if it is in clear line (coarse step skipped it)
            if let Some(q) = t.iter().skip(i + 1).find(|q| q.distance(pos) >= 0.6) {
                if clear115(phys, pos, *q) { return (*q, None); }
                return (p, Some(*q));
            }
            return (p, Some(ppos));
        }
        if i == 0 { break; }
    }
    (ppos, None)
}
static DEAD120: std::sync::Mutex<Vec<(u64, f32)>> = std::sync::Mutex::new(Vec::new());
/// play120 CLIMB120: Some(landing) once a follower stood 0.8 s (GUESSED) at a dead end (`land` = None resets).
fn dead_end120(id: u64, land: Vec3, dt: f32) -> Option<Vec3> {
    let Ok(mut d) = DEAD120.lock() else { return None };
    let i = match d.iter().position(|e| e.0 == id) { Some(i) => i, None => { d.push((id, 0.0)); d.len() - 1 } };
    d[i].1 += dt.max(0.0);
    if d[i].1 >= 0.8 { d[i].1 = 0.0; return Some(land); }
    None
}
fn dead_reset120(id: u64) {
    if let Ok(mut d) = DEAD120.lock() && let Some(e) = d.iter_mut().find(|e| e.0 == id) { e.1 = 0.0; }
}

// ---- loot125 (s125 #133 / #129) ----
/// loot125 #133: killed armed NPCs drop their weapon (STILWATER_DROP125=0 = old: nothing).
pub fn drop125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DROP125").map_or(true, |v| v.trim() != "0"))
}
/// mission126 #141: Saints allies run at an out-of-range rival target (STILWATER_ALLY126=0 = old: stand until it is within range).
pub fn ally126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALLY126").map_or(true, |v| v.trim() != "0"))
}
/// mission126 #137: pistol-whipped mission actors fall (retail gml1_fl_bk) before lying (STILWATER_WHIPKD126=0 = old snap).
/// cops147 WHIPRAG147 (#243, default ON, =0 old): pistol-whipped mission actors ragdoll like ambient peds.
pub fn whiprag147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHIPRAG147").map_or(true, |v| v.trim() != "0"))
}
pub fn whipkd126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHIPKD126").map_or(true, |v| v.trim() != "0"))
}
const SEEK126: f32 = 60.0; // mission126: GUESSED reach of a Saint's charge
const FIRE126: f32 = 25.0; // mission126: GUESSED - a charging Saint opens fire on his attack(npc, npc) target from here (ALLY125: 45 m)
/// vk154 CIV154 (#285): STILWATER_CIV154=0 = old (every mission NPC draws the pistol and can turn on the player).
pub fn civ154_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CIV154").map_or(true, |v| v.trim() != "0"))
}

/// CIV154: an unarmed civilian mission character: cts `+Team` 'Civilian' (VERIFIED vk01.cts: the three hostages are team
/// Civilian, NeverTurnOnPlayer, 'always cower when attacked', no +Item), or no +Team and a character.xtbl body of team
/// Civilian (VERIFIED: every PD_ body but the mascot, the strippers, paparazzi, loan sharks, EMT). A `+Item` or
/// AttackPlayerOnSight = armed as before (vk02_van_driver beretta, vk09_gat2 bat).
/// Gang / police / Saints bodies without +Item get their weapon from spawn_info_ranks.xtbl in retail: unchanged.
pub fn civilian154(team: Option<&str>, char_type: &str, item: bool, attack_on_sight: bool) -> bool {
    if item || attack_on_sight { return false; }
    let c = char_type.trim().to_ascii_lowercase();
    match team {
        // a gang body on team Civilian (tss01 spectators, wr02_$c000) keeps its gang rank's weapon
        Some(t) => t == "civilian" && !["vk_", "lc_", "wr_", "ts_", "lw_"].iter().any(|p| c.starts_with(p)),
        None => (c.starts_with("pd_") && c != "pd_w_m_mascot-01") || ["stripper", "ac_w_m_paparrazi", "ac_w_m_escort-papparraz", "ac_w_m_loan", "lw_x_f_emt", "lw_x_m_emt"].iter().any(|p| c.starts_with(p)),
    }
}

#[cfg(test)]
#[test]
fn civ154_stays_calm_until_armed() {
    for civ in [false, true] {
        let mut m = Actors::new(None);
        m.spawn("ho", "PD_X_F_GenericYoung-03#Aisha", "g", Vec3::new(3.0, 0.0, 0.0), 0.0, None, false);
        m.spawn("guard", "VK_X_M_Thug1-01", "g", Vec3::ZERO, 0.0, None, true);
        let (ho, guard) = (m.list[0].id, m.list[1].id);
        if civ { m.civ154.insert(ho); }
        m.on_hit(guard, true, Vec3::new(0.0, 0.0, 9.0)); // the player kills the guard next to her
        m.on_hit(ho, false, Vec3::new(0.0, 0.0, 9.0)); // and hits her
        assert_eq!(m.list[0].aware, !civ); // old: she turned on the player (red radar dot, pistol)
        m.on_hit(ho, true, Vec3::ZERO);
        assert!(!m.drops125.iter().any(|d| d.2 == ho) || !civ); // no pistol at her body
    }
}

#[cfg(test)]
#[test]
fn civ154_rule() {
    assert!(civilian154(Some("civilian"), "PD_W_F_HO-01", false, false)); // vk01 hostages
    assert!(civilian154(None, "PD_B_M_Bouncer-01", false, false)); // tss03 bus driver
    assert!(!civilian154(Some("civilian"), "AC_W_M_Paparrazi", true, true)); // vk02 van driver
    assert!(!civilian154(Some("vice lords"), "VK_B_M_Pimp", false, true)); // vk01 keyman
    assert!(!civilian154(None, "LW_X_M_Officer_01b", false, false)); // tss02 cops
    assert!(!civilian154(None, "LC_X_M_Killa1-01", false, false));
}

/// loot125 #129: NPC-vs-NPC attack orders are fought, Saints allies never turn on the player (STILWATER_ALLY125=0 = old).
pub fn ally125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALLY125").map_or(true, |v| v.trim() != "0"))
}

// ---- gang124 (s124 #113 / #96) -------------------------------------------------------------------------------------
/// mis178 NPCGUN178: count the shot of actor `id` in his burst, seconds to his next one.
fn arm_next178(bursts: &mut HashMap<u64, u32>, id: u64, arm: &crate::mission::npcgun178::Arm, r: f32) -> f32 {
    let n = bursts.entry(id).or_insert(0);
    *n += 1;
    let (t, more) = arm.next(*n, r);
    if !more { *n = 0; }
    t
}
/// ALLY124: nearest attacker of the player within ALLY_RANGE124 in clear line (static city) from `pos` -> (id, feet).
fn foe124(phys: &sr_physics::PhysicsWorld, foes: &[(u64, Vec3)], pos: Vec3) -> Option<(u64, Vec3)> {
    let mut c: Vec<(f32, u64, Vec3)> = foes.iter().map(|(id, p)| ((*p - pos).length(), *id, *p)).filter(|x| x.0 < homie188::range()).collect();
    c.sort_by(|a, b| a.0.total_cmp(&b.0));
    c.into_iter().take(3).find(|(_, _, p)| {
        let (o, e) = (pos + Vec3::Y * 1.4, *p + Vec3::Y * 1.3);
        if crate::los188::on() { return crate::los188::clear(phys, o, e); }
        let d = e - o;
        let l = d.length();
        l > 0.1 && phys.raycast_static(o, d / l, l).is_none_or(|h| h.distance >= l - 0.6)
    }).map(|(_, id, p)| (id, p))
}
/// ALLY124: stand, face the target in the retail ready stance, fire on the cooldown (shots resolved after the AI pass).
#[allow(clippy::too_many_arguments)]
fn ally_fire124(a: &mut Actor, tid: u64, tp: Vec3, gun_muzzle: Option<Vec3>, clips: &crate::mission::gunai123::GunClips, r1: f32, r2: f32, dt: f32, out: &mut Vec<(u64, Vec3, Vec3, bool, u64)>) {
    let to = Vec3::new(tp.x - a.pos.x, 0.0, tp.z - a.pos.z);
    if to.length() > 1e-3 { a.yaw = to.x.atan2(to.z); }
    a.speed = 0.0;
    a.g123.engaged = true;
    a.g123.mv = Vec3::ZERO;
    crate::mission::gunai123::qa_note_ally124(a.pos, tp); // QA camera only
    a.cooldown -= dt;
    if a.cooldown <= 0.0 && a.g123.can_fire(a.act.is_some()) {
        a.cooldown = homie188::gap(r1);
        let chest = a.pos + Vec3::Y * 1.4;
        let muzzle = a.gun.zip(gun_muzzle).map(|(g, m)| g.transform_point3(m)).unwrap_or(chest + Vec3::new(a.yaw.sin(), 0.0, a.yaw.cos()) * 0.45);
        let hit = r2 < homie188::chance(to.length());
        out.push((a.id, muzzle, tp + Vec3::Y * 1.2, hit, tid));
        crate::mission::gunai123::fired(&mut a.g123, clips, r2);
        if log115(a.id ^ 0xA11E, dt) { /* coord125: was 1.0 = logged every frame */ log::info!("ally124: {} fires at actor {tid} ({:.1} m)", a.name, to.length()); }
    }
}
/// play173 MOVEFIRE173 (#189 rest): STILWATER_MOVEFIRE173=0 = old (ready jog + fire up to 60 deg off the aim).
pub(crate) fn movefire173_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVEFIRE173").map_or(true, |v| v.trim() != "0"))
}
/// play137 #189 MOVEFIRE137: STILWATER_MOVEFIRE137=0 = old (a party member with a foe stood still and fired, then walked off with
/// the aim stance + fire overlay fading into the plain walk/run clip = upper and lower body fighting each other).
pub(crate) fn movefire137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVEFIRE137").map_or(true, |v| v.trim() != "0"))
}
/// play137 MOVEFIRE137: a following party member with a foe in range keeps following (the follow step already moved him from
/// `p0`). Not moving -> stand and fire (ALLY124). Moving -> aim at the foe and fire only when a retail move-and-fire leg clip fits the
/// move direction relative to the aim (gunai123::pose plays it: GML1 <wpn>_rd_walk / _bck / _lft / _rgt up to walk pace in any
/// direction, <wpn>_rd_jog forward only, VERIFIED names); no fitting clip (run/sprint pace sideways or backwards, sprint) -> he
/// does NOT shoot while he moves: plain locomotion, fire overlay dropped at once (USER s137 #189 rule).
#[allow(clippy::too_many_arguments)]
fn movefire137(a: &mut Actor, tid: u64, tp: Vec3, p0: Vec3, gun_muzzle: Option<Vec3>, clips: &crate::mission::gunai123::GunClips, r1: f32, r2: f32, dt: f32, out: &mut Vec<(u64, Vec3, Vec3, bool, u64)>) {
    let moved = Vec3::new(a.pos.x - p0.x, 0.0, a.pos.z - p0.z);
    if a.speed <= 0.05 || moved.length() < 1e-4 {
        ally_fire124(a, tid, tp, gun_muzzle, clips, r1, r2, dt, out);
        return;
    }
    let mv = moved.normalize();
    let aim = Vec3::new(tp.x - a.pos.x, 0.0, tp.z - a.pos.z).normalize_or_zero();
    let f = mv.dot(aim);
    let side = Vec3::new(-aim.z, 0.0, aim.x).dot(mv); /* gunai123 GANGWALK126 right */
    let k = if f.abs() >= side.abs() { if f >= 0.0 { 0 } else { 1 } } else if side < 0.0 { 2 } else { 3 };
    /* GUESSED pace limits: gunai123::pose plays the ready walk at <= 2.5 m/s (rate clamp 2x) and the ready jog forward only */
    // play173 MOVEFIRE173 (#189 rest, s138 LOOK: at ~4.5 m/s diagonal-forward he still fired): the retail ready jog (<wpn>_rd_jog) is a
    // straight-forward clip; f > 0.5 let it play up to 60 deg off the move (feet sliding sideways while he shoots). Now the jog fits
    // only within ~26 deg of the aim (f >= 0.9); faster diagonal moves hold fire. Angle GUESSED. STILWATER_MOVEFIRE173=0 = old.
    let jog_f = if movefire173_on() { 0.9 } else { 0.5 };
    let fits = (a.speed <= 2.5 && clips.walk[k].is_some()) || (f > jog_f && clips.jog.is_some() && a.speed <= 5.0);
    if log115(a.id ^ 0x0137_F1E, dt) { log::info!("movefire137: {} moving {:.2} m/s, move vs aim fwd {f:.2} side {side:.2} clip {} -> {}", a.name, a.speed, ["rd_walk", "rd_walk_bck", "rd_walk_lft", "rd_walk_rgt"][k], if fits { "aims + fires on the move" } else { "no fitting clip: holds fire" }); }
    if !fits {
        a.g123.engaged = false;
        crate::mission::gunai123::drop_fire137(&mut a.g123);
        return;
    }
    let sp = a.speed;
    ally_fire124(a, tid, tp, gun_muzzle, clips, r1, r2, dt, out); /* faces the foe, engaged, fires on the cooldown */
    a.speed = sp;
    a.g123.mv = mv;
}
/// gang124 QA: STILWATER_VAULT124_QA=1 - 3 s after a follower joined, find a low wall (0.7-1.8 m) next to the player, put the
/// player over it and the follower 2 m behind the player's old spot, camera high beside the wall (qa_cam116). QA env only.
pub(crate) static VQA_CAM124: std::sync::Mutex<Option<(Vec3, f32, f32)>> = std::sync::Mutex::new(None); /* verify127: pub(crate) for the DROP125_QA glow camera */
pub fn vault124_qa(actors: &mut Actors, player: &mut Player, camera: &mut sr_render::FlyCamera, dt: f32) {
    thread_local!(static T: std::cell::Cell<(f32, bool)> = const { std::cell::Cell::new((0.0, false)) });
    if !std::env::var("STILWATER_VAULT124_QA").is_ok_and(|v| v.trim() == "1") { return; }
    let Some(fname) = actors.list.iter().find(|a| a.alive && a.follow).map(|a| a.name.clone()) else { return };
    let (mut t, mut done) = T.with(|c| c.get());
    t += dt;
    if !done && t > 3.0 {
        done = true;
        let p = player.position();
        let found = {
            let phys = player.physics();
            let mut f = None;
            'dirs: for k in 0..32 {
                let a = k as f32 * std::f32::consts::TAU / 32.0;
                let dir = Vec3::new(a.sin(), 0.0, a.cos());
                let Some(h) = phys.raycast_static(p + Vec3::Y * 0.6, dir, 8.0).filter(|h| h.normal.y.abs() < 0.5 && h.distance > 0.5) else { continue };
                if phys.raycast_static(p + Vec3::Y * 2.3, dir, h.distance + 1.6).is_some() { continue; }
                let Some(top) = phys.raycast_static(p + dir * (h.distance + 0.15) + Vec3::Y * 4.0, Vec3::NEG_Y, 6.0).map(|x| x.point.y) else { continue };
                let rise = top - p.y;
                if !(0.7..=1.8).contains(&rise) { continue; }
                for extra in [1.2f32, 1.6, 2.0] {
                    let b = p + dir * (h.distance + extra);
                    if let Some(g) = phys.raycast_static(b + Vec3::Y * 3.0, Vec3::NEG_Y, 6.0).filter(|g| (g.point.y - p.y).abs() < 0.8 && g.point.y < top - 0.5) {
                        f = Some((dir, h.distance, rise, g.point));
                        break 'dirs;
                    }
                }
            }
            f
        };
        match found {
            Some((dir, d, rise, b)) => {
                super::Mission::teleport(player, camera, b + Vec3::Y * 0.1, (-dir.x).atan2(-dir.z));
                let fp = ground35(player.physics(), p - dir * 2.0).map_or(p - dir * 2.0, |h| h.point);
                if let Some(m) = actors.find_mut(&fname) { m.pos = fp; }
                let mid = p + dir * d;
                let side = Vec3::new(dir.z, 0.0, -dir.x);
                let cam = mid + side * 6.5 + Vec3::Y * 3.5;
                let look = mid + Vec3::Y * 0.6 - cam;
                if let Ok(mut c) = VQA_CAM124.lock() { *c = Some((cam, (-look.x).atan2(-look.z).to_degrees(), (look.y / look.length().max(1e-3)).asin().to_degrees())); }
                log::info!("vault124 QA: wall {:.1} m high {:.1} m from ({:.1},{:.1},{:.1}) -> player put over it at ({:.1},{:.1},{:.1}), follower {fname} at ({:.1},{:.1},{:.1})", rise, d, p.x, p.y, p.z, b.x, b.y, b.z, fp.x, fp.y, fp.z);
            }
            None => log::info!("vault124 QA: no low wall within 8 m of ({:.1},{:.1},{:.1})", p.x, p.y, p.z),
        }
    }
    T.with(|c| c.set((t, done)));
}
/// VAULT124: (id, from, to, t, dur, peak) of followers in a hop.
static HOP124: std::sync::Mutex<Vec<(u64, Vec3, Vec3, f32, f32, f32)>> = std::sync::Mutex::new(Vec::new());
/// VAULT124: per follower (id, seconds without progress, best distance to the player).
static VWAIT124: std::sync::Mutex<Vec<(u64, f32, f32)>> = std::sync::Mutex::new(Vec::new());
fn vault_wait124(id: u64, flat: f32, dt: f32) -> bool {
    let Ok(mut v) = VWAIT124.lock() else { return false };
    let i = match v.iter().position(|e| e.0 == id) { Some(i) => i, None => { v.push((id, 0.0, flat)); v.len() - 1 } };
    if flat < v[i].2 - 0.5 { v[i].1 = 0.0; v[i].2 = flat; return false; }
    v[i].1 += dt.max(0.0);
    if v[i].1 >= 1.5 { v[i].1 = 0.0; v[i].2 = flat; return true; }
    false
}
fn vault_reset124(id: u64) {
    if let Ok(mut v) = VWAIT124.lock() && let Some(e) = v.iter_mut().find(|e| e.0 == id) { e.1 = 0.0; e.2 = f32::MAX; }
}
/// VAULT124: start a hop from the follower's spot to `land` if the obstacle between is low (<= 2.2 m over his feet).
fn hop_start124(phys: &sr_physics::PhysicsWorld, a: &mut Actor, land: Vec3, clip: Option<&sr_anim::Anim>) -> bool {
    let down = |p: Vec3| phys.raycast_static(p, Vec3::NEG_Y, 8.0).filter(|h| h.distance > 0.01).map(|h| h.point.y);
    let Some(top) = crate::mission::gunai123::top124(&down, a.pos, land) else { return false };
    let rise = top - a.pos.y;
    if rise > 2.2 || land.y - a.pos.y > 2.2 {
        log::info!("vault124: {} obstacle {:.1} m high -> no hop", a.name, rise);
        return false;
    }
    let flat = Vec3::new(land.x - a.pos.x, 0.0, land.z - a.pos.z).length();
    let peak = (top + 0.35 - 0.5 * (a.pos.y + land.y)).max(0.3);
    let dur = (0.45 + 0.06 * flat + 0.12 * peak).clamp(0.55, 1.1);
    if flat > 1e-3 { a.yaw = (land.x - a.pos.x).atan2(land.z - a.pos.z); }
    if let Some(c) = clip { a.act = Some(Act { anim: c.clone(), t: 0.0, strike: None, hit: false }); }
    log::info!("vault124: {} hops {:.1} m over a {:.1} m obstacle ({:.1},{:.1},{:.1}) -> ({:.1},{:.1},{:.1}) in {:.2} s", a.name, flat, rise, a.pos.x, a.pos.y, a.pos.z, land.x, land.y, land.z, dur);
    if let Ok(mut h) = HOP124.lock() { h.retain(|e| e.0 != a.id); h.push((a.id, a.pos, land, 0.0, dur, peak)); }
    vault_reset124(a.id);
    dead_reset120(a.id);
    true
}
/// VAULT124: advance a hop -> (position, finished).
fn hop_step124(id: u64, dt: f32) -> Option<(Vec3, bool)> {
    let Ok(mut h) = HOP124.lock() else { return None };
    let i = h.iter().position(|e| e.0 == id)?;
    h[i].3 += dt.max(0.0);
    let (_, from, to, t, dur, peak) = h[i];
    let done = t >= dur;
    if done { h.remove(i); }
    Some((crate::mission::gunai123::hop_pos124(from, to, peak, t / dur), done))
}
/// follow115: move `mv` (horizontal) from `pos`, stopped / slid by walls (0.35 m body radius). -> (move done, hit a wall)
/// coord123 PROPWALK123 (#97 USER s122 'followers ignore a lot of colliders, walk through objects'): the follower / gunman step rays
/// used raycast_static = city mesh only (no soft props: fences, trash cans, poles; no prop boxes, no cars). Now every non-ragdoll
/// collider blocks a step (detour123 walks round it). STILWATER_PROPWALK123=0 = old.
fn ray123(phys: &sr_physics::PhysicsWorld, o: Vec3, d: Vec3, max: f32) -> Option<sr_physics::RayHit> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var("STILWATER_PROPWALK123").map_or(true, |v| v.trim() != "0")) { phys.raycast(o, d, max) } else { phys.raycast_static(o, d, max) }
}
/// phys130 INSIDE130 (#159 USER s129 shot 05: a gang member standing INSIDE the wooden railing at the tss02 docks; #155 bodies in
/// crates / walls): the gunmen step rays were at 0.8 + 1.4 m only (rails at ~0.3-0.6 m / ~1.0 m slipped between them) -> rays
/// at 0.3 / 0.55 / 0.8 / 1.05 / 1.4 m; and every frame a living non-follower actor on foot whose body capsule (r 0.3, 1.8 m,
/// from 0.35 m up) overlaps the static city / soft props / prop boxes (spawned or pushed into a crate, fence, wall) is moved
/// out along the shortest way (<= 1.5 m). Heights / radius GUESSED (retail = Havok character proxy). STILWATER_INSIDE130=0 = old.
/// phys131 QA (STILWATER_RAG131_AT="x,y,z,dx,dz", test only): every mission death ragdoll starts at (x,y,z) pushed along (dx,dz)
/// (the USER #155 spot: a gang member shot against the container wall by the dock crate).
/// look148 WALLOUT148 (#244 USER s144 'gang member inside a wall', tss02 docks ~690 0.5 385): a car-hit / shot ragdoll moves the
/// actor's logical position to the pelvis every frame and the get-up stands him there - a body that slid along / into a wall left
/// him standing inside it (cause GUESSED: no repro log; other movers already wall-test: wall_step115, gunai123 strafe).
/// Fix: (1) the per-frame move old pos -> pelvis is cut 0.35 m before a static wall it crosses (ray at waist height);
/// (2) at get-up, 8 waist rays push him out to 0.35 m from any wall closer than that. STILWATER_WALLOUT148=0 = old.
pub(crate) fn wallout148_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WALLOUT148").as_deref() != Ok("0"))
}

fn wall_clamp148(phys: &sr_physics::PhysicsWorld, from: Vec3, to: Vec3, who: &str) -> Vec3 {
    let d = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
    let l = d.length();
    if l < 0.005 || !l.is_finite() { return to; }
    let dir = d / l;
    match phys.raycast_static(from + Vec3::Y * 0.9, dir, l + 0.35).filter(|h| h.normal.y.abs() < 0.5) {
        Some(h) => {
            let keep = (h.distance - 0.35).max(0.0).min(l);
            if keep < l - 0.01 { log::info!("wallout148: {who} ragdoll move cut at a wall ({:.2} of {:.2} m) at ({:.1},{:.1},{:.1})", keep, l, from.x, from.y, from.z); }
            Vec3::new(from.x + dir.x * keep, to.y, from.z + dir.z * keep)
        }
        None => to,
    }
}

fn wall_push148(phys: &sr_physics::PhysicsWorld, pos: Vec3, who: &str) -> Vec3 {
    let mut push = Vec3::ZERO;
    for k in 0..8 {
        let t = k as f32 * std::f32::consts::TAU / 8.0;
        let d = Vec3::new(t.sin(), 0.0, t.cos());
        if let Some(h) = phys.raycast_static(pos + Vec3::Y * 0.9, d, 0.35).filter(|h| h.normal.y.abs() < 0.5) { push -= d * (0.35 - h.distance); }
    }
    let push = push.clamp_length_max(0.35);
    if push.length() > 0.01 { log::info!("wallout148: {who} get-up pushed {:.2} m out of a wall at ({:.1},{:.1},{:.1})", push.length(), pos.x, pos.y, pos.z); }
    pos + push
}

fn rag131_at() -> Option<(Vec3, Vec3)> {
    let v: Vec<f32> = std::env::var("STILWATER_RAG131_AT").ok()?.split(',').filter_map(|x| x.trim().parse().ok()).collect();
    (v.len() == 5).then(|| (Vec3::new(v[0], v[1], v[2]), Vec3::new(v[3], 0.0, v[4]).normalize_or_zero()))
}
/// life150 QA (#244, STILWATER_WALLX150=1): logs every actor whose position crossed a static wall since the last frame (waist ray),
/// and every 2 s each living actor that stands inside a collider (depth > 0.1 m).
fn wallx150(list: &[Actor], phys: &sr_physics::PhysicsWorld) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_WALLX150").is_ok_and(|v| v.trim() == "1")) { return; }
    static LAST: std::sync::Mutex<Option<std::collections::HashMap<u64, (Vec3, std::time::Instant)>>> = std::sync::Mutex::new(None);
    let Ok(mut g) = LAST.lock() else { return };
    let last = g.get_or_insert_with(Default::default);
    for a in list {
        if a.in_car { last.remove(&a.id); continue; }
        let now = std::time::Instant::now();
        let (p0, t0) = last.get(&a.id).copied().unwrap_or((a.pos, now));
        let d = (a.pos - p0).with_y(0.0);
        let l = d.length();
        if l > 1e-3 && let Some(h) = phys.raycast_static(p0 + Vec3::Y * 0.9, d / l, l).filter(|h| h.normal.y.abs() < 0.5) {
            log::info!("wallx150: {} CROSSED a wall {:.2?} -> {:.2?} ({l:.2} m, n {:.1?}) alive {} follow {} rag {} kd {} goal {}", a.name, p0, a.pos, h.normal, a.alive, a.follow, a.rag123.live, a.kd_pending114, a.goal.is_some());
        }
        let mut t1 = t0;
        if a.alive && t0.elapsed().as_secs_f32() > 2.0 {
            t1 = now;
            if let Some((_, depth)) = phys.overlap_push130(a.pos, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE) && depth > 0.1 { log::info!("wallx150: {} INSIDE a collider depth {depth:.2} at {:.2?} follow {} aware {}", a.name, a.pos, a.follow, a.aware); }
        }
        last.insert(a.id, (a.pos, t1));
    }
}
pub(crate) fn inside130_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_INSIDE130").map_or(true, |v| v.trim() != "0"))
}
fn inside130(list: &mut [Actor], phys: &sr_physics::PhysicsWorld) {
    for a in list.iter_mut() {
        if !a.alive || a.in_car || a.follow || crate::grab36::held_id() == Some(a.id) { continue; }
        let Some((push, depth)) = phys.overlap_push130(a.pos, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE) else { note_ok150(a.id, a.pos); continue };
        if depth < 0.04 { note_ok150(a.id, a.pos); }
        if !push.is_finite() || push.length() < 0.01 || depth < 0.06 { continue; } /* shallow touch (< 6 cm, GUESSED) = standing against it, not inside */
        if depth >= 0.12 && esc131_on() && let Some(off) = escape150(phys, a.id, a.pos, &a.name).or_else(|| escape131(phys, a.pos)) { /* life150 WALLESC150 first */ /* phys131c ESC131 (#159) */
            if log115(a.id ^ 0x1319, 0.05) { log::info!("phys131c esc131: {} inside a collider at ({:.1},{:.1},{:.1}) depth {depth:.2} -> moved {:.2?} to free space", a.name, a.pos.x, a.pos.y, a.pos.z, off); }
            a.pos += off;
            continue;
        }
        if log115(a.id ^ 0x1305, 0.05) { log::info!("phys130 inside130: {} body inside a collider at ({:.1},{:.1},{:.1}) depth {depth:.2} -> pushed out {:.2?}", a.name, a.pos.x, a.pos.y, a.pos.z, push); }
        a.pos += Vec3::new(push.x, 0.0, push.z);
    }
}
/// phys131c ESC131 (#159, USER s129 shot 05 'gang member inside the fence'): tss02 bot (job world12 14348, VERIFIED by log) had
/// tss02_lc10 standing 5 s at (509.4,-3.8,389.7) 0.17 m deep inside a collider: INSIDE130's push-out moved it only 0.05 m per
/// frame (capsule between two faces of a thin rail/fence mesh: the push-out iterations cancel) and its walk put it back.
/// ESC131: depth >= 0.12 m (GUESSED) -> the nearest free spot on a ring 0.25 / 0.4 / 0.6 / 0.8 m around (12 directions, overlap
/// depth < 0.04). STILWATER_ESC131=0 = old (INSIDE130 push only).
pub(crate) fn esc131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ESC131").map_or(true, |v| v.trim() != "0"))
}
/// life151 JACKWAIT151 (#272 USER s150 'Troy + Julius walk to the player's exact spot before their get-in, look invisible'): the SR2
/// car-jack pull (sr2_cars jack45, ~2 s) sets player.in_vehicle with no Drive enter sequence, so car128 has no player car yet and after
/// GRACE 0.5 s the follow code hid every homie IN the player (a.pos = ppos, in_car); when the real enter began their door walks started
/// from the player's spot (VERIFIED USER log c150_1 16:59:57.5 jack -> 16:59:59.5 both homies at the driver door). Now they keep following
/// on foot while the jack runs, then walk from where they are to their own doors. STILWATER_JACKWAIT151=0 = old.
pub(crate) fn jackwait151() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_JACKWAIT151").map_or(true, |v| v.trim() != "0")) && crate::sr2_cars::jacking56()
}

/// life150 WALLESC150 (#244 USER s144 'gang member inside a building wall' at the tss02 docks): ESC131 took the nearest free spot on the
/// ring WITHOUT asking on which side of the wall it lies: tss02 bot 15301 (VERIFIED log): tss02_lc10 pushed 0.11 m into a wall at
/// (510.1,-3.8,389.7) -> moved 0.79 m THROUGH it. Now the last position where the actor stood free is remembered and only ring spots
/// with a free line to it are taken, else he goes back to that position (<= 2.5 m). STILWATER_WALLESC150=0 = old.
static OK150: std::sync::Mutex<Option<std::collections::HashMap<u64, Vec3>>> = std::sync::Mutex::new(None);
fn wallesc150_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WALLESC150").map_or(true, |v| v.trim() != "0"))
}
fn note_ok150(id: u64, p: Vec3) {
    if !wallesc150_on() { return; }
    if let Ok(mut g) = OK150.lock() { let m = g.get_or_insert_with(Default::default); if m.len() > 400 { m.clear(); } m.insert(id, p); }
}
fn escape150(phys: &sr_physics::PhysicsWorld, id: u64, pos: Vec3, who: &str) -> Option<Vec3> {
    if !wallesc150_on() { return None; }
    let ok = OK150.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(&id).copied()))?;
    if (ok - pos).length() > 2.5 { return None; }
    let mut best: Option<(f32, Vec3)> = None;
    for dist in [0.25f32, 0.4, 0.6, 0.8] {
        for k in 0..12 {
            let ang = k as f32 * std::f32::consts::TAU / 12.0;
            let o = Vec3::new(ang.cos(), 0.0, ang.sin()) * dist;
            if phys.overlap_push130(pos + o, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE).map_or(0.0, |(_, d)| d) >= 0.04 { continue; }
            let d = pos + o - ok;
            let l = d.length();
            if l > 0.02 && [0.5f32, 1.0, 1.5].iter().any(|h| phys.raycast_static(ok + Vec3::Y * *h, d / l, l).is_some()) { continue; } // behind the wall
            if best.is_none_or(|b| dist < b.0) { best = Some((dist, o)); }
        }
        if best.is_some() { break; }
    }
    let off = best.map_or(ok - pos, |b| b.1);
    if log115(id ^ 0x1500, 1.0) { log::info!("wallesc150: {who} inside a wall at ({:.1},{:.1},{:.1}) -> {:.2?} (free side{})", pos.x, pos.y, pos.z, off, if best.is_none() { ", back to the last free spot" } else { "" }); }
    Some(off)
}
fn escape131(phys: &sr_physics::PhysicsWorld, pos: Vec3) -> Option<Vec3> {
    for dist in [0.25f32, 0.4, 0.6, 0.8] {
        for k in 0..12 {
            let ang = k as f32 * std::f32::consts::TAU / 12.0;
            let o = Vec3::new(ang.cos(), 0.0, ang.sin()) * dist;
            let d = phys.overlap_push130(pos + o, 0.3, 1.8, 0.35, crate::props_dyn::ID_BASE).map_or(0.0, |(_, d)| d);
            if d < 0.04 { return Some(o); }
        }
    }
    None
}
fn wall_step115(phys: &sr_physics::PhysicsWorld, pos: Vec3, mv: Vec3) -> (Vec3, bool) {
    let len = mv.length();
    if len < 1e-5 { return (Vec3::ZERO, false); }
    let hit = |m: Vec3| -> Option<Vec3> {
        let l = m.length();
        let d = m / l;
        (if inside130_on() { &[0.3f32, 0.55, 0.8, 1.05, 1.4][..] } else { &[0.8f32, 1.4][..] }).iter().find_map(|&h| ray123(phys, pos + Vec3::Y * h, d, l + 0.35).filter(|x| x.distance > 0.01 && x.normal.y.abs() < 0.6).map(|x| Vec3::new(x.normal.x, 0.0, x.normal.z).normalize_or_zero()))
    };
    let Some(n) = hit(mv) else { return (mv, false) };
    let slide = mv - n * mv.dot(n).min(0.0);
    if slide.length() > len * 0.2 && hit(slide).is_none() { return (slide, true); }
    (Vec3::ZERO, true)
}
/// coord123 DETOUR123 (#112 USER s123 shot 02: 'Troy still walks into this block of stone next to the church'; USER log 23:47:03
/// 'follow115: tss02_troy wall at (727.0,-3.8,86.9) -> stops'): the centre-line clear check saw the player in clear line, the body
/// (0.35 m radius) hit the block's corner, the slide was blocked too -> he stood pressed into it (no trail: the player had not moved).
/// Now a blocked step tries 30 / 60 / 90 deg turned directions (the side that worked last first) - feeler steering round corners.
/// STILWATER_DETOUR123=0 = old (follow115 slide / stop).
pub(crate) fn detour123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DETOUR123").map_or(true, |v| v.trim() != "0"))
}
static SIDE123: std::sync::Mutex<Vec<(u64, f32)>> = std::sync::Mutex::new(Vec::new());
fn detour123(phys: &sr_physics::PhysicsWorld, id: u64, pos: Vec3, mv: Vec3) -> (Vec3, bool) {
    let (m0, blk) = wall_step115(phys, pos, mv);
    let len = mv.length();
    if len < 1e-5 { return (m0, blk); }
    if !blk || m0.length() >= len * 0.6 {
        // shoulder clearance: a wall within the body's half width (0.35 m) beside the walk line -> ease away from it (was: the
        // shoulder went through block / wall sides the centre ray passes by).
        let d = m0.normalize_or_zero();
        let perp = Vec3::new(d.z, 0.0, -d.x);
        let mut push = Vec3::ZERO;
        for sg in [1.0f32, -1.0] {
            let o = pos + Vec3::Y * 0.5 + perp * (0.3 * sg);
            let near = ray123(phys, o, d, len + 0.2).is_some_and(|x| x.distance > 0.01 && x.normal.y.abs() < 0.6)
                || ray123(phys, pos + Vec3::Y * 0.5, perp * sg, 0.4).is_some_and(|x| x.distance > 0.01 && x.normal.y.abs() < 0.6);
            if near { push -= perp * sg; }
        }
        if push != Vec3::ZERO && d != Vec3::ZERO {
            let side = push.normalize_or_zero() * len * 0.6;
            let free = ray123(phys, pos + Vec3::Y * 0.5, side.normalize_or_zero(), side.length() + 0.3).is_none();
            if free { return (m0 + side, blk); }
        }
        return (m0, blk);
    }
    // wall-follow: walk along the blocking face (its normal from a knee-height ray), the side that worked last first
    let d = mv / len;
    let wall = [0.5f32, 0.8].iter().find_map(|&h| ray123(phys, pos + Vec3::Y * h, d, len + 0.6).filter(|x| x.normal.y.abs() < 0.6).map(|x| Vec3::new(x.normal.x, 0.0, x.normal.z).normalize_or_zero()));
    let Some(n) = wall.filter(|n| *n != Vec3::ZERO) else { return (m0, blk) };
    let side = SIDE123.lock().ok().and_then(|t| t.iter().find(|e| e.0 == id).map(|e| e.1)).unwrap_or_else(|| { let t = Vec3::new(n.z, 0.0, -n.x); if t.dot(d) >= 0.0 { 1.0 } else { -1.0 } });
    for sg in [side, -side] {
        let t = Vec3::new(n.z, 0.0, -n.x) * sg * len;
        let free = [0.5f32, 0.8].iter().all(|&h| ray123(phys, pos + Vec3::Y * h, t / len, len + 0.35).is_none_or(|x| x.distance <= 0.01 || x.normal.y.abs() >= 0.6));
        if free {
            if let Ok(mut tb) = SIDE123.lock() {
                match tb.iter_mut().find(|e| e.0 == id) { Some(e) => e.1 = sg, None => tb.push((id, sg)) }
                if tb.len() > 256 { tb.remove(0); }
            }
            if log115(id ^ 0xDE70, 0.05) { log::info!("detour123: actor {id} blocked at ({:.1},{:.1},{:.1}) -> walks along the wall (side {sg:+.0})", pos.x, pos.y, pos.z); }
            return (t, true);
        }
    }
    (m0, blk)
}
/// coord123 DETOUR123: true while a follower has been wall-following (blocked steps) for 3 s without getting 1 m closer to the player
/// (a long wall: the wall-follow can walk back and forth) - then follow_stuck115's rescue (back behind the player) applies as before.
static NOPROG123: std::sync::Mutex<Vec<(u64, f32, f32)>> = std::sync::Mutex::new(Vec::new());
fn noprog123(id: u64, blocked: bool, flat: f32, dt: f32) -> bool {
    let Ok(mut t) = NOPROG123.lock() else { return false };
    let i = match t.iter().position(|e| e.0 == id) { Some(i) => i, None => { t.push((id, 0.0, flat)); if t.len() > 256 { t.remove(0); } t.len() - 1 } };
    let e = &mut t[i];
    if !blocked || flat < e.2 - 1.0 { e.1 = 0.0; e.2 = flat; return false; }
    e.1 += dt;
    if e.1 > 3.0 && log115(id ^ 0x9A0, dt) { log::info!("detour123: actor {id} wall-following {:.1} s without getting closer ({flat:.1} m) -> stuck rescue", e.1); }
    e.1 > 3.0
}
/// follow115: true once a follower has been blocked for 4 s while more than 8 m from the player (GUESSED).
fn follow_stuck115(id: u64, blocked: bool, flat: f32, dt: f32) -> bool {
    let Ok(mut s) = STUCK115.lock() else { return false };
    let i = match s.iter().position(|e| e.0 == id) { Some(i) => i, None => { s.push((id, 0.0)); s.len() - 1 } };
    // eng116 FOLLOW116: job 11705 Troy stood blocked behind the church wall 6.7 m from the player for good (rule was > 8 m).
    // Now > 3.5 m (GUESSED; FOLLOW_NEAR is 2.5). Default OFF (8 m); STILWATER_FOLLOW116=1 = 3.5 m.
    let far = if follow116_on() { 3.5 } else { 8.0 }; // fix117 FOLLOW117: FOLLOW116 now default ON
    s[i].1 = if blocked && flat > far { s[i].1 + dt } else { (s[i].1 - dt).max(0.0) };
    if s[i].1 > 4.0 { s[i].1 = 0.0; return true; }
    false
}
/// fix117 FOLLOW117 (#19): FOLLOW116 (stuck > 3.5 m + spot fallback) is ON by default. STILWATER_FOLLOW116=1/0 still
/// forces it on/off; else STILWATER_FOLLOW117=0 = old s116 default (off).
fn follow116_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| match std::env::var("STILWATER_FOLLOW116").as_deref().map(str::trim) {
        Ok("1") => true,
        Ok("0") => false,
        _ => std::env::var("STILWATER_FOLLOW117").as_deref() != Ok("0"),
    })
}
/// eng116 FOLLOW116: fallback spot for a stuck follower when trail_behind115 finds none (see the call).
fn follow116_spot(phys: &sr_physics::PhysicsWorld, ppos: Vec3) -> Option<Vec3> {
    if !follow116_on() { return None; } // fix117 FOLLOW117: FOLLOW116 now default ON
    for r in [1.5f32, 2.5, 4.0] {
        for k in 0..8 {
            let a = k as f32 * std::f32::consts::FRAC_PI_4;
            let p = ppos + Vec3::new(a.sin(), 0.0, a.cos()) * r;
            let dbg = std::env::var("STILWATER_FOLLOW117_DEBUG").is_ok_and(|v| v.trim() == "1"); // fix117 QA: why no ring spot
            if !clear115(phys, ppos, p) { if dbg { log::info!("follow117 dbg: r {r} k {k} ({:.1},{:.1}) blocked", p.x, p.z); } continue; }
            if dbg { log::info!("follow117 dbg: r {r} k {k} ({:.1},{:.1}) ground {:?} (player y {:.2})", p.x, p.z, ground35(phys, p).map(|h| h.point.y), ppos.y); }
            if let Some(h) = ground35(phys, p).map(|h| h.point).filter(|h| (h.y - ppos.y).abs() < 1.0) { return Some(h); }
        }
    }
    log::info!("follow116: no free spot round the player - put on his own spot");
    Some(ppos)
}
/// follow115: a trail point 2.5-6 m behind the player (on the ground), else None.
fn trail_behind115(phys: &sr_physics::PhysicsWorld, ppos: Vec3) -> Option<Vec3> {
    let tp = TRAIL115.lock().ok().and_then(|t| t.iter().rev().find(|p| { let d = p.distance(ppos); (2.5..6.0).contains(&d) }).copied());
    if let Some(p) = tp.filter(|p| clear115(phys, ppos, *p)) { return ground35(phys, p).map(|h| h.point); }
    // no trail (player teleported / stood still): a free spot 2.5 m around the player at his level (GUESSED)
    (0..8).find_map(|k| {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        let p = ppos + Vec3::new(a.sin(), 0.0, a.cos()) * 2.5;
        if !clear115(phys, ppos, p) { return None; }
        ground35(phys, p).map(|h| h.point).filter(|h| (h.y - ppos.y).abs() < 0.6)
    })
}

/// peds35: ground under an NPC's next step. Was `phys.raycast` (cars, soft props such as lamp posts and
/// fences, traffic boxes, ragdolls): a ray that starts INSIDE one of those returns distance 0 at its origin,
/// so the NPC rose 1.2 m per frame - cops / mission NPCs climbed lamp posts and stood on cars ("ped
/// floating in the sky"). Now the static city only, and a hit at the ray origin (inside a wall) is no ground.
/// STILWATER_ACTORGROUND35=0 = old.
fn ground35(phys: &sr_physics::PhysicsWorld, next: Vec3) -> Option<sr_physics::RayHit> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_ACTORGROUND35").map_or(true, |v| v.trim() != "0")) {
        return phys.raycast(next + Vec3::Y * 1.2, Vec3::NEG_Y, 3.0);
    }
    phys.raycast_static(next + Vec3::Y * 1.2, Vec3::NEG_Y, 3.0)
        .filter(|h| h.distance > 0.01)
        // nothing within 1.8 m below (an NPC left high from before): drop to the ground instead of floating
        .or_else(|| phys.raycast_static(next + Vec3::Y * 1.2, Vec3::NEG_Y, 80.0).filter(|h| h.distance > 0.01))
}

/// follow108 (SR1_ISSUES #3, USER: Troy sinks into the church floor): a follower walks straight at the player
/// (no wall collision) and is grounded by a ray from 1.2 m above its own feet. The church floor stands ~3 m above
/// the churchyard, so a follower that came in through a side wall at street level (or was put down at street
/// level: getting out of the car, the 60 m catch-up) has its ray start UNDER the floor and walks on the terrain
/// below for good - only the head sticks out. When it is near the player (< 8 m flat) and more than 1 m below the
/// player's feet, put it on the floor under it at the player's level (hit within 0.6 m of the player's feet).
/// GUESSED limits. STILWATER_FOLLOW108=0 = old.
fn follow_floor108(phys: &sr_physics::PhysicsWorld, pos: Vec3, ppos: Vec3) -> Option<Vec3> {
    let flat = Vec3::new(ppos.x - pos.x, 0.0, ppos.z - pos.z).length();
    if flat > 8.0 || pos.y > ppos.y - 1.0 {
        return None;
    }
    let h = phys.raycast_static(Vec3::new(pos.x, ppos.y + 1.2, pos.z), Vec3::NEG_Y, 3.0).filter(|h| h.distance > 0.01)?;
    ((h.point.y - ppos.y).abs() < 0.6).then_some(h.point)
}

/// follow108 QA repro (env STILWATER_FOLLOW108_QA="x y z [yaw]" only, no gameplay change without it): 4 s after a
/// follower joined the party, teleport the player once to x y z (church interior: 761.7 -0.4 75.2) so the follower,
/// left outside, walks after him in a straight line through the wall like USER #3. Logs the follower's height vs
/// the player's every 2 s for 30 s.
pub fn follow108_qa(actors: &mut Actors, player: &mut Player, camera: &mut sr_render::FlyCamera, dt: f32) {
    thread_local!(static T: std::cell::Cell<(f32, f32, bool)> = const { std::cell::Cell::new((0.0, 0.0, false)) });
    let Ok(v) = std::env::var("STILWATER_FOLLOW108_QA") else { return };
    let Some(f) = actors.list.iter().find(|a| a.alive && a.follow).map(|a| FollowSnap108 { name: a.name.clone(), pos: a.pos }) else { return };
    let n: Vec<f32> = v.split_whitespace().filter_map(|x| x.parse().ok()).collect();
    if n.len() < 3 { return; }
    let (mut t, mut log_t, mut done) = T.with(|c| c.get());
    t += dt;
    if !done && t > 4.0 {
        done = true;
        let at = Vec3::new(n[0], n[1], n[2]);
        super::Mission::teleport(player, camera, at, n.get(3).copied().unwrap_or(0.0).to_radians());
        log::info!("follow108 QA: player teleported to ({:.1},{:.1},{:.1}); follower {} at ({:.1},{:.1},{:.1})", at.x, at.y, at.z, f.name, f.pos.x, f.pos.y, f.pos.z);
        if n.len() >= 7 {
            // optional follower start (outside a side wall at yard level), grounded like a step
            let fp = Vec3::new(n[4], n[5], n[6]);
            let fp = ground35(player.physics(), fp).map_or(fp, |h| h.point);
            let name = f.name.clone();
            if let Some(m) = actors.find_mut(&name) { m.pos = fp; }
            log::info!("follow108 QA: follower {name} put at ({:.1},{:.2},{:.1})", fp.x, fp.y, fp.z);
        }
        log_t = t;
    }
    if done && t - log_t >= 2.0 && t < 40.0 {
        log_t = t;
        let p = player.position();
        log::info!("follow108 QA: t {:.0} s follower {} ({:.1},{:.2},{:.1}) player ({:.1},{:.2},{:.1}) dy {:.2} flat {:.1}", t, f.name, f.pos.x, f.pos.y, f.pos.z, p.x, p.y, p.z, f.pos.y - p.y, Vec3::new(p.x - f.pos.x, 0.0, p.z - f.pos.z).length());
    }
    if done {
        let p = player.position();
        let yaw = -(f.pos.x - p.x).atan2(f.pos.z - p.z).to_degrees();
        let yaw = yaw + n.get(7).copied().unwrap_or(0.0); // optional extra camera yaw (deg)
        if let Ok(mut l) = QA_LOOK108.lock() { *l = Some(yaw); }
    }
    T.with(|c| c.set((t, log_t, done)));
}

/// eng116 follow116 QA (#19 wall A/B): fixed render camera "x y z yaw pitch" (env STILWATER_FOLLOW116_CAM only, no
/// gameplay change) so a high camera watches the follower's path past the church wall.
pub fn qa_cam116() -> Option<(Vec3, f32, f32)> {
    if let Some(c) = VQA_CAM124.lock().ok().and_then(|c| *c) { return Some(c); } // gang124 VAULT124_QA camera
    if let Some((_, off)) = gait131_cam() && let Some(f) = QA_GAIT131.lock().ok().and_then(|g| *g) { /* ally131 QA (#53): camera at follower + offset, looking at him */
        let cp = f + off;
        let d = (f + Vec3::Y * 1.0) - cp;
        let yaw = (-d.x).atan2(-d.z).to_degrees();
        let pitch = (d.y / Vec3::new(d.x, 0.0, d.z).length().max(0.1)).atan().to_degrees();
        return Some((cp, yaw, pitch));
    }
    static C: std::sync::OnceLock<Option<(Vec3, f32, f32)>> = std::sync::OnceLock::new();
    *C.get_or_init(|| {
        let v: Vec<f32> = std::env::var("STILWATER_FOLLOW116_CAM").ok()?.split_whitespace().filter_map(|x| x.parse().ok()).collect();
        (v.len() >= 5).then(|| (Vec3::new(v[0], v[1], v[2]), v[3], v[4]))
    })
}

/// follow108 QA: camera yaw (deg) from the player towards the follower for QA_ROUTE=stand shots (QA env only).
static QA_LOOK108: std::sync::Mutex<Option<f32>> = std::sync::Mutex::new(None);
pub fn qa_look108() -> Option<f32> {
    QA_LOOK108.lock().ok().and_then(|l| *l)
}

struct FollowSnap108 { name: String, pos: Vec3 }

/// follow108: STILWATER_FOLLOW108=0 = old (a follower under a raised floor stays under it).
fn follow108_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOLLOW108").as_deref() != Ok("0"))
}

#[cfg(test)]
mod follow108_tests {
    use super::*;

    /// Street at y 0, a church floor slab at y 3 (x -10..10), player on the slab; the follower walks in
    /// from the street through the side wall towards the player like the follow branch does.
    fn world() -> sr_physics::PhysicsWorld {
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("street", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.add_static_mesh("floor", &[[-10.0, 3.0, -10.0], [10.0, 3.0, -10.0], [10.0, 3.0, 10.0], [-10.0, 3.0, 10.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.sync();
        w
    }

    fn walk_in(w: &sr_physics::PhysicsWorld, fix: bool) -> Vec3 {
        let ppos = Vec3::new(0.0, 3.0, 0.0);
        let mut p = Vec3::new(-20.0, 0.0, 0.0);
        for _ in 0..2000 {
            if Vec3::new(ppos.x - p.x, 0.0, ppos.z - p.z).length() < FOLLOW_NEAR { break; }
            let next = p + Vec3::X * 0.02;
            p = match ground35(w, next) { Some(h) => h.point, None => next };
            if fix && let Some(q) = follow_floor108(w, p, ppos) { p = q; }
        }
        p
    }

    #[test]
    fn follower_through_a_side_wall_ends_on_the_floor() {
        let w = world();
        let old = walk_in(&w, false);
        let new = walk_in(&w, true);
        println!("follow108: old y {:.2}, new y {:.2}", old.y, new.y);
        assert!(old.y < 0.1, "old: under the floor ({:.2})", old.y);
        assert!((new.y - 3.0).abs() < 0.05, "new: on the floor ({:.2})", new.y);
    }

    #[test]
    fn follower_below_a_balcony_far_away_or_on_the_same_floor_is_left_alone() {
        let w = world();
        // > 8 m from the player: no lift
        assert!(follow_floor108(&w, Vec3::new(-9.0, 0.0, 0.0), Vec3::new(0.0, 3.0, 0.0)).is_none());
        // same level as the player: no lift
        assert!(follow_floor108(&w, Vec3::new(2.0, 3.0, 0.0), Vec3::new(0.0, 3.0, 0.0)).is_none());
        // player on the street, follower on the street next to the slab: no lift
        assert!(follow_floor108(&w, Vec3::new(12.0, 0.0, 0.0), Vec3::new(14.0, 0.0, 0.0)).is_none());
        // follower below, but no floor under it at the player's level (player on the slab edge, follower outside it)
        assert!(follow_floor108(&w, Vec3::new(13.0, 0.0, 0.0), Vec3::new(9.0, 3.0, 0.0)).is_none());
    }
}

#[cfg(test)]
mod peds35_tests {
    use super::*;

    /// A 3.2 m tall traffic box (truck / bus obstacle) on flat ground; an NPC walks straight through it.
    fn walk(f: &dyn Fn(Vec3) -> Option<sr_physics::RayHit>) -> (Vec3, f32) {
        let mut p = Vec3::new(-3.0, 0.0, 0.0);
        let mut top = 0.0f32;
        for _ in 0..300 {
            let next = p + Vec3::X * 0.02;
            p = match f(next) { Some(h) => h.point, None => next };
            top = top.max(p.y);
        }
        (p, top)
    }

    #[test]
    fn npc_walking_into_a_truck_does_not_float() {
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("ground", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.set_obstacles(&[sr_physics::ObstacleBox { id: 1, center: Vec3::new(0.0, 1.6, 0.0), rotation: Quat::IDENTITY, half: Vec3::new(1.2, 1.6, 4.0), velocity: Vec3::ZERO, mass: 8000.0 }]);
        w.sync();
        let (old, old_top) = walk(&|n| w.raycast(n + Vec3::Y * 1.2, Vec3::NEG_Y, 3.0));
        let (new, new_top) = walk(&|n| ground35(&w, n));
        eprintln!("peds35 test: old end {old:?} top {old_top:.2} | new end {new:?} top {new_top:.2}");
        assert!(old.y > 1.0, "old code should reproduce the floating NPC: {old:?}");
        assert!(new.y.abs() < 0.05 && new_top < 0.05, "{new:?} top {new_top}");
    }
}

/// kd114 (s114, grab113 open item: thrown mission actors / cops just stood up at the landing spot): a thrown actor
/// lies KD_DOWN114 s, then plays the retail get-up clip whose first (lying) frame matches the landing pose (on the
/// back -> GML1_FL_BK_Getup, face down -> GML1_FL_FR_Getup), like crowd peds (ped_react knockdown, DOWN_SECONDS 1.6).
/// Clips VERIFIED (retail GML1/PML1 knockdown rows, ped_react.rs); the lie time 1.6 s = ped_react DOWN_SECONDS (GUESSED
/// there too). STILWATER_KD114=0 = old (flinch, stands at once).
pub fn kd114_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_KD114").map_or(true, |v| v.trim() != "0"))
}
const KD_DOWN114: f32 = 1.6;

/// kd114: rig-space pelvis, head and the chest normal's y (sign tells on the back vs face down) of a pose.
pub(crate) fn body114(rig: &sr_anim::Rig, g: &[Mat4]) -> Option<(Vec3, Vec3, f32)> {
    let p = |n: &str| rig.find(n).and_then(|i| g.get(i)).map(|m| m.w_axis.truncate());
    let (pel, head, lt, rt) = (p("Pelvis")?, p("Head")?, p("L-Thigh")?, p("R-Thigh")?);
    let n = (rt - lt).cross(head - pel).normalize_or_zero();
    Some((pel, head, n.y))
}

/// kd114: actor yaw + feet so the get-up clip's lying body (rig-space pelvis `pel0`, head `head0`) lies on the landed body
/// (world pelvis `pel_w`, world pelvis->head `head_w`).
pub(crate) fn align114(pel_w: Vec3, head_w: Vec3, pel0: Vec3, head0: Vec3, feet_y: f32) -> (f32, Vec3) {
    let d0 = w114(0.0, Vec3::ZERO, head0 - pel0);
    let yaw = head_w.x.atan2(head_w.z) - d0.x.atan2(d0.z);
    let p0 = w114(yaw, Vec3::ZERO, pel0);
    (yaw, Vec3::new(pel_w.x - p0.x, feet_y, pel_w.z - p0.z))
}

#[cfg(test)]
mod kd114_tests {
    use super::*;
    #[test]
    fn kd114_align_puts_the_clip_body_on_the_landed_body() {
        // landed: actor at yaw 0.7 / pos p, rig-space pose pel (0.1,0.15,0.2) head (0.3,0.1,0.8)
        let (y_l, p_l) = (0.7f32, Vec3::new(5.0, 1.0, -3.0));
        let (pel, head) = (Vec3::new(0.1, 0.15, 0.2), Vec3::new(0.3, 0.1, 0.8));
        let pel_w = w114(y_l, p_l, pel);
        let head_w = w114(y_l, Vec3::ZERO, head - pel);
        // get-up clip first frame (as gml1_fl_bk_getup: pelvis at the origin, head 0.65 m behind)
        let (pel0, head0) = (Vec3::new(0.0, 0.16, 0.0), Vec3::new(0.0, 0.13, -0.65));
        let (yaw, feet) = align114(pel_w, head_w, pel0, head0, 1.0);
        let pel_new = w114(yaw, feet, pel0);
        let head_new = w114(yaw, Vec3::ZERO, head0 - pel0);
        assert!((Vec3::new(pel_new.x - pel_w.x, 0.0, pel_new.z - pel_w.z)).length() < 1e-4, "pelvis {pel_new} vs {pel_w}");
        let (a, b) = (Vec3::new(head_new.x, 0.0, head_new.z).normalize(), Vec3::new(head_w.x, 0.0, head_w.z).normalize());
        assert!(a.dot(b) > 0.9999, "head dir {a} vs {b}");
    }
}

/// kd114: rig space -> world for an actor at (yaw, pos) (rig space mirrored in x, as cutscene actor_head).
fn w114(yaw: f32, pos: Vec3, v: Vec3) -> Vec3 {
    pos + Quat::from_rotation_y(yaw) * Vec3::new(-v.x, v.y, v.z)
}

#[cfg(test)]
mod follow115_tests {
    use super::*;

    /// Street at y 0 and a 4 m high wall on x = 0 from z -10 to 10. Player at (5,0,0) came round the wall's end (z 12).
    fn world() -> sr_physics::PhysicsWorld {
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("street", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.add_static_mesh("wall", &[[0.0, 0.0, -10.0], [0.0, 0.0, 10.0], [0.0, 4.0, 10.0], [0.0, 4.0, -10.0]], &[[0, 1, 2], [0, 2, 3]]).unwrap();
        w.sync();
        w
    }

    /// Returns (end position, crossed the wall inside its span).
    fn chase(w: &sr_physics::PhysicsWorld, new: bool) -> (Vec3, bool) {
        let _l = TL120.lock().unwrap_or_else(|e| e.into_inner()); // play120: TRAIL115 is shared by the trail tests
        let ppos = Vec3::new(5.0, 0.0, 0.0);
        if let Ok(mut t) = TRAIL115.lock() { t.clear(); }
        for p in [Vec3::new(-5.0, 0.0, 0.0), Vec3::new(-5.0, 0.0, 6.0), Vec3::new(-4.0, 0.0, 11.0), Vec3::new(-1.0, 0.0, 12.5), Vec3::new(2.0, 0.0, 12.0), Vec3::new(4.0, 0.0, 8.0), Vec3::new(5.0, 0.0, 4.0), ppos] {
            // dense trail like trail_push115 (one point per 0.8 m)
            let last = TRAIL115.lock().unwrap().back().copied();
            if let Some(l) = last { let n = (l.distance(p) / 0.8).ceil() as usize; for k in 1..=n { trail_push115(l.lerp(p, k as f32 / n as f32)); } } else { trail_push115(p); }
        }
        let mut a = Vec3::new(-5.0, 0.0, 0.0);
        let dt = 1.0 / 60.0;
        let mut crossed = false;
        for _ in 0..60 * 30 {
            let flat = Vec3::new(ppos.x - a.x, 0.0, ppos.z - a.z).length();
            if flat < FOLLOW_NEAR { break; }
            let before = a;
            if new {
                let tgt = follow_target115(w, a, ppos);
                let want = Vec3::new(tgt.x - a.x, 0.0, tgt.z - a.z).normalize_or_zero();
                let (mv, _) = wall_step115(w, a, want * follow_gait115(flat, 0.0) * dt);
                a += mv;
            } else {
                a += Vec3::new(ppos.x - a.x, 0.0, ppos.z - a.z).normalize_or_zero() * RUN * dt;
            }
            if before.x < 0.0 && a.x >= 0.0 && a.z.abs() < 10.0 { crossed = true; }
        }
        (a, crossed)
    }

    #[test]
    fn follower_goes_round_a_wall_not_through_it() {
        let w = world();
        let (old_end, old_cross) = chase(&w, false);
        let (new_end, new_cross) = chase(&w, true);
        println!("follow115: old end {old_end:.1?} through the wall {old_cross}; new end {new_end:.1?} through the wall {new_cross}");
        assert!(old_cross, "old walks through the wall");
        assert!(!new_cross, "new must not cross the wall");
        assert!(new_end.distance(Vec3::new(5.0, 0.0, 0.0)) < 3.5, "new reaches the player round the wall end ({new_end:.1?})");
    }

    /// coord123 DETOUR123 (#112): a 2 x 3 m stone block (1.2 m high) right between the follower and a player who has not moved
    /// (no trail) - USER s123 shot 02 / log 'tss02_troy wall at (727.0,-3.8,86.9) -> stops'. Old: pressed into the block.
    fn block_chase(new: bool) -> Vec3 {
        let _l = TL120.lock().unwrap_or_else(|e| e.into_inner());
        if let Ok(mut t) = TRAIL115.lock() { t.clear(); }
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("street", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        let (x0, x1, z0, z1, h) = (-1.0f32, 1.0f32, -1.5f32, 1.5f32, 1.2f32);
        let v = [[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1], [x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]];
        let f: [[u32; 3]; 10] = [[0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7], [4, 5, 6], [4, 6, 7]];
        w.add_static_mesh("block", &v, &f).unwrap();
        w.sync();
        let ppos = Vec3::new(5.0, 0.0, 0.3);
        let mut a = Vec3::new(-5.0, 0.0, 0.0);
        let dt = 1.0 / 60.0;
        let mut clear_min = f32::MAX;
        for _ in 0..60 * 20 {
            let flat = Vec3::new(ppos.x - a.x, 0.0, ppos.z - a.z).length();
            if flat < FOLLOW_NEAR { break; }
            let tgt = follow_target115(&w, a, ppos);
            let want = Vec3::new(tgt.x - a.x, 0.0, tgt.z - a.z).normalize_or_zero();
            let step = want * follow_gait115(flat, 0.0) * dt;
            let (mv, _) = if new { detour123(&w, 77, a, step) } else { wall_step115(&w, a, step) };
            a += mv;
            assert!(!(a.x > x0 && a.x < x1 && a.z > z0 && a.z < z1), "walked into the block at {a:.2?}");
            if new { let cx = a.x.clamp(x0, x1); let cz = a.z.clamp(z0, z1); let gap = Vec3::new(a.x - cx, 0.0, a.z - cz).length(); clear_min = clear_min.min(gap); }
        }
        if new { println!("detour123: closest the body centre came to the block: {clear_min:.2} m"); assert!(clear_min > 0.15, "shoulder clipped the block ({clear_min:.2} m)"); }
        a
    }

    #[test]
    fn follower_detour123_round_a_stone_block() {
        let old = block_chase(false);
        let new = block_chase(true);
        let p = Vec3::new(5.0, 0.0, 0.3);
        println!("detour123: old end {old:.2?} ({:.1} m from the player), new end {new:.2?} ({:.1} m)", old.distance(p), new.distance(p));
        assert!(old.distance(p) > 5.0, "old stays pressed into the block");
        assert!(new.distance(p) < 3.5, "new walks round the block to the player");
    }

    /// play120: the trail tests share TRAIL115 (tests run in parallel).
    static TL120: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// play120 CLIMB120 (#80): a 1.2 m wall on x = 0 the whole street long; the player walked to its foot and climbed over.
    /// Returns (end position, direction reversals while still behind the wall).
    fn climb(new: bool) -> (Vec3, u32) {
        let _l = TL120.lock().unwrap_or_else(|e| e.into_inner());
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("street", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.add_static_mesh("wall", &[[0.0, 0.0, -50.0], [0.0, 0.0, 50.0], [0.0, 1.2, 50.0], [0.0, 1.2, -50.0]], &[[0, 1, 2], [0, 2, 3]]).unwrap();
        w.sync();
        let ppos = Vec3::new(4.0, 0.0, 0.0);
        if let Ok(mut t) = TRAIL115.lock() { t.clear(); }
        let mut x = -8.0;
        while x <= -0.5 { trail_push115(Vec3::new(x, 0.0, 0.0)); x += 0.85; }
        trail_push115(Vec3::new(-0.5, 0.0, 0.0));
        let mut x = 0.8; // climbed: no ground points on the wall, the trail goes on past it
        while x <= 4.0 { trail_push115(Vec3::new(x, 0.0, 0.0)); x += 0.85; }
        const ID: u64 = 0xC11B_0120;
        dead_reset120(ID);
        let mut a = Vec3::new(-6.0, 0.0, 0.0);
        let dt = 1.0 / 60.0;
        let (mut rev, mut last_dir) = (0u32, 0.0f32);
        for _ in 0..60 * 10 {
            let flat = Vec3::new(ppos.x - a.x, 0.0, ppos.z - a.z).length();
            if flat < FOLLOW_NEAR { break; }
            let tgt = if new {
                let (tgt, dead) = follow_target120(&w, a, ppos);
                if dead.is_none() { dead_reset120(ID); }
                if let Some(l) = dead.and_then(|l| dead_end120(ID, l, dt)) { a = l; continue; }
                if dead.is_some() { continue; } // stands at the wall foot
                tgt
            } else { follow_target115(&w, a, ppos) };
            let want = Vec3::new(tgt.x - a.x, 0.0, tgt.z - a.z).normalize_or_zero();
            let (mv, _) = wall_step115(&w, a, want * follow_gait115(flat, 0.0) * dt);
            if a.x < 0.0 && mv.x.abs() > 1e-5 {
                if last_dir != 0.0 && mv.x.signum() != last_dir { rev += 1; }
                last_dir = mv.x.signum();
            }
            a += mv;
        }
        (a, rev)
    }

    /// gang124 VAULT124 (#96): a 0.6 m thick, 1.2 m high stone wall with a top; the player stood ON the wall top while climbing
    /// (trail points at y 1.2) and walked on 4 m. Old CLIMB120: the wall-top point is in 'clear line' but never 'reached'
    /// (3D distance >= 1.2 m) -> the follower presses into the wall face. New: no progress 1.5 s -> hop to the trail.
    fn vault(new: bool) -> Vec3 {
        let _l = TL120.lock().unwrap_or_else(|e| e.into_inner());
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("street", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        let (x0, x1, h) = (-0.3f32, 0.3f32, 1.2f32);
        w.add_static_mesh("wall_w", &[[x0, 0.0, -50.0], [x0, 0.0, 50.0], [x0, h, 50.0], [x0, h, -50.0]], &[[0, 1, 2], [0, 2, 3]]).unwrap();
        w.add_static_mesh("wall_e", &[[x1, 0.0, -50.0], [x1, 0.0, 50.0], [x1, h, 50.0], [x1, h, -50.0]], &[[0, 1, 2], [0, 2, 3]]).unwrap();
        w.add_static_mesh("wall_top", &[[x0, h, -50.0], [x1, h, -50.0], [x1, h, 50.0], [x0, h, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w.sync();
        let ppos = Vec3::new(4.5, 0.0, 0.0);
        if let Ok(mut t) = TRAIL115.lock() { t.clear(); }
        let mut x = -8.0;
        while x <= -0.6 { trail_push115(Vec3::new(x, 0.0, 0.0)); x += 0.85; }
        trail_push115(Vec3::new(-0.6, 0.0, 0.0));
        trail_push115(Vec3::new(0.0, h, 0.0)); // on the wall top
        let mut x = 0.9;
        while x <= 4.5 { trail_push115(Vec3::new(x, 0.0, 0.0)); x += 0.85; }
        const ID: u64 = 0x0A17_0124;
        dead_reset120(ID);
        vault_reset124(ID);
        let mut a = Actor { name: "t".into(), preset: String::new(), group: String::new(), id: ID, pos: Vec3::new(-5.0, 0.0, 0.0), yaw: 0.0, home: Vec3::ZERO, leash: None,
            attack_on_sight: false, alive: true, dead_t: 0.0, released: false, aware: false, friendly36: false, ally124: false, goal: None, speed: 0.0, cooldown: 0.0,
            anim: Anim::new(Locomotion::Idle, 0.0), palette: Vec::new(), gun: None, punch_t: 0.0, act: None, combo: None, follow: true, in_car: false, next40: None, seat40: None,
            hs114: None, kd_pending114: false, kd114: 0.0, kd_clip114: None, getup114: false, g123: Default::default(), b175: Default::default(), rag123: Default::default(), h188: Default::default() };
        let dt = 1.0 / 60.0;
        for _ in 0..60 * 12 {
            if let Some((p, done)) = hop_step124(ID, dt) { a.pos = p; if !done { continue; } }
            let flat = Vec3::new(ppos.x - a.pos.x, 0.0, ppos.z - a.pos.z).length();
            if flat < FOLLOW_NEAR { break; }
            let (tgt, dead) = follow_target120(&w, a.pos, ppos);
            if dead.is_none() { dead_reset120(ID); }
            if let Some(l) = dead.and_then(|l| dead_end120(ID, l, dt)) {
                if !(new && hop_start124(&w, &mut a, l, None)) { a.pos = l; }
                continue;
            }
            if dead.is_none() {
                let want = Vec3::new(tgt.x - a.pos.x, 0.0, tgt.z - a.pos.z).normalize_or_zero();
                let (mv, _) = wall_step115(&w, a.pos, want * follow_gait115(flat, 0.0) * dt);
                a.pos += mv;
            }
            if new && vault_wait124(ID, flat, dt) && !clear115(&w, a.pos, ppos) && let Some(l) = trail_behind115(&w, ppos) { hop_start124(&w, &mut a, l, None); }
        }
        a.pos
    }

    #[test]
    fn follower_vault124_over_a_wall_with_a_top() {
        let old_end = vault(false);
        let new_end = vault(true);
        println!("vault124: old end {old_end:.2?}; new end {new_end:.2?}");
        assert!(new_end.x > 0.3 && new_end.distance(Vec3::new(4.5, 0.0, 0.0)) < 4.0, "new gets over the wall to the player ({new_end:.2?})");
    }

    #[test]
    fn follower_climb120_no_back_and_forth() {
        let (old_end, old_rev) = climb(false);
        let (new_end, new_rev) = climb(true);
        println!("climb120: old end {old_end:.2?} reversals {old_rev}; new end {new_end:.2?} reversals {new_rev}");
        assert!(old_rev > 5, "old oscillates at the wall foot ({old_rev})");
        assert!(new_rev <= 1, "new must not run back and forth ({new_rev})");
        assert!(new_end.x > 0.0 && new_end.distance(Vec3::new(4.0, 0.0, 0.0)) < 3.5, "new gets over to the player ({new_end:.2?})");
    }

    /// play120 GAIT120 (#81): player sprints at the retail sprint speed, follower 5 m behind: gait changes in 10 s.
    fn gait_flips(new: bool) -> (u32, f32) {
        use stilwater_move::sr1::VERIFIED_SPRINT_ROOT_SPEED_MPS as S;
        const ID: u64 = 0x6A17_0120;
        let dt = 1.0 / 60.0;
        let (mut p, mut f) = (5.0f32, 0.0f32);
        let (mut flips, mut last) = (0u32, -1.0f32);
        for _ in 0..60 * 10 {
            p += 9.5 * dt; // the player covers less ground than his reported sprint speed (turns, kerbs)
            let flat = p - f;
            let v = if new { follow_gait120(ID, flat, S, dt) } else { follow_gait115(flat, S) };
            let gait = if v > 7.0 { 2.0 } else if v > 2.5 { 1.0 } else { 0.0 }; // entities.rs Locomotion thresholds
            if last >= 0.0 && gait != last { flips += 1; }
            last = gait;
            f += v * dt;
        }
        (flips, p - f)
    }

    #[test]
    fn follower_gait120_no_sprint_run_flip() {
        let (old, od) = gait_flips(false);
        let (new, nd) = gait_flips(true);
        println!("gait120: old {old} gait changes (gap {od:.1} m); new {new} (gap {nd:.1} m)");
        assert!(old > 20, "old flips every few frames ({old})");
        assert!(new <= 2, "new holds the sprint ({new})");
        assert!(nd < 10.0, "new keeps up ({nd:.1} m)");
    }

    #[test]
    fn follower_gaits_follow_the_player() {
        assert_eq!(follow_gait115(4.0, 0.0), stilwater_move::sr1::VERIFIED_WALK_ROOT_SPEED_MPS);
        assert_eq!(follow_gait115(4.0, 4.5), stilwater_move::sr1::VERIFIED_RUN_ROOT_SPEED_MPS);
        assert_eq!(follow_gait115(8.0, 10.0), stilwater_move::sr1::VERIFIED_SPRINT_ROOT_SPEED_MPS);
        assert_eq!(follow_gait115(20.0, 0.0), stilwater_move::sr1::VERIFIED_SPRINT_ROOT_SPEED_MPS);
    }
}

/// cine122 SPAWN122 (#95): STILWATER_SPAWN122=0 = old (a follower spawned behind a wall waits 4 s, then pops in).
fn spawn122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SPAWN122").as_deref() != Ok("0"))
}
static FRESH122: std::sync::Mutex<Vec<(u64, std::time::Instant)>> = std::sync::Mutex::new(Vec::new());
/// cine122: remember a newly spawned actor id.
fn fresh122_mark(id: u64) {
    if let Ok(mut v) = FRESH122.lock() { v.retain(|e| e.1.elapsed().as_secs_f32() < 5.0); v.push((id, std::time::Instant::now())); }
}
/// cine122: true once, on the first follow frame of an actor spawned less than 1.5 s ago.
fn fresh122_take(id: u64) -> bool {
    let Ok(mut v) = FRESH122.lock() else { return false };
    let Some(i) = v.iter().position(|e| e.0 == id) else { return false };
    v.swap_remove(i).1.elapsed().as_secs_f32() < 1.5
}

// ---- follow126 MOVE126 (s126 #139) -------------------------------------------------------------------------------------
/// follow126 MOVE126: STILWATER_MOVE126=0 = old (script move_to goal walks: straight line, no walls).
pub(crate) fn move126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVE126").map_or(true, |v| v.trim() != "0"))
}
/// follow126 MOVE126: per actor (id, seconds without 1 m progress, best goal distance).
static GOAL126: std::sync::Mutex<Vec<(u64, f32, f32)>> = std::sync::Mutex::new(Vec::new());
fn goal_stuck126(id: u64, d: f32, dt: f32, seen: bool) -> bool {
    let Ok(mut g) = GOAL126.lock() else { return false };
    let i = match g.iter().position(|e| e.0 == id) { Some(i) => i, None => { g.push((id, 0.0, d)); if g.len() > 64 { g.remove(0); } g.len() - 1 } };
    if d < g[i].2 - 1.0 { g[i].1 = 0.0; g[i].2 = d; return false; }
    g[i].1 += dt.max(0.0);
    let lim = if seen { 15.0 } else { 6.0 }; /* GUESSED */
    if g[i].1 >= lim { g[i].1 = 0.0; g[i].2 = d; return true; }
    false
}
fn goal_reset126(id: u64) { if let Ok(mut g) = GOAL126.lock() { g.retain(|e| e.0 != id); } }
// ---- follow126 (s126 #140) ---------------------------------------------------------------------------------------------
/// follow126 DEAD126 (#140 USER s125b: 'if the player takes one step, followers start moving / tweaking'): STILWATER_DEAD126=0 = old
/// (a follower standing at FOLLOW_NEAR 2.5 m walked as soon as the player was 2.51 m away = a few cm of walk clip per player step).
pub(crate) fn dead126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DEAD126").map_or(true, |v| v.trim() != "0"))
}
/// follow126 DEAD126: a standing follower starts after the player only beyond START126 m, or when the player keeps walking away
/// (> 0.8 m/s for 0.6 s) and is beyond 3.2 m; a moving follower keeps going until FOLLOW_NEAR 2.5 m (hysteresis). Retail has no
/// follower distance table (follow92: gameplay_constants.xtbl has none) -> all values GUESSED.
const START126: f32 = 4.0;
static GO126: std::sync::Mutex<Vec<(u64, bool, f32)>> = std::sync::Mutex::new(Vec::new());
fn go126(id: u64, flat: f32, pspeed: f32, dt: f32) -> bool {
    let Ok(mut g) = GO126.lock() else { return true };
    let i = match g.iter().position(|e| e.0 == id) { Some(i) => i, None => { g.push((id, false, 0.0)); if g.len() > 64 { g.remove(0); } g.len() - 1 } };
    g[i].2 = if pspeed > 0.8 { g[i].2 + dt.max(0.0) } else { 0.0 };
    if flat <= FOLLOW_NEAR { g[i].1 = false; }
    else if !g[i].1 && (flat > START126 || (flat > 3.2 && g[i].2 > 0.6)) { g[i].1 = true; log::info!("dead126: follower {id:x} starts ({flat:.1} m, player {pspeed:.1} m/s)"); } /* follow127: QA log */
    g[i].1
}
/// follow126 DEAD126: the follower is close enough (stands) -> forget its 'moving' state.
fn stop126(id: u64) { if let Ok(mut g) = GO126.lock() && let Some(e) = g.iter_mut().find(|e| e.0 == id) { e.1 = false; } }
// ---- follow125 (s125 #124 #125 #130) ----------------------------------------------------------------------------------
/// follow125: STILWATER_FOLLOW125=0 = old (s124 follow115 + DETOUR123 + CLIMB120 + VAULT124 hops + in-view stuck pops).
pub(crate) fn follow125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FOLLOW125").map_or(true, |v| v.trim() != "0"))
}
/// follow125: the rendered camera of the last frame (pos, forward, vertical fov deg), set by app.rs.
static CAM125: std::sync::Mutex<Option<(Vec3, Vec3, f32)>> = std::sync::Mutex::new(None);
pub fn cam125(pos: Vec3, fwd: Vec3, fov: f32) {
    if let Ok(mut c) = CAM125.lock() { *c = Some((pos, fwd, fov)); }
}
/// follow125: can the camera see a body standing at `p` (view cone + static wall ray, as sr2_follow92::seen). No camera = seen.
/// ally131 CAMLINE131 (#130 follow129 e_dock_ab.jpg + USER: 'Troy/Julius stand in the camera line behind the player and block the view'):
/// followers walked straight at the player and stopped 2.5 m behind him = between the chase camera and the player. Now a party
/// member / ally whose body is inside the camera->player corridor (CAMLINE131 m half width, between the camera and the player,
/// same floor) is pushed sideways out of it. No retail follow-offset table found (research/interiors/xtbl) -> 1.0 m GUESSED
/// (body 0.3 m + player half width 0.3 m + margin). STILWATER_CAMLINE131=0 = old.
const CAMLINE131: f32 = 1.0;
/// ally131 QA (#53): STILWATER_GAIT131_CAM="name dx dy dz" = render camera at that follower + (dx,dy,dz) looking at him, and a
/// 'gait131' clip log of every follower each 0.25 s. QA env only.
fn gait131_cam() -> Option<(String, Vec3)> {
    static C: std::sync::OnceLock<Option<(String, Vec3)>> = std::sync::OnceLock::new();
    C.get_or_init(|| {
        let v = std::env::var("STILWATER_GAIT131_CAM").ok()?;
        let p: Vec<&str> = v.split_whitespace().collect();
        let f: Vec<f32> = p.iter().skip(1).filter_map(|x| x.parse().ok()).collect();
        (p.len() >= 4 && f.len() == 3).then(|| (p[0].to_ascii_lowercase(), Vec3::new(f[0], f[1], f[2])))
    }).clone()
}
static QA_GAIT131: std::sync::Mutex<Option<Vec3>> = std::sync::Mutex::new(None);
/// ally131 ALLY131 (#141/#129): Saints with a fight keep fighting up to 150 m from the player (was 70 m). STILWATER_ALLY131=0 = old.
pub(crate) fn ally131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALLY131").map_or(true, |v| v.trim() != "0"))
}
pub(crate) fn camline131_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CAMLINE131").map_or(true, |v| v.trim() != "0"))
}
/// ally131: sideways push (m, not scaled by dt) out of the camera->player corridor, None when not in it.
fn camline131(ppos: Vec3, me: Vec3, salt: u64, flip: bool) -> Option<Vec3> {
    let (cp, _, _) = CAM125.lock().ok().and_then(|c| *c)?;
    camline131_at(cp, ppos, me, salt, flip)
}
/// ally131: the view wedge camera->player is CAMLINE131 m half wide at the player and 2x that at the camera (a body near the
/// camera covers more of the view; 13052 log: followers stopped 2.5 m behind the player = 1 m in front of the 3.5 m chase camera).
/// Inside it -> push (m) toward a spot beside the player (1.5 m to the side, 0.3 m back; GUESSED), on the side the body is on
/// (flip = the other side, used when a wall blocks).
fn camline131_at(cp: Vec3, ppos: Vec3, me: Vec3, salt: u64, flip: bool) -> Option<Vec3> {
    if (me.y - ppos.y).abs() > 2.5 { return None; }
    let ab = glam::Vec2::new(ppos.x - cp.x, ppos.z - cp.z);
    let l = ab.length();
    if l < 0.8 { return None; }
    let u = ab / l;
    let m = glam::Vec2::new(me.x - cp.x, me.z - cp.z);
    let t = m.dot(u);
    if t < 0.3 || t > l - 0.2 { return None; } // behind the camera / hidden behind the player himself
    let n = glam::Vec2::new(-u.y, u.x);
    let lat = m.dot(n);
    let w = CAMLINE131 * (2.0 - t / l);
    if lat.abs() >= w { return None; }
    let mut s = if lat.abs() > 0.05 { lat.signum() } else if salt % 2 == 0 { 1.0 } else { -1.0 };
    if flip { s = -s; }
    let d = glam::Vec2::new(ppos.x, ppos.z) + n * s * 1.5 - u * 0.3;
    let v = d - glam::Vec2::new(me.x, me.z);
    Some(Vec3::new(v.x, 0.0, v.y))
}
pub(crate) fn seen125(phys: &sr_physics::PhysicsWorld, p: Vec3) -> bool {
    let Some((cp, cf, fov)) = CAM125.lock().ok().and_then(|c| *c) else { return true };
    [0.3f32, 1.0, 1.7].iter().any(|&h| {
        let q = p + Vec3::Y * h;
        let d = q - cp;
        let l = d.length();
        if l > 90.0 { return false; }
        if l < 2.0 { return true; }
        let half = (fov * 0.5 * 16.0 / 9.0).to_radians().min(1.4) + 0.15; // horizontal half angle at 16:9 + body margin
        if (d / l).dot(cf) < half.cos() { return false; }
        phys.raycast_static(cp, d / l, l - 0.4).is_none()
    })
}
/// follow125: a spot on the player's trail 6-25 m behind him that the camera cannot see (GUESSED distances, as follow92).
fn spot125(phys: &sr_physics::PhysicsWorld, ppos: Vec3) -> Option<Vec3> {
    let pts: Vec<Vec3> = TRAIL115.lock().ok()?.iter().rev().copied().collect();
    pts.into_iter().filter(|p| (6.0..25.0).contains(&p.distance(ppos))).find_map(|p| {
        let g = ground35(phys, p).map_or(p, |h| h.point);
        (!seen125(phys, g)).then_some(g)
    })
}
/// follow125: per follower (id, seconds without progress, best distance).
static RESCUE125: std::sync::Mutex<Vec<(u64, f32, f32)>> = std::sync::Mutex::new(Vec::new());
fn rescue125(phys: &sr_physics::PhysicsWorld, id: u64, pos: Vec3, ppos: Vec3, flat: f32, dt: f32) -> Option<Vec3> {
    let mut r = RESCUE125.lock().ok()?;
    let i = match r.iter().position(|e| e.0 == id) { Some(i) => i, None => { r.push((id, 0.0, flat)); if r.len() > 64 { r.remove(0); } r.len() - 1 } };
    if flat <= 4.0 || flat < r[i].2 - 1.0 { r[i].1 = 0.0; r[i].2 = flat; return None; }
    r[i].1 += dt.max(0.0);
    if r[i].1 < 5.0 || seen125(phys, pos) { return None; }
    let p = spot125(phys, ppos).or_else(|| trail_behind115(phys, ppos).filter(|q| !seen125(phys, *q)))?;
    r[i].1 = 0.0;
    r[i].2 = Vec3::new(ppos.x - p.x, 0.0, ppos.z - p.z).length();
    Some(p)
}
/// follow125 (#130 USER s125 shot 04 'Troy and Julius stand inside each other'): party members and fighting allies push apart
/// to SEP125 (2 x 0.35 m body radius + margin, GUESSED) and off the player, at most 1.5 m/s, walls respected.
const SEP125: f32 = 0.8;
/// follow127 SEP127 (#130, USER shot 08 c125_1: Troy + Julius still 'inside each other'): job 13402 log 'sep127' = they settle at exactly
/// 0.80 m centre to centre (bodies ~0.5 m wide -> touching, one hides the other from the camera). Party members / allies now keep
/// 1.2 m apart (GUESSED, no retail table); player clearance unchanged. STILWATER_SEP127=0 = old 0.8 m.
const SEP127: f32 = 1.2;
pub(crate) fn sep127_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEP127").map_or(true, |v| v.trim() != "0"))
}
fn sep125(list: &mut [Actor], phys: &sr_physics::PhysicsWorld, ppos: Vec3, dt: f32) {
    let idx: Vec<usize> = list.iter().enumerate().filter(|(_, a)| a.alive && (a.follow || a.ally124) && !a.in_car && a.seat40.is_none())
        .filter(|(_, a)| !(crate::tss139::stair139_on() && !a.follow && a.group == "tss01_fighters")).map(|(i, _)| i).collect(); // tss139 STAIR139 (#194): tss01 crowd + story chars stay on their navs
    if idx.is_empty() { return; }
    let pos: Vec<Vec3> = idx.iter().map(|&i| list[i].pos).collect();
    for (k, &i) in idx.iter().enumerate() {
        let me = pos[k];
        let mut push = Vec3::ZERO;
        let mut add = |o: Vec3, sep: f32, share: f32, salt: usize| {
            let d = Vec3::new(me.x - o.x, 0.0, me.z - o.z);
            let l = d.length();
            if l >= sep || (me.y - o.y).abs() > 1.5 { return; }
            let dir = if l > 1e-3 { d / l } else { let a = (salt as f32) * 2.399; Vec3::new(a.sin(), 0.0, a.cos()) };
            push += dir * (sep - l) * share;
        };
        let sep = if sep127_on() { SEP127 } else { SEP125 }; /* follow127 SEP127 (#130) */
        for (m, &o) in pos.iter().enumerate() { if m != k { add(o, sep, 0.5, k * 7 + m); } }
        if k == 0 && pos.len() > 1 && log115(0x5E9_0127, dt / 2.0) { /* follow127 QA (#130): closest pair of party members / allies every 2 s */
            let mut mn = (f32::MAX, 0, 0);
            for x in 0..pos.len() { for y in x + 1..pos.len() { let l = Vec3::new(pos[x].x - pos[y].x, 0.0, pos[x].z - pos[y].z).length(); if l < mn.0 { mn = (l, x, y); } } }
            log::info!("sep127: closest pair {} - {} {:.2} m ({} members)", list[idx[mn.1]].name, list[idx[mn.2]].name, mn.0, pos.len());
            if let Some((cp, _, _)) = CAM125.lock().ok().and_then(|c| *c) { /* ally131 QA (#130): members in camera->player coordinates */
                let ab = glam::Vec2::new(ppos.x - cp.x, ppos.z - cp.z);
                let u = ab.normalize_or_zero();
                let s: Vec<String> = idx.iter().zip(pos.iter()).map(|(&j, q)| { let m = glam::Vec2::new(q.x - cp.x, q.z - cp.z); format!("{} along {:.1} side {:.1}", list[j].name, m.dot(u), m.dot(glam::Vec2::new(-u.y, u.x))) }).collect();
                log::info!("camline131 qa: cam->player {:.1} m | {}", ab.length(), s.join(" | "));
            }
        }
        add(ppos, SEP125, 1.0, k);
        let probe131 = camline131(ppos, me, list[i].id, false); // ally131 CAMLINE131 (#130)
        if let Some(sv) = probe131 && log115(list[i].id ^ 0xCA31_0131, dt) { log::info!("camline131: {} in the camera line ({:.2} m to clear){}", list[i].name, sv.length(), if camline131_on() { " -> steps aside" } else { " (CAMLINE131 off)" }); }
        let side131 = if camline131_on() && crate::board145::get(list[i].id).is_none() /* homie145: on his way to the car door */ { probe131 } else { None };
        if let Some(sv) = side131 { push += sv; }
        if push.length() < 1e-4 { continue; }
        let step = push.clamp_length_max(if side131.is_some() { 2.0 } else { 1.5 } * dt.max(0.0)); // ally131: 2 m/s out of the camera line
        let (mut mv, _) = wall_step115(phys, me, step);
        if let Some(sv) = side131 && mv.length() < step.length() * 0.3 && sv.length() > 1e-4 { /* ally131: wall on that side -> go to the other side of the player */
            if let Some(o) = camline131(ppos, me, list[i].id, true) && o.length() > 1e-4 { mv = wall_step115(phys, me, o.normalize() * step.length()).0; }
        }
        if mv.length() > 1e-5 {
            let np = me + mv;
            list[i].pos = ground35(phys, np).map_or(np, |h| h.point);
        }
    }
}
/// follow125 SAINTS125 (#123): STILWATER_SAINTS125=0 = old (released mission NPCs stay up to 150 m, all idle clips in step).
pub(crate) fn saints125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SAINTS125").map_or(true, |v| v.trim() != "0"))
}
#[cfg(test)]
mod follow125_tests {
    use super::*;
    fn actor(id: u64, pos: Vec3) -> Actor {
        Actor { name: format!("f{id}"), preset: String::new(), group: String::new(), id, pos, yaw: 0.0, home: Vec3::ZERO, leash: None,
            attack_on_sight: false, alive: true, dead_t: 0.0, released: false, aware: false, friendly36: false, ally124: false, goal: None, speed: 0.0, cooldown: 0.0,
            anim: Anim::new(Locomotion::Idle, 0.0), palette: Vec::new(), gun: None, punch_t: 0.0, act: None, combo: None, follow: true, in_car: false, next40: None, seat40: None,
            hs114: None, kd_pending114: false, kd114: 0.0, kd_clip114: None, getup114: false, g123: Default::default(), b175: Default::default(), rag123: Default::default(), h188: Default::default() }
    }
    fn floor() -> sr_physics::PhysicsWorld {
        let mut w = sr_physics::PhysicsWorld::new();
        w.add_static_mesh("street", &[[-50.0, 0.0, -50.0], [50.0, 0.0, -50.0], [50.0, 0.0, 50.0], [-50.0, 0.0, 50.0]], &[[0, 2, 1], [0, 3, 2]]).unwrap();
        w
    }
    /// follow125 SEP125 (#130): Troy and Julius on the same spot (USER shot 04) end >= 0.75 m apart and off the player within 1 s.
    #[test]
    fn follower_sep125_troy_and_julius_apart() {
        let mut w = floor();
        w.sync();
        let ppos = Vec3::new(3.0, 0.0, 0.0);
        let mut l = vec![actor(1, Vec3::new(0.0, 0.0, 0.0)), actor(2, Vec3::new(0.0, 0.0, 0.0)), actor(3, Vec3::new(2.7, 0.0, 0.05))];
        for _ in 0..60 { sep125(&mut l, &w, ppos, 1.0 / 60.0); }
        let d12 = Vec3::new(l[0].pos.x - l[1].pos.x, 0.0, l[0].pos.z - l[1].pos.z).length();
        let d3p = Vec3::new(l[2].pos.x - ppos.x, 0.0, l[2].pos.z - ppos.z).length();
        println!("sep125: troy-julius {d12:.2} m, third-player {d3p:.2} m");
        assert!(d12 >= 0.75 && d3p >= 0.75);
    }
    /// ally131 CAMLINE131 (#130): a follower 2.5 m straight behind the player (camera 4 m behind) is pushed toward a spot beside
    /// the player; one well to the side, beside the player, behind the camera or beyond the player is left alone.
    #[test]
    fn follower_camline131_out_of_the_camera_line() {
        let (cp, pp) = (Vec3::new(0.0, 1.5, -4.0), Vec3::ZERO);
        let v = camline131_at(cp, pp, Vec3::new(0.1, 0.0, -2.5), 1, false).expect("in the line");
        assert!(v.x > 0.5 && v.z > 0.5, "toward beside the player: {v:?}");
        let f = camline131_at(cp, pp, Vec3::new(0.1, 0.0, -2.5), 1, true).expect("in the line");
        assert!(f.x < -1.0, "other side: {f:?}");
        assert!(camline131_at(cp, pp, Vec3::new(2.0, 0.0, -2.5), 1, false).is_none());
        assert!(camline131_at(cp, pp, Vec3::new(1.2, 0.0, -0.5), 1, false).is_none());
        assert!(camline131_at(cp, pp, Vec3::new(0.0, 0.0, -5.0), 1, false).is_none());
        assert!(camline131_at(cp, pp, Vec3::new(0.0, 0.0, 1.0), 1, false).is_none());
    }
    /// follow125 (#124 #125): a 1.7 m stone block (6 x 6 m) between the follower and a standing player: steer125 walks ROUND it
    /// (never inside the block, never above 0.2 m) and ends near the player. Old VAULT124 hopped over it (USER log 12:37:33).
    #[test]
    fn follower_plan125_round_the_church_block() {
        let mut w = floor();
        let (x0, x1, z0, z1, h) = (-3.0f32, 3.0f32, -3.0f32, 3.0f32, 1.7f32);
        let v = [[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1], [x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]];
        let t = [[0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7], [4, 5, 6], [4, 6, 7]];
        w.add_static_mesh("block", &v, &t).unwrap();
        w.sync();
        let ppos = Vec3::new(-6.0, 0.0, 0.5);
        let mut pos = Vec3::new(4.0, 0.0, 0.0);
        let dt = 1.0 / 60.0;
        let mut inside = false;
        let mut maxy = 0.0f32;
        for _ in 0..60 * 15 {
            crate::sr2_nav65::frame125();
            let flat = Vec3::new(ppos.x - pos.x, 0.0, ppos.z - pos.z).length();
            if flat < FOLLOW_NEAR { break; }
            let tgt = crate::sr2_nav65::steer125("t125", pos, ppos, 4.5, &w, dt);
            let want = Vec3::new(tgt.x - pos.x, 0.0, tgt.z - pos.z).normalize_or_zero();
            let (mv, _) = detour123(&w, 125, pos, want * 4.5 * dt);
            let next = pos + mv;
            pos = ground35(&w, next).map_or(next, |g| g.point);
            maxy = maxy.max(pos.y);
            if pos.x > x0 + 0.05 && pos.x < x1 - 0.05 && pos.z > z0 + 0.05 && pos.z < z1 - 0.05 { inside = true; }
        }
        let flat = Vec3::new(ppos.x - pos.x, 0.0, ppos.z - pos.z).length();
        println!("plan125: end {pos:?} {flat:.2} m from the player, inside the block {inside}, max y {maxy:.2}");
        assert!(!inside && maxy < 0.2 && flat < 3.0);
    }
    /// follow127 STAIR127 (#139, USER: Troy walks out of the church, down the stairs and straight into the stone block): a porch
    /// 1.7 m up (x 6..12) with stairs (x 3.6..6, z 1..4) and a 1.7 m block right beside the stair foot (x -3..3, z -4..1.5): the
    /// goal walk from the porch to the far side of the block must go down the stairs and round the block, never into it. Old: the
    /// string-pull shortcut from porch height passed over the block (knee / chest rays above its top) -> walked off the porch into it.
    #[test]
    fn follower_stair127_porch_stairs_round_the_block() {
        let mut w = floor();
        let mut bx = |n: &str, x0: f32, x1: f32, z0: f32, z1: f32, h: f32| {
            let v = [[x0, 0.0, z0], [x1, 0.0, z0], [x1, 0.0, z1], [x0, 0.0, z1], [x0, h, z0], [x1, h, z0], [x1, h, z1], [x0, h, z1]];
            let t = [[0, 1, 5], [0, 5, 4], [1, 2, 6], [1, 6, 5], [2, 3, 7], [2, 7, 6], [3, 0, 4], [3, 4, 7], [4, 5, 6], [4, 6, 7]];
            w.add_static_mesh(n, &v, &t).unwrap();
        };
        bx("porch", 6.0, 12.0, -4.0, 4.0, 1.7);
        for i in 0..6 { bx(&format!("step{i}"), 3.6 + i as f32 * 0.4, 6.0, 1.0, 4.0, (i + 1) as f32 * 1.7 / 7.0); }
        bx("block", -3.0, 3.0, -4.0, 1.5, 1.7);
        w.sync();
        let goal = Vec3::new(-4.5, 0.0, 0.0);
        let mut pos = Vec3::new(10.0, 1.7, 0.0);
        let dt = 1.0 / 60.0;
        let (mut inside, mut stairs) = (false, false);
        for _ in 0..60 * 20 {
            crate::sr2_nav65::frame125();
            let flat = Vec3::new(goal.x - pos.x, 0.0, goal.z - pos.z).length();
            if flat < 0.5 { break; }
            let tgt = crate::sr2_nav65::steer125("t127", pos, goal, 2.5, &w, dt);
            let want = Vec3::new(tgt.x - pos.x, 0.0, tgt.z - pos.z).normalize_or_zero();
            let (mv, _) = detour123(&w, 127, pos, want * 2.5 * dt);
            let next = pos + mv;
            pos = ground35(&w, next).map_or(next, |g| g.point);
            if pos.x > -2.9 && pos.x < 2.9 && pos.z > -3.9 && pos.z < 1.4 { inside = true; }
            if pos.x > 3.6 && pos.x < 6.0 && pos.z > 1.0 && pos.z < 4.0 && pos.y > 0.2 && pos.y < 1.6 { stairs = true; }
        }
        let flat = Vec3::new(goal.x - pos.x, 0.0, goal.z - pos.z).length();
        println!("stair127: end {pos:?} {flat:.2} m from the goal, on the stairs {stairs}, inside / on the block {inside}");
        assert!(!inside && stairs && flat < 1.5 && pos.y < 0.3);
    }
}
#[cfg(test)]
mod follow126_tests {
    use super::*;
    /// follow126 DEAD126 (#140): one player step (follower 2.5 -> 2.9 m, player walking 0.3 s) does not start the follower; 4.1 m does;
    /// once moving it keeps going at 3.0 m and stops at 2.4 m.
    #[test]
    fn follower_dead126_one_step_no_twitch() {
        let id = 0xDEAD_0126;
        assert!(!go126(id, 2.9, 1.4, 0.3), "one step must not start the follower");
        assert!(!go126(id, 2.9, 0.0, 0.1));
        assert!(go126(id, 4.1, 1.4, 0.1), "beyond 4 m the follower starts");
        assert!(go126(id, 3.0, 1.4, 0.1), "moving: keeps going above 2.5 m");
        assert!(!go126(id, 2.4, 0.0, 0.1), "stops at 2.5 m");
        assert!(!go126(id, 3.0, 0.0, 0.1), "standing again: 3 m is inside the dead zone");
    }
    /// follow126 MOVE126 (#139): a script goal walk stuck without progress is put at the goal after 6 s out of view, 15 s in view.
    #[test]
    fn follower_move126_goal_stuck_fallback() {
        let id = 0x0126_60A1;
        let mut out = false;
        for _ in 0..50 { out |= goal_stuck126(id, 10.0, 0.1, true); }
        assert!(!out, "in view: not after 5 s");
        goal_reset126(id);
        let mut n = 0;
        for k in 0..70 { if goal_stuck126(id, 10.0, 0.1, false) { n = k; break; } }
        assert!((58..=61).contains(&n), "out of view after ~6 s, got step {n}");
    }
}

/// car139 CARHIT139 (#187, USER s137 'the car drives straight THROUGH the tss02 gang members'): a mission actor hit by a car at
/// >= SR1 hit_by_car ragdoll_vel_threshold_mph_npc 10 mph (VERIFIED gameplay_constants.xtbl) goes into a real ragdoll thrown along
/// the car at KRAG139_K of its speed (GUESSED; rag92 style, hit height 0.55 m) and gets up (kd114) from the landed pose; >= 40 mph
/// (high_vel_threshold_mph VERIFIED, NPC dies) the death ragdoll is thrown at the car's speed too. Before: the actor snapped to a
/// lying pose at the spot (no throw). STILWATER_CARHIT139=0 = old.
pub(crate) fn carhit139_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT139").map_or(true, |v| v.trim() != "0"))
}
const KRAG139_NPC: f32 = 10.0 * 0.44704; // VERIFIED SR1 gameplay_constants.xtbl hit_by_car ragdoll_vel_threshold_mph_npc 10
const KRAG139_K: f32 = 0.85; // GUESSED share of the car's speed the body leaves with
static KRAG139: std::sync::Mutex<Vec<(u64, Vec3)>> = std::sync::Mutex::new(Vec::new()); // car139: (actor id, throw velocity) waiting for rag123
/// car140 (#201a): env-only car-hit diag (STILWATER_CARHIT140_DIAG=1): actors within 4 m of a car box, why no hit.
fn diag140() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT140_DIAG").is_ok_and(|v| v.trim() == "1"))
}
/// car140 CARHIT140 (#201a USER s139 'the car drives straight THROUGH police officers although they ragdoll'): QA 13652 (20 m/s)
/// a run-over (killed) foot cop started the bullet-kind death ragdoll (hit at chest height, no car patch) from his pose inside the
/// car box -> the body dropped under / behind the car; 13654 (10 m/s) the thrown body left at 0.85 x car speed and the car ran
/// it over. Now: run over = the car-hit ragdoll (as CARHIT139) at the pushed-out spot, and the body leaves at KRAG140_K x the car
/// speed = (1 + e) M / (M + m) with e 0.2, M 1500 kg, m 80 kg (all GUESSED) -> ahead of the car. STILWATER_CARHIT140=0 = old.
pub(crate) fn carhit140_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_CARHIT140").map_or(true, |v| v.trim() != "0"))
}
const KRAG140_K: f32 = 1.15; // GUESSED, see carhit140_on
fn krag_k140() -> f32 { if carhit140_on() { KRAG140_K } else { KRAG139_K } }
static KILL140: std::sync::Mutex<Vec<(u64, Vec3, Vec3)>> = std::sync::Mutex::new(Vec::new()); // car140: (actor id, throw, pushed feet)

#[cfg(test)]
#[path = "corpse188_tests.rs"]
mod corpse188_tests;
