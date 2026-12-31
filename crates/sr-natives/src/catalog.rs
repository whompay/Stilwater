// SPDX-License-Identifier: Apache-2.0
//! The 150 highest-frequency natives in the city/ambient/`tss01*` scope.
//!
//! Frequencies are static call-site counts after removing Lua line comments.
//! The order is part of the API and is also reproduced in `README.md`'s
//! generated-evidence report. Addresses are the native function addresses
//! recovered from the retail registrar in `generated/saintsrow_recomp.97.cpp`.

use crate::types::{Confidence, NativeSpec, ParamSpec, ReturnSpec, Subsystem, ValueType};

macro_rules! spec {
    (
        $name:literal, $address:literal, $frequency:literal, $subsystem:ident, $confidence:ident,
        [$(($arg_name:literal, $arg_ty:ident, $optional:expr)),* $(,)?],
        [$(($ret_name:literal, $ret_ty:ident)),* $(,)?],
        $semantics:literal
    ) => {
        NativeSpec {
            name: $name,
            address: $address,
            call_frequency: $frequency,
            args: &[$(ParamSpec::new($arg_name, ValueType::$arg_ty, $optional)),*],
            returns: &[$(ReturnSpec::new($ret_name, ValueType::$ret_ty)),*],
            subsystem: Subsystem::$subsystem,
            semantics: $semantics,
            confidence: Confidence::$confidence,
        }
    };
}

