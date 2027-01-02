// SPDX-License-Identifier: Apache-2.0
//! On-foot combat and player game state (walk mode).
//!
//! Controls (walk mode): 1 / 2 select the Glock / Mac-10, 0 holsters, the
//! mouse wheel cycles; hold the right mouse button to aim (over-the-shoulder
//! camera, the body turns to the camera and plays the weapon's ready clips),
//! left mouse fires (single-shot weapons once per click, burst/automatic
//! ones while held), R reloads.
//!
//! - **Weapons** come from `weapons.xtbl` through `sr-gameplay`
//!   ([`WeaponState`]: magazine, reserve, refire delay, spread, damage).
//!   Shots are hitscan rays from the camera through the screen centre (the
//!   part of the ray in front of the player), against ped capsules and the
//!   physics world; the nearest hit wins.
//! - **Meshes**: `p_glock21c.smesh_xbox2` / `p_mac_10.smesh_xbox2` (and their
//!   PEGs) attached to the right hand bone.
//! - **Peds** (`peds.rs`): hit points from `spawn_info_ranks.xtbl` via the
//!   preset's `Spawn_Info_Rank` in `character.xtbl`; they flee from gunfire
//!   within the weapon's `Sound_Radius`, die with `gml1_fl_bk` and lie
//!   there ([`DEAD_SECONDS`] s, see peds.rs), and drop `Cash/Dollar/Min..Max`
//!   straight into the wallet.
//! - **Game state**: player health (`Hit_Points` of rank `Player`, regen
//!   from `gameplay_constants.xtbl` `player_health`), cash ([`Wallet`]) and
//!   notoriety ([`Notoriety`] with `notoriety*.xtbl`): civilian / gang
//!   shootings and kills, decay over time. [`Combat::notoriety_level`] is the
//!   seam for police spawning.
//! - **Effects** (`fx.rs`): muzzle flash, tracer, sparks/dust/chips on world
//!   hits, blood on ped hits, with textures from the game's effect PEGs.
//!
//! Core logic adopted from the incoming Codex combat seam (inventory,
//! capsule/world ray selection, weapon mesh parsing, hand attachment);
//! changes: shots no longer queue a firearm-discharge event (the game raises
//! it when police hear the shot; no police yet), civilians count for police
//! notoriety, misses get tracers too, and animation names come from the
//! verified `GML1.xtbl` groups (Pistol, Mac10 and SMG all use `gml1_ps_*`).

use crate::entities::Entities;
use crate::fx::Fx;
use crate::peds::Peds;
use crate::player::Player;
use crate::arsenal::{Pickup, Projectile, WeaponExtra}; // play2
use sr_gameplay::ExplosionProfile; // play2
use glam::{Mat4, Quat, Vec3};
use sr_anim::Anim;
use sr_formats::mesh;
use sr_formats::vpp::PackSet;
use sr_gameplay::{
    DamageEvent, DamageKind, DamagePacket, DamageReceiver, DamageTarget, DeathCause, Faction,
    FireError, Health, HealthConfig, Hit, HitKind, Notoriety, NotorietyEvent, NotorietyTables,
    RayHit, ReloadState, TriggerType, Wallet, Weapon, WeaponState,
};
use sr_physics::PhysicsWorld;
use sr_render::{
    EntityDraw, EntityInstance, EntityShade, FlyCamera, GpuModel, ModelVertex, Renderer,
    TextureData,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use winit::keyboard::KeyCode;

pub const SLOT_COUNT: usize = crate::arsenal::SLOTS.len(); // play2: one slot per weapons.xtbl Category
/// Weapons the player starts with (slot 1, 2) and their reserve rounds.
/// melee16: retail New Game starts unarmed (fists); `--give glock,mac10` arms.
pub const START_WEAPONS: [(&str, u32); 0] = [];
/// loot125 #131: gun-melee knockdowns of mission / police actors (id, hit dir) for mission/actors.rs (whip_kd125).
pub static WHIPKD125: std::sync::Mutex<Vec<(u64, Vec3)>> = std::sync::Mutex::new(Vec::new());
/// play138 #183 PRONE138: mission actors lying after a whip / throw (kd114 / WHIPKD126 fall / get-up), published by
/// Actors::update; Combat::update adds them to `downed` so RMB on them = the retail prone kick (pistol_prone_kick ->
/// gml1_1h_rd_attkd_a, VERIFIED play137) instead of the standing whip. Before: only street peds could be 'downed'.
pub static DOWNED138: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
/// play138 #183: STILWATER_PRONE138=0 = old (a lying mission actor is never 'downed').
pub fn prone138_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PRONE138").map_or(true, |v| v.trim() != "0"))
}
/// hud133 #133: STILWATER_PICKSEL133=0 = old (a walk-over pickup into an EMPTY slot while unarmed kept the fists selected).
pub fn pickupsel133_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PICKSEL133").map_or(true, |v| v.trim() != "0"))
}
/// mission126 #138: STILWATER_WHEEL126=0 = old (weapon radial on foot only; Q in a car = radio on press).
pub fn wheel126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHEEL126").map_or(true, |v| v.trim() != "0"))
}
/// play137 #185: STILWATER_WHEEL137=0 = old (in a vehicle Combat::update returned before the radial pick reached the
/// inventory and before slot_flash decayed -> pick did nothing, a radial shown at entry stayed drawn while driving).
pub fn wheel137_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHEEL137").map_or(true, |v| v.trim() != "0"))
}
/// loot125 #131: STILWATER_WHIPKD125=0 = old (gun melee only flinches mission / police actors).
pub fn whipkd125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHIPKD125").map_or(true, |v| v.trim() != "0"))
}
/// loot125 #133: retail US_Strings display names (VERIFIED misc.vpp_xbox2 us_strings.txt '<weapon>=<name>').
pub fn weapon_display125(w: &str) -> String {
    match w.to_ascii_lowercase().as_str() {
        "ak47" => "K6 Krukov", "beretta" => "VICE 9", "desert eagle" => "GDHC .50", "glock" => "NR4", "m16" => "AR-40 Xtnd",
        "mac10" => "SKR-7 Spree", "magnum" => ".44 Shepherd", "pump_action_shotgun" => "Tombstone", "rpg_launcher" => "RPG Launcher",
        "spas12" => "AS12 Riot", "tec9" => "T3K Urban", "twelve_gauge" => "12 Gauge", "baseball_bat" => "Baseball Bat",
        "grenade" => "Hand Grenade", "knife" => "Knife", "molotov" => "Molotov Cocktail", "nightstick" => "Nightstick",
        "pipe_bomb" => "Pipe Bomb", "sniper_rifle" => "McManus", "pimpcane" => "Pimp Cane",
        _ => return w.to_owned(),
    }.to_owned()
}
thread_local! {
    /// loot125 #129: turn_invulnerable mission NPC ids (mission/mod.rs fills it each frame): NPC bullets do not hurt them.
    pub static NPC_INVULN125: std::cell::RefCell<HashSet<u64>> = std::cell::RefCell::new(HashSet::new());
}
/// Weapons models are loaded for (mission NPC guns index this).
pub const MODEL_WEAPONS: [(&str, u32); 2] = [("glock", 96), ("mac10", 200)];
/// Fallback fire / reload clip lengths when a clip is missing (seconds).
const FIRE_SECONDS: f32 = 0.18;
const RELOAD_SECONDS: f32 = 1.2;
/// Keep the ready pose this long after the last shot when not aiming.
const READY_HOLD: f32 = 1.5;
/// Ped capsule (metres).
pub const PED_RADIUS: f32 = 0.3;
pub const PED_HEIGHT: f32 = 1.8;
/// Seconds a ped flees after hearing a shot / being hit.
const FLEE_SECONDS: f32 = 10.0;
/// Over-the-shoulder aim camera: distance behind the head, offset right/up.
const AIM_DIST: f32 = 2.0;
const AIM_RIGHT: f32 = 0.55;
const AIM_UP: f32 = 0.05;
const AIM_FOV: f32 = 50.0;
/// Death clips tried in order (the first one found is played, held at its end).
pub const DEATH_CLIPS: [&str; 3] = ["gml1_fl_bk", "gml1_fl_bk_down", "gml1_fl_dead"];
/// melee17: player reaction clips (key in MeleeBook.anims -> retail names, first found wins).
const PLAYER_REACT_CLIPS: &[(&str, &[&str])] = &[
    ("m17_flinch_front", &["pml1_mc_rd_flnch_frn", "gml1_mc_rd_flnch_frn"]),
    ("m17_flinch_back", &["pml1_mc_rd_flnch_bhh", "gml1_mc_rd_flnch_bhh"]),
    ("m17_flinch_left", &["pml1_mc_rd_flnfa_lft", "gml1_mc_rd_flnfa_lft"]),
    ("m17_flinch_right", &["pml1_mc_rd_flnfa_rgt", "gml1_mc_rd_flnfa_rgt"]),
    ("m17_block", &["GML1_MC_RD_Block", "gml1_mc_rd_block"]),
    ("m17_block_front", &["gml1_mc_rd_blk_flnchf"]),
    ("m17_block_back", &["gml1_mc_rd_blk_flnchb"]),
    ("m17_block_left", &["gml1_mc_rd_blk_flnchl"]),
    ("m17_block_right", &["gml1_mc_rd_blk_flnchr"]),
];
/// melee17: share of the damage that gets through a block (guessed; retail value not recovered).
const BLOCK_DAMAGE: f32 = 0.2;

// ======================================================================
// Core: inventory, targets, controller (adopted from the incoming seam)
// ======================================================================

/// Hand the weapon is held in (`Flags/Flag = left hand` in weapons.xtbl).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hand {
    Left,
    Right,
}

/// Presentation fields of a weapon record.
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponVisual {
    /// Held mesh file (no table field links it; found by name, see
    /// [`weapon_mesh_names`]).
    pub mesh: Option<String>,
    pub muzzle_effect: Option<String>,
    pub hand: Hand,
}

impl WeaponVisual {
    pub fn from_record(record: &sr_tables::Element) -> Self {
        let left = record
            .list_at("Flags", "Flag")
            .iter()
            .any(|f| f.eq_ignore_ascii_case("left hand"));
        Self {
            mesh: None,
            muzzle_effect: record
                .text_at("Muzzle_Effect")
                .map(str::to_owned)
                .filter(|s| !s.is_empty()),
            hand: if left { Hand::Left } else { Hand::Right },
        }
    }
}

#[derive(Clone, Debug)]
pub struct WeaponSlot {
    pub state: WeaponState,
    pub visual: WeaponVisual,
    pub reload_remaining: f32,
}

/// Four weapon slots; `selected = None` = holstered.
#[derive(Clone, Debug, Default)]
pub struct WeaponInventory {
    pub slots: [Option<WeaponSlot>; SLOT_COUNT],
    pub selected: Option<usize>,
}

impl WeaponInventory {
    /// Number key 1..=4; an empty slot changes nothing. 0 holsters.
    pub fn select(&mut self, number: u8) -> bool {
        if number == 0 {
            self.selected = None;
            return true;
        }
        let i = number as usize - 1;
        if i >= SLOT_COUNT || self.slots[i].is_none() {
            return false;
        }
        self.selected = Some(i);
        true
    }

    /// Mouse wheel: next / previous filled slot, through "holstered".
    pub fn cycle(&mut self, step: i32) {
        let mut order: Vec<Option<usize>> = vec![None];
        order.extend(
            (0..SLOT_COUNT)
                .filter(|i| self.slots[*i].is_some())
                .map(Some),
        );
        let at = order.iter().position(|s| *s == self.selected).unwrap_or(0) as i32;
        let n = order.len() as i32;
        self.selected = order[(at + step).rem_euclid(n) as usize];
    }

    pub fn current(&self) -> Option<&WeaponSlot> {
        self.selected.and_then(|i| self.slots.get(i)?.as_ref())
    }

    /// play2: add a weapon to its category slot. The same weapon adds
    /// ammo; another weapon in that slot is replaced only when `replace`.
    /// Returns the slot when anything changed.
    pub fn give(&mut self, w: &Weapon, visual: &WeaponVisual, ammo: u32, replace: bool) -> Option<usize> {
        let i = crate::arsenal::slot_of(w)?;
        match self.slots[i].as_mut() {
            Some(s) if s.state.weapon.name.eq_ignore_ascii_case(&w.name) => {
                let before = s.state.reserve;
                s.state.add_reserve(ammo);
                (s.state.reserve != before).then_some(i)
            }
            Some(_) if !replace => None,
            _ => {
                self.slots[i] = Some(WeaponSlot {
                    state: WeaponState::new(w, ammo),
                    visual: visual.clone(),
                    reload_remaining: 0.0,
                });
                Some(i)
            }
        }
    }

    /// play2: (slot, weapon name, magazine, reserve) of every filled slot.
    pub fn listing(&self) -> Vec<(usize, String, u32, u32)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|s| (i, s.state.weapon.name.clone(), s.state.magazine, s.state.reserve)))
            .collect()
    }
}

/// Inventory from `weapons.xtbl` (case-insensitive names; missing ones are
/// skipped with a warning). The first weapon is selected.
pub fn inventory_from_tables(
    tables: &sr_tables::TableSet,
    weapons: &[(&str, u32)],
) -> anyhow::Result<WeaponInventory> {
    let map = Weapon::load_map(tables).map_err(|e| anyhow::anyhow!("weapons.xtbl: {e}"))?;
    let raw = tables
        .get("weapons")
        .map_err(|e| anyhow::anyhow!("weapons.xtbl: {e}"))?;
    let mut inv = WeaponInventory::default();
    for (_i, (name, reserve)) in weapons.iter().take(SLOT_COUNT).enumerate() {
        let Some(w) = map.get(&name.to_ascii_lowercase()) else {
            log::warn!("combat: weapon {name} not in weapons.xtbl");
            continue;
        };
        let visual = raw
            .records()
            .iter()
            .find(|r| {
                r.text_at("Name")
                    .is_some_and(|n| n.eq_ignore_ascii_case(name))
            })
            .map(WeaponVisual::from_record)
            .unwrap_or(WeaponVisual {
                mesh: None,
                muzzle_effect: None,
                hand: Hand::Right,
            });
        inv.give(w, &visual, *reserve, true); // play2: by category slot
    }
    inv.selected = (0..SLOT_COUNT).find(|i| inv.slots[*i].is_some());
    Ok(inv)
}

/// Candidate held-mesh files for a weapon (`p_<name>` is the verified
/// pattern for the shipped pickups: `p_glock21c`, `p_mac_10`, `p_tec9`).
pub fn weapon_mesh_names(weapon: &str) -> Vec<String> {
    let w = weapon.to_ascii_lowercase();
    let known: &[&str] = match w.as_str() {
        "glock" | "glockl" => &["p_glock21c"],
        "mac10" | "mac10l" => &["p_mac_10"],
        "tec9" => &["p_tec9"],
        "tec9b" => &["p_tec9b"],
        "pump_action_shotgun" | "twelve_gauge" => &["p_dblb_shotgun"],
        _ => &[],
    };
    let mut out: Vec<String> = known.iter().map(|s| format!("{s}.smesh_xbox2")).collect();
    out.push(format!("p_{w}.smesh_xbox2"));
    out.push(format!("{w}.smesh_xbox2"));
    out
}

/// A vertical capsule for ray tests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capsule {
    pub bottom: Vec3,
    pub top: Vec3,
    pub radius: f32,
}

impl Capsule {
    /// Standing human at `feet`.
    pub fn standing(feet: Vec3) -> Self {
        Self {
            bottom: feet + Vec3::Y * PED_RADIUS,
            top: feet + Vec3::Y * (PED_HEIGHT - PED_RADIUS),
            radius: PED_RADIUS,
        }
    }

    fn valid(self) -> bool {
        self.bottom.is_finite()
            && self.top.is_finite()
            && self.radius.is_finite()
            && self.radius > 0.0
    }
}

/// A shootable actor for one frame. The controller applies damage to
/// `receiver`; the caller keeps receivers between frames.
#[derive(Clone, Debug)]
pub struct CombatTarget {
    pub id: u64,
    pub capsule: Capsule,
    pub faction: Option<Faction>,
    pub receiver: DamageReceiver,
}

/// Rays against the world (the physics world in the exe, fakes in tests).
pub trait ShotWorld {
    /// (distance, point, normal)
    fn shot_ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<(f32, Vec3, Vec3)>;
}

impl ShotWorld for PhysicsWorld {
    fn shot_ray(&self, origin: Vec3, dir: Vec3, max: f32) -> Option<(f32, Vec3, Vec3)> {
        // Cars included: bullets stop at them.
        self.raycast(origin, dir, max)
            .map(|h| (h.distance, h.point, h.normal))
    }
}

/// Spread multiplier state from the player's speed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MovementState {
    #[default]
    Still,
    Walk,
    Run,
    Sprint,
}

impl MovementState {
    pub fn from_speed(speed: f32) -> Self {
        if speed < 0.3 {
            Self::Still
        } else if speed < 2.6 {
            Self::Walk
        } else if speed < 5.5 {
            Self::Run
        } else {
            Self::Sprint
        }
    }

    fn spread(self, w: &Weapon) -> f32 {
        let m = &w.player_spread.movement;
        match self {
            Self::Still => 1.0,
            Self::Walk => m.walk,
            Self::Run => m.run,
            Self::Sprint => m.sprint,
        }
    }
}

/// One frame of player input.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CombatInput {
    /// Number key pressed this frame (0 = holster).
    pub select: Option<u8>,
    /// Mouse wheel steps this frame.
    pub cycle: i32,
    pub aim: bool,
    /// Fire button held / pressed this frame.
    pub fire_held: bool,
    pub fire_pressed: bool,
    pub reload: bool,
    pub movement: MovementState,
    /// melee16: secondary (RMB while unarmed) / special (MMB, X) attack pressed.
    pub alt_pressed: bool,
    pub special_pressed: bool,
}

/// What the weapon pose should be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionState {
    None,
    Fire,
    Reload,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShotEvent {
    pub hit: Hit,
    pub target: Option<u64>,
    /// Shot direction (after spread).
    pub dir: Vec3,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetDamage {
    pub target: u64,
    pub event: DamageEvent,
}

/// Result of one controller step.
#[derive(Clone, Debug, Default)]
pub struct CombatFrame {
    pub shots: Vec<ShotEvent>,
    pub damage: Vec<TargetDamage>,
    pub notoriety: Vec<(Faction, NotorietyEvent, bool)>,
    pub fire_error: Option<FireError>,
    /// A shot left the barrel this frame.
    pub fired: bool,
    pub reload_started: bool,
    /// play2: a melee swing / a throw / a launch started this frame.
    pub melee: bool,
    pub launched: bool,
    /// play2: explosions this frame (point, explosion name).
    pub blasts: Vec<(Vec3, String)>,
}

/// The player's combat state: weapons, health, wallet, notoriety.
#[derive(Clone, Debug)]
pub struct CombatController {
    pub inventory: WeaponInventory,
    pub health: DamageReceiver,
    pub wallet: Wallet,
    pub notoriety: Notoriety,
    /// Reload / fire clip lengths (from the clips when loaded).
    pub reload_seconds: f32,
    pub fire_seconds: f32,
    pub now: f32,
    pub action: ActionState,
    pub action_time: f32,
    pub since_shot: f32,
    pub aiming: bool,
    /// play2: flying projectiles, explosions.xtbl, extra weapon fields,
    /// the player's feet (explosion self-damage, melee reach).
    pub projectiles: Vec<Projectile>,
    pub explosions: HashMap<String, ExplosionProfile>,
    pub extras: HashMap<String, WeaponExtra>,
    pub player_pos: Vec3,
    /// play136 DRAW136: 'weapon raised' time (s) of the current group's 'stand to ready' clip (0 = off / no clip), the clip length,
    /// time since the raise started (None = not raising), a shot asked for during the raise (fired at 'weapon raised').
    pub raise136: f32,
    pub raise_len136: f32,
    pub raising136: Option<f32>,
    pend136: bool,
    /// cops147 NOTOR147: police witness this frame (Combat::update); None = never computed (tests) -> detected.
    pub witness147: Option<bool>,
    /// gang175 NOTOR175 (#264): retail 'recently attacked' lists.
    pub sender175: crate::gang175::Sender175,
}

impl Default for CombatController {
    fn default() -> Self {
        Self::new(
            WeaponInventory::default(),
            Health::new(HealthConfig::default()),
            Notoriety::default(),
        )
    }
}

impl CombatController {
    pub fn new(inventory: WeaponInventory, health: Health, notoriety: Notoriety) -> Self {
        let mut notoriety = notoriety;
        notoriety.retail147 = notor147_on(); // cops147 NOTOR147 (#264)
        // No witness system yet: police always "detect" the player (guess).
        notoriety.set_detected(Faction::Police, true);
        Self {
            inventory,
            health: DamageReceiver::new(health),
            wallet: Wallet::new(0),
            notoriety,
            reload_seconds: RELOAD_SECONDS,
            fire_seconds: FIRE_SECONDS,
            now: 0.0,
            action: ActionState::None,
            action_time: 0.0,
            since_shot: f32::INFINITY,
            aiming: false,
            projectiles: Vec::new(),
            explosions: HashMap::new(),
            extras: HashMap::new(),
            player_pos: Vec3::ZERO,
            raise136: 0.0, // play136
            raise_len136: 0.0,
            raising136: None,
            pend136: false,
            witness147: None, // cops147
            sender175: Default::default(), // gang175
        }
    }

    /// Time-only update (also when not in walk mode): regen, notoriety decay.
    pub fn tick(&mut self, dt: f32) -> Vec<sr_gameplay::DispatchRequest> {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        self.now += dt;
        self.since_shot += dt;
        self.health.health.tick(dt);
        // coord123 COPS123 (#111 USER 'I can't get cop notoriety'): Notoriety::reset (new game, death, save load, shops pay-off,
        // mission notoriety_reset) clears `detected`, which only CombatController::new set -> after a NEW GAME every
        // civilian kill / shooting (retail Check_Detection events) was dropped: USER log 23:43:57 'killed PD_X_F_GenericYoung-02;
        // notoriety police 0 (0 pts)'. No witness system yet: the police always detect the player (as at startup).
        if cops123_on() { let w = if notor147_on() { self.witness147.unwrap_or(true) } else { true }; self.notoriety.set_detected(Faction::Police, w); } // cops147 NOTOR147: retail witness rule
        self.notoriety.tick(self.now, dt)
    }

    /// anim33: weapon-up for the MOVER (strafe facing the camera, no sprint): aiming or just fired.
    /// A reload alone no longer counts (retail plays reload as an upper-body layer over normal
    /// locomotion; "walk reload" / "run reload" in GML1.xtbl share one RelMv clip). STILWATER_RELOAD33=0 = old.
    pub fn move_ready33(&self) -> bool {
        if !reload33() {
            return self.ready();
        }
        self.inventory.current().is_some()
            && (self.aiming || self.since_shot < READY_HOLD || self.action == ActionState::Fire || self.raising136.is_some() /* play136 */)
    }

    /// Ready pose wanted (aiming or just fired / reloading).
    pub fn ready(&self) -> bool {
        self.inventory.current().is_some()
            && (self.aiming || self.since_shot < READY_HOLD || self.action != ActionState::None || self.raising136.is_some() /* play136 */)
    }

    fn stow_weapon(&mut self) {
        if let Some(slot) = self.inventory.selected.and_then(|i| self.inventory.slots.get_mut(i))
            .and_then(Option::as_mut)
        {
            slot.state.cancel_reload();
        }
        self.action = ActionState::None;
        self.aiming = false;
        self.since_shot = f32::INFINITY;
    }

    /// One walk-mode frame (after [`CombatController::tick`]): selection,
    /// reload, fire. `origin`/`dir` = the shot ray; damage goes to the
    /// `targets`' receivers.
    pub fn step(
        &mut self,
        dt: f32,
        input: CombatInput,
        origin: Vec3,
        dir: Vec3,
        world: &impl ShotWorld,
        targets: &mut [CombatTarget],
    ) -> CombatFrame {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.25)
        } else {
            0.0
        };
        let mut out = CombatFrame::default();
        let up_before136 = self.move_ready33(); // play136 DRAW136: weapon already up before this frame?
        self.tick_projectiles(dt, world, targets, &mut out); // play2
        // Switching weapons cancels a reload.
        let before = self.inventory.selected;
        if let Some(n) = input.select {
            self.inventory.select(n);
        }
        if input.cycle != 0 {
            self.inventory.cycle(input.cycle.signum());
        }
        if self.inventory.selected != before {
            self.raising136 = None; // play136
            self.pend136 = false;
            if let Some(i) = before
                && let Some(s) = self.inventory.slots[i].as_mut()
            {
                s.state.cancel_reload();
            }
            self.action = ActionState::None;
        }
        self.aiming = input.aim && self.inventory.current().is_some();
        // Action timers.
        if self.action != ActionState::None {
            self.action_time += dt;
            let len = if self.action == ActionState::Fire {
                self.fire_seconds
            } else {
                self.reload_seconds
            };
            if self.action_time >= len && self.action == ActionState::Fire {
                self.action = ActionState::None;
            }
        }
        let (reload_len, now, aiming) = (self.reload_seconds, self.now, self.aiming);
        let Some(i) = self.inventory.selected else {
            return out;
        };
        let Some(mut slot) = self.inventory.slots[i].take() else {
            return out;
        };
        slot.state.advance(dt);
        slot.state.set_fine_aim(aiming);
        let m = input.movement.spread(&slot.state.weapon);
        slot.state.set_movement(m);
        if slot.state.reload == ReloadState::Reloading {
            slot.reload_remaining -= dt;
            if slot.reload_remaining <= 0.0 {
                slot.state.commit_reload();
                self.action = ActionState::None;
            }
        } else {
            let empty = slot.state.magazine == 0 && slot.state.weapon.magazine_size > 0;
            let auto_reload = empty && input.fire_pressed;
            if (input.reload || auto_reload) && slot.state.begin_reload() {
                slot.reload_remaining = reload_len.max(0.05);
                self.action = ActionState::Reload;
                self.action_time = 0.0;
                out.reload_started = true;
            }
        }
        let held_fire = matches!(
            slot.state.weapon.trigger,
            TriggerType::Automatic | TriggerType::Burst
        );
        let want = if held_fire {
            input.fire_held
        } else {
            input.fire_pressed
        };
        // play136 DRAW136 (#143): retail GML1 'stand to ready' (gml1_ps_sd_to_rd, Blocking Anim) raises the lowered gun first and
        // its 'weapon raised' trigger (frame 4 pistol/AK, VERIFIED GML1.xtbl) is where the shot leaves; before, the first shot
        // fired at once from the lowered 'sd' pose (draw frame at the hip). Standing only (retail action of the stand states);
        // a shot asked for during the raise is fired at the trigger. 30 frames/s GUESSED (as melee.rs FRAME).
        let mut want = want;
        if self.raise136 > 0.0 && !slot.state.weapon.is_projectile() && !slot.state.weapon.is_melee() {
            if let Some(t) = self.raising136.as_mut() { *t += dt; }
            if self.raising136.is_none() && !up_before136 && (want || self.aiming) && input.movement == MovementState::Still
                && slot.state.reload != ReloadState::Reloading {
                self.raising136 = Some(0.0);
                log::info!("draw136: stand to ready ({} shot pending)", if want { "first" } else { "no" });
            }
            if let Some(t) = self.raising136 {
                if t < self.raise136 {
                    if want { self.pend136 = true; }
                    want = false;
                } else {
                    if self.pend136 { want = true; self.pend136 = false; log::info!("draw136: weapon raised at {t:.3} s -> shot"); }
                    if want || t >= self.raise_len136 { self.raising136 = None; }
                }
            }
        }
        if want
            && slot.state.reload != ReloadState::Reloading
            && !slot.state.weapon.is_projectile()
            && !slot.state.weapon.is_melee()
        {
            let ids = std::cell::RefCell::new(Vec::<Option<u64>>::new());
            let dirs = std::cell::RefCell::new(Vec::<Vec3>::new());
            let ray = |o: Vec3, d: Vec3, max: f32| {
                let found = ray_targets(world, targets, o, d, max);
                ids.borrow_mut().push(found.as_ref().and_then(|f| f.1));
                dirs.borrow_mut().push(d);
                found.map(|f| f.0)
            };
            match slot.state.fire_all(origin, dir, &ray) {
                Ok(hits) => {
                    out.fired = true;
                    self.action = ActionState::Fire;
                    self.action_time = 0.0;
                    self.since_shot = 0.0;
                    let (ids, dirs) = (ids.into_inner(), dirs.into_inner());
                    for (k, hit) in hits.into_iter().enumerate() {
                        let target = ids.get(k).copied().flatten();
                        let d = dirs.get(k).copied().unwrap_or(dir);
                        out.shots.push(ShotEvent {
                            hit,
                            target,
                            dir: d,
                        });
                        let Some(id) = target else { continue };
                        let Some(t) = targets.iter_mut().find(|t| t.id == id) else {
                            continue;
                        };
                        if t.receiver.health.is_dead() {
                            continue;
                        }
                        // play150 HEAD150: retail: a player's bullet through the head sphere does Headshot_multiplier (3.0) times the damage.
                        let head = head150(&t.capsule, origin, d, hit.distance);
                        if head { log::info!("head150: headshot on {id} ({:.0} -> {:.0} dmg)", hit.damage, hit.damage * HEADSHOT150); }
                        let packet = DamagePacket {
                            amount: hit.damage * if head { HEADSHOT150 } else { 1.0 },
                            kind: DamageKind::Ballistic,
                            target: DamageTarget::Npc,
                            impulse: d * slot.state.weapon.ragdoll_force_shoot,
                            cause: DeathCause::Damage,
                        };
                        crate::ragdoll::shot_force55(slot.state.weapon.ragdoll_force_shoot); // feedback55: RAG55 bullet push
                        let event =
                            sr_gameplay::apply_damage(&mut t.receiver, packet, hit.position);
                        out.damage.push(TargetDamage { target: id, event });
                        let (tid, tf) = (t.id, t.faction);
                        self.note175(tid, tf, event.killed, false, 1.0, now, &mut out); // gang175 NOTOR175 (#264)
                    }
                }
                Err(e) => out.fire_error = Some(e),
            }
        }
        // play2: melee swings and thrown / launched weapons.
        if want && slot.state.reload != ReloadState::Reloading {
            if slot.state.weapon.is_melee() {
                self.swing(&slot, dir, targets, &mut out);
            } else if slot.state.weapon.is_projectile() {
                self.throw(&mut slot, origin, dir, &mut out);
            }
        }
        self.inventory.slots[i] = Some(slot);
        out
    }

    /// play2: hurt one target (notoriety and damage events like a bullet).
    pub(crate) fn hurt(&mut self, t: &mut CombatTarget, packet: DamagePacket, at: Vec3, out: &mut CombatFrame) {
        if t.receiver.health.is_dead() {
            return;
        }
        let event = sr_gameplay::apply_damage(&mut t.receiver, packet, at);
        out.damage.push(TargetDamage { target: t.id, event });
        let mult = if packet.kind == DamageKind::Explosion && self.inventory.current().is_some_and(|s| s.state.weapon.name.to_ascii_lowercase().starts_with("rpg_")) { 3.0 } else { 1.0 }; // gang175: the launcher is still in his hands
        self.note175(t.id, t.faction, event.killed, packet.kind == DamageKind::Melee, mult, self.now, out); // gang175 NOTOR175 (#264)
    }

    /// gang175 NOTOR175 (#264): notoriety of one hit on `id` by the retail sender rules (gang175.rs); switch off = one event per hit.
    pub(crate) fn note175(&mut self, id: u64, victim: Option<Faction>, killed: bool, melee: bool, mult: f32, now: f32, out: &mut CombatFrame) {
        if killed && matches!(victim, Some(Faction::LosCarnales | Faction::ViceKings | Faction::Rollers)) { crate::respect178::gang_kill(); } // act178: retail sub_82482098
        if !crate::gang175::notor175_on() || !notor147_on() {
            let (faction, ev) = notoriety_event(victim, killed);
            let accepted = self.notoriety.add_event(faction, ev, now);
            out.notoriety.push((faction, ev, accepted));
            log::info!("notor175: OLD {} {faction:?} accepted {accepted} (police {:.0} pts lvl {})", ev.name(), self.notoriety.get_points(Faction::Police), self.notoriety.get_level(Faction::Police));
            return;
        }
        let s = self.sender175.hit(id, victim, killed, melee, now);
        if let Some(f) = s.refresh { self.notoriety.refresh175(f, now); }
        for (f, ev, det) in s.events {
            let accepted = self.notoriety.add_event175(f, ev, now, det, mult);
            out.notoriety.push((f, ev, accepted));
            log::info!("notor175: {} {f:?} x{mult:.0} accepted {accepted} witness {:?} (police {:.0} pts lvl {})", ev.name(), self.witness147, self.notoriety.get_points(Faction::Police), self.notoriety.get_level(Faction::Police));
        }
    }

    /// play2: a melee attack: every target within `Range_Max` (+ capsule
    /// radius) and inside `Fire_Cone_Angle` takes `Damage_Max/NPC_Damage`.
    /// The swing is locked out for the attack clip (`fire_seconds`); the hit
    /// lands at once (the retail hit window is GUESSED away).
    fn swing(&mut self, slot: &WeaponSlot, dir: Vec3, targets: &mut [CombatTarget], out: &mut CombatFrame) {
        if self.action == ActionState::Fire {
            return;
        }
        let w = &slot.state.weapon;
        let reach = w.range_max_m.max(1.0) + PED_RADIUS;
        let half_cone = (w.fire_cone_angle_deg.max(30.0) * 0.5).to_radians();
        let flat = Vec3::new(dir.x, 0.0, dir.z).normalize_or(Vec3::NEG_Z);
        let me = self.player_pos;
        let damage = w.damage_max_npc;
        let mut hit = Vec::new();
        for (k, t) in targets.iter().enumerate() {
            let c = crate::arsenal::capsule_centre(&t.capsule);
            let d = Vec3::new(c.x - me.x, 0.0, c.z - me.z);
            if d.length() <= reach && (c.y - me.y).abs() < 2.0 && flat.angle_between(d.normalize_or(flat)) <= half_cone {
                hit.push(k);
            }
        }
        for k in hit {
            let at = crate::arsenal::capsule_centre(&targets[k].capsule);
            let packet = DamagePacket {
                amount: damage,
                kind: DamageKind::Melee,
                target: DamageTarget::Npc,
                impulse: flat * w.ragdoll_force_shoot.max(100.0),
                cause: DeathCause::Damage,
            };
            let mut t = targets[k].clone();
            self.hurt(&mut t, packet, at, out);
            targets[k] = t;
        }
        out.melee = true;
        self.action = ActionState::Fire;
        self.action_time = 0.0;
        self.since_shot = 0.0;
    }

    /// play2: throw a grenade / molotov / pipe bomb, or launch a rocket.
    fn throw(&mut self, slot: &mut WeaponSlot, origin: Vec3, dir: Vec3, out: &mut CombatFrame) {
        if self.action == ActionState::Fire {
            return;
        }
        // Thrown weapons have a 1-round "magazine": refill it from the
        // reserve at once (no reload clip for thrown items).
        if slot.state.magazine == 0 && thrown(&slot.state.weapon) && slot.state.begin_reload() {
            slot.state.commit_reload();
        }
        let miss = |_: Vec3, _: Vec3, _: f32| None;
        if slot.state.fire_all(origin, dir, &miss).is_err() {
            return;
        }
        let w = slot.state.weapon.clone();
        let extra = self.extras.get(&w.name.to_ascii_lowercase()).cloned().unwrap_or_default();
        let start = self.player_pos + Vec3::Y * 1.5 + Vec3::new(dir.x, 0.0, dir.z).normalize_or(Vec3::NEG_Z) * if crate::mission::mover185::gunner() && PASSENGER75.load(std::sync::atomic::Ordering::Relaxed) { 3.2 } else { 0.7 }; // mover185: clear of the own car
        self.projectiles.push(Projectile::launch(&w, &extra, start, dir));
        out.launched = true;
        self.action = ActionState::Fire;
        self.action_time = 0.0;
        self.since_shot = 0.0;
        if slot.state.magazine == 0 && thrown(&w) && slot.state.begin_reload() {
            slot.state.commit_reload();
        }
    }

    /// play2: move the projectiles; explode the ones that go off.
    fn tick_projectiles(&mut self, dt: f32, world: &impl ShotWorld, targets: &mut [CombatTarget], out: &mut CombatFrame) {
        let mut blasts = Vec::new();
        self.projectiles.retain_mut(|p| match p.step(dt, world, targets) {
            Some(at) => {
                blasts.push((at, p.weapon.clone(), p.explosion.clone()));
                false
            }
            None => true,
        });
        for (at, weapon, name) in blasts {
            let name = name.unwrap_or_default();
            let profile = self.explosions.get(&name.to_ascii_lowercase()).copied();
            let fire = self.extras.get(&weapon.to_ascii_lowercase()).map_or(0.0, |e| e.fire_dps);
            out.blasts.push((at, name.clone()));
            let Some(mut e) = profile else {
                log::warn!("arsenal: no explosion {name:?} for {weapon}");
                continue;
            };
            if fire > 0.0 {
                // Molotov: the explosion itself does no damage; its fire burns.
                e.damage_max = e.damage_max.max(fire * crate::arsenal::MOLOTOV_BURN_SECONDS);
                e.damage_min = e.damage_min.max(fire * crate::arsenal::MOLOTOV_BURN_SECONDS);
            }
            crate::mission::mover185::blast(at, &e); // mover185: the lc10 jet
            for k in 0..targets.len() {
                let c = crate::arsenal::capsule_centre(&targets[k].capsule);
                if let Some(mut packet) = e.packet_at(at, c, DamageTarget::Npc) {
                    if fire > 0.0 {
                        packet.kind = DamageKind::Fire;
                    }
                    let mut t = targets[k].clone();
                    self.hurt(&mut t, packet, c, out);
                    targets[k] = t;
                }
            }
            let me = self.player_pos + Vec3::Y * 0.9;
            if let Some(packet) = e.packet_at(at, me, DamageTarget::Player) {
                self.health.health.damage(packet.amount, DeathCause::Explosion);
                log::info!("arsenal: {name} {:.1} m from the player: {:.0} damage", (me - at).length(), packet.amount);
            }
        }
    }
}

/// play2: a thrown item (1-round magazine refilled from the reserve).
fn thrown(w: &Weapon) -> bool {
    matches!(w.ammo_type, sr_gameplay::AmmoType::Thrown)
}

/// coord123 COPS123 (#111): STILWATER_COPS123=0 = old (police 'detected' lost after any notoriety reset).
pub fn cops123_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_COPS123").map_or(true, |v| v.trim() != "0"))
}

