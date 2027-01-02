// SPDX-License-Identifier: Apache-2.0
//! ui178 SAVE178: a loaded save gives back everything that was saved. DEFAULT ON since s190 (run in game: load at start, LOAD GAME, quickload inside lc02), STILWATER_SAVE178=0 = old.
//!
//! What got lost before:
//! - a load before the combat tables were ready (LOAD GAME right after the start): the loader then replaced the whole combat state, so
//!   weapons, cash and health were gone, and a save made in that moment stored the loss -> the gear waits for the tables, saves made
//!   meanwhile keep the loaded gear;
//! - no weapon in hand at the save -> the last gun was in the hand after the load;
//! - the facing of the crib respawn point was saved as 0;
//! - quickload (F8) did less than LOAD GAME: it kept the player in the car, a running mission or activity went on, a death / busted
//!   sequence went on (hospital and 10 % bill after the load).
//!
//! Every load is checked: 2 s later the live state is saved again in memory and compared field by field, differences go to the log.

use crate::combat::Combat;
use crate::savefile::{SaveGame, WeaponState};

pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SAVE178").map_or(true, |v| v.trim() != "0"))
}

/// The weapons carried now, as saved.
pub fn weapons_of(combat: &Combat) -> Vec<WeaponState> {
    let sel = combat.ctl.inventory.selected;
    combat.ctl.inventory.slots.iter().enumerate().filter_map(|(i, s)| {
        let s = s.as_ref()?;
        Some(WeaponState { id: s.state.weapon.name.clone(), owned: true, equipped: sel == Some(i), magazine: s.state.magazine.min(u16::MAX as u32) as u16, reserve: s.state.reserve })
    }).collect()
}

/// Health, cash and weapons of a save into the live state (needs the loaded weapon tables).
pub fn give_gear(g: &SaveGame, combat: &mut Combat) {
    combat.ctl.health.health.set_current(g.player.health);
    combat.ctl.wallet.cash = g.player.cash;
    combat.ctl.inventory = Default::default();
    let mut lost = Vec::new();
    for w in g.player.weapons.iter().filter(|w| w.owned) {
        let Some(i) = combat.give_weapon(&w.id, w.reserve, true) else { lost.push(w.id.clone()); continue };
        if let Some(s) = combat.ctl.inventory.slots[i].as_mut() {
            s.state.magazine = (w.magazine as u32).min(s.state.weapon.magazine_size);
            s.state.reserve = w.reserve.min(s.state.weapon.max_rounds);
        }
        if w.equipped { combat.ctl.inventory.selected = Some(i); }
    }
    if on() && !g.player.weapons.iter().any(|w| w.owned && w.equipped) { combat.ctl.inventory.selected = None; }
    if !lost.is_empty() { log::warn!("save178: weapons not in weapons.xtbl, not given: {lost:?}"); }
}

/// The gear of a load that still waits goes into a save made meanwhile.
pub fn keep_pending(pending: &SaveGame, g: &mut SaveGame) {
    g.player.health = pending.player.health;
    g.player.cash = pending.player.cash;
    g.player.weapons = pending.player.weapons.clone();
}

/// Crib respawn facing, kept in the crib record's free `respawn_navpoint` text (old saves: "" = 0, as before).
pub fn yaw_text(yaw: f32) -> String {
    format!("yaw {yaw}")
}
pub fn yaw_of(text: &str) -> f32 {
    text.strip_prefix("yaw ").and_then(|t| t.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0)
}

fn look_lines(t: &str) -> Vec<&str> {
    let mut v: Vec<&str> = t.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    v.sort_unstable();
    v
}