/// Native metadata sorted by call frequency in the requested script scope.
pub static NATIVES: &[NativeSpec] = &[
    spec!(
        "play_custom_action_do",
        0x824d_8fb8,
        561,
        Character,
        Verified,
        [("character", String, false), ("animation", String, false)],
        [("accepted", Boolean)],
        "Starts the named custom animation on a character. The script wrapper retries until the native accepts the request, then polls play_action_check_done."
    ),
    spec!(
        "on_trigger",
        0x824d_75b0,
        157,
        Trigger,
        Verified,
        [("callback", Callback, false), ("trigger", String, false)],
        [],
        "Registers or clears a trigger callback. Shipped calls pass callback name first and trigger object name second; an empty callback unregisters it."
    ),
    spec!(
        "trigger_disable",
        0x824d_d7b8,
        127,
        Trigger,
        Verified,
        [("trigger", String, false)],
        [],
        "Disables activation of a placed trigger by name."
    ),
    spec!(
        "on_death",
        0x824d_5be0,
        117,
        Trigger,
        Verified,
        [("callback", Callback, false), ("character", String, false)],
        [],
        "Registers or clears a death callback for a character. The callback name precedes the character name in the Lua ABI."
    ),
    spec!(
        "mission_unlock",
        0x824d_3308,
        103,
        Mission,
        Verified,
        [("mission", String, false)],
        [],
        "Marks a mission as unlocked in the mission manager and makes its start conditions eligible."
    ),
    spec!(
        "is_mission_complete",
        0x824d_0860,
        90,
        Mission,
        Verified,
        [("mission", String, false)],
        [("complete", Boolean)],
        "Returns whether the named mission has reached its success state."
    ),
    spec!(
        "trigger_enable",
        0x824d_d7f8,
        89,
        Trigger,
        Verified,
        [("trigger", String, false)],
        [],
        "Enables activation of a placed trigger by name."
    ),
    spec!(
        "release_to_world",
        0x824d_a180,
        88,
        World,
        Verified,
        [("object", String, false)],
        [],
        "Releases a script-owned group, character, vehicle, or prop back to normal world ownership."
    ),
    spec!(
        "thread_yield",
        0x824d_d6a8,
        86,
        Scheduling,
        Verified,
        [],
        [],
        "Suspends the current Lua coroutine until the scheduler resumes it on a later frame."
    ),
    spec!(
        "character_add_vehicle",
        0x824c_9550,
        74,
        Vehicle,
        Verified,
        [
            ("character", String, false),
            ("vehicle", String, false),
            ("seat", Integer, false)
        ],
        [],
        "Places a character into a vehicle seat and updates the vehicle occupant state."
    ),
    spec!(
        "thread_kill",
        0x824d_d248,
        74,
        Scheduling,
        Verified,
        [("thread", Handle, false)],
        [],
        "Marks a script thread handle cancelled; the scheduler will not resume it again."
    ),
    spec!(
        "door_lock",
        0x824c_bd68,
        71,
        World,
        Verified,
        [("door", String, false), ("locked", Boolean, false)],
        [],
        "Sets the locked state of a named door or mesh mover."
    ),
    spec!(
        "debug_message",
        0x825c_daa0,
        55,
        Debug,
        Guessed,
        [("message", String, false)],
        [],
        "Sends a script diagnostic message to the engine debug channel; the registrar maps this alias to a shared generic handler."
    ),
    spec!(
        "character_show",
        0x824c_9488,
        51,
        Character,
        Verified,
        [("character", String, false)],
        [],
        "Makes a named character renderable and active in the world."
    ),
    spec!(
        "stop_custom_actions",
        0x824d_c040,
        48,
        Character,
        Verified,
        [("character", String, false)],
        [],
        "Stops custom actions currently owned by the named character."
    ),
    spec!(
        "combat_enable",
        0x824c_9d18,
        42,
        Ai,
        Verified,
        [("character", String, false)],
        [],
        "Enables combat behavior for a character's AI controller."
    ),
    spec!(
        "fade_in",
        0x824c_bfe8,
        40,
        Hud,
        Verified,
        [("duration", Number, false)],
        [],
        "Starts a screen fade from black over the supplied duration."
    ),
    spec!(
        "on_vehicle_destroyed",
        0x824d_7788,
        40,
        Trigger,
        Verified,
        [("callback", Callback, false), ("vehicle", String, false)],
        [],
        "Registers or clears a vehicle-destroyed callback; callback name is first."
    ),
    spec!(
        "mesh_mover_play_action",
        0x824d_1988,
        39,
        World,
        Verified,
        [("mover", String, false), ("action", String, false)],
        [],
        "Starts a named action on a world mesh mover."
    ),
    spec!(
        "npc_unholster_best_weapon",
        0x824d_5490,
        37,
        Ai,
        Verified,
        [("character", String, false)],
        [],
        "Requests that an NPC draw its best available weapon."
    ),
    spec!(
        "character_hide",
        0x824c_92e0,
        35,
        Character,
        Verified,
        [("character", String, false)],
        [],
        "Hides a named character from rendering and normal script visibility."
    ),
    spec!(
        "combat_disable",
        0x824c_9cd0,
        33,
        Ai,
        Verified,
        [("character", String, false)],
        [],
        "Disables combat behavior for a character's AI controller."
    ),
    spec!(
        "is_dead",
        0x824d_02c0,
        33,
        Character,
        Verified,
        [("character", String, false)],
        [("dead", Boolean)],
        "Returns the character death state used by marker, audio, and mission polling wrappers."
    ),
    spec!(
        "set_team",
        0x824d_b708,
        31,
        Ai,
        Verified,
        [("character", String, false), ("team", String, false)],
        [],
        "Assigns the character to a named AI team."
    ),
    spec!(
        "set_ignore_ai_flag",
        0x824d_b1b8,
        30,
        Ai,
        Verified,
        [("character", String, false), ("ignore", Boolean, false)],
        [],
        "Sets whether ordinary AI logic may act on the character."
    ),
    spec!(
        "set_always_sees_player_flag",
        0x824d_a230,
        28,
        Ai,
        Verified,
        [("character", String, false), ("enabled", Boolean, false)],
        [],
        "Forces or clears the character AI's always-see-player perception flag."
    ),
    spec!(
        "stronghold_enable",
        0x824d_c170,
        28,
        Mission,
        Guessed,
        [("stronghold", String, false)],
        [],
        "Enables a stronghold definition and its related takeover logic; this name aliases the mission-author handler address."
    ),
    spec!(
        "door_close",
        0x824c_be48,
        26,
        World,
        Verified,
        [("door", String, false)],
        [],
        "Requests that a named door or mesh mover close."
    ),
    spec!(
        "modal_begin",
        0x824d_3650,
        26,
        Hud,
        Verified,
        [],
        [],
        "Enters modal mission/UI state so ordinary player interaction is suppressed."
    ),
    spec!(
        "modal_end",
        0x824d_3740,
        26,
        Hud,
        Verified,
        [],
        [],
        "Leaves modal mission/UI state."
    ),
    spec!(
        "minimap_icon_remove_navpoint",
        0x824d_2470,
        24,
        Hud,
        Verified,
        [("navpoint", String, false)],
        [],
        "Removes the minimap icon associated with a navpoint."
    ),
    spec!(
        "notoriety_reset",
        0x824d_4418,
        24,
        Notoriety,
        Verified,
        [("faction", String, false)],
        [],
        "Resets the named faction's notoriety state and response counters."
    ),
    spec!(
        "group_create_preload",
        0x824c_b188,
        22,
        Streaming,
        Guessed,
        [
            ("group", String, false),
            ("group_2", String, true),
            ("group_3", String, true)
        ],
        [],
        "Preloads one or more named object groups without making them active; the script corpus uses one to three names."
    ),
    spec!(
        "team_despawn",
        0x824d_d0b0,
        22,
        Ai,
        Verified,
        [("team", String, false), ("immediate", Boolean, false)],
        [],
        "Despawns members of a named AI team, optionally using the immediate path."
    ),
    spec!(
        "include",
        0x824c_f0e0,
        20,
        Script,
        Verified,
        [("file", String, false)],
        [],
        "Loads and executes another Lua source file in the current script environment."
    ),
    spec!(
        "hud_timer_stop",
        0x824c_e690,
        19,
        Hud,
        Verified,
        [],
        [],
        "Stops the active mission HUD timer."
    ),
    spec!(
        "ingame_effect_remove_mover",
        0x824c_f518,
        19,
        Hud,
        Verified,
        [("mover", String, false)],
        [],
        "Removes the in-game marker/effect attached to a mesh mover."
    ),
    spec!(
        "minimap_icon_remove_mover",
        0x824d_26d0,
        19,
        Hud,
        Verified,
        [("mover", String, false)],
        [],
        "Removes the minimap icon associated with a mesh mover."
    ),
    spec!(
        "notoriety_set_min",
        0x824d_4698,
        19,
        Notoriety,
        Verified,
        [("faction", String, false), ("level", Integer, false)],
        [],
        "Sets the lower bound for a faction's notoriety level."
    ),
    spec!(
        "set_unjackable_flag",
        0x824d_b8b0,
        19,
        Vehicle,
        Verified,
        [("vehicle", String, false), ("unjackable", Boolean, false)],
        [],
        "Prevents or permits player jacking of a vehicle."
    ),
    spec!(
        "audio_stop",
        0x824c_8138,
        18,
        Audio,
        Guessed,
        [("audio", Any, false)],
        [],
        "Stops a currently playing audio handle or script-selected audio instance."
    ),
    spec!(
        "notoriety_set_max",
        0x824d_45e0,
        18,
        Notoriety,
        Verified,
        [("faction", String, false), ("level", Integer, false)],
        [],
        "Sets the upper bound for a faction's notoriety level."
    ),
    spec!(
        "objective_text_clear",
        0x824d_c2e8,
        18,
        Hud,
        Verified,
        [],
        [],
        "Clears the current objective text from the mission HUD."
    ),
    spec!(
        "time_of_day_character_shadows_enable",
        0x824d_d6f0,
        18,
        Lighting,
        Verified,
        [("enabled", Boolean, false)],
        [],
        "Enables or disables time-of-day-driven character shadows."
    ),
    spec!(
        "tree_shadows_enable",
        0x824d_d730,
        18,
        Lighting,
        Verified,
        [("enabled", Boolean, false)],
        [],
        "Enables or disables tree shadow rendering."
    ),
    spec!(
        "hearing_enable",
        0x824c_e0f0,
        17,
        Ai,
        Guessed,
        [("character", String, false)],
        [],
        "Enables the character hearing/perception path; the shipped scope exposes only the character argument."
    ),
    spec!(
        "on_door_opened",
        0x824d_5e30,
        17,
        Trigger,
        Verified,
        [("callback", Callback, false), ("door", String, false)],
        [],
        "Registers or clears a callback fired when a named door opens."
    ),
    spec!(
        "fat_bones_enable",
        0x824c_c190,
        16,
        Character,
        Verified,
        [("character", String, false), ("enabled", Boolean, false)],
        [],
        "Enables or disables fat-bone deformation for a character."
    ),
    spec!(
        "hood_set_owner",
        0x824c_e1e0,
        16,
        Mission,
        Verified,
        [("hood", String, false), ("owner", String, false)],
        [],
        "Changes the faction/owner recorded for a neighborhood hood."
    ),
    spec!(
        "set_current_hit_points",
        0x824d_a6b0,
        16,
        Character,
        Verified,
        [("object", String, false), ("hit_points", Number, false)],
        [],
        "Writes the current hit-point value for a character or damageable object."
    ),
    spec!(
        "stronghold_set_awards",
        0x824d_c4f8,
        16,
        Mission,
        Verified,
        [
            ("stronghold", String, false),
            ("cash", Integer, false),
            ("respect", Integer, false)
        ],
        [],
        "Sets cash and respect awards for a stronghold."
    ),
    spec!(
        "cellphone_register",
        0x824c_90f8,
        15,
        Phone,
        Guessed,
        [("entry", String, false)],
        [],
        "Registers a cellphone call/message entry for mission use."
    ),
    spec!(
        "on_stronghold_reset",
        0x824d_6e78,
        15,
        Trigger,
        Verified,
        [("callback", Callback, false), ("stronghold", String, false)],
        [],
        "Registers or clears the callback for a stronghold reset event."
    ),
    spec!(
        "on_stronghold_takeover_start",
        0x824d_7040,
        15,
        Trigger,
        Verified,
        [("callback", Callback, false), ("stronghold", String, false)],
        [],
        "Registers or clears the callback for takeover start."
    ),
    spec!(
        "on_stronghold_takeover_success",
        0x824d_70d8,
        15,
        Trigger,
        Verified,
        [("callback", Callback, false), ("stronghold", String, false)],
        [],
        "Registers or clears the callback for successful takeover."
    ),
    spec!(
        "persona_override_persona_stop_all",
        0x824d_8b88,
        15,
        Character,
        Verified,
        [("persona", String, false)],
        [],
        "Stops every active persona override in the named persona group."
    ),
    spec!(
        "stronghold_set_cost",
        0x824d_c5b8,
        15,
        Mission,
        Guessed,
        [("stronghold", String, false), ("cost", Any, false)],
        [],
        "Sets the purchase or takeover cost associated with a stronghold."
    ),
    spec!(
        "stronghold_takeover_success",
        0x824d_c6d8,
        15,
        Mission,
        Verified,
        [],
        [],
        "Commits the current stronghold takeover as successful."
    ),
    spec!(
        "cellphone_has_received_call",
        0x824c_9068,
        14,
        Phone,
        Verified,
        [("call", Any, false)],
        [("received", Boolean)],
        "Queries whether a cellphone call entry has already been received."
    ),
    spec!(
        "cellphone_receive_call",
        0x824c_9010,
        14,
        Phone,
        Verified,
        [("call", Any, false)],
        [],
        "Marks a registered cellphone call as received and makes its content available."
    ),
    spec!(
        "on_trigger_exit",
        0x824d_76a8,
        14,
        Trigger,
        Verified,
        [("callback", Callback, false), ("trigger", String, false)],
        [],
        "Registers or clears a trigger-exit callback; callback name is first."
    ),
    spec!(
        "stronghold_takeover_failure",
        0x824d_c620,
        14,
        Mission,
        Verified,
        [("failure_id", String, false)],
        [],
        "Routes a stronghold failure condition to the mission takeover state machine."
    ),
    spec!(
        "get_dist_char_to_nav",
        0x824c_d608,
        13,
        World,
        Verified,
        [("character", String, false), ("navpoint", String, false)],
        [("distance", Number)],
        "Returns world distance from a character to a named navpoint."
    ),
    spec!(
        "mesh_mover_reset",
        0x824d_1a30,
        13,
        World,
        Verified,
        [("mover", String, false)],
        [],
        "Resets a mesh mover to its authored base state."
    ),
    spec!(
        "distance_display_off",
        0x824c_bd08,
        12,
        Hud,
        Guessed,
        [("object", Any, true)],
        [],
        "Disables the HUD distance display, optionally scoped to an object."
    ),
    spec!(
        "ingame_effect_add_mover",
        0x824c_f308,
        12,
        Hud,
        Verified,
        [("mover", String, false), ("effect", Any, false)],
        [],
        "Adds a named in-game marker/effect to a mesh mover."
    ),
    spec!(
        "npc_turn_material",
        0x824d_4998,
        12,
        Character,
        Guessed,
        [("character", String, false)],
        [],
        "Changes the active NPC material/appearance variant for the named character."
    ),
    spec!(
        "on_entered_water",
        0x824d_5f70,
        12,
        Trigger,
        Verified,
        [("callback", Callback, false), ("object", String, false)],
        [],
        "Registers or clears a callback for an object entering water."
    ),
    spec!(
        "vehicle_pathfind_navmesh_check_done",
        0x824d_ff00,
        12,
        Vehicle,
        Guessed,
        [
            ("vehicle", Any, false),
            ("destination", Any, false),
            ("argument_count", Integer, false)
        ],
        [("done", Boolean)],
        "Polls an asynchronous vehicle navmesh path request used by vehicle_pathfind_to and vehicle_turret_base_to."
    ),
    spec!(
        "is_player_in_vehicle",
        0x824d_0a50,
        11,
        Vehicle,
        Verified,
        [],
        [("in_vehicle", Boolean)],
        "Returns whether the player currently occupies a vehicle."
    ),
    spec!(
        "set_mission_author",
        0x824d_c170,
        11,
        Mission,
        Guessed,
        [("author", String, false)],
        [],
        "Stores mission/stronghold author metadata; the address is shared with stronghold enable/disable aliases."
    ),
    spec!(
        "character_slots_reserve_for_team",
        0x824c_9878,
        10,
        Character,
        Verified,
        [("team", String, false), ("slots", Integer, false)],
        [],
        "Reserves a number of character spawn slots for an AI team."
    ),
    spec!(
        "is_mission_unlocked",
        0x824d_08e8,
        9,
        Mission,
        Verified,
        [("mission", String, false)],
        [("unlocked", Boolean)],
        "Returns whether a mission is currently unlocked."
    ),
    spec!(
        "notoriety_set",
        0x824d_4520,
        9,
        Notoriety,
        Verified,
        [("faction", String, false), ("level", Integer, false)],
        [],
        "Sets the current notoriety level for a faction."
    ),
    spec!(
        "npc_exists",
        0x824d_4c78,
        9,
        Character,
        Verified,
        [("character", String, false)],
        [("exists", Boolean)],
        "Returns whether a named NPC object currently resolves."
    ),
    spec!(
        "on_tagged",
        0x824d_7170,
        9,
        Trigger,
        Guessed,
        [("callback", Callback, false), ("tagged_object", Any, false)],
        [],
        "Registers or clears the callback for a tagging-spot event."
    ),
    spec!(
        "player_controls_enable",
        0x824d_92f0,
        9,
        Hud,
        Verified,
        [],
        [],
        "Enables player input after a cutscene, modal state, or mission lock."
    ),
    spec!(
        "props_get",
        0x824d_9818,
        9,
        Mission,
        Verified,
        [("faction", String, false)],
        [("props", Integer)],
        "Returns the accumulated respect/props score for a faction."
    ),
    spec!(
        "tagging_spot_disable",
        0x824d_c848,
        9,
        Activity,
        Guessed,
        [("spot", Any, false)],
        [],
        "Disables interaction with a tagging spot."
    ),
    spec!(
        "teleport_vehicle",
        0x824d_cd50,
        9,
        Vehicle,
        Verified,
        [("vehicle", String, false), ("destination", Any, false)],
        [],
        "Moves a vehicle to a named destination object or navpoint."
    ),
    spec!(
        "vehicle_speed_override",
        0x824e_1160,
        9,
        Vehicle,
        Verified,
        [("vehicle", String, false), ("speed", Number, false)],
        [],
        "Overrides the commanded speed of a vehicle."
    ),
    spec!(
        "distance_display_on",
        0x824c_bbf0,
        8,
        Hud,
        Verified,
        [
            ("object", String, false),
            ("near", Number, false),
            ("far", Number, false),
            ("x", Number, false),
            ("y", Number, false)
        ],
        [],
        "Enables and configures the HUD distance display for an object."
    ),
    spec!(
        "ingame_effect_remove_navpoint",
        0x824c_f440,
        8,
        Hud,
        Verified,
        [("navpoint", String, false)],
        [],
        "Removes the in-game marker/effect attached to a navpoint."
    ),
    spec!(
        "on_take_damage",
        0x824d_7218,
        8,
        Trigger,
        Verified,
        [("callback", Callback, false), ("object", String, false)],
        [],
        "Registers or clears a received-damage callback for a character or vehicle."
    ),
    spec!(
        "player_controls_disable",
        0x824d_9228,
        8,
        Hud,
        Verified,
        [],
        [],
        "Disables player input while a mission or cutscene owns control."
    ),
    spec!(
        "vehicle_disable_flee",
        0x824d_edd0,
        8,
        Vehicle,
        Verified,
        [("vehicle", String, false), ("disabled", Boolean, false)],
        [],
        "Sets whether a vehicle may enter flee behavior."
    ),
    spec!(
        "cellphone_remove",
        0x824c_9130,
        6,
        Phone,
        Verified,
        [("entry", String, false)],
        [],
        "Removes a registered cellphone call or message entry."
    ),
    spec!(
        "notoriety_set_desired_vehicle_count",
        0x824d_4490,
        6,
        Notoriety,
        Verified,
        [("faction", String, false), ("count", Integer, false)],
        [],
        "Sets the desired number of response vehicles for a faction."
    ),
    spec!(
        "set_animation_state",
        0x824d_a2a0,
        6,
        Character,
        Verified,
        [("character", String, false), ("state", String, false)],
        [],
        "Sets the named animation state on a character."
    ),
    spec!(
        "set_far_clip",
        0x824d_afe8,
        6,
        Rendering,
        Verified,
        [("distance", Number, false)],
        [],
        "Sets the camera far clipping distance used by the current script/cutscene."
    ),
    spec!(
        "set_max_hit_points",
        0x824d_b3b8,
        6,
        Character,
        Verified,
        [("object", String, false), ("hit_points", Number, false)],
        [],
        "Writes the maximum hit-point value for a damageable object."
    ),
    spec!(
        "set_perfect_aim",
        0x824d_b508,
        6,
        Ai,
        Verified,
        [("character", String, false), ("enabled", Boolean, false)],
        [],
        "Enables or disables perfect weapon aim for a character."
    ),
    spec!(
        "thread_check_done",
        0x824d_d1d0,
        6,
        Scheduling,
        Verified,
        [("thread", Handle, false)],
        [("done", Boolean)],
        "Returns true when a scheduler thread handle is no longer live."
    ),
    spec!(
        "audio_is_playing",
        0x824c_7360,
        5,
        Audio,
        Verified,
        [("audio", Any, false)],
        [("playing", Boolean)],
        "Returns whether an audio handle or selected audio instance is still playing."
    ),
    spec!(
        "hud_timer_get_remainder",
        0x824c_e508,
        5,
        Hud,
        Verified,
        [],
        [("seconds", Number)],
        "Returns the remaining time on the active mission HUD timer."
    ),
    spec!(
        "is_vehicle_destroyed",
        0x824d_0b08,
        5,
        Vehicle,
        Verified,
        [("vehicle", String, false)],
        [("destroyed", Boolean)],
        "Returns the destruction state of a named vehicle."
    ),
    spec!(
        "notoriety_get",
        0x824d_4290,
        5,
        Notoriety,
        Verified,
        [("faction", String, false)],
        [("level", Integer)],
        "Returns the current notoriety level for a faction."
    ),
    spec!(
        "pause_menu_objective_force_show",
        0x824c_6c98,
        5,
        Hud,
        Verified,
        [],
        [],
        "Forces the current objective into the pause-menu objective panel."
    ),
    spec!(
        "stronghold_disable",
        0x824d_c170,
        5,
        Mission,
        Guessed,
        [("stronghold", String, false)],
        [],
        "Disables a stronghold definition; this registered name aliases the same address as stronghold_enable."
    ),
    spec!(
        "stronghold_is_player_controlled",
        0x824d_c268,
        5,
        Mission,
        Verified,
        [("stronghold", String, false)],
        [("controlled", Boolean)],
        "Returns whether the player controls the named stronghold."
    ),
    spec!(
        "vehicle_speed_cancel",
        0x824e_11f8,
        5,
        Vehicle,
        Verified,
        [("vehicle", String, false)],
        [],
        "Removes a previously installed vehicle speed override."
    ),
    spec!(
        "activity_cutscene_has_played",
        0x824c_67e8,
        4,
        Activity,
        Verified,
        [("activity", String, false)],
        [("played", Boolean)],
        "Returns whether an activity's cutscene has already been shown."
    ),
    spec!(
        "character_slots_clear_reservations",
        0x824c_9840,
        4,
        Character,
        Verified,
        [],
        [],
        "Clears temporary character-slot reservations."
    ),
    spec!(
        "destroy_group",
        0x824c_bb08,
        4,
        World,
        Verified,
        [("group", String, false)],
        [],
        "Destroys the named object group and releases its members."
    ),
    spec!(
        "door_open",
        0x824c_bde8,
        4,
        World,
        Verified,
        [("door", String, false)],
        [],
        "Requests that a named door or mesh mover open."
    ),
    spec!(
        "fade_get_percent",
        0x824c_c160,
        4,
        Hud,
        Verified,
        [],
        [("percent", Number)],
        "Returns current screen-fade progress, from black to clear as used by the blocking wrappers."
    ),
    spec!(
        "get_char_in_vehicle",
        0x824c_cf68,
        4,
        Vehicle,
        Verified,
        [("vehicle", String, false), ("seat", Integer, false)],
        [("character", StringOrNil)],
        "Returns the occupant name in a vehicle seat, or nil when the seat is empty."
    ),
    spec!(
        "ingame_effect_add_trigger",
        0x824c_f488,
        4,
        Hud,
        Verified,
        [("trigger", String, false), ("effect", String, false)],
        [],
        "Adds a named in-game marker/effect to a trigger."
    ),
    spec!(
        "is_compressed_prologue",
        0x824d_0280,
        4,
        Mission,
        Verified,
        [],
        [("compressed", Boolean)],
        "Reports whether the game is running the compressed prologue flow."
    ),
    spec!(
        "mission_end_failure",
        0x824d_2d58,
        4,
        Mission,
        Verified,
        [("mission", String, false), ("reason", String, true)],
        [],
        "Ends a mission in failure, optionally recording a failure reason/callback identifier."
    ),
    spec!(
        "npc_go_idle",
        0x824d_4b38,
        4,
        Ai,
        Verified,
        [("character", String, false)],
        [],
        "Stops active NPC tasking and requests the idle behavior."
    ),
    spec!(
        "npc_ragdoll",
        0x824d_5278,
        4,
        Character,
        Verified,
        [("character", String, false), ("duration", Number, false)],
        [],
        "Forces a character into ragdoll for the supplied duration."
    ),
    spec!(
        "on_dismiss",
        0x824d_5d90,
        4,
        Trigger,
        Verified,
        [("callback", Callback, false), ("character", String, false)],
        [],
        "Registers or clears a party/follower dismissal callback."
    ),
    spec!(
        "on_vehicle_enter",
        0x824d_7a20,
        4,
        Trigger,
        Verified,
        [("callback", Callback, false), ("vehicle", String, false)],
        [],
        "Registers or clears a vehicle-enter callback."
    ),
    spec!(
        "on_vehicle_exit",
        0x824d_7b48,
        4,
        Trigger,
        Verified,
        [("callback", Callback, false), ("vehicle", String, false)],
        [],
        "Registers or clears a vehicle-exit callback."
    ),
    spec!(
        "scripted_cutscene_playing",
        0x824d_ad78,
        4,
        Cutscene,
        Verified,
        [("playing", Boolean, false)],
        [("active", Boolean)],
        "Queries the scripted-cutscene state used by the wrapper; the boolean argument selects the relevant mode."
    ),
    spec!(
        "set_cant_flee_flag",
        0x824d_a520,
        4,
        Ai,
        Verified,
        [("character", String, false), ("cant_flee", Boolean, false)],
        [],
        "Sets whether a character is allowed to flee."
    ),
    spec!(
        "set_unrecruitable_flag",
        0x824d_b920,
        4,
        Character,
        Verified,
        [
            ("character", String, false),
            ("unrecruitable", Boolean, false)
        ],
        [],
        "Sets whether a character may be recruited as a follower."
    ),
    spec!(
        "tagging_set_difficulty_level",
        0x824d_c7e8,
        4,
        Activity,
        Verified,
        [("level", Integer, false)],
        [],
        "Sets the tagging activity difficulty level."
    ),
    spec!(
        "unlockable_unlock",
        0x824d_e758,
        4,
        Mission,
        Verified,
        [("unlockable", String, false)],
        [],
        "Marks a named unlockable as available."
    ),
    spec!(
        "confessionals_allow_free_one",
        0x824c_9de8,
        3,
        Activity,
        Verified,
        [("enabled", Boolean, false)],
        [],
        "Allows or disallows one free confessional interaction."
    ),
    spec!(
        "delay_do",
        0x824c_baa8,
        3,
        Scheduling,
        Verified,
        [],
        [("delta_seconds", Number)],
        "Returns the current simulation/frame delta used by ug_lib.delay."
    ),
    spec!(
        "forced_target_set",
        0x824c_cc88,
        3,
        Ai,
        Verified,
        [("character", String, false), ("target", String, false)],
        [],
        "Sets a forced AI target for a character."
    ),
    spec!(
        "hud_bar_disable_sound",
        0x824c_e2e0,
        3,
        Hud,
        Verified,
        [],
        [],
        "Disables sound feedback on the active HUD bar."
    ),
    spec!(
        "human_check_resource_loaded",
        0x824c_e810,
        3,
        Character,
        Verified,
        [("character", String, false)],
        [("loaded", Boolean)],
        "Returns whether the character's required resource has finished loading."
    ),
    spec!(
        "is_demo_execution",
        0x824e_19c8,
        3,
        Script,
        Verified,
        [],
        [("demo", Boolean)],
        "Returns the engine demo-execution mode flag."
    ),
    spec!(
        "mission_end_success",
        0x824d_2de0,
        3,
        Mission,
        Verified,
        [("mission", String, false)],
        [],
        "Ends the named mission successfully and commits its rewards/state."
    ),
    spec!(
        "mission_set_next_props_req",
        0x824d_3200,
        3,
        Mission,
        Guessed,
        [("faction", String, false), ("required_props", Any, false)],
        [],
        "Stores the props/respect requirement used when selecting the next mission."
    ),
    spec!(
        "mission_start",
        0x824d_32d0,
        3,
        Mission,
        Verified,
        [("mission", String, false)],
        [],
        "Requests that the named mission be started by the mission manager."
    ),
    spec!(
        "on_damage",
        0x824d_5a60,
        3,
        Trigger,
        Verified,
        [
            ("callback", Callback, false),
            ("object", String, false),
            ("fraction", Number, false)
        ],
        [],
        "Registers or clears a damage-threshold callback; the third argument is the health fraction threshold."
    ),
    spec!(
        "on_random_obj_killed",
        0x824d_6b28,
        3,
        Trigger,
        Guessed,
        [
            ("callback", Callback, false),
            ("mission", String, false),
            ("object_kind", Integer, false)
        ],
        [],
        "Registers a callback for a random killed object of the requested kind; ug_lib uses kinds 1, 2, and 3."
    ),
    spec!(
        "play_action_check_done",
        0x824d_8bf8,
        3,
        Character,
        Verified,
        [("character", String, false), ("threshold", Number, false)],
        [("done", Boolean)],
        "Polls whether a character action has completed past the supplied blend/timeout threshold."
    ),
    spec!(
        "shop_set_open_at_night",
        0x824d_bbc8,
        3,
        Activity,
        Verified,
        [("shop", String, false), ("open", Boolean, false)],
        [],
        "Sets whether a shop is open during the night."
    ),
    spec!(
        "turn_vulnerable",
        0x824d_e358,
        3,
        Character,
        Verified,
        [("character", String, false)],
        [],
        "Clears invulnerability and returns a character to ordinary damage handling."
    ),
    spec!(
        "vehicle_disable_chase",
        0x824d_ed60,
        3,
        Vehicle,
        Verified,
        [("vehicle", String, false), ("disabled", Boolean, false)],
        [],
        "Sets whether a vehicle may enter chase behavior."
    ),
    spec!(
        "ambient_cop_spawn_disable",
        0x824c_6dc0,
        2,
        Notoriety,
        Verified,
        [],
        [],
        "Disables ambient police spawning."
    ),
    spec!(
        "ambient_cop_spawn_enable",
        0x824c_6da8,
        2,
        Notoriety,
        Verified,
        [],
        [],
        "Enables ambient police spawning."
    ),
    spec!(
        "ambient_gang_spawn_disable",
        0x824c_6df0,
        2,
        Notoriety,
        Verified,
        [],
        [],
        "Disables ambient gang spawning."
    ),
    spec!(
        "ambient_gang_spawn_enable",
        0x824c_6dd8,
        2,
        Notoriety,
        Verified,
        [],
        [],
        "Enables ambient gang spawning."
    ),
    spec!(
        "attack_do",
        0x824c_7228,
        2,
        Ai,
        Verified,
        [("attacker", String, false), ("target", String, false)],
        [("accepted", Boolean)],
        "Starts an attack task and returns whether the task was accepted."
    ),
    spec!(
        "camera_script_is_finished",
        0x824c_83c8,
        2,
        Camera,
        Verified,
        [],
        [("finished", Boolean)],
        "Returns whether the active camera script has completed."
    ),
    spec!(
        "camera_shake_start",
        0x824c_8490,
        2,
        Camera,
        Guessed,
        [
            ("duration", Number, false),
            ("amplitude", Number, false),
            ("frequency", Number, false)
        ],
        [],
        "Starts a camera shake with duration, amplitude, and frequency parameters."
    ),
    spec!(
        "character_remove_vehicle",
        0x824c_9758,
        2,
        Vehicle,
        Verified,
        [("character", String, false)],
        [],
        "Removes a character from its current vehicle and restores world placement."
    ),
    spec!(
        "force_throw_check_done",
        0x824c_c9a0,
        2,
        Character,
        Verified,
        [("character", String, false)],
        [("done", Boolean)],
        "Polls completion of a force-throw task on a character."
    ),
    spec!(
        "get_dist_char_to_char",
        0x824c_d4f8,
        2,
        World,
        Verified,
        [
            ("character_a", String, false),
            ("character_b", String, false)
        ],
        [("distance", Number)],
        "Returns world distance between two named characters."
    ),
    spec!(
        "get_max_hit_points",
        0x824c_dc38,
        2,
        Character,
        Verified,
        [("object", String, false)],
        [("hit_points", Number)],
        "Returns the maximum hit points of a damageable character or object."
    ),
    spec!(
        "hostage_unlock",
        0x824c_e298,
        2,
        Mission,
        Verified,
        [],
        [],
        "Unlocks the hostage-related mission progression flag."
    ),
    spec!(
        "hud_bar_off",
        0x824c_b9d8,
        2,
        Hud,
        Verified,
        [],
        [],
        "Turns off the active mission HUD bar."
    ),
    spec!(
        "hud_bar_set_value",
        0x824c_e368,
        2,
        Hud,
        Verified,
        [("value", Number, false)],
        [],
        "Sets the current value displayed by the active HUD bar."
    ),
    spec!(
        "human_is_ready",
        0x824c_eb90,
        2,
        Character,
        Verified,
        [("character", String, false)],
        [("ready", Boolean)],
        "Returns whether a human character has completed its setup and is ready for tasks."
    ),
];