/// phys142 NOTOR142 (#228 USER s141 'no cop notoriety when I drive peds down'): car hits never raised notoriety (only
/// weapon / melee hits, robbery, grabs did). Car-hit paths (peds.rs npc21 / rag139 crowd hits, mission/actors.rs car_hits124
/// mission actors + foot cops) queue (car position, preset, killed, player's car known) here; Combat::update drains the
/// queue: hits by the PLAYER's car add the retail notoriety.xtbl event by the victim's faction (character.xtbl team):
/// knocked down = civilian / police / gang ASSAULT, killed = civilian / police / gang KILL (GUESSED mapping: retail has no
/// run-over event; 'car assault' = attacking a car). STILWATER_NOTOR142=0 = old (no notoriety from car hits).
/// cops147 NOTOR147 (#264, default ON, =0 old): retail notoriety rules VERIFIED in the exe: per-level point steps
/// (notoriety_levels limits are per level, not cumulative), Max_Level gate, Min_Level floor only when a cop witnessed it,
/// unwitnessed Check_Detection events = points/4 (min 1), +25 % bar after a level up. Witness = a police ped within 40 m
/// (ai_rank_attribs Detection_cone_length_far, VERIFIED) with line of sight (cone angle not used: GUESSED).
pub fn notor147_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NOTOR147").map_or(true, |v| v.trim() != "0"))
}
pub fn notor142_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NOTOR142").map_or(true, |v| v.trim() != "0"))
}
/// phys142 NOTOR142: (car box centre / hit origin, victim preset, killed, Some(by the player's car) or None = decide by distance).
static CARHIT142: std::sync::Mutex<Vec<(Vec3, String, bool, Option<bool>)>> = std::sync::Mutex::new(Vec::new());
/// phys142 NOTOR142: queue one car hit (see notor142_on).
pub(crate) fn car_hit142(at: Vec3, preset: &str, killed: bool, by_player: Option<bool>) {
    if !notor142_on() { return; }
    if let Ok(mut q) = CARHIT142.lock() { if q.len() < 64 { q.push((at, preset.to_string(), killed, by_player)); } }
}
/// phys142 NOTOR142: car hit -> (faction, retail event).
pub fn car_notoriety_event142(faction: Option<Faction>, killed: bool) -> (Faction, NotorietyEvent) {
    if killed { return notoriety_event(faction, true); }
    match faction {
        None => (Faction::Police, NotorietyEvent::CivilianAssault),
        Some(Faction::Police) => (Faction::Police, NotorietyEvent::PoliceAssault),
        Some(f) => (f, NotorietyEvent::GangAssault),
    }
}

/// Notoriety for hitting / killing an actor of `faction` (`None` =
/// civilian: police notoriety).
pub fn notoriety_event(faction: Option<Faction>, killed: bool) -> (Faction, NotorietyEvent) {
    match faction {
        None => (
            Faction::Police,
            if killed {
                NotorietyEvent::CivilianKill
            } else {
                NotorietyEvent::CivilianShooting
            },
        ),
        Some(Faction::Police) => (
            Faction::Police,
            if killed {
                NotorietyEvent::PoliceKill
            } else {
                NotorietyEvent::PoliceShooting
            },
        ),
        Some(f) => (
            f,
            if killed {
                NotorietyEvent::GangKill
            } else {
                NotorietyEvent::GangShooting
            },
        ),
    }
}

/// car131b KILL158 QA only (mission_bot33 STILWATER_KILL158_QA): the real shot ray (world + standing capsules of `views`, ray_targets)
/// -> (target id hit or None, hit distance, world hit distance).
pub(crate) fn qa_ray158(world: &impl ShotWorld, views: &[crate::peds::PedView], origin: Vec3, dir: Vec3) -> Option<(Option<u64>, f32, Option<f32>)> {
    let targets: Vec<CombatTarget> = views.iter().map(|v| CombatTarget { id: v.id, capsule: Capsule::standing(v.feet), faction: None, receiver: DamageReceiver::new(Health::with_maximum(100.0)) }).collect();
    let d = dir.normalize_or_zero();
    let w = world.shot_ray(origin, d, 150.0).map(|h| h.0);
    ray_targets(world, &targets, origin, d, 150.0).map(|(h, id)| (id, h.distance, w))
}

/// play150 HEAD150: exe cvar Headshot_multiplier = 3.0 (VERIFIED, applied in sub_824581C8 only when the shooter is the player).
pub const HEADSHOT150: f32 = 3.0;
/// Does the bullet ray pass through the head? Retail: ray vs sphere (gameplay_constants.xtbl <Headshots>: radius 0.14, 0.04 above the
/// neck/head bone; VERIFIED sub_82455CF8). The targets here are standing capsules without bones: the sphere is swept over the head of
/// a 1.8 m person, 1.58 .. 1.72 m (GUESSED). STILWATER_HEAD150=0 = old (no headshots).
pub fn head150(c: &Capsule, origin: Vec3, dir: Vec3, dist: f32) -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("STILWATER_HEAD150").map_or(true, |v| v.trim() != "0")) || !c.valid() { return false; }
    let head = Capsule { bottom: c.top + Vec3::Y * 0.08, top: c.top + Vec3::Y * 0.22, radius: 0.14 };
    ray_capsule(origin, dir.normalize_or_zero(), head, dist + 1.0).is_some()
}

/// Nearest of: target capsules (alive) and the world.
fn ray_targets(
    world: &impl ShotWorld,
    targets: &[CombatTarget],
    origin: Vec3,
    dir: Vec3,
    max: f32,
) -> Option<(RayHit, Option<u64>)> {
    if !origin.is_finite() || !dir.is_finite() || !max.is_finite() || max <= 0.0 {
        return None;
    }
    let d = dir.normalize_or_zero();
    if d.length_squared() < 0.5 {
        return None;
    }
    let world_hit = world.shot_ray(origin, d, max);
    let limit = world_hit.map_or(max, |h| h.0);
    let thru158 = world_hit.is_some() && crate::mission::actors::car128::kill158_on(); // car131b KILL158
    let mut best: Option<(f32, Vec3, u64)> = None;
    for t in targets {
        if t.receiver.health.is_dead() || !t.capsule.valid() {
            continue;
        }
        // car131b KILL158 (#158): a script-seated NPC is reached through his car's hull (glass / door skin within HULL158 m, GUESSED)
        let limit = if thru158 && crate::mission::actors::car128::seated158(t.id).is_some() { (limit + crate::mission::actors::car128::HULL158).min(max) } else { limit };
        if let Some((dist, n)) = ray_capsule(origin, d, t.capsule, limit)
            && best.is_none_or(|b| dist < b.0)
        {
            best = Some((dist, n, t.id));
        }
    }
    if let Some((distance, normal, id)) = best {
        let hit = RayHit {
            kind: HitKind::Target,
            target: DamageTarget::Npc,
            position: origin + d * distance,
            normal,
            distance,
        };
        return Some((hit, Some(id)));
    }
    world_hit.map(|(distance, position, normal)| {
        (
            RayHit {
                kind: HitKind::World,
                target: DamageTarget::Object,
                position,
                normal,
                distance,
            },
            None,
        )
    })
}

/// Ray vs capsule: (distance, outward normal).
pub fn ray_capsule(origin: Vec3, dir: Vec3, c: Capsule, max: f32) -> Option<(f32, Vec3)> {
    let (a, b, r) = (c.bottom, c.top, c.radius);
    let ba = b - a;
    let baba = ba.dot(ba);
    let oa = origin - a;
    let bard = ba.dot(dir);
    let baoa = ba.dot(oa);
    let rdoa = dir.dot(oa);
    let oaoa = oa.dot(oa);
    let mut best: Option<f32> = None;
    if baba > 1.0e-8 {
        let aa = baba - bard * bard;
        let bb = baba * rdoa - baoa * bard;
        let cc = baba * oaoa - baoa * baoa - r * r * baba;
        let h = bb * bb - aa * cc;
        if h >= 0.0 && aa.abs() > 1.0e-8 {
            let t = (-bb - h.sqrt()) / aa;
            let y = baoa + t * bard;
            if t >= 0.0 && t <= max && y > 0.0 && y < baba {
                best = Some(t);
            }
        }
    }
    for center in [a, b] {
        let oc = origin - center;
        let bq = oc.dot(dir);
        let cq = oc.dot(oc) - r * r;
        let h = bq * bq - cq;
        if h >= 0.0 {
            let t = -bq - h.sqrt();
            if t >= 0.0 && t <= max {
                best = Some(best.map_or(t, |o: f32| o.min(t)));
            }
        }
    }
    let t = best?;
    let p = origin + dir * t;
    let u = if baba > 1.0e-8 {
        ((p - a).dot(ba) / baba).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some((t, (p - (a + ba * u)).normalize_or_zero()))
}

// ======================================================================
// Weapon meshes
// ======================================================================

/// A rigid weapon mesh ready for `Renderer::upload_model`, in the mesh's own
/// space (engine convention: X mirrored by `sr_formats::mesh`).
#[derive(Clone, Debug)]
pub struct WeaponMesh {
    pub name: String,
    pub vertices: Vec<ModelVertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<EntityDraw>,
    pub min: Vec3,
    pub max: Vec3,
}

impl WeaponMesh {
    /// Parse a version-28 `.smesh_xbox2`.
    pub fn parse(name: &str, data: &[u8]) -> anyhow::Result<Self> {
        Self::parse_with122(name, data, false)
    }

    /// follow122 #108 GRIP122 (STILWATER_GRIP122, default ON, =0 old vertex guess): gameplay-held weapons are placed
    /// by the mesh's own `weapon_handle` tag like retail (VERIFIED: smesh tag records name[0x40], u32 0, float3 pos,
    /// float4 quat xyzw; exe attaches by weapon_handle). The hand tag holds inverse(handle) (position + rotation).
    /// Quat sense GUESSED (STILWATER_GRIP122_CONJ=1 = conjugate, QA). Cutscenes keep `parse` (tuned offsets).
    pub fn parse_held122(name: &str, data: &[u8]) -> anyhow::Result<Self> {
        Self::parse_with122(name, data, grip122_on())
    }

    fn parse_with122(name: &str, data: &[u8], grip122: bool) -> anyhow::Result<Self> {
        let parsed = mesh::parse(data).map_err(|e| anyhow::anyhow!("{name}: {e}"))?;
        let lod = parsed
            .lods
            .first()
            .ok_or_else(|| anyhow::anyhow!("{name}: no LOD"))?;
        let g = mesh::lod_geometry(data, lod);
        if g.positions.is_empty() || g.indices.is_empty() {
            anyhow::bail!("{name}: no triangles");
        }
        let n = g.positions.len();
        if g.indices.iter().any(|i| *i as usize >= n)
            || g.positions.iter().flatten().any(|v| !v.is_finite())
        {
            anyhow::bail!("{name}: bad geometry");
        }
        // Put the grip in the palm: the pickup meshes have their origin on
        // the slide, the grip ~0.1 m behind / below it (p_glock21c: lowest
        // fifth of the vertices around z -0.11). Guess: the hand tag holds
        // the middle of the lower 40 % of the mesh.
        let mut ys: Vec<f32> = g.positions.iter().map(|p| p[1]).collect();
        ys.sort_by(f32::total_cmp);
        let cut = ys[(n * 2 / 5).min(n - 1)];
        let low: Vec<Vec3> = g.positions.iter().map(|p| Vec3::from(*p)).filter(|p| p.y <= cut).collect();
        let grip = low.iter().copied().sum::<Vec3>() / low.len().max(1) as f32;
        let grip = Vec3::new(0.0, grip.y, grip.z);
        // follow122 GRIP122: engine-space vertex v -> M * inverse(handle) * M * v (M = the X mirror of mesh::lod_geometry).
        let handle122 = if grip122 { weapon_tag122(data, "weapon_handle") } else { None };
        let xf122 = handle122.map(|(p, q)| {
            let q = if grip122_conj() { q.conjugate() } else { q };
            // fix168a GUN168 (#294/#276): a pure roll about the barrel (+-90 deg about z: glock, mac10, anaconda, spas, sniper, knife,
            // rpg ...) is dropped, the handle POSITION is kept. With the roll the grip ran perpendicular to the palm (out through the
            // hand: USER s167_gun_lowered.png); without it every mesh gets the grip the identity-handle meshes (AK, tec9, bat) already
            // have: grip toward the pinky, barrel along the metacarpals (test gun168_conv). Retail meaning of the roll GUESSED.
            let q = if gun168_on() && q.x.abs() < 0.15 && q.y.abs() < 0.15 { Quat::IDENTITY } else { q };
            let h = Mat4::from_rotation_translation(q, p);
            let m = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
            m * h.inverse() * m
        });
        // main169 AIMROLL169: keep the dropped GUN168 roll as a mesh-space correction (old vertex = corr * new vertex) for the raised gun
        if let (Some((p, q0)), Some(xnew)) = (handle122, xf122) {
            let q0 = if grip122_conj() { q0.conjugate() } else { q0 };
            if gun168_on() && q0.x.abs() < 0.15 && q0.y.abs() < 0.15 && q0.angle_between(Quat::IDENTITY) > 1e-3 {
                let m = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
                let xold = m * Mat4::from_rotation_translation(q0, p).inverse() * m;
                if let Ok(mut c) = corr169().lock() { c.insert(name.to_ascii_lowercase(), xold * xnew.inverse()); }
            }
        }
        if let Some((p, q)) = handle122 {
            log::info!("follow122 grip122: {name}: weapon_handle pos {p:.4?} quat {q:.4?} (old vertex-guess grip {grip:.4?})");
        }
        let vertices: Vec<ModelVertex> = (0..n)
            .map(|i| {
                let v = Vec3::from(g.positions[i]);
                let nrm = g.normals.get(i).copied().unwrap_or([0.0, 1.0, 0.0]);
                let (pos, normal) = match xf122 {
                    Some(x) => (x.transform_point3(v).to_array(), x.transform_vector3(Vec3::from(nrm)).normalize_or_zero().to_array()),
                    None => ((v - grip).to_array(), nrm),
                };
                ModelVertex { pos, normal, uv: g.uvs.get(i).copied().unwrap_or_default(), uv1: [0.0; 2], uv2: [0.0; 2] /* car131c */ }
            })
            .collect();
        let (bmin, bmax) = match xf122 { // follow122: bounds of the re-placed mesh
            Some(_) => vertices.iter().fold((Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), |(a, b), v| (a.min(Vec3::from(v.pos)), b.max(Vec3::from(v.pos)))),
            None => (Vec3::from(g.min) - grip, Vec3::from(g.max) - grip),
        };
        let mut draws = Vec::new();
        for (first, count, material) in g.draws {
            if count == 0 {
                continue;
            }
            let texture = match parsed.material_plan(material as usize) {
                mesh::MaterialPlan::Standard { diffuse } => diffuse,
                mesh::MaterialPlan::Paint { dirt } => dirt,
                _ => None,
            };
            let tint = parsed
                .materials
                .get(material as usize)
                .map_or([1.0; 4], |m| m.tint);
            let mut ed = EntityDraw {
                first,
                count,
                shade: EntityShade::Lit,
                texture: texture.map(|t| t.to_ascii_lowercase()),
                second: None,
                tint: [tint[0], tint[1], tint[2]],
                paint: false,
                alpha_cutoff: 0.3,
                ..Default::default() // cars25
            };
            if let Some((spec, l, c)) = crate::cutscene::cine121::wpn121_spec(&parsed, material as usize) { // cine121 #73 WPN121
                ed.spec = spec;
                ed.light60 = l;
                ed.light60c = c;
            }
            draws.push(ed);
        }
        if draws.is_empty() {
            anyhow::bail!("{name}: no draws");
        }
        Ok(Self {
            name: name.to_owned(),
            vertices,
            indices: g.indices,
            draws,
            min: bmin, // follow122
            max: bmax,
        })
    }

    /// Muzzle point in mesh space: the centre of the bounding box face at
    /// the far end of [`BARREL_AXIS`].
    pub fn muzzle(&self) -> Vec3 {
        let c = (self.min + self.max) * 0.5;
        let a = BARREL_AXIS;
        let far = if a.x + a.y + a.z > 0.0 {
            self.max
        } else {
            self.min
        };
        c + (far - c) * a.abs()
    }
}

/// follow122 #108: STILWATER_GRIP122 (default ON, =0 = old lowest-40 % vertex grip guess).
pub fn grip122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GRIP122").as_deref() != Ok("0"))
}
/// main169 (GUN168 aimed pistol held SIDEWAYS, s169): STILWATER_AIMROLL169 (default ON, =0 = c168_1 = GUN168 grip in every pose).
/// GUN168 dropped the weapon_handle roll (lowered gun: grip in the fist) but the raised / aimed pistol then lay on its side under
/// the palm-down ps_rd hand. ON: while the gun is raised (move_ready33 or a fire clip) the held weapon gets the retail handle roll
/// back (upright, pointing at the target), blended over 0.15 s (GUESSED); lowered / walking unarmed-ready keeps the GUN168 grip.
pub fn aimroll169_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| gun168_on() && std::env::var("STILWATER_AIMROLL169").as_deref() != Ok("0"))
}
/// main169: per mesh name (and per weapon key, "w:<key>") the mesh-space matrix old (retail roll) = corr * new (GUN168).
fn corr169() -> &'static std::sync::Mutex<HashMap<String, Mat4>> {
    static C: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Mat4>>> = std::sync::OnceLock::new();
    C.get_or_init(|| std::sync::Mutex::new(HashMap::new()))
}
/// main169: blend weight of the raised-gun roll (f32 bits; one player).
static AIMW169: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
fn aimroll169(key: Option<String>, raised: bool, dt: f32) -> Mat4 {
    if !aimroll169_on() { return Mat4::IDENTITY; }
    let w0 = f32::from_bits(AIMW169.load(std::sync::atomic::Ordering::Relaxed));
    let w = if raised { (w0 + dt / 0.15).min(1.0) } else { (w0 - dt / 0.15).max(0.0) };
    AIMW169.store(w.to_bits(), std::sync::atomic::Ordering::Relaxed);
    let Some(c) = key.and_then(|k| corr169().lock().ok().and_then(|m| m.get(&format!("w:{k}")).copied())) else { return Mat4::IDENTITY };
    if w <= 0.0 { return Mat4::IDENTITY; }
    let (_, r, t) = c.to_scale_rotation_translation();
    let w = w * w * (3.0 - 2.0 * w);
    Mat4::from_rotation_translation(Quat::IDENTITY.slerp(r, w), t * w)
}
/// fix168a #294: STILWATER_GUN168 (default ON, =0 = c167_1): held weapons ignore a weapon_handle roll about the barrel axis.
pub fn gun168_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUN168").as_deref() != Ok("0"))
}
/// follow122 QA: STILWATER_GRIP122_CONJ=1 uses the conjugate of the tag quaternion (sense check).
fn grip122_conj() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GRIP122_CONJ").as_deref() == Ok("1"))
}
/// follow122: a v28 smesh attach tag by name (VERIFIED p_glock21c layout, play122.md): 0x60-byte record = name[0x40]
/// (NUL padded), u32 0, float3 position, float4 quaternion xyzw, big-endian, in the raw (unmirrored) mesh space.
pub fn weapon_tag122(data: &[u8], name: &str) -> Option<(Vec3, Quat)> {
    let pat: Vec<u8> = name.bytes().chain(std::iter::once(0u8)).collect();
    let end = data.len().min(0x4000);
    let f = |o: usize| data.get(o..o + 4).map(|b| f32::from_be_bytes([b[0], b[1], b[2], b[3]]));
    for i in 0x40..end.saturating_sub(0x60) {
        if !data[i..].starts_with(&pat) || (data[i - 1].is_ascii_alphanumeric() || data[i - 1] == b'_') { // follow122: 2nd+ records follow a float
            continue;
        }
        let p = Vec3::new(f(i + 0x44)?, f(i + 0x48)?, f(i + 0x4c)?);
        let q = Quat::from_xyzw(f(i + 0x50)?, f(i + 0x54)?, f(i + 0x58)?, f(i + 0x5c)?);
        let len = q.length();
        if p.is_finite() && p.length() < 2.0 && (len - 1.0).abs() < 0.05 {
            return Some((p, q.normalize()));
        }
    }
    None
}

/// The barrel direction in weapon mesh space (verified on p_glock21c /
/// p_mac_10: longest extent, see the `weapon_meshes_attach_to_the_hand` test).
pub const BARREL_AXIS: Vec3 = Vec3::Z;

/// Right / left hand tag names tried on the rig (`GML1.xtbl` props use the
/// attach points "Right Hand" / "Left Hand").
const RIGHT_HAND: [&str; 6] = [
    "right hand",
    "r-hand",
    "rhand",
    "r_hand",
    "bip01 r hand",
    "r-wrist",
];
const LEFT_HAND: [&str; 6] = [
    "left hand",
    "l-hand",
    "lhand",
    "l_hand",
    "bip01 l hand",
    "l-wrist",
];

/// Weapon transform in world space: `model` (actor transform) x hand tag
/// (or bone) from `global` (`Anim::sample` output, rig space), conjugated by
/// the X mirror between rig space and engine space. With the ready clip the
/// pistol comes out held sideways (top of the slide to the left), as the
/// data gives it.
pub fn hand_transform(
    ch: &sr_character::Character,
    global: &[Mat4],
    model: Mat4,
    hand: Hand,
) -> Option<Mat4> {
    let names: &[&str] = if hand == Hand::Left {
        &LEFT_HAND
    } else {
        &RIGHT_HAND
    };
    let tag = ch
        .rig
        .tags
        .iter()
        .find(|t| names.iter().any(|n| t.name.eq_ignore_ascii_case(n)));
    let bone = tag
        .map(|t| t.bone)
        .or_else(|| names.iter().find_map(|n| ch.rig.find(n)))?;
    let g = *global.get(bone)?;
    let tag_m = tag.map_or(Mat4::IDENTITY, |t| {
        // The tag's matrix is stored transposed relative to glam's columns:
        // with the transpose the r-hand tag in `gml1_ps_rd` points the
        // weapon's +Z straight ahead (axis-aligned to 0.05); without it the
        // barrel points up and back (weapon_meshes_attach_to_the_hand).
        Mat4::from_translation(t.translation) * Mat4::from_mat3(t.rotation.transpose())
    });
    let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let out = model * mirror * g * tag_m * mirror;
    out.is_finite().then_some(out)
}

// ======================================================================
// Ped data from the tables
// ======================================================================

/// Per-character combat data.
#[derive(Clone, Debug, PartialEq)]
pub struct PedStats {
    pub hit_points: f32,
    pub cash: (i64, i64),
    pub faction: Option<Faction>,
    /// play2: firearm chance (%) and weighted firearms of the rank (drops).
    pub armed: f32,
    pub firearms: Vec<(String, f32)>,
}

impl Default for PedStats {
    fn default() -> Self {
        // `Civilian - Normal` in spawn_info_ranks.xtbl.
        Self {
            hit_points: 300.0,
            cash: (1, 30),
            faction: None,
            armed: 0.0,
            firearms: Vec::new(),
        }
    }
}

/// character.xtbl name -> stats (hit points through `Spawn_Info_Rank`).
pub fn ped_stats(tables: &sr_tables::TableSet) -> HashMap<String, PedStats> {
    let mut ranks: HashMap<String, f32> = HashMap::new();
    let mut arms: HashMap<String, (f32, Vec<(String, f32)>)> = HashMap::new(); // play2
    if let Ok(t) = tables.get("spawn_info_ranks") {
        for r in t.records() {
            if let (Some(n), Some(hp)) = (r.text_at("Name"), r.f32_at("Hit_Points")) {
                ranks.insert(n.to_ascii_lowercase(), hp);
            }
            if let Some(n) = r.text_at("Name") {
                arms.insert(n.to_ascii_lowercase(), crate::arsenal::rank_firearms(r));
            }
        }
    }
    let mut out = HashMap::new();
    let Ok(chars) = tables.get("character") else {
        return out;
    };
    for r in chars.records() {
        let Some(name) = r.text_at("Name") else {
            continue;
        };
        let mut s = PedStats::default();
        if let Some(hp) = r
            .text_at("Spawn_Info_Rank")
            .and_then(|k| ranks.get(&k.to_ascii_lowercase()))
        {
            s.hit_points = *hp;
        }
        if let Some((a, l)) = r
            .text_at("Spawn_Info_Rank")
            .and_then(|k| arms.get(&k.to_ascii_lowercase()))
        {
            (s.armed, s.firearms) = (*a, l.clone()); // play2
        }
        if let (Some(lo), Some(hi)) = (r.i64_at("Cash/Dollar/Min"), r.i64_at("Cash/Dollar/Max")) {
            s.cash = (lo.min(hi).max(0), hi.max(lo).max(0));
        }
        s.faction = r.text_at("Team").and_then(team_faction);
        out.insert(name.to_ascii_lowercase(), s);
    }
    out
}

/// `Team` in character.xtbl -> notoriety faction (civilians: None).
pub fn team_faction(team: &str) -> Option<Faction> {
    let t = team.to_ascii_lowercase();
    if t.contains("carnales") {
        Some(Faction::LosCarnales)
    } else if t.contains("vice") {
        Some(Faction::ViceKings)
    } else if t.contains("roller") {
        Some(Faction::Rollers)
    } else if t.contains("police") || t.contains("cop") {
        Some(Faction::Police)
    } else {
        None
    }
}

/// Player health from the tables: `Hit_Points` of rank `Player`, regen
/// `gameplay_constants.xtbl` `player_health/restore_per_sec_sp` after
/// `restore_wait_time_ms`. Defaults: 1000 hp, 50/s after 13 s (the values
/// found in the shipped tables).
pub fn player_health(tables: &sr_tables::TableSet) -> HealthConfig {
    let mut c = HealthConfig {
        maximum: 1000.0,
        regen_delay_seconds: 13.0,
        regen_per_second: 50.0,
    };
    if let Ok(t) = tables.get("spawn_info_ranks")
        && let Some(hp) = t
            .records()
            .iter()
            .find(|r| {
                r.text_at("Name")
                    .is_some_and(|n| n.eq_ignore_ascii_case("player"))
            })
            .and_then(|r| r.f32_at("Hit_Points"))
        && hp > 0.0
    {
        c.maximum = hp;
    }
    if let Ok(t) = tables.get("gameplay_constants") {
        fn find<'a>(e: &'a sr_tables::Element, name: &str) -> Option<&'a sr_tables::Element> {
            if e.name.eq_ignore_ascii_case(name) {
                return Some(e);
            }
            e.children.iter().find_map(|c| find(c, name))
        }
        if let Some(ph) = find(t.table(), "player_health") {
            if let Some(v) = ph.f32_at("restore_per_sec_sp").filter(|v| *v >= 0.0) {
                c.regen_per_second = v;
            }
            if let Some(v) = ph.f32_at("restore_wait_time_ms").filter(|v| *v >= 0.0) {
                c.regen_delay_seconds = v / 1000.0;
            }
        }
    }
    c
}

// ======================================================================
// Background loading
// ======================================================================

/// Player weapon clips (`gml1_ps_*`, the clip family of the Pistol, Mac10
/// and SMG groups in GML1.xtbl).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Clip {
    Ready,
    Fire,
    Reload,
    ReloadMove,
    ReloadRun, // anim33: GML1 "run reload"
    FireMove, // anim33: GML1 "walk fire"
    FireRun, // anim33: GML1 "run fire"
    WalkF,
    WalkB,
    WalkL,
    WalkR,
    JogF,
    JogB,
    JogL,
    JogR,
}

impl Clip {
    pub const ALL: [Clip; 15] = [
        Clip::FireMove,
        Clip::FireRun,
        Clip::Ready,
        Clip::Fire,
        Clip::Reload,
        Clip::ReloadMove,
        Clip::ReloadRun,
        Clip::WalkF,
        Clip::WalkB,
        Clip::WalkL,
        Clip::WalkR,
        Clip::JogF,
        Clip::JogB,
        Clip::JogL,
        Clip::JogR,
    ];

    pub fn suffix(self) -> &'static str {
        match self {
            Clip::Ready => "rd",
            Clip::Fire => "rd_fire",
            Clip::Reload => "rd_rload",
            Clip::ReloadMove => "rd_relmv",
            Clip::ReloadRun => "rd_relmv",
            Clip::FireMove => "rd_wlkfr",
            Clip::FireRun => "rd_runfr",
            Clip::WalkF => "rd_walk",
            Clip::WalkB => "rd_walk_bck",
            Clip::WalkL => "rd_walk_lft",
            Clip::WalkR => "rd_walk_rgt",
            Clip::JogF => "rd_jog",
            Clip::JogB => "rd_jog_bck",
            Clip::JogL => "rd_jog_lft",
            Clip::JogR => "rd_jog_rgt",
        }
    }

    fn loops(self) -> bool {
        !matches!(self, Clip::Fire | Clip::Reload | Clip::ReloadMove | Clip::ReloadRun | Clip::FireMove | Clip::FireRun)
    }
}

/// play136 DRAW136 (#143): first shot / aim from the lowered gun plays the retail 'stand to ready' clip and fires at its
/// 'weapon raised' trigger. STILWATER_DRAW136=0 = old (shot at once, 0.2 s cross-fade from the lowered pose).
pub(crate) fn draw136_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRAW136").map_or(true, |v| v.trim() != "0"))
}

/// play121b #63 FXHIT121: melee hits play the move's retail ImpactFX instead of blood. STILWATER_FXHIT121=0 = old.
pub(crate) fn fxhit121_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FXHIT121").map_or(true, |v| v.trim() != "0"))
}

/// Effect textures: (PEG, texture). All verified in preload_lower.
pub const FX_TEXTURES: [(&str, &str); 18] = [ // play141: + door icons // s31: + ds_grad_ornate // front24: + 3 retail mission marker textures // play121b: + 3 melee_hit
    ("melee_hit.peg_xbox2", crate::fx::TEX_MH_DROP), // play121b FXHIT121
    ("melee_hit.peg_xbox2", crate::fx::TEX_MH_STAR), // play121b
    ("melee_hit.peg_xbox2", crate::fx::TEX_MH_SPARSE), // play121b
    ("melee_hit.peg_xbox2", crate::fx::TEX_MH_RIPPLE), // play122 #89 (VERIFIED in melee_hit.peg)
    ("camera_flash.peg_xbox2", crate::fx::TEX_MH_STAR_W), // play122 #89 (VERIFIED in camera_flash.peg, preload_lower)
    ("bullethit_me.peg_xbox2", crate::fx::TEX_FLARE),
    ("muzz_handgun.peg_xbox2", crate::fx::TEX_SMOKE),
    ("bullethit_co.peg_xbox2", crate::fx::TEX_DUST),
    ("bullethit_co.peg_xbox2", crate::fx::TEX_ROCK),
    ("blood-hit01.peg_xbox2", crate::fx::TEX_BLOOD_MIST),
    ("blood-hit01.peg_xbox2", crate::fx::TEX_BLOOD_HIT),
    ("blood-hit01.peg_xbox2", crate::fx::TEX_BLOOD_DROPS),
    ("marker_mp.peg_xbox2", crate::mission::MARKER_TEX_GRAD), // front24
    ("missionind.peg_xbox2", crate::mission::MARKER_TEX_GLOW), // front24
    ("missionind.peg_xbox2", crate::mission::MARKER_TEX_BLING), // front24
    ("always_loaded.peg_xbox2", crate::mission::MARKER_TEX_ORNATE), // s31 marker31
    ("icon_hand.peg_xbox2", crate::doors::TEX_HAND141), // play141 #200c (VERIFIED preload_lower icon_hand.peg)
    ("icon_kickdoor.peg_xbox2", crate::doors::TEX_KICK141), // play141 #200c (VERIFIED preload_lower icon_kickdoor.peg)
];

struct Rgba {
    name: String,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
}

struct Loaded {
    inventory: WeaponInventory,
    health: HealthConfig,
    notoriety: NotorietyTables,
    peds: HashMap<String, PedStats>,
    /// play2: weapon name / `proj:<model>` (lower case) -> mesh.
    meshes: Vec<(String, WeaponMesh)>,
    /// play2: every weapon clip by name, the GML1 groups, the weapons the
    /// player can carry (+ extra fields) and explosions.xtbl.
    anims: HashMap<String, Anim>,
    gml: crate::arsenal::GroupClips,
    catalog: HashMap<String, (Weapon, WeaponVisual)>,
    extras: HashMap<String, WeaponExtra>,
    explosions: HashMap<String, ExplosionProfile>,
    death: Option<Anim>,
    textures: Vec<TextureData>, // perf24: mip-mapped on the loader thread (was 33 ms on the main thread at startup)
    melee: crate::melee::MeleeBook, // melee16
    react: crate::ped_react::Clips, // melee17
}

