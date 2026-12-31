// SPDX-License-Identifier: Apache-2.0
//! Readers for Saints Row's Xbox 360 SpeedTree assets and chunk tree records.
//!
//! The retail `.spt_xbox2` files are big-endian CPU-side SpeedTree meshes.  The
//! observed layout is:
//!
//! ```text
//! 0x00  u32 "TREE"
//! 0x04  u32 format version (0x67 in every retail file examined)
//! 0x08  u32 asset header size/auxiliary size (not the file size)
//! 0x0c  64-byte NUL-padded source filename
//! 0x4c  64-byte NUL-padded tree name
//! 0x8c  64-byte NUL-padded bark texture filename
//! 0xcc  64-byte NUL-padded leaf texture filename
//! 0x128 f32[3] local AABB minimum, f32[3] local AABB maximum
//! ...   runtime/wind data and vertex streams
//! ```
//!
//! A second observed table contains five-word mesh descriptors.  The parser
//! finds descriptors in the small metadata area rather than relying on one
//! absolute location, because foliage assets omit unused streams:
//!
//! ```text
//! +0x00 u32 index count
//! +0x04 u32 vertex count
//! +0x08 u32 vertex stride (36 for the first stream, 48 for the other streams)
//! +0x0c u32 vertex-data offset
//! +0x10 u32 big-endian u16 index-data offset
//! ```
//!
//! The first valid stream uses a triangle strip; later valid streams use
//! triangle-list indices.  Those primitive modes and the offsets/counts are
//! verified against all 26 `.spt_xbox2` assets in `preload_lower.vpp_xbox2`.
//! The semantic labels `Branches`, `Fronds`, `Leaves`, and `LeafLod` are an
//! ordered-stream interpretation: stream 0's 36-byte layout is strongly
//! evidenced as branch/trunk geometry, while the ordering of streams 1--3 is
//! a measured but not yet runtime-confirmed SpeedTree convention.
//!
//! Chunk tree placements are NOT parsed here.  An earlier draft read 44-byte
//! records from the section addressed by the chunk directory pair at `0x120`;
//! checking against the chunk tail walk shows `0x120` addresses the 88-byte
//! `rec88_484` section (plus variable payloads), and the 44-byte array is the
//! `rec44_492` section at `0x128` (u32 count, little-endian in retail files,
//! then packed records).  Those 44-byte records hold small local offsets and a
//! unit quaternion-like tail, not world-space tree positions, so the draft was
//! removed.  See `docs/sr-tree.md`.

mod error;
mod mesh;

pub use error::Error;
pub use mesh::{Aabb, MeshKind, Primitive, TreeAsset, TreeMesh, TreeVertex, parse};
