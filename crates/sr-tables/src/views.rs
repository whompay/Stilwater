// SPDX-License-Identifier: Apache-2.0
//! Typed views over the tables milestone 2 needs. Each view keeps only the
//! fields we understood; the full record stays available via `Table::get`.
//! Field names below are the exact xtbl element names (verified).

use crate::table::{Result, Table, TableSet};
use crate::xml::Element;

fn s(e: &Element, p: &str) -> String {
    e.text_at(p).unwrap_or_default().to_string()
}

// ---------------------------------------------------------------- vehicles

/// One `<Axle>` of `<Axles>` (per-axle wheel parameters; wheel positions
/// come from the vehicle mesh).
#[derive(Clone, Debug, Default)]
pub struct Axle {
    pub name: String,
    pub spring_length: Option<f32>,
    pub spring_strength: Option<f32>,
    pub damp_compression: Option<f32>,
    pub damp_expansion: Option<f32>,
    pub steers: bool,
    pub handbrake: bool,
    pub reverse_steer: bool,
    /// Share of engine torque on this axle (0 = not driven).
    pub engine_torque: Option<f32>,
    pub friction: Option<f32>,
    pub max_friction: Option<f32>,
    pub braking_torque: Option<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Engine {
    pub torque: Option<f32>,
    pub min_rpm: Option<f32>,
    pub opt_rpm: Option<f32>,
    pub max_rpm: Option<f32>,
    pub nitro_capable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Transmission {
    pub upshift_rpm: Option<f32>,
    pub clutch_slip_rpm: Option<f32>,
    pub gear_ratios: Vec<f32>,
    pub diff_ratio: Option<f32>,
}

/// `vehicles.xtbl` `<Vehicle>`. Missing physics fields are inherited from
/// the `vehicle_groups.xtbl` record named by `<Group>` (verified: e.g.
/// 17 vehicles have no `<Mass>`, their group has one); `from_tables`
/// resolves that.
#[derive(Clone, Debug, Default)]
pub struct Vehicle {
    pub name: String,
    pub display_name: String,
    pub group: String,
    pub id: Option<i64>,
    pub value: Option<i64>,
    pub mass: Option<f32>,
    pub max_speed: Option<f32>,
    pub max_hitpoints: Option<f32>,
    pub center_of_mass_y: Option<f32>,
    pub axles: Vec<Axle>,
    pub engine: Engine,
    pub transmission: Transmission,
    pub max_steering_angle: Option<f32>,
    pub special_type: String,
    pub engine_sound: String,
}

impl Vehicle {
    /// Build from a record, falling back to `group` for missing fields.
    pub fn from_record(r: &Element, group: Option<&Element>) -> Self {
        let pick = |p: &str| r.path(p).filter(|e| !e.text.is_empty() || !e.children.is_empty()).or_else(|| group.and_then(|g| g.path(p)));
        let f = |p: &str| r.f32_at(p).or_else(|| group.and_then(|g| g.f32_at(p)));
        let axles = pick("Axles")
            .map(|a| {
                a.children_named("Axle")
                    .map(|x| Axle {
                        name: s(x, "Name"),
                        spring_length: x.f32_at("Wheel_Spring_Length"),
                        spring_strength: x.f32_at("Wheel_Spring_Strength"),
                        damp_compression: x.f32_at("Wheel_Damp_Comp"),
                        damp_expansion: x.f32_at("Wheel_Damp_Exp"),
                        steers: x.bool_at("Wheel_Does_Steer").unwrap_or(false),
                        handbrake: x.bool_at("Wheel_Does_Handbrake").unwrap_or(false),
                        reverse_steer: x.bool_at("Wheel_Reverse_Steer").unwrap_or(false),
                        engine_torque: x.f32_at("Wheel_Engine_Torque"),
                        friction: x.f32_at("Wheel_Friction"),
                        max_friction: x.f32_at("Wheel_Max_Friction"),
                        braking_torque: x.f32_at("Wheel_Braking_Torque"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let engine = pick("Engine")
            .map(|e| Engine {
                torque: e.f32_at("Torque"),
                min_rpm: e.f32_at("Min_RPM"),
                opt_rpm: e.f32_at("Opt_RPM"),
                max_rpm: e.f32_at("Max_RPM"),
                nitro_capable: e.bool_at("Nitro_Capable").unwrap_or(false),
            })
            .unwrap_or_default();
        let transmission = pick("Transmission")
            .map(|t| Transmission {
                upshift_rpm: t.f32_at("Upshift_RPM"),
                clutch_slip_rpm: t.f32_at("Clutch_Slip_RPM"),
                gear_ratios: t
                    .path("Gear_Ratios")
                    .map(|g| g.children.iter().filter_map(|c| crate::xml::parse_f32(&c.text)).collect())
                    .unwrap_or_default(),
                diff_ratio: t.f32_at("Diff_Gear_Ratio"),
            })
            .unwrap_or_default();
        Self {
            name: s(r, "Name"),
            display_name: s(r, "Display_Name"),
            group: s(r, "Group"),
            id: r.i64_at("ID"),
            value: r.i64_at("Value"),
            mass: f("Mass"),
            max_speed: f("Maximum_Speed"),
            max_hitpoints: f("Max_Hitpoints"),
            center_of_mass_y: f("Center_Of_Mass_Y_Offset"),
            axles,
            engine,
            transmission,
            max_steering_angle: f("Steering/Max_Steering_Angle"),
            special_type: s(r, "Special_Vehicle_Type"),
            engine_sound: s(r, "Foley/Engine"),
        }
    }

    /// All vehicles with group inheritance resolved.
    pub fn from_tables(ts: &TableSet) -> Result<Vec<Self>> {
        let v = ts.get("vehicles")?;
        let g = ts.get("vehicle_groups").ok();
        Ok(v
            .records()
            .iter()
            .map(|r| {
                let grp = g.as_ref().and_then(|g| g.get(r.text_at("Group").unwrap_or("")));
                Self::from_record(r, grp)
            })
            .collect())
    }
}

// ---------------------------------------------------------------- weapons

/// `weapons.xtbl` `<Weapon>`. `weapons_mp_overrides.xtbl` overrides
/// fields for multiplayer (same record shape).
#[derive(Clone, Debug, Default)]
pub struct Weapon {
    pub name: String,
    /// `thrown`, `pistol`, `smg`, `rifle`, `shotgun`, `melee`, `rpg`, ...
    pub class: String,
    /// `single`, `automatic`, `charge`, ...
    pub trigger: String,
    pub ammo_type: String,
    pub category: String,
    pub animation_group: String,
    pub magazine_size: Option<i64>,
    pub max_rounds: Option<i64>,
    pub range_max: Option<f32>,
    pub refire_delay: Option<f32>,
    pub damage_npc: Option<f32>,
    pub damage_player: Option<f32>,
    pub explosion: String,
    pub projectile_model: String,
    pub fire_sound: String,
    pub flags: Vec<String>,
}

impl Weapon {
    pub fn from_record(r: &Element) -> Self {
        Self {
            name: s(r, "Name"),
            class: s(r, "Weapon_Class"),
            trigger: s(r, "Trigger_Type"),
            ammo_type: s(r, "Ammo_Type"),
            category: s(r, "Category"),
            animation_group: s(r, "Animation_Group"),
            magazine_size: r.i64_at("Magazine_Size"),
            max_rounds: r.i64_at("Max_Rounds"),
            range_max: r.f32_at("Range_Max"),
            refire_delay: r.f32_at("Refire_Delay"),
            damage_npc: r.f32_at("Damage_Max/NPC_Damage"),
            damage_player: r.f32_at("Damage_Max/Player_Damage"),
            explosion: s(r, "Explosion"),
            projectile_model: s(r, "Projectile_Info/Model"),
            fire_sound: s(r, "Fire_Sound"),
            flags: r.path("Flags").map(|f| f.children.iter().map(|c| c.text.clone()).collect()).unwrap_or_default(),
        }
    }

    pub fn from_tables(ts: &TableSet) -> Result<Vec<Self>> {
        Ok(ts.get("weapons")?.records().iter().map(Self::from_record).collect())
    }
}

// ---------------------------------------------------------------- characters

/// `character.xtbl` `<Character>`: every human / scripted item character.
/// The variant tables (`<Model>.xtbl` with `<Mesh><Variants>`) live in
/// misc/variants and pick VID groups (head/torso/...) with chances.
#[derive(Clone, Debug, Default)]
pub struct Character {
    pub name: String,
    /// `.cmeshx` (the Xbox file is `.cmesh_xbox2`).
    pub model: String,
    /// `.rigx` (Xbox: `.rig_xbox2`).
    pub rig: String,
    pub anim_set: String,
    pub team: String,
    pub sex: String,
    pub height: Option<f32>,
    pub ai_personality: String,
    pub spawn_rank: String,
    pub flags: Vec<String>,
    pub personas: Vec<String>,
}

impl Character {
    pub fn from_record(r: &Element) -> Self {
        Self {
            name: s(r, "Name"),
            model: s(r, "Model/Filename"),
            rig: s(r, "Rig/Filename"),
            anim_set: s(r, "Anim_Set"),
            team: s(r, "Team"),
            sex: s(r, "Sex"),
            height: r.f32_at("Height"),
            ai_personality: s(r, "AI_Personality"),
            spawn_rank: s(r, "Spawn_Info_Rank"),
            flags: r.list_at("Flags", "Flag"),
            personas: r.list_at("Personas", "Persona"),
        }
    }

    pub fn from_tables(ts: &TableSet) -> Result<Vec<Self>> {
        Ok(ts.get("character")?.records().iter().map(Self::from_record).collect())
    }
}

// ---------------------------------------------------------------- city

/// `chunks.xtbl` `<Chunk>`: chunk names (`sr_chunk01`, `sr_alwaysload01`,
/// ...) with the 3ds Max source scenes they were built from (editor info).
#[derive(Clone, Debug, Default)]
pub struct Chunk {
    pub name: String,
    pub max_files: Vec<String>,
}

impl Chunk {
    pub fn from_table(t: &Table) -> Vec<Self> {
        t.records()
            .iter()
            .map(|r| Chunk {
                name: s(r, "Name"),
                max_files: r
                    .path("FileList")
                    .map(|l| l.children.iter().filter_map(|m| m.text_at("Filename").map(str::to_string)).collect())
                    .unwrap_or_default(),
            })
            .collect()
    }
}

/// `debug_chunk_browser.xtbl` `<ChunkSet>`: named groups of chunk files
/// (e.g. "Downtown" -> sr_chunk30..37), `.bbchunk_pc` names in the file.
#[derive(Clone, Debug, Default)]
pub struct ChunkSet {
    pub name: String,
    pub chunks: Vec<String>,
}

impl ChunkSet {
    pub fn from_table(t: &Table) -> Vec<Self> {
        t.records()
            .iter()
            .map(|r| ChunkSet {
                name: s(r, "Name"),
                chunks: r
                    .path("ChunkList")
                    .map(|l| l.children.iter().filter_map(|m| m.text_at("Filename").map(str::to_string)).collect())
                    .unwrap_or_default(),
            })
            .collect()
    }
}

/// `districts.xtbl` `<District>`.
#[derive(Clone, Debug, Default)]
pub struct District {
    pub name: String,
    pub display_name: String,
    pub base_income: Option<i64>,
}

impl District {
    pub fn from_table(t: &Table) -> Vec<Self> {
        t.records()
            .iter()
            .map(|r| District { name: s(r, "Name"), display_name: s(r, "DisplayName"), base_income: r.i64_at("Base_Income") })
            .collect()
    }
}

/// `neighborhoods.xtbl` `<Neighborhood>` ("hoods", e.g. `lc_airport01`):
/// owner gang, district, neighbours and pushback spawn groups. The hood
/// geometry itself is not in the table.
#[derive(Clone, Debug, Default)]
pub struct Neighborhood {
    pub name: String,
    pub border_name: String,
    pub display_name: String,
    pub owner: String,
    pub district: String,
    pub bordering: Vec<String>,
    pub default_spawn_category: String,
    pub pushback_spawn_groups: Vec<String>,
}

impl Neighborhood {
    pub fn from_table(t: &Table) -> Vec<Self> {
        t.records()
            .iter()
            .map(|r| Neighborhood {
                name: s(r, "Name"),
                border_name: s(r, "BorderName"),
                display_name: s(r, "DisplayName"),
                owner: s(r, "Owner"),
                district: s(r, "District"),
                bordering: r.list_at("bordering_hoods", "bordering_hood"),
                default_spawn_category: s(r, "Default_Spawn_Category"),
                pushback_spawn_groups: r
                    .path("PushbackSpawnGroups")
                    .map(|l| l.children.iter().filter_map(|g| g.text_at("SpawnGroupName").map(str::to_string)).collect())
                    .unwrap_or_default(),
            })
            .collect()
    }
}

/// `sr_city_activities.xtbl` `<Activity>`: activity instance name, type
/// (`Demolition Derby`, `Hitman`, ...) and the activity's own xtbl.
#[derive(Clone, Debug, Default)]
pub struct Activity {
    pub name: String,
    pub kind: String,
    pub file: String,
}

impl Activity {
    pub fn from_table(t: &Table) -> Vec<Self> {
        t.records()
            .iter()
            .map(|r| Activity { name: s(r, "Name"), kind: s(r, "Type"), file: s(r, "File/Filename") })
            .collect()
    }
}

/// Kind of a per-level / per-activity object reference list
/// (`<level>_<kind>.xtbl`, e.g. `lc_hitman01_navpoints.xtbl`,
/// `mp_bor_01_respawns.xtbl`, `garage_sr_city_triggers.xtbl`).
///
/// Verified: these tables hold **names only** (record = `<Name>` +
/// `<_Editor>`, marked `<NoSave/>`); the objects themselves (positions,
/// orientations, volumes) are placed in the chunk files and looked up by
/// name at runtime. Names use `<prefix>_$<object>` (e.g.
/// `lc_hitman01_$activate`). They are the editor's export of which chunk
/// objects belong to the activity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Navpoints,
    Npcs,
    Vehicles,
    Triggers,
    Movers,
    Respawns,
}

impl ObjectKind {
    pub const ALL: [ObjectKind; 6] = [Self::Navpoints, Self::Npcs, Self::Vehicles, Self::Triggers, Self::Movers, Self::Respawns];

    pub fn suffix(self) -> &'static str {
        match self {
            Self::Navpoints => "_navpoints",
            Self::Npcs => "_npcs",
            Self::Vehicles => "_vehicles",
            Self::Triggers => "_triggers",
            Self::Movers => "_movers",
            Self::Respawns => "_respawns",
        }
    }

    /// Classify a file name like `lc_hitman01_navpoints.xtbl`; returns the
    /// kind and the level/activity prefix.
    pub fn classify(file: &str) -> Option<(Self, &str)> {
        let stem = file.strip_suffix(".xtbl").or_else(|| file.strip_suffix(".XTBL")).unwrap_or(file);
        Self::ALL.into_iter().find_map(|k| stem.strip_suffix(k.suffix()).map(|p| (k, p)))
    }
}

/// An object reference list.
#[derive(Clone, Debug)]
pub struct ObjectList {
    pub prefix: String,
    pub kind: ObjectKind,
    pub names: Vec<String>,
}

impl ObjectList {
    pub fn from_table(t: &Table) -> Option<Self> {
        let (kind, prefix) = ObjectKind::classify(&t.file)?;
        Some(ObjectList { prefix: prefix.to_string(), kind, names: t.names().map(str::to_string).collect() })
    }
}