fn load(dir: PathBuf) -> anyhow::Result<Loaded> {
    let t0 = std::time::Instant::now();
    let packs = Arc::new(PackSet::open_dir(&dir)?);
    let assets = sr_character::Assets::from_packset(packs.clone());
    let mut inventory = inventory_from_tables(&assets.tables, &START_WEAPONS)?;
    let health = player_health(&assets.tables);
    let notoriety = NotorietyTables::load(&assets.tables).unwrap_or_else(|e| {
        log::warn!("combat: notoriety tables: {e}; using defaults");
        NotorietyTables::retail_defaults()
    });
    let peds = ped_stats(&assets.tables);
    let mut textures = Vec::new();
    let mut seen = HashSet::new();
    let mut meshes = Vec::new();
    // play2: every weapon the player can carry (weapons.xtbl), with its mesh.
    let raw = assets.tables.get("weapons").map_err(|e| anyhow::anyhow!("weapons.xtbl: {e}"))?;
    let mut catalog = HashMap::new();
    let mut extras = HashMap::new();
    for r in raw.records() {
        let w = Weapon::from_record(r);
        if w.name.is_empty() || !crate::arsenal::carryable(&w) {
            continue;
        }
        let key = w.name.to_ascii_lowercase();
        extras.insert(key.clone(), WeaponExtra::from_record(r));
        catalog.insert(key, (w, WeaponVisual::from_record(r)));
    }
    let items = crate::arsenal::inventory_items(&assets.tables);
    let mut wanted: Vec<(String, String)> = Vec::new();
    for (key, (w, _)) in &catalog {
        // items_inventory.xtbl mesh first (VERIFIED), then the name table.
        let from_items = items.get(key).and_then(|i| i.0.clone()).filter(|f| packs.contains(f));
        if let Some(f) = from_items.or_else(|| crate::arsenal::mesh_names(key).iter().find(|n| packs.contains(n)).map(|s| s.to_string())) {
            wanted.push((key.clone(), f));
        } else {
            log::warn!("combat: no mesh for {}", w.name);
        }
        if let Some(p) = &w.projectile
            && let Some(f) = crate::arsenal::projectile_mesh(&p.model).filter(|f| packs.contains(f))
        {
            wanted.push((format!("proj:{}", p.model.to_ascii_lowercase()), f.to_owned()));
        }
    }
    // gang176 GANGITEM176: items_3d.xtbl 40oz / spliff meshes for the street corner gangs
    if crate::gang175::gangitem176_on() { for (k, f) in [("item:40oz", "dolt45.smesh_xbox2"), ("item:spliff", "p_spliff.smesh_xbox2")] { if packs.contains(f) { wanted.push((k.into(), f.into())); } else { log::warn!("gang176: no {f}"); } } }
    if crate::item168::drug178_on() { for (n, f) in crate::item168::MESHES { let f = format!("{f}.smesh_xbox2"); if packs.contains(&f) { wanted.push((format!("item178:{n}"), f)); } else { log::warn!("drug178: no mesh {f} for {n}"); } } } // ui178 DRUG178: the item in the hand
    if crate::race176::on() && packs.contains("racechekb.smesh_xbox2") { wanted.push(("item:race_barrel".into(), "racechekb.smesh_xbox2".into())); } // act176: items_3d.xtbl race_barrel
    if crate::phone188::on() { let (k, f) = crate::phone188::PROP; if packs.contains(f) { wanted.push((k.into(), f.into())); } else { log::warn!("phone188: no {f}"); } }
    wanted.sort();
    wanted.dedup();
    for (key, file) in wanted {
        let file = file.as_str();
        match packs
            .read(file)
            .map_err(anyhow::Error::from)
            .and_then(|d| WeaponMesh::parse_held122(file, &d)) // follow122 GRIP122
        {
            Ok(m) => {
                if key == "item:race_barrel" { crate::race176::set_barrel_size(m.min, m.max); } // act176
                let peg = file.replace(".smesh_xbox2", ".peg_xbox2");
                for t in m.draws.iter().flat_map(|d| [&d.texture, &d.spec]).flatten() { // cine121 WPN121: + spec maps
                    if seen.insert(t.clone())
                        && let Some(tex) = assets.texture(std::slice::from_ref(&peg), t)
                    {
                        textures.push(Rgba {
                            name: t.clone(),
                            w: tex.width as u32,
                            h: tex.height as u32,
                            rgba: tex.rgba.clone(),
                        });
                    }
                }
                if let Some((_, (_, v))) = catalog.iter_mut().find(|(k, _)| **k == key) {
                    v.mesh = Some(file.to_owned());
                }
                meshes.push((key, m));
            }
            Err(e) => log::warn!("combat: {e:#}"),
        }
    }
    for slot in inventory.slots.iter_mut().flatten() {
        if let Some((_, v)) = catalog.get(&slot.state.weapon.name.to_ascii_lowercase()) {
            slot.visual = v.clone();
        }
    }
    for (peg, tex) in FX_TEXTURES {
        if seen.insert(tex.to_owned()) {
            // play122 #89 FXWHITE122: missing FX textures are recorded (fx::note_missing122) and never drawn white.
            let pegs = vec![peg.to_owned()];
            match assets.texture(&pegs, tex) {
                Some(t) => textures.push(Rgba {
                    name: tex.to_owned(),
                    w: t.width as u32,
                    h: t.height as u32,
                    rgba: t.rgba.clone(),
                }),
                None => {
                    log::warn!("combat: effect texture {tex} ({peg}) not found");
                    crate::fx::note_missing122(tex); // play122 #89
                }
            }
        }
    }
    for (peg, tex) in crate::fx::load131(&packs) { // phys131c EXPFX131 (#165): retail explosion textures (exp_rpg/exp_big/exp_grenade.peg)
        if seen.insert(tex.clone()) {
            match assets.texture(&[peg.clone(), "always_loaded.peg_xbox2".to_owned()], &tex) { // shared ones (fire, sparks, smoke, billow03) live in always_loaded.peg (VERIFIED)
                Some(t) => textures.push(Rgba { name: tex.clone(), w: t.width as u32, h: t.height as u32, rgba: t.rgba.clone() }),
                None => { log::warn!("expfx131: texture {tex} ({peg}) not found"); crate::fx::note_missing122(&tex); }
            }
        }
    }
    for (peg, tex) in crate::fx::load_blood176(&packs) { // blood176 (#262): textures of the retail blood-hit01 effect
        if seen.insert(tex.clone()) {
            match assets.texture(&[peg.clone()], &tex) {
                Some(t) => textures.push(Rgba { name: tex.clone(), w: t.width as u32, h: t.height as u32, rgba: t.rgba.clone() }),
                None => { log::warn!("blood176: texture {tex} ({peg}) not found"); crate::fx::note_missing122(&tex); }
            }
        }
    }
    for (peg, tex) in crate::fx::load_smoke176(&packs) { // fix176 SMOKE176 (#246): textures of the retail CarDamage-Smoke effect
        if seen.insert(tex.clone()) {
            match assets.texture(&[peg.clone(), "always_loaded.peg_xbox2".to_owned(), "weed_cough.peg_xbox2".to_owned() /* the only peg with ds_smoke_wht04 (VERIFIED) */], &tex) {
                Some(t) => textures.push(Rgba { name: tex.clone(), w: t.width as u32, h: t.height as u32, rgba: t.rgba.clone() }),
                None => { log::warn!("smoke176: texture {tex} ({peg}) not found"); crate::fx::note_missing122(&tex); }
            }
        }
    }
    for (peg, tex) in crate::fx::load_mouth178(&packs) { // ui178 DRUG178 (#44): vomit / weed smoke / cough textures
        if seen.insert(tex.clone()) {
            match assets.texture(&[peg.clone(), "always_loaded.peg_xbox2".to_owned(), "weed_cough.peg_xbox2".to_owned()], &tex) {
                Some(t) => textures.push(Rgba { name: tex.clone(), w: t.width as u32, h: t.height as u32, rgba: t.rgba.clone() }),
                None => { log::warn!("drug178: texture {tex} ({peg}) not found"); crate::fx::note_missing122(&tex); }
            }
        }
    }
    if crate::item168::drug178_on() { // ui178: the retail distortion map of the weed picture
        match assets.texture(&["always_loaded.peg_xbox2".to_owned()], "mf_test_weed_fx.tga") {
            Some(t) => { log::info!("drug178: mf_test_weed_fx.tga {}x{}, first texels {:?}", t.width, t.height, &t.rgba[..t.rgba.len().min(16)]); sr_render::drug178::set_map(t.width as u32, t.height as u32, t.rgba.clone()); }
            None => log::warn!("drug178: mf_test_weed_fx.tga not found, no distortion"),
        }
    }
    for (name, w, h, rgba) in crate::blood176::textures() { textures.push(Rgba { name, w, h, rgba }); } // blood176: pool + splats
    { // markers27: generated retail-outline arrow for the in-mission icon_* markers
        let (w, h, rgba) = crate::mission::arrow_rgba27();
        textures.push(Rgba { name: crate::mission::MARKER_TEX_ARROW.to_owned(), w, h, rgba });
    }
    { // marker33: retail fleur-de-lis of the mission_saints marker
        let (w, h, rgba) = crate::mission::fleur_rgba33(assets.read("mission_saints.effect_xbox2").ok());
        textures.push(Rgba { name: crate::mission::MARKER_TEX_FLEUR33.to_owned(), w, h, rgba });
    }
    // play2: the clips of every weapon animation group (GML1.xtbl).
    let gml = assets
        .tables
        .get("GML1")
        .map(|t| crate::arsenal::GroupClips::from_table(&t))
        .unwrap_or_else(|e| {
            log::warn!("combat: GML1.xtbl: {e}");
            Default::default()
        });
    let mut anims = HashMap::new();
    if crate::item168::on() { // wheel168 (#307): retail GML1 Default 'powerup' use clips
        for (id, clip, _, _) in crate::item168::ACTIONS {
            let name = gml.state151("Default", id).unwrap_or_else(|| clip.to_string());
            match assets.anim(&name) { Ok(a) => { anims.insert(crate::item168::anim_key(id), a); } Err(e) => log::info!("wheel168: clip {name} ({id}): {e}") }
        }
    }
    if crate::phone188::on() { for name in crate::phone188::CLIPS { match assets.anim(name) { Ok(a) => { anims.insert(name.to_string(), a); } Err(e) => log::warn!("phone188: clip {name}: {e}") } } }
    if crate::item168::drug178_on() { // ui178 DRUG178: 'stand Vomit' / 'stand Cough'
        for k in crate::item168::SICK {
            let name = gml.state151("Default", k.0).unwrap_or_else(|| k.1.to_string());
            match assets.anim(&name) { Ok(a) => { anims.insert(crate::item168::anim_key(k.0), a); } Err(e) => log::warn!("drug178: clip {name} ({}): {e}", k.0) }
        }
    }
    let mut groups: Vec<String> = catalog.values().map(|(w, _)| w.animation_group.clone()).collect();
    groups.push("Pistol".into());
    groups.sort();
    groups.dedup();
    for g in &groups {
        if draw136_on() && let Some((name, _)) = gml.raise136(g) && !anims.contains_key(&name) { // play136 DRAW136
            match assets.anim(&name) { Ok(a) => { anims.insert(name, a); } Err(e) => log::info!("draw136: clip {name} ({g}): {e}") }
        }
        for id in RELAX_IDS151.iter().chain(["sprint"].iter()) { // play151 RELAX151 (+ gunfloor167 GUN167 sprint)
            if let Some(name) = gml.state151(g, id) && !anims.contains_key(&name) {
                match assets.anim(&name) { Ok(a) => { anims.insert(name, a); } Err(e) => log::info!("relax151: clip {name} ({g}): {e}") }
            }
        }
        for c in Clip::ALL {
            let name = gml.resolve(g, c).unwrap_or_else(|| format!("gml1_ps_{}", c.suffix()));
            if anims.contains_key(&name) {
                continue;
            }
            match assets.anim(&name) {
                Ok(a) => {
                    anims.insert(name, a);
                }
                Err(e) => log::debug!("combat: clip {name} ({g}): {e}"),
            }
        }
    }
    // melee16: unarmed moves (melee.xtbl + GML1 Default group) and clips.
    let mut melee = match (assets.tables.get("melee"), assets.tables.get("GML1")) {
        (Ok(m), Ok(g)) => crate::melee::MeleeBook::from_tables(&m, &g),
        (m, g) => {
            log::warn!("melee16: melee.xtbl {:?} / GML1 {:?} missing", m.err(), g.err());
            Default::default()
        }
    };
    if crate::gunwhip121::on() && let (Ok(w), Ok(g)) = (assets.tables.get("weapons"), assets.tables.get("GML1")) { melee.load_gun121(&w, &g); } // play121 GUNWHIP121
    for name in melee.clip_names() {
        match assets.anim(&name) {
            Ok(a) => {
                melee.anims.insert(name, a);
            }
            Err(e) => log::warn!("melee16: clip {name}: {e}"),
        }
    }
    // melee17: player hit reactions + block (PML1.xtbl 2240-2361 flinches, GML1 block / block flinch).
    for (key, names) in PLAYER_REACT_CLIPS {
        if let Some(a) = names.iter().find_map(|n| assets.anim(n).ok()) {
            melee.anims.insert((*key).to_string(), a);
        } else {
            log::warn!("melee17: no player clip for {key} ({names:?})");
        }
    }
    if crate::hit178::on() { for (key, n) in crate::hit178::PLAYER_KEYS { if let Ok(a) = assets.anim(n) { melee.anims.insert(key.to_string(), a); } } } // fix178
    log::info!("melee16: {} moves, {} clips loaded", melee.moves.len(), melee.anims.len());
    { // play122 #101 diag: root travel of the gun melee clips (motion track vs root-bone tracks), once at load.
        let mut seen = std::collections::HashSet::new();
        for g in melee.gun121.values() {
            for mv in [&g.stand, &g.moving] {
                let Some(m) = melee.moves.get(mv) else { continue };
                if !seen.insert(m.clip.clone()) { continue; }
                let Some(a) = melee.anims.get(&m.clip) else { continue };
                let end = a.duration() * sr_anim::TICKS_PER_SECOND;
                let mo = a.motion.as_ref().map(|t| (t.pos_times.len(), t.position_at(0.0), t.position_at(end)));
                let bones: Vec<String> = a.tracks.iter().enumerate().take(4).filter_map(|(i, t)| t.as_ref().map(|t| format!("b{i} {:?}->{:?}", t.position_at(0.0), t.position_at(end)))).collect();
                log::info!("play122 rm101: {mv} clip {} dur {:.2} header_rm {:?} motion {:?} bones [{}]", m.clip, a.duration(), a.root_motion_translation, mo, bones.join("; "));
            }
        }
    }
    for n in ["punch1r", "punch1l", "punch2r", "finish1l", "finish4r", "prone_kick_med", "prone_stomp_med"] { // melee17: 30 vs 60 Hz trigger check
        if let Some(m) = melee.moves.get(n) {
            log::info!("melee17: move {n} clip {} dur {:.2}s impact {:.2}-{:.2} combo {:.2}->{:.2} rm {:.2} m/s", m.clip, melee.anims.get(&m.clip).map_or(-1.0, |a| a.duration()), m.impact.0, m.impact.1, m.combo_open, m.combo_start, melee.anims.get(&m.clip).map_or(0.0, |a| a.root_motion_translation.length() / a.duration().max(1e-3))); // melee18: + root motion speed
        } else {
            log::info!("melee17: move {n} missing");
        }
    }
    let explosions = crate::arsenal::explosions(&assets.tables);
    crate::ped_react::note_hearing(&assets.tables); // pedai53
    let react = crate::ped_react::Clips::load(|n| assets.anim(n).ok()); // melee17
    let death = DEATH_CLIPS.iter().find_map(|n| assets.anim(n).ok());
    if death.is_none() {
        log::warn!("combat: no death clip found ({DEATH_CLIPS:?})");
    }
    log::info!(
        "combat: loaded {} weapons ({} carryable), {} meshes, {} clips, {} explosions, {} textures, {} ped records in {:.1}s",
        inventory.slots.iter().flatten().count(),
        catalog.len(),
        meshes.len(),
        anims.len(),
        explosions.len(),
        textures.len(),
        peds.len(),
        t0.elapsed().as_secs_f32()
    );
    Ok(Loaded {
        inventory,
        health,
        notoriety,
        peds,
        meshes,
        anims,
        gml,
        catalog,
        extras,
        explosions,
        death,
        textures: textures.into_iter().filter(|t| t.w > 0 && t.h > 0 && t.rgba.len() == (t.w * t.h * 4) as usize).map(|t| TextureData::from_rgba(&t.name, t.w, t.h, t.rgba)).collect(), // perf24
        melee, // melee16
        react, // melee17
    })
}

// ======================================================================
// Exe glue
// ======================================================================

/// Clip playback with a short cross-fade.
#[derive(Clone, Copy, Debug)]
struct Play {
    clip: Clip,
    t: f32,
    prev: Option<(Clip, f32)>,
    blend: f32,
}

/// hud142 GANGICON142 (#221): sr-ui gang emblem (0 Los Carnales cross, 1 Vice Kings crown, 2 Rollerz rim) of the gang that is
/// after the player = highest level, then most points (2 gangs at once: GUESSED). Nobody after the player: 0 (no icons drawn).
pub(crate) fn gang_kind142(n: &Notoriety) -> u8 {
    [Faction::LosCarnales, Faction::ViceKings, Faction::Rollers].iter().enumerate()
        .fold((0u8, 0u8, 0.0f32), |b, (i, f)| { let (l, p) = (n.get_level(*f), n.get_points(*f)); if l > b.1 || (l == b.1 && p > b.2) { (i as u8, l, p) } else { b } }).0
}

/// HUD information about the player.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameHud {
    pub health: f32,
    pub cash: i64,
    pub police: u8,
    pub gang: u8,
    /// police33: progress of the notoriety bar towards the next star 0..1 (retail HELP_TEXT_POLICE_NOTORIETY bar).
    pub police_fill: f32,
    pub gang_fill: f32,
    /// hud142 GANGICON142 (#221): gang that is after the player (0 Los Carnales, 1 Vice Kings, 2 Rollerz = sr-ui gang_kind).
    pub gang_kind142: u8,
    /// (weapon name, magazine, reserve, reloading)
    pub weapon: Option<(String, u32, u32, bool)>,
    /// loot125 #132: the held weapon is a firearm (an empty one shows '0/0', not the fists 'x1').
    pub weapon_firearm125: bool,
    /// ui178: thrown weapon (one number on the HUD).
    pub thrown178: bool,
    pub aiming: bool,
    pub on_target: bool,
    /// play2: weapon slot strip (label, weapon or "", selected), shown for a
    /// moment after switching / getting a weapon.
    pub slots: Vec<(String, String, bool)>,
    /// play2: store / crib menu or prompt (set by the app from `Shops`).
    pub shop: Option<crate::shops::ShopView>,
    /// hud17: weapon-select radial (every arsenal slot) and its alpha 0..1
    /// (shown after a switch / new weapon; a hold selector sets 1 + highlight).
    pub wsel: Vec<sr_ui::WselSlot>,
    pub wsel_open: f32,
    /// hud32: inner radial ring (item inventory).
    pub witems: Vec<sr_ui::WselItem>,
    /// wheel168 (#307): retail item radial (bottom right) while the weapon radial is up.
    pub drug168: Option<sr_ui::DrugMenu168>,
    /// ui178: running drink / weed (icon, share left).
    pub timers178: [Option<(String, f32)>; 2],
}

/// On-foot combat in the exe.
pub struct Combat {
    rx: Option<Receiver<anyhow::Result<Loaded>>>,
    pub ctl: CombatController,
    ready: bool,
    /// play2: by weapon name / `proj:<model>` (lower case).
    models: HashMap<String, (GpuModel, Vec3)>,
    anims: HashMap<String, Anim>,
    gml: crate::arsenal::GroupClips,
    /// play2: every weapon the player can carry (shops / pickups give these).
    pub catalog: HashMap<String, (Weapon, WeaponVisual)>,
    /// Animation group whose clips are in `clips`.
    clip_group: String,
    /// play136 DRAW136: the current group's 'stand to ready' clip; the raise was on last frame
    raise_clip136: Option<Anim>,
    raise_was136: bool,
    /// play151 RELAX151 (#276): the group's relaxed (gun lowered) stand / walk / run clips, layer weight, stand clock.
    relax151: [Option<Anim>; 3],
    /// gunfloor167 GUN167 (#294): the group's own retail 'sprint' state clip (None = only the Default gml1_bs_sprint exists).
    sprint167: Option<Anim>,
    relax_w151: f32,
    relax_t151: f32,
    relax_k151: usize,
    pub pickups: Vec<Pickup>,
    /// play2: weapons to give once loaded (`--give a,b`; the last is selected).
    pub give: Vec<String>,
    /// play2: seconds the weapon slot strip stays on the HUD.
    slot_flash: f32,
    /// cam143: weapon shown in the hand while a store view is open ("" = empty hands); None = the inventory's.
    pub preview143: Option<String>,
    /// wheel20: hold-Q weapon radial (app sets `held` + feeds mouse deltas).
    pub wheel: WeaponWheel,
    /// hud32: item inventory (drugs.xtbl food / drink / booze / weed bought in stores), shown on the
    /// radial's inner ring and used from there.
    pub items: Vec<ItemStack>,
    /// wheel168 (#307): retail item inventory (4 d-pad slots) + item radial + drug effects (STILWATER_ITEMWHEEL168).
    phone188: crate::phone188::Body, // phone188
    pub inv168: crate::item168::Inv,
    /// ui178 DRUG178: the item drawn in the hand, player moving.
    prop178: Option<(String, Mat4)>,
    moving178: bool,
    _textures: Vec<Arc<sr_render::GpuTexture>>,
    clips: HashMap<Clip, Anim>,
    peds_stats: HashMap<String, PedStats>,
    receivers: HashMap<u64, DamageReceiver>,
    pub fx: Fx,
    play: Option<Play>,
    a33: Anim33, // anim33
    weapon_transform: Option<Mat4>,
    muzzle: Option<Vec3>,
    fov: Option<f32>,
    pub kills: u32,
    on_target: bool,
    /// Police / gang dispatch requests due this frame (seam for police spawning).
    pub dispatches: Vec<sr_gameplay::DispatchRequest>,
    /// lc01: mission NPCs to shoot at (set before `update`), damage done to
    /// them (id, killed), every shot ray (origin, dir, distance) and extra
    /// particle cards (mission markers); the mission drains them.
    pub extra_targets: Vec<crate::peds::PedView>,
    /// vehdamage: bullet hits on the world / cars this frame (point, damage),
    /// taken by `Drive::apply_damage`.
    pub world_hits: Vec<(Vec3, f32)>,
    pub extra_hits: Vec<(u64, bool)>,
    pub shots: Vec<(Vec3, Vec3, f32)>,
    pub extra_cards: Vec<sr_render::ParticleCard>,
    /// melee16: unarmed melee moves/clips and state, the clip cross-fade.
    melee_book: crate::melee::MeleeBook,
    pub melee: crate::melee::MeleeState,
    melee_blend: f32,
    /// melee16: hits on the player this frame (mission NPC / ped punches);
    /// applied to the player's health in `update`.
    pub player_hits: Vec<PlayerHit>,
    live_press: bool,
    /// melee17: this frame's melee hits (target id, knocks down = finisher).
    melee_knock: Vec<(u64, bool, Vec3, f32)>, // rag23: + hit dir, force
    /// play128 MHIT128: this frame's melee hits whose move has 'knock down from behind (NPC only)'.
    kdb128: Vec<u64>,
    /// melee17: block button held (app: G, or LMB+RMB held = retail LT+RT), blocking now,
    /// player reaction clip playing (MeleeBook.anims key, seconds in).
    pub block_held: bool,
    pub blocking: bool,
    /// melee17: ids of knocked-down peds (from Peds::react_state, refreshed each frame).
    downed: Vec<u64>,
    player_react: Option<(&'static str, f32)>,
    /// melee18: smooth melee pose: last melee pose (held while fading out),
    /// chain cross-fade source + weight, current clip key, seconds off the
    /// ground (grace so a 1-frame ground miss does not cancel the attack),
    /// turn-to-target facing, per-frame pose-source log.
    melee_hold: Vec<Mat4>,
    melee_from: Vec<Mat4>,
    melee_xfade: f32,
    melee_src: Option<String>,
    off_ground: f32,
    melee_turn: Option<f32>,
    pose_log: Option<bool>,
    pose_frame: u64,
}

/// melee16: one hit on the player (see `Combat::player_hits`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerHit {
    pub from: Vec3,
    pub damage: f32,
    pub knockdown: bool,
}

