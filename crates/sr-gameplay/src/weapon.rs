// SPDX-License-Identifier: Apache-2.0
//! Weapon definitions, deterministic firing, spread, reload, and damage.
//!
//! The table values are verified. The ray callback and timing policy are
//! engine seams: collision, actor identity, projectile simulation, and reload
//! animation events remain outside this crate.

use glam::Vec3;
use sr_tables::{Element, TableSet};
use std::collections::BTreeMap;
use thiserror::Error;

fn s(e: &Element, p: &str) -> String {
    e.text_at(p).unwrap_or_default().to_string()
}
fn os(e: &Element, p: &str) -> Option<String> {
    e.text_at(p).map(str::to_string)
}
fn f(e: &Element, p: &str, d: f32) -> f32 {
    e.f32_at(p).unwrap_or(d)
}
fn u(e: &Element, p: &str, d: u32) -> u32 {
    e.i64_at(p).and_then(|n| u32::try_from(n).ok()).unwrap_or(d)
}
fn first_f(e: &Element, paths: &[&str], d: f32) -> f32 {
    paths.iter().find_map(|p| e.f32_at(p)).unwrap_or(d)
}
fn first_s(e: &Element, paths: &[&str]) -> Option<String> {
    paths.iter().find_map(|p| e.text_at(p).map(str::to_string))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WeaponClass {
    Pistol,
    Smg,
    Rifle,
    Shotgun,
    Thrown,
    Projectile,
    Melee,
    Bat,
    Knife,
    Rpg,
    Special,
    Unknown,
}

impl WeaponClass {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "pistol" => Self::Pistol,
            "smg" => Self::Smg,
            "rifle" => Self::Rifle,
            "shotgun" => Self::Shotgun,
            "thrown" => Self::Thrown,
            "projectile" => Self::Projectile,
            "melee" => Self::Melee,
            "bat" => Self::Bat,
            "knife" => Self::Knife,
            "rpg" | "rocket" => Self::Rpg,
            "special" => Self::Special,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriggerType {
    Single,
    Burst,
    Automatic,
    Charge,
    Unknown,
}
impl TriggerType {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "single" => Self::Single,
            "burst" => Self::Burst,
            "automatic" | "auto" => Self::Automatic,
            "charge" => Self::Charge,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmmoType {
    Bullet,
    Projectile,
    Thrown,
    Melee,
    Unknown,
}
impl AmmoType {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "bullet" => Self::Bullet,
            "projectile" => Self::Projectile,
            "thrown" => Self::Thrown,
            "melee" => Self::Melee,
            _ => Self::Unknown,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpreadMovement {
    pub crouch: f32,
    pub walk: f32,
    pub run: f32,
    pub sprint: f32,
    pub vehicle: f32,
    pub fine_aim: f32,
}
impl Default for SpreadMovement {
    fn default() -> Self {
        Self {
            crouch: 1.0,
            walk: 1.0,
            run: 1.0,
            sprint: 1.0,
            vehicle: 1.0,
            fine_aim: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TargetMovement {
    pub walk: f32,
    pub run: f32,
    pub sprint: f32,
    pub vehicle: f32,
}
impl Default for TargetMovement {
    fn default() -> Self {
        Self {
            walk: 1.0,
            run: 1.0,
            sprint: 1.0,
            vehicle: 1.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpreadDef {
    pub min_degrees: f32,
    pub max_degrees: f32,
    pub shots_to_max: f32,
    pub recovery_ms: f32,
    pub movement: SpreadMovement,
    pub target_movement: TargetMovement,
    pub dynamic_movement: SpreadMovement,
}
impl Default for SpreadDef {
    fn default() -> Self {
        Self {
            min_degrees: 0.0,
            max_degrees: 0.0,
            shots_to_max: 1.0,
            recovery_ms: 0.0,
            movement: SpreadMovement::default(),
            target_movement: TargetMovement::default(),
            dynamic_movement: SpreadMovement::default(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectileDef {
    pub model: String,
    pub speed: f32,
    pub fuse_ms: f32,
    pub mass: f32,
    pub linear_damp: f32,
    pub angular_damp: f32,
    pub restitution: f32,
    pub friction: f32,
    pub angular_velocity: Vec3,
    pub collision_sound: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MeleeAttackSet {
    pub attacks: BTreeMap<String, String>,
}
impl MeleeAttackSet {
    fn from_record(record: &Element) -> Self {
        let mut attacks = BTreeMap::new();
        if let Some(node) = record.path("MeleeAttacks") {
            for child in &node.children {
                if !child.text.is_empty() {
                    attacks.insert(child.name.clone(), child.text.clone());
                }
            }
        }
        Self { attacks }
    }
    pub fn animation(&self, stance: &str) -> Option<&str> {
        self.attacks.get(stance).map(String::as_str)
    }
}

/// A fully typed `<Weapon>` record from `weapons.xtbl`.
#[derive(Clone, Debug, PartialEq)]
pub struct Weapon {
    pub name: String,
    pub class_name: String,
    pub class: WeaponClass,
    pub category: String,
    pub trigger_name: String,
    pub trigger: TriggerType,
    pub ammo_type_name: String,
    pub ammo_type: AmmoType,
    pub animation_group: String,
    pub magazine_size: u32,
    pub max_rounds: u32,
    pub range_max_m: f32,
    pub ai_range_max_m: f32,
    pub sound_radius_m: f32,
    pub tracer_frequency: u32,
    pub refire_ms: u32,
    pub npc_refire_ms: Option<(u32, u32)>,
    pub damage_max_npc: f32,
    pub damage_max_player: f32,
    pub damage_min_npc: Option<f32>,
    pub damage_min_player: Option<f32>,
    pub damage_max_dist_m: Option<f32>,
    pub damage_min_dist_m: Option<f32>,
    pub fire_cone_angle_deg: f32,
    pub shots_per_round: u32,
    pub player_spread: SpreadDef,
    pub npc_spread: SpreadDef,
    pub explosion: Option<String>,
    pub underwater_explosion: Option<String>,
    pub projectile: Option<ProjectileDef>,
    pub ragdoll_force_shoot: f32,
    pub object_bullet_hit_impulse: f32,
    pub vehicle_damage_scale: f32,
    pub anchored_melee_scale: f32,
    pub fire_sound: String,
    pub reload_sound: String,
    pub dry_fire_sound: String,
    pub flags: Vec<String>,
    pub melee_attacks: MeleeAttackSet,
}

impl Default for Weapon {
    fn default() -> Self {
        Self {
            name: String::new(),
            class_name: String::new(),
            class: WeaponClass::Unknown,
            category: String::new(),
            trigger_name: String::new(),
            trigger: TriggerType::Unknown,
            ammo_type_name: String::new(),
            ammo_type: AmmoType::Unknown,
            animation_group: String::new(),
            magazine_size: 0,
            max_rounds: 0,
            range_max_m: 0.0,
            ai_range_max_m: 0.0,
            sound_radius_m: 0.0,
            tracer_frequency: 0,
            refire_ms: 0,
            npc_refire_ms: None,
            damage_max_npc: 0.0,
            damage_max_player: 0.0,
            damage_min_npc: None,
            damage_min_player: None,
            damage_max_dist_m: None,
            damage_min_dist_m: None,
            fire_cone_angle_deg: 0.0,
            shots_per_round: 1,
            player_spread: SpreadDef::default(),
            npc_spread: SpreadDef::default(),
            explosion: None,
            underwater_explosion: None,
            projectile: None,
            ragdoll_force_shoot: 0.0,
            object_bullet_hit_impulse: 0.0,
            vehicle_damage_scale: 1.0,
            anchored_melee_scale: 1.0,
            fire_sound: String::new(),
            reload_sound: String::new(),
            dry_fire_sound: String::new(),
            flags: Vec::new(),
            melee_attacks: MeleeAttackSet::default(),
        }
    }
}

impl Weapon {
    pub fn from_record(r: &Element) -> Self {
        let class_name = s(r, "Weapon_Class");
        let trigger_name = s(r, "Trigger_Type");
        let ammo_type_name = s(r, "Ammo_Type");
        let mut out = Self {
            name: s(r, "Name"),
            class: WeaponClass::parse(&class_name),
            class_name,
            category: s(r, "Category"),
            trigger_name: trigger_name.clone(),
            trigger: TriggerType::parse(&trigger_name),
            ammo_type_name: ammo_type_name.clone(),
            ammo_type: AmmoType::parse(&ammo_type_name),
            animation_group: s(r, "Animation_Group"),
            magazine_size: u(r, "Magazine_Size", 0),
            max_rounds: u(r, "Max_Rounds", 0),
            range_max_m: f(r, "Range_Max", 0.0),
            ai_range_max_m: f(r, "AI_Range_Max", 0.0),
            sound_radius_m: f(r, "Sound_Radius", 0.0),
            tracer_frequency: u(r, "Tracer_Frequency", 0),
            refire_ms: u(r, "Refire_Delay", 0),
            npc_refire_ms: r
                .path("npc_refire_delay")
                .map(|n| (u(n, "min", 0), u(n, "max", 0))),
            damage_max_npc: f(r, "Damage_Max/NPC_Damage", 0.0),
            damage_max_player: f(r, "Damage_Max/Player_Damage", 0.0),
            damage_min_npc: r.f32_at("Damage_Min/NPC_Damage"),
            damage_min_player: r.f32_at("Damage_Min/Player_Damage"),
            damage_max_dist_m: r.f32_at("Damage_Max_Dist"),
            damage_min_dist_m: r.f32_at("Damage_Min_Dist"),
            fire_cone_angle_deg: f(r, "Fire_Cone_Angle", 0.0),
            shots_per_round: u(r, "Shots_Per_Round", 1).max(1),
            player_spread: parse_spread(r.path("PlayerWeaponSpread"), false),
            npc_spread: parse_spread(r.path("NPCWeaponSpread"), true),
            explosion: os(r, "Explosion"),
            underwater_explosion: os(r, "Underwater_Explosion"),
            projectile: parse_projectile(r.path("Projectile_Info")),
            ragdoll_force_shoot: f(r, "Ragdoll_Force_Shoot", 0.0),
            object_bullet_hit_impulse: f(r, "Object_Bullet_Hit_Impulse_Magnitude", 0.0),
            vehicle_damage_scale: f(r, "Vehicle_Damage_Scale", 1.0),
            anchored_melee_scale: f(r, "melee_damage_to_anchored_scaler", 1.0),
            fire_sound: s(r, "Fire_Sound"),
            reload_sound: s(r, "Reload_Sound"),
            dry_fire_sound: s(r, "No_Ammo_Sound"),
            flags: r.list_at("Flags", "Flag"),
            melee_attacks: MeleeAttackSet::from_record(r),
            ..Self::default()
        };
        if out.magazine_size == 0
            && matches!(
                out.ammo_type,
                AmmoType::Bullet | AmmoType::Projectile | AmmoType::Thrown
            )
        {
            out.magazine_size = 1;
        }
        out
    }

    pub fn load_all(tables: &TableSet) -> sr_tables::table::Result<Vec<Self>> {
        Ok(tables
            .get("weapons")?
            .records()
            .iter()
            .map(Self::from_record)
            .collect())
    }

    pub fn load_map(tables: &TableSet) -> sr_tables::table::Result<BTreeMap<String, Self>> {
        Ok(Self::load_all(tables)?
            .into_iter()
            .map(|w| (w.name.to_ascii_lowercase(), w))
            .collect())
    }

    pub fn is_melee(&self) -> bool {
        matches!(self.ammo_type, AmmoType::Melee)
    }
    pub fn is_projectile(&self) -> bool {
        matches!(self.ammo_type, AmmoType::Projectile | AmmoType::Thrown)
    }
}

fn parse_spread(node: Option<&Element>, npc: bool) -> SpreadDef {
    let Some(n) = node else {
        return SpreadDef::default();
    };
    let root = n.path("SpreadMinMax").unwrap_or(n);
    let dyns = n.path("SpreadDynamics");
    let dyn_mult = dyns.and_then(|d| d.path("SpreadDynamicMultipliers"));
    let movement =
        |p: &str, d: f32| first_f(root, &[&format!("SpreadMovementMultipliers/{p}"), p], d);
    let dynamic = |p: &str, d: f32| dyn_mult.map(|x| f(x, p, d)).unwrap_or(d);
    let target = |p: &str| {
        first_f(
            root,
            &[&format!("SpreadTargetMovementMultipliers/{p}"), p],
            1.0,
        )
    };
    SpreadDef {
        min_degrees: first_f(
            root,
            &[if npc {
                "NPC_Spread_Min"
            } else {
                "Player_Spread_Min"
            }],
            0.0,
        ),
        max_degrees: first_f(
            root,
            &[if npc {
                "NPC_Spread_Max"
            } else {
                "Player_Spread_Max"
            }],
            0.0,
        ),
        shots_to_max: dyns
            .map(|d| {
                first_f(
                    d,
                    &[if npc {
                        "NPC_To_Spread_Max"
                    } else {
                        "Player_To_Spread_Max"
                    }],
                    1.0,
                )
            })
            .unwrap_or(1.0)
            .max(1.0),
        recovery_ms: dyns
            .map(|d| {
                first_f(
                    d,
                    &[if npc {
                        "NPC_To_Spread_Min"
                    } else {
                        "Player_To_Spread_Min"
                    }],
                    0.0,
                )
            })
            .unwrap_or(0.0)
            .max(0.0),
        movement: SpreadMovement {
            crouch: movement("Movement_Multiplier_Crouch", 1.0),
            walk: movement("Movement_Multiplier_Walk", 1.0),
            run: movement("Movement_Multiplier_Run", 1.0),
            sprint: movement("Movement_Multiplier_Sprint", 1.0),
            vehicle: movement("Movement_Multiplier_Vehicle", 1.0),
            fine_aim: movement("Movement_Multiplier_Fine_Aim", 1.0),
        },
        target_movement: TargetMovement {
            walk: target("Target_Movement_Multiplier_Walk"),
            run: target("Target_Movement_Multiplier_Run"),
            sprint: target("Target_Movement_Multiplier_Sprint"),
            vehicle: target("Target_Movement_Multiplier_Vehicle"),
        },
        dynamic_movement: SpreadMovement {
            crouch: dynamic("Movement_Multiplier_Crouch", 1.0),
            walk: dynamic("Movement_Multiplier_Walk", 1.0),
            run: dynamic("Movement_Multiplier_Run", 1.0),
            sprint: dynamic("Movement_Multiplier_Sprint", 1.0),
            vehicle: dynamic("Movement_Multiplier_Vehicle", 1.0),
            fine_aim: 1.0,
        },
    }
}

fn parse_projectile(node: Option<&Element>) -> Option<ProjectileDef> {
    let n = node?;
    let av = n.path("Angular_Velocity");
    Some(ProjectileDef {
        model: s(n, "Model"),
        speed: f(n, "Speed", 0.0),
        fuse_ms: f(n, "Fuse_Time", 0.0),
        mass: f(n, "Mass", 0.0),
        linear_damp: f(n, "Linear_Damp", 0.0),
        angular_damp: f(n, "Angular_Damp", 0.0),
        restitution: f(n, "Restitution", 0.0),
        friction: f(n, "Friction", 0.0),
        angular_velocity: Vec3::new(
            av.map(|v| f(v, "X", 0.0)).unwrap_or(0.0),
            av.map(|v| f(v, "Y", 0.0)).unwrap_or(0.0),
            av.map(|v| f(v, "Z", 0.0)).unwrap_or(0.0),
        ),
        collision_sound: first_s(n, &["Collision_Sound/Foley_Name", "Foley_Name"])
            .unwrap_or_default(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageTarget {
    Npc,
    Player,
    Vehicle,
    Object,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    None,
    Target,
    World,
    Object,
    Vehicle,
    Projectile,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub kind: HitKind,
    pub target: DamageTarget,
    pub position: Vec3,
    pub normal: Vec3,
    pub distance: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub kind: HitKind,
    pub target: DamageTarget,
    pub position: Vec3,
    pub normal: Vec3,
    pub distance: f32,
    pub damage: f32,
    pub pellet: u32,
}
impl Hit {
    pub fn none() -> Self {
        Self {
            kind: HitKind::None,
            target: DamageTarget::Npc,
            position: Vec3::ZERO,
            normal: Vec3::ZERO,
            distance: 0.0,
            damage: 0.0,
            pellet: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReloadState {
    Ready,
    Reloading,
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub enum FireError {
    #[error("weapon is reloading")]
    Reloading,
    #[error("weapon is rate limited")]
    RateLimited,
    #[error("magazine is empty")]
    EmptyMagazine,
    #[error("fire direction is zero or non-finite")]
    InvalidDirection,
}

pub type RayFn<'a> = &'a dyn Fn(Vec3, Vec3, f32) -> Option<RayHit>;

/// Mutable deterministic state for one equipped weapon.
#[derive(Clone, Debug)]
pub struct WeaponState {
    pub weapon: Weapon,
    pub magazine: u32,
    pub reserve: u32,
    pub reload: ReloadState,
    pub clock_seconds: f32,
    pub next_fire_seconds: f32,
    pub spread_state: f32,
    pub movement_multiplier: f32,
    pub target_movement_multiplier: f32,
    pub fine_aim: bool,
    pub shot_counter: u64,
}

impl WeaponState {
    pub fn new(weapon: &Weapon, reserve: u32) -> Self {
        Self {
            weapon: weapon.clone(),
            magazine: weapon.magazine_size,
            reserve: reserve.min(weapon.max_rounds),
            reload: ReloadState::Ready,
            clock_seconds: 0.0,
            next_fire_seconds: 0.0,
            spread_state: 0.0,
            movement_multiplier: 1.0,
            target_movement_multiplier: 1.0,
            fine_aim: false,
            shot_counter: 0,
        }
    }
    pub fn weapon(&self) -> &Weapon {
        &self.weapon
    }
    pub fn advance(&mut self, dt_seconds: f32) {
        let dt = dt_seconds.max(0.0);
        self.clock_seconds += dt;
        let ms = self.weapon.player_spread.recovery_ms;
        if ms > 0.0 {
            self.spread_state = (self.spread_state - dt * 1000.0 / ms).max(0.0);
        }
    }
    pub fn set_movement(&mut self, multiplier: f32) {
        self.movement_multiplier = multiplier.max(0.0);
    }
    pub fn set_target_movement(&mut self, multiplier: f32) {
        self.target_movement_multiplier = multiplier.max(0.0);
    }
    pub fn set_fine_aim(&mut self, enabled: bool) {
        self.fine_aim = enabled;
    }
    pub fn begin_reload(&mut self) -> bool {
        if self.reload == ReloadState::Ready
            && self.magazine < self.weapon.magazine_size
            && self.reserve > 0
        {
            self.reload = ReloadState::Reloading;
            true
        } else {
            false
        }
    }
    pub fn commit_reload(&mut self) -> u32 {
        if self.reload != ReloadState::Reloading {
            return 0;
        }
        let n = (self.weapon.magazine_size.saturating_sub(self.magazine)).min(self.reserve);
        self.magazine += n;
        self.reserve -= n;
        self.reload = ReloadState::Ready;
        n
    }
    pub fn cancel_reload(&mut self) {
        self.reload = ReloadState::Ready;
    }
    pub fn add_reserve(&mut self, rounds: u32) {
        self.reserve = self
            .reserve
            .saturating_add(rounds)
            .min(self.weapon.max_rounds);
    }

    /// Fire one deterministic logical shot. For a shotgun, this returns the
    /// nearest/first pellet; use `fire_all` when every pellet is needed.
    pub fn fire(
        &mut self,
        origin: Vec3,
        direction: Vec3,
        ray_fn: RayFn<'_>,
    ) -> Result<Hit, FireError> {
        self.fire_all(origin, direction, ray_fn).map(|mut hits| {
            hits.drain(..)
                .find(|h| h.kind != HitKind::None)
                .unwrap_or_else(Hit::none)
        })
    }

    pub fn fire_all(
        &mut self,
        origin: Vec3,
        direction: Vec3,
        ray_fn: RayFn<'_>,
    ) -> Result<Vec<Hit>, FireError> {
        if self.reload == ReloadState::Reloading {
            return Err(FireError::Reloading);
        }
        if self.clock_seconds < self.next_fire_seconds {
            return Err(FireError::RateLimited);
        }
        let forward = direction.normalize_or_zero();
        if !forward.is_finite() || forward.length_squared() < 0.5 {
            return Err(FireError::InvalidDirection);
        }
        if !self.weapon.is_melee() && self.weapon.magazine_size > 0 && self.magazine == 0 {
            return Err(FireError::EmptyMagazine);
        }
        if !self.weapon.is_melee() && self.weapon.magazine_size > 0 {
            self.magazine -= 1;
        }
        self.next_fire_seconds = self.clock_seconds + self.weapon.refire_ms as f32 / 1000.0;
        // play129 #136 SPREAD129 (STILWATER_SPREAD129=0 = old): the shot uses the CURRENT spread, the bloom grows after it
        // (old grew first: a single pistol tap used 0.1 + 1.9/3 = 0.73 deg instead of Player_Spread_Min 0.1). Order GUESSED.
        let grow = 1.0 / self.weapon.player_spread.shots_to_max.max(1.0);
        let spread129 = std::env::var("STILWATER_SPREAD129").map_or(true, |v| v.trim() != "0");
        if !spread129 {
            self.spread_state = (self.spread_state + grow).min(1.0);
        }
        let count = self.weapon.shots_per_round.max(1);
        let mut hits = Vec::with_capacity(count as usize);
        for pellet in 0..count {
            let dir = self.sample_direction(forward, pellet);
            let range = self.weapon.range_max_m.max(0.0);
            let hit = ray_fn(origin, dir, range)
                .map(|r| self.make_hit(r, pellet))
                .unwrap_or_else(|| Hit {
                    kind: HitKind::None,
                    target: DamageTarget::Npc,
                    position: origin + dir * range,
                    normal: Vec3::ZERO,
                    distance: range,
                    damage: 0.0,
                    pellet,
                });
            hits.push(hit);
        }
        if spread129 {
            self.spread_state = (self.spread_state + grow).min(1.0); // play129
        }
        self.shot_counter = self.shot_counter.wrapping_add(1);
        Ok(hits)
    }

    fn make_hit(&self, ray: RayHit, pellet: u32) -> Hit {
        Hit {
            kind: ray.kind,
            target: ray.target,
            position: ray.position,
            normal: ray.normal,
            distance: ray.distance.max(0.0),
            damage: self.damage_at(ray.distance, ray.target),
            pellet,
        }
    }
    pub fn damage_at(&self, distance: f32, target: DamageTarget) -> f32 {
        let max = match target {
            DamageTarget::Player => self.weapon.damage_max_player,
            _ => self.weapon.damage_max_npc,
        };
        let min = match target {
            DamageTarget::Player => self.weapon.damage_min_player.unwrap_or(max),
            _ => self.weapon.damage_min_npc.unwrap_or(max),
        };
        let mut value = match (self.weapon.damage_max_dist_m, self.weapon.damage_min_dist_m) {
            (Some(a), Some(b)) if b > a => {
                max + (min - max) * ((distance - a) / (b - a)).clamp(0.0, 1.0)
            }
            _ => max,
        };
        if target == DamageTarget::Vehicle {
            value *= self.weapon.vehicle_damage_scale;
        }
        value.max(0.0)
    }
    pub fn current_spread_degrees(&self) -> f32 {
        let d = &self.weapon.player_spread;
        let mut angle = d.min_degrees + (d.max_degrees - d.min_degrees) * self.spread_state;
        angle *= self.movement_multiplier;
        if self.fine_aim {
            angle *= d.movement.fine_aim;
        }
        angle.max(0.0)
    }

    fn sample_direction(&self, forward: Vec3, pellet: u32) -> Vec3 {
        let angle = self.current_spread_degrees().to_radians();
        let cone = self.weapon.fire_cone_angle_deg.to_radians();
        let radius = angle.max(cone * 0.5);
        if radius <= 1.0e-6 {
            return forward;
        }
        let n = self
            .shot_counter
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(pellet as u64 + 1);
        let phase = ((splitmix64(n) as f64 / u64::MAX as f64) * std::f64::consts::TAU) as f32;
        let radial =
            ((splitmix64(n.wrapping_add(1)) as f64 / u64::MAX as f64).sqrt() as f32) * radius;
        let basis = if forward.y.abs() > 0.95 {
            Vec3::X
        } else {
            forward.cross(Vec3::Y).normalize_or_zero()
        };
        let side = forward.cross(basis).normalize_or_zero();
        (forward * radial.cos() + (basis * phase.cos() + side * phase.sin()) * radial.sin())
            .normalize_or_zero()
    }
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
