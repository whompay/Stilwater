# sr-mission

This is a complete incoming mission/activity layer for the Stilwater engine. It is self-contained: it only depends on `sr-tables`, `thiserror`, and `log`, and does not depend on `sr-script` or the world crate. The adopting agent can use `MissionHooks` to connect those systems without a circular Cargo dependency.

## Public API

`MissionDb::load(&TableSet)` reads the shipped `sr_city_activities.xtbl`, every activity-specific XTBL named by it, `activity_types.xtbl`, `props.xtbl`, `customization_respect_levels.xtbl`, and `mission_help.xtbl`. `MissionDb::load_with_lua(&TableSet, source)` additionally parses the exact `mission_add` and `mission_add_triggerless` calls in `mission_global.lua`, including constant aliases and source lines. `MissionDb::load_with_scripts` also parses district Lua sources for `stronghold_set_cost` and takeover callbacks. `MissionDb::available(&Progress)` applies completion, explicit `mission_unlock`, and the registration's respect/Props gate.

The stock fallback catalog is included because `TableSet` intentionally exposes XTBL files, not arbitrary Lua bytes. It covers all registrations in the recovered `mission_global.lua` (story/debug/TSS/Vice Kings/Rollerz IDs). When the exe or `sr-script` already has the Lua bytes, prefer `load_with_lua`; it replaces the fallback with source-derived values.

`MissionRunner<'a, H>` provides the script-native lifecycle:

- `start`, `start_from_trigger`, `mission_unlock`, `is_unlocked`, `is_complete`, `is_active`;
- `mission_end_success`, `mission_end_failure`, deterministic cleanup and one-shot reward ledger;
- `objective_text`, `objective_help`, `objective_clear`, `waypoint_add`, `waypoint_remove`;
- `register_callback`, `unregister_callback`, `dispatch_callback`, `trigger_enable`, `trigger_disable`;
- `marker_add/remove`, `create_group`, `destroy_group`, `release_to_world`, `teleport`, `cutscene_play`;
- `start_activity`, `activity_cancel`, `activity_complete`, `activity_progress`, and `tick`.

`MissionHooks` is the adapter boundary. Implement it in the exe/script bridge. `call_script` is intentionally a string-function call: stock registrations store Lua global names (`lc01_start`, `lc01_cleanup`, `lc01_success`) and the existing `sr-script` scheduler already resolves those names.

## Data findings

Verified against the extracted packfiles and research copies:

- There is no shipped `missions.xtbl` registry. `mission_global.lua` calls `mission_add` with `(mission, unlock, cleanup, start_navpoint, start_function, icon, cash, respect, respect_cost, optional1, optional2)` and calls `mission_add_triggerless` without the navpoint/icon pair.
- `sr_city_activities.xtbl` contains 34 instance records. Each record has `Name`, `Type`, and `File/Filename`; the referenced file then contains the activity-specific schema. The loader handles all eight types present in `activity_types.xtbl`: Demolition Derby, Escort, Fraud, Hijacking, Pimping, Racing, Trafficking, and Vandalism.
- Activity schemas are not uniform. Racing has nested `Levels/Level/Opponents/OppElement` records with cash/Props awards, names, start points, vehicles, and skills. Other schemas use different nested grids. The loader parses common typed fields and retains all remaining leaves as path/value pairs rather than dropping them or pretending they share the Racing layout.
- `props.xtbl` contains 15 named Props awards. `customization_respect_levels.xtbl` contains five respect thresholds (`0, 101, 401, 1001, 1801`) and clothing bonuses (`0, 10, 15, 20, 25`). `mission_help.xtbl` contains grouped help keys with display-text keys and durations.
- `mission_start.cts` supplies story start navpoints such as `mission_start_lc01`; the mission definition's `start_navpoint` is not a position and must be resolved by the world object registry.
- `lc01.lua` starts with `cutscene_play`, teleports `#PLAYER#`, adds a waypoint, enables two lab triggers, registers enter/exit/mover callbacks, creates groups, adds navpoint markers, displays help/objective text, and ends with `mission_end_success("lc01")`. Cleanup removes callbacks/markers/groups and clears objective text.

The parser is defensive: unclosed calls return `MissionError::Source`, malformed argument counts return `InvalidRegistration`, and unknown constant expressions remain symbolic rather than silently becoming a numeric reward. The fallback catalog contains the verified literal rewards and gates visible in `mission_global.lua`; symbolic values should be replaced by `load_with_lua` when exact retail script bytes are available.

## State machine

The runner is engine-owned, not a claim about an Xbox memory layout:

`Locked -> Available -> Active -> Completed`

or

`Active -> Failed -> Available` (retry is possible after the script re-unlocks it).

`start` requires explicit unlock, the respect/Props gate, and no active mission/activity. It loads `<id>.lua` and the inferred `<id>.cts` resource names through hooks, publishes the active snapshot before invoking the start function, and then calls the Lua start function. This ordering lets start-script natives immediately see the active mission. `finish` calls cleanup, unregisters callbacks and owned markers, clears the waypoint/objective, releases groups, applies a reward once through `Progress::rewards`, updates persistent progression, calls the success function on success, and emits `mission_end` to the host. The exact retail callback order is not recovered; this deterministic order is the integration contract and is isolated in one method.

Respect, Props, cash, gang respect, and territory state are not conflated. The Lua registration's `respect` slot is preserved as `respect_reward`; `RewardSemantics::Props` can be selected by an adopting caller for data known to be a Props reward. Stronghold `props_add(gang, amount)` is a separate typed reward path, not an automatic mission reward.

Active mission/activity state is intentionally runtime-only. The save audit found no mission-progress checkpoints: loading discards active mission/objective/callback/group state. Persist `Progress`, `ActivityProgress`, economy, and unlocked save points in the save system; never serialize `MissionSnapshot` as a resumable mission.

## First story mission native coverage

`first_story_native_coverage()` is the authoritative list for `lc01.lua` plus the `ug_lib.lua` wrappers it invokes. `covered=true` means `sr-mission` exposes a typed operation or hook; it does not claim that another subsystem has implemented the final side effect.

Covered here: `mission_end_success`, objective text/clear, mission help, waypoint add/remove, trigger enable/disable, `on_trigger`, `on_trigger_exit`, `on_mover_destroyed`, navpoint marker add/remove (including minimap and in-game icon payloads), `release_to_world`, `set_mission_author`, `cutscene_play_do`, `teleport_do`, and `create_group_do`.

Still owned by other adapters: `special_spawns_enable`, `cellphone_remove`, persona overrides, `is_dead`, fade natives, `cutscene_play_check_done`, `load_chunk_do`, group completion polling, scheduler natives (`thread_new_do`, `thread_check_done`, `delay_do`, `delay_check_done`, `thread_yield`), notoriety, `patrol`, and combat/attack completion. The exact native name, wrapper, coverage, and reason are available as data so the adopting agent does not have to infer them from this README.

## Tests

The in-memory tests cover Lua registration parsing, nested argument splitting, lifecycle/reward idempotence, and malformed-safe behavior. The real-data test is skipped unless `SR1_PACKFILES` is set and then asserts the shipped activity, Props, respect, and mission-help records are present.

After adoption into the workspace:

```text
SR1_PACKFILES=... cargo test -p sr-mission -- --nocapture
```

No build or game run was performed for this incoming crate, per task rules. The three `.bak_codex_mission` files are backups of the previous incoming attempt.
