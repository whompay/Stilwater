// SPDX-License-Identifier: Apache-2.0
//! Data-backed ambient traffic rules for Saints Row 1.
//!
//! This module deliberately contains only values present in the shipped
//! tables.  Spawn radii, despawn hysteresis, lane geometry, junction policy,
//! traffic lights, and parked-car behavior were not recovered and therefore
//! are not represented as retail constants here.

use sr_tables::{Element, Table, TableError};

/// Retail lane-speed presets from `traffic_lanes.xtbl` (metres/second).
pub const DEFAULT_SPEED_MPS: f32 = 10.0;
pub const HIGHWAY_SPEED_MPS: f32 = 20.0;
pub const REGULAR_TRAFFIC_SPEED_MPS: f32 = 10.0;

/// Recompiled registration addresses for the population budget getters.
/// These are addresses, not Rust function pointers.
pub const PEDS_WANTED_ADDRESS: u32 = 0x8241_9208;
pub const TRAFFIC_WANTED_ADDRESS: u32 = 0x8241_94A8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeBand {
    Day,
    Night,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnGroupRule {
    pub name: String,
    pub day_chance: Option<f32>,
    pub night_chance: Option<f32>,
    pub day_cap: Option<u32>,
    pub night_cap: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpawnCategoryRule {
    pub name: String,
    pub groups: Vec<SpawnGroupRule>,
    pub car_day: Option<f32>,
    pub car_night: Option<f32>,
    pub ped_day: Option<f32>,
    pub ped_night: Option<f32>,
}

impl SpawnCategoryRule {
    pub fn chance(&self, group: &SpawnGroupRule, time: TimeBand) -> Option<f32> {
        match time {
            TimeBand::Day => group.day_chance,
            TimeBand::Night => group.night_chance,
        }
    }

    pub fn cap(&self, group: &SpawnGroupRule, time: TimeBand) -> Option<u32> {
        match time {
            TimeBand::Day => group.day_cap,
            TimeBand::Night => group.night_cap,
        }
    }

    pub fn car_multiplier(&self, time: TimeBand) -> Option<f32> {
        match time {
            TimeBand::Day => self.car_day,
            TimeBand::Night => self.car_night,
        }
    }

    pub fn ped_multiplier(&self, time: TimeBand) -> Option<f32> {
        match time {
            TimeBand::Day => self.ped_day,
            TimeBand::Night => self.ped_night,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LaneSpeedRule {
    pub uid: u32,
    pub description: String,
    pub speed_mps: Option<f32>,
}

fn u32_at(e: &Element, path: &str) -> Option<u32> {
    e.i64_at(path).and_then(|v| u32::try_from(v).ok())
}

fn text(e: &Element, path: &str) -> String {
    e.text_at(path).unwrap_or_default().to_owned()
}

/// Parse `spawn_info_categories.xtbl` from its original bytes.
pub fn parse_spawn_categories(bytes: &[u8]) -> Result<Vec<SpawnCategoryRule>, TableError> {
    let table = Table::parse("spawn_info_categories.xtbl", bytes)?;
    Ok(table
        .records()
        .iter()
        .filter(|r| r.name.eq_ignore_ascii_case("Category"))
        .map(|r| {
            let groups = r
                .path("Groups")
                .into_iter()
                .flat_map(|g| g.children_named("Group"))
                .map(|g| SpawnGroupRule {
                    name: text(g, "Name"),
                    day_chance: g.f32_at("DayChance"),
                    night_chance: g.f32_at("NightChance"),
                    day_cap: u32_at(g, "DayCap"),
                    night_cap: u32_at(g, "NightCap"),
                })
                .collect();
            SpawnCategoryRule {
                name: text(r, "Name"),
                groups,
                car_day: r.f32_at("CarDay"),
                car_night: r.f32_at("CarNight"),
                ped_day: r.f32_at("PedDay"),
                ped_night: r.f32_at("PedNight"),
            }
        })
        .collect())
}

/// Parse the `LaneGrid/LaneSpeed` records in `traffic_lanes.xtbl`.
pub fn parse_lane_speeds(bytes: &[u8]) -> Result<Vec<LaneSpeedRule>, TableError> {
    let table = Table::parse("traffic_lanes.xtbl", bytes)?;
    Ok(table
        .records()
        .iter()
        .filter_map(|r| r.path("LaneGrid"))
        .flat_map(|grid| grid.children_named("LaneSpeed"))
        .filter_map(|lane| {
            Some(LaneSpeedRule {
                uid: u32_at(lane, "UID")?,
                description: text(lane, "Description"),
                speed_mps: lane.f32_at("Speed"),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_bytes_return_error() {
        assert!(parse_spawn_categories(b"not xml").is_err());
        assert!(parse_lane_speeds(b"not xml").is_err());
    }

    #[test]
    fn parses_the_table_shapes() {
        let categories = parse_spawn_categories(br#"<root><Table><Category><Name>X</Name><Groups><Group><Name>G</Name><DayChance>.5</DayChance><DayCap>2</DayCap></Group></Groups><CarDay>1</CarDay></Category></Table></root>"#).unwrap();
        assert_eq!(categories[0].groups[0].day_cap, Some(2));
        assert_eq!(categories[0].car_day, Some(1.0));
        let lanes = parse_lane_speeds(br#"<root><Table><NewEntity><LaneGrid><LaneSpeed><UID>2</UID><Description>Highway</Description><Speed>20</Speed></LaneSpeed></LaneGrid></NewEntity></Table></root>"#).unwrap();
        assert_eq!(lanes[0].speed_mps, Some(HIGHWAY_SPEED_MPS));
    }

    #[test]
    fn real_tables_parse_when_packfiles_are_configured() {
        if std::env::var_os("SR1_PACKFILES").is_none() {
            return;
        }
        let tables = sr_tables::TableSet::open_default().unwrap();
        let categories = tables.get("spawn_info_categories").unwrap();
        let lanes = tables.get("traffic_lanes").unwrap();
        assert!(categories.records().iter().any(|r| r.name.eq_ignore_ascii_case("Category")));
        assert!(lanes.records().iter().any(|r| r.path("LaneGrid").is_some()));
    }
}
