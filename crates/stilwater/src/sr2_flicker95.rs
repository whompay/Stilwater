// SPDX-License-Identifier: Apache-2.0
//! flicker95: Sloppy Seconds facade flicker (session 95). The retail sr2-simplesign_s painted wall shapes (white87: white_flat x c25
//! colour - the pale wedges / 'SLOPPY SECONDS' panel left of the arched door, sr2_chunk116 d253) are modelled EXACTLY coplanar with the
//! brick wall under them (sr2_chunk116 d209: 0.00 mm, _engine_scratch/s93/sloppy93/dump_f95.txt). Both are opaque, so which one wins
//! the depth test depends on float rounding of the camera transform -> large pieces of the paint pop in / out with 0.1 deg camera moves
//! (job 12201 Y_68..70, real window). The paint is meant to sit ON the wall, so the vertices used ONLY by simplesign materials are lifted
//! 3 mm along their own normal at chunk build (floating decals over the paint stay in front: they are 6..30 mm off the wall).
//! The retail render-state that resolves it (depth bias / draw order) is NOT known - the 3 mm lift is GUESSED.
//! STILWATER_FLICKER95 (default ON, =0 old). STILWATER_FLICKER95_MM = lift in mm (default 3).

use std::collections::{BTreeMap, HashSet};

/// flicker95: master switch (default ON, =0 old).
pub(crate) fn on() -> bool {
    static K: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *K.get_or_init(|| { let v = std::env::var("STILWATER_FLICKER95").map_or(true, |v| v.trim() != "0"); log::info!("flicker95: on {v} (STILWATER_FLICKER95=0 old)"); v })
}

fn lift_m() -> f32 {
    static K: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *K.get_or_init(|| std::env::var("STILWATER_FLICKER95_MM").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(3.0).clamp(0.0, 50.0) / 1000.0)
}

/// Lift the vertices used only by `sign(material)` groups along their normal. Returns the number of vertices moved.
pub(crate) fn lift_signs(positions: &mut [[f32; 3]], normals: &[[f32; 3]], groups: &BTreeMap<usize, Vec<u32>>, sign: impl Fn(usize) -> bool) -> usize {
    let signs: Vec<usize> = groups.keys().copied().filter(|&m| sign(m)).collect();
    if signs.is_empty() { return 0; }
    let other: HashSet<u32> = groups.iter().filter(|(m, _)| !signs.contains(m)).flat_map(|(_, v)| v.iter().copied()).collect();
    let mine: HashSet<u32> = signs.iter().filter_map(|m| groups.get(m)).flat_map(|v| v.iter().copied()).filter(|i| !other.contains(i)).collect();
    let d = lift_m();
    let mut n = 0;
    for i in mine {
        let (Some(p), Some(nm)) = (positions.get(i as usize).copied(), normals.get(i as usize).copied()) else { continue };
        let v = glam::Vec3::from(nm);
        let l = v.length();
        if !(0.5..2.0).contains(&l) { continue; }
        positions[i as usize] = (glam::Vec3::from(p) + v / l * d).to_array();
        n += 1;
    }
    n
}
