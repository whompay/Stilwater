# Ambient traffic 2

This is the s8 adoption bundle; patched master copies are under
`incoming\\s8-traffic\\patched`. No runner, game, or benchmark was invoked. It addresses the traffic task using
the evidence currently available: SR1's `traffic_lanes.xtbl` contains speed
presets (10/20 m/s), not lane geometry.  Lane geometry is therefore derived
from each streamed chunk's vehicle FPBB navmesh, with explicit provisional
policy values in `LaneConfig` and `TrafficConfig`.

## Public API

`LaneGraph::from_chunk(&[u8])` parses one chunk and derives directed,
bidirectional lane edges. `LaneGraph::join` merges currently loaded chunks.
`StreamTrafficChunk::parse` validates the same chunk's nav908 payload and
optional PVS/PVSV bytes; `admits` is the visibility-volume gate.
`TrafficDirector::load_chunk` / `unload_chunk` maintain the graph set.
`TrafficDirector::update(dt, player, hour, ground, factory)` performs
despawn, density-bounded spawning, obstacle-aware driving, intersection edge
selection, and `sr_vehicle::sim::VehicleSim` stepping. The caller owns asset
lookup through `VehicleFactory`; `TrafficCar` exposes its `Car`, transform,
simulation, `VehicleDamage`, and observations. `take_events()` yields spawn,
brake, honk, swerve, intersection, and despawn events. `set_hijacked` protects
a player-owned car from ambient despawn.

The copied `population` modules parse the retail XTBL inputs from `&[u8]` and
provide the table-backed density/archetype layer. The copied `hijack` module
provides `Carjacker::update` and the verified enter/attach/exit trigger seam.

## Exact wiring in the exe

The patched executable adds `crates/stilwater/src/traffic.rs`, wires a
`TrafficRuntime` into `app::Running`, and adds `--traffic-demo` in `main.rs`.

1. In `world.rs`, when a streamed chunk load result contains the original
   chunk bytes, call `traffic.load_chunk(chunk_name, &bytes)`. When the world
   unloads it, call `traffic.unload_chunk(chunk_name)`. Do this on the main
   thread after the existing load result is accepted; do not parse on the GPU
   upload path. If the world result also exposes matching `.pvs`/`.pvsv`
   bytes, call `StreamTrafficChunk::parse(&bytes, pvs, pvsv)` first and keep
   its `admits` check in the candidate-spawn adapter.
2. In `app.rs`'s per-frame `Running` loop, after `world.update(...)` and before
   entity upload/render, gather the player engine-space position, current TOD
   hour, and the loaded collision `Ground` adapter. Call
   `traffic.update(dt, player_pos, look.hour, &ground, &mut factory)`.
3. `factory.make` must select a resource from the population plan / existing
   `sr_vehicle::spawn_list`, load `<name>.car_xbox2`, call
   `sr_vehicle::Car::from_file`, resolve `HandlingParams`, and return those
   three values. Upload `TrafficCar::model` with the existing
   `sr-render::entity` model path; use `TrafficCar::sim.position` and
   `sim.rotation` for `EntityInstance` each frame. Call the existing
   `render_with`/entity upload before the particle pass.
4. Convert `take_events()` into FX/audio: honk and impact events go to the
   existing FX/audio seams; damage outcomes' `EffectRequest`s go to `fx.rs`.
   Apply bullet and collision damage through `damage_bullet` and
   `damage_collision`; skip wrecks in the factory/AI and leave their model for
   the existing wreck renderer.
5. In the existing walk-mode F edge, first build the hijack
   `WorldSnapshot` and call `Carjacker::update`; apply its `AttachPlayer` and
   `SetVehicleDriver` commands to `drive.rs`. On attach, call
   `traffic.set_hijacked(id, true)` and switch the player to the existing
   `Driving` controller. On exit, clear the flag and return the car to traffic
   only after the controller emits the corresponding trigger.

## Corrected `sr-ai::roads` adoption

Replace `crates/sr-ai/src/roads.rs` with the lane-graph implementation in
`src/lane_graph.rs` (or expose it as `sr_ai::lanes` and delete the old portal
planner). The old file is preserved as `replacements/roads_old.rs` solely for
review. The old failing test was testing a portal/funnel follower: sharp
exits saturated the turn rate, cars orbited at junctions, and curb clearance
was measured against triangle portals. The replacement uses triangle-centre
edges, sampled centreline offsets, bounded continuation at the destination
node, and the director's gap controller. Any existing `RoadNet` callers should
be changed to `LaneGraph`/`TrafficDirector`; do not retain both planners.

## Verified vs guessed

Verified: FPBB vehicle-navmesh parsing and adjacency in `sr-ai::navmesh`,
engine-space X mirroring, chunk streaming lifetime, `traffic_lanes.xtbl`
speed values, population table fields/caps, `VehicleSim` public constructor
and `Ground` interface, `VehicleDamage` public hit/collision API, and hijack
attach timing represented by the copied state machine.

Guessed policy: lane centreline interpretation, lane offsets and width,
spawn/despawn radii, target counts, day boundary (06:00--20:00), headway,
intersection choice, honk/swerve thresholds, and resource selection weights.
No retail lane, traffic-light, or reaction constants were recovered; these are
therefore configurable and must not be described as retail parity.

## Tests

The unit tests cover malformed graph inputs through the copied graph tests,
bounded density, bad `dt`, empty graphs, hijack transitions, and table/policy
parsers. Real-data tests in the copied modules return immediately unless
`SR1_PACKFILES` is set. The adopting agent should run the package tests after
copying it into the workspace. No benchmark claim is made here; any later
performance benchmark is valid only at `dist\\bench_spot.txt` (`-697.5 70
609.9 0.9 -0.35 1`).
