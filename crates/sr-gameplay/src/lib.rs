// SPDX-License-Identifier: Apache-2.0
//! Pure, deterministic SR1 gameplay rules.
//!
//! The crate deliberately has no renderer, physics, script, or actor-store
//! dependency. Callers provide a ray function for weapons and a spawn policy
//! for respawn/response placement. All values are plain Rust data so a later
//! engine can serialize or replay them without depending on platform state.

pub mod combat;
pub mod damage;
pub mod data;
pub mod health;
pub mod notoriety;
pub mod weapon;

pub use combat::{
    ActorId, CombatActor, CombatMode, CombatState, CoverState, Disposition, HeardEvent,
    LastKnownTarget, Personality, RankAttributes, SoundKind, TargetObservation, Team, VisionConfig,
};
pub use damage::{
    DamageEvent, DamageKind, DamagePacket, DamageReceiver, ExplosionProfile, apply_damage,
};
pub use data::{
    NotorietyEventRule, NotorietyLevelDef, NotorietyTables, PlayerMeshDef, SpawnLevelDef,
    SpawnResourceDef, WeaponChoiceDef,
};
pub use health::{
    CashPolicy, DamageResult, DeathCause, Health, HealthConfig, RespawnKind, RespawnPoint,
    RespawnRule, RespawnState, SprintMeter, Wallet,
};
pub use notoriety::{
    DispatchChannel, DispatchRequest, Faction, Notoriety, NotorietyEvent, NotorietyState,
    ResponseProfile, ResponseResource, SpawnRequest,
};
pub use weapon::{
    AmmoType, DamageTarget, FireError, Hit, HitKind, MeleeAttackSet, ProjectileDef, RayHit,
    ReloadState, SpreadDef, SpreadMovement, TargetMovement, TriggerType, Weapon, WeaponClass,
    WeaponState,
};

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use sr_tables::{Table, TableSet};

    #[test]
    fn retail_notoriety_thresholds_and_decay() {
        let mut n = Notoriety::default();
        for (points, level) in [
            (0.0, 0),
            (74.99, 0),
            (75.0, 1),
            (300.0, 2),
            (700.0, 3),
            (1200.0, 4),
            (2500.0, 5),
        ] {
            n.set_points(Faction::Police, points, 0.0);
            assert_eq!(n.get_level(Faction::Police), level);
        }
        n.set_points(Faction::Police, 75.0, 0.0);
        n.tick(7.0, 1.0);
        assert!((n.get_points(Faction::Police) - 75.0).abs() < 0.001);
        n.tick(9.0, 1.0);
        assert!((n.get_points(Faction::Police) - 72.0).abs() < 0.001);
    }

    #[test]
    fn notoriety_event_levels_are_floor_and_cap() {
        let mut n = Notoriety::default();
        n.set_detected(Faction::Police, true);
        // civilian kill: 55 points, levels 1..3: from nothing straight to level 1.
        assert!(n.add_event(Faction::Police, NotorietyEvent::CivilianKill, 0.0));
        n.tick(1.0, 0.0);
        assert_eq!(n.get_level(Faction::Police), 1);
        assert!((n.get_points(Faction::Police) - 75.0).abs() < 0.001);
        assert!(n.add_event(Faction::Police, NotorietyEvent::CivilianKill, 1.0));
        n.tick(2.0, 0.0);
        assert!((n.get_points(Faction::Police) - 130.0).abs() < 0.001);
        // firearm discharge (0 points, 1..1) changes nothing at level 1 ...
        n.add_event(Faction::Police, NotorietyEvent::FirearmDischarge, 2.0);
        n.tick(3.0, 0.0);
        assert!((n.get_points(Faction::Police) - 130.0).abs() < 0.001);
        // ... but lifts level 0 to level 1.
        let mut m = Notoriety::default();
        assert!(m.add_event(Faction::Police, NotorietyEvent::FirearmDischarge, 0.0));
        m.tick(1.0, 0.0);
        assert_eq!(m.get_level(Faction::Police), 1);
        // civilian shooting (20 points, cap level 2) stops below level 3.
        n.set_points(Faction::Police, 690.0, 3.0);
        n.add_event(Faction::Police, NotorietyEvent::CivilianShooting, 3.0);
        n.tick(4.0, 0.0);
        assert_eq!(n.get_level(Faction::Police), 2);
        assert!(n.get_points(Faction::Police) < 700.0);
    }

    #[test]
    fn weapon_record_and_fire_are_deterministic() {
        let xml = br#"<root><Table><Weapon><Name>test</Name><Weapon_Class>shotgun</Weapon_Class><Trigger_Type>single</Trigger_Type><Ammo_Type>bullet</Ammo_Type><Magazine_Size>2</Magazine_Size><Max_Rounds>8</Max_Rounds><Range_Max>50</Range_Max><Refire_Delay>100</Refire_Delay><Damage_Max><NPC_Damage>100</NPC_Damage><Player_Damage>70</Player_Damage></Damage_Max><Damage_Min><NPC_Damage>50</NPC_Damage><Player_Damage>35</Player_Damage></Damage_Min><Damage_Max_Dist>2</Damage_Max_Dist><Damage_Min_Dist>10</Damage_Min_Dist><Fire_Cone_Angle>8</Fire_Cone_Angle><Shots_Per_Round>2</Shots_Per_Round><PlayerWeaponSpread><SpreadMinMax><Player_Spread_Min>0</Player_Spread_Min><Player_Spread_Max>0</Player_Spread_Max></SpreadMinMax></PlayerWeaponSpread></Weapon></Table></root>"#;
        let table = Table::parse("test.xtbl", xml).unwrap();
        let weapon = Weapon::from_record(&table.records()[0]);
        let mut state = WeaponState::new(&weapon, 8);
        let ray = |origin: Vec3, direction: Vec3, _range: f32| {
            Some(RayHit {
                kind: HitKind::Target,
                target: DamageTarget::Npc,
                position: origin + direction * 6.0,
                normal: Vec3::Y,
                distance: 6.0,
            })
        };
        let first = state.fire_all(Vec3::ZERO, Vec3::Z, &ray).unwrap();
        assert_eq!(first.len(), 2);
        assert!((first[0].damage - 75.0).abs() < 0.001);
        assert_eq!(state.magazine, 1);
        assert!(matches!(
            state.fire(Vec3::ZERO, Vec3::Z, &ray),
            Err(FireError::RateLimited)
        ));
        state.advance(0.1);
        let again = state.fire(Vec3::ZERO, Vec3::Z, &ray).unwrap();
        assert_eq!(again.pellet, 0);
    }

    #[test]
    fn health_respawn_and_cash_are_pure() {
        let mut health = Health::new(HealthConfig {
            maximum: 100.0,
            regen_delay_seconds: 2.0,
            regen_per_second: 10.0,
        });
        let result = health.damage(60.0, DeathCause::Damage);
        assert!(!result.killed);
        assert_eq!(health.tick(1.0), 0.0);
        assert_eq!(health.tick(1.0), 10.0);
        let death = health.damage(1000.0, DeathCause::Explosion);
        assert!(death.killed);
        let mut respawn = RespawnState::default();
        respawn.on_damage(
            death,
            5.0,
            RespawnRule {
                kind: RespawnKind::Hospital,
                delay_seconds: 3.0,
                cash_policy: CashPolicy::LoseFraction(0.25),
                restore_health_fraction: 1.0,
            },
        );
        assert!(!respawn.ready(7.9));
        assert!(respawn.ready(8.0));
        let mut wallet = Wallet::new(101);
        respawn.rule.cash_policy.apply(&mut wallet);
        assert_eq!(wallet.cash, 76);
    }

    #[test]
    fn radial_damage_and_combat_overrides_are_deterministic() {
        let profile = ExplosionProfile {
            radius_m: 10.0,
            damage_max: 100.0,
            damage_min: 20.0,
            player_damage_max: Some(50.0),
            player_damage_min: Some(10.0),
            impulse: 20.0,
        };
        let packet = profile
            .packet_at(Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), DamageTarget::Player)
            .unwrap();
        assert!((packet.amount - 30.0).abs() < 0.001);
        let mut receiver = DamageReceiver::new(Health::with_maximum(30.0));
        receiver.explosion_resistance = 0.5;
        let event = apply_damage(&mut receiver, packet, Vec3::X * 5.0);
        assert!((event.applied - 15.0).abs() < 0.001);

        let mut cop = CombatActor::new(7, Team::Police, Vec3::ZERO);
        cop.set_forced_target(Some(42));
        let observation = TargetObservation {
            id: 42,
            team: Team::Playas,
            position: Vec3::Z * 4.0,
            distance_m: 4.0,
            disposition: Disposition::Hostile,
            visible: true,
            threat: 1.0,
        };
        cop.update(0.016, &[observation]);
        assert_eq!(cop.state.target, Some(42));
        assert_eq!(cop.state.mode, CombatMode::Scripted);
        cop.set_forced_target(None);
        cop.took_damage();
        assert_eq!(cop.state.mode, CombatMode::SeekTarget);
    }

    #[test]
    fn real_tables_when_packfiles_are_configured() {
        if std::env::var_os("SR1_PACKFILES").is_none() {
            return;
        }
        let tables = TableSet::open_default().expect("packfiles");
        let weapons = Weapon::load_all(&tables).expect("weapons.xtbl");
        let player = PlayerMeshDef::load_all(&tables).expect("player.xtbl");
        let notoriety = NotorietyTables::load(&tables).expect("notoriety tables");
        assert_eq!(weapons.len(), 51);
        assert_eq!(player.len(), 607);
        assert_eq!(notoriety.levels.len(), 6);
        assert_eq!(notoriety.events.len(), 24);
        assert!(notoriety.profile("police").is_some());
        let n = Notoriety::from_tables(&notoriety);
        assert!(
            n.responses
                .get(&Faction::Police)
                .and_then(|p| p.ordinary.as_ref())
                .and_then(|p| p.level(5))
                .is_some()
        );
    }
}
