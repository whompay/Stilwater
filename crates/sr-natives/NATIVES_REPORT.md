# Lua native recovery report

This report is sorted by static call frequency in the requested scope. Counts
are call tokens after stripping Lua line comments from `sr_city` startup
support, ambient district scripts, `ug_lib`, and `tss01*`. The semantics and
typed argument/result contract for each row live in `src/catalog.rs`.

## Scope and evidence

The native name/address pairs come from the active Lua registrar
`generated/saintsrow_recomp.97.cpp:20395-29209`, with address definitions
cross-checked in `generated/saintsrow_init.cpp` and the matching generated
function bodies. The generated wrappers use a result-record type tag and
advance the Lua result pointer for returned values; side-effect calls return a
zero result count. The analyzer database is useful for function/call indexing,
but its string table does not contain the native names, so the registrar is the
authoritative name source.

The clearest direct wrapper checks were:

| Native | Generated evidence | Recovered ABI |
|---|---|---|
| `delay_do` | `saintsrow_recomp.18.cpp:20292-20352` | one float result, frame/game delta |
| `thread_yield` | `saintsrow_recomp.86.cpp:21233-21240` | no result, scheduler suspension |
| `thread_check_done` | `saintsrow_recomp.96.cpp:21287-21353` | one boolean result |
| `is_dead` | `saintsrow_recomp.88.cpp:20753...` | one boolean result |
| `get_dist_char_to_nav` | `saintsrow_recomp.77.cpp:20639...` | one numeric result |
| `play_custom_action_do` | `saintsrow_recomp.39.cpp:21431...` | one boolean acceptance result |
| `on_trigger` | `saintsrow_recomp.105.cpp:21436...` | side effect, no Lua result |
| `trigger_disable` | `saintsrow_recomp.106.cpp:21257...` | side effect, no Lua result |

The Lua call sites independently establish callback-first ordering, mission
argument order, wrapper polling, and object-name conventions. `Confidence::Guessed`
is used only where the generated wrapper leaves a generic/optional argument or
internal state transition unresolved.

## Complete frequency index

