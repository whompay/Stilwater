// SPDX-License-Identifier: Apache-2.0
//! Saints Row (2006, Xbox 360) vehicles.
//!
//! - [`car`]: the `.car_xbox2` container (header, part hierarchy, hinges,
//!   collision table), [`mesh`]: the embedded v28 meshes (exact walk),
//!   [`material`]: car textures and materials.
//! - [`assemble`]: [`Car`] = body + parts placed in car space + [`WheelDesc`]s.
//! - [`handling`]: [`HandlingParams`] from `vehicles.xtbl` (+ groups, defaults)
//!   and [`spawn_list`].
//! - [`sim`]: a small raycast-vehicle model (suspension rays through a trait).
//!
//! Layout facts and what is verified vs guessed are documented per module and in
//! `docs/sr-vehicle.md`.

pub mod assemble;
pub mod bike; // bike42
pub mod car;
pub mod handling;
pub mod heli; // heli47: SR2 helicopters (params + flight model)
pub mod material;
pub mod mesh;
mod read;
pub mod sim;

pub use assemble::{Car, CarPart, WheelDesc};
pub use car::{CarFile, Part, PartKind};
pub use handling::{HandlingParams, SpawnEntry, VehicleCameraParams, spawn_list}; // motion12
pub use mesh::{Geometry, Outfit}; // rend150: Outfit

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("unexpected end of data at {0:#x}")]
    Eof(usize),
    #[error("{0}")]
    Invalid(String),
    #[error("table: {0}")]
    Table(String),
}

pub type Result<T> = std::result::Result<T, Error>;