impl Combat {
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        let rx = packs_dir.map(|dir| {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("combat".into())
                .spawn(move || {
                    let _ = tx.send(load(dir));
                })
                .ok();
            rx
        });
        Self {
            rx,
            ctl: CombatController::default(),
            ready: false,
            models: HashMap::new(),
            anims: HashMap::new(),
            gml: Default::default(),
            catalog: HashMap::new(),
            clip_group: String::new(),
            raise_clip136: None, // play136
            raise_was136: false,
            relax151: [None, None, None], relax_w151: 0.0, relax_t151: 0.0, relax_k151: 0, // play151
            sprint167: None, // gunfloor167
            pickups: Vec::new(),
            give: Vec::new(),
            slot_flash: 0.0,
            preview143: None, // cam143
            wheel: WeaponWheel::default(), // wheel20
            items: Vec::new(), // hud32
            inv168: Default::default(), // wheel168
            phone188: Default::default(), // phone188
            prop178: None, // ui178
            moving178: false,
            _textures: Vec::new(),
            clips: HashMap::new(),
            peds_stats: HashMap::new(),
            receivers: HashMap::new(),
            fx: Fx::new(),
            play: None,
            a33: Anim33::default(), // anim33
            weapon_transform: None,
            muzzle: None,
            fov: None,
            kills: 0,
            on_target: false,
            dispatches: Vec::new(),
            extra_targets: Vec::new(), // lc01
            world_hits: Vec::new(), // vehdamage
            extra_hits: Vec::new(),
            shots: Vec::new(),
            extra_cards: Vec::new(),
            melee_book: Default::default(), // melee16
            melee: Default::default(),
            melee_blend: 0.0,
            player_hits: Vec::new(),
            live_press: false,
            melee_knock: Vec::new(), // melee17
            kdb128: Vec::new(), // play128
            block_held: false,
            blocking: false,
            downed: Vec::new(),
            player_react: None,
            melee_hold: Vec::new(), // melee18
            melee_from: Vec::new(),
            melee_xfade: 1.0,
            melee_src: None,
            off_ground: 0.0,
            melee_turn: None,
            pose_log: None,
            pose_frame: 0,
        }
    }

    /// Weapons, clips and textures are loaded (or failed).
    pub fn loaded(&self) -> bool {
        self.rx.is_none()
    }

    /// The police notoriety level 0..5 (seam for police spawning).
    pub fn notoriety_level(&self) -> u8 {
        self.ctl.notoriety.get_level(Faction::Police)
    }

    fn receive(&mut self, renderer: &mut Renderer, peds: &mut Peds) {
        let Some(rx) = &self.rx else { return };
        let l = match rx.try_recv() {
            Ok(Ok(l)) => l,
            Ok(Err(e)) => {
                log::error!("combat: loading failed: {e:#}");
                self.rx = None;
                return;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.rx = None;
                return;
            }
        };
        self.rx = None;
        self._textures = l
            .textures
            .iter()
            .map(|t| renderer.upload_texture(t)) // perf24
            .collect();
        for (key, m) in l.meshes {
            if let Some(g) = renderer.upload_model(&m.name, &m.vertices, &m.indices, &m.draws) {
                if let Ok(mut c) = corr169().lock() { if let Some(x) = c.get(&m.name.to_ascii_lowercase()).copied() { c.insert(format!("w:{}", key.to_ascii_lowercase()), x); } } // main169 AIMROLL169
                self.models.insert(key, (g, m.muzzle()));
            }
        }
        let mut ctl = CombatController::new(
            l.inventory,
            Health::new(l.health),
            Notoriety::from_tables(&l.notoriety),
        );
        ctl.now = self.ctl.now;
        ctl.explosions = l.explosions;
        ctl.extras = l.extras;
        self.ctl = ctl;
        self.anims = l.anims;
        self.melee_book = l.melee; // melee16
        self.gml = l.gml;
        self.catalog = l.catalog;
        for name in std::mem::take(&mut self.give) {
            let (name, n125) = name.split_once(':').map_or((name.clone(), None), |(a, b)| (a.to_owned(), b.trim().parse::<u32>().ok())); // loot125 QA: --give glock:0
            let ammo = n125.unwrap_or_else(|| self.catalog.get(&name.to_ascii_lowercase()).map_or(0, |(w, _)| w.max_rounds / 2));
            if let Some(i) = self.give_weapon(&name, ammo, true) {
                self.ctl.inventory.selected = Some(i);
                if let Some(n) = n125 && let Some(s) = self.ctl.inventory.slots[i].as_mut() { // loot125 QA: exactly n rounds in all (0 = empty gun)
                    s.state.magazine = s.state.magazine.min(n);
                    s.state.reserve = n - s.state.magazine;
                }
            }
        }
        self.refresh_clips();
        self.peds_stats = l.peds;
        if let Some(d) = l.death {
            peds.set_death_clip(d);
        }
        peds.set_react_clips(l.react); // melee17
        self.ready = true;
        log::info!(
            "combat: ready ({:?}; RMB aim, LMB fire, R reload, 1-8 / wheel / 0 switch)",
            self.ctl.inventory.listing()
        );
    }

    /// play2: explosions, drops from killed armed peds, walk-over pickups.
    fn after_step(&mut self, dt: f32, frame: &mut CombatFrame, player: &Player, peds: &mut Peds) {
        if crate::qa_live::QA_T145.load(std::sync::atomic::Ordering::Relaxed) > 1000 && std::env::var("STILWATER_GLOW145_QA").is_ok_and(|v| v.trim() == "1") {
            // play145 QA (#242): dropped guns 2.5 m, 4 m and 10 m in front of the player, once
            static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !DONE.swap(true, std::sync::atomic::Ordering::Relaxed) {
                let (f, me) = (player.facing(), player.position());
                for (k, (d, side)) in [(2.5f32, 0.4f32), (4.0, -0.8), (10.0, 0.5)].into_iter().enumerate() {
                    let p = me + Vec3::new(-f.sin(), 0.0, -f.cos()) * d + Vec3::new(f.cos(), 0.0, -f.sin()) * side;
                    let y = player.ground_at(p + Vec3::Y).unwrap_or(me.y);
                    let mut names: Vec<String> = self.models.keys().filter(|n| !n.contains(':')).cloned().collect(); names.sort();
                    let w = names.iter().find(|n| n.contains(["ak", "glock", "shotgun"][k])).or(names.first()).cloned().unwrap_or_default();
                    log::info!("glow145 qa: {w} at {:.1},{y:.1},{:.1}", p.x, p.z);
                    self.pickups.push(Pickup { weapon: w, ammo: 10, pos: Vec3::new(p.x, y, p.z), age: 0.0 });
                }
            }
        }
        self.slot_flash = (self.slot_flash - dt).max(0.0);
        for (at, name) in &frame.blasts {
            self.fx.explosion_named(*at, name); // phys131c EXPFX131: exp_rpg / exp_grenade / exp_big by blast profile
            crate::sfx::explosion130(name, *at); // phys130 EXPSND130 (#165)
            if crate::ped_react::gunfire53_on() { // pedai53: retail AI_Sound_Radius of the blast profile
                let r = crate::ped_react::blast_hearing(name).unwrap_or(40.0);
                if r > 0.0 { peds.scare(*at, r, FLEE_SECONDS); }
                log::info!("gunfire53: blast {name} hearing {r:.0} m");
            } else {
                peds.scare(*at, 40.0, FLEE_SECONDS);
            }
            log::info!("arsenal: {name} exploded at {at:.1}");
        }
        if (frame.launched && !crate::ped_react::gunfire53_on()) || (frame.melee && !crate::ped_react::punchreact53_on()) { // pedai53: gunfire53 handles launches at the shot code
            peds.scare(player.position(), 15.0, FLEE_SECONDS);
            if frame.melee { let me = player.position(); log::info!("punchreact53: OLD swing -> {} peds within 15 m scared", peds.combat_view().iter().filter(|v| v.alive && (v.feet - me).length() <= 15.0).count()); } // pedai53
        } else if crate::ped_react::punchreact53_on() && (frame.melee || !frame.damage.is_empty()) { // pedai53: U3 - only landed hits, only witnesses
            let me = player.position();
            let hits: Vec<_> = frame.damage.iter().filter(|d| matches!(d.event.packet.kind, DamageKind::Melee)).map(|d| (d.target, d.event.hit_position, d.event.killed)).collect(); // pedai53
            if !hits.is_empty() {
                let skip: Vec<u64> = hits.iter().map(|h| h.0).collect();
                let killed = hits.iter().any(|h| h.2);
                let r = if killed { crate::ped_react::WITNESS_KILL_M } else { crate::ped_react::WITNESS_HIT_M };
                let (seen, n) = peds.scare_witnesses(hits[0].1, me, r, FLEE_SECONDS, &skip, self.kills as u64 ^ hits[0].0);
                if killed { crate::traffic::note_danger(hits[0].1, r); }
                log::info!("punchreact53: melee hits {} killed {killed} -> witnesses seen {seen} fleeing {n} (r {r:.0} m)", hits.len());
            } else if frame.melee {
                log::info!("punchreact53: empty swing -> nobody reacts");
            }
        }
        let views = peds.combat_view();
        for d in frame.damage.iter().filter(|d| d.event.killed) {
            let Some(v) = views.iter().find(|v| v.id == d.target) else { continue };
            // loot125 (#133 DROP125): a street gang member drawn with a gun (peds.rs gang_gun) always drops that gun
            if crate::mission::actors::drop125_on() && let Some(g) = crate::peds::gang_gun(&v.preset, v.id) {
                let w = if g.rifle { "ak47" } else { MODEL_WEAPONS[0].0 };
                let (f, s) = (v.feet, d.target);
                self.drop_weapon125(w, f, s);
                continue;
            }
            let Some(stats) = self.peds_stats.get(&preset_key(&v.preset)) else { continue };
            let seed = d.target.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.kills as u64;
            let roll = |k: u64| ((seed >> (k * 16)) & 0xffff) as f32 / 65536.0;
            if roll(0) * 100.0 >= stats.armed {
                continue;
            }
            let Some(name) = crate::arsenal::pick_weighted(&stats.firearms, roll(1)) else { continue };
            let Some(extra) = self.ctl.extras.get(name) else { continue };
            let (lo, hi) = extra.pickup_ammo;
            let ammo = lo + ((hi - lo + 1) as f32 * roll(2)) as u32;
            self.pickups.push(Pickup { weapon: name.to_owned(), ammo: ammo.max(1), pos: v.feet, age: 0.0 });
            log::info!("arsenal: {} dropped {name} ({ammo} rounds)", v.preset);
        }
        let me = player.position();
        { /* hud133 QA: STILWATER_PICKSEL133_QA=<s>[,weapon] drops a weapon (default glock) at the player's feet once, combat clock >= s */
            static QA133: std::sync::OnceLock<Option<(f32, String)>> = std::sync::OnceLock::new();
            static DONE133: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let qa = QA133.get_or_init(|| std::env::var("STILWATER_PICKSEL133_QA").ok().and_then(|v| { let mut it = v.split(','); let t = it.next()?.trim().parse::<f32>().ok()?; Some((t, it.next().unwrap_or("glock").trim().to_owned())) }));
            if let Some((t, w)) = qa && self.ctl.now >= *t && !DONE133.swap(true, std::sync::atomic::Ordering::Relaxed) {
                log::info!("hud133 QA: before drop: selected {:?} inventory {:?}", self.ctl.inventory.selected, self.ctl.inventory.listing());
                let _ = self.drop_weapon125(w, me, 133);
            }
        }
        let mut taken = Vec::new();
        let drop125 = crate::mission::actors::drop125_on();
        for (k, p) in self.pickups.iter_mut().enumerate() {
            p.age += dt;
            // loot125 #133 USER-VERIFIED retail: walk-over is automatic for the same weapon (ammo) and for an empty slot (play2 rule
            // below); a DIFFERENT weapon in that slot waits for the action key (pickup_prompt125 / pickup_take125).
            let _ = drop125;
            if p.age > 0.5 && (p.pos - me).length() < crate::arsenal::PICKUP_RADIUS {
                taken.push(k);
            }
        }
        for k in taken.into_iter().rev() {
            let p = self.pickups[k].clone();
            // Walk over: an empty slot or the same weapon (more ammo); a
            // different weapon in that slot stays on the ground (GUESSED).
            let empty133 = self.catalog.get(&p.weapon.to_ascii_lowercase()).and_then(|(w, _)| crate::arsenal::slot_of(w)).is_some_and(|i| self.ctl.inventory.slots[i].is_none()); // hud133
            if let Some(i) = self.give_weapon(&p.weapon, p.ammo, false) {
                log::info!("arsenal: picked up {} ({} rounds)", p.weapon, p.ammo);
                if pickupsel133_on() && empty133 && self.ctl.inventory.selected.is_none() && !player.in_vehicle() { // hud133 #133 PICKSEL133: unarmed + empty slot -> hold the new weapon (HUD showed fists), GUESSED retail
                    self.ctl.inventory.selected = Some(i);
                    log::info!("hud133: PICKSEL133 equipped {} from the empty slot {i}", p.weapon);
                }
                log::info!("hud133: after pickup: selected {:?} inventory {:?}", self.ctl.inventory.selected, self.ctl.inventory.listing());
                if picksnd126_on() { crate::sfx::play("SYS_PICKUP_WEP", Some(p.pos), 1.0); } // aim126 PICKSND126
                self.pickups.remove(k);
            }
        }
        self.pickups.retain(|p| p.age < crate::arsenal::PICKUP_SECONDS);
    }

    /// play2: the HUD slot strip.
    fn slot_strip(&self) -> Vec<(String, String, bool)> {
        crate::arsenal::SLOTS
            .iter()
            .enumerate()
            .map(|(i, (_, label))| {
                let w = self.ctl.inventory.slots[i].as_ref().map_or(String::new(), |s| {
                    let w = &s.state.weapon;
                    if w.magazine_size > 0 { format!("{} {}", w.name, s.state.magazine + s.state.reserve) } else { w.name.clone() }
                });
                (format!("{} {label}", i + 1), w, self.ctl.inventory.selected == Some(i))
            })
            .collect()
    }

    /// hud17: radial slots (fists fill an empty melee slot, retail).
    fn wsel_slots(&self) -> Vec<sr_ui::WselSlot> {
        let inv = &self.ctl.inventory;
        crate::arsenal::SLOTS
            .iter()
            .enumerate()
            .map(|(i, (_, label))| {
                let st = inv.slots[i].as_ref().map(|s| &s.state);
                let weapon = st.map(|s| s.weapon.name.clone()).or_else(|| (i == 0).then(|| "fist".to_owned()));
                let ammo = st.filter(|s| s.weapon.magazine_size > 0).map(|s| (s.magazine, s.reserve));
                let selected = inv.selected == Some(i) || (i == 0 && inv.selected.is_none());
                sr_ui::WselSlot { category: (*label).to_owned(), weapon, ammo, selected, highlight: false }
            })
            .collect()
    }

    /// hud32: inner ring entries (owned items in purchase order), first 8.
    fn item_slots(&self) -> Vec<sr_ui::WselItem> {
        if !sr_ui::wheel32_on() || crate::item168::on() { // wheel168: items live in the retail item radial
            return Vec::new();
        }
        self.items
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, it)| sr_ui::WselItem {
                bitmap: it.bitmap.clone(),
                name: it.label.clone(),
                count: it.count,
                highlight: self.wheel.open && self.wheel.item_hl == Some(i),
            })
            .collect()
    }

    /// hud32: add one bought item to the inventory (stacks by name).
    pub fn add_item(&mut self, name: &str, label: &str, bitmap: &str, group: &str, health: f32) {
        if let Some(it) = self.items.iter_mut().find(|i| i.name.eq_ignore_ascii_case(name)) {
            it.count += 1;
            return;
        }
        self.items.push(ItemStack { name: name.to_owned(), label: label.to_owned(), bitmap: bitmap.to_owned(), group: group.to_owned(), health, count: 1 });
    }

    /// hud32: use (eat / drink / smoke) inventory item `k`: drugs.xtbl Health_Restore heals; booze /
    /// weed timed effects (Beer_Muscles, Damage_Reduction, Duration) are not modelled yet.
    pub fn use_item(&mut self, k: usize) {
        let Some(it) = self.items.get_mut(k) else { return };
        let healed = if it.health > 0.0 { self.ctl.health.health.heal(it.health) } else { 0.0 };
        log::info!("hud32: used item {} ({}) +{healed:.0} health, {} left", it.name, it.group, it.count.saturating_sub(1));
        it.count = it.count.saturating_sub(1);
        if it.count == 0 {
            self.items.remove(k);
        }
        crate::sfx::play_ui("SYS_MENU_SELECT"); // GUESSED cue
    }

    /// wheel168 (#307): d-pad / arrow key while the radial is held picks item slot `dir` (N, E, S, W); the weapon pick is
    /// dropped and the mouse / stick must move again to pick a weapon.
    pub fn item_press168(&mut self, dir: usize) {
        if !crate::item168::on() || !self.wheel.held { return; }
        self.inv168.press(dir);
        self.wheel.dir = glam::Vec2::ZERO;
        self.wheel.highlight = None;
    }

    /// wheel20: radial slots with the hold-Q highlight.
    fn wheel_slots(&self) -> Vec<sr_ui::WselSlot> {
        let mut v = self.wsel_slots();
        if self.wheel.open
            && let Some(h) = self.wheel.highlight
            && let Some(sl) = v.get_mut(h)
        {
            sl.highlight = true;
        }
        v
    }

    /// wheel20: advance the hold-Q radial; Some(number) = equip (0 = fists).
    fn wheel_step(&mut self, dt: f32, allowed: bool) -> Option<u8> {
        // hud32 harness: STILWATER_ITEMS32=40oz:40oz,spliff:spliff,... (name:bitmap) fills the inventory once.
        static GIVEN32: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !GIVEN32.swap(true, std::sync::atomic::Ordering::Relaxed)
            && let Ok(v) = std::env::var("STILWATER_ITEMS32")
        {
            for e in v.split(',').filter(|e| !e.trim().is_empty()) {
                let (n, b) = e.split_once(':').unwrap_or((e, e));
                self.add_item(n.trim(), &n.trim().replace('_', " ").to_ascii_uppercase(), b.trim(), "harness", 25.0);
            }
        }
        let n_items = if sr_ui::wheel32_on() && !crate::item168::on() { self.items.len().min(8) } else { 0 }; // hud32 (wheel168: off)
        let w = &mut self.wheel;
        let dt = dt.clamp(0.0, 0.1);
        // harness: STILWATER_WHEEL_SIM=<deg>[,<hold from s>,<release at s>] simulates holding Q
        // with the mouse pushed towards <deg> (clockwise from 12 o'clock).
        // Without t0 only the mouse direction is simulated (Q from real keys, e.g. qa_live ROUTE=wheel).
        if let Some((deg, t0, t1)) = wheel_sim() {
            if allowed {
                w.sim_t += dt;
            }
            if let Some(t0) = t0 {
                w.held = w.sim_t >= t0 && w.sim_t < t1 && allowed;
            }
            if w.held && w.held_t > WHEEL_OPEN_S + 0.3 {
                let r = deg.to_radians();
                // hud32: STILWATER_WHEEL_SIM_LEN=<px> simulates a short push (inner item ring).
                let len = std::env::var("STILWATER_WHEEL_SIM_LEN").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(100.0);
                w.dir = glam::Vec2::new(r.sin(), -r.cos()) * len;
            }
        }
        if !allowed {
            *w = WeaponWheel { prev: w.prev, sim_t: w.sim_t, ..Default::default() };
            self.inv168.sel = None; // wheel168
            return None;
        }
        if w.held {
            w.held_t += dt;
            if !w.open && w.held_t >= WHEEL_OPEN_S {
                w.open = true;
                w.dir = glam::Vec2::ZERO;
                w.highlight = None;
                crate::sfx::play_ui("SYS_MENU_SELECT"); // wheel20: GUESSED cue until retail radial cue known
                log::info!("wheel20: radial open");
            }
            if w.open {
                // Clamp so a reversed flick re-aims at once.
                let l = w.dir.length();
                if l > WHEEL_DIR_MAX {
                    w.dir *= WHEEL_DIR_MAX / l;
                }
                if w.dir.length() >= WHEEL_DEAD {
                    self.inv168.clear_sel(); // wheel168: picking a weapon drops the item pick (retail sub_8229DFB0)
                    let ang = w.dir.x.atan2(-w.dir.y).to_degrees().rem_euclid(360.0);
                    let i = ((ang / 45.0).round() as usize) % 8;
                    // hud32: a short push (inside the inner ring) picks the item in that direction;
                    // pushing further out picks the weapon. GUESSED input split (pad: stick deflection).
                    let item = (w.dir.length() < WHEEL_ITEM_MAX && i < n_items).then_some(i);
                    if item != w.item_hl {
                        w.item_hl = item;
                        if item.is_some() {
                            w.highlight = None;
                            crate::sfx::play_ui("SYS_MENU_SCROLL");
                        }
                    }
                    if item.is_some() {
                        return None;
                    }
                    if w.highlight != Some(i) {
                        w.highlight = Some(i);
                        crate::sfx::play_ui("SYS_MENU_SCROLL"); // wheel20: GUESSED cue
                    }
                }
            }
            return None;
        }
        if w.held_t <= 0.0 {
            return None;
        }
        // Released.
        let was_open = w.open;
        let hl = w.highlight;
        let item_hl = w.item_hl; // hud32
        let prev = w.prev;
        *w = WeaponWheel { prev, sim_t: w.sim_t, ..Default::default() };
        if crate::item168::on() && self.inv168.release() { // wheel168: radial closed on an item slot = use it, keep the weapon
            return None;
        }
        if was_open && let Some(k) = item_hl {
            self.use_item(k); // hud32: releasing on an inner-ring item uses it
            return None;
        }
        let inv = &self.ctl.inventory;
        if was_open {
            let i = hl?;
            if inv.slots.get(i).is_some_and(|s| s.is_some()) {
                return Some(i as u8 + 1);
            }
            return (i == 0).then_some(0); // empty melee slot = fists
        }
        // Quick tap: no retail evidence for a tap action (s20-wheel_input) ->
        // keeps the current weapon unless WHEEL_TAP_SWAP (previous weapon).
        if !WHEEL_TAP_SWAP {
            return None;
        }
        let cur = inv.selected;
        let target = prev.filter(|p| inv.slots.get(*p).is_some_and(|s| s.is_some()));
        if target == cur {
            return None;
        }
        Some(target.map_or(0, |p| p as u8 + 1))
    }

    /// play2: give a weapon by weapons.xtbl name (shops, pickups, saves).
    /// Returns its slot when anything changed.
    pub fn give_weapon(&mut self, name: &str, ammo: u32, replace: bool) -> Option<usize> {
        let Some((w, v)) = self.catalog.get(&name.to_ascii_lowercase()) else {
            log::warn!("combat: cannot give {name}: not a carryable weapon");
            return None;
        };
        let r = self.ctl.inventory.give(w, v, ammo, replace);
        if r.is_some() {
            self.slot_flash = 2.5;
        }
        r
    }

    /// play2: the current weapon's clips (its GML1 animation group).
    fn refresh_clips(&mut self) {
        let group = self
            .ctl
            .inventory
            .current()
            .map_or("Pistol".to_owned(), |s| s.state.weapon.animation_group.clone());
        if group == self.clip_group && !self.clips.is_empty() {
            return;
        }
        self.clips.clear();
        for c in Clip::ALL {
            let name = self.gml.resolve(&group, c).unwrap_or_else(|| format!("gml1_ps_{}", c.suffix()));
            if let Some(a) = self.anims.get(&name) {
                self.clips.insert(c, a.clone());
            }
        }
        self.ctl.reload_seconds = self.clips.get(&Clip::Reload).map_or(RELOAD_SECONDS, |a| a.duration().max(0.3));
        self.ctl.fire_seconds = self.clips.get(&Clip::Fire).map_or(FIRE_SECONDS, |a| a.duration().clamp(0.05, 1.2));
        self.relax151 = std::array::from_fn(|i| self.gml.state151(&group, RELAX_IDS151[i]).and_then(|n| self.anims.get(&n).cloned())); // play151 RELAX151
        log::info!("relax151: group {group} relaxed clips {:?}", RELAX_IDS151.map(|id| self.gml.state151(&group, id)));
        // gunfloor167 GUN167: the group's own sprint state (GML1.xtbl VERIFIED: Default bs_sprint, AK ak_sprint (+ shotgun / sniper / rpg chain), rl / sr / 1h groups; NOT Pistol / SMG)
        self.sprint167 = self.gml.state151(&group, "sprint").filter(|n| !n.to_ascii_lowercase().starts_with("gml1_bs_")).and_then(|n| self.anims.get(&n).cloned());
        log::info!("gun167: group {group} sprint state {:?}", self.sprint167.as_ref().map(|_| self.gml.state151(&group, "sprint")));
        // play136 DRAW136: 'stand to ready' clip + 'weapon raised' frame of this group (GML1.xtbl VERIFIED)
        self.raise_clip136 = None;
        self.ctl.raise136 = 0.0;
        self.ctl.raising136 = None;
        if draw136_on() && let Some((name, f)) = self.gml.raise136(&group) && let Some(a) = self.anims.get(&name) {
            let d = a.duration().max(0.05);
            self.ctl.raise136 = (f / 30.0).clamp(0.0, d);
            self.ctl.raise_len136 = d;
            self.raise_clip136 = Some(a.clone());
            log::info!("draw136: {group} stand to ready {name} {d:.2} s, weapon raised at {:.3} s", self.ctl.raise136);
        }
        log::debug!("combat: clips of {group}: {}", self.clips.len());
        self.clip_group = group;
    }

    /// One app frame. Call after `entities.update` and `peds.update`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        dt: f32,
        mut input: CombatInput, // wheel20: mut (radial select)
        player: &mut Player,
        camera: &mut FlyCamera,
        entities: &mut Entities,
        peds: &mut Peds,
        renderer: &mut Renderer,
    ) {
        self.receive(renderer, peds);
        let swimming = player.swimming();
        if QA_RELOAD33.swap(false, std::sync::atomic::Ordering::Relaxed) && !swimming { // anim33: QA route reload33
            if let Some(s) = self.ctl.inventory.selected.and_then(|i| self.ctl.inventory.slots.get_mut(i)).and_then(|s| s.as_mut()) { s.state.magazine = s.state.magazine.min(1); }
            input.reload = true;
        }
        if QA_FIRE33.swap(false, std::sync::atomic::Ordering::Relaxed) { input.fire_pressed = true; input.fire_held = true; } // anim33
        let n137 = QA_SEL137.swap(0, std::sync::atomic::Ordering::Relaxed);
        if n137 > 0 { let n = n137; input.select = Some(n - 1); log::info!("qa137: number key {} (QA)", n - 1); } // play137 QA
        self.world_hits.clear(); // vehdamage: last frame's, if nobody took them
        self.dispatches = self.ctl.tick(dt);
        if notor142_on() { // phys142 NOTOR142 (#228): notoriety for running peds / cops / gang members over with the player's car
            let q: Vec<(Vec3, String, bool, Option<bool>)> = CARHIT142.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default();
            let car = (player.active && player.in_vehicle()).then(|| player.position());
            for (at, preset, killed, by) in q {
                let mine = by.unwrap_or_else(|| car.is_some_and(|c| (c - at).with_y(0.0).length() < 3.0)); // GUESSED 3 m (box centre vs car position)
                if !mine || car.is_none() { continue; }
                let faction = self.peds_stats.get(&preset_key(&preset)).and_then(|s| s.faction);
                let (f, ev) = car_notoriety_event142(faction, killed);
                let ok = if crate::gang175::notor175_on() && notor147_on() { let mut fr = CombatFrame::default(); let now = self.ctl.now; self.ctl.note175(crate::gang175::name_id175(&preset), faction, killed, true, 1.0, now, &mut fr); fr.notoriety.last().is_some_and(|n| n.2) } // gang175: 15 s per person
                    else { self.ctl.notoriety.add_event(f, ev, self.ctl.now) };
                log::info!("notor142: player car {} {preset} -> {} {:?} accepted {ok} (police {:.0} pts lvl {})", if killed { "killed" } else { "knocked down" }, ev.name(), f,
                    self.ctl.notoriety.get_points(Faction::Police), self.ctl.notoriety.get_level(Faction::Police));
            }
        }
        self.fx.update(dt);
        self.weapon_transform = None;
        self.muzzle = None;
        self.on_target = false;
        // melee18: a short grace off the ground (curb steps, 1-frame ground
        // misses at high fps) must not cancel the attack and snap the body to
        // the locomotion pose.
        if player.active && !player.in_vehicle() && !player.on_ground() {
            self.off_ground += dt.clamp(0.0, 0.1);
        } else {
            self.off_ground = 0.0;
        }
        // sr1mis75 TURRET75: passenger gunner with a firearm up (no melee / throwables from the seat).
        let turret75 = turret75_on() && PASSENGER75.load(std::sync::atomic::Ordering::Relaxed) && player.active && player.in_vehicle() && !swimming
            && self.ctl.inventory.current().is_some_and(|s| !s.state.weapon.is_melee() && (!s.state.weapon.is_projectile() || crate::mission::mover185::gunner() && !thrown(&s.state.weapon)) /* mover185: lc10's rocket launcher */);
        let walking = player.active && !player.in_vehicle() && !swimming
            && (player.on_ground() || ((self.melee.busy() || self.melee_blend > 0.0) && self.off_ground < MELEE_AIR_GRACE));
        // melee17: punches by peds that fight back (Peds::take_attacks) hurt the player.
        let on_foot = player.active && !player.in_vehicle();
        // wheel20: hold-Q weapon radial: release equips the highlighted slot,
        // a quick tap swaps to the previous weapon; no shooting while open.
        let wheel_pick = self.wheel_step(dt, (on_foot || (wheel126_on() && player.active && player.in_vehicle())) && self.ready && !swimming); // mission126 #138: + in vehicles
        if let Some(n) = wheel_pick {
            input.select = Some(n);
        }
        if crate::item168::on() { // wheel168 (#307): use the item picked on the radial, drug effect timers
            if let Some(k) = self.inv168.pending.take() {
                let anims = &self.anims;
                let moving = player.horizontal_speed() > 0.3;
                let in_car = player.active && player.in_vehicle();
                self.inv168.start(k, moving, in_car, &mut self.ctl.health.health, |key| anims.get(key).map(|a| a.duration()));
            }
            self.inv168.tick(dt, &mut self.ctl.health.health, player.position());
            { // ui178 DRUG178: sick clips (on foot, on the ground, not hitting / hit)
                let free = player.active && !player.in_vehicle() && player.on_ground() && !swimming && !self.melee.busy() && !self.ctl.health.health.is_dead() && !self.wheel.open;
                let anims = &self.anims;
                self.inv168.sick178(dt, free, player.position(), |key| anims.get(key).map(|a| a.duration()));
            }
        }
        if self.wheel.open {
            input.fire_held = false;
            input.fire_pressed = false;
            input.alt_pressed = false;
            input.special_pressed = false;
            input.cycle = 0;
        }
        for a in peds.take_attacks() {
            if on_foot && (a.at - player.position()).length() <= crate::ped_react::REACH + 0.6 {
                self.player_hits.push(PlayerHit { from: a.at, damage: a.damage, knockdown: false });
            }
        }
        // npc24: gang gunshots (Peds::take_gun_shots): muzzle flash, tracer, NPC fire sound,
        // bullet damage (mission NPC DAMAGE), civilians nearby run from the shots.
        crate::blood176::qa(peds, player.physics(), player.position(), &mut self.fx, dt); // blood176 QA only
        crate::blood176::frame(player.physics(), &mut self.fx, dt); // blood176 (#262)
        let gun_shots = peds.take_gun_shots();
        crate::gang175::note_player_gun175(on_foot && self.ctl.inventory.current().is_some_and(|s| !s.state.weapon.is_melee()), dt); // gang175
        for s in &gun_shots {
            let dir = (s.to - s.from).normalize_or_zero();
            self.fx.muzzle_flash(s.from, dir);
            crate::sfx::weapon(if s.rifle { "AK47_FIRE_NPC" } else { "GLOCK_FIRE_NPC" }, s.from);
            if let Some((at, n)) = crate::los188::bullet(player.physics(), s.from, s.to, !on_foot) { // los188: something solid is in the way
                self.fx.impact(at, n, dir);
                if (at - player.position()).length() < 25.0 { crate::sfx::impact(at, s.rifle); }
                self.fx.tracer(s.from, at);
                continue;
            }
            let end = if s.hit && on_foot && !self.ctl.health.health.is_dead() && !crate::grab36::absorb(s.from, s.to) { // sr2grab36: the hostage takes shots from the front
                if !std::env::var("STILWATER_GANG124_GOD").is_ok_and(|v| v.trim() == "1") { self.ctl.health.health.damage(crate::mission::actors::DAMAGE, DeathCause::Damage); } // gang124 QA only: player takes no street gang gunfire damage
                self.fx.blood(s.to, dir);
                { // gang176: how fast street gunfire wears the player down
                    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    if n % 5 == 1 { log::info!("gang176: street gun hit {n} on the player, health {:.0} %", self.ctl.health.health.fraction() * 100.0); }
                }
                s.to
            } else {
                let side = Vec3::new(-dir.z, 0.0, dir.x) * if s.ped & 1 == 0 { 0.9 } else { -0.9 };
                s.to + side + dir * 8.0
            };
            if crate::gang175::gangfight175_on() && !s.hit { // gang175: a miss hits the street / wall / car behind the player
                let md = (end - s.from).normalize_or_zero();
                if let Some(h) = player.physics().shot_ray(s.from + md * 0.6, md, 60.0) {
                    let at = s.from + md * (0.6 + h.0);
                    self.fx.impact(at, -md, md);
                    if (at - player.position()).length() < 25.0 { crate::sfx::impact(at, s.rifle); }
                    self.fx.tracer(s.from, at);
                } else { self.fx.tracer(s.from, end); }
                continue;
            }
            self.fx.tracer(s.from, end);
        }
        if let Some(s) = gun_shots.first() {
            peds.scare(s.from, 40.0, FLEE_SECONDS);
        }
        // homie30: homie beretta shots at the gang members fighting the player (damage through the
        // ped's receiver; a kill plays the death clip), revived homies get full health back.
        for (s, tgt) in peds.take_homie_shots() {
            let dir = (s.to - s.from).normalize_or_zero();
            self.fx.muzzle_flash(s.from, dir);
            crate::sfx::weapon(if s.rifle { "AK47_FIRE_NPC" } else { "GLOCK_FIRE_NPC" }, s.from);
            if let Some((at, n)) = crate::los188::bullet(player.physics(), s.from, s.to, false) { // los188
                self.fx.impact(at, n, dir);
                self.fx.tracer(s.from, at);
                continue;
            }
            let mut end = s.to + Vec3::new(-dir.z, 0.0, dir.x) * if s.ped & 1 == 0 { 0.9 } else { -0.9 } + dir * 8.0;
            if s.hit && let Some(t) = tgt && let Some(r) = self.receivers.get_mut(&t) && !r.health.is_dead() {
                r.health.damage(crate::mission::actors::DAMAGE, DeathCause::Damage);
                let killed = r.health.is_dead();
                self.fx.blood(s.to, dir);
                end = s.to;
                peds.hit(t, self.ped_hit(t, s.from, false, killed));
                if killed {
                    log::info!("homie30: ped {} killed ped {t}", s.ped);
                }
            }
            self.fx.tracer(s.from, end);
        }
        for id in peds.take_homie_revived() {
            if let Some(r) = self.receivers.get_mut(&id) {
                r.health.revive_full();
            }
        }
        // melee17: block = unarmed + (G or LMB+RMB held), not mid-attack; reaction clip clock.
        self.blocking = self.ready && walking && self.ctl.inventory.selected.is_none() && !self.melee.busy()
            && (self.block_held || (!crate::gunwhip121::on() && input.aim && input.fire_held)); // play121: GUNWHIP121 block = app LMB+RMB (aim is Z now)
        if let Some((k, t)) = &mut self.player_react {
            *t += dt.clamp(0.0, 0.1);
            let dur = self.melee_book.anims.get(*k).map_or(0.4, |a| a.duration());
            if *t >= dur {
                if crate::beat140::on() && k.starts_with("m17_flinch") { crate::beat140::RECOVER_T.with(|r| r.set(crate::beat140::RECOVER)); } // play140 #199 BEAT140
                self.player_react = None;
            }
        }
        crate::beat140::RECOVER_T.with(|r| r.set((r.get() - dt.clamp(0.0, 0.1)).max(0.0))); // play140 #199
        self.apply_player_hits(player); // melee16
        if !self.ready || (!walking && !turret75) { // sr1mis75: + turret75
            if self.ready && (input.fire_pressed || input.alt_pressed || input.special_pressed) {
                log::info!("melee16: attack ignored (walk {} vehicle {} ground {} swimming {})", player.active, player.in_vehicle(), player.on_ground(), swimming);
            }
            if wheel137_on() && self.ready && player.active && player.in_vehicle() { // play137 #185 WHEEL137: radial pick + strip fade also in a vehicle
                self.slot_flash = (self.slot_flash - dt).max(0.0);
                if let Some(n) = wheel_pick {
                    let before = self.ctl.inventory.selected;
                    self.ctl.inventory.select(n);
                    if self.ctl.inventory.selected != before {
                        self.slot_flash = 0.35;
                        self.wheel.prev = before;
                    }
                    log::info!("wheel137: in-vehicle pick {n} -> slot {:?} (was {:?})", self.ctl.inventory.selected, before);
                }
            }
            self.melee.active = None; // melee16
            self.melee_turn = None; // melee18
            player.set_melee_lock(None);
            self.ctl.aiming = false;
            self.play = None;
            player.set_combat(false, false); // move6
            self.restore_fov(camera);
            if swimming {
                input = CombatInput::default();
                self.live_press = false;
                self.melee.lock = None;
                self.player_react = None;
                self.melee_blend = 0.0;
                self.melee_hold.clear();
                self.melee_from.clear();
                self.melee_src = None;
                self.a33 = Anim33::default();
                self.ctl.stow_weapon();
                RELOADING33.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            // Grenades and other projectiles already in flight continue while swimming.
            if !self.ready || !swimming || self.ctl.projectiles.is_empty() {
                { let mut c = self.cards(); c.extend(crate::blood176::cards(camera.pos)); renderer.set_particles(camera.pos, &c); } // lc01: + mission cards // blood176: + pools / splats
                return;
            }
        }
        input.movement = if turret75 { MovementState::Walk } else { MovementState::from_speed(player.horizontal_speed()) }; // sr1mis75: seat spread GUESSED = walk

        // Aim camera + body facing (before the shot so the ray matches the view).
        let aiming = input.aim && self.ctl.inventory.current().is_some();
        // move6: the follow camera (camera_follow.rs) blends to the aim view
        // and the controller strafes while the weapon is up.
        if !turret75 { player.set_combat(self.ctl.move_ready33() || aiming, aiming); } // anim33; sr1mis75: not from the car seat: reload alone keeps normal locomotion
        RELOADING33.store(self.ctl.action == ActionState::Reload, std::sync::atomic::Ordering::Relaxed); // anim33
        self.restore_fov(camera);

        // Shot ray: from the camera through the screen centre, starting level
        // with the player (so nothing behind the player is hit).
        let fwd = camera.forward();
        let fwd = aim134_fwd(fwd, camera.fov_y_deg, !turret75); // aim134: retail aim_reticle_elevation (shot ray 3.47 deg above the view centre)
        let chest = player.position() + Vec3::Y * 1.4;
        let along = (chest - camera.pos).dot(fwd).max(0.0);
        // sr1mis75 TURRET75: start the shot outside the own car (rays stop at cars; GUESSED 2.6 m = half a car length).
        let origin = camera.pos + fwd * (along + if turret75 { 2.6 } else { 0.0 });
        let (fwd, origin) = self.react128_qa(dt, camera, player.position(), peds, &mut input).unwrap_or((fwd, origin)); // gang128 QA only (STILWATER_REACT128_QA unset = nothing)

        // Targets: living peds.
        let mut views = peds.combat_view();
        self.downed = views.iter().filter(|v| v.alive && peds.react_state(v.id).is_some_and(|s| s.0)).map(|v| v.id).collect(); // melee17
        if prone138_on() && let Ok(d) = DOWNED138.lock() { self.downed.extend(d.iter().copied().filter(|id| self.extra_targets.iter().any(|v| v.id == *id && v.alive))); } // play138 PRONE138 (#183): + lying mission actors
        self.melee.fighting = views.iter().filter(|v| v.alive && peds.react_state(v.id).is_some_and(|s| s.1)).map(|v| v.id).collect(); // melee33
        self.melee.downed = self.downed.clone(); // melee33
        views.extend(self.extra_targets.iter().cloned()); // lc01: mission NPCs
        if let Some(h) = crate::grab36::held_id() { views.retain(|v| v.id != h); } // sr2grab36: the player's shots pass his hostage
        let mut targets: Vec<CombatTarget> = views
            .iter()
            .filter(|v| v.alive)
            .map(|v| {
                let stats = self
                    .peds_stats
                    .get(&preset_key(&v.preset))
                    .cloned()
                    .unwrap_or_default();
                let receiver = self
                    .receivers
                    .entry(v.id)
                    .or_insert_with(|| DamageReceiver::new(Health::with_maximum(stats.hit_points)))
                    .clone();
                CombatTarget {
                    id: v.id,
                    capsule: Capsule::standing(v.feet),
                    faction: stats.faction,
                    receiver,
                }
            })
            .collect();
        if notor147_on() { // cops147 NOTOR147: does a police officer see the player? (retail sub_821D1F98: any live cop perceiving him)
            let eye = player.position() + Vec3::Y * 1.4;
            let w = targets.iter().filter(|t| t.faction == Some(Faction::Police)).any(|t| {
                let c = t.capsule.top;
                let d = eye - c;
                let len = d.length();
                if len < 8.0 { return true; } // Detection_cone_length_near 8 m (240 deg)
                if len > 40.0 { return false; } // Detection_cone_length_far 40 m
                player.physics().shot_ray(c, d / len, len).is_none_or(|h| h.0 >= len - 0.8)
            });
            let w = w || crate::gang178::patrol_sees178(eye, player.physics()); // gang178 PATROL178: + officers in a police car
            if self.ctl.witness147 != Some(w) { log::info!("notor147: police witness {w}"); }
            self.ctl.witness147 = Some(w);
        }
        // Reticle over a ped?
        self.on_target = walking && targets.iter().any(|t| {
            let wd = player
                .physics()
                .shot_ray(origin, fwd, 150.0)
                .map_or(150.0, |h| h.0);
            ray_capsule(origin, fwd, t.capsule, wd).is_some()
        });
        // aim126 AIMFIX126: the point under the crosshair (wall / ped along the shot ray, 60 m if nothing, at least 4 m).
        self.a33.aim126 = {
            let mut ad = player.physics().shot_ray(origin, fwd, 150.0).map_or(60.0, |h| h.0);
            for t in &targets { if let Some((d, _)) = ray_capsule(origin, fwd, t.capsule, ad) { ad = ad.min(d); } }
            Some(origin + fwd * ad.max(4.0))
        };

        self.ctl.player_pos = player.position(); // play2
        let before = self.ctl.inventory.selected;
        if self.melee.gun121.is_some() && self.melee.busy() { input.fire_pressed = false; input.fire_held = false; input.reload = false; } // play121 GUNWHIP121: no shots mid-whip
        let mut frame = self
            .ctl
            .step(dt, input, origin, fwd, player.physics(), &mut targets);
        if self.ctl.inventory.selected != before {
            self.slot_flash = if wheel_pick.is_some() { 0.35 } else { 2.5 }; // play2: show the slot strip; wheel20: just fade after a radial pick
            self.wheel.prev = before; // wheel20: tap-Q swaps back
            if wheel_pick.is_some() {
                log::info!("wheel20: equipped slot {:?} (was {:?})", self.ctl.inventory.selected, before);
            }
        }
        // melee16: fists (nothing selected): retail unarmed combos.
        self.melee_knock.clear(); // melee17
        self.kdb128.clear(); // play128
        if crate::melee::limb121_on() && let Some(b) = entities.player_body() && self.melee.rig121.as_ref().is_none_or(|r| r.bones.len() != b.ch.rig.bones.len()) { // play121b LIMB121: player rig for the limb sweep
            self.melee.rig121 = Some(std::sync::Arc::new(b.ch.rig.clone()));
        }
        let melee_face = if walking { self.melee_step(dt, &input, player, fwd, &mut targets, &mut frame) } else { None };
        // melee18: hold the facing while a move or a flinch plays; the stick
        // only drives the body as fast as the clip's own root motion (retail
        // attacks are anim-driven: standing punches root the body, running
        // punches carry their run-in).
        let lock = if let Some(f) = melee_face {
            let mut v = self.melee.active.as_ref().and_then(|a| self.melee_book.anims.get(&a.clip).map(|c| root_motion_velocity(c, a.t, dt, f))).unwrap_or(Vec3::ZERO);
            // melee18: the step-in stops at the body in front (peds have no
            // player-blocking capsule): no walking through the target.
            let me = player.position();
            for t in &targets {
                let d = Vec3::new(t.capsule.bottom.x - me.x, 0.0, t.capsule.bottom.z - me.z);
                let l = d.length();
                if l < MELEE_STOP_DIST && l > 1e-3 && (t.capsule.bottom.y - me.y).abs() < 1.5 {
                    let n = d / l;
                    let into = v.dot(n);
                    if into > 0.0 {
                        v -= n * into;
                    }
                }
            }
            // coord29: snap-in. Close the gap to the soft-lock target before the hit lands
            // (retail-like auto step-in; speeds GUESSED). STILWATER_MELEE29=0 = old.
            if crate::melee::melee29_on() && !crate::melee::melee33_on() { // melee33: retail has no snap-in (root motion only)
                let fd = Vec3::new(-f.sin(), 0.0, -f.cos());
                let pre_impact = self.melee.active.as_ref().and_then(|a| self.melee_book.moves.get(&a.mv).map(|m| a.t < m.impact.1)).unwrap_or(false);
                let tgt = targets.iter().filter(|t| !t.receiver.health.is_dead() && (t.capsule.bottom.y - me.y).abs() < 1.5).filter_map(|t| {
                    let d = Vec3::new(t.capsule.bottom.x - me.x, 0.0, t.capsule.bottom.z - me.z);
                    let l = d.length();
                    (l > 1e-3 && l < 4.8 && (d / l).dot(fd) > 0.7).then_some((l, d / l))
                }).min_by(|a, b| a.0.total_cmp(&b.0));
                if let (true, Some((l, n))) = (pre_impact, tgt) {
                    let gap = l - (MELEE_STOP_DIST + 0.15);
                    if gap > 0.0 {
                        let want = (gap / 0.12).min(7.0);
                        let have = v.dot(n);
                        if want > have { v += n * (want - have); }
                    }
                }
            }
            Some((f, v))
        } else if self.blocking && crate::melee::melee29_on() {
            // coord29: retail block roots the player (no walking while blocking).
            Some((player.facing(), Vec3::ZERO))
        } else if let Some((k, t)) = self.player_react.filter(|(k, _)| k.starts_with("m17_flinch")) {
            let f = player.facing();
            Some((f, self.melee_book.anims.get(k).map_or(Vec3::ZERO, |c| root_motion_velocity(c, t, dt, f))))
        } else {
            None
        };
        player.set_melee_lock(lock);
        self.refresh_clips(); // play2
        self.after_step(dt, &mut frame, player, peds); // play2
        for t in &targets {
            self.receivers.insert(t.id, t.receiver.clone());
        }
        self.shots.extend(frame.shots.iter().map(|s| (origin, s.dir, s.hit.distance))); // lc01
        if std::env::var("STILWATER_AIM136_LOG").is_ok() { // play129 #136 QA: each shot vs the crosshair ray (camera centre) and the ped under the reticle
            for s in &frame.shots {
                let ret = targets.iter().filter_map(|t| ray_capsule(origin, fwd, t.capsule, 150.0).map(|r| (r.0, t.id))).min_by(|a, b| a.0.total_cmp(&b.0));
                log::info!("aim136: shot {:.2} deg off the crosshair, hit {:?} target {:?} at {:.1} m pos {:.2}, reticle ped {:?}", s.dir.angle_between(fwd).to_degrees(), s.hit.kind, s.target, s.hit.distance, s.hit.position, ret);
            }
        }
        self.receivers
            .retain(|id, _| views.iter().any(|v| v.id == *id));

        // Body pose and the weapon in the hand.
        let facing = if self.ctl.ready() && !(self.melee.gun121.is_some() && self.melee.busy()) { // play121 GUNWHIP121: the whip turns to its target
            Some((-fwd.x).atan2(-fwd.z))
        } else {
            None
        };
        if let Some(f) = facing.or(melee_face) && !turret75 { // sr1mis75: the body stays seated
            player.set_facing(f);
        }
        self.prop178 = None; // ui178
        if walking {
            self.pose_body(dt, player, entities);
            if crate::item168::drug178_on() { self.drug178_frame(dt, player, entities); } // ui178 DRUG178
        }

        // Shots: effects, ped reactions, rewards.
        if crate::ped_react::gunfire53_on() && (frame.fired || frame.launched) { // pedai53: authored Sound_Radius, 0 = silent
            let r = self.ctl.inventory.current().map_or(50.0, |s| s.state.weapon.sound_radius_m);
            if r > 0.0 { peds.scare(player.position(), r, FLEE_SECONDS); }
            log::info!("gunfire53: {} sound radius {r:.0} m", if frame.fired { "shot" } else { "launch" });
        }
        if frame.fired {
            let muzzle = self.muzzle.unwrap_or(chest + fwd * 0.5);
            self.fx.muzzle_flash(muzzle, fwd);
            let radius = self
                .ctl
                .inventory
                .current()
                .map_or(50.0, |s| s.state.weapon.sound_radius_m.max(10.0));
            if !crate::ped_react::gunfire53_on() { peds.scare(player.position(), radius, FLEE_SECONDS); } // pedai53
        }
        // audio12: weapon sounds from weapons.xtbl (Fire_Sound / Reload_Sound / No_Ammo_Sound) + bullet impacts
        if let Some(w) = self.ctl.inventory.current().map(|s| &s.state.weapon) {
            let at = player.position() + Vec3::Y * 1.2;
            if frame.fired || frame.melee || frame.launched { crate::sfx::weapon(&w.fire_sound, at); }
            if frame.melee && w.is_melee() && crate::sfx::audio33_on() { // audio33: melee-weapon hits = retail flesh foley of the weapon's move group
                let cues = crate::sfx::melee_weapon_flesh(&w.name, &w.class_name);
                for d in &frame.damage { crate::sfx::play_one_of(cues, d.event.hit_position, 1.0, 0.0); }
            }
            if frame.reload_started { crate::sfx::weapon(&w.reload_sound, at); }
            // play119 #59: the dry-fire click/rack (No_Ammo_Sound) only for an EMPTY magazine; a click inside the refire delay
            // (RateLimited) or during a reload played it after every fast shot (pump shotgun PUMPGUN_DRY_FIRE = a rack = 'reload sound').
            let dry119 = if dry119_on() { matches!(frame.fire_error, Some(FireError::EmptyMagazine)) } else { frame.fire_error.is_some() };
            if dry119 && !frame.fired { crate::sfx::weapon(&w.dry_fire_sound, at); }
            let rifle = w.fire_sound.contains("AK47") || w.fire_sound.contains("M16") || w.fire_sound.contains("SNIPER");
            for s in frame.shots.iter().filter(|s| matches!(s.hit.kind, HitKind::World | HitKind::Object | HitKind::Vehicle)) { crate::sfx::impact(s.hit.position, rifle); }
        }
        for s in &frame.shots {
            let start = self.muzzle.unwrap_or(origin);
            let end = if s.hit.kind == HitKind::None {
                origin + s.dir * s.hit.distance.max(1.0)
            } else {
                s.hit.position
            };
            self.fx.tracer(start, end);
            match s.hit.kind {
                HitKind::Target => self.fx.blood(s.hit.position, s.dir),
                HitKind::World | HitKind::Vehicle | HitKind::Object => {
                    self.fx.impact(s.hit.position, s.hit.normal, s.dir);
                    self.world_hits.push((s.hit.position, s.hit.damage)); // vehdamage
                }
                _ => {}
            }
        }
        for d in &frame.damage {
            crate::hit178::note(d.target, d.event.hit_position.y, !frame.melee && !self.melee_knock.iter().any(|k| k.0 == d.target)); // fix178 HIT178
            if self.extra_targets.iter().any(|v| v.id == d.target) {
                self.extra_hits.push((d.target, d.event.killed)); // lc01
            }
            if d.event.killed {
                let preset = views
                    .iter()
                    .find(|v| v.id == d.target)
                    .map(|v| v.preset.clone())
                    .unwrap_or_default();
                let stats = self
                    .peds_stats
                    .get(&preset_key(&preset))
                    .cloned()
                    .unwrap_or_default();
                let cash = cash_drop(stats.cash, d.target ^ self.kills as u64);
                self.ctl.wallet.add(cash);
                self.kills += 1;
                // melee17: Peds::hit (killed) plays the death clip (was peds.kill).
                let mut h = self.ped_hit(d.target, player.position(), frame.melee, true);
                crate::ragdoll::blast_hit57(d.target, &d.event.packet, &mut h); // polish57: EXPLRAG57
                peds.hit(d.target, h);
                log::info!(
                    "combat: killed {preset} (+${cash}); notoriety police {} ({:.0} pts)",
                    self.notoriety_level(),
                    self.ctl.notoriety.get_points(Faction::Police)
                );
            } else {
                // melee17: retail flinch / knockdown, then flee or fight back (was scare_one).
                let mut h = self.ped_hit(d.target, player.position(), frame.melee, false);
                crate::ragdoll::blast_hit57(d.target, &d.event.packet, &mut h); // polish57: EXPLRAG57
                // rag23: retail SUCKER PUNCH - a punch on a ped that is not fighting the player (and not
                // already down) drops it to the ground (ragdoll), instead of a flinch.
                if h.kind == crate::ped_react::PedHitKind::Punch && crate::ragdoll::enabled() && peds.react_state(d.target).is_some_and(|(down, fighting)| !down && !fighting) {
                    h.knockdown = true;
                }
                // play128 MHIT128: retail 'knock down from behind (NPC only)' (punch_move_*, tackle, nstick/2hm/tireiron moves): hit from behind -> down.
                if crate::melee::mhit128_on() && !h.knockdown && self.kdb128.contains(&d.target) && peds.behind128(d.target, player.position()) {
                    h.knockdown = true;
                    log::info!("mhit128: ped {} hit from behind -> knockdown", d.target);
                }
                if peds.hit(d.target, h) == crate::ped_react::HitOutcome::Ignored {
                    peds.scare_one(d.target, player.position(), FLEE_SECONDS);
                }
            }
            peds.alert_gang128(d.target, player.position()); // gang128 REACT128 (#83): the victim's gang mates nearby attack the player
        }
        if frame.reload_started {
            log::debug!("combat: reloading");
        }
        { let mut c = self.cards(); c.extend(crate::blood176::cards(camera.pos)); renderer.set_particles(camera.pos, &c); } // lc01: + mission cards // blood176: + pools / splats
    }

    /// gang128 QA only: STILWATER_REACT128_QA=<s> - from <s> s on the player shoots the nearest street gang member (3-30 m) with
    /// his first firearm (aim + fire every 0.4 s, chest height, camera turned to it) until it dies, then the camera keeps looking
    /// at the body for 14 s and the states of the gang members within 30 m are logged every second ('react128 QA').
    fn react128_qa(&mut self, dt: f32, camera: &mut FlyCamera, feet: Vec3, peds: &Peds, input: &mut CombatInput) -> Option<(Vec3, Vec3)> {
        #[derive(Default, Clone, Copy)]
        struct Q { t: f32, tgt: Option<(u64, Vec3)>, fire: f32, dead_at: Option<f32>, log: f32, shots: u32 }
        thread_local! { static S: std::cell::Cell<Q> = std::cell::Cell::new(Q::default()); }
        static AT: std::sync::OnceLock<Option<f32>> = std::sync::OnceLock::new();
        let start = (*AT.get_or_init(|| std::env::var("STILWATER_REACT128_QA").ok().and_then(|v| v.trim().parse().ok())))?;
        let mut q = S.with(|c| c.get());
        q.t += dt.clamp(0.0, 0.1);
        let out = (|| {
            if q.t < start { return None; }
            let views = peds.combat_view();
            if q.dead_at.is_none() {
                let alive = |id: u64| views.iter().find(|v| v.id == id && v.alive).map(|v| v.feet);
                match q.tgt {
                    Some((id, _)) if alive(id).is_some() => { q.tgt = Some((id, alive(id).unwrap_or_default())); }
                    Some((id, at)) => { q.dead_at = Some(q.t); log::info!("react128 QA: target ped {id} down at {at:.1} after {} shots", q.shots); }
                    None => {
                        q.tgt = views.iter().filter(|v| v.alive && crate::peds::gang_tag(&v.preset).is_some()).map(|v| (v.id, v.feet))
                            .filter(|(_, f)| (*f - feet).length() > 3.0 && (*f - feet).length() < 30.0)
                            .min_by(|a, b| (a.1 - feet).length().total_cmp(&(b.1 - feet).length()));
                        if let Some((id, at)) = q.tgt { log::info!("react128 QA: target gang ped {id} at {at:.1} ({:.1} m)", (at - feet).length()); }
                        else if q.log <= 0.0 { q.log = 2.0; log::info!("react128 QA: no gang ped within 30 m"); }
                        q.log -= dt;
                    }
                }
            }
            let (id, at) = q.tgt?;
            let chest = at + Vec3::Y * 1.2;
            camera.look_at(chest);
            if let Some(d0) = q.dead_at {
                let k = q.t - d0;
                q.log -= dt;
                static LOG: std::sync::OnceLock<f32> = std::sync::OnceLock::new(); // gang129 QA: STILWATER_REACT128_QA_LOG=<s> logs longer (every 5 s after 14 s, all gang peds within 120 m)
                let span = *LOG.get_or_init(|| std::env::var("STILWATER_REACT128_QA_LOG").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(14.0));
                if k < span && q.log <= 0.0 {
                    q.log = if k < 14.0 { 1.0 } else { 5.0 };
                    let st = peds.gang_states128(at, if span > 14.0 { 120.0 } else { 30.0 });
                    let s: Vec<String> = st.iter().map(|(i, g, d, f, fl, _)| format!("{i}/g{g} {d:.1}m {}", if *f { "FIGHT" } else if *fl { "FLEE" } else { "idle" })).collect();
                    log::info!("react128 QA: +{k:.0} s after ped {id} went down: {} gang peds within {} m ({} FIGHT): [{}]", st.len(), if span > 14.0 { 120 } else { 30 }, st.iter().filter(|x| x.3).count(), s.join(", "));
                }
                return None;
            }
            if self.ctl.inventory.current().is_none_or(|s| s.state.weapon.is_melee() || s.state.weapon.is_projectile()) {
                if let Some(i) = (0..SLOT_COUNT).find(|i| self.ctl.inventory.slots[*i].as_ref().is_some_and(|s| !s.state.weapon.is_melee() && !s.state.weapon.is_projectile())) {
                    input.select = Some(i as u8 + 1);
                }
            }
            input.aim = true;
            q.fire -= dt;
            if q.fire <= 0.0 { q.fire = 0.4; q.shots += 1; input.fire_pressed = true; input.fire_held = true; }
            let o = feet + Vec3::Y * 1.6;
            let d = (chest - o).normalize_or_zero();
            Some((d, o + d * 0.4))
        })();
        S.with(|c| c.set(q));
        out
    }

    /// melee16: one unarmed frame: start / chain moves on the attack
    /// presses, land hits in the GML1 impact windows (damage through the
    /// controller, so notoriety, kills and mission hits work as for shots).
    /// Returns the facing the body should snap to (soft lock) while a move
    /// plays.
    fn melee_step(
        &mut self,
        dt: f32,
        input: &CombatInput,
        player: &Player,
        view: Vec3,
        targets: &mut [CombatTarget],
        frame: &mut CombatFrame,
    ) -> Option<f32> {
        if self.ctl.inventory.selected.is_some() {
            // play121 GUNWHIP121: a firearm with retail gun melee -> RMB (secondary) pistol-whips; anything else as before.
            let gun = if crate::gunwhip121::on() { self.ctl.inventory.current().map(|s| s.state.weapon.name.to_ascii_lowercase()).filter(|n| self.melee_book.gun121.contains_key(n)) } else { None };
            let Some(gun) = gun else {
                self.melee.active = None;
                self.melee.gun121 = None;
                self.melee.live_alt121 = false;
                return None;
            };
            if self.melee.gun121.as_ref() != Some(&gun) {
                self.melee.active = None;
                self.melee.gun121 = Some(gun);
            }
        } else if self.melee.gun121.take().is_some() {
            self.melee.active = None; // play121: holstered mid-whip
        }
        // play140 #199 BEAT140 (GUESSED): an attack press cuts the player's flinch once FLINCH_MIN of it played (the player
        // can always fight back; was: locked for the whole ~1-1.5 s flinch, re-flinched by the next attacker = chain stun)
        if crate::beat140::on() && !self.blocking && self.melee.gun121.is_none()
            && self.player_react.is_some_and(|(k, t)| k.starts_with("m17_flinch") && t >= crate::beat140::FLINCH_MIN)
            && (input.fire_pressed || input.alt_pressed || input.special_pressed || self.live_press) {
            log::info!("beat140: attack press cuts the player's flinch at {:.2} s", self.player_react.map_or(0.0, |r| r.1));
            self.player_react = None;
            crate::beat140::RECOVER_T.with(|r| r.set(crate::beat140::RECOVER));
        }
        // melee17: no new moves while blocking or flinching.
        if self.blocking || self.player_react.is_some_and(|(k, _)| k.starts_with("m17_flinch")) {
            self.live_press = false;
            return None;
        }
        let press = if self.melee.gun121.is_some() { // play121 GUNWHIP121: only RMB (retail LT) starts the gun melee
            self.live_press = false;
            (input.alt_pressed || std::mem::take(&mut self.melee.live_alt121)).then_some(crate::melee::Button::Secondary)
        } else if input.fire_pressed || std::mem::take(&mut self.live_press) {
            Some(crate::melee::Button::Primary)
        } else if input.alt_pressed {
            Some(crate::melee::Button::Secondary)
        } else if input.special_pressed {
            Some(crate::melee::Button::Special)
        } else {
            None
        };
        if press.is_some() && self.melee_book.moves.is_empty() {
            log::warn!("melee16: attack pressed but no melee moves loaded");
        }
        let moving = player.horizontal_speed() > 2.6;
        // melee17: downed ped in reach in front -> prone kick / stomp.
        let fwd_p = { let f = player.facing(); Vec3::new(-f.sin(), 0.0, -f.cos()) };
        self.melee.prone_target = !self.melee.busy() && targets.iter().any(|t| {
            let d = Vec3::new(t.capsule.bottom.x - player.position().x, 0.0, t.capsule.bottom.z - player.position().z);
            self.downed.contains(&t.id) && d.length() < 1.8 && d.normalize_or_zero().dot(fwd_p) > 0.3
        });
        let me = player.position();
        self.melee.aim = player.stick_dir(); // melee33: retail picks the target along the stick
        let f = self.melee.step(&self.melee_book, dt, press, moving, me, player.facing(), view, targets);
        if let Some(m) = &f.started {
            let clip = self.melee_book.moves.get(m).map(|m| m.clip.clone()).unwrap_or_default();
            log::info!(
                "melee16: start {m} clip {clip} (loaded {}) at {:.1} targets {}",
                self.melee_book.anims.contains_key(&clip),
                me,
                targets.len()
            );
            if crate::melee::melee33_on() { // melee33
                let lk = self.melee.lock.and_then(|id| targets.iter().find(|t| t.id == id)).map(|t| (t.id, (t.capsule.bottom - me).length()));
                log::info!("melee33: {m} lock {:?} stick {:.2} facing {:.0}", lk, self.melee.aim.length(), player.facing().to_degrees());
            }
            if let Some(g) = self.melee.gun121.as_ref().and_then(|w| self.melee_book.gun121.get(w)) { // play121 GUNWHIP121: retail Secondary_Fire_Sound, not the gunshot (frame.melee plays Fire_Sound)
                crate::sfx::weapon(&g.sound, me + Vec3::Y * 1.2);
                log::info!("gunwhip121: {} whip {m} clip {clip} sound {}", self.melee.gun121.as_deref().unwrap_or("?"), g.sound);
            } else {
            frame.melee = true;
            }
            if !crate::sfx::audio33_on() && self.melee.gun121.is_none() { crate::sfx::weapon("WPN_SWING", me + Vec3::Y * 1.2); } // audio33: retail fists have no swing cue (no unarmed weapons.xtbl Fire_Sound); WPN_SWING is not a retail cue
        }
        for h in &f.hits {
            let Some(k) = targets.iter().position(|t| t.id == h.target) else { continue };
            let (dmg178, push178) = self.inv168.melee_mul178(); // ui178 DRUG178: Melee_Boost / Beer_Muscles of the running drink
            let packet = DamagePacket {
                amount: h.damage * dmg178,
                kind: DamageKind::Melee,
                target: DamageTarget::Npc,
                impulse: h.dir * h.force * push178,
                cause: DeathCause::Damage,
            };
            let mut t = targets[k].clone();
            self.ctl.hurt(&mut t, packet, h.at, frame);
            log::info!(
                "melee16: HIT {} with {} dmg {:.0} -> hp {:.0}/{:.0}{}{}",
                h.target,
                h.mv,
                h.damage * dmg178,
                t.receiver.health.current,
                t.receiver.health.maximum,
                if h.knockdown { " KNOCKDOWN" } else { "" },
                if t.receiver.health.is_dead() { " KILLED" } else { "" }
            );
            // loot125 #131 WHIPKD125: retail melee.xtbl gun moves (pistol_/smg_/ak_/sg_/rpg_ stand + move) carry 'always knock down'
            // (VERIFIED play122 #102); mission / police actors only flinched (kills / hits go through extra_hits without the flag).
            if h.knockdown && !t.receiver.health.is_dead() && whipkd125_on() && crate::mission::actors::kd114_on()
                && ["pistol_", "smg_", "ak_", "sg_", "rpg_"].iter().any(|p| h.mv.starts_with(p)) && self.extra_targets.iter().any(|v| v.id == h.target) {
                if let Ok(mut q) = WHIPKD125.lock() { q.push((h.target, h.dir)); }
                log::info!("whipkd125: actor {} knocked down by {}", h.target, h.mv);
            }
            targets[k] = t;
            if crate::melee::mhit128_on() { // play128 MHIT128: retail ImpactDir (3D, world) instead of the flat attacker->target dir
                self.melee_knock.push((h.target, h.knockdown, h.idir, h.force * push178)); // ui178
                if h.kd_behind { self.kdb128.push(h.target); }
                log::info!("mhit128: {} on {} force {:.0} idir {:.2?}{}", h.mv, h.target, h.force, h.idir, if h.kd_behind { " kd-behind" } else { "" });
            } else {
            self.melee_knock.push((h.target, h.knockdown, h.dir, h.force)); // melee17: forwarded to Peds::hit; rag23: + dir/force
            }
            // play121b #63 FXHIT121: the move's retail ImpactFX (melee_hit = sweat spray + star; blank = none, VERIFIED parser
            // sub_82454E78 stores handle -1). Before: blood on every punch. STILWATER_FXHIT121=0 = old.
            if fxhit121_on() {
                match self.melee_book.moves.get(&h.mv).map(|m| m.fx.as_str()) {
                    Some("melee_hit") => self.fx.melee_hit(h.at, h.dir),
                    Some("") | None => {}
                    Some(_) => self.fx.blood(h.at, h.dir),
                }
            } else {
                self.fx.blood(h.at, h.dir);
            }
            if crate::sfx::audio33_on() { // audio33: retail per-move ImpactFoleyFlesh (punch IMP_FLESH_HIT_FLESH, kick/stomp IMP_FLESH_KICK_FLESH) instead of the bullet-on-concrete IMP_HG_HIT_co
                let cue = self.melee_book.moves.get(&h.mv).map(|m| m.foley_flesh.clone()).filter(|c| !c.is_empty()).unwrap_or_else(|| "IMP_FLESH_HIT_FLESH".to_owned());
                crate::sfx::play_one_of(&[cue.as_str()], h.at, 1.0, 0.0);
                if h.knockdown { crate::sfx::play_one_of(&["Ragdoll Body Hit"], h.at - Vec3::Y, 1.0, 0.6); } // body fall, delay GUESSED
            } else {
            crate::sfx::impact(h.at, false);
            }
        }
        // melee18: walking away cancels the move in its retail cancel window.
        if f.started.is_none() && player.stick_held() && self.melee.cancel_to_move(&self.melee_book) {
            log::info!("melee18: move cancelled by movement");
        }
        let busy = self.melee.busy();
        if !busy {
            self.melee_turn = None; // melee18
            return None;
        }
        // melee18: retail turns to the soft-lock target over a few frames
        // (fps-independent exponential turn) instead of a 1-frame snap.
        if let Some(face) = player_face_hint(f.face, player) {
            self.melee_turn = Some(face);
        }
        let goal = self.melee_turn.unwrap_or(player.facing());
        let cur = player.facing();
        let d = (goal - cur + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        let k = 1.0 - (-dt.clamp(0.0, 0.1) / MELEE_TURN_TAU).exp();
        Some(if d.abs() < 0.01 { goal } else { cur + d * k })
    }

    /// melee17: the Peds::hit packet for a damage event on `target`.
    fn ped_hit(&self, target: u64, from: Vec3, melee: bool, killed: bool) -> crate::ped_react::PedHit {
        let m = self.melee_knock.iter().find(|k| k.0 == target);
        let knockdown = m.is_some_and(|k| k.1);
        let kind = if melee || m.is_some() { crate::ped_react::PedHitKind::Punch } else { crate::ped_react::PedHitKind::Bullet };
        let (dir, damage) = m.map_or((Vec3::ZERO, 0.0), |k| (k.2, k.3)); // rag23: real punch direction for the ragdoll impulse
        crate::ped_react::PedHit { from, dir, damage, kind, knockdown, killed }
    }

    /// melee16: the live harness presses attack (as a left click).
    pub fn live_press(&mut self) {
        if std::env::var("STILWATER_MELEE_ALT121").is_ok_and(|v| v == "1") { self.melee.live_alt121 = true; return; } // play121: harness RMB
        self.live_press = true;
    }

    /// melee16: hit points of a combat target (-1 = unknown yet).
    pub fn target_hp(&self, id: u64) -> f32 {
        self.receivers.get(&id).map_or(-1.0, |r| r.health.current)
    }

    /// homie30: health fraction of a ped (-1 = unknown).
    pub fn target_hp_frac(&self, id: u64) -> f32 {
        self.receivers.get(&id).map_or(-1.0, |r| (r.health.current / r.health.maximum.max(1.0)).clamp(0.0, 1.0))
    }

    /// melee16: damage the player from `player_hits` (mission thugs, peds).
    fn apply_player_hits(&mut self, player: &Player) {
        for h in std::mem::take(&mut self.player_hits) {
            if self.ctl.health.health.is_dead() {
                break;
            }
            let packet = DamagePacket {
                amount: h.damage,
                kind: DamageKind::Melee,
                target: DamageTarget::Player,
                impulse: (player.position() - h.from).normalize_or_zero() * 35.0,
                cause: DeathCause::Damage,
            };
            // melee17: retail directional flinch (or block flinch, most damage stopped).
            let mut packet = packet;
            let f = player.facing();
            let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
            let to = Vec3::new(h.from.x - player.position().x, 0.0, h.from.z - player.position().z).normalize_or_zero();
            let (d, cross) = (fwd.dot(to), fwd.z * to.x - fwd.x * to.z);
            let dir = if d > 0.5 { 0 } else if d < -0.5 { 1 } else if cross > 0.0 { 2 } else { 3 };
            let blocked = self.blocking && dir != 1;
            // play140 #199 BEAT140 (GUESSED): a hit while the player still flinches or in the short recover window after it
            // deals its damage but does not restart the flinch / cancel the player's move (2+ attackers chain-stunned the player).
            let stun140 = !blocked && crate::beat140::on()
                && (self.player_react.is_some_and(|(k, _)| k.starts_with("m17_flinch")) || crate::beat140::RECOVER_T.with(|r| r.get()) > 0.0);
            if blocked {
                packet.amount *= BLOCK_DAMAGE;
            } else if !stun140 {
                self.melee.active = None; // a flinch interrupts the player's own move
            }
            let key = match (blocked, dir) {
                (true, 0) => "m17_block_front",
                (true, 2) => "m17_block_left",
                (true, _) => "m17_block_right",
                (false, 0) => "m17_flinch_front",
                (false, 1) => "m17_flinch_back",
                (false, 2) => "m17_flinch_left",
                (false, _) => "m17_flinch_right",
            };
            // fix178 HIT178: retail pick (NPC punches land at head height: h.from carries no hit point, GUESSED high)
            let k178 = crate::hit178::PLAYER_KEYS[crate::hit178::pick(fwd, player.position(), h.from, None, false).min(9)].0;
            let key = if !blocked && crate::hit178::on() && self.melee_book.anims.contains_key(k178) { k178 } else { key };
            if stun140 { log::info!("beat140: player hit during flinch / recover -> no new flinch dmg {:.0}", packet.amount); } else { // play140 #199
            self.player_react = Some((key, 0.0));
            log::info!("melee17: player {} {key} dmg {:.0}", if blocked { "BLOCKED" } else { "hit" }, packet.amount);
            }
            if crate::sfx::audio33_on() { // audio33: ped punch on the player = retail punch ImpactFoleyFlesh; blocked = ImpactFoleyWorld IMP_FLESH_HIT (GUESSED: no retail block cue found)
                crate::sfx::play_one_of(&[if blocked { "IMP_FLESH_HIT" } else { "IMP_FLESH_HIT_FLESH" }], player.position() + Vec3::Y * 1.4, if blocked { 0.8 } else { 1.0 }, 0.0);
            }
            let e = sr_gameplay::apply_damage(&mut self.ctl.health, packet, player.position() + Vec3::Y * 1.4);
            log::info!(
                "melee16: player hit {:.0} -> hp {:.0}/{:.0}{}",
                h.damage,
                self.ctl.health.health.current,
                self.ctl.health.health.maximum,
                if e.killed { " KILLED" } else { "" }
            );
        }
    }

    /// melee16: play the current unarmed move's clip on the player body
    /// (short cross-fade in and out of the locomotion pose).
    fn pose_melee(&mut self, dt: f32, player: &Player, entities: &mut Entities) {
        // melee18: one pose source per frame with fps-independent blends:
        // melee clip (own move > reaction > block) blended over this frame's
        // locomotion pose; chained moves cross-fade from the last melee pose;
        // when the move ends the last melee pose fades out (no 1-frame snap).
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let react = self.player_react.and_then(|(k, t)| self.melee_book.anims.get(k).map(|a| (a, t, k.to_string())));
        let block = self.blocking.then(|| self.melee_book.anims.get("m17_block")).flatten().map(|a| (a, a.duration() * 0.5, "m17_block".to_string()));
        let own = self.melee.active.as_ref().and_then(|a| self.melee_book.anims.get(&a.clip).map(|m| (m, a.t, format!("{}#{}", a.clip, self.melee.swings))));
        let src = own.or(react).or(block);
        let busy = src.is_some();
        self.melee_blend = if busy {
            (self.melee_blend + dt / MELEE_BLEND_IN).min(1.0)
        } else {
            (self.melee_blend - dt / MELEE_BLEND_OUT).max(0.0)
        };
        let w = smooth01(self.melee_blend);
        let Some(body) = entities.player_body() else { return };
        let model = Mat4::from_rotation_translation(
            Quat::from_rotation_y(player.facing() + std::f32::consts::PI),
            player.position(),
        );
        let base = entities.player_global().map(|b| b.to_vec());
        let label;
        let g = if let Some((anim, t, key)) = src {
            let cur = anim.sample(&body.ch.rig, t.min(anim.duration()));
            if self.melee_src.as_deref() != Some(key.as_str()) {
                // a new clip: cross-fade from the pose shown last frame
                if !self.melee_hold.is_empty() && self.melee_hold.len() == cur.len() {
                    self.melee_from = std::mem::take(&mut self.melee_hold);
                    self.melee_xfade = 0.0;
                }
                self.melee_src = Some(key.clone());
            }
            let mut m = cur;
            if self.melee_xfade < 1.0 && self.melee_from.len() == m.len() {
                self.melee_xfade = (self.melee_xfade + dt / MELEE_CHAIN_BLEND).min(1.0);
                m = blend_global(&self.melee_from, &m, smooth01(self.melee_xfade));
            }
            self.melee_hold = m.clone();
            label = key;
            match &base {
                Some(b) if w < 1.0 && b.len() == m.len() => blend_global(b, &m, w),
                _ => m,
            }
        } else if self.melee_blend > 0.0 && !self.melee_hold.is_empty() {
            self.melee_src = None;
            label = "fadeout".to_string();
            match &base {
                Some(b) if b.len() == self.melee_hold.len() => blend_global(b, &self.melee_hold, w),
                _ => self.melee_hold.clone(),
            }
        } else {
            self.melee_src = None;
            self.melee_hold.clear();
            self.melee_from.clear();
            self.pose_log_line(dt, player, "loco", 0.0);
            return;
        };
        self.pose_log_line(dt, player, &label, w);
        entities.override_player_pose(&g, model);
    }

    /// melee18: STILWATER_MELEE_POSELOG=1 logs the pose source every frame.
    fn pose_log_line(&mut self, dt: f32, player: &Player, src: &str, w: f32) {
        let on = *self.pose_log.get_or_insert_with(|| std::env::var("STILWATER_MELEE_POSELOG").is_ok_and(|v| v == "1"));
        self.pose_frame += 1;
        if on {
            let t = self.melee.active.as_ref().map_or(-1.0, |a| a.t);
            log::info!(
                "melee18 pose: f {} dt {:.4} src {src} w {w:.2} xf {:.2} t {t:.3} spd {:.2} ground {} face {:.3} vel {:.2}",
                self.pose_frame,
                dt,
                self.melee_xfade,
                player.horizontal_speed(),
                player.on_ground(),
                player.facing(),
                Vec3::new(player.velocity().x, 0.0, player.velocity().z).length()
            );
        }
    }

    /// lc01: effect cards plus the mission's marker cards.
    fn cards(&self) -> Vec<sr_render::ParticleCard> {
        let mut c = self.fx.cards();
        c.extend(crate::skid141::cards()); // car141 SKID141 skid marks
        c.extend(self.extra_cards.iter().cloned());
        // aim126 PICKGLOW126 (#142): retail items_3d.xtbl gives every weapon pickup Glow_Type 'Weapons' and gameplay_constants.xtbl
        // Object_Glow_Colors Weapons = (0, 0, 153) (VERIFIED data). How retail draws the glow is not decoded: here an additive
        // flare card in that colour on the gun, pulsing (size 0.45 m, 1.5 s pulse GUESSED). STILWATER_PICKGLOW126=0 = off.
        if pickglow126_on() && !glow145_on() { // play145: the glow is on the gun itself (see instances)
            for k in &self.pickups {
                let pulse = 0.75 + 0.25 * (k.age * std::f32::consts::TAU / 1.5).sin();
                // verify127: soft round card (no texture, as look53 coronas), centre 0.3 m up: the flare texture at 0.12 m drew a grainy blob
                // cut flat by the ground (LOOKED job front12 11453 ab142_glow.jpg). Size / height GUESSED.
                c.push(sr_render::ParticleCard { pos: k.pos + Vec3::Y * 0.3, size: 0.4, colour: [0.0, 0.0, 153.0 / 255.0 * pulse * 1.6, 1.0], additive: true, soft: true, ..Default::default() });
            }
        }
        c
    }

    #[allow(dead_code)] // move6: replaced by camera_follow.rs
    fn aim_camera(&mut self, player: &Player, camera: &mut FlyCamera) {
        let base = *self.fov.get_or_insert(camera.fov_y_deg);
        camera.fov_y_deg = AIM_FOV.min(base);
        let fwd = camera.forward();
        let right = camera.right();
        let head = player.position() + Vec3::Y * 1.75;
        let pivot = head + right * AIM_RIGHT + Vec3::Y * AIM_UP;
        // Pull in front of walls (side first, then back).
        let phys = player.physics();
        let side = phys
            .raycast(head, right, AIM_RIGHT + 0.2)
            .map_or(AIM_RIGHT, |h| (h.distance - 0.2).max(0.0));
        let pivot = if side < AIM_RIGHT {
            head + right * side + Vec3::Y * AIM_UP
        } else {
            pivot
        };
        let dist = phys
            .raycast(pivot, -fwd, AIM_DIST)
            .map_or(AIM_DIST, |h| (h.distance - 0.25).max(0.2));
        camera.pos = pivot - fwd * dist;
    }

    fn restore_fov(&mut self, camera: &mut FlyCamera) {
        if let Some(f) = self.fov.take() {
            camera.fov_y_deg = f;
        }
    }

    /// Pick the weapon clip, override the body pose (ready / fire / reload),
    /// and place the weapon in the right hand.
    fn pose_body(&mut self, dt: f32, player: &Player, entities: &mut Entities) {
        // emote188: a taunt / compliment owns the body (the gun is put away meanwhile); aiming, a shot, a reload or a punch ends it
        if crate::pers159::emoting188() {
            if self.ctl.aiming || self.ctl.action != ActionState::None || self.melee.active.is_some() {
                crate::pers159::stop188();
            } else {
                self.play = None;
                self.a33.last.clear();
                self.a33.layer = 0.0;
                self.a33.rclip = None;
                self.a33.up = false;
                self.relax_w151 = 0.0;
                self.hide_weapon162();
                return;
            }
        }
        if reload33() && self.ctl.inventory.selected.is_some() {
            return self.pose_body33(dt, player, entities);
        }
        self.a33.last.clear();
        self.a33.layer = 0.0; // anim33: no stale reload fade after fists / holster
        self.a33.rclip = None;
        self.pose_body_old(dt, player, entities);
        if crate::item168::on() { self.pose_item168(entities); } // wheel168: use clip when unarmed
    }

    /// wheel168 (#307): unarmed (pose_body33 not running): the retail 'powerup' use clip over the upper body of the shown pose.
    fn pose_item168(&mut self, entities: &mut Entities) {
        if let Some((k, t, w)) = self.inv168.fit178() { return self.pose_fit178(entities, &k, t, w); } // ui178
        let Some((k, t, w)) = self.inv168.anim().map(|(k, t, w)| (k.to_owned(), t, w)) else { return };
        let Some(a) = self.anims.get(&k) else { return };
        let out = {
            let Some(body) = entities.player_body() else { return };
            let rig = &body.ch.rig;
            if self.a33.mask.len() != rig.bones.len() { self.a33.mask = upper_mask33(rig); }
            let Some(g) = entities.player_global() else { return };
            if g.len() != rig.bones.len() { return; }
            layer_upper33(rig, g, a, t, &self.a33.mask, smooth01(w))
        };
        let m = entities.player_model();
        entities.override_player_pose(&out, m);
    }

    /// ui178 DRUG178: the vomit / cough clip over the shown pose: the whole body standing, the upper body while moving (GUESSED).
    fn pose_fit178(&mut self, entities: &mut Entities, k: &str, t: f32, w: f32) {
        let Some(a) = self.anims.get(k) else { return };
        let out = {
            let Some(body) = entities.player_body() else { return };
            let rig = &body.ch.rig;
            if self.a33.mask.len() != rig.bones.len() { self.a33.mask = upper_mask33(rig); }
            let Some(g) = entities.player_global() else { return };
            if g.len() != rig.bones.len() { return; }
            if self.moving178 { layer_upper33(rig, g, a, t, &self.a33.mask, smooth01(w)) } else { blend_global(g, &a.sample(rig, t), smooth01(w)) }
        };
        let m = entities.player_model();
        entities.override_player_pose(&out, m);
    }

    /// ui178 DRUG178: after the pose of the frame: the item in the right hand and the effects at the mouth.
    fn drug178_frame(&mut self, dt: f32, player: &Player, entities: &Entities) {
        self.moving178 = player.horizontal_speed() > 0.4;
        self.prop178 = None;
        if self.inv168.fx178.is_empty() && !self.inv168.busy() { return; }
        let (Some(body), Some(g)) = (entities.player_body(), entities.player_global()) else { return };
        let model = entities.player_model();
        if let Some(k) = self.inv168.prop178() && let Some(t) = hand_transform(&body.ch, g, model, Hand::Right) {
            self.prop178 = Some((k, Mat4::from_translation(entities.grip158(false)) * t));
            self.weapon_transform = None; // GUESSED: the gun is put away while the item is used
            self.muzzle = None;
        }
        if self.inv168.fx178.is_empty() { return; }
        let rig = &body.ch.rig;
        let mir = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let tag = rig.tags.iter().find(|x| x.name.eq_ignore_ascii_case("mouth"));
        let f = player.facing();
        let ahead = Vec3::new(-f.sin(), 0.0, -f.cos());
        let mouth = tag.and_then(|t| g.get(t.bone).map(|b| (model * mir * *b * Mat4::from_translation(t.translation)).w_axis.truncate()))
            .or_else(|| rig.find("Head").and_then(|i| g.get(i)).map(|b| (model * mir * *b).w_axis.truncate() + ahead * 0.1))
            .unwrap_or(player.position() + Vec3::Y * 1.6 + ahead * 0.1);
        let v = player.velocity() * 0.5;
        for e in std::mem::take(&mut self.inv168.fx178) {
            let (name, dir) = match e {
                crate::item168::Fx178::Vomit => ("vomit", (ahead * 0.5 - Vec3::Y * 0.85).normalize()),
                crate::item168::Fx178::Cough => ("weed_cough", ahead),
                crate::item168::Fx178::Smoke => ("weed_smoke", (ahead + Vec3::Y * 0.15).normalize()),
            };
            self.fx.mouth178(name, mouth, dir, v, dt.clamp(0.0, 0.1));
        }
    }

    /// anim33: weapon body pose. Base = what the legs would show without the action (locomotion from
    /// entities, or the combat ready / walk-ready / jog-ready clip while the weapon is up); the reload
    /// clip is layered on the upper body (spine and below it) with a short blend in/out; a change of
    /// base source cross-fades from the last shown pose (no snap when the weapon goes up / down).
    fn pose_body33(&mut self, dt: f32, player: &Player, entities: &mut Entities) {
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let speed = player.horizontal_speed();
        let model = Mat4::from_rotation_translation(
            Quat::from_rotation_y(player.facing() + std::f32::consts::PI),
            player.position(),
        );
        let up = self.ctl.move_ready33();
        let Some(body) = entities.player_body() else { return };
        let rig = &body.ch.rig;
        if self.a33.mask.len() != rig.bones.len() {
            self.a33.mask = upper_mask33(rig);
            let names: Vec<String> = rig.bones.iter().enumerate().map(|(i, b)| format!("{i}:{}{}", b.name, if self.a33.mask[i] { "*" } else { "" })).collect();
            log::info!("anim33: rig {} bones, upper mask {} (*): {}", rig.bones.len(), self.a33.mask.iter().filter(|m| **m).count(), names.join(" "));
            for c in [Clip::Reload, Clip::ReloadMove, Clip::Fire, Clip::JogF] {
                if let Some(a) = self.clips.get(&c) {
                    let tr: Vec<String> = a.tracks.iter().enumerate().filter(|(_, t)| t.is_some()).map(|(i, _)| i.to_string()).collect();
                    log::info!("anim33: clip {:?} {:.2}s tracks {} [{}]", c, a.duration(), tr.len(), tr.join(","));
                }
            }
        }
        // 1. base pose
        let raise136 = match (self.ctl.raising136, &self.raise_clip136) { // play136 DRAW136: the raise clip is the base while it runs
            (Some(t), Some(a)) if self.ctl.action != ActionState::Fire => Some(a.sample(rig, t.min(a.duration()))),
            _ => None,
        };
        let base: Vec<Mat4> = if let Some(r) = raise136.clone().filter(|r| r.len() == rig.bones.len()) {
            r
        } else if up {
            let clip = self.pick_clip_loco33(player, speed);
            match self.ready_pose33(clip, dt, speed, rig) {
                Some(g) => g,
                None => return,
            }
        } else {
            self.play = None;
            match entities.player_global() {
                Some(g) => g.to_vec(),
                None => return,
            }
        };
        if base.len() != rig.bones.len() {
            return;
        }
        // 1b. play151 RELAX151 (#276): gun held but lowered -> the group's relaxed upper body over the mover's legs
        let mut base = base;
        // gun165 GUN165 (#294): also the mover's idle variants / starts / stops / turns / sprint (any on-foot locomotion clip)
        let relax165 = if raise136.is_none() && !up && self.melee.active.is_none() && relax151_on() && gun165_on() { relax_kind165(player) } else { None };
        let relax = if gun165_on() { relax165.map(|(k, _)| (k, 0.0)) } else if raise136.is_none() && !up && self.melee.active.is_none() && relax151_on() { relax_kind151(player) } else { None };
        self.relax_w151 = if relax.is_some() { (self.relax_w151 + dt / 0.2).min(1.0) } else { (self.relax_w151 - dt / 0.2).max(0.0) };
        if let Some((k, phase)) = relax165 { // gun165: plain cycles phase-locked to the legs, everything else on its own clock
            let d = self.relax151[k].as_ref().map_or(1.0, |a| a.duration().max(0.05));
            self.relax_t151 = match phase {
                _ if k == 0 => self.relax_t151 + dt,
                Some(p) => entities.move_phase165().unwrap_or(p), // gun165: the body's clip clock (mover loop time is always 0)
                None if self.relax_k151 == k => (self.relax_t151 + dt / d).rem_euclid(1.0),
                None => 0.0,
            };
            self.relax_k151 = k;
        } else if let Some((k, phase)) = relax { self.relax_k151 = k; self.relax_t151 = if k == 0 { self.relax_t151 + dt } else { phase }; }
        gun165_clip_log(player, relax165, self.relax_w151, dt); // gun165: STILWATER_GUN165_LOG=1 only
        if std::env::var("STILWATER_GUN165_LOG").is_ok_and(|v| v.trim() == "1") { // gunfloor167 diag (#294): the layer state after a shot
            thread_local! { static T167: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
            if T167.with(|c| { let v = c.get() + dt; if v >= 0.25 { c.set(0.0); true } else { c.set(v); false } }) {
                log::info!("gun167 state: up {up} aiming {} action {:?} since_shot {:.2} raise {:?} relax {:?} k {} t {:.2} w {:.2} reload_w {:.2} fire_w {:.2} fade {:.2} whip_w {:.2} mover {:?}",
                    self.ctl.aiming, self.ctl.action, self.ctl.since_shot, self.ctl.raising136, relax165, self.relax_k151, self.relax_t151, self.relax_w151, self.a33.layer, self.a33.fire_w, self.a33.fade, self.melee.gw121_w, player.move_animation().map(|a| a.name.clone()));
            }
        }
        // gunfloor167 GUN167 (#294 USER s167 shot s167_gun_run.png: sprinting with the pistol held sideways in front of the chest):
        // GUN165 laid the group's 'run' clip (gml1_ps_jog = chest carry, barrel up-left) over the SPRINT body. Retail GML1.xtbl
        // (VERIFIED) has a 'sprint' state only in Default (gml1_bs_sprint), AK (+ shotgun / sniper / rpg chain), rl, sr, 1h -
        // not Pistol / SMG, whose sprint is the Default clip. Now on a sprint clip: the group's own sprint state as the upper
        // layer (phase-locked to the legs) where it exists, else the Default sprint arms with only the weapon hand (wrist, fingers,
        // prop) closed round the grip from the group's stand clip (GUESSED: retail holds the gun in a fist, no open hand).
        // STILWATER_GUN167=0 = old (GUN165 run layer on sprint).
        let sprint167 = gun167_on() && relax165.is_some_and(|(k, _)| k == 2) && player.move_animation().is_some_and(|a| a.name.to_ascii_lowercase().contains("sprint"));
        if self.relax_w151 > 0.0 && sprint167 {
            if let Some(a) = self.sprint167.as_ref() {
                let d = a.duration().max(0.05);
                let t = entities.move_phase165().unwrap_or(0.0).rem_euclid(1.0) * d;
                base = layer_upper33(rig, &base, a, t, &self.a33.mask, smooth01(self.relax_w151));
            } else if let Some(a) = self.relax151[0].as_ref() {
                let hand = self.ctl.inventory.current().map_or(Hand::Right, |s| s.visual.hand);
                let hm = hand_mask167(rig, hand);
                base = layer_local167(rig, &base, a, 0.0, &hm, smooth01(self.relax_w151));
            }
        } else if self.relax_w151 > 0.0 && let Some(a) = self.relax151[self.relax_k151].as_ref() {
            let d = a.duration().max(0.05);
            let t = if self.relax_k151 == 0 { self.relax_t151.rem_euclid(d) } else { self.relax_t151.clamp(0.0, 1.0) * d };
            base = layer_upper33(rig, &base, a, t, &self.a33.mask, smooth01(self.relax_w151));
        }
        // 2. reload layer
        let reloading = self.ctl.action == ActionState::Reload;
        let was = self.a33.layer;
        self.a33.layer = if reloading { (was + dt / 0.12).min(1.0) } else { (was - dt / 0.15).max(0.0) };
        if reloading && (was == 0.0 || self.a33.rclip.is_none()) {
            // picked once per reload: moving = RelMv (retail walk/run reload), standing = Rload
            self.a33.rclip = Some(if speed > 2.6 && self.clips.contains_key(&Clip::ReloadRun) {
                Clip::ReloadRun
            } else if speed > 0.3 && self.clips.contains_key(&Clip::ReloadMove) {
                Clip::ReloadMove
            } else {
                Clip::Reload
            });
        }
        if reloading {
            self.a33.rt = (self.ctl.action_time / self.ctl.reload_seconds.max(0.05)).clamp(0.0, 1.0);
        }
        let mut g = base;
        if self.a33.layer > 0.0 {
            if let Some(a) = self.a33.rclip.and_then(|c| self.clips.get(&c)) {
                let t = self.a33.rt * a.duration();
                g = layer_upper33(rig, &g, a, t, &self.a33.mask, smooth01(self.a33.layer));
            }
        } else if !reloading {
            self.a33.rclip = None;
        }
        // 2b. moving fire: the pistol-family groups have no walk/run fire action (only "stand fire"), so the
        // fire clip is layered on the upper body over the walk/jog ready legs (GUESSED; before: no recoil
        // motion at all while moving). STILWATER_FIRELAYER33=0 = off.
        let firing = !reloading && self.ctl.action == ActionState::Fire && speed > 0.3 && fire_layer33();
        self.a33.fire_w = if firing { (self.a33.fire_w + dt / 0.05).min(1.0) } else { (self.a33.fire_w - dt / 0.12).max(0.0) };
        if firing {
            self.a33.fire_t = self.ctl.action_time;
            // retail walk fire / run fire where the group has them (shotgun, rpg, sniper, sawedoff, spas12)
            self.a33.fire_clip = [if speed > 2.6 { Clip::FireRun } else { Clip::FireMove }, Clip::FireMove, Clip::Fire]
                .into_iter().find(|c| self.clips.contains_key(c)).unwrap_or(Clip::Fire);
        }
        if self.a33.fire_w > 0.0 && self.a33.layer == 0.0 {
            if let Some(a) = self.clips.get(&self.a33.fire_clip) {
                g = layer_upper33(rig, &g, a, self.a33.fire_t.min(a.duration()), &self.a33.mask, smooth01(self.a33.fire_w));
            }
        }
        // 2c. play121 GUNWHIP121: gun melee clip over the weapon pose (full body; blend in 0.08 s / out 0.15 s GUESSED).
        let whip = self.melee.gun121.as_ref().and(self.melee.active.as_ref()).and_then(|a| self.melee_book.anims.get(&a.clip).map(|c| (c, a.t)));
        self.melee.gw121_w = if whip.is_some() { (self.melee.gw121_w + dt / 0.08).min(1.0) } else { (self.melee.gw121_w - dt / 0.15).max(0.0) };
        if let Some((a, t)) = whip {
            let m = if let Some(d) = bone0_travel122(a, t.min(a.duration())) { // play122 #101: travel goes to the player, not the pose
                let mut l = a.sample_local_trs(rig, t.min(a.duration()));
                if let Some(b0) = l.first_mut() { b0.1.x -= d.x; b0.1.z -= d.z; }
                sr_anim::to_global(rig, &l.into_iter().map(|(q, p)| Mat4::from_rotation_translation(q, p)).collect::<Vec<_>>())
            } else {
                a.sample(rig, t.min(a.duration()))
            };
            if std::env::var("STILWATER_RM101_LOG").is_ok_and(|v| v == "1") && !m.is_empty() && !g.is_empty() { // play122 #101 diag
                let pick = |v: &Vec<Mat4>, i: usize| v.get(i).map(|x| x.w_axis.truncate()).unwrap_or_default();
                log::info!("play122 rm101 pose: model {:?} clip t {t:.2} whip root {:?} b1 {:?} b2 {:?} | base root {:?} b1 {:?} b2 {:?}", model.w_axis.truncate(), pick(&m, 0), pick(&m, 1), pick(&m, 2), pick(&g, 0), pick(&g, 1), pick(&g, 2));
            }
            if m.len() == g.len() {
                g = blend_global(&g, &m, smooth01(self.melee.gw121_w));
                self.melee.gw121_hold = m;
            }
        } else if self.melee.gw121_w > 0.0 && self.melee.gw121_hold.len() == g.len() {
            g = blend_global(&g, &self.melee.gw121_hold, smooth01(self.melee.gw121_w));
        } else {
            self.melee.gw121_hold.clear();
        }
        // wheel168 (#307): retail 'powerup' use clip over the upper body (GUESSED layer: the legs keep the current move)
        if let Some((a, t, w)) = self.inv168.anim().and_then(|(k, t, w)| self.anims.get(k).map(|a| (a, t, w))) {
            g = layer_upper33(rig, &g, a, t, &self.a33.mask, smooth01(w));
        }
        if let Some((k, t, w)) = self.inv168.fit178() && let Some(a) = self.anims.get(&k) { // ui178 DRUG178
            g = if speed > 0.4 { layer_upper33(rig, &g, a, t, &self.a33.mask, smooth01(w)) } else { blend_global(&g, &a.sample(rig, t), smooth01(w)) };
        }
        // 3. cross-fade on a base source change
        if up != self.a33.up && self.a33.last.len() == g.len() {
            self.a33.from = std::mem::take(&mut self.a33.last);
            self.a33.fade = 0.0;
        }
        // play136 DRAW136: the raise starts from the lowered pose itself (no extra cross-fade); when it ends (shot / clip end)
        // the next base fades in from its last frame.
        if raise136.is_some() && !self.raise_was136 { self.a33.fade = 1.0; self.a33.from.clear(); }
        if raise136.is_none() && self.raise_was136 && self.a33.last.len() == g.len() {
            self.a33.from = std::mem::take(&mut self.a33.last);
            self.a33.fade = 0.0;
        }
        self.raise_was136 = raise136.is_some();
        self.a33.up = up;
        if self.a33.fade < 1.0 && self.a33.from.len() == g.len() {
            self.a33.fade = (self.a33.fade + dt / 0.2).min(1.0);
            g = blend_global(&self.a33.from, &g, smooth01(self.a33.fade));
        }
        if up && aimfix126_on() && self.melee.gw121_w == 0.0 && let Some(aim) = self.a33.aim126 && let Some(body) = entities.player_body() {
            let hand = self.ctl.inventory.current().map_or(Hand::Right, |s| s.visual.hand);
            let muz = self.current_model().map(|(_, m)| *m);
            aimfix126(&body.ch, &mut g, model, hand, muz, aim);
        }
        let changed = up || self.a33.layer > 0.0 || self.a33.fade < 1.0 || self.a33.fire_w > 0.0 || self.melee.gw121_w > 0.0 || self.relax_w151 > 0.0 || self.inv168.anim().is_some() || self.inv168.fit178().is_some(); // play121 // play151 RELAX151 // wheel168
        if changed {
            entities.override_player_pose(&g, model);
        }
        let shown = if changed { model } else { entities.player_model() };
        self.a33.last = g.clone();
        self.pose_log33(dt, player, up, reloading);
        let Some(body) = entities.player_body() else { return };
        let hand = self.ctl.inventory.current().map_or(Hand::Right, |s| s.visual.hand);
        let g160 = gun160(&body.ch.rig, &g, up || self.a33.layer > 0.0 || self.a33.fire_w > 0.0 || self.melee.gw121_w > 0.0, hand, dt); // ext160 GUN160 (#294)
        if let Some(t) = hand_transform(&body.ch, g160.as_deref().unwrap_or(&g), shown, hand) { // ext160 GUN160
            let t = Mat4::from_translation(entities.grip158(hand == Hand::Left)) * t; // arm158: onto her drawn hand (zero for the male)
            let t = t * aimroll169(self.ctl.inventory.current().map(|s| s.state.weapon.name.to_ascii_lowercase()), up || self.a33.fire_w > 0.0, dt); // main169 AIMROLL169
            self.weapon_transform = Some(t);
            if let Some((_, m)) = self.current_model() {
                self.muzzle = Some(t.transform_point3(*m));
            }
            gun160_log(&body.ch.rig, entities, t, shown, &g, changed, dt); // ext160 GUN160 evidence (env only)
        }
    }

    /// anim33: STILWATER_ANIM33_LOG=1 logs the weapon pose source 4x per second.
    fn pose_log33(&mut self, dt: f32, player: &Player, up: bool, reloading: bool) {
        if !std::env::var("STILWATER_ANIM33_LOG").is_ok_and(|v| v == "1") { return; }
        let before = self.a33.log_t;
        self.a33.log_t += dt;
        if (self.a33.log_t * 4.0) as i64 == (before * 4.0) as i64 { return; }
        log::info!("anim33: t {:.2} speed {:.2} up {} reload {} layer {:.2} rclip {:?} rt {:.2} fade {:.2} play {:?} fire {:.2} {:?}",
            self.a33.log_t, player.horizontal_speed(), up, reloading, self.a33.layer, self.a33.rclip, self.a33.rt, self.a33.fade, self.play.as_ref().map(|p| p.clip), self.a33.fire_w, self.a33.fire_clip);
    }

    /// anim33: the combat ready-mode clip, ignoring a reload (that is layered on top).
    fn pick_clip_loco33(&self, player: &Player, speed: f32) -> Clip {
        if self.ctl.action != ActionState::Reload {
            return self.pick_clip(player, speed);
        }
        if speed < 0.3 {
            return Clip::Ready;
        }
        let v = player.velocity();
        let f = player.facing();
        let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        let (a, b) = (v.dot(fwd), v.dot(right));
        let jog = speed > 2.6;
        let c = if a.abs() >= b.abs() {
            match (a >= 0.0, jog) { (true, false) => Clip::WalkF, (true, true) => Clip::JogF, (false, false) => Clip::WalkB, (false, true) => Clip::JogB }
        } else {
            match (b >= 0.0, jog) { (true, false) => Clip::WalkR, (true, true) => Clip::JogR, (false, false) => Clip::WalkL, (false, true) => Clip::JogL }
        };
        if self.clips.contains_key(&c) { c } else { Clip::Ready }
    }

    /// anim33: advance the ready-mode clip player (old pose_body logic minus reload clips; walk/jog
    /// and direction changes keep the cycle phase instead of restarting the clip).
    fn ready_pose33(&mut self, clip: Clip, dt: f32, speed: f32, rig: &sr_anim::Rig) -> Option<Vec<Mat4>> {
        let action_time = self.ctl.action_time;
        let clips = &self.clips;
        let p = self.play.get_or_insert(Play { clip, t: 0.0, prev: None, blend: 1.0 });
        let refire = clip == Clip::Fire && action_time < dt * 1.5 && p.t > action_time;
        if p.clip != clip || refire {
            let prev = (p.clip != clip).then_some((p.clip, p.t));
            p.t = match prev {
                _ if clip == Clip::Fire => action_time,
                Some((pc, pt)) if pc.loops() && clip.loops() && pc != Clip::Ready && clip != Clip::Ready => {
                    match (clips.get(&pc), clips.get(&clip)) {
                        (Some(a), Some(b)) => pt / a.duration().max(1e-3) * b.duration(),
                        _ => 0.0,
                    }
                }
                _ => 0.0,
            };
            p.prev = prev;
            p.clip = clip;
            p.blend = if p.prev.is_some() { 0.0 } else { 1.0 };
        }
        let step = |c: Clip, t: &mut f32| {
            if let Some(a) = clips.get(&c) {
                let rate = if c.loops() && c != Clip::Ready {
                    let cs = a.root_motion_translation.length() / a.duration().max(1e-3);
                    if cs > 0.1 { (speed / cs).clamp(0.5, 2.0) } else { 1.0 }
                } else { 1.0 };
                *t += dt * rate;
                let d = a.duration().max(1e-3);
                *t = if c.loops() { t.rem_euclid(d) } else { t.min(d) };
            }
        };
        step(p.clip, &mut p.t);
        if let Some((pc, pt)) = &mut p.prev { step(*pc, pt); }
        p.blend = (p.blend + dt / 0.15).min(1.0);
        let cur = clips.get(&p.clip).map(|a| a.sample(rig, p.t))?;
        Some(match p.prev {
            Some((pc, pt)) if p.blend < 1.0 => match clips.get(&pc) {
                Some(a) => blend_global(&a.sample(rig, pt), &cur, p.blend),
                None => cur,
            },
            _ => { p.prev = None; cur }
        })
    }

    fn pose_body_old(&mut self, dt: f32, player: &Player, entities: &mut Entities) {
        if self.ctl.inventory.selected.is_none() {
            self.play = None;
            self.pose_melee(dt, player, entities); // melee16
            return;
        }
        let speed = player.horizontal_speed();
        let model = Mat4::from_rotation_translation(
            Quat::from_rotation_y(player.facing() + std::f32::consts::PI),
            player.position(),
        );
        let global: Vec<Mat4> = if self.ctl.ready() {
            let clip = self.pick_clip(player, speed);
            let Some(body) = entities.player_body() else {
                return;
            };
            let action_time = self.ctl.action_time;
            let p = self.play.get_or_insert(Play {
                clip,
                t: 0.0,
                prev: None,
                blend: 1.0,
            });
            // A new shot restarts the fire clip.
            let refire = clip == Clip::Fire && action_time < dt * 1.5 && p.t > action_time;
            if p.clip != clip || refire {
                p.prev = (p.clip != clip).then_some((p.clip, p.t));
                p.clip = clip;
                p.t = if matches!(clip, Clip::Fire | Clip::Reload | Clip::ReloadMove) {
                    action_time
                } else {
                    0.0
                };
                p.blend = if p.prev.is_some() { 0.0 } else { 1.0 };
            }
            let clips = &self.clips;
            let step = |c: Clip, t: &mut f32| {
                if let Some(a) = clips.get(&c) {
                    let rate = if c.loops() && c != Clip::Ready {
                        let cs = a.root_motion_translation.length() / a.duration().max(1e-3);
                        if cs > 0.1 {
                            (speed / cs).clamp(0.5, 2.0)
                        } else {
                            1.0
                        }
                    } else {
                        1.0
                    };
                    *t += dt * rate;
                    let d = a.duration().max(1e-3);
                    *t = if c.loops() { t.rem_euclid(d) } else { t.min(d) };
                }
            };
            step(p.clip, &mut p.t);
            if let Some((pc, pt)) = &mut p.prev {
                step(*pc, pt);
            }
            p.blend = (p.blend + dt / 0.15).min(1.0);
            let Some(cur) = clips.get(&p.clip).map(|a| a.sample(&body.ch.rig, p.t)) else {
                return;
            };
            let g = match p.prev {
                Some((pc, pt)) if p.blend < 1.0 => match clips.get(&pc) {
                    Some(a) => blend_global(&a.sample(&body.ch.rig, pt), &cur, p.blend),
                    None => cur,
                },
                _ => {
                    p.prev = None;
                    cur
                }
            };
            entities.override_player_pose(&g, model);
            g
        } else {
            self.play = None;
            match entities.player_global() {
                Some(g) => g.to_vec(),
                None => return,
            }
        };
        let Some(body) = entities.player_body() else {
            return;
        };
        let hand = self
            .ctl
            .inventory
            .current()
            .map_or(Hand::Right, |s| s.visual.hand);
        if let Some(t) = hand_transform(&body.ch, &global, entities.player_model(), hand) {
            let t = Mat4::from_translation(entities.grip158(hand == Hand::Left)) * t; // arm158: onto her drawn hand (zero for the male)
            self.weapon_transform = Some(t);
            if let Some((_, m)) = self.current_model() {
                self.muzzle = Some(t.transform_point3(*m));
            }
        }
    }

    fn pick_clip(&self, player: &Player, speed: f32) -> Clip {
        if self.ctl.action == ActionState::Reload {
            return if speed > 0.3 && self.clips.contains_key(&Clip::ReloadMove) {
                Clip::ReloadMove
            } else {
                Clip::Reload
            };
        }
        if speed < 0.3 {
            return if self.ctl.action == ActionState::Fire && self.clips.contains_key(&Clip::Fire) {
                Clip::Fire
            } else {
                Clip::Ready
            };
        }
        // Movement direction relative to the facing.
        let v = player.velocity();
        let f = player.facing();
        let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
        let right = Vec3::new(-fwd.z, 0.0, fwd.x);
        let (a, b) = (v.dot(fwd), v.dot(right));
        let jog = speed > 2.6;
        let c = if a.abs() >= b.abs() {
            match (a >= 0.0, jog) {
                (true, false) => Clip::WalkF,
                (true, true) => Clip::JogF,
                (false, false) => Clip::WalkB,
                (false, true) => Clip::JogB,
            }
        } else {
            match (b >= 0.0, jog) {
                (true, false) => Clip::WalkR,
                (true, true) => Clip::JogR,
                (false, false) => Clip::WalkL,
                (false, true) => Clip::JogL,
            }
        };
        if self.clips.contains_key(&c) {
            c
        } else {
            Clip::Ready
        }
    }

    /// A loaded weapon model by inventory slot, with its muzzle (mesh space).
    /// gang124 ALLY124: an ally NPC's bullet hits target `target` (a mission NPC with a damage receiver). Some(killed); None =
    /// no living receiver. No notoriety / stats for the player (not his kill).
    pub fn npc_shot124(&mut self, target: u64, damage: f32) -> Option<bool> {
        if crate::mission::actors::ally125_on() && NPC_INVULN125.with(|s| s.borrow().contains(&target)) { return Some(false); } // loot125 #129: retail invulnerable = except from the player
        let r = self.receivers.get_mut(&target)?;
        if r.health.is_dead() { return None; }
        r.health.damage(damage, DeathCause::Damage);
        Some(r.health.is_dead())
    }

    /// homie188: give NPC `target` hit points back (infinity = full, also from 0).
    pub(crate) fn npc_heal188(&mut self, target: u64, hp: f32) {
        if let Some(r) = self.receivers.get_mut(&target) { if hp.is_finite() { if !r.health.is_dead() { r.health.heal(hp); } } else { r.health.revive_full(); } }
    }

    /// loot125 (#133): the pickup the player stands on that walking over did not take (another weapon in its slot) -> index.
    fn pickup_here125(&self, me: Vec3) -> Option<usize> {
        if !crate::mission::actors::drop125_on() { return None; }
        self.pickups.iter().enumerate()
            .filter(|(_, p)| self.catalog.get(&p.weapon.to_ascii_lowercase()).and_then(|(w, _)| crate::arsenal::slot_of(w))
                .and_then(|i| self.ctl.inventory.slots[i].as_ref()).is_some_and(|s| !s.state.weapon.name.eq_ignore_ascii_case(&p.weapon))) // USER: only a different weapon in that slot asks
            .filter(|(_, p)| p.age > 0.5 && (p.pos - me).length() < crate::arsenal::PICKUP_RADIUS * 1.5 && (p.pos.y - me.y).abs() < 1.5)
            .min_by(|a, b| (a.1.pos - me).length().total_cmp(&(b.1.pos - me).length()))
            .map(|(k, _)| k)
    }
    /// loot125 (#133): retail US_Strings HUD_PICK_UP_MESSAGE "Press %s to pick up %s." (VERIFIED) with the US_Strings weapon name.
    pub fn pickup_prompt125(&self, me: Vec3) -> Option<String> {
        let p = &self.pickups[self.pickup_here125(me)?];
        Some(format!("Press {{Interact}} to pick up {}.", weapon_display125(&p.weapon)))
    }
    /// loot125 (#133): action key on a pickup: take it, replacing the weapon in its slot. true = taken.
    pub fn pickup_take125(&mut self, me: Vec3) -> bool {
        let Some(k) = self.pickup_here125(me) else { return false };
        let p = self.pickups[k].clone();
        if self.give_weapon(&p.weapon, p.ammo, true).is_some() {
            if let Some(i) = self.ctl.inventory.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.state.weapon.name.eq_ignore_ascii_case(&p.weapon))) { self.ctl.inventory.selected = Some(i); }
            self.refresh_clips();
            log::info!("loot125: action key picked up {} ({} rounds)", p.weapon, p.ammo);
            if picksnd126_on() { crate::sfx::play("SYS_PICKUP_WEP", Some(p.pos), 1.0); } // aim126 PICKSND126
            self.pickups.remove(k);
            return true;
        }
        false
    }

    /// loot125 (#133 DROP125): a killed NPC leaves `weapon` (weapons.xtbl name) at `pos` with weapons.xtbl pickup_info
    /// min..max ammo (VERIFIED fields); walk over it to take it (after_step). false = not a carryable weapon.
    pub fn drop_weapon125(&mut self, weapon: &str, pos: Vec3, seed: u64) -> bool {
        let key = weapon.trim().trim_matches('"').trim().to_ascii_lowercase();
        if !self.catalog.contains_key(&key) {
            log::info!("loot125: {key} is not a carryable weapon -> no drop");
            return false;
        }
        let (lo, hi) = self.ctl.extras.get(&key).map_or((0, 0), |e| e.pickup_ammo);
        let r = ((seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ self.kills as u64) >> 40 & 0xffff) as f32 / 65536.0;
        let ammo = (lo + ((hi.saturating_sub(lo) + 1) as f32 * r) as u32).max(1);
        self.pickups.push(Pickup { weapon: key.clone(), ammo, pos, age: 0.0 });
        log::info!("loot125: dropped {key} ({ammo} rounds, pickup_info {lo}-{hi}) at ({:.1},{:.1},{:.1}), {} on the ground", pos.x, pos.y, pos.z, self.pickups.len());
        true
    }

    pub(crate) fn item_model176(&self, key: &str) -> Option<&GpuModel> { self.models.get(key).map(|m| &m.0) } // gang176
    /// mis178 NPCGUN178: weapon models by name (mission gunmen hold their own gun).
    pub(crate) fn models178(&self) -> &HashMap<String, (GpuModel, Vec3)> { &self.models }
    /// mis178 NPCGUN178: a weighted firearm of the character's rank (the table the street weapon drops use).
    pub(crate) fn firearm178(&self, preset: &str, roll: f32) -> Option<String> {
        crate::arsenal::pick_weighted(&self.peds_stats.get(&preset_key(preset))?.firearms, roll).map(str::to_owned)
    }
    /// mis178 NPCGUN178: an NPC launches a rocket (same projectile, explosion and damage tables as the player's).
    pub(crate) fn npc_rocket178(&mut self, weapon: &str, from: Vec3, to: Vec3) -> bool {
        let Some((w, _)) = self.catalog.get(weapon) else { return false };
        let extra = self.ctl.extras.get(weapon).cloned().unwrap_or_default();
        self.ctl.projectiles.push(Projectile::launch(w, &extra, from, to - from));
        true
    }

    pub fn weapon_model(&self, slot: usize) -> Option<(&GpuModel, Vec3)> {
        // play2: models are by weapon name; `slot` indexes START_WEAPONS.
        let name = MODEL_WEAPONS.get(slot)?.0; // melee16
        self.models.get(name).map(|(m, muzzle)| (m, *muzzle))
    }

    /// phone188: the phone in the right hand and the answer / talk / hang-up clips on the upper body (after every other pose).
    pub(crate) fn phone188_pose(&mut self, dt: f32, player: &Player, entities: &mut Entities) {
        if !crate::phone188::on() { return; }
        let free = player.active && player.grounded() && !player.in_vehicle() && !self.ctl.move_ready33() && self.ctl.action != ActionState::Reload
            && self.melee.active.is_none() && !self.inv168.busy() && self.inv168.fit178().is_none() && !crate::pers159::emoting188();
        let clip = crate::phone188::talk_clip(player.horizontal_speed(), player.crouched());
        let anims = &self.anims;
        let layers = self.phone188.step(dt.clamp(0.0, 0.1), crate::phone188::talking(), free, clip, entities.move_phase165(), |c| anims.get(c).map(|a| a.duration()));
        if layers.is_empty() { return; }
        let out = {
            let (Some(body), Some(g)) = (entities.player_body(), entities.player_global()) else { return };
            let rig = &body.ch.rig;
            if g.len() != rig.bones.len() { return; }
            if self.a33.mask.len() != rig.bones.len() { self.a33.mask = upper_mask33(rig); }
            let mut g = g.to_vec();
            for l in &layers { if let Some(a) = self.anims.get(l.clip) { g = layer_upper33(rig, &g, a, l.t, &self.a33.mask, l.w); } }
            g
        };
        let model = entities.player_model();
        entities.override_player_pose(&out, model);
        self.hide_weapon162(); // GUESSED: the gun is put away during the call
        if self.phone188.prop() && let Some(body) = entities.player_body() && let Some(t) = hand_transform(&body.ch, &out, model, Hand::Right) {
            self.prop178 = Some((crate::phone188::PROP.0.to_owned(), Mat4::from_translation(entities.grip158(false)) * t));
        }
    }

    /// bowl162: no weapon drawn in the hand while bowling (the ball is held there).
    pub(crate) fn hide_weapon162(&mut self) {
        self.weapon_transform = None;
        self.muzzle = None;
    }

    /// play2: the held weapon's model.
    /// c54: re-attach the held weapon (and muzzle) to the hand of the pose that is drawn now -
    /// call after another system overrides the player pose (grab36 human shield): the weapon
    /// transform from `update` belongs to the SR1 aim pose that was replaced.
    pub(crate) fn rehand54(&mut self, entities: &crate::entities::Entities) {
        if self.weapon_transform.is_none() { return; }
        let (Some(body), Some(g)) = (entities.player_body(), entities.player_global()) else { return };
        let hand = self.ctl.inventory.current().map_or(Hand::Right, |s| s.visual.hand);
        if let Some(t) = hand_transform(&body.ch, g, entities.player_model(), hand) {
            let t = Mat4::from_translation(entities.grip158(hand == Hand::Left)) * t; // arm158: onto her drawn hand (zero for the male)
            self.weapon_transform = Some(t);
            if let Some((_, m)) = self.current_model() {
                self.muzzle = Some(t.transform_point3(*m));
            }
        }
    }

    /// gun165 (#294) evidence, STILWATER_GUN165_LOG=1 only (every 0.5 s): the weapon vs the FINAL drawn pose (after every
    /// pose override of the frame): tag bone, tag offset, weapon origin in the drawn R-Hand frame, re-attach delta.
    pub(crate) fn gun165_diag(&self, entities: &crate::entities::Entities, dt: f32) {
        static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*LOG.get_or_init(|| std::env::var("STILWATER_GUN165_LOG").is_ok_and(|v| v.trim() == "1")) { return; }
        thread_local! { static T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
        if !T.with(|c| { let n = c.get() + dt; if n >= 0.5 { c.set(0.0); true } else { c.set(n); false } }) { return; }
        let (Some(t), Some(body), Some(g)) = (self.weapon_transform, entities.player_body(), entities.player_global()) else { return };
        let rig = &body.ch.rig;
        let hand = self.ctl.inventory.current().map_or(Hand::Right, |s| s.visual.hand);
        let names: &[&str] = if hand == Hand::Left { &LEFT_HAND } else { &RIGHT_HAND };
        let tag = rig.tags.iter().find(|x| names.iter().any(|n| x.name.eq_ignore_ascii_case(n)));
        let model = entities.player_model();
        let mir = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let again = hand_transform(&body.ch, g, model, hand);
        let w = t.w_axis.truncate();
        let rh = rig.find(if hand == Hand::Left { "L-Hand" } else { "R-Hand" });
        let hw = rh.and_then(|i| g.get(i)).map(|m| model * mir * *m * mir);
        let local = hw.map(|h| h.inverse().transform_point3(w));
        let (mn, mx) = self.current_model().map_or((Vec3::ZERO, Vec3::ZERO), |(m, _)| (m.min, m.max));
        let wname = self.ctl.inventory.current().map(|s| s.state.weapon.name.clone()).unwrap_or_default();
        // gun165: finger joints in the same hand frame (is the weapon origin = weapon_handle inside the fist?)
        let p = if hand == Hand::Left { "L-" } else { "R-" };
        let fj: Vec<String> = ["Finger1", "Finger11", "Finger2", "Finger21", "Thumb1", "Thumb11"].iter().filter_map(|n| {
            let i = rig.find(&format!("{p}{n}"))?;
            let f = (model * mir * *g.get(i)? * mir).w_axis.truncate();
            hw.map(|h| format!("{n} {:.3?}", h.inverse().transform_point3(f)))
        }).collect();
        log::info!("gun165 fingers: {}", fj.join(" | "));
        log::info!("gun165: weapon {wname} tag {:?} bone {:?} tag t {:.3?} | weapon {w:.2} drawn-hand {:.2?} dist {:.3?} | weapon in hand frame {:.3?} | reattach delta {:.3?} | mesh min {mn:.3} max {mx:.3}",
            tag.map(|x| x.name.clone()), tag.and_then(|x| rig.bones.get(x.bone)).map(|b| b.name.clone()), tag.map(|x| x.translation),
            hw.map(|h| h.w_axis.truncate()), hw.map(|h| h.w_axis.truncate().distance(w)), local,
            again.map(|a| a.w_axis.truncate().distance(w)));
    }

    fn current_model(&self) -> Option<&(GpuModel, Vec3)> {
        if let Some(n) = &self.preview143 { return self.models.get(n); } // cam143: store preview
        let s = self.ctl.inventory.current()?;
        self.models.get(&s.state.weapon.name.to_ascii_lowercase())
    }

    /// The held weapon to draw.
    pub fn instances(&self) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        if let (Some(t), Some((m, _))) = (self.weapon_transform, self.current_model()) {
            out.push(EntityInstance {
                model: m,
                transform: t,
                palette: None,
                paint: if crate::cutscene::cine121::gunlit121_on() { sr_render::charlit_paint120() } else { [1.0; 3] }, // cine121 #73 GUNLIT121
            });
        }
        if let Some((k, t)) = &self.prop178 && let Some((m, _)) = self.models.get(k) { // ui178 DRUG178
            out.push(EntityInstance { model: m, transform: *t, palette: None, paint: sr_render::charlit_paint120() });
        }
        // play2: projectiles in flight and weapons lying on the ground.
        for p in &self.ctl.projectiles {
            if let Some((m, _)) = self.models.get(&format!("proj:{}", p.model.to_ascii_lowercase())) {
                let dir = p.vel.normalize_or(Vec3::NEG_Z);
                let rot = Quat::from_rotation_arc(BARREL_AXIS, dir) * Quat::from_rotation_x(if p.gravity > 0.0 { p.spin * 2.0 } else { 0.0 });
                out.push(EntityInstance { model: m, transform: Mat4::from_rotation_translation(rot, p.pos), palette: None, paint: [1.0; 3] });
            }
        }
        for k in &self.pickups {
            if let Some((m, _)) = self.models.get(&k.weapon) {
                let rot = Quat::from_rotation_y(k.age * 1.5) * Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
                // loot125 #133: a dropped gun lies still on its side (barrel BARREL_AXIS = +Z kept level; old = spinning upright,
                // barrel pointing up). Yaw from the drop spot. GUESSED: retail lie pose / no spin.
                let (rot, lift) = if crate::mission::actors::drop125_on() {
                    (Quat::from_rotation_y((k.pos.x * 12.9898 + k.pos.z * 78.233).sin() * 3.1) * Quat::from_rotation_z(std::f32::consts::FRAC_PI_2), 0.04)
                } else { (rot, 0.15) };
                out.push(EntityInstance { model: m, transform: Mat4::from_rotation_translation(rot, k.pos + Vec3::Y * lift), palette: None, paint: pickup_paint145(k.age) });
            }
        }
        if let Some((m, _)) = self.models.get("item:race_barrel") { for b in crate::race176::barrels() { out.push(EntityInstance { model: m, transform: Mat4::from_translation(b + crate::race176::barrel_lift()), palette: None, paint: [1.0; 3] }); } } // act176: SR1 race gates
        out
    }

    /// What the HUD shows.
    pub fn hud(&self) -> GameHud {
        let n = &self.ctl.notoriety;
        crate::camera_follow::ARMED132.store(self.ctl.inventory.current().is_some_and(|s| !s.state.weapon.is_melee()), std::sync::atomic::Ordering::Relaxed); // coord132 ARMCAM132
        GameHud {
            health: self.ctl.health.health.fraction(),
            cash: self.ctl.wallet.cash,
            police: n.get_level(Faction::Police),
            gang: [Faction::LosCarnales, Faction::ViceKings, Faction::Rollers]
                .iter()
                .map(|f| n.get_level(*f))
                .max()
                .unwrap_or(0),
            police_fill: notoriety_fill33(n.get_points(Faction::Police)), // police33
            gang_fill: notoriety_fill33([Faction::LosCarnales, Faction::ViceKings, Faction::Rollers].iter().map(|f| n.get_points(*f)).fold(0.0, f32::max)), // police33
            // hud142 GANGICON142: the gang with the highest level (then points) (2 gangs at once: highest wins, GUESSED; tie -> first)
            gang_kind142: gang_kind142(n),
            weapon: self.ctl.inventory.current().map(|s| {
                (
                    s.state.weapon.name.clone(),
                    s.state.magazine,
                    s.state.reserve,
                    s.state.reload == ReloadState::Reloading,
                )
            }),
            weapon_firearm125: self.ctl.inventory.current().is_some_and(|s| !s.state.weapon.is_melee()), // loot125 #132
            thrown178: self.ctl.inventory.current().is_some_and(|s| matches!(s.state.weapon.ammo_type, sr_gameplay::weapon::AmmoType::Thrown)), // ui178
            aiming: self.ctl.aiming,
            on_target: self.on_target,
            slots: if self.slot_flash > 0.0 { self.slot_strip() } else { Vec::new() }, // play2
            shop: None,
            // hud17: retail radial; fades out over the last 0.4 s of slot_flash.
            wsel: if self.wheel.open || self.slot_flash > 0.0 || wsel_forced() { self.wheel_slots() } else { Vec::new() }, // wheel20
            wsel_open: if self.wheel.open || wsel_forced() { 1.0 } else { (self.slot_flash / 0.4).clamp(0.0, 1.0) },
            witems: if self.wheel.open || wsel_forced() { self.item_slots() } else { Vec::new() }, // hud32
            timers178: if crate::item168::timer178_on() { self.inv168.timers178() } else { Default::default() }, // ui178
            drug168: if crate::item168::on() && (self.wheel.open || wsel_forced()) { Some(self.inv168.hud(crate::input_device::using_pad())) } else { None }, // wheel168
        }
    }
}

