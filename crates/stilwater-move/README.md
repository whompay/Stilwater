# stilwater-move

SR1 player locomotion/traversal controller intended to be adopted as
`crates/stilwater/src/player_move.rs`. It is a pure state machine: no file
I/O, renderer, Rapier world ownership, or panic path is hidden inside it.

## Public API

`PlayerMove::new(position, facing, ClipSet)` constructs the controller.
`PlayerMove::update(input, probe, dt) -> Output` is the one call per frame.
`Input` carries camera-relative movement, crouch, sprint, jump/action edges,
and vehicle enter/exit requests. `Output` contains position, velocity, facing,
state, posture, stamina, selected animation name/time/blend, traversal events,
and the vehicle request to forward to `drive.rs`.

Implement `Probe` in `player.rs`. `ground` and `cast_capsule` should delegate
to the existing `PhysicsWorld` raycast and a Rapier capsule shape cast. `ledge`
must perform the SR1 three-part test: forward capsule cast for the wall, a
downward cast from the candidate top for the landing surface, and a clearance
cast at the landing transform. Return `Ledge { lower, upper, normal, band,
landing }`; the controller supplies the height bands. `water` should use the
world water surface query (or return `None` until water collision is exposed).

## Exact wiring

In `crates/stilwater/src/player.rs`, add `mod player_move;` and a
`PlayerMove` field. In the existing `Player::update`/`Player::frame`, after
`receive()` and before the current `Character::update`, construct `Input` from
`WalkKeys`, camera yaw, and the existing edge latches; call `move_controller.update`
with the adapter and `dt`; copy `Output.position`, `velocity`, `facing`, and
the grounded result into the existing `sr_physics::Character`/Player fields.
Do not call `Character::update` as well or movement will be integrated twice.

Use `Output.animation.name` to load/choose the matching `sr-character::Assets`
clip and pass its sampled palette to the existing `Entities::override_player_pose`
or `sr-render::EntityInstance`. Advance animation using `Output.animation.time`;
its `blend` is the current-to-previous TRS cross-fade weight.

In `drive.rs`, turn `Output.vehicle_request` into the existing enter/exit
operation. While `driving()`, pass a vehicle request only for the animation
phase; keep vehicle physics authoritative and call `Player::place` on exit.
The clips are the verified stems `gml1_dr_climb_dr`,
`gml1_dr_climb_nodr`, and the passenger equivalents when present.

## Verified versus guessed

Verified from `sx2_player.answer.md`, `sx2_animsm.answer.md`,
`move_work/gml1_all.txt`, and the extracted animation list: separate walk/run/
sprint/crouch states; stand turns; skid and 180-degree skid turn; jump/air/land;
`gml1_bs_jm_to_gr_low/med/hi`; `gr_sd_*`, `gr_flip_*`, `gr_hop`;
`hl_to_gr_*`; surface swim/tread; and `gml1_dr_climb_dr/nodr`. Sprint stamina
uses the verified single-player values: 10 s use, 9 s recharge, 2 s delay,
0.25 pant threshold. Animation clips are sampled at 60 ticks/s by `sr-anim`.

Not recovered in the recompiled code: physical walk/run/sprint speeds,
acceleration, braking, turn rate, jump impulse/gravity, climb durations, and
ledge geometry distances. Those values in `Tuning::default()` are explicit
GUESS values and are intended to be replaced by PC traces. The controller
does not claim them as retail constants. The height bands are represented as
low <= 0.70 m, medium <= 1.15 m, high <= 1.65 m, also provisional until the
Rapier adapter is compared with the game.

## Tests

The unit tests cover malformed big-endian manifests, NaN input, real clip
selection, sprint depletion, jump/landing, and a guarded real-data test. Run
`cargo test -p stilwater-move`; set `SR1_PACKFILES=<packfiles directory>` for
the guarded real-data test. No build or game run was performed while preparing
this handoff.
