// SPDX-License-Identifier: Apache-2.0
//! Mission, activity, stronghold, objective, and script-native lifecycle data.
//!
//! The retail game registers story missions from Lua (`mission_global.lua`),
//! not from a `missions.xtbl` file.  This crate therefore has two loaders:
//! [`MissionDb::load`] loads the real XTBL data and a conservative stock
//! registration catalog, while [`MissionDb::load_with_lua`] additionally parses
//! the exact `mission_add*` and stronghold calls from the shipped Lua source.

mod db;
mod bridge;
mod error;
mod model;
mod parser;
mod runner;
mod natives;

pub use db::MissionDb;
pub use bridge::MissionNativeBridge;
pub use error::MissionError;
pub use model::*;
pub use natives::{FirstMissionNative, NativeCoverage, first_story_native_coverage};
pub use parser::{parse_mission_global, parse_mission_help, parse_mission_table, parse_props, parse_respect_levels, parse_stronghold_script};
pub use runner::{MissionHooks, MissionRunner};

#[cfg(test)]
mod tests;