/// aim134 #55/#156: retail SR1 cvar aim_reticle_elevation = 0.0605432 rad (VERIFIED: value @0x827ACCBC / literal 0x82089B30).
/// Retail aim target 0x824740A8 / aim dir 0x82475610 pitch the camera matrix UP by it (0x8262FB88 about the camera right axis, skipped only
/// in first-person mode 12) and cast from the camera; the HUD reticle 0x822DF388 is drawn at the screen projection (0x82632178) of that
/// ray -> reticle 3.47 deg above the screen centre, shots go through it. STILWATER_AIM134=0 = old (centre).
pub const AIM134_ELEVATION: f32 = 0.060_543_235;
fn aim134_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AIM134").map_or(true, |v| v.trim() != "0"))
}
/// aim134: reticle height above the screen centre as a fraction of the half screen height (0 = centre); read by hud.rs.
static RETICLE_UP134: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
pub fn reticle_up134() -> f32 { f32::from_bits(RETICLE_UP134.load(std::sync::atomic::Ordering::Relaxed)) }
/// aim134: camera forward pitched up by the retail elevation while the retail SR1 on-foot camera is active.
fn aim134_fwd(fwd: Vec3, fov_y_deg: f32, on_foot: bool) -> Vec3 {
    let active = aim134_on() && on_foot && crate::camera_follow::RETICLE134.load(std::sync::atomic::Ordering::Relaxed);
    let up_frac = if active { AIM134_ELEVATION.tan() / (fov_y_deg.to_radians() * 0.5).tan().max(1e-3) } else { 0.0 };
    RETICLE_UP134.store(up_frac.to_bits(), std::sync::atomic::Ordering::Relaxed);
    if !active { return fwd; }
    let up = (Vec3::Y - fwd * fwd.y).normalize_or_zero(); /* camera up without roll */
    if up == Vec3::ZERO { return fwd; }
    (fwd * AIM134_ELEVATION.cos() + up * AIM134_ELEVATION.sin()).normalize()
}

