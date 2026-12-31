# sr-gameplay

Pure deterministic gameplay rules for the Saints Row PC recompilation. The crate is intended to be adopted as `stilwater/crates/sr-gameplay`; it does not depend on a renderer, physics engine, actor database, script host, or random-number service.

## Public API

- `NotorietyTables::load(&TableSet)` reads `notoriety_levels.xtbl`, `notoriety.xtbl`, `notoriety_spawn.xtbl`, and `notoriety_despawn.xtbl` through `sr-tables`. `Notoriety` keeps independent police, Los Carnales, Vice Kings, and Rollers state; supports points, levels 0–5, min/max bounds, detection gates, delayed events, decay, response suppression, desired vehicle counts, and deterministic ordinary/roadblock/helicopter dispatch.
- `Notoriety::realize_spawn` turns a dispatch into the exact table-selected NPC, vehicle, tag, and weapon using a caller-provided deterministic sample. The placement policy is intentionally external; the result does not teleport or spawn an actor.
- `Weapon::load_all` reads the complete `weapons.xtbl` record shape. It preserves exact class/trigger/ammo names and parses magazine/reserve, range, refire, NPC refire, NPC/player damage, falloff, cone/pellets, player/NPC spread and movement multipliers, projectile data, melee animations, sound names, flags, ragdoll force, object impulse, and vehicle damage scale.
- `WeaponState::new`, `advance`, `begin_reload`, `commit_reload`, `fire`, and `fire_all` implement ammo, fire-rate gating, deterministic spread, pellet traces, and damage falloff. `RayFn` is `Fn(Vec3, Vec3, f32) -> Option<RayHit>`; the engine supplies collision and target classification.
- `Health` implements bounded damage/healing/regen and reports `DamageResult`. `RespawnState`, `RespawnPoint`, and `RespawnRule` cover hospital/checkpoint selection, delay, health restoration policy, and cash policy. `Wallet` is saturating and non-negative. `SprintMeter` contains the verified single-player and multiplayer metered-sprint durations.
- `DamagePacket`, `DamageReceiver`, and `ExplosionProfile` keep ballistic/melee/explosion/fire/fall damage separate from health and provide radial falloff plus resistance seams. `CombatActor` is the pure AI seam from the combat evidence: faction disposition, vision cones, hearing, forced/priority targets, combat enable/disable, retaliation, cover desire, and police pursuit mode.
- `PlayerMeshDef::load_all` reads the actual `player.xtbl` mesh/variant records. It deliberately does not invent health or movement fields: research shows this table is primarily appearance customization.

## Verified data

The implementation was checked against the first-win records in the shipped `extracted/packfiles/misc.vpp_xbox2` using the big-endian VPP layout in `sr-formats/src/vpp.rs`. The actual records contain 51 weapons, 607 player meshes, 24 notoriety activities, and six notoriety levels.

Verified notoriety levels are limits `0, 75, 300, 700, 1200, 2500`; first-decay delays `15, 8, 8, 8, 8, 0` seconds; decay rates `1, 3, 5, 5, 5, 0` points/second; and roadblock ranges `15–30`, `10–20`, `10–20` seconds at levels 3–5. The response profile parser uses the actual `level_info`, `resource_info`, and `weapon_info` child names, including police/FBI, riot, Los Carnales, Vice Lords, and Rollers records.

Verified weapon field names include `Damage_Max/NPC_Damage`, `Damage_Max/Player_Damage`, optional `Damage_Min/*`, `Damage_Max_Dist`, `Damage_Min_Dist`, `PlayerWeaponSpread`, `NPCWeaponSpread`, `Projectile_Info`, `MeleeAttacks`, `npc_refire_delay`, `Ragdoll_Force_Shoot`, `Object_Bullet_Hit_Impulse_Magnitude`, `Vehicle_Damage_Scale`, and `melee_damage_to_anchored_scaler`. The shipped sample confirms `ak47` as burst/bullet, `spas12` as four pellets with a 9-degree cone, grenade as thrown/projectile data, and baseball bat as melee with zero ammo.

## Inferred or configurable behavior

- The research does not recover the original weapon runtime or AI object layout. Ray collision, projectile integration, animation-time reload commits, hit bones, explosion impulse, and melee hit windows remain engine seams.
- The deterministic cone sampler is a replay-friendly implementation of the table’s spread intent; the exact retail random sequence is unknown. `Fire_Cone_Angle` is treated as a full cone and spread values as degrees at the firing interface.
- `Max_Level == 0` is treated as “no upper level bound” when `Min_Level > 0`, matching the observed civilian/police activity rows; this should be compared with native runtime traces later.
- Health maximum/regen defaults, hospital/checkpoint positions, respawn delay, and death cash loss are not present in the verified player table. They are explicit caller configuration; the default health values are a safe headless policy, not a retail claim.
- `SprintMeter` uses linear integration. The durations and delay come from `metered_sprint.xtbl`, while interpolation details are inferred.

## Testing

The unit tests cover thresholds and decay, delayed deterministic weapon fire and falloff, health/regen/death, respawn delay, cash rounding, and the actual data counts. The real-data test is skipped unless `SR1_PACKFILES` is set.

After adoption, run:

```text
SR1_PACKFILES=<packfile directory> cargo test -p sr-gameplay -- --nocapture
```

No build or game run was performed by this incoming-crate author, per the project coordination rules.
