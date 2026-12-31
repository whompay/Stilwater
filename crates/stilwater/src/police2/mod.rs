// SPDX-License-Identifier: Apache-2.0
//! Police/notoriety response hand-off module.
// s8-police: staged as a module so the adopter can wire one host seam into the exe.
pub mod adapters;
pub mod behavior;
pub mod dispatch;
pub mod integration;
pub mod notoriety;
pub mod police;
pub mod rules;
pub mod serialization;
pub mod validation;
pub use police::{
    PlayerState, PoliceDirector, PoliceFrame, PoliceHost, PursuitPolicy, WantedEvent,
};