/// wheel20: hold-Q weapon radial state.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeaponWheel {
    /// Q held this frame (set by the app, on foot only).
    pub held: bool,
    pub open: bool,
    held_t: f32,
    /// Accumulated mouse delta (pixels, screen: +x right, +y down).
    dir: glam::Vec2,
    highlight: Option<usize>,
    /// hud32: inner-ring item under the cursor.
    item_hl: Option<usize>,
    /// Slot equipped before the last switch (tap-Q swap target).
    prev: Option<usize>,
    sim_t: f32,
}

/// wheel20: hold time before the radial opens (shorter = tap).
const WHEEL_OPEN_S: f32 = 0.18;
/// wheel20: mouse pixels to move before a slot highlights / clamp length.
const WHEEL_DEAD: f32 = 30.0;
const WHEEL_DIR_MAX: f32 = 90.0;
/// hud32: mouse push shorter than this (and past WHEEL_DEAD) picks the inner item ring.
const WHEEL_ITEM_MAX: f32 = 58.0;

/// hud32: one item stack of the player's item inventory.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemStack {
    /// drugs.xtbl `Name`.
    pub name: String,
    /// Shown name (upper case).
    pub label: String,
    /// drugs.xtbl `Bitmap`.
    pub bitmap: String,
    /// food / drink / booze / weed.
    pub group: String,
    pub health: f32,
    pub count: u32,
}
/// wheel20: tap Q = swap to the previous weapon (off: retail tap action unknown).
const WHEEL_TAP_SWAP: bool = false;

impl WeaponWheel {
    /// True while Q holds the radial (camera must not turn).
    pub fn grabs_mouse(&self) -> bool {
        self.held
    }
    /// Raw mouse motion while Q is held.
    pub fn mouse(&mut self, dx: f32, dy: f32) {
        if self.held {
            self.dir += glam::Vec2::new(dx, dy);
        }
    }

    /// hud32: pad stick steers the radial absolutely (half deflection = inner item ring, full = weapon).
    /// A stick springing back to the centre (shorter than the last push) keeps the pick.
    pub fn stick(&mut self, x: f32, y: f32) {
        if self.held {
            let v = glam::Vec2::new(x, y) * WHEEL_DIR_MAX;
            if v.length() + 4.0 >= self.dir.length() {
                self.dir = v;
            }
        }
    }
}

fn wheel_sim() -> Option<(f32, Option<f32>, f32)> {
    static F: std::sync::OnceLock<Option<(f32, Option<f32>, f32)>> = std::sync::OnceLock::new();
    *F.get_or_init(|| {
        let v = std::env::var("STILWATER_WHEEL_SIM").ok()?;
        let p: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
        Some((*p.first()?, p.get(1).copied(), p.get(2).copied().unwrap_or(f32::MAX)))
    })
}

/// hud17: STILWATER_HUD_WSEL=1 keeps the weapon radial open (screenshots).
fn wsel_forced() -> bool {
    static F: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *F.get_or_init(|| std::env::var("STILWATER_HUD_WSEL").as_deref() == Ok("1"))
}

/// character.xtbl key of a preset name (`"<name>#<variant>"` -> name).
fn preset_key(preset: &str) -> String {
    // fix168b NOTOR168 (#264, default ON, STILWATER_NOTOR168=0 = c167_1): seeded looks (`name@seed`: every ambient ped of the
    // people12 crowd + SEED139 mission gangsters) missed the character table -> default 'Civilian - Normal' stats with NO
    // faction -> killing / shooting a Vice King counted as a police 'civilian kill' (USER log 19:48 vk01: 4 VK thugs ->
    // police 18/36/49/67 pts). Retail notoriety.xtbl: gang kill / gang shooting give police 0 (VERIFIED table).
    let base = if notor168_on() { preset.split(['#', '@']).next() } else { preset.split('#').next() };
    base.unwrap_or("").trim().to_ascii_lowercase()
}
/// fix168b NOTOR168 switch (see preset_key).
pub fn notor168_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NOTOR168").map_or(true, |v| v.trim() != "0"))
}
#[cfg(test)]
mod notor168_tests {
    #[test]
    fn notor168_preset_key_strips_seed() {
        assert_eq!(super::preset_key("VK_X_M_Thug1-01@1557918183"), "vk_x_m_thug1-01");
        assert_eq!(super::preset_key("PD_W_F_HO-01#Black Ho@77"), "pd_w_f_ho-01");
        assert_eq!(super::preset_key("VK_B_M_Pimp"), "vk_b_m_pimp");
        let (f, ev) = super::notoriety_event(Some(sr_gameplay::Faction::ViceKings), true);
        assert_eq!((f, ev), (sr_gameplay::Faction::ViceKings, sr_gameplay::NotorietyEvent::GangKill));
    }
}

/// Deterministic cash drop in `min..=max`.
fn cash_drop((lo, hi): (i64, i64), seed: u64) -> i64 {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5bd1_e995;
    x ^= x >> 29;
    lo + (x % ((hi - lo).max(0) as u64 + 1)) as i64
}

/// Blend two sets of model-space bone matrices (decomposed TRS).
/// melee18: melee pose blend times (s): in, out, chained move cross-fade;
/// turn-to-target time constant; ground grace before an attack is cancelled.
const MELEE_BLEND_IN: f32 = 0.08;
const MELEE_BLEND_OUT: f32 = 0.2;
const MELEE_CHAIN_BLEND: f32 = 0.1;
const MELEE_TURN_TAU: f32 = 0.05;
const MELEE_AIR_GRACE: f32 = 0.25;

/// melee18: centre distance (m) at which an attack's step-in stops at a body.
const MELEE_STOP_DIST: f32 = 0.85;

/// melee18: world-space horizontal velocity of `clip`'s root motion between
/// `t - dt` and `t` for a body facing `facing` (0 = -Z; the rig faces +Z and
/// is drawn turned by facing + PI). Retail attacks are anim-driven: standing
/// punches step in a little, running punches carry their run-in.
/// play122 #101 WHIPRM122: gml1_ps_rd_whipm (pistol/SMG/tec9 moving gun melee) has NO motion track and a zero header
/// root motion; its travel (2.27 m forward) is baked into bone 0's track (VERIFIED job 13702 'play122 rm101' log). The
/// engine drew that travel (model walked off) while the player stood still (root motion 0 + melee lock) -> the USER's
/// "character takes a few steps forward on his own, camera does not follow". ON: such clips' bone-0 horizontal travel is
/// the root motion (moves the player + camera) and is stripped from the drawn pose. STILWATER_WHIPRM122=0 = old.
pub(crate) fn whiprm122_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_WHIPRM122").map_or(true, |v| v.trim() != "0"))
}

/// play122: horizontal bone-0 travel from t=0 to `t` when the clip carries its root motion in bone 0 (see whiprm122_on).
pub(crate) fn bone0_travel122(clip: &sr_anim::Anim, t: f32) -> Option<Vec3> {
    if !whiprm122_on() || clip.motion.as_ref().is_some_and(|m| m.pos_times.len() >= 2) || clip.root_motion_translation.length() > 1e-3 {
        return None;
    }
    let tr = clip.tracks.first()?.as_ref()?;
    let end = clip.duration().max(1e-3);
    let p0 = tr.position_at(0.0)?;
    let p1 = tr.position_at(end * sr_anim::TICKS_PER_SECOND)?;
    if Vec3::new(p1.x - p0.x, 0.0, p1.z - p0.z).length() < 0.2 {
        return None; // in place (sway only)
    }
    let pt = tr.position_at(t.clamp(0.0, end) * sr_anim::TICKS_PER_SECOND)?;
    Some(Vec3::new(pt.x - p0.x, 0.0, pt.z - p0.z))
}

