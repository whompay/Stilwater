// SPDX-License-Identifier: Apache-2.0
//! Skeletons (.rig_xbox2) and animation clips (.anim_xbox2), plus pose sampling.
//!
//! ```ignore
//! let rig = sr_anim::Rig::parse(&rig_bytes)?;
//! let anim = sr_anim::Anim::parse(&anim_bytes)?;
//! let pose = anim.sample(&rig, t % anim.duration()); // model-space Mat4 per bone
//! let palette = sr_anim::skinning_matrices(&rig, &pose);
//! ```

pub mod anim;
pub mod rig;
pub mod skin;
pub mod sr2_anim; // sr2fmt37
pub mod sr2_pose; // sr2rig41
pub mod sr2_retarget; // sr2rig41
pub mod sr2_rider; // sr2rig42
pub mod sr2_carride; // sr2rig43

pub use anim::{Anim, AuxBlock, AuxRecord, TICKS_PER_SECOND, Track, mesh_skinning_matrices, skinning_matrices, to_global};
pub use rig::{Bone, Rig, Tag};
pub use skin::{SkinVertex, skin_vertices};
pub use sr_formats::bytes::ParseError;