/// Every saved field that differs, as text. `live` = the two states are some seconds apart in a running game: the clock, the play
/// time, the position and the health may have moved a little.
pub fn diff(a: &SaveGame, b: &SaveGame, live: bool) -> Vec<String> {
    let mut out = Vec::new();
    macro_rules! f { ($($p:ident).+) => { if a.$($p).+ != b.$($p).+ { out.push(format!("{}: {:?} != {:?}", stringify!($($p).+), a.$($p).+, b.$($p).+)); } } }
    f!(display_name); f!(profile_id); f!(last_save_point_id);
    f!(player.cash); f!(player.weapons);
    f!(missions); f!(activities); f!(strongholds); f!(cribs); f!(vehicles); f!(stats);
    f!(active_district); f!(total_respect); f!(props); f!(unlocked_save_points);
    if !live {
        f!(engine_build_id); f!(source); f!(play_time_ms); f!(timestamp_ms); f!(sequence);
        f!(player.position); f!(player.yaw); f!(player.health); f!(time_of_day_minutes); f!(unlocked_items); f!(player_look);
        f!(player.notoriety_police); f!(player.notoriety_gangs); f!(player.current_vehicle); // never written by the game: a load starts clean
        return out;
    }
    if look_lines(&a.player_look) != look_lines(&b.player_look) {
        let (x, y) = (look_lines(&a.player_look), look_lines(&b.player_look));
        out.push(format!("player_look: only saved {:?}, only live {:?}", x.iter().filter(|l| !y.contains(l)).collect::<Vec<_>>(), y.iter().filter(|l| !x.contains(l)).collect::<Vec<_>>()));
    }
    let (mut x, mut y) = (a.unlocked_items.clone(), b.unlocked_items.clone());
    x.sort(); y.sort();
    let (only_a, only_b): (Vec<_>, Vec<_>) = (x.iter().filter(|s| !y.contains(s)).cloned().collect(), y.iter().filter(|s| !x.contains(s) && !s.starts_with(crate::map55::SAVE_PREFIX) && !s.starts_with(crate::saves::GAME_TAG)).cloned().collect());
    if !only_a.is_empty() || !only_b.is_empty() { out.push(format!("unlocked_items: only saved {only_a:?}, only live {only_b:?}")); }
    let d = glam::Vec3::from(a.player.position) - glam::Vec3::from(b.player.position);
    if d.length() > 3.0 { out.push(format!("player.position: {:?} != {:?}", a.player.position, b.player.position)); }
    let turn = (a.player.yaw - b.player.yaw).rem_euclid(std::f32::consts::TAU);
    if turn.min(std::f32::consts::TAU - turn) > 0.6 { out.push(format!("player.yaw: {} != {}", a.player.yaw, b.player.yaw)); }
    if b.player.health < a.player.health - 1.0 || b.player.health > a.player.health + 200.0 { out.push(format!("player.health: {} != {}", a.player.health, b.player.health)); }
    let m = (b.time_of_day_minutes as i64 - a.time_of_day_minutes as i64).rem_euclid(1440);
    if m > 30 { out.push(format!("time_of_day_minutes: {} != {}", a.time_of_day_minutes, b.time_of_day_minutes)); }
    if b.play_time_ms + 1 < a.play_time_ms { out.push(format!("play_time_ms: {} != {}", a.play_time_ms, b.play_time_ms)); }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::savefile::*;

    /// A save with every field different from the default.
    fn full() -> SaveGame {
        SaveGame {
            display_name: "Loft".into(),
            profile_id: "p1".into(),
            engine_build_id: "b9".into(),
            source: SaveSource::Crib,
            last_save_point_id: Some("Loft".into()),
            play_time_ms: 123_456,
            timestamp_ms: 987_654,
            sequence: 42,
            player: PlayerState {
                position: [1.5, -2.25, 3.75],
                yaw: 1.25,
                health: 640.0,
                cash: 98_765,
                notoriety_police: 12.5,
                notoriety_gangs: [("vice_kings".to_owned(), 3.5), ("rollerz".to_owned(), 0.5)].into_iter().collect(),
                weapons: vec![
                    WeaponState { id: "glock".into(), owned: true, equipped: false, magazine: 7, reserve: 90 },
                    WeaponState { id: "ak47".into(), owned: true, equipped: true, magazine: 12, reserve: 210 },
                ],
                current_vehicle: Some("car_4dr_standard01".into()),
            },
            missions: vec![MissionRecord { id: "tss01".into(), completed: true, unlocked: true, attempts: 3, completion_time_ms: 5, cash_rewarded: 6, respect_rewarded: 7, props_rewarded: 8 }],
            activities: vec![ActivityRecord { id: "lc_chop01".into(), completed_tiers: 0b101, best_tier: 2, cash_earned: 900, props_earned: 11 }],
            unlocked_items: vec!["item168:1:blunt".into(), "music150:track".into(), "map55_hood:x".into(), "gamesel56:game=sr1".into()],
            strongholds: vec![StrongholdRecord { id: "s".into(), captured: true, owner: "saints".into(), props: 4, cash: 5 }],
            cribs: vec![CribRecord { id: "Loft".into(), navpoint: "1 2 3".into(), respawn_navpoint: yaw_text(-0.75), garage_id: "g".into(), unlocked: true }],
            vehicles: vec![StoredVehicle { id: "v".into(), model: "m".into(), garage_id: "g".into(), colour: [0.1, 0.2, 0.3, 1.0], damaged: true }],
            stats: vec![
                StatEntry { id: "a".into(), value: StatValue::Integer(-5) },
                StatEntry { id: "b".into(), value: StatValue::Money(6) },
                StatEntry { id: "c".into(), value: StatValue::Milliseconds(7) },
                StatEntry { id: "d".into(), value: StatValue::Float(0.5) },
                StatEntry { id: "e".into(), value: StatValue::Complex { completed: 1, total: 2, extra: vec![3, 4] } },
            ],
            time_of_day_minutes: 1111,
            active_district: "Downtown".into(),
            total_respect: 5000,
            props: 9,
            unlocked_save_points: vec!["church".into()],
            player_look: "skin 3\n\nhair 7\n#wear51:a|b|c|d|e\n".into(),
        }
    }

    #[test]
    fn save178_every_field_round_trip() {
        let g = full();
        let d = SaveGame::default();
        // the sample really differs from the default in every field (a new field must be added to diff + full)
        assert_eq!(diff(&g, &d, false).len(), 29, "{:#?}", diff(&g, &d, false));
        let back = decode(&encode(&g).unwrap()).unwrap();
        let l = diff(&g, &back, false);
        assert!(l.is_empty(), "lost: {l:#?}");
        assert_eq!(g, back);
        assert!(diff(&g, &back, true).is_empty());
        let old = decode(&encode(&d).unwrap()).unwrap(); // an empty save loads
        assert_eq!(diff(&d, &old, false), Vec::<String>::new());
    }

    #[test]
    fn save178_yaw_and_pending_gear() {
        assert_eq!(yaw_of(&yaw_text(-2.5)), -2.5);
        assert_eq!(yaw_of(""), 0.0); // old saves
        assert_eq!(yaw_of("yaw nan"), 0.0);
        // combat tables not loaded: nothing can be given, a save made now must keep the loaded gear
        let g = full();
        // `loaded()` = no loader running: a combat state without a pack folder never starts one and counts as loaded; with a folder the
        // loader's answer waits for `Combat::update`, which this test never calls = the state of a load right after the start
        assert!(Combat::new(None).loaded());
        let combat = Combat::new(Some(std::env::temp_dir().join("save178_no_such_folder")));
        assert!(!combat.loaded());
        let mut now = SaveGame::default();
        now.player.weapons = weapons_of(&combat);
        now.player.cash = combat.ctl.wallet.cash;
        assert!(now.player.weapons.is_empty() && now.player.cash != g.player.cash); // what the old code stored
        keep_pending(&g, &mut now);
        assert_eq!((now.player.cash, now.player.health, now.player.weapons), (g.player.cash, g.player.health, g.player.weapons));
    }
}