fn root_motion_velocity(clip: &sr_anim::Anim, t: f32, dt: f32, facing: f32) -> Vec3 {
    let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
    if dt <= 1e-5 {
        return Vec3::ZERO;
    }
    let end = clip.duration().max(1e-3);
    let at = |t: f32| -> Vec3 {
        let t = t.clamp(0.0, end);
        if let Some(d) = bone0_travel122(clip, t) { return d; } // play122 #101
        clip.motion
            .as_ref()
            .filter(|m| m.pos_times.len() >= 2) // a 1-key track carries no travel: use the header total
            .and_then(|m| m.position_at(t * sr_anim::TICKS_PER_SECOND))
            .unwrap_or_else(|| clip.root_motion_translation * (t / end))
    };
    let t1 = t.clamp(0.0, end);
    let t0 = (t - dt).clamp(0.0, end);
    let d = at(t1) - at(t0);
    let w = Quat::from_rotation_y(facing + std::f32::consts::PI) * Vec3::new(d.x, 0.0, d.z);
    let v = w / dt;
    if v.is_finite() && v.length() < 12.0 { v } else { Vec3::ZERO }
}

/// melee18: smoothstep weight.
fn smooth01(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// anim33: QA route reload33 requests (qa_live.rs): reload (magazine forced to 1) / one shot.
pub static QA_RELOAD33: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub static QA_FIRE33: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// play137 #185 QA (qa_live ROUTE=wheelcar138 + STILWATER_QA_SEL137=<n>): one number-key weapon select (n + 1 stored, 0 = none).
pub static QA_SEL137: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
/// sr1mis75 TURRET75: the player rides a mission car as passenger / gunner while the script drives it (retail
/// turret_start + character_add_vehicle #PLAYER# seat >= 1: lc09, lc10, wr08 ...). Set every frame by mission/vehicles33.rs.
pub static PASSENGER75: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// sr1mis75: STILWATER_TURRET75=1 lets the passenger aim + fire his gun out of the car (=0 old: no shots in a car).
pub fn turret75_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    crate::mission::mover185::gunner() || crate::traffick178::active() || *ON.get_or_init(|| std::env::var("STILWATER_TURRET75").is_ok_and(|v| v.trim() == "1")) // act178: Drug Trafficking = turret mode
}

/// anim33: a reload is playing (set by Combat::update, read by player.rs).
static RELOADING33: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// anim33: no sprint while reloading: GML1 has reload / walk reload / run reload but no sprint reload
/// (Codex cx5_s33_reload_move; GUESSED that retail drops to run rather than cancelling the reload).
/// STILWATER_RELOAD33_SPRINT=1 keeps sprinting with the reload layered on the sprint.
/// play151 RELAX151 (#276): GML1 weapon-group states for the lowered gun (Pistol: gml1_ps_sd / gml1_ps_walk / gml1_ps_jog,
/// VERIFIED GML1.xtbl). Before, a held but lowered gun used the unarmed Default clips (open hand, gun beside it).
const RELAX_IDS151: [&str; 3] = ["stand", "walk", "run"];
/// STILWATER_RELAX151=0 = old (unarmed clips under a held gun).
pub(crate) fn relax151_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RELAX151").map_or(true, |v| v.trim() != "0"))
}
/// play151 RELAX151: the mover's plain stand / walk / run clip -> (0 stand / 1 walk / 2 run, normalized phase); anything else
/// (jump, climb, swim, crouch, turns, stops, vehicle) keeps the unlayered pose (GUESSED: retail has no ps clip for those).
/// gun165 GUN165 (#294 USER s160: male pistol not in the hand standing / walking; #276). Cause: RELAX151 (the weapon group's
/// lowered upper body, whose hand pose closes round the grip at the R-HandProp / weapon_handle spot) only ran for the three
/// plain mover clips gml1_bs_sd / bs_walk / bs_run; every other on-foot clip (idle variants after standing a while, stand<->walk
/// starts / stops, turns, jog / sprint, skids) showed the UNARMED open hand with the gun hanging off the fingertips. Now any
/// grounded on-foot locomotion clip gets the lowered layer: idle-ish -> stand (0), walk -> walk (1), run / jog / sprint / skid
/// -> run (2). Plain looping cycles keep the leg phase, the rest use the layer's own clock. Excluded: swim / climb / ground /
/// jump / land / vehicle / reactions / crouch (their own poses). Kind mapping GUESSED from the clip names. STILWATER_GUN165=0 = old.
pub(crate) fn gun165_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUN165").map_or(true, |v| v.trim() != "0"))
}
/// gunfloor167 GUN167 (#294): STILWATER_GUN167=0 = old (see pose_body33).
pub(crate) fn gun167_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_GUN167").map_or(true, |v| v.trim() != "0"))
}
/// gunfloor167: `anim`'s LOCAL rotations / offsets on the masked bones (weight w), every other bone keeps the base local
/// (unlike layer_upper33 no model-space layer root: the hand keeps following the swinging forearm).
fn layer_local167(rig: &sr_anim::Rig, base: &[Mat4], anim: &Anim, t: f32, mask: &[bool], w: f32) -> Vec<Mat4> {
    let loc = anim.sample_local_trs(rig, t);
    let mut out: Vec<Mat4> = Vec::with_capacity(base.len());
    for i in 0..base.len() {
        let p = rig.bones.get(i).and_then(|b| b.parent).filter(|&p| p < i);
        let bl = match p { Some(p) => base[p].inverse() * base[i], None => base[i] };
        let tracked = anim.tracks.get(i).is_some_and(|t| t.is_some());
        let local = if mask.get(i).copied().unwrap_or(false) && tracked && i < loc.len() {
            let (s, br, bt) = bl.to_scale_rotation_translation();
            let (cr, ct) = loc[i];
            Mat4::from_scale_rotation_translation(s, br.slerp(cr, w), bt.lerp(ct, w))
        } else { bl };
        out.push(match p { Some(p) => out[p] * local, None => local });
    }
    out
}
/// gunfloor167: the weapon hand's subtree (hand, fingers, thumb, prop) as a layer mask.
fn hand_mask167(rig: &sr_anim::Rig, hand: Hand) -> Vec<bool> {
    let root = rig.find(if hand == Hand::Left { "L-Hand" } else { "R-Hand" });
    (0..rig.bones.len()).map(|i| {
        let mut k = Some(i);
        for _ in 0..64 { match k { Some(j) if Some(j) == root => return true, Some(j) => k = rig.bones.get(j).and_then(|b| b.parent), None => break } }
        false
    }).collect()
}
fn relax_kind165(player: &Player) -> Option<(usize, Option<f32>)> {
    if player.in_vehicle() || !player.grounded() { return None; }
    let a = player.move_animation()?;
    let n = a.name.to_ascii_lowercase();
    let n = n.strip_suffix(".anim_xbox2").or_else(|| n.strip_suffix(".animx")).unwrap_or(n.as_str()).to_string();
    let stem = n.split_once('_').map_or(n.as_str(), |(_, b)| b);
    if !stem.starts_with("bs_") { return None; } // the unarmed Default set only (weapon-group clips hold the gun already)
    const SKIP: [&str; 14] = ["swim", "climb", "gr_", "to_gr", "jm_", "jump", "land", "dr_", "pa_", "flinch", "hit", "death", "ladder", "fall"];
    if SKIP.iter().any(|k| stem.contains(k)) || stem.contains("_cr") || stem.contains("_ch") { return None; }
    let k = if stem.contains("run") || stem.contains("jog") || stem.contains("sprint") || stem.contains("skid") { 2 } else if stem.contains("walk") { 1 } else { 0 };
    let plain = matches!(stem, "bs_walk" | "bs_run");
    Some((k, plain.then(|| if a.duration > 0.0 { (a.time / a.duration).rem_euclid(1.0) } else { 0.0 })))
}
/// gun165: STILWATER_GUN165_LOG=1 - mover clip vs lowered-gun layer (every 0.5 s, and on every clip change).
fn gun165_clip_log(player: &Player, k: Option<(usize, Option<f32>)>, w: f32, dt: f32) {
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*LOG.get_or_init(|| std::env::var("STILWATER_GUN165_LOG").is_ok_and(|v| v.trim() == "1")) { return; }
    thread_local! { static T: std::cell::RefCell<(f32, String)> = const { std::cell::RefCell::new((0.0, String::new())) }; }
    let name = player.move_animation().map(|a| a.name.clone()).unwrap_or_else(|| "-".into());
    let due = T.with(|t| { let mut t = t.borrow_mut(); t.0 += dt; let c = t.1 != name; if t.0 >= 0.5 || c { t.0 = 0.0; t.1 = name.clone(); true } else { false } });
    if due { log::info!("gun165 clip: mover {name} relax {k:?} w {w:.2} speed {:.2} grounded {}", player.horizontal_speed(), player.grounded()); }
}
fn relax_kind151(player: &Player) -> Option<(usize, f32)> {
    let a = player.move_animation()?;
    let n = a.name.to_ascii_lowercase();
    let stem = n.split_once('_').map_or(n.as_str(), |(_, b)| b);
    let k = match stem { "bs_sd" => 0, "bs_walk" => 1, "bs_run" => 2, _ => return None };
    Some((k, if a.duration > 0.0 { (a.time / a.duration).rem_euclid(1.0) } else { 0.0 }))
}

pub fn reload_blocks_sprint33() -> bool {
    static KEEP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    reload33()
        && !*KEEP.get_or_init(|| std::env::var("STILWATER_RELOAD33_SPRINT").is_ok_and(|v| v.trim() == "1"))
        && RELOADING33.load(std::sync::atomic::Ordering::Relaxed)
}

/// anim33: STILWATER_RELOAD33=0 = old reload (full-body clip + strafe mode).
fn reload33() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_RELOAD33").is_ok_and(|v| v.trim() == "0"))
}

/// anim33: weapon pose layer state.
#[derive(Default)]
struct Anim33 {
    mask: Vec<bool>,
    layer: f32,
    rclip: Option<Clip>,
    rt: f32,
    up: bool,
    last: Vec<Mat4>,
    from: Vec<Mat4>,
    fade: f32,
    log_t: f32,
    fire_w: f32,
    fire_t: f32,
    fire_clip: Clip,
    aim126: Option<Vec3>, // aim126 AIMFIX126: world point under the crosshair
}

impl Default for Clip {
    fn default() -> Self {
        Clip::Fire
    }
}

/// anim33: STILWATER_FIRELAYER33=0 = no fire layer while moving.
fn fire_layer33() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_FIRELAYER33").is_ok_and(|v| v.trim() == "0"))
}

/// anim33: upper-body bones = the first spine bone and everything below it (GUESSED split point:
/// retail's per-bone layer masks are not decoded; the biped spine root is the usual one).
pub(crate) fn upper_mask33(rig: &sr_anim::Rig) -> Vec<bool> {
    let n = rig.bones.len();
    let root = rig.bones.iter().position(|b| b.name.to_ascii_lowercase().contains("spine"));
    let mut m = vec![false; n];
    if let Some(r) = root {
        for i in 0..n {
            let mut k = Some(i);
            let mut guard = 0;
            while let Some(j) = k {
                if j == r {
                    m[i] = true;
                    break;
                }
                guard += 1;
                if guard > 64 {
                    break;
                }
                k = rig.bones.get(j).and_then(|b| b.parent);
            }
        }
    }
    m
}

/// anim33: `base` (model space) with `anim`'s local rotations / offsets on the masked bones the
/// clip has tracks for, weight `w`; every other bone keeps its base local transform, so pelvis and
/// legs are exactly the locomotion pose.
/// car125 AIMLAYER125 (#126): STILWATER_AIMLAYER125=0 = old (upper-body layer root in the base pelvis' local space).
pub(crate) fn aimlayer125_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AIMLAYER125").map_or(true, |v| v.trim() != "0"))
}

pub(crate) fn layer_upper33(rig: &sr_anim::Rig, base: &[Mat4], anim: &Anim, t: f32, mask: &[bool], w: f32) -> Vec<Mat4> {
    let loc = anim.sample_local_trs(rig, t);
    // car125 AIMLAYER125 (#126 USER s125 'gun aim while walking: upper body points completely off'): the layer root (first
    // spine bone) took the STAND fire / reload clip's LOCAL rotation, i.e. relative to the walk / strafe clip's pelvis - the
    // strafe clips turn the hips toward the move direction and counter-turn the spine, so the layered torso + gun pointed off
    // by the hip turn. Now the layer root keeps the clip's MODEL-space rotation (the torso faces where the stand clip aims =
    // the facing / camera), children stay local. STILWATER_AIMLAYER125=0 = old.
    let glob = if aimlayer125_on() { anim.sample(rig, t) } else { Vec::new() };
    // aim126 TWIST126 (#144 USER s125b 'shooting while running the other way: the hips squeeze to ~2 cm / twist together'):
    // the back / side jog clips turn the pelvis AND spine toward the run direction (VERIFIED test aim126_clip_yaws: Ready
    // pelvis yaw 33 deg, JogB -121, WalkB -138, JogL -79), so AIMLAYER125 put the whole ~150-170 deg turn back to the
    // crosshair into the ONE Pelvis -> Spine joint = the waist skin collapses. Now that correction C is spread over
    // Pelvis 1/4, Spine 1/2, Spine1 3/4, Spine2 1/1 (legs keep their clip pose in model space); everything above Spine2
    // (chest, arms, gun) ends exactly where AIMLAYER125 put it. Fractions GUESSED. STILWATER_TWIST126=0 = old.
    let tw = (glob.len() == base.len() && twist126_on()).then(|| twist126_plan(rig, base, &glob, mask, w)).flatten();
    let mut out: Vec<Mat4> = Vec::with_capacity(base.len());
    let mut und: Vec<Quat> = Vec::with_capacity(base.len()); /* aim126: model rotation without the spread (= AIMLAYER125 result) */
    for i in 0..base.len() {
        let p = rig.bones.get(i).and_then(|b| b.parent).filter(|&p| p < i);
        let bl = match p {
            Some(p) => base[p].inverse() * base[i],
            None => base[i],
        };
        let tracked = anim.tracks.get(i).is_some_and(|t| t.is_some());
        let layer_root = p.is_some_and(|p| !mask.get(p).copied().unwrap_or(false)) && glob.len() == base.len();
        let local = if mask.get(i).copied().unwrap_or(false) && tracked && i < loc.len() && layer_root && let Some(p) = p {
            let (s, br, bt) = bl.to_scale_rotation_translation();
            let (_, gr, _) = glob[i].to_scale_rotation_translation();
            let (_, pr, _) = base[p].to_scale_rotation_translation(); /* aim126: = out[p] when TWIST126 is off (unmasked parent) */
            let cr = (pr.inverse() * gr).normalize();
            Mat4::from_scale_rotation_translation(s, br.slerp(cr, w), bt)
        } else if mask.get(i).copied().unwrap_or(false) && tracked && i < loc.len() {
            let (s, br, bt) = bl.to_scale_rotation_translation();
            let (cr, ct) = loc[i];
            Mat4::from_scale_rotation_translation(s, br.slerp(cr, w), bt.lerp(ct, w))
        } else {
            bl
        };
        let u = match p { Some(p) => (und[p] * local.to_scale_rotation_translation().1).normalize(), None => local.to_scale_rotation_translation().1 };
        und.push(u);
        let m = match (&tw, p) {
            (Some(tw), _) if i == tw.pelvis => {
                let (s, r, tr) = base[i].to_scale_rotation_translation();
                Mat4::from_scale_rotation_translation(s, (Quat::IDENTITY.slerp(tw.c, 1.0 / (tw.chain.len() + 1) as f32) * r).normalize(), tr)
            }
            (Some(tw), Some(p)) if p == tw.pelvis && !tw.chain.contains(&i) => base[i], /* legs keep the clip pose */
            (Some(tw), Some(p)) if tw.chain.contains(&i) => {
                let k = tw.chain.iter().position(|&c| c == i).unwrap_or(0);
                let f = (k + 2) as f32 / (tw.chain.len() + 1) as f32;
                let d = (Quat::IDENTITY.slerp(tw.c, f) * tw.c.inverse() * u).normalize();
                let (_, pr, _) = out[p].to_scale_rotation_translation();
                let (s, _, bt) = local.to_scale_rotation_translation();
                out[p] * Mat4::from_scale_rotation_translation(s, (pr.inverse() * d).normalize(), bt)
            }
            (_, Some(p)) => out[p] * local,
            (_, None) => local,
        };
        out.push(m);
    }
    out
}

/// play145 GLOW145 (#242 'blue glow too big / too bright'): retail (exe VERIFIED, sub_82407190 + sub_822347C0): the weapon mesh
/// itself is drawn again with the flat bb-weaponglow shader in Object_Glow_Colors Weapons (0, 0, 153), scaled by a triangle
/// pulse Min_glow_pulse_value 0.5 .. 1.0 that moves 0.4 per second (period 2.5 s). No halo card. STILWATER_GLOW145=0 = old card.
pub fn glow145_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("STILWATER_GLOW145").is_ok_and(|v| v.trim() == "0"))
}
/// play145: instance paint of a weapon on the ground at this age.
fn pickup_paint145(age: f32) -> [f32; 3] {
    if !glow145_on() || !pickglow126_on() { return [1.0; 3]; }
    let tri = 1.0 - (2.0 * (age / 2.5).rem_euclid(1.0) - 1.0).abs();
    sr_render::glow_paint145([0.0, 0.0, 153.0 / 255.0 * (0.5 + 0.5 * tri)])
}

/// aim126 PICKSND126 (#142 USER s125b 'picking up a weapon plays no sound'): retail items_3d.xtbl Touch_Sound of every weapon
/// item = SYS_PICKUP_WEP (VERIFIED; foley.xtbl: Other InMemory, vol 0.5, 1-20 m). STILWATER_PICKSND126=0 = old (silent).
pub(crate) fn picksnd126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PICKSND126").map_or(true, |v| v.trim() != "0"))
}
/// aim126 PICKGLOW126 (#142): STILWATER_PICKGLOW126=0 = no glow card on dropped weapons.
pub(crate) fn pickglow126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PICKGLOW126").map_or(true, |v| v.trim() != "0"))
}

/// aim126 AIMFIX126 (#143 / #136 USER s125b shot 08 'the shooting pose looks wrong', 'shots do not go to the crosshair'):
/// the retail pistol ready / fire clips hold the gun arm ~35 deg off the body's forward (VERIFIED test aim126_clip_yaws:
/// gml1_ps_rd + rd_fire R-Clavicle->R-Hand yaw 35-39 deg, hips 33 deg) and the body faced the camera, so the gun pointed
/// ~35 deg beside the crosshair (shot 08: arm out to the right, reticle on the head) and never up / down with the view.
/// Now, while the weapon is up, the spine (Spine, Spine1, Spine2, 1/3 each) turns so the barrel points from the muzzle at
/// the point under the crosshair (yaw +-70, pitch +-50 deg max, GUESSED limits); the legs keep the clip.
/// STILWATER_AIMFIX126=0 = old.
pub(crate) fn aimfix126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_AIMFIX126").map_or(true, |v| v.trim() != "0"))
}

fn aimfix126(ch: &sr_character::Character, g: &mut [Mat4], model: Mat4, hand: Hand, muzzle: Option<Vec3>, aim: Vec3) {
    let rig = &ch.rig;
    if g.len() != rig.bones.len() { return; }
    let mask = upper_mask33(rig);
    let Some(lr) = (0..g.len()).find(|&i| mask[i] && rig.bones[i].parent.is_some_and(|p| p < i && !mask[p])) else { return };
    let mut chain = vec![lr];
    while chain.len() < 3 {
        let last = chain[chain.len() - 1];
        let Some(c) = (0..g.len()).find(|&i| rig.bones[i].parent == Some(last) && mask[i] && rig.bones[i].name.to_ascii_lowercase().contains("spine")) else { break };
        chain.push(c);
    }
    let Some(t) = hand_transform(ch, g, model, hand) else { return };
    let barrel = t.transform_vector3(BARREL_AXIS).normalize_or_zero();
    let from = muzzle.map_or(t.w_axis.truncate(), |m| t.transform_point3(m));
    let want = (aim - from).normalize_or_zero();
    if barrel == Vec3::ZERO || want == Vec3::ZERO { return; }
    let yaw = |v: Vec3| v.x.atan2(v.z);
    let pitch = |v: Vec3| v.y.clamp(-1.0, 1.0).asin();
    let mut d = yaw(want) - yaw(barrel);
    while d > std::f32::consts::PI { d -= std::f32::consts::TAU; }
    while d < -std::f32::consts::PI { d += std::f32::consts::TAU; }
    let d = d.clamp(-70f32.to_radians(), 70f32.to_radians());
    let e = (pitch(want) - pitch(barrel)).clamp(-50f32.to_radians(), 50f32.to_radians());
    let h = Vec3::new(want.x, 0.0, want.z).normalize_or(Vec3::Z);
    let axis = h.cross(Vec3::Y).normalize_or(Vec3::X);
    let qw = (Quat::from_axis_angle(axis, e) * Quat::from_rotation_y(d)).normalize();
    let step = Quat::IDENTITY.slerp(qw, 1.0 / chain.len() as f32);
    // world -> rig space: model rotation (about Y) and the X mirror of hand_transform.
    let (_, mr, _) = model.to_scale_rotation_translation();
    let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let qr = mirror * Mat4::from_quat((mr.inverse() * step * mr).normalize()) * mirror;
    let under = |b: usize, j: usize| { let mut k = Some(b); let mut n = 0; while let Some(i) = k { if i == j { return true; } n += 1; if n > 64 { break; } k = rig.bones.get(i).and_then(|x| x.parent); } false };
    for &j in &chain {
        let p = g[j].w_axis.truncate();
        let m = Mat4::from_translation(p) * qr * Mat4::from_translation(-p);
        for b in 0..g.len() {
            if under(b, j) { g[b] = m * g[b]; }
        }
    }
}

/// aim126 TWIST126: STILWATER_TWIST126=0 = old (whole aim turn in the Pelvis -> Spine joint).
pub(crate) fn twist126_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_TWIST126").map_or(true, |v| v.trim() != "0"))
}

struct Twist126 {
    pelvis: usize,
    /// Spine, Spine1, Spine2 (layer root and its spine children).
    chain: Vec<usize>,
    /// Model-space turn AIMLAYER125 gives the layer root (wanted root rotation * base root rotation^-1).
    c: Quat,
}

fn twist126_plan(rig: &sr_anim::Rig, base: &[Mat4], glob: &[Mat4], mask: &[bool], w: f32) -> Option<Twist126> {
    let m = |i: usize| mask.get(i).copied().unwrap_or(false);
    let lr = (0..base.len()).find(|&i| m(i) && rig.bones[i].parent.is_some_and(|p| p < i && !m(p)))?;
    let pelvis = rig.bones[lr].parent?;
    let mut chain = vec![lr];
    while chain.len() < 3 {
        let last = *chain.last()?;
        let Some(c) = (0..base.len()).find(|&i| rig.bones[i].parent == Some(last) && m(i) && rig.bones[i].name.to_ascii_lowercase().contains("spine")) else { break };
        chain.push(c);
    }
    let (_, pr, _) = base[pelvis].to_scale_rotation_translation();
    let (_, b, _) = base[lr].to_scale_rotation_translation();
    let (_, gr, _) = glob[lr].to_scale_rotation_translation();
    let br = pr.inverse() * b;
    let want = (pr * br.slerp((pr.inverse() * gr).normalize(), w)).normalize();
    let c = (want * b.inverse()).normalize();
    Some(Twist126 { pelvis, chain, c })
}

fn blend_global(a: &[Mat4], b: &[Mat4], w: f32) -> Vec<Mat4> {
    a.iter()
        .zip(b)
        .map(|(ma, mb)| {
            let (sa, ra, ta) = ma.to_scale_rotation_translation();
            let (sb, rb, tb) = mb.to_scale_rotation_translation();
            Mat4::from_scale_rotation_translation(sa.lerp(sb, w), ra.slerp(rb, w), ta.lerp(tb, w))
        })
        .collect()
}

/// Input state the app collects for combat.
#[derive(Clone, Copy, Debug, Default)]
pub struct InputState {
    pub select: Option<u8>,
    pub wheel: f32,
    pub fire_pressed: bool,
    pub reload: bool,
    pub alt_pressed: bool, // melee16
    pub special_pressed: bool, // melee16
}

impl InputState {
    /// Key press in walk mode; true if combat used it.
    pub fn key(&mut self, code: KeyCode) -> bool {
        let n = match code {
            KeyCode::Digit0 => 0,
            KeyCode::Digit1 => 1,
            KeyCode::Digit2 => 2,
            KeyCode::Digit3 => 3,
            KeyCode::Digit4 => 4,
            KeyCode::Digit5 => 5, // play2: 8 slots
            KeyCode::Digit6 => 6,
            KeyCode::Digit7 => 7,
            KeyCode::Digit8 => 8,
            KeyCode::KeyR => {
                self.reload = true;
                return true;
            }
            KeyCode::KeyX => {
                self.special_pressed = true; // melee16: kick
                return true;
            }
            _ => return false,
        };
        self.select = Some(n);
        true
    }

    /// Build this frame's input and reset the one-shot parts.
    pub fn take(&mut self, aim: bool, fire_held: bool) -> CombatInput {
        let steps = self.wheel.trunc() as i32;
        self.wheel -= steps as f32;
        let i = CombatInput {
            select: self.select.take(),
            cycle: -steps,
            aim,
            fire_held,
            fire_pressed: std::mem::take(&mut self.fire_pressed),
            reload: std::mem::take(&mut self.reload),
            movement: MovementState::Still,
            alt_pressed: std::mem::take(&mut self.alt_pressed), // melee16
            special_pressed: std::mem::take(&mut self.special_pressed), // melee16
        };
        if i.fire_pressed || i.alt_pressed || i.special_pressed {
            log::info!("melee16 input: attack pressed (lmb {} rmb {} special {})", i.fire_pressed, i.alt_pressed, i.special_pressed);
        }
        i
    }
}

// ======================================================================
// --combat-demo (screenshot)
// ======================================================================

/// `--combat-demo`: aim the pistol at the nearest visible ped and fire until
/// it falls, then once more; leaves everything at the moment just after the
/// last shot (muzzle flash, tracer, blood / sparks in the air).
#[allow(clippy::too_many_arguments)]
pub fn screenshot_demo(
    combat: &mut Combat,
    player: &mut Player,
    entities: &mut Entities,
    peds: &mut Peds,
    camera: &mut FlyCamera,
    world: &crate::world::World,
    renderer: &mut Renderer,
) {
    let dt = 1.0 / 30.0;
    let keys = HashSet::new();
    let t0 = std::time::Instant::now();
    let idle = |combat: &mut Combat,
                player: &mut Player,
                entities: &mut Entities,
                peds: &mut Peds,
                camera: &mut FlyCamera,
                renderer: &mut Renderer,
                input: CombatInput| {
        player.frame(&keys, dt, camera, world, renderer);
        entities.update(dt, player, renderer);
        peds.update(dt, player, camera, world, renderer);
        combat.update(dt, input, player, camera, entities, peds, renderer);
    };
    while !combat.loaded() && t0.elapsed().as_secs() < 120 {
        idle(
            combat,
            player,
            entities,
            peds,
            camera,
            renderer,
            CombatInput::default(),
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if combat.ctl.inventory.selected.is_none() {
        combat.ctl.inventory.select(2); // play2: the pistol slot
    }
    // Nearest ped in front with a clear line of sight from the chest.
    let me = player.position() + Vec3::Y * 1.4;
    let pick = |peds: &Peds, player: &Player| {
        let mut best: Option<(f32, u64)> = None;
        for v in peds.combat_view().iter().filter(|v| v.alive) {
            let c = v.feet + Vec3::Y * 1.2;
            let d = (c - me).length();
            if !(3.0..30.0).contains(&d) {
                continue;
            }
            if player.physics().raycast(me, c - me, d - 0.4).is_some() {
                continue;
            }
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, v.id));
            }
        }
        best.map(|b| b.1)
    };
    let Some(id) = pick(peds, player) else {
        log::warn!("combat-demo: no ped in sight; shooting straight ahead");
        for i in 0..20 {
            let input = CombatInput {
                aim: true,
                fire_held: i % 6 == 5,
                fire_pressed: i % 6 == 5,
                ..Default::default()
            };
            idle(combat, player, entities, peds, camera, renderer, input);
        }
        return;
    };
    let aim_at = |camera: &mut FlyCamera, peds: &Peds| {
        if let Some(v) = peds.combat_view().iter().find(|v| v.id == id) {
            let target = v.feet + Vec3::Y * 1.25;
            let eye = me + camera.right() * AIM_RIGHT + Vec3::Y * 0.35;
            let d = (target - eye).normalize_or(Vec3::NEG_Z);
            camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees().rem_euclid(360.0);
            camera.pitch_deg = d.y.asin().to_degrees().clamp(-60.0, 60.0);
        }
    };
    peds.freeze(id, true);
    // Aim for 0.5 s, then fire until the ped is down (max 8 shots).
    for _ in 0..15 {
        aim_at(camera, peds);
        idle(
            combat,
            player,
            entities,
            peds,
            camera,
            renderer,
            CombatInput {
                aim: true,
                ..Default::default()
            },
        );
    }
    let mut shots = 0;
    while shots < 8 && peds.combat_view().iter().any(|v| v.id == id && v.alive) {
        aim_at(camera, peds);
        idle(
            combat,
            player,
            entities,
            peds,
            camera,
            renderer,
            CombatInput {
                aim: true,
                fire_held: true,
                fire_pressed: true,
                ..Default::default()
            },
        );
        shots += 1;
        for _ in 0..10 {
            aim_at(camera, peds);
            idle(
                combat,
                player,
                entities,
                peds,
                camera,
                renderer,
                CombatInput {
                    aim: true,
                    ..Default::default()
                },
            );
        }
    }
    // Let the body fall a little, then one more shot past it.
    for _ in 0..6 {
        idle(
            combat,
            player,
            entities,
            peds,
            camera,
            renderer,
            CombatInput {
                aim: true,
                ..Default::default()
            },
        );
    }
    idle(
        combat,
        player,
        entities,
        peds,
        camera,
        renderer,
        CombatInput {
            aim: true,
            fire_held: true,
            fire_pressed: true,
            ..Default::default()
        },
    );
    idle(
        combat,
        player,
        entities,
        peds,
        camera,
        renderer,
        CombatInput {
            aim: true,
            ..Default::default()
        },
    );
    log::info!(
        "combat-demo: {} shots at ped {id}, kills {}, cash ${}, police level {}, particles {}",
        shots + 1,
        combat.kills,
        combat.ctl.wallet.cash,
        combat.notoriety_level(),
        combat.fx.len()
    );
}

