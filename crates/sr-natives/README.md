# sr-natives

`sr-natives` is a metadata-only Rust 2024 crate for the Lua native calls used
by the city boot path, ambient district scripts, `ug_lib`, and the first story
mission (`tss01*`). It does not dispatch or mutate engine state. A later host
can use the metadata to validate arguments before routing a call to its
subsystem implementation.

## Public API

- `NATIVES: &'static [NativeSpec]` contains 150 entries, sorted by scoped call
  frequency.
- `native(name)` performs exact-name lookup.
- `aliases(address)` returns all catalogued Lua names for a recompiled function
  address. This is important for the three names sharing `0x824dc170`.
- `by_frequency()` iterates the static slice in report order.
- `NativeSpec` has `name`, `address`, `call_frequency`, `args`, `returns`,
  `subsystem`, `semantics`, and `confidence`.
- `ValueType` distinguishes Lua strings, numbers, integer-converted numbers,
  booleans, tables, scheduler handles, callback names, and unresolved values.
  Object references remain `String`: the shipped scripts use names such as
  `#PLAYER#` and placed object names rather than opaque object pointers.

The result slice is empty for a side-effect native. A result named `handle`
would use `ValueType::Handle`; object query failures that return Lua `nil` are
documented in the semantics while the successful value is represented by its
observed type.

## Evidence and confidence

The retail Lua registrar was checked in `generated/saintsrow_recomp.97.cpp`
(`sub_824E1AD0`). Its active records contain a name pointer and the recompiled
function address. The address-to-function map was cross-checked against
`generated/saintsrow_init.cpp` and the `DEFINE_REX_FUNC(sub_...)` bodies in
`generated/*.cpp`. The function-name/address list is also preserved in the
research handoff at `Claude outputs/lua_functions.txt`.

The call-frequency scope is the following concrete source set:

```text
sr_city.lua, saintsrow.lua, mission_global.lua, sspawn_scripts.lua, ug_lib.lua
airport.lua, apts.lua, barrio.lua, chinatown.lua, docks.lua, downtown.lua
factory.lua, highend.lua, museum.lua, projects.lua, racetrack.lua, redlight.lua
trainyard.lua, truckyard.lua, vksuburb.lua, wrsuburb.lua, tss01*.lua
```

The scan removes Lua line comments before counting registered native call
tokens. It does not count the other 883 shipped scripts, so its frequencies are
not the all-game frequencies in `docs/sr-script-api.md`. The complete sorted
list is in [NATIVES_REPORT.md](NATIVES_REPORT.md).

`Confidence::Verified` means the name/address, call-site shape, and generated
wrapper result/side-effect shape agree. `Confidence::Guessed` is intentionally
limited to calls where the name and call sites identify the operation but an
optional argument, generic handle, or internal state transition is not resolved
by the available wrapper. In particular, generic marker/audio arguments and
the shared stronghold/mission-author address stay marked guessed.

Important recovered details:

- `on_trigger`, `on_trigger_exit`, `on_death`, and the other callback natives
  receive callback name first, then object name. An empty callback unregisters
  the event.
- `play_custom_action_do` and `attack_do` return a boolean acceptance result;
  `is_dead`, distance queries, `props_get`, scheduler polls, and the listed
  state queries return values used by Lua comparisons.
- `delay_do` returns a float frame delta. `thread_yield` has no result and
  suspends the current coroutine. `thread_check_done` returns a boolean.
- `stronghold_enable`, `stronghold_disable`, and `set_mission_author` are
  separate registered names but share `0x824dc170`; the table does not collapse
  these aliases.
- VPP headers used by the real-data test are big-endian. The test only reads
  the 2 KiB header and never copies or modifies packfile data.

## Testing

After adoption into `stilwater/crates/sr-natives`, run:

```text
SR1_PACKFILES=C:\path\to\extracted\packfiles cargo test -p sr-natives -- --nocapture
```

Without `SR1_PACKFILES`, the catalog invariants and alias tests still run. When
the variable is set, the real-data test opens every `*.vpp_xbox2`, parses its
big-endian header from `&[u8]`, checks the VPP magic/version and directory
record count, and reports a failure for malformed or empty archives.

No engine build is required by this crate. The catalog is intentionally
independent of `mlua`, `sr-world`, and `sr-tables`; those systems can consume the
same metadata without introducing a dependency cycle.

