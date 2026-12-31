// SPDX-License-Identifier: Apache-2.0
//! Saints Row 1 name and asset hash functions.
//!
//! The retail Xbox 360 data contains several unrelated 32-bit hash domains.
//! This crate keeps them explicit instead of guessing from a hash value:
//!
//! * [`volition_hash`] is the verified bone-name hash.  It lowercases each
//!   ASCII byte, rotates the accumulator left by six, then XORs the byte.
//! * [`volition_crc`] is the lowercase CRC-32 variant used by Volition's
//!   property-name tooling.  It starts at zero and does not apply the usual
//!   final XOR.
//! * [`fnv1_hash`] is Gibbed.Volition's lowercase FNV-1 variant.  It returns
//!   zero for an empty string, matching the reference implementation.
//! * [`fnv1a_hash`] is included for data sets that use the conventional FNV-1a
//!   ordering; it is not claimed as a verified SR1 field hash.
//!
//! Hash inputs in SR1 are ASCII asset/property names.  The public byte APIs
//! therefore perform ASCII-only folding, which is the exact operation used by
//! the retail names.  Non-ASCII bytes are preserved.  The game and the
//! reference C# code lowercase Unicode strings first, but no non-ASCII name
//! was found in the shipped hash-bearing tables.
//!
//! [`parse_rig`] function documents and validates the `.rig_xbox2` layout.  The
//! [`recover_mappings`] helper can brute-force a set of extracted strings
//! against observed 32-bit words without making assumptions about which file
//! format supplied either set.

mod hash;
pub mod material;
mod rig;
mod scan;

pub use hash::{
    HashAlgorithm, HashMapping, fnv1_hash, fnv1a_hash, hash_with, volition_crc, volition_hash,
};
pub use rig::{Bone, Rig, RigError, parse_rig};
pub use scan::{PackfileScan, ScanError, extract_ascii_strings, recover_mappings, scan_packfiles};
