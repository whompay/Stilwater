// SPDX-License-Identifier: Apache-2.0
//! Game data tables (`.xtbl` XML) with typed views for vehicles, weapons,
//! characters and the city tables.
//!
//! - [`xml`]: tolerant XML -> [`Element`] tree (UTF-8 / UTF-16 / CP-1252).
//! - [`table`]: [`Table`] (records indexed by `<Name>`) and [`TableSet`]
//!   (lazy loading by name from the packfiles).
//! - [`views`]: typed structs for the tables the engine uses.

pub mod table;
pub mod views;
pub mod xml;

pub use table::{Table, TableError, TableSet};
pub use xml::{Element, Encoding};