| # | Native | Calls | Address | Subsystem | Confidence |
|---:|---|---:|---:|---|---|
| 1 | `play_custom_action_do` | 561 | `0x824d8fb8` | character | verified |
| 2 | `on_trigger` | 157 | `0x824d75b0` | trigger | verified |
| 3 | `trigger_disable` | 127 | `0x824dd7b8` | trigger | verified |
| 4 | `on_death` | 117 | `0x824d5be0` | trigger | verified |
| 5 | `mission_unlock` | 103 | `0x824d3308` | mission | verified |
| 6 | `is_mission_complete` | 90 | `0x824d0860` | mission | verified |
| 7 | `trigger_enable` | 89 | `0x824dd7f8` | trigger | verified |
| 8 | `release_to_world` | 88 | `0x824da180` | world | verified |
| 9 | `thread_yield` | 86 | `0x824dd6a8` | scheduling | verified |
| 10 | `character_add_vehicle` | 74 | `0x824c9550` | vehicle | verified |
| 11 | `thread_kill` | 74 | `0x824dd248` | scheduling | verified |
| 12 | `door_lock` | 71 | `0x824cbd68` | world | verified |
| 13 | `debug_message` | 55 | `0x825cdaa0` | debug | guessed |
| 14 | `character_show` | 51 | `0x824c9488` | character | verified |
| 15 | `stop_custom_actions` | 48 | `0x824dc040` | character | verified |
| 16 | `combat_enable` | 42 | `0x824c9d18` | AI | verified |
| 17 | `fade_in` | 40 | `0x824cbfe8` | HUD | verified |
| 18 | `on_vehicle_destroyed` | 40 | `0x824d7788` | trigger | verified |
| 19 | `mesh_mover_play_action` | 39 | `0x824d1988` | world | verified |
| 20 | `npc_unholster_best_weapon` | 37 | `0x824d5490` | AI | verified |
| 21 | `character_hide` | 35 | `0x824c92e0` | character | verified |
| 22 | `combat_disable` | 33 | `0x824c9cd0` | AI | verified |
| 23 | `is_dead` | 33 | `0x824d02c0` | character | verified |
| 24 | `set_team` | 31 | `0x824db708` | AI | verified |
| 25 | `set_ignore_ai_flag` | 30 | `0x824db1b8` | AI | verified |
| 26 | `set_always_sees_player_flag` | 28 | `0x824da230` | AI | verified |
| 27 | `stronghold_enable` | 28 | `0x824dc170` | mission | guessed |
| 28 | `door_close` | 26 | `0x824cbe48` | world | verified |
| 29 | `modal_begin` | 26 | `0x824d3650` | HUD | verified |
| 30 | `modal_end` | 26 | `0x824d3740` | HUD | verified |
| 31 | `minimap_icon_remove_navpoint` | 24 | `0x824d2470` | HUD | verified |
| 32 | `notoriety_reset` | 24 | `0x824d4418` | notoriety | verified |
| 33 | `group_create_preload` | 22 | `0x824cb188` | streaming | guessed |
| 34 | `team_despawn` | 22 | `0x824dd0b0` | AI | verified |
| 35 | `include` | 20 | `0x824cf0e0` | script | verified |
| 36 | `hud_timer_stop` | 19 | `0x824ce690` | HUD | verified |
| 37 | `ingame_effect_remove_mover` | 19 | `0x824cf518` | HUD | verified |
| 38 | `minimap_icon_remove_mover` | 19 | `0x824d26d0` | HUD | verified |
| 39 | `notoriety_set_min` | 19 | `0x824d4698` | notoriety | verified |
| 40 | `set_unjackable_flag` | 19 | `0x824db8b0` | vehicle | verified |
| 41 | `audio_stop` | 18 | `0x824c8138` | audio | guessed |
| 42 | `notoriety_set_max` | 18 | `0x824d45e0` | notoriety | verified |
| 43 | `objective_text_clear` | 18 | `0x824dc2e8` | HUD | verified |
| 44 | `time_of_day_character_shadows_enable` | 18 | `0x824dd6f0` | lighting | verified |
| 45 | `tree_shadows_enable` | 18 | `0x824dd730` | lighting | verified |
| 46 | `hearing_enable` | 17 | `0x824ce0f0` | AI | guessed |
| 47 | `on_door_opened` | 17 | `0x824d5e30` | trigger | verified |
| 48 | `fat_bones_enable` | 16 | `0x824cc190` | character | verified |
| 49 | `hood_set_owner` | 16 | `0x824ce1e0` | mission | verified |
| 50 | `set_current_hit_points` | 16 | `0x824da6b0` | character | verified |
| 51 | `stronghold_set_awards` | 16 | `0x824dc4f8` | mission | verified |
| 52 | `cellphone_register` | 15 | `0x824c90f8` | phone | guessed |
| 53 | `on_stronghold_reset` | 15 | `0x824d6e78` | trigger | verified |
| 54 | `on_stronghold_takeover_start` | 15 | `0x824d7040` | trigger | verified |
| 55 | `on_stronghold_takeover_success` | 15 | `0x824d70d8` | trigger | verified |
| 56 | `persona_override_persona_stop_all` | 15 | `0x824d8b88` | character | verified |
| 57 | `stronghold_set_cost` | 15 | `0x824dc5b8` | mission | guessed |
| 58 | `stronghold_takeover_success` | 15 | `0x824dc6d8` | mission | verified |
| 59 | `cellphone_has_received_call` | 14 | `0x824c9068` | phone | verified |
| 60 | `cellphone_receive_call` | 14 | `0x824c9010` | phone | verified |
| 61 | `on_trigger_exit` | 14 | `0x824d76a8` | trigger | verified |
| 62 | `stronghold_takeover_failure` | 14 | `0x824dc620` | mission | verified |
| 63 | `get_dist_char_to_nav` | 13 | `0x824cd608` | world | verified |
| 64 | `mesh_mover_reset` | 13 | `0x824d1a30` | world | verified |
| 65 | `distance_display_off` | 12 | `0x824cbd08` | HUD | guessed |
| 66 | `ingame_effect_add_mover` | 12 | `0x824cf308` | HUD | verified |
| 67 | `npc_turn_material` | 12 | `0x824d4998` | character | guessed |
| 68 | `on_entered_water` | 12 | `0x824d5f70` | trigger | verified |
| 69 | `vehicle_pathfind_navmesh_check_done` | 12 | `0x824dff00` | vehicle | guessed |
| 70 | `is_player_in_vehicle` | 11 | `0x824d0a50` | vehicle | verified |
| 71 | `set_mission_author` | 11 | `0x824dc170` | mission | guessed |
| 72 | `character_slots_reserve_for_team` | 10 | `0x824c9878` | character | verified |
| 73 | `is_mission_unlocked` | 9 | `0x824d08e8` | mission | verified |
| 74 | `notoriety_set` | 9 | `0x824d4520` | notoriety | verified |
| 75 | `npc_exists` | 9 | `0x824d4c78` | character | verified |
| 76 | `on_tagged` | 9 | `0x824d7170` | trigger | guessed |
| 77 | `player_controls_enable` | 9 | `0x824d92f0` | HUD | verified |
| 78 | `props_get` | 9 | `0x824d9818` | mission | verified |
| 79 | `tagging_spot_disable` | 9 | `0x824dc848` | activity | guessed |
| 80 | `teleport_vehicle` | 9 | `0x824dcd50` | vehicle | verified |
| 81 | `vehicle_speed_override` | 9 | `0x824e1160` | vehicle | verified |
| 82 | `distance_display_on` | 8 | `0x824cbbf0` | HUD | verified |
| 83 | `ingame_effect_remove_navpoint` | 8 | `0x824cf440` | HUD | verified |
| 84 | `on_take_damage` | 8 | `0x824d7218` | trigger | verified |
| 85 | `player_controls_disable` | 8 | `0x824d9228` | HUD | verified |
| 86 | `vehicle_disable_flee` | 8 | `0x824dedd0` | vehicle | verified |
| 87 | `cellphone_remove` | 6 | `0x824c9130` | phone | verified |
| 88 | `notoriety_set_desired_vehicle_count` | 6 | `0x824d4490` | notoriety | verified |
| 89 | `set_animation_state` | 6 | `0x824da2a0` | character | verified |
| 90 | `set_far_clip` | 6 | `0x824dafe8` | rendering | verified |
| 91 | `set_max_hit_points` | 6 | `0x824db3b8` | character | verified |
| 92 | `set_perfect_aim` | 6 | `0x824db508` | AI | verified |
| 93 | `thread_check_done` | 6 | `0x824dd1d0` | scheduling | verified |
| 94 | `audio_is_playing` | 5 | `0x824c7360` | audio | verified |
| 95 | `hud_timer_get_remainder` | 5 | `0x824ce508` | HUD | verified |
| 96 | `is_vehicle_destroyed` | 5 | `0x824d0b08` | vehicle | verified |
| 97 | `notoriety_get` | 5 | `0x824d4290` | notoriety | verified |
| 98 | `pause_menu_objective_force_show` | 5 | `0x824c6c98` | HUD | verified |
| 99 | `stronghold_disable` | 5 | `0x824dc170` | mission | guessed |
| 100 | `stronghold_is_player_controlled` | 5 | `0x824dc268` | mission | verified |
| 101 | `vehicle_speed_cancel` | 5 | `0x824e11f8` | vehicle | verified |
| 102 | `activity_cutscene_has_played` | 4 | `0x824c67e8` | activity | verified |
| 103 | `character_slots_clear_reservations` | 4 | `0x824c9840` | character | verified |
| 104 | `destroy_group` | 4 | `0x824cbb08` | world | verified |
| 105 | `door_open` | 4 | `0x824cbde8` | world | verified |
| 106 | `fade_get_percent` | 4 | `0x824cc160` | HUD | verified |
| 107 | `get_char_in_vehicle` | 4 | `0x824ccf68` | vehicle | verified |
| 108 | `ingame_effect_add_trigger` | 4 | `0x824cf488` | HUD | verified |
| 109 | `is_compressed_prologue` | 4 | `0x824d0280` | mission | verified |
| 110 | `mission_end_failure` | 4 | `0x824d2d58` | mission | verified |
| 111 | `npc_go_idle` | 4 | `0x824d4b38` | AI | verified |
| 112 | `npc_ragdoll` | 4 | `0x824d5278` | character | verified |
| 113 | `on_dismiss` | 4 | `0x824d5d90` | trigger | verified |
| 114 | `on_vehicle_enter` | 4 | `0x824d7a20` | trigger | verified |
| 115 | `on_vehicle_exit` | 4 | `0x824d7b48` | trigger | verified |
| 116 | `scripted_cutscene_playing` | 4 | `0x824dad78` | cutscene | verified |
| 117 | `set_cant_flee_flag` | 4 | `0x824da520` | AI | verified |
| 118 | `set_unrecruitable_flag` | 4 | `0x824db920` | character | verified |
| 119 | `tagging_set_difficulty_level` | 4 | `0x824dc7e8` | activity | verified |
| 120 | `unlockable_unlock` | 4 | `0x824de758` | mission | verified |
| 121 | `confessionals_allow_free_one` | 3 | `0x824c9de8` | activity | verified |
| 122 | `delay_do` | 3 | `0x824cbaa8` | scheduling | verified |
| 123 | `forced_target_set` | 3 | `0x824ccc88` | AI | verified |
| 124 | `hud_bar_disable_sound` | 3 | `0x824ce2e0` | HUD | verified |
| 125 | `human_check_resource_loaded` | 3 | `0x824ce810` | character | verified |
| 126 | `is_demo_execution` | 3 | `0x824e19c8` | script | verified |
| 127 | `mission_end_success` | 3 | `0x824d2de0` | mission | verified |
| 128 | `mission_set_next_props_req` | 3 | `0x824d3200` | mission | guessed |
| 129 | `mission_start` | 3 | `0x824d32d0` | mission | verified |
| 130 | `on_damage` | 3 | `0x824d5a60` | trigger | verified |
| 131 | `on_random_obj_killed` | 3 | `0x824d6b28` | trigger | guessed |
| 132 | `play_action_check_done` | 3 | `0x824d8bf8` | character | verified |
| 133 | `shop_set_open_at_night` | 3 | `0x824dbbc8` | activity | verified |
| 134 | `turn_vulnerable` | 3 | `0x824de358` | character | verified |
| 135 | `vehicle_disable_chase` | 3 | `0x824ded60` | vehicle | verified |
| 136 | `ambient_cop_spawn_disable` | 2 | `0x824c6dc0` | notoriety | verified |
| 137 | `ambient_cop_spawn_enable` | 2 | `0x824c6da8` | notoriety | verified |
| 138 | `ambient_gang_spawn_disable` | 2 | `0x824c6df0` | notoriety | verified |
| 139 | `ambient_gang_spawn_enable` | 2 | `0x824c6dd8` | notoriety | verified |
| 140 | `attack_do` | 2 | `0x824c7228` | AI | verified |
| 141 | `camera_script_is_finished` | 2 | `0x824c83c8` | camera | verified |
| 142 | `camera_shake_start` | 2 | `0x824c8490` | camera | guessed |
| 143 | `character_remove_vehicle` | 2 | `0x824c9758` | vehicle | verified |
| 144 | `force_throw_check_done` | 2 | `0x824cc9a0` | character | verified |
| 145 | `get_dist_char_to_char` | 2 | `0x824cd4f8` | world | verified |
| 146 | `get_max_hit_points` | 2 | `0x824cdc38` | character | verified |
| 147 | `hostage_unlock` | 2 | `0x824ce298` | mission | verified |
| 148 | `hud_bar_off` | 2 | `0x824cb9d8` | HUD | verified |
| 149 | `hud_bar_set_value` | 2 | `0x824ce368` | HUD | verified |
| 150 | `human_is_ready` | 2 | `0x824ceb90` | character | verified |

## Open questions for adoption

- The generated wrappers establish numeric result tags and argument positions,
  but several generic `any` values still need a live object-manager audit:
  audio handles, marker/effect handles, group preload optional names, and the
  move/pathfind option tables.
- `stronghold_enable`, `stronghold_disable`, and `set_mission_author` share an
  address. The names are distinct registrations, but the final engine adapter
  should confirm whether the shared implementation branches on the registered
  name or on the argument context.
- `npc_turn_material`, `hearing_enable`, `cellphone_register`, and
  `mission_help_table_do` have stable script call shapes but need their target
  manager structs audited to document all hidden state changes.
- The report is a static call-frequency ranking, not runtime execution counts.
  Cutscene scene variants are included because `tss01*` is explicitly in scope;
  unrelated cutscene/mission packs are not.

