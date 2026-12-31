# sr-ai

This incoming crate is a complete pure-logic implementation. It contains no
renderer, ECS, filesystem, or game-launch dependency.

## Current API

`parse_chunk_nav(&[u8]) -> Result<ChunkNav, Error>` reads the `nav908` tail of
a real `.bbchunk_xbox2`. `ChunkNav` preserves the exact seven big-endian arrays
used by the Xbox loader and exposes checked pool/u32/list/auxiliary references.
`PvsvFile::parse` reads the real `.pvsv_xbox2` portal/volume hull format and
`PvsFile::parse` recognizes the legacy `PVS ` visibility header. PVSV/PVS are
visibility data; the compiled navigation payload is inside `nav908`.

`NavPoint`, `GraphBuilder`, `WorldGraph`, `SpatialGraphBuilder`,
`shortest_route`, `nearest_edge`, and `project_to_edge` form the world-space
graph API. Input points are already in the `sr-chunk` engine convention:
right-handed Y-up with `x_engine = -x_game`. Explicit CTS/future-decoder links
should use `GraphBuilder`; `SpatialGraphBuilder` is a bounded same-kind-nearest
fallback for decoded positions without explicit links.

`PopulationTables::from_tables(&TableSet)` reads traffic lane speeds, spawn
categories and groups, neighborhoods, districts/chunk membership, characters,
and vehicles. `parse_cts_regions` / `SpawnRegionIndex` read `$Spawn Name`,
`$Navpoint`, `$Minimum`, `$Maximum`, `$Category`, `$TIME`, `+Ped`, and `+Car`.
`CoordinateSpace::Game` mirrors and reorders CTS AABBs into engine space.

`TrafficSim::new(graph, tables)` creates the simulation and
`TrafficSim::update(dt, player_pos) -> &[AgentState]` advances it. Defaults are
60–150 m spawn, 200 m despawn, 10 m/s regular traffic, 20 m/s highway,
1.35 m/s walking, deterministic 0.85–1.10 traffic variation, lane following,
intersection reservations, leading-agent slowdown, overlap separation,
sidewalk wandering, and a 12 m pedestrian flee radius with hysteresis.
`TrafficSim::try_new` reports invalid graphs; `with_config` sanitizes custom
limits. All malformed input and non-finite update values are handled without
panics.

## Evidence and confidence

Verified from `stilwater/docs/sr-chunk.md`, `crates/sr-chunk/src/tail.rs`,
`research/backrooms/pvsv.py`, `claude_ipc/codex/sx2_traffic.answer.md`,
`claude_ipc/codex/sw_ai_nav.answer.md`, `generated/saintsrow_recomp.7.cpp`,
`generated/saintsrow_recomp.21.cpp`, `generated/saintsrow_recomp.74.cpp`, and
`stilwater/docs/sr-tables.md`: the `nav908` section/counts and record sizes,
loader relocation rules, PVSV records/hulls/groups, XTBL day/night fields,
CTS spawn fields, city/neighborhood ownership, traffic speeds, and X mirroring.

Not verified in the available retail evidence: semantic names for the raw
28-byte fields, road/sidewalk topology, traffic-light right-of-way, exact
category scheduler formula, model streaming eligibility, steering physics,
avoidance distances, the 12 m flee radius, and the 60–150/200 m policy. Those
are explicit approximations. Raw records are retained so a later decoder can
replace graph construction without changing the simulation API.

## Testing

Unit tests cover malformed input, big-endian field overlap, PVSV rejection,
graph validation/routing, CTS mirroring, population budgets, flee movement,
and non-finite updates. With retail data, the adopted workspace crate can run:

```text
SR1_PACKFILES=<path-to-extracted-packfiles> cargo test -p sr-ai -- --nocapture
```

The real-data tests iterate every `.bbchunk_xbox2` exposed by `PackSet`, parse
`nav908`, and load the population XTBL set. This directory is intentionally
outside the workspace until a Claude agent adopts it.

The detailed API and evidence sections above supersede the original short summary below; the implementation now includes the complete parser, graph helpers, table selection, spawn-region handling, routing, diagnostics, and simulation modules.

The original public names remain available, with additional public APIs listed above.

Verified: chunk navigation section layout/counts, X-mirrored engine-space convention supplied by callers, traffic lane speeds, XTBL category fields, and neighborhood fields. Guessed: graph topology supplied by a future decoder, spawn cap of 64, 60–150 m spawn ring, 200 m despawn, lane steering, avoidance, and 12 m pedestrian flee radius.

Test with the adopted crate's normal workspace test command and the `SR1_PACKFILES`-gated real-data tests described above.
