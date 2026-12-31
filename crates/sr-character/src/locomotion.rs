// SPDX-License-Identifier: Apache-2.0
//! Locomotion clip names per animation set.
//!
//! Clip names are `<set>_<stance>_<action>` (all in preload.vpp_xbox2). `bs` is the
//! bare-handed stance; `sd` = stand, `jm` / `jr` = jump from standing / running,
//! `_air` / `_land` the in-air loop and landing. Which clip the game's state
//! machine picks is not decoded yet; these choices were checked by eye (stand /
//! walk / run / sprint poses rendered with `char_render`).

/// Locomotion states with a looping or one-shot base clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Locomotion {
    Idle,
    Walk,
    Run,
    Sprint,
    /// Jump take-off from standing (one-shot), then `JumpAir`, then `JumpLand`.
    Jump,
    JumpAir,
    JumpLand,
    /// Running jump take-off.
    RunningJump,
}

impl Locomotion {
    pub const ALL: [Locomotion; 8] = [
        Locomotion::Idle,
        Locomotion::Walk,
        Locomotion::Run,
        Locomotion::Sprint,
        Locomotion::Jump,
        Locomotion::JumpAir,
        Locomotion::JumpLand,
        Locomotion::RunningJump,
    ];

    /// Whether the base clip loops.
    pub fn loops(self) -> bool {
        matches!(self, Locomotion::Idle | Locomotion::Walk | Locomotion::Run | Locomotion::Sprint | Locomotion::JumpAir)
    }
}

/// Candidate clip names (without extension) for `state`, best first. The first
/// candidate that exists in the packfiles should be used; the gang set (`gml1`)
/// is appended as a fallback because it has every state. `anim_set` is the
/// character.xtbl `<Anim_Set>` (`GML1`, `PML1`, `PFL1`, ...; case ignored).
pub fn anim_set_for(anim_set: &str, state: Locomotion) -> Vec<String> {
    let set = anim_set.trim().to_ascii_lowercase();
    let set = if set.is_empty() || set == "item_char" { "gml1".to_string() } else { set };
    let suffixes: &[&str] = match state {
        Locomotion::Idle => &["bs_sd", "bs_sd_idle_a", "bs_sd_idle_e", "bs_sd_b"],
        Locomotion::Walk => &["bs_walk", "bs_walk_a", "bs_walk_b"],
        Locomotion::Run => &["bs_run", "bs_run_b"],
        Locomotion::Sprint => &["bs_sprint", "bs_run"],
        Locomotion::Jump => &["bs_jm_jump"],
        Locomotion::JumpAir => &["bs_jm_air"],
        Locomotion::JumpLand => &["bs_jm_land"],
        Locomotion::RunningJump => &["bs_jr_jump", "bs_jm_jump"],
    };
    let mut out = Vec::new();
    for prefix in [set.as_str(), "gml1"] {
        for s in suffixes {
            let name = format!("{prefix}_{s}");
            if !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}
