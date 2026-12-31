// SPDX-License-Identifier: Apache-2.0
use glam::Vec3;
use sr_tables::{Element, Table, TableError, TableSet};
use std::sync::Arc;

/// Damage categories accepted by or applied by a level object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DamageMask {
    pub all: bool,
    pub none: bool,
    pub bullets: bool,
    pub cars: bool,
    pub explosions: bool,
    pub level_objects: bool,
    pub melee: bool,
    pub other: Vec<String>,
}

impl DamageMask {
    fn from_element(e: Option<&Element>) -> Self {
        let mut out = Self::default();
        let Some(e) = e else { return out };
        for child in &e.children {
            let value = child.text.trim().to_ascii_lowercase();
            match value.as_str() {
                "all" => out.all = true,
                "none" => out.none = true,
                "bullets" | "bullet" => out.bullets = true,
                "cars" | "car" | "vehicles" | "vehicle" => out.cars = true,
                "explosions" | "explosion" => out.explosions = true,
                "level objects" | "level_objects" | "levelobjects" => out.level_objects = true,
                "melee" => out.melee = true,
                _ if !value.is_empty() => out.other.push(child.text.clone()),
                _ => {}
            }
        }
        out
    }

    pub fn accepts(&self, source: DamageSource) -> bool {
        if self.none { return false; }
        if self.all { return true; }
        match source {
            DamageSource::Bullet => self.bullets,
            DamageSource::Car => self.cars,
            DamageSource::Explosion => self.explosions,
            DamageSource::LevelObject => self.level_objects,
            DamageSource::Melee => self.melee,
            DamageSource::Other => !self.other.is_empty(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DamageSource { Bullet, Car, Explosion, LevelObject, Melee, Other }

/// Named flags from `level_objects.xtbl`, kept as strings and with convenience
/// accessors so unknown future flags survive a parse unchanged.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectFlags {
    pub names: Vec<String>,
}

impl ObjectFlags {
    fn from_element(e: Option<&Element>) -> Self {
        let mut names: Vec<String> = e.map(|x| x.children.iter().map(|c| c.text.clone()).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
        names.sort_unstable_by_key(|s| s.to_ascii_lowercase());
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        Self { names }
    }
    pub fn contains(&self, name: &str) -> bool { self.names.iter().any(|v| v.eq_ignore_ascii_case(name)) }
    pub fn disappears_on_death(&self) -> bool { self.contains("disappear_on_death") }
    pub fn ignores_bullet_collision(&self) -> bool { self.contains("ignore_bullet_collision") }
    pub fn bullets_penetrate(&self) -> bool { self.contains("bullets_penetrate") }
    pub fn non_walkable(&self) -> bool { self.contains("non_walkable") }
    pub fn camera_collide(&self) -> bool { self.contains("camera_collide") }
    pub fn vehicle_camera_collide(&self) -> bool { self.contains("vehicle_camera_collide") }
    pub fn ignore_human_collision(&self) -> bool { self.contains("ignore_human_collision") }
}

#[derive(Clone, Debug, Default)]
pub struct AnchorDef {
    pub dislodge_on_death: bool,
    pub dislodge_hitpoints: Option<f32>,
    pub dislodged_by: DamageMask,
    pub dislodge_effect: Option<String>,
    pub coins_released: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct CollisionSound {
    pub foleys: Vec<String>,
    pub min_speed: Option<f32>,
    pub max_speed: Option<f32>,
    pub min_pitch: Option<f32>,
    pub max_pitch: Option<f32>,
    pub vehicle_impact_volume: Option<f32>,
    pub object_mass_volume: Option<f32>,
    pub frequency: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct ActionEmitterSet {
    pub action: String,
    pub start: Vec<String>,
    pub loop_emitters: Vec<String>,
    pub end: Vec<String>,
}

/// Typed `level_objects.xtbl` record.  Fields are optional when the record
/// omits them; the engine's table defaults are not silently invented here.
#[derive(Clone, Debug, Default)]
pub struct LevelObjectDef {
    pub name: String,
    pub hitpoints: Option<f32>,
    pub damaged_by: DamageMask,
    pub applies_damage_to: DamageMask,
    pub weight_lbs: Option<f32>,
    pub material: Option<String>,
    pub friction: Option<f32>,
    pub restitution: Option<f32>,
    pub angular_damping: Option<f32>,
    pub linear_damping: Option<f32>,
    pub lifetime_seconds: Option<f32>,
    pub movable_by_humans: bool,
    pub vehicle_obstacle: bool,
    pub buoyancy_modifier: Option<f32>,
    pub water_linear_drag_modifier: Option<f32>,
    pub water_angular_drag_modifier: Option<f32>,
    pub anchored: Option<AnchorDef>,
    pub collision_sound: Option<CollisionSound>,
    pub death_effect: Option<String>,
    pub death_explosion: Option<String>,
    pub flags: ObjectFlags,
    pub action_emitters: Vec<ActionEmitterSet>,
    pub center_of_mass: Vec3,
    pub corpse_center_of_mass: Vec3,
}

fn text(e: &Element, path: &str) -> Option<String> { e.text_at(path).map(str::to_owned) }
fn f32v(e: &Element, path: &str) -> Option<f32> { e.f32_at(path) }
fn vec3(e: &Element, path: &str) -> Vec3 {
    let x = e.f32_at(&format!("{path}/X")).unwrap_or(0.0);
    let y = e.f32_at(&format!("{path}/Y")).unwrap_or(0.0);
    let z = e.f32_at(&format!("{path}/Z")).unwrap_or(0.0);
    Vec3::new(x, y, z)
}

impl LevelObjectDef {
    pub fn from_record(e: &Element) -> Self {
        let anchored = e.child_ci("Anchored").map(|a| AnchorDef {
            dislodge_on_death: a.bool_at("Dislodge_On_Death").unwrap_or(false),
            dislodge_hitpoints: a.f32_at("Dislodge_Hitpoints"),
            dislodged_by: DamageMask::from_element(a.path("Dislodged_By")),
            dislodge_effect: text(a, "Dislodge_Effect"),
            coins_released: a.i64_at("Coins_Released"),
        });
        let collision_sound = e.child_ci("Collision_Sound").map(|c| CollisionSound {
            foleys: c.path("Collision_Foleys").map(|f| f.children.iter().filter_map(|x| (!x.text.is_empty()).then(|| x.text.clone())).collect()).unwrap_or_default(),
            min_speed: f32v(c, "Min_Speed"), max_speed: f32v(c, "Max_Speed"),
            min_pitch: f32v(c, "Min_Pitch"), max_pitch: f32v(c, "Max_Pitch"),
            vehicle_impact_volume: f32v(c, "VehicleIVS"), object_mass_volume: f32v(c, "ObjectMVS"),
            frequency: f32v(c, "Frequency"),
        });
        let action_emitters = e.path("Action_Emitter_Sets").map(|sets| {
            sets.children.iter().map(|set| ActionEmitterSet {
                action: set.text_at("Action").unwrap_or_else(|| set.text_at("Name").unwrap_or("")).to_owned(),
                start: list_text(set, &["Start", "Start_Emitters", "Start_Emitter_Set"]),
                loop_emitters: list_text(set, &["Loop", "Loop_Emitters", "Loop_Emitter_Set"]),
                end: list_text(set, &["End", "End_Emitters", "End_Emitter_Set"]),
            }).filter(|s| !s.action.is_empty() || !s.start.is_empty() || !s.loop_emitters.is_empty() || !s.end.is_empty()).collect()
        }).unwrap_or_default();
        Self {
            name: text(e, "Name").unwrap_or_default(), hitpoints: f32v(e, "Hitpoints"),
            damaged_by: DamageMask::from_element(e.path("Damaged_By")),
            applies_damage_to: DamageMask::from_element(e.path("Applies_Damage_To")),
            weight_lbs: f32v(e, "Weight"), material: text(e, "Material"), friction: f32v(e, "Friction"),
            restitution: f32v(e, "Restitution"), angular_damping: f32v(e, "Angular_Damping"),
            linear_damping: f32v(e, "Linear_Damping"), lifetime_seconds: f32v(e, "Lifetime_seconds"),
            movable_by_humans: e.bool_at("Movable_By_Humans").unwrap_or(false),
            vehicle_obstacle: e.bool_at("Vehicle_Obstacle").unwrap_or(false),
            buoyancy_modifier: f32v(e, "Buoyancy_Modifier"), water_linear_drag_modifier: f32v(e, "Water_Linear_Drag_Modifier"),
            water_angular_drag_modifier: f32v(e, "Water_Angular_Drag_Modifier"), anchored, collision_sound,
            death_effect: text(e, "Death_Effect"), death_explosion: text(e, "Death_Explosion"),
            flags: ObjectFlags::from_element(e.path("Flags")), action_emitters,
            center_of_mass: vec3(e, "center_of_mass/com_offset"), corpse_center_of_mass: vec3(e, "center_of_mass/com_offset_corpse"),
        }
    }
}

fn list_text(e: &Element, names: &[&str]) -> Vec<String> {
    names.iter().find_map(|name| e.child_ci(name)).map(|v| v.children.iter().filter_map(|c| (!c.text.is_empty()).then(|| c.text.clone())).collect()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickupKind { Health, Weapon, Ammo, Cash, Respect, Collectible, Unknown }

#[derive(Clone, Debug, Default)]
pub struct PickupParams {
    pub kind: Option<PickupKind>,
    pub respawn_seconds: Option<f32>,
    pub value: Option<i64>,
    pub source_name: String,
    pub classification_is_heuristic: bool,
}

impl PickupParams {
    pub fn classify(name: &str) -> Option<Self> {
        let n = name.to_ascii_lowercase().replace(['-', '_'], " ");
        let kind = if n.contains("pickup") || n.contains("pick up") {
            if n.contains("health") || n.contains("med") { PickupKind::Health }
            else if n.contains("ammo") { PickupKind::Ammo }
            else if n.contains("weapon") || n.contains("gun") { PickupKind::Weapon }
            else if n.contains("cash") || n.contains("money") { PickupKind::Cash }
            else if n.contains("respect") { PickupKind::Respect }
            else { PickupKind::Unknown }
        } else if n.contains("collectible") || n.contains("cash") || n.contains("money") {
            if n.contains("cash") || n.contains("money") { PickupKind::Cash } else { PickupKind::Collectible }
        } else { return None };
        Some(Self { kind: Some(kind), source_name: name.to_owned(), classification_is_heuristic: true, ..Default::default() })
    }
}

/// Owned table view used by the parser.  The original XML remains available
/// through `Table`, and every decoded record is independent of the cache lock.
#[derive(Clone, Default)]
pub struct PropTables {
    pub level_objects: Option<Arc<Table>>,
    pub mover_actions: Vec<String>,
}

impl PropTables {
    pub fn empty() -> Self { Self::default() }
    pub fn from_table_set(set: &TableSet) -> std::result::Result<Self, TableError> {
        let level_objects = set.get("level_objects").ok();
        let mover_actions = set.get("mesh_mover_actions").ok().map(|t| t.names().map(str::to_owned).collect()).unwrap_or_default();
        Ok(Self { level_objects, mover_actions })
    }
    pub fn level_object(&self, name: &str) -> Option<Arc<LevelObjectDef>> {
        let table = self.level_objects.as_ref()?;
        let record = table.get(name)?;
        Some(Arc::new(LevelObjectDef::from_record(record)))
    }
    pub fn actions(&self) -> &[String] { &self.mover_actions }
}

