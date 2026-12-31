// SPDX-License-Identifier: Apache-2.0
//! Typed readers for the gameplay XTBL files.
//!
//! Every path in this module is a named XML path from the retail files. The
//! records are XML, not packed binary structs; a missing optional value is
//! kept as `None` where its absence has a meaningful distinction. Repeated
//! nodes (`level_info`, `resource_info`, and `weapon_info`) are walked through
//! `Element::children_named`, because `Element::path` intentionally returns
//! only the first child.

use crate::notoriety::{Faction, ResponseProfile};
use sr_tables::{Element, TableSet};
use std::collections::BTreeMap;

pub type TableResult<T> = sr_tables::table::Result<T>;

fn text(e: &Element, path: &str) -> String {
    e.text_at(path).unwrap_or_default().to_string()
}

fn opt_string(e: &Element, path: &str) -> Option<String> {
    e.text_at(path).map(str::to_string)
}

fn f32_or(e: &Element, path: &str, default: f32) -> f32 {
    e.f32_at(path).unwrap_or(default)
}

fn u32_or(e: &Element, path: &str, default: u32) -> u32 {
    e.i64_at(path)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(default)
}

fn bool_or(e: &Element, path: &str, default: bool) -> bool {
    e.bool_at(path).unwrap_or(default)
}

/// One entry from `player.xtbl`.
///
/// Verified from the real table: the records are `<Mesh>`, not a player
/// health/locomotion record. `Variants` contains named `<Variant>` children.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerMeshDef {
    pub name: String,
    pub variants: Vec<String>,
}

impl PlayerMeshDef {
    pub fn from_record(record: &Element) -> Self {
        let variants = record
            .path("Variants")
            .map(|v| {
                v.children
                    .iter()
                    .filter(|child| child.name.eq_ignore_ascii_case("Variant"))
                    .filter_map(|child| child.text_at("Name").map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Self {
            name: text(record, "Name"),
            variants,
        }
    }

    pub fn load_all(tables: &TableSet) -> TableResult<Vec<Self>> {
        Ok(tables
            .get("player")?
            .records()
            .iter()
            .map(Self::from_record)
            .collect())
    }
}

/// One notoriety level from `notoriety_levels.xtbl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotorietyLevelDef {
    pub level: u8,
    pub limit: f32,
    pub first_decay_seconds: f32,
    pub decay_rate_points_per_second: f32,
    pub roadblock_spawn_min_seconds: Option<f32>,
    pub roadblock_spawn_max_seconds: Option<f32>,
}

impl NotorietyLevelDef {
    fn from_record(level: u8, record: &Element) -> Self {
        let min = f32_or(record, "RoadblockSpawnTimeMin", -1.0);
        let max = f32_or(record, "RoadblockSpawnTimeMax", -1.0);
        let roadblock = (min >= 0.0 && max >= min).then_some((min, max));
        Self {
            level,
            limit: f32_or(record, "NotorietyLevelLimit", 0.0),
            first_decay_seconds: f32_or(record, "NotorietyFirstDecay", 0.0),
            decay_rate_points_per_second: f32_or(record, "NotorietyDecayRate", 0.0),
            roadblock_spawn_min_seconds: roadblock.map(|v| v.0),
            roadblock_spawn_max_seconds: roadblock.map(|v| v.1),
        }
    }
}

/// One side of an activity in `notoriety.xtbl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NotorietyEventRule {
    pub points: f32,
    pub min_level: u8,
    pub max_level: u8,
    pub check_detection: bool,
}

impl Default for NotorietyEventRule {
    fn default() -> Self {
        Self {
            points: 0.0,
            min_level: 0,
            max_level: 0,
            check_detection: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EventRules {
    pub gang: NotorietyEventRule,
    pub police: NotorietyEventRule,
    pub delay_seconds: f32,
}

/// One level-cap row from `notoriety_spawn.xtbl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpawnLevelDef {
    pub level: u8,
    pub min_spawn_seconds: f32,
    pub max_spawn_seconds: f32,
    pub max_vehicle_occupants: u32,
    pub max_vehicles: u32,
    pub npc_cap: u32,
}

/// An NPC/vehicle resource row from `resource_info`.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnResourceDef {
    pub level: u8,
    pub chance: f32,
    pub tag_name: String,
    pub npc_name: String,
    pub vehicle_name: String,
}

/// A weapon probability row from `weapon_info`.
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponChoiceDef {
    pub level: u8,
    pub chance: f32,
    pub tag_name: String,
    pub weapon_class: String,
    pub weapon: String,
    pub throw_weapon_chance: f32,
}

/// Spawn rules for one named response group in `notoriety_spawn.xtbl`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpawnProfileDef {
    pub name: String,
    pub levels: BTreeMap<u8, SpawnLevelDef>,
    pub resources: Vec<SpawnResourceDef>,
    pub weapons: Vec<WeaponChoiceDef>,
}

impl SpawnProfileDef {
    fn from_record(record: &Element) -> Self {
        let mut out = Self {
            name: text(record, "Name"),
            ..Self::default()
        };
        if let Some(group) = record.path("level_info") {
            for row in group.children_named("level_info") {
                let level = u32_or(row, "level", 0).min(255) as u8;
                out.levels.insert(
                    level,
                    SpawnLevelDef {
                        level,
                        min_spawn_seconds: f32_or(row, "min_spawn_time", 0.0),
                        max_spawn_seconds: f32_or(row, "max_spawn_time", 0.0),
                        max_vehicle_occupants: u32_or(row, "max_vehicle_occupants", 0),
                        max_vehicles: u32_or(row, "max_vehicles", 0),
                        npc_cap: u32_or(row, "npc_cap", 0),
                    },
                );
            }
        }
        if let Some(group) = record.path("resource_info") {
            out.resources = group
                .children_named("resource_info")
                .map(|row| SpawnResourceDef {
                    level: u32_or(row, "level", 0).min(255) as u8,
                    chance: f32_or(row, "chance", 0.0).max(0.0),
                    tag_name: text(row, "tag_name"),
                    npc_name: text(row, "npc_name"),
                    vehicle_name: text(row, "vehicle_name"),
                })
                .collect();
        }
        if let Some(group) = record.path("weapon_info") {
            out.weapons = group
                .children_named("weapon_info")
                .map(|row| WeaponChoiceDef {
                    level: u32_or(row, "level", 0).min(255) as u8,
                    chance: f32_or(row, "chance", 0.0).max(0.0),
                    tag_name: text(row, "tag_name"),
                    weapon_class: text(row, "weapon_class"),
                    weapon: text(row, "weapon"),
                    throw_weapon_chance: f32_or(row, "throw_weapon_chance", 0.0).clamp(0.0, 1.0),
                })
                .collect();
        }
        out
    }

