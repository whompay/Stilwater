// SPDX-License-Identifier: Apache-2.0
// sr2rig41: new file - retarget clips between rigs by bone name hash (SR1 -> SR2 for ped
// states SR2 has no clip for; works either way).
//!
//! Both games' rigs have translation-only bind poses (no bind rotations, VERIFIED on
//! sr2_main_rig and all SR1 rigs) and share bone names + name hashes for the main skeleton
//! (sr2fmt37: >= 40 shared). So a local rotation key transfers unchanged, and a position key
//! (an offset added to the bone's bind local offset) transfers unchanged too; only the root
//! height may need scaling when the rigs differ in leg length ([`RetargetOpts::scale_root`]).

use crate::anim::{Anim, Track};
use crate::rig::Rig;

#[derive(Debug, Clone, Copy)]
pub struct RetargetOpts {
    /// Multiply position keys of root bones (no parent) by dst/src hip height. Default true.
    pub scale_root: bool,
    /// Drop position keys of non-root bones (keeps the target rig's proportions). Default true.
    pub rotations_only_below_root: bool,
}

impl Default for RetargetOpts {
    fn default() -> Self {
        RetargetOpts { scale_root: true, rotations_only_below_root: true }
    }
}

/// Bone index map src -> dst by name hash (fallback: case-insensitive name).
pub fn bone_map(src: &Rig, dst: &Rig) -> Vec<Option<usize>> {
    src.bones
        .iter()
        .map(|b| {
            dst.bones
                .iter()
                .position(|d| d.name_hash == b.name_hash)
                .or_else(|| dst.bones.iter().position(|d| d.name.eq_ignore_ascii_case(&b.name)))
        })
        .collect()
}

/// Model-space height of the first root bone's lowest descendant foot-ish chain: the bind
/// height of the root bone (its Y). Used for the root scale.
fn hip_height(r: &Rig) -> f32 {
    r.bind_positions().first().map_or(1.0, |p| p.y.abs().max(0.1))
}

/// Retarget `anim` (tracks indexed by `src` bones) onto `dst`. Returns the clip and the
/// number of tracks that found a target bone.
pub fn retarget(anim: &Anim, src: &Rig, dst: &Rig, o: RetargetOpts) -> (Anim, usize) {
    let map = bone_map(src, dst);
    let k = if o.scale_root { hip_height(dst) / hip_height(src) } else { 1.0 };
    let mut tracks: Vec<Option<Track>> = vec![None; dst.bones.len()];
    let mut mapped = 0;
    for (i, t) in anim.tracks.iter().enumerate() {
        let (Some(t), Some(Some(d))) = (t, map.get(i)) else { continue };
        if tracks[*d].is_some() {
            continue;
        }
        let root = dst.bones[*d].parent.is_none() || src.bones[i].parent.is_none();
        let mut nt = t.clone();
        if root {
            for p in &mut nt.positions {
                *p *= k;
            }
        } else if o.rotations_only_below_root {
            nt.pos_times.clear();
            nt.positions.clear();
        }
        tracks[*d] = Some(nt);
        mapped += 1;
    }
    let mut out = anim.clone();
    out.tracks = tracks;
    out.bone_count = dst.bones.len();
    out.animated_bones = mapped as u32;
    out.root_motion_translation *= k;
    out.motion = None;
    (out, mapped)
}
