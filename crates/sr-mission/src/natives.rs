// SPDX-License-Identifier: Apache-2.0
//! First-story-mission native inventory. Coverage means this crate exposes a
//! typed runner/hook for the native; it does not mean the world or Lua host has
//! already implemented the side effect.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeCoverage {
    pub native: &'static str,
    pub wrapper: Option<&'static str>,
    pub covered: bool,
    pub note: &'static str,
}

/// Every native reached by `lc01.lua` itself or by the `ug_lib.lua` wrappers
/// it invokes. The list is intentionally explicit so the adopting sr-script
/// agent can close gaps without searching the whole 558-native report.
pub fn first_story_native_coverage() -> &'static [NativeCoverage] {
    &[
        NativeCoverage { native: "mission_add_do", wrapper: Some("mission_add"), covered: true, note: "MissionDb::load_with_lua registration parser" },
        NativeCoverage { native: "mission_add_triggerless_do", wrapper: Some("mission_add_triggerless"), covered: true, note: "MissionDb::load_with_lua registration parser" },
        NativeCoverage { native: "mission_unlock", wrapper: None, covered: true, note: "MissionRunner::mission_unlock" },
        NativeCoverage { native: "is_mission_unlocked", wrapper: None, covered: true, note: "MissionRunner::is_unlocked" },
        NativeCoverage { native: "is_mission_complete", wrapper: None, covered: true, note: "MissionRunner::is_complete" },
        NativeCoverage { native: "is_mission_active", wrapper: None, covered: true, note: "MissionRunner::is_active" },
        NativeCoverage { native: "mission_start", wrapper: None, covered: true, note: "MissionRunner::start / start_from_trigger" },
        NativeCoverage { native: "special_spawns_enable", wrapper: None, covered: false, note: "world spawn switch; no runner hook" },
        NativeCoverage { native: "mission_waypoint_add", wrapper: Some("waypoint_add"), covered: true, note: "MissionRunner::waypoint_add" },
        NativeCoverage { native: "waypoint_add", wrapper: Some("mission_waypoint_add"), covered: true, note: "MissionRunner::waypoint_add" },
        NativeCoverage { native: "mission_waypoint_remove", wrapper: Some("waypoint_remove"), covered: true, note: "MissionRunner::waypoint_remove" },
        NativeCoverage { native: "waypoint_remove", wrapper: Some("mission_waypoint_remove"), covered: true, note: "MissionRunner::waypoint_remove" },
        NativeCoverage { native: "trigger_enable", wrapper: None, covered: true, note: "MissionRunner::trigger_enable" },
        NativeCoverage { native: "trigger_disable", wrapper: None, covered: true, note: "MissionRunner::trigger_disable" },
        NativeCoverage { native: "on_trigger", wrapper: None, covered: true, note: "MissionRunner::register_callback(TriggerEnter)" },
        NativeCoverage { native: "on_trigger_exit", wrapper: None, covered: true, note: "MissionRunner::register_callback(TriggerExit)" },
        NativeCoverage { native: "on_mover_destroyed", wrapper: None, covered: true, note: "MissionRunner::register_callback(MoverDestroyed)" },
        NativeCoverage { native: "release_to_world", wrapper: None, covered: true, note: "MissionRunner::release_to_world" },
        NativeCoverage { native: "objective_text_clear", wrapper: None, covered: true, note: "MissionRunner::objective_clear" },
        NativeCoverage { native: "objective_text_do", wrapper: Some("objective_text"), covered: true, note: "MissionRunner::objective_text" },
        NativeCoverage { native: "minimap_icon_add_navpoint_do", wrapper: Some("minimap_icon_add_navpoint"), covered: true, note: "MissionRunner::marker_add(Navpoint)" },
        NativeCoverage { native: "minimap_icon_remove_navpoint", wrapper: Some("minimap_icon_remove_navpoint"), covered: true, note: "MissionRunner::marker_remove(Navpoint)" },
        NativeCoverage { native: "ingame_effect_add_navpoint", wrapper: Some("add_marker_navpoint"), covered: true, note: "Marker hook carries minimap and in-game icon" },
        NativeCoverage { native: "ingame_effect_remove_navpoint", wrapper: Some("remove_marker_navpoint"), covered: true, note: "Marker hook carries minimap and in-game icon" },
        NativeCoverage { native: "set_mission_author", wrapper: None, covered: true, note: "MissionRunner::set_mission_author" },
        NativeCoverage { native: "cellphone_remove", wrapper: None, covered: false, note: "cell-phone subsystem" },
        NativeCoverage { native: "persona_override_persona_start_do", wrapper: Some("persona_override_persona_start"), covered: false, note: "persona/audio subsystem" },
        NativeCoverage { native: "is_dead", wrapper: None, covered: false, note: "character subsystem; used by cutscene_in/attack_safe" },
        NativeCoverage { native: "fade_out_do", wrapper: Some("fade_out"), covered: false, note: "render/fade subsystem" },
        NativeCoverage { native: "fade_get_percent", wrapper: Some("fade_out_block"), covered: false, note: "render/fade subsystem" },
        NativeCoverage { native: "cutscene_play_do", wrapper: Some("cutscene_play"), covered: true, note: "MissionHooks::cutscene_play" },
        NativeCoverage { native: "cutscene_play_check_done", wrapper: Some("cutscene_play"), covered: false, note: "scheduler completion must be supplied by sr-script" },
        NativeCoverage { native: "teleport_do", wrapper: Some("teleport"), covered: true, note: "MissionRunner::teleport" },
        NativeCoverage { native: "load_chunk_do", wrapper: Some("load_chunk"), covered: false, note: "world streaming subsystem" },
        NativeCoverage { native: "create_group_do", wrapper: Some("create_group"), covered: true, note: "MissionRunner::create_group" },
        NativeCoverage { native: "create_group_check_done", wrapper: Some("create_group"), covered: false, note: "blocking completion must be supplied by world" },
        NativeCoverage { native: "thread_new_do", wrapper: Some("thread_new"), covered: false, note: "sr-script scheduler" },
        NativeCoverage { native: "thread_check_done", wrapper: Some("thread_new"), covered: false, note: "sr-script scheduler" },
        NativeCoverage { native: "notoriety_set_max", wrapper: None, covered: false, note: "notoriety subsystem" },
        NativeCoverage { native: "notoriety_reset", wrapper: None, covered: false, note: "notoriety subsystem" },
        NativeCoverage { native: "notoriety_set_min", wrapper: None, covered: false, note: "notoriety subsystem" },
        NativeCoverage { native: "mission_help_table_do", wrapper: Some("mission_help_table"), covered: true, note: "MissionRunner::mission_help" },
        NativeCoverage { native: "delay_do", wrapper: Some("delay"), covered: false, note: "sr-script scheduler" },
        NativeCoverage { native: "delay_check_done", wrapper: Some("delay"), covered: false, note: "sr-script scheduler" },
        NativeCoverage { native: "thread_yield", wrapper: None, covered: false, note: "sr-script scheduler" },
        NativeCoverage { native: "patrol", wrapper: None, covered: false, note: "AI/pathing subsystem" },
        NativeCoverage { native: "attack_do", wrapper: Some("attack_safe"), covered: false, note: "AI/combat subsystem" },
        NativeCoverage { native: "attack_check_done", wrapper: Some("attack_safe"), covered: false, note: "AI/combat subsystem" },
        NativeCoverage { native: "mission_end_success", wrapper: None, covered: true, note: "MissionRunner::mission_end_success" },
        NativeCoverage { native: "mission_end_failure", wrapper: None, covered: true, note: "MissionRunner::mission_end_failure" },
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstMissionNative {
    MissionStart,
    MissionEndSuccess,
    ObjectiveText,
    ObjectiveClear,
    WaypointAdd,
    WaypointRemove,
    TriggerEnable,
    TriggerDisable,
    CallbackRegister,
    MarkerAdd,
    MarkerRemove,
    GroupCreate,
    GroupRelease,
    Teleport,
    CutscenePlay,
    MissionHelp,
}

impl FirstMissionNative {
    pub fn covered(self) -> bool { true }
}