// ======================================================================
// Tests
// ======================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use sr_tables::Table;

    fn weapon(trigger: &str) -> Weapon {
        let xml = format!(
            r#"<root><Table><Weapon><Name>test</Name><Weapon_Class>pistol</Weapon_Class><Trigger_Type>{trigger}</Trigger_Type><Ammo_Type>bullet</Ammo_Type><Magazine_Size>2</Magazine_Size><Max_Rounds>8</Max_Rounds><Range_Max>50</Range_Max><Refire_Delay>100</Refire_Delay><Damage_Max><NPC_Damage>150</NPC_Damage><Player_Damage>10</Player_Damage></Damage_Max><Animation_Group>Pistol</Animation_Group></Weapon></Table></root>"#
        );
        let table = Table::parse("weapons.xtbl", xml.as_bytes()).expect("table");
        Weapon::from_record(&table.records()[0])
    }

    fn inventory(trigger: &str) -> WeaponInventory {
        let w = weapon(trigger);
        let mut inv = WeaponInventory::default();
        inv.slots[0] = Some(WeaponSlot {
            state: WeaponState::new(&w, 8),
            visual: WeaponVisual {
                mesh: None,
                muzzle_effect: None,
                hand: Hand::Right,
            },
            reload_remaining: 0.0,
        });
        inv.selected = Some(0);
        inv
    }

    /// A wall at z = -20 (the shooter looks down -Z).
    struct Wall;
    impl ShotWorld for Wall {
        fn shot_ray(&self, o: Vec3, d: Vec3, max: f32) -> Option<(f32, Vec3, Vec3)> {
            if d.z >= -1e-6 {
                return None;
            }
            let t = (-20.0 - o.z) / d.z;
            (t >= 0.0 && t <= max).then(|| (t, o + d * t, Vec3::Z))
        }
    }

    fn ped(id: u64, z: f32) -> CombatTarget {
        CombatTarget {
            id,
            capsule: Capsule::standing(Vec3::new(0.0, 0.0, z)),
            faction: None,
            receiver: DamageReceiver::new(Health::with_maximum(300.0)),
        }
    }

    #[test]
    fn capsule_hit_distance_and_misses() {
        let c = Capsule::standing(Vec3::new(0.0, 0.0, 5.0));
        let (t, n) = ray_capsule(Vec3::new(0.0, 1.0, 0.0), Vec3::Z, c, 20.0).expect("hit");
        assert!((t - 4.7).abs() < 1e-3);
        assert!((n - Vec3::NEG_Z).length() < 1e-3);
        assert!(ray_capsule(Vec3::new(1.0, 1.0, 0.0), Vec3::Z, c, 20.0).is_none());
        assert!(
            ray_capsule(Vec3::new(0.0, 1.0, 0.0), Vec3::Z, c, 4.0).is_none(),
            "beyond max"
        );
    }

    #[test]
    fn nearest_ped_is_hit_before_the_wall_and_dies_from_two_shots() {
        let mut ctl = CombatController::new(
            inventory("single"),
            Health::with_maximum(1000.0),
            Notoriety::default(),
        );
        let mut targets = vec![ped(1, -10.0), ped(2, -6.0)];
        let fire = CombatInput {
            fire_held: true,
            fire_pressed: true,
            ..Default::default()
        };
        let o = Vec3::new(0.0, 1.2, 0.0);
        let f = ctl.step(0.016, fire, o, Vec3::NEG_Z, &Wall, &mut targets);
        assert!(f.fired);
        assert_eq!(f.shots[0].target, Some(2), "nearer ped first");
        assert!((f.shots[0].hit.position.z + 5.7).abs() < 0.05);
        assert_eq!(f.damage.len(), 1);
        assert!(!f.damage[0].event.killed);
        // Refire delay 100 ms: holding the button does nothing for a single-shot weapon.
        let f = ctl.step(
            0.2,
            CombatInput {
                fire_held: true,
                ..Default::default()
            },
            o,
            Vec3::NEG_Z,
            &Wall,
            &mut targets,
        );
        assert!(!f.fired);
        let f = ctl.step(0.016, fire, o, Vec3::NEG_Z, &Wall, &mut targets);
        assert!(f.damage[0].event.killed, "300 hp, 150 per hit");
        assert_eq!(f.notoriety[0].1, NotorietyEvent::CivilianKill);
        // Dead peds no longer stop bullets: the next one hits ped 1.
        ctl.tick(0.5);
        ctl.step(
            0.5,
            CombatInput {
                reload: true,
                ..Default::default()
            },
            o,
            Vec3::NEG_Z,
            &Wall,
            &mut targets,
        );
        assert_eq!(ctl.action, ActionState::Reload);
        for _ in 0..100 {
            ctl.step(
                0.05,
                CombatInput::default(),
                o,
                Vec3::NEG_Z,
                &Wall,
                &mut targets,
            );
        }
        assert_eq!(
            ctl.inventory
                .current()
                .map(|s| (s.state.magazine, s.state.reserve)),
            Some((2, 6))
        );
        let f = ctl.step(0.016, fire, o, Vec3::NEG_Z, &Wall, &mut targets);
        assert_eq!(f.shots[0].target, Some(1));
        // Kill notoriety arrives after the table delay.
        for _ in 0..20 {
            ctl.tick(0.1);
        }
        assert_eq!(ctl.notoriety.get_level(Faction::Police), 1);
    }

    #[test]
    fn misses_hit_the_wall_or_nothing() {
        let mut ctl = CombatController::new(
            inventory("automatic"),
            Health::with_maximum(1000.0),
            Notoriety::default(),
        );
        let fire = CombatInput {
            fire_held: true,
            ..Default::default()
        };
        let f = ctl.step(0.016, fire, Vec3::Y, Vec3::NEG_Z, &Wall, &mut []);
        assert_eq!(f.shots[0].hit.kind, HitKind::World);
        assert!((f.shots[0].hit.position.z + 20.0).abs() < 1e-3);
        // Automatic: held fire shoots again after the refire delay.
        let f = ctl.step(0.15, fire, Vec3::Y, Vec3::Z, &Wall, &mut []);
        assert!(f.fired);
        assert_eq!(f.shots[0].hit.kind, HitKind::None);
        // Magazine (2) empty: no shot, an empty-magazine error.
        let f = ctl.step(0.15, fire, Vec3::Y, Vec3::NEG_Z, &Wall, &mut []);
        assert_eq!(f.fire_error, Some(FireError::EmptyMagazine));
    }

    #[test]
    fn inventory_select_cycle_and_holster() {
        let mut inv = inventory("single");
        inv.slots[1] = inv.slots[0].clone();
        assert!(inv.select(2));
        assert_eq!(inv.selected, Some(1));
        assert!(!inv.select(4));
        assert!(inv.select(0));
        assert_eq!(inv.selected, None);
        inv.cycle(1);
        assert_eq!(inv.selected, Some(0));
        inv.cycle(1);
        inv.cycle(1);
        assert_eq!(inv.selected, None);
        inv.cycle(-1);
        assert_eq!(inv.selected, Some(1));
    }

    #[test]
    fn health_regenerates_after_the_delay() {
        let cfg = HealthConfig {
            maximum: 1000.0,
            regen_delay_seconds: 13.0,
            regen_per_second: 50.0,
        };
        let mut ctl = CombatController::new(
            WeaponInventory::default(),
            Health::new(cfg),
            Notoriety::default(),
        );
        ctl.health.health.damage(500.0, DeathCause::Damage);
        for _ in 0..120 {
            ctl.tick(0.1);
        }
        assert!(
            (ctl.health.health.current - 500.0).abs() < 1e-3,
            "no regen within 13 s"
        );
        for _ in 0..40 {
            ctl.tick(0.1);
        }
        assert!(ctl.health.health.current > 500.0 && ctl.health.health.current < 1000.0);
    }

    #[test]
    fn notoriety_decays() {
        let mut ctl = CombatController::default();
        ctl.notoriety.set_points(Faction::Police, 130.0, 0.0);
        assert_eq!(ctl.notoriety.get_level(Faction::Police), 1);
        for _ in 0..600 {
            ctl.tick(0.1);
        }
        assert_eq!(ctl.notoriety.get_level(Faction::Police), 0);
    }

    #[test]
    fn cash_drop_is_in_range() {
        for s in 0..200 {
            let c = cash_drop((5, 9), s);
            assert!((5..=9).contains(&c));
        }
        assert_eq!(cash_drop((3, 3), 7), 3);
    }

    fn packs() -> Option<Arc<PackSet>> {
        let dir = std::env::var("SR1_PACKFILES").ok()?;
        PackSet::open_dir(dir).ok().map(Arc::new)
    }

    /// play137 #183 (test only): dump the retail tables behind gun melee on a downed target (melee.xtbl prone moves, weapons.xtbl
    /// ProneAttack*, GML1 actions of the gun / default groups that look like prone / kick / down clips).
    #[test]
    fn prone137_dump() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        fn flat(e: &sr_tables::Element, pre: &str, out: &mut String) {
            if !e.text.is_empty() { out.push_str(&format!(" {pre}{}={}", e.name, e.text)); }
            for c in &e.children { flat(c, &format!("{pre}{}/", e.name), out); }
        }
        if let Ok(m) = assets.tables.get("melee") {
            for r in m.records() {
                let mut l = String::new();
                flat(r, "", &mut l);
                let low = l.to_ascii_lowercase();
                if low.contains("prone") || low.contains("pistol") || low.contains("whip") { println!("prone137 melee:{l}"); }
            }
        }
        if let Ok(w) = assets.tables.get("weapons") {
            for r in w.records() {
                let n = r.text_at("Name").unwrap_or("");
                if ["glock", "ak47", "beretta", "mac10", "shotgun", "magnum"].contains(&n.trim().to_ascii_lowercase().as_str()) {
                    let mut l = String::new();
                    if let Some(ma) = r.path("MeleeAttacks") { flat(ma, "", &mut l); }
                    println!("prone137 weapon {n}: group {:?}{l}", r.text_at("Animation_Group"));
                }
            }
        }
        if let Ok(g) = assets.tables.get("GML1") {
            fn walk(e: &sr_tables::Element, grp: &str, out: &mut Vec<String>) {
                if e.name == "Action" {
                    let id = e.text_at("ID").unwrap_or("").to_string();
                    let f = e.text_at("Animation/Filename").unwrap_or("").to_string();
                    let mut tr = String::new();
                    if let Some(t) = e.path("Triggers") { for t in t.children.iter() { tr.push_str(&format!(" {}@{}", t.text_at("Name").unwrap_or("?"), t.text_at("Frame").unwrap_or("?"))); } }
                    let low = format!("{id} {f}").to_ascii_lowercase();
                    if ["prone", "kick", "down", "attkd", "atkp", "stomp", "whip", "fall", "fl_", "knock", "kd", "hit"].iter().any(|k| low.contains(k)) { out.push(format!("prone137 gml [{grp}] {id} -> {f}{tr}")); }
                    return;
                }
                for c in &e.children { walk(c, grp, out); }
            }
            let mut out = Vec::new();
            for r in g.records() { for gs in r.children_named("Groups") { for gg in gs.children_named("Group") {
                let n = gg.text_at("group").unwrap_or("?").to_string();
                walk(gg, &n, &mut out);
            } } }
            for l in out { println!("{l}"); }
        }
    }

    /// hud142 GANGICON142 (#221): VK notoriety -> crown (1), Rollerz -> rim (2), LC -> cross (0); highest level wins.
    #[test]
    fn gangicon142_kind() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs);
        let t = NotorietyTables::load(&assets.tables).expect("notoriety");
        let mut n = Notoriety::from_tables(&t);
        for f in Faction::ALL { n.reset(f, 0.0); }
        assert_eq!(super::gang_kind142(&n), 0);
        let lv = |n: &Notoriety, l: u8| n.tables.levels.iter().filter(|x| x.level == l).map(|x| x.limit).next().unwrap_or(l as f32 * 100.0) + 1.0;
        let p2 = lv(&n, 2);
        n.set_points(Faction::ViceKings, p2, 0.0);
        println!("gangicon142: VK {} pts lvl {} -> kind {}", n.get_points(Faction::ViceKings), n.get_level(Faction::ViceKings), super::gang_kind142(&n));
        assert_eq!(super::gang_kind142(&n), 1);
        let p3 = lv(&n, 3);
        n.set_points(Faction::Rollers, p3, 0.0);
        assert_eq!(super::gang_kind142(&n), 2);
        n.set_points(Faction::LosCarnales, lv(&n, 4), 0.0);
        assert_eq!(super::gang_kind142(&n), 0);
    }

    /// coord123 COPS123 (#111): after a notoriety reset (NEW GAME) a civilian kill must still raise the police level.
    #[test]
    fn cops123_police_after_reset() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs);
        let t = NotorietyTables::load(&assets.tables).expect("notoriety");
        let mut ctl = CombatController::new(WeaponInventory::default(), Health::new(HealthConfig::default()), Notoriety::from_tables(&t));
        for f in Faction::ALL { ctl.notoriety.reset(f, 0.0); }
        ctl.tick(0.1);
        let ok = ctl.notoriety.add_event(Faction::Police, NotorietyEvent::CivilianKill, ctl.now);
        for _ in 0..40 { ctl.tick(0.1); } // CombatController::tick clamps dt to 0.25 s
        println!("cops123: civilian kill after reset accepted {ok} -> police level {}", ctl.notoriety.get_level(Faction::Police));
        assert!(ok && ctl.notoriety.get_level(Faction::Police) >= 1, "cops123: police notoriety after a reset");
    }

    /// cops147 NOTOR147 (#264): police level reached old vs retail rules for the USER's cases (real tables).
    #[test]
    fn notor147_compare() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs);
        let t = NotorietyTables::load(&assets.tables).expect("notoriety");
        let run = |retail: bool, witnessed: bool, evs: &[(NotorietyEvent, usize)]| -> (u8, f32) {
            let mut n = Notoriety::from_tables(&t);
            n.retail147 = retail;
            n.set_detected(Faction::Police, witnessed || !retail);
            let mut now = 0.0;
            for (ev, k) in evs {
                for _ in 0..*k {
                    n.add_event(Faction::Police, *ev, now);
                    now += 1.0;
                    n.tick(now, 1.0);
                }
            }
            n.tick(now + 1.0, 0.0);
            (n.get_level(Faction::Police), n.get_points(Faction::Police))
        };
        use NotorietyEvent as E;
        let cases: [(&str, Vec<(NotorietyEvent, usize)>); 7] = [
            ("punch civilian x5", vec![(E::CivilianAssault, 5)]),
            ("shoot civilian 1 hit", vec![(E::CivilianShooting, 1)]),
            ("shoot civilians 6 hits", vec![(E::CivilianShooting, 6)]),
            ("kill civilian x1", vec![(E::CivilianKill, 1)]),
            ("kill civilians x5", vec![(E::CivilianKill, 5)]),
            ("kill civilians x12", vec![(E::CivilianKill, 12)]),
            ("shoot cop 3 hits + kill", vec![(E::PoliceShooting, 3), (E::PoliceKill, 1)]),
        ];
        for (name, evs) in cases.iter() {
            let o = run(false, true, evs);
            let w = run(true, true, evs);
            let u = run(true, false, evs);
            println!("notor147: {name:28} OLD lvl {} ({:.0} pts) | RETAIL witnessed lvl {} ({:.0}) | RETAIL unseen lvl {} ({:.0})", o.0, o.1, w.0, w.1, u.0, u.1);
        }
        assert_eq!(run(true, true, &[(E::CivilianAssault, 5)]).0, 0);
        assert_eq!(run(true, false, &[(E::CivilianKill, 1)]).0, 0);
        assert_eq!(run(true, true, &[(E::CivilianKill, 1)]).0, 1);
    }

    /// gang175 NOTOR175 (#264): police points of an 8-bullet SMG burst that kills one civilian, old (one event per bullet) vs the
    /// retail sender (real tables), seen by a cop and unseen; and a street gang member shot dead = 0 police points.
    #[test]
    fn notor175_burst_compare() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs);
        let t = NotorietyTables::load(&assets.tables).expect("notoriety");
        let run = |new: bool, seen: bool, victim: Option<Faction>, bullets: usize| -> (u8, f32) {
            let mut n = Notoriety::from_tables(&t);
            n.retail147 = true;
            n.set_detected(Faction::Police, seen);
            let mut s = crate::gang175::Sender175::default();
            let mut now = 0.0;
            for k in 1..=bullets {
                let killed = k == bullets;
                if new { for (f, ev, d) in s.hit(7, victim, killed, false, now).events { n.add_event175(f, ev, now, d, 1.0); } }
                else { let (f, ev) = super::notoriety_event(victim, killed); n.add_event(f, ev, now); }
                now += 0.1;
                n.tick(now, 0.1);
            }
            n.tick(now + 1.0, 0.0);
            (n.get_level(Faction::Police), n.get_points(Faction::Police))
        };
        for (name, v, b) in [("civilian, 8-bullet burst", None, 8), ("civilian, 1 bullet", None, 1), ("VK gang member, 8 bullets", Some(Faction::ViceKings), 8)] {
            println!("notor175: {name:28} unseen OLD {:?} NEW {:?} | seen OLD {:?} NEW {:?}", run(false, false, v, b), run(true, false, v, b), run(false, true, v, b), run(true, true, v, b));
        }
        assert!(run(true, false, None, 8).1 < run(false, false, None, 8).1);
        assert!(run(true, true, None, 8).1 < run(false, true, None, 8).1);
        assert_eq!(run(true, true, Some(Faction::ViceKings), 8).1, 0.0);
    }

    /// play150 HEAD150: retail headshot sphere on a standing target.
    #[test]
    fn head150_only_the_head() {
        let c = Capsule::standing(Vec3::new(0.0, 0.0, 10.0));
        let eye = Vec3::new(0.0, 1.6, 0.0);
        let at = |y: f32, x: f32| { let d = (Vec3::new(x, y, 10.0) - eye).normalize(); head150(&c, eye, d, 10.0) };
        assert!(at(1.65, 0.0) && at(1.6, 0.1));
        assert!(!at(1.2, 0.0) && !at(1.4, 0.0) && !at(1.65, 0.2) && !at(0.5, 0.0));
    }

    /// Real tables: weapons, health, ped stats, notoriety, clips.
    #[test]
    fn real_tables_and_clips() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs);
        let inv = inventory_from_tables(&assets.tables, &MODEL_WEAPONS).expect("weapons"); // melee16
        // play150: slots are the retail weapon categories since play2 (arsenal::SLOTS: 0 melee, 1 pistol, 2 SMG); was 0 / 1.
        let g = inv.slots[1].as_ref().expect("glock");
        assert_eq!(
            (g.state.weapon.magazine_size, g.state.weapon.refire_ms),
            (12, 300)
        );
        let m = inv.slots[2].as_ref().expect("mac10");
        assert_eq!(m.state.weapon.magazine_size, 50);
        assert_eq!(m.state.weapon.trigger, TriggerType::Burst);
        let h = player_health(&assets.tables);
        assert_eq!(
            (h.maximum, h.regen_per_second, h.regen_delay_seconds),
            (1000.0, 50.0, 13.0)
        );
        let stats = ped_stats(&assets.tables);
        let civ = stats
            .get("pd_x_m_genericyoung-01")
            .expect("civilian preset");
        println!("PD_X_M_GenericYoung-01: {civ:?}; {} records", stats.len());
        assert!(civ.hit_points >= 200.0 && civ.faction.is_none());
        let gang: Vec<_> = stats.iter().filter(|(_, s)| s.faction.is_some()).collect();
        println!(
            "{} gang/police records, e.g. {:?}",
            gang.len(),
            gang.first()
        );
        assert!(!gang.is_empty());
        for (peg, tex) in FX_TEXTURES {
            if tex == crate::fx::TEX_MH_SPARSE || tex == crate::fx::TEX_MH_STAR { continue; } // play122: in no retail peg we load
            let pegs = vec![peg.to_owned()]; // play122
            let t = assets.texture(&pegs, tex).unwrap_or_else(|| panic!("{tex} in {peg}"));
            assert!(t.width >= 8 && t.rgba.len() == t.width * t.height * 4, "{tex}");
        }
        for (peg, tex) in [("p_glock21c.peg_xbox2", "glock21c_256.tga"), ("p_mac_10.peg_xbox2", "mac_10_256.tga")] {
            assert!(assets.texture(&[peg.to_owned()], tex).is_some(), "{tex}");
        }
        for c in Clip::ALL {
            // play150: the retail pistol group has no standing walk / run fire clip (GML1.xtbl: only S12, RL, SG ... have
            // 'walk fire'); anim33 added the two states and falls back to Fire. Check them on the shotgun group.
            let g = if matches!(c, Clip::FireMove | Clip::FireRun) { "s12" } else { "ps" };
            assert!(
                assets.anim(&format!("gml1_{g}_{}", c.suffix())).is_ok(),
                "{c:?}"
            );
        }
        let death = assets.anim(DEATH_CLIPS[0]).expect("death clip");
        println!("death clip {} {:.2}s", DEATH_CLIPS[0], death.duration());
        let t = NotorietyTables::load(&assets.tables).expect("notoriety");
        let mut n = Notoriety::from_tables(&t);
        n.set_detected(Faction::Police, true);
        n.add_event(Faction::Police, NotorietyEvent::CivilianKill, 0.0);
        n.tick(1.0, 0.0);
        assert_eq!(n.get_level(Faction::Police), 1);
    }

    /// gunfloor167 (#294): per clip, the weapon in the R-Hand frame (origin, barrel + grip axes), the R-HandProp local key vs bind,
    /// and the finger joints in the hand frame (does the fist close round the grip?). ps_rd = the aim reference.
    #[test]
    #[ignore]
    fn gun167_clips() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        let mir = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let rh = rig.find("R-Hand").expect("hand");
        let prop = rig.find("R-HandProp").expect("prop");
        let mask = upper_mask33(rig);
        for g in ["ps", "ak", "sh", "sm", "rp"] {
            for c in ["rd", "sd", "walk", "jog", "run", "sprint"] {
                let n = format!("gml1_{g}_{c}");
                let Ok(a) = assets.anim(&n) else { continue };
                for k in 0..2 {
                    let tt = a.duration() * k as f32 / 2.0;
                    let gl = a.sample(rig, tt);
                    let Some(w) = hand_transform(&ch, &gl, Mat4::IDENTITY, Hand::Right) else { continue };
                    let h = mir * gl[rh] * mir;
                    let wl = h.inverse() * w; // weapon in the hand frame
                    let (_, q, o) = wl.to_scale_rotation_translation();
                    let bar = wl.transform_vector3(BARREL_AXIS).normalize();
                    let grip = wl.transform_point3(Vec3::new(-0.05, 0.0, 0.0));
                    let pl = gl[rh].inverse() * gl[prop];
                    let (_, pr, pt) = pl.to_scale_rotation_translation();
                    let fj: Vec<String> = ["R-Finger1", "R-Finger11", "R-Finger2", "R-Finger21", "R-Thumb1", "R-Thumb11"].iter().filter_map(|f| { let i = rig.find(f)?; Some(format!("{} {:.3?}", &f[2..], h.inverse().transform_point3((mir * gl[i] * mir).w_axis.truncate()))) }).collect();
                    let wm = w.transform_vector3(BARREL_AXIS).normalize();
                    println!("G167 {n} t{tt:.2} weapon-in-hand o {o:.3?} q {q:.3?} barrel {bar:.2?} grip(-5cm) {grip:.3?} | prop key t {pt:.3?} rot {:.1} deg vs bind t {:.3?} | barrel model {wm:.2?} hand model {:.2?} | {}", pr.angle_between(Quat::IDENTITY).to_degrees(), rig.bones[prop].local_offset, (mir * gl[rh] * mir).w_axis.truncate(), fj.join(" "));
                }
            }
            // lowered layer over the unarmed mover clips (what the game draws)
            for (base, lay) in [("gml1_bs_sd", "sd"), ("gml1_bs_walk", "walk"), ("gml1_bs_run", "jog"), ("gml1_bs_sprint", "jog")] {
                let (Ok(b), Ok(l)) = (assets.anim(base), assets.anim(&format!("gml1_{g}_{lay}"))) else { continue };
                let bg = b.sample(rig, 0.0);
                let gl = layer_upper33(rig, &bg, &l, 0.0, &mask, 1.0);
                let Some(w) = hand_transform(&ch, &gl, Mat4::IDENTITY, Hand::Right) else { continue };
                let wm = w.transform_vector3(BARREL_AXIS).normalize();
                let lg = l.sample(rig, 0.0);
                let wl = hand_transform(&ch, &lg, Mat4::IDENTITY, Hand::Right).map(|x| x.transform_vector3(BARREL_AXIS).normalize());
                println!("G167L {g} {base}+{lay}: barrel model {wm:.2?} hand {:.2?} | clip alone barrel {wl:.2?} hand {:.2?}", (mir * gl[rh] * mir).w_axis.truncate(), (mir * lg[rh] * mir).w_axis.truncate());
            }
        }
    }

    /// fix168a (#294 diag): the held glock vs the hand in model space for the lowered stand (bs_sd + ps_sd layer) and aim (ps_rd):
    /// hand basis d (wrist->knuckles), k (pinky->index knuckle), n (finger flex side = palm), gun barrel / grip(-x) / width(y) axes
    /// in that basis, the grip-region vertex centroid vs the finger joints (does the fist close round the grip?).
    #[test]
    #[ignore]
    fn gun168_axes() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        let mir = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        for t in &rig.tags { if t.name.to_ascii_lowercase().contains("hand") { println!("G168 tag {} bone {} t {:.3?} rot {:.3?}", t.name, rig.bones[t.bone].name, t.translation, t.rotation); } }
        let glock = WeaponMesh::parse_held122("p_glock21c.smesh_xbox2", &packs.read("p_glock21c.smesh_xbox2").expect("read")).expect("glock");
        println!("G168 glock held bounds {:.3?}..{:.3?}", glock.min, glock.max);
        // grip region: local x below the slide (x < -0.015), barrel z behind the trigger guard (z < 0.03)
        let gv: Vec<Vec3> = glock.vertices.iter().map(|v| Vec3::from(v.pos)).filter(|p| p.x < -0.015 && p.z < 0.03).collect();
        let gc = gv.iter().copied().sum::<Vec3>() / gv.len().max(1) as f32;
        let (gmin, gmax) = gv.iter().fold((Vec3::splat(9.0), Vec3::splat(-9.0)), |(a, b), p| (a.min(*p), b.max(*p)));
        println!("G168 grip region {} verts centroid {gc:.3?} box {gmin:.3?}..{gmax:.3?}", gv.len());
        let mask = upper_mask33(rig);
        let b = |gl: &[Mat4], n: &str| rig.find(n).map(|i| (mir * gl[i] * mir).w_axis.truncate()).unwrap_or(Vec3::NAN);
        let poses: Vec<(String, Vec<Mat4>)> = {
            let mut v = Vec::new();
            if let (Ok(bs), Ok(sd)) = (assets.anim("gml1_bs_sd"), assets.anim("gml1_ps_sd")) { let bg = bs.sample(rig, 0.0); v.push(("stand bs_sd+ps_sd".to_string(), layer_upper33(rig, &bg, &sd, 0.0, &mask, 1.0))); }
            if let Ok(rd) = assets.anim("gml1_ps_rd") { v.push(("aim ps_rd".to_string(), rd.sample(rig, 0.0))); }
            if let Ok(w) = assets.anim("gml1_ps_walk") { v.push(("walk ps_walk".to_string(), w.sample(rig, 0.0))); }
            v
        };
        for (name, gl) in &poses {
            let Some(w) = hand_transform(&ch, gl, Mat4::IDENTITY, Hand::Right) else { continue };
            let wr = b(gl, "R-Hand"); let f1 = b(gl, "R-Finger1"); let f11 = b(gl, "R-Finger11"); let f2 = b(gl, "R-Finger2"); let f21 = b(gl, "R-Finger21");
            let th = b(gl, "R-Thumb1"); let th1 = b(gl, "R-Thumb11"); let prop = b(gl, "R-HandProp");
            let d = ((f1 + f2) * 0.5 - wr).normalize();
            let k0 = f1 - f2; let k = (k0 - d * k0.dot(d)).normalize();
            let n = d.cross(k).normalize();
            let flex = (f11 - f1) + (f21 - f2);
            let n = if flex.dot(n) < 0.0 { -n } else { n };
            let hb = |v: Vec3| Vec3::new(v.dot(d), v.dot(k), v.dot(n));
            let bar = w.transform_vector3(BARREL_AXIS).normalize(); let grip = w.transform_vector3(-Vec3::X).normalize(); let wid = w.transform_vector3(Vec3::Y).normalize();
            let o = w.w_axis.truncate(); let g = w.transform_point3(gc);
            println!("G168 {name}: model d {d:.2?} k {k:.2?} n {n:.2?} | gun axes in (d,k,n): barrel {:.2?} grip(-x) {:.2?} width(y) {:.2?}", hb(bar), hb(grip), hb(wid));
            println!("G168 {name}: rel wrist in (d,k,n) cm: handle {:.1?} prop {:.1?} gripC {:.1?} F1 {:.1?} F11 {:.1?} F2 {:.1?} F21 {:.1?} Th {:.1?} Th1 {:.1?} | barrel model {bar:.2?} grip model {grip:.2?} wrist {wr:.2?}",
                hb(o - wr) * 100.0, hb(prop - wr) * 100.0, hb(g - wr) * 100.0, hb(f1 - wr) * 100.0, hb(f11 - wr) * 100.0, hb(f2 - wr) * 100.0, hb(f21 - wr) * 100.0, hb(th - wr) * 100.0, hb(th1 - wr) * 100.0);
        }
    }

    /// fix168a (#294 diag): attach conventions. For each carried mesh: raw (engine-mirrored) bounds + weapon_handle, then for
    /// tag rotation {T^T (current), T} x handle rotation {inverse (current), forward, none}: the raw upright grip (-y) and barrel (+z)
    /// in the R-Hand basis (d wrist->knuckles, k pinky->index, n palm/flex side) for ps_rd and bs_sd+ps_sd.
    #[test]
    #[ignore]
    fn gun168_conv() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        let mir = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let tag = rig.tags.iter().find(|t| t.name.eq_ignore_ascii_case("r-hand")).expect("tag");
        let mask = upper_mask33(rig);
        let mut poses: Vec<(&str, Vec<Mat4>)> = Vec::new();
        if let Ok(rd) = assets.anim("gml1_ps_rd") { poses.push(("aim", rd.sample(rig, 0.0))); }
        if let (Ok(bs), Ok(sd)) = (assets.anim("gml1_bs_sd"), assets.anim("gml1_ps_sd")) { let bg = bs.sample(rig, 0.0); poses.push(("stand", layer_upper33(rig, &bg, &sd, 0.0, &mask, 1.0))); }
        let b = |gl: &[Mat4], n: &str| rig.find(n).map(|i| (mir * gl[i] * mir).w_axis.truncate()).unwrap_or(Vec3::NAN);
        for f in ["p_glock21c", "p_tec9", "p_mac_10", "p_colt_anaconda", "p_sniper", "p_spas_12", "p_dblb_shotgun", "p_knife", "p_batwood", "p_tire_iron", "p_rpg", "saharafalcon", "dolt45"] {
            let file = format!("{f}.smesh_xbox2");
            let Ok(d) = packs.read(&file) else { println!("G168C {f}: missing"); continue };
            let Ok(parsed) = mesh::parse(&d) else { continue };
            let Some(lod) = parsed.lods.first() else { continue };
            let g = mesh::lod_geometry(&d, lod);
            let h = weapon_tag122(&d, "weapon_handle");
            println!("G168C {f}: raw engine bounds {:.3?}..{:.3?} handle {h:.4?}", g.min, g.max);
            let Some((hp, hq)) = h else { continue };
            let m = glam::Mat3::from_diagonal(Vec3::new(-1.0, 1.0, 1.0));
            let hr = glam::Mat3::from_quat(hq);
            let hinv = m * hr.transpose() * m; // current (engine space)
            let hfwd = m * hr * m;
            let _ = hp;
            for (pn, gl) in &poses {
                let wr = b(gl, "R-Hand"); let f1 = b(gl, "R-Finger1"); let f11 = b(gl, "R-Finger11"); let f2 = b(gl, "R-Finger2"); let f21 = b(gl, "R-Finger21");
                let dd = ((f1 + f2) * 0.5 - wr).normalize();
                let k0 = f1 - f2; let k = (k0 - dd * k0.dot(dd)).normalize();
                let n = dd.cross(k).normalize();
                let n = if ((f11 - f1) + (f21 - f2)).dot(n) < 0.0 { -n } else { n };
                let hb = |v: Vec3| Vec3::new(v.dot(dd), v.dot(k), v.dot(n));
                let gp = gl[tag.bone];
                let mut line = format!("G168C {f} {pn}:");
                for (tn, tr) in [("Tt", tag.rotation.transpose()), ("T", tag.rotation)] {
                    for (hn, hm) in [("inv", hinv), ("fwd", hfwd), ("none", glam::Mat3::IDENTITY)] {
                        let w = mir * gp * Mat4::from_mat3(tr) * mir; // engine-space weapon frame (no handle)
                        let r = glam::Mat3::from_mat4(w) * hm;
                        let gr = (r * -Vec3::Y).normalize(); let br = (r * Vec3::Z).normalize();
                        line += &format!(" | {tn}/{hn} grip {:.2?} barrel {:.2?}", hb(gr), hb(br));
                    }
                }
                println!("{line}");
            }
        }
    }

    /// aim126 #144: model-space yaw (deg) of the pelvis / layer root / chest per ready clip, and the layered result.
    #[test]
    fn aim126_clip_yaws() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let rig = &ch.rig;
        let mask = upper_mask33(rig);
        let lr = (0..rig.bones.len()).find(|&i| mask[i] && rig.bones[i].parent.is_some_and(|p| !mask[p])).expect("layer root");
        let pel = rig.bones[lr].parent.unwrap();
        let yaw = |m: &Mat4| { let v = m.transform_vector3(Vec3::Z); v.x.atan2(v.z).to_degrees() };
        let names: Vec<String> = rig.bones.iter().enumerate().map(|(i, b)| format!("{i}:{}{}", b.name, if mask[i] { "*" } else { "" })).collect();
        println!("aim126 bones {}", names.join(" "));
        let fire = assets.anim("gml1_ps_rd_fire").expect("fire");
        for c in Clip::ALL {
            let Ok(a) = assets.anim(&format!("gml1_ps_{}", c.suffix())) else { continue };
            let mut line = format!("aim126 {:?} {:.2}s rootmotion {:?} ({:.2} m/s):", c, a.duration(), a.root_motion_translation, a.root_motion_translation.length() / a.duration().max(1e-3));
            for k in 0..2 {
                let t = a.duration() * k as f32 / 2.0;
                let g = a.sample(rig, t);
                let l = layer_upper33(rig, &g, &fire, 0.1, &mask, 1.0);
                let w = |gg: &[Mat4], i: usize| (gg[i].inverse() * gg[i]).w_axis.x; let _ = w;
                let hip_w = |gg: &[Mat4]| { let mut xs: Vec<f32> = rig.bones.iter().enumerate().filter(|(_, b)| b.name.to_ascii_lowercase().contains("thigh")).map(|(i, _)| gg[i].w_axis.truncate().distance(gg[pel].w_axis.truncate())).collect(); xs.truncate(2); xs };
                let arm = |gg: &[Mat4]| { let d = gg[26].w_axis.truncate() - gg[13].w_axis.truncate(); d.x.atan2(d.z).to_degrees() };
                let _ = hip_w;
                line += &format!(" [t{:.2} pel {:.0} sp {:.0}/{:.0}/{:.0} head {:.0} arm {:.0} | layered pel {:.0} sp {:.0}/{:.0}/{:.0} arm {:.0} thighL {:.0}/{:.0}]", t, yaw(&g[pel]), yaw(&g[2]), yaw(&g[5]), yaw(&g[8]), yaw(&g[17]), arm(&g), yaw(&l[pel]), yaw(&l[2]), yaw(&l[5]), yaw(&l[8]), arm(&l), yaw(&g[3]), yaw(&l[3]));
            }
            println!("{line}");
            let mut g = a.sample(rig, 0.0);
            let bd = |g: &[Mat4]| { let t = hand_transform(&ch, g, Mat4::IDENTITY, Hand::Right).unwrap(); let v = t.transform_vector3(BARREL_AXIS).normalize(); (v.x.atan2(v.z).to_degrees(), v.y.asin().to_degrees(), t.w_axis.truncate()) };
            let before = bd(&g);
            let aim = Vec3::new(0.0, 1.4, 20.0);
            aimfix126(&ch, &mut g, Mat4::IDENTITY, Hand::Right, None, aim);
            let after = bd(&g);
            let want = (aim - after.2).normalize();
            println!("aim126 aimfix {:?}: barrel yaw/pitch {:.0}/{:.0} -> {:.1}/{:.1} (want {:.1}/{:.1}) hand {:?}", c, before.0, before.1, after.0, after.1, want.x.atan2(want.z).to_degrees(), want.y.asin().to_degrees(), after.2);
        }
    }

    /// The pistol in the ready pose: the hand transform is near the body's
    /// right side at chest height and the barrel points roughly forward.
    #[test]
    fn weapon_meshes_attach_to_the_hand() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs.clone());
        let ch = sr_character::Character::assemble(&assets, "player").expect("player");
        let hands: Vec<_> = ch
            .rig
            .tags
            .iter()
            .map(|t| (t.name.clone(), t.bone))
            .collect();
        println!("rig tags: {hands:?}");
        for file in ["p_glock21c.smesh_xbox2", "p_mac_10.smesh_xbox2"] {
            let m = WeaponMesh::parse(file, &packs.read(file).expect("read")).expect("parse");
            let ext = m.max - m.min;
            println!("{file}: min {:?} max {:?}", m.min, m.max);
            println!(
                "{file}: {} verts, {} draws {:?}, extent {ext:?}",
                m.vertices.len(),
                m.draws.len(),
                m.draws
                    .iter()
                    .map(|d| d.texture.clone())
                    .collect::<Vec<_>>()
            );
            assert!(
                ext.max_element() > 0.1 && ext.max_element() < 0.8,
                "gun sized"
            );
        }
        let ready = assets.anim("gml1_ps_rd").expect("ready clip");
        let global = ready.sample(&ch.rig, 0.0);
        // Character at the origin facing +Z (model yaw 0).
        let t = hand_transform(&ch, &global, Mat4::IDENTITY, Hand::Right).expect("hand");
        let pos = t.transform_point3(Vec3::ZERO);
        let barrel = t.transform_vector3(BARREL_AXIS).normalize();
        println!(
            "hand at {pos:?}, barrel {barrel:?}, axes x {:?} y {:?} z {:?}",
            t.x_axis, t.y_axis, t.z_axis
        );
        assert!(pos.y > 0.9 && pos.y < 1.7, "hand at chest height");
        assert!(pos.z > 0.1, "hand in front of the body");
        assert!(barrel.z > 0.6, "barrel points forward: {barrel:?}");
        let glock = WeaponMesh::parse("p_glock21c.smesh_xbox2", &packs.read("p_glock21c.smesh_xbox2").expect("read")).expect("glock");
        let muzzle = t.transform_point3(glock.muzzle());
        println!("glock grip-relative bounds {:?}..{:?}, muzzle at {muzzle:?}", glock.min, glock.max);
        assert!(muzzle.z > pos.z + 0.05 && (muzzle - pos).length() < 0.35, "muzzle just in front of the hand");
    }

    /// follow122 #108: every carried weapon mesh's weapon_handle tag (dump) + glock values (VERIFIED bytes, play122).
    #[test]
    fn grip122_tags() {
        let Some(packs) = packs() else { return };
        let d = packs.read("p_glock21c.smesh_xbox2").expect("read");
        let (p, q) = weapon_tag122(&d, "weapon_handle").expect("glock handle");
        println!("grip122 glock handle {p:?} {q:?} muzzle {:?}", weapon_tag122(&d, "muzzle_flash"));
        assert!((p.y + 0.0714).abs() < 1e-3 && (q.z - 0.7091).abs() < 1e-3);
        for f in ["p_mac_10.smesh_xbox2", "p_ak47.smesh_xbox2", "p_shotgun.smesh_xbox2", "p_magnum.smesh_xbox2", "p_m16.smesh_xbox2"] {
            if let Ok(d) = packs.read(f) {
                let m = WeaponMesh::parse_held122(f, &d).ok().map(|m| (m.min, m.max));
                println!("grip122 {f}: handle {:?} bounds {m:?}", weapon_tag122(&d, "weapon_handle"));
            }
        }
    }

    /// The death clip lowers the head to the ground.
    #[test]
    fn death_clip_ends_on_the_ground() {
        let Some(packs) = packs() else { return };
        let assets = sr_character::Assets::from_packset(packs);
        let ch = sr_character::Character::assemble(&assets, "PD_X_M_GenericYoung-01").expect("ped");
        let head = ch
            .rig
            .find("head")
            .or_else(|| {
                ch.rig
                    .bones
                    .iter()
                    .position(|b| b.name.to_ascii_lowercase().contains("head"))
            })
            .expect("head bone");
        for name in DEATH_CLIPS {
            let Ok(a) = assets.anim(name) else { continue };
            let h0 = a.sample(&ch.rig, 0.0)[head].w_axis.y;
            let h1 = a.sample(&ch.rig, a.duration())[head].w_axis.y;
            println!("{name}: {:.2}s head {h0:.2} -> {h1:.2}", a.duration());
        }
        let a = assets.anim(DEATH_CLIPS[0]).expect("clip");
        let end = a.sample(&ch.rig, a.duration())[head].w_axis.y;
        assert!(end < 0.6, "head ends near the ground ({end})");
    }
}

/// melee16: the body faces the move's soft-lock direction (when it gave
/// one this frame) or keeps its facing.
fn player_face_hint(face: Option<f32>, _player: &Player) -> Option<f32> {
    face
}

/// police33: notoriety bar fill between the current star and the next (notoriety_levels.xtbl limits
/// 0/75/300/700/1200/2500; level 5 = full). The bar empties into the star below when decaying.
pub fn notoriety_fill33(points: f32) -> f32 {
    let lim = crate::police2::rules::RETAIL_LEVELS;
    for l in 0..5 {
        let (a, b) = (lim[l].point_limit, lim[l + 1].point_limit);
        if points < b {
            return ((points - a) / (b - a).max(1.0)).clamp(0.0, 1.0);
        }
    }
    1.0
}

/// play119 #59 (STILWATER_DRY119, default ON, =0 old): No_Ammo_Sound only when the magazine is empty (was on any fire error).
fn dry119_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DRY119").as_deref() != Ok("0"))
}

/// ext160 GUN160 (#294 USER s160: male pistol floats beside the hand standing + walking). The weapon sits at the r-hand tag of
/// the hand-prop bone (R-HandProp), whose pose comes from the clip keys. With the gun LOWERED the body plays the mover's
/// locomotion clips (unarmed gml1_bs_*: their R-HandProp keys are not authored for a held item) with the RELAX151 upper-body
/// layer on top (gml1_ps_*: layer_upper33 keeps the base local for bones the clip does not key) -> the prop bone is off the
/// palm by the unarmed clip's key. Fix: while the gun is lowered (no aim / ready / reload / fire / melee layer) the prop bone
/// sits at its BIND offset under the animated hand bone (as combat71 HAND71 for the SR2 holders); raised poses keep the
/// clip keys (ready / aim clips are authored for the gun). STILWATER_GUN160=0 = old, =2 = bind in every pose (evidence),
/// STILWATER_GUN160_LOG=1 = keyed vs bind offset of the prop bone (every 0.5 s).
pub(crate) fn gun160_mode() -> u32 {
    static M: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *M.get_or_init(|| std::env::var("STILWATER_GUN160").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0)) // ext160: default OFF (no effect measured: keyed == bind)
}
fn gun160(rig: &sr_anim::Rig, g: &[Mat4], raised: bool, hand: Hand, dt: f32) -> Option<Vec<Mat4>> {
    let mode = gun160_mode();
    let names: &[&str] = if hand == Hand::Left { &LEFT_HAND } else { &RIGHT_HAND };
    let tag = rig.tags.iter().find(|t| names.iter().any(|n| t.name.eq_ignore_ascii_case(n)));
    let bone = tag.map(|t| t.bone).or_else(|| names.iter().find_map(|n| rig.find(n)))?;
    let parent = rig.bones.get(bone)?.parent?;
    let (gb, gp) = (*g.get(bone)?, *g.get(parent)?);
    let bind = gp * Mat4::from_translation(rig.bones[bone].local_offset);
    thread_local! { static T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *LOG.get_or_init(|| std::env::var("STILWATER_GUN160_LOG").is_ok_and(|v| v.trim() == "1")) {
        let due = T.with(|t| { let n = t.get() + dt; if n >= 0.5 { t.set(0.0); true } else { t.set(n); false } });
        if due {
            let k = gp.inverse() * gb;
            let (_, kr, kt) = k.to_scale_rotation_translation();
            log::info!("gun160: raised {raised} mode {mode} prop {} parent {} keyed local t {:.3?} (|{:.3}|) rot {:.1} deg | bind t {:.3?} | keyed-bind world {:.3} m",
                rig.bones[bone].name, rig.bones[parent].name, kt, kt.length(), kr.angle_between(Quat::IDENTITY).to_degrees(),
                rig.bones[bone].local_offset, gb.w_axis.truncate().distance(bind.w_axis.truncate()));
        }
    }
    if mode == 0 || (raised && mode != 2) { return None; }
    let mut out = g.to_vec();
    out[bone] = bind;
    Some(out)
}
/// ext160 GUN160 evidence (STILWATER_GUN160_LOG=1, every 0.5 s): weapon origin vs the DRAWN right hand (entities pose + model).
fn gun160_log(rig: &sr_anim::Rig, entities: &crate::entities::Entities, t: Mat4, shown: Mat4, g: &[Mat4], changed: bool, dt: f32) {
    static LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*LOG.get_or_init(|| std::env::var("STILWATER_GUN160_LOG").is_ok_and(|v| v.trim() == "1")) { return; }
    thread_local! { static T: std::cell::Cell<f32> = const { std::cell::Cell::new(0.0) }; }
    if !T.with(|c| { let n = c.get() + dt; if n >= 0.5 { c.set(0.0); true } else { c.set(n); false } }) { return; }
    let Some(rh) = rig.find("R-Hand") else { return };
    let mir = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let comb = g.get(rh).map(|m| (shown * mir * *m * mir).w_axis.truncate());
    let drawn = entities.player_global().and_then(|d| d.get(rh)).map(|m| (entities.player_model() * mir * *m * mir).w_axis.truncate());
    let w = t.w_axis.truncate();
    log::info!("gun160 pos: changed {changed} weapon {w:.2} combat-hand {comb:.2?} drawn-hand {drawn:.2?} | weapon-drawn {:.3?} m | shown-vs-entities model {:.3} m",
        drawn.map(|d| w.distance(d)), shown.w_axis.truncate().distance(entities.player_model().w_axis.truncate()));
}
