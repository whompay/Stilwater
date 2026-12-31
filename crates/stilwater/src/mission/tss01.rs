// SPDX-License-Identifier: Apache-2.0
//! Retail contract for the first playable Saints Row story mission.
//!
//! The executable still runs `research/interiors/lua/tss01.lua` through the
//! generic mission host. This module keeps the extracted names that must not
//! drift when the front-end hands control from the prologue to `tss01`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registration {
    pub id: &'static str,
    pub start_nav: &'static str,
    pub start_fn: &'static str,
    pub success_fn: &'static str,
    pub cash_reward: i64,
    pub respect_reward: i64,
}

pub const REGISTRATION: Registration = Registration {
    id: "tss01",
    start_nav: "mission_start_tss01",
    start_fn: "tss01_start",
    success_fn: "tss01_success",
    cash_reward: 200,
    respect_reward: 0,
};

pub const CHURCH_START: &str = "tss01_player_church_start";
pub const FIGHTER_GROUP: &str = "tss01_fighters";
pub const OBJECTIVE: &str = "tss01_defend_self";
pub const WARNING_HELP: &str = "tss01_warning";
pub const HANDOFF_NAV: &str = "mission_start_tss01a";
pub const NEXT_FACTION: &str = "los_carnales";
pub const NEXT_PROPS_REQUIRED: i32 = 2_000;
pub const CUTSCENES: [&str; 3] = ["tss01_scene01", "tss01_scene02", "tss01_scene03"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fighter {
    pub id: &'static str,
    pub char_type: &'static str,
    pub start_nav: &'static str,
    pub wave: u8,
}

/// Five combatants are the wave-controlled subset of the 18-person CTS group.
/// The other CTS humans (spectators and support) are spawned for the cutscenes
/// but are not part of the kill objective.
pub const FIGHTERS: [Fighter; 5] = [
    Fighter {
        id: "tss01_thug1",
        char_type: "TS_X_M_Thug1-01",
        start_nav: "tss01_Ts_x_m_thug1-01#001",
        wave: 1,
    },
    Fighter {
        id: "tss01_thug2",
        char_type: "TS_X_M_Thug2-01",
        start_nav: "tss01_Ts_x_m_thug1-01#002",
        wave: 2,
    },
    Fighter {
        id: "tss01_thug3",
        char_type: "TS_X_M_Thug1-01",
        start_nav: "tss01_Ts_x_m_thug1-01#003",
        wave: 2,
    },
    Fighter {
        id: "tss01_thug4",
        char_type: "TS_X_M_Thug2-01",
        start_nav: "tss01_Ts_x_m_thug1-01#004",
        wave: 3,
    },
    Fighter {
        id: "tss01_thug5",
        char_type: "TS_X_M_Thug1-01",
        start_nav: "tss01_Ts_x_m_thug1-01#005",
        wave: 3,
    },
];

pub fn wave(n: u8) -> impl Iterator<Item = &'static Fighter> {
    FIGHTERS.iter().filter(move |f| f.wave == n)
}

pub fn is_complete(dead: impl Fn(&str) -> bool) -> bool {
    FIGHTERS.iter().all(|f| dead(f.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retail_wave_contract() {
        assert_eq!(wave(1).count(), 1);
        assert_eq!(wave(2).count(), 2);
        assert_eq!(wave(3).count(), 2);
        assert!(is_complete(|_| true));
        assert!(!is_complete(|id| id == "tss01_thug1"));
    }

    #[test]
    fn real_packfiles_contain_tss01_sources_when_requested() {
        if std::env::var_os("SR1_PACKFILES").is_none() {
            return;
        }
        let packs = sr_formats::vpp::PackSet::open_default().expect("SR1_PACKFILES");
        let cts = packs.read("tss01.cts").expect("tss01.cts");
        let lua = packs.read("tss01.lua").expect("tss01.lua");
        assert!(
            cts.windows(FIGHTER_GROUP.len())
                .any(|w| w == FIGHTER_GROUP.as_bytes())
        );
        assert!(
            lua.windows(OBJECTIVE.len())
                .any(|w| w == OBJECTIVE.as_bytes())
        );
    }
}
