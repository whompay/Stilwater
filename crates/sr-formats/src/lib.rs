// SPDX-License-Identifier: Apache-2.0
//! File-format readers for Saints Row (2006, Xbox 360).
//!
//! Every module parses from an in-memory byte slice and never touches the
//! filesystem, except [`vpp`] which indexes packfiles on disk.
//! All multi-byte values in `_xbox2` files are big-endian.

pub mod bytes;
pub mod mesh;
pub mod peg;
pub mod sr2_charmesh; // sr2chr41
pub mod sr2_material; // sr2tex41
pub mod sr2_morph; // sr2chr43
pub mod sr2_peg; // sr2_40
pub mod sr2_tables; // sr2tbl41
pub mod sr2_vcomp; // sr2veh42
pub mod sr2_vehicle; // sr2veh42
pub mod sr2_vpp; // sr2fmt38
pub mod vpp;