    pub fn level(&self, level: u8) -> Option<&SpawnLevelDef> {
        self.levels.get(&level)
    }

    pub fn resources_at(
        &self,
        level: u8,
        tag: Option<&str>,
    ) -> impl Iterator<Item = &SpawnResourceDef> {
        self.resources.iter().filter(move |r| {
            r.level == level && tag.is_none_or(|t| r.tag_name.eq_ignore_ascii_case(t))
        })
    }

    pub fn weapons_at(
        &self,
        level: u8,
        tag: Option<&str>,
    ) -> impl Iterator<Item = &WeaponChoiceDef> {
        self.weapons.iter().filter(move |r| {
            r.level == level && tag.is_none_or(|t| r.tag_name.eq_ignore_ascii_case(t))
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DespawnRuleDef {
    pub abandoned_cars: u32,
    pub in_view_seconds: f32,
    pub out_of_view_seconds: f32,
}

/// All typed data needed by the pure systems.
#[derive(Clone, Debug, Default)]
pub struct NotorietyTables {
    pub levels: Vec<NotorietyLevelDef>,
    pub events: BTreeMap<String, EventRules>,
    pub spawn_profiles: BTreeMap<String, SpawnProfileDef>,
    pub despawn: Vec<DespawnRuleDef>,
}

impl NotorietyTables {
    /// Read `notoriety_levels`, `notoriety`, `notoriety_spawn`, and
    /// `notoriety_despawn` from the existing `sr-tables` source.
    pub fn load(tables: &TableSet) -> TableResult<Self> {
        let level_table = tables.get("notoriety_levels")?;
        let source = level_table
            .records()
            .iter()
            .find_map(|r| r.path("NotorietyLevelsData"))
            .or_else(|| level_table.records().first().map(|r| r));
        let mut levels: Vec<_> = source
            .map(|r| {
                r.children_named("NotorietyLevelElement")
                    .map(|row| {
                        NotorietyLevelDef::from_record(
                            u32_or(row, "NotorietyLevel", 0).min(255) as u8,
                            row,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if levels.is_empty() {
            levels = default_levels();
        }
        levels.sort_by_key(|l| l.level);

        let event_table = tables.get("notoriety")?;
        let mut events = BTreeMap::new();
        for record in event_table.records() {
            let Some(activity) = record.path("Data/Activity") else {
                continue;
            };
            let Some(name) = record.text_at("Name") else {
                continue;
            };
            let rule = |path: &str| NotorietyEventRule {
                points: f32_or(activity, &format!("{path}/Points"), 0.0),
                min_level: u32_or(activity, &format!("{path}/Min_Level"), 0).min(255) as u8,
                max_level: u32_or(activity, &format!("{path}/Max_Level"), 0).min(255) as u8,
                check_detection: bool_or(activity, &format!("{path}/Check_Detection"), false),
            };
            events.insert(
                name.to_ascii_lowercase(),
                EventRules {
                    gang: rule("Gang"),
                    police: rule("Police"),
                    delay_seconds: f32_or(activity, "Delay", 0.0) / 1000.0,
                },
            );
        }

        let spawn_table = tables.get("notoriety_spawn")?;
        let spawn_profiles = spawn_table
            .records()
            .iter()
            .map(SpawnProfileDef::from_record)
            .map(|p| (p.name.to_ascii_lowercase(), p))
            .collect();
        let despawn = parse_despawn(tables.get("notoriety_despawn")?.records());
        Ok(Self {
            levels,
            events,
            spawn_profiles,
            despawn,
        })
    }

    pub fn event(&self, name: &str) -> Option<EventRules> {
        self.events.get(&name.to_ascii_lowercase()).copied()
    }

    pub fn profile(&self, name: &str) -> Option<&SpawnProfileDef> {
        self.spawn_profiles.get(&name.to_ascii_lowercase())
    }

    pub fn response_profiles(&self) -> BTreeMap<Faction, ResponseProfile> {
        let mut out = BTreeMap::new();
        for (name, faction, channel) in [
            ("police", Faction::Police, "ordinary"),
            ("police_roadblock", Faction::Police, "roadblock"),
            ("police_heli", Faction::Police, "helicopter"),
            ("los carnales", Faction::LosCarnales, "ordinary"),
            ("vice lords", Faction::ViceKings, "ordinary"),
            ("rollers", Faction::Rollers, "ordinary"),
        ] {
            if let Some(profile) = self.profile(name) {
                out.entry(faction)
                    .or_insert_with(|| ResponseProfile::default_named(faction));
                if let Some(dst) = out.get_mut(&faction) {
                    dst.install(channel, profile.clone());
                }
            }
        }
        out
    }
}

fn parse_despawn(records: &[Element]) -> Vec<DespawnRuleDef> {
    records
        .iter()
        .flat_map(|record| {
            let in_view = record
                .path("in_view_despawn_info")
                .into_iter()
                .flat_map(|g| g.children_named("abandon_despawn_info"));
            let out_view = record
                .path("out_of_view_despawn_info")
                .into_iter()
                .flat_map(|g| g.children_named("abandon_despawn_info"));
            let mut rows = Vec::new();
            for row in in_view {
                rows.push(DespawnRuleDef {
                    abandoned_cars: u32_or(row, "num_cars", 0),
                    in_view_seconds: f32_or(row, "time", 0.0),
                    out_of_view_seconds: 0.0,
                });
            }
            for row in out_view {
                if let Some(existing) = rows
                    .iter_mut()
                    .find(|r| r.abandoned_cars == u32_or(row, "num_cars", 0))
                {
                    existing.out_of_view_seconds = f32_or(row, "time", 0.0);
                } else {
                    rows.push(DespawnRuleDef {
                        abandoned_cars: u32_or(row, "num_cars", 0),
                        in_view_seconds: 0.0,
                        out_of_view_seconds: f32_or(row, "time", 0.0),
                    });
                }
            }
            rows.into_iter()
        })
        .collect()
}

fn default_levels() -> Vec<NotorietyLevelDef> {
    [
        (0, 0.0, 15.0, 1.0, None),
        (1, 75.0, 8.0, 3.0, None),
        (2, 300.0, 8.0, 5.0, None),
        (3, 700.0, 8.0, 5.0, Some((15.0, 30.0))),
        (4, 1200.0, 8.0, 5.0, Some((10.0, 20.0))),
        (5, 2500.0, 0.0, 0.0, Some((10.0, 20.0))),
    ]
    .into_iter()
    .map(|(level, limit, first, rate, roadblock)| NotorietyLevelDef {
        level,
        limit,
        first_decay_seconds: first,
        decay_rate_points_per_second: rate,
        roadblock_spawn_min_seconds: roadblock.map(|x| x.0),
        roadblock_spawn_max_seconds: roadblock.map(|x| x.1),
    })
    .collect()
}

/// Small helper used by tests and callers that want the exact runtime faction
/// alias used by the scripts.
pub fn normalize_faction_name(name: &str) -> Option<Faction> {
    match name.trim().to_ascii_lowercase().as_str() {
        "police" | "cops" => Some(Faction::Police),
        "los carnales" | "los_carnales" | "carnales" => Some(Faction::LosCarnales),
        "vice lords" | "vice_kings" | "vice kings" | "vice_lords" => Some(Faction::ViceKings),
        "rollers" | "rollerz" => Some(Faction::Rollers),
        _ => None,
    }
}
