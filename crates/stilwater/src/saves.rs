// SPDX-License-Identifier: Apache-2.0
//! play2: save / load of the player state through [`crate::savefile`]
//! (engine-owned `SRS1` format; no retail save layout is known).
//!
//! Saved: position + facing, health, cash, every weapon (magazine, reserve,
//! selected), the respawn crib, completed missions, time of day and the
//! creator's `player_look` text (kept verbatim for the creator to apply).
//! Notoriety is not saved: a load starts clean (as SR1 does after a save).
//! Files: `<exe dir>\saves\save_00.srs` (crib save), `quick.srs` (F5 / F8).

use crate::combat::Combat;
use crate::player::Player;
use crate::savefile::{CribRecord, MissionRecord, SaveGame, SaveSource, SaveStore, WeaponState};
use crate::shops::Shops;
use glam::Vec3;
use sr_render::FlyCamera;
use std::path::PathBuf;

/// Slot written by a crib save.
pub const CRIB_SLOT: u8 = 0;

/// gamesel56: STILWATER_GAMESEL56 (default ON, =0 old): saves are locked to their game.
pub fn gamesel_on() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(gamesel_on_raw146); } gamesel_on_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn gamesel_on_raw146() -> bool {
    std::env::var("STILWATER_GAMESEL56").map_or(true, |v| v.trim() != "0")
}

/// gamesel56: which game a save belongs to (recorded in `SaveGame::unlocked_items` as
/// `gamesel56:game=sr1|sr2`, no format change; a save without the tag = SR1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Game {
    #[default]
    Sr1,
    Sr2,
}
pub const GAME_TAG: &str = "gamesel56:game=";
impl Game {
    pub fn key(self) -> &'static str {
        match self { Game::Sr1 => "sr1", Game::Sr2 => "sr2" }
    }
    pub fn title(self) -> &'static str {
        match self { Game::Sr1 => "SAINTS ROW", Game::Sr2 => "SAINTS ROW 2" }
    }
}
/// gamesel56: the game a save was written by (untagged = SR1).
pub fn game_of(g: &SaveGame) -> Game {
    match g.unlocked_items.iter().find_map(|s| s.strip_prefix(GAME_TAG)) {
        Some("sr2") => Game::Sr2,
        _ => Game::Sr1,
    }
}
/// gamesel56: record the game in a save.
pub fn set_game(g: &mut SaveGame, game: Game) {
    g.unlocked_items.retain(|s| !s.starts_with(GAME_TAG));
    g.unlocked_items.push(format!("{GAME_TAG}{}", game.key()));
}
/// gamesel56: the one place that decides whether SR2 can be started (the SR2 install the
/// SR2 readers use: SR2_DIR from the installer launcher / Steam; STILWATER_NO_SR2=1 = none).
pub fn sr2_install() -> Option<PathBuf> {
    sr_formats::sr2_vpp::find_sr2_install()
}

pub struct Saves {
    store: SaveStore,
    /// Seconds played (this session plus the loaded save).
    pub play_time: f64,
    /// The creator's look text (`PlayerLook::to_text`); "" = default look.
    pub player_look: String,
    /// Missions completed (ids), e.g. "lc01".
    pub missions_done: Vec<String>,
    /// A loaded save's look text waiting for the creator / body (taken once).
    pub look_to_apply: Option<String>,
    /// Id recorded when the running mission succeeds.
    pub mission_id: String,
    /// gamesel56: the game these saves belong to (SR2 saves live in `saves\\sr2`).
    pub game: Game,
    /// ui178 SAVE178: a loaded save whose gear waits for the combat tables; the loaded save to compare with the live state + seconds left.
    pub pending178: Option<SaveGame>,
    pub check178: Option<(f32, SaveGame)>,
}

impl Saves {
    pub fn new() -> Self {
        let store = std::env::current_exe()
            .ok()
            .and_then(|e| SaveStore::next_to_exe(e).ok())
            .unwrap_or_else(|| SaveStore::new("saves"));
        Self { store, play_time: 0.0, player_look: String::new(), missions_done: Vec::new(), look_to_apply: None, mission_id: "lc01".into(), game: Game::Sr1, pending178: None, check178: None }
    }

    /// gamesel56: the save store of a game (SR1 = `saves`, SR2 = `saves\\sr2`: own slots + quicksave,
    /// so one game can never overwrite the other's saves).
    pub fn for_game(game: Game) -> Self {
        let s = Self::new();
        match game {
            Game::Sr1 => s,
            Game::Sr2 => { let root = s.store.root().join("sr2"); Self { store: SaveStore::new(root), game, ..s } }
        }
    }

    /// gamesel56: refuse a save of the other game.
    fn check_game(&self, g: &SaveGame) -> anyhow::Result<()> {
        let gg = game_of(g);
        if gamesel_on() && gg != self.game {
            anyhow::bail!("this save belongs to {}, not {}", gg.title(), self.game.title());
        }
        Ok(())
    }

    /// gamesel56: minimal SR2 save (feet position, facing, SR2 look text, time of day).
    pub fn sr2_snapshot(&self, feet: Vec3, facing: f32, look: String, hour: f32) -> SaveGame {
        let mut g = SaveGame::default();
        g.display_name = "Stilwater".into();
        g.engine_build_id = env!("CARGO_PKG_VERSION").into();
        g.source = SaveSource::PauseMenu;
        g.play_time_ms = (self.play_time * 1000.0) as u64;
        g.timestamp_ms = crate::savefile::unix_time_ms();
        g.player.position = [feet.x, feet.y, feet.z];
        g.player.yaw = facing;
        g.player_look = look;
        g.time_of_day_minutes = (hour.rem_euclid(24.0) * 60.0) as u32;
        g.missions = crate::sr2fix57::missions57(); // sr2fix57: SAVE57 SR2 mission progress
        set_game(&mut g, Game::Sr2);
        g
    }

    pub fn for_mission(mission: Option<&str>) -> Self {
        Self { mission_id: mission.unwrap_or("lc01").to_owned(), ..Self::new() }
    }

    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self { store: SaveStore::new(root), ..Self::new() }
    }

    pub fn quick_path(&self) -> PathBuf {
        self.store.root().join("quick.srs")
    }

    /// The current state as a save.
    pub fn snapshot(&self, player: &Player, combat: &Combat, shops: &Shops, hour: f32, source: SaveSource) -> SaveGame {
        let mut g = SaveGame::default();
        g.display_name = shops.respawn_crib.clone().unwrap_or_else(|| "Stilwater".into());
        g.engine_build_id = env!("CARGO_PKG_VERSION").into();
        g.source = source;
        g.last_save_point_id = shops.respawn_crib.clone();
        g.play_time_ms = (self.play_time * 1000.0) as u64;
        g.timestamp_ms = crate::savefile::unix_time_ms();
        let p = player.position();
        g.player.position = [p.x, p.y, p.z];
        g.player.yaw = player.facing();
        g.player.health = combat.ctl.health.health.current;
        g.player.cash = combat.ctl.wallet.cash;
        let sel = combat.ctl.inventory.selected;
        for (i, s) in combat.ctl.inventory.slots.iter().enumerate() {
            let Some(s) = s else { continue };
            g.player.weapons.push(WeaponState {
                id: s.state.weapon.name.clone(),
                owned: true,
                equipped: sel == Some(i),
                magazine: s.state.magazine.min(u16::MAX as u32) as u16,
                reserve: s.state.reserve,
            });
        }
        if let (Some(c), Some((pos, yaw))) = (&shops.respawn_crib, shops.respawn) {
            g.cribs.push(CribRecord {
                id: c.clone(),
                navpoint: format!("{} {} {}", pos.x, pos.y, pos.z),
                respawn_navpoint: if crate::save178::on() { crate::save178::yaw_text(yaw) } else { String::new() }, // ui178 SAVE178
                garage_id: String::new(),
                unlocked: true,
            });
        }
        for m in &self.missions_done {
            g.missions.push(MissionRecord {
                id: m.clone(),
                completed: true,
                unlocked: true,
                attempts: 1,
                completion_time_ms: 0,
                cash_rewarded: 0,
                respect_rewarded: 0,
                props_rewarded: 0,
            });
        }
        if crate::map55::save_on() { g.unlocked_items.extend(crate::map55::visited_names().into_iter().map(|n| format!("{}{n}", crate::map55::SAVE_PREFIX))); } // map55: explored hoods
        if self.game == Game::Sr1 { crate::music150::to_save(&mut g); } // play150 #236
        if self.game == Game::Sr1 && crate::item168::on() { combat.inv168.to_save(&mut g.unlocked_items); } // wheel168 (#307): item inventory
        if self.game == Game::Sr1 { crate::activity145::to_save(&mut g); } // act145 (#254): respect + activity levels
        if let Some(p) = &self.pending178 { crate::save178::keep_pending(p, &mut g); } // ui178 SAVE178
        g.time_of_day_minutes = (hour.rem_euclid(24.0) * 60.0) as u32;
        g.player_look = crate::sr2_wear::look_with_outfit(&self.player_look); // wear51: + worn SR2 items
        set_game(&mut g, self.game); // gamesel56
        g
    }

    pub fn save_slot(&self, slot: u8, g: &SaveGame) -> anyhow::Result<PathBuf> {
        self.check_game(g)?; // gamesel56
        self.store.save(slot, g).map_err(|e| anyhow::anyhow!("save: {e}"))?;
        Ok(self.store.path(slot).map_err(|e| anyhow::anyhow!("{e}"))?)
    }

    pub fn save_quick(&self, g: &SaveGame) -> anyhow::Result<PathBuf> {
        self.check_game(g)?; // gamesel56
        let bytes = crate::savefile::encode(g).map_err(|e| anyhow::anyhow!("save: {e}"))?;
        let p = self.quick_path();
        std::fs::create_dir_all(self.store.root())?;
        let tmp = p.with_extension("srs.tmp");
        std::fs::write(&tmp, bytes)?;
        std::fs::rename(&tmp, &p)?;
        Ok(p)
    }

    pub fn load_quick(&self) -> anyhow::Result<SaveGame> {
        let bytes = std::fs::read(self.quick_path())?;
        let g = crate::savefile::decode(&bytes).map_err(|e| anyhow::anyhow!("load: {e}"))?;
        self.check_game(&g)?; // gamesel56
        Ok(g)
    }

    pub fn load_slot(&self, slot: u8) -> anyhow::Result<SaveGame> {
        self.store
            .load(slot)
            .map_err(|e| anyhow::anyhow!("load: {e}"))?
            .ok_or_else(|| anyhow::anyhow!("slot {slot} is empty"))
            .and_then(|g| { self.check_game(&g)?; Ok(g) }) // gamesel56
    }

    /// Restore `g` (returns the time of day to set, hours).
    pub fn apply(&mut self, g: &SaveGame, player: &mut Player, camera: &mut FlyCamera, combat: &mut Combat, shops: &mut Shops) -> f32 {
        let [x, y, z] = g.player.position;
        crate::mission::Mission::teleport(player, camera, Vec3::new(x, y, z), if crate::save178::on() { -g.player.yaw } else { g.player.yaw }); // save190: `facing()` is the camera yaw, teleport takes the opposite sign; before, a load turned the player the mirrored way
        let now = combat.ctl.now;
        for f in sr_gameplay::Faction::ALL {
            combat.ctl.notoriety.reset(f, now);
        }
        combat.ctl.projectiles.clear();
        combat.pickups.clear();
        crate::save178::give_gear(g, combat); // health, cash, weapons (moved to save178.rs)
        self.pending178 = (crate::save178::on() && !combat.loaded()).then(|| g.clone()); // ui178: the tables replace the combat state when they arrive
        if self.pending178.is_some() { log::info!("save178: combat tables not ready, gear follows"); }
        self.check178 = crate::save178::on().then(|| (2.0, g.clone()));
        shops.respawn_crib = g.last_save_point_id.clone();
        shops.respawn = g.cribs.first().and_then(|c| {
            let v: Vec<f32> = c.navpoint.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            (v.len() == 3).then(|| (Vec3::new(v[0], v[1], v[2]), crate::save178::yaw_of(&c.respawn_navpoint)))
        });
        self.missions_done = g.missions.iter().filter(|m| m.completed).map(|m| m.id.clone()).collect();
        if crate::map55::save_on() { crate::map55::set_visited(g.unlocked_items.iter().filter_map(|s| s.strip_prefix(crate::map55::SAVE_PREFIX)).map(str::to_owned).collect()); } // map55
        if self.game == Game::Sr1 { crate::music150::from_save(g); } // play150 #236
        if crate::item168::on() { combat.inv168 = crate::item168::Inv::from_save(&g.unlocked_items); } // wheel168 (#307): old saves = empty
        if self.game == Game::Sr1 { crate::activity145::from_save(g); } // act145 (#254)
        self.play_time = g.play_time_ms as f64 / 1000.0;
        self.player_look = g.player_look.clone();
        crate::sr2_wear::outfit_from_look(&g.player_look); // wear51
        self.look_to_apply = (!g.player_look.is_empty()).then(|| g.player_look.clone());
        log::info!(
            "saves: loaded {:?}: cash ${}, health {:.0}, {} weapons, crib {:?}, {} missions, look {} chars",
            g.display_name,
            g.player.cash,
            g.player.health,
            g.player.weapons.len(),
            g.last_save_point_id,
            g.missions.len(),
            g.player_look.len()
        );
        g.time_of_day_minutes as f32 / 60.0
    }
}

impl Saves {
    /// ui178 SAVE178: per frame: hand out waiting gear, 2 s after a load compare the live state with the save (log only).
    pub fn tick178(&mut self, dt: f32, player: &Player, combat: &mut Combat, shops: &Shops, hour: f32) {
        if self.pending178.is_some() && combat.loaded() && let Some(g) = self.pending178.take() {
            crate::save178::give_gear(&g, combat);
            log::info!("save178: gear given after the tables loaded: cash ${}, {} weapons", g.player.cash, g.player.weapons.len());
        }
        if self.pending178.is_some() || self.game != Game::Sr1 { return; }
        if let Some((t, _)) = self.check178.as_mut() { *t -= dt; }
        if self.check178.as_ref().is_some_and(|c| c.0 <= 0.0) && player.ready() && let Some((_, g)) = self.check178.take() {
            let now = self.snapshot(player, combat, shops, hour, g.source);
            let d = crate::save178::diff(&g, &now, true);
            if d.is_empty() { log::info!("save178: check after the load: every saved field is back"); }
            for l in d { log::warn!("save178: check after the load: {l}"); }
        }
    }
}

impl Default for Saves {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use crate::savefile::*;

    /// gamesel56: saves are locked to their game (tag, refuse mismatch, untagged = SR1, own folders).
    #[test]
    fn gamesel56_lock() {
        use super::{Game, Saves, game_of, set_game};
        let root = std::env::temp_dir().join(format!("gamesel56_{}", std::process::id()));
        let sr1 = Saves::with_root(&root);
        let sr2 = Saves { game: Game::Sr2, ..Saves::with_root(root.join("sr2")) };
        let mut old = SaveGame::default(); // pre-gamesel56 save: no tag
        old.player.cash = 7;
        assert_eq!(game_of(&old), Game::Sr1);
        sr1.save_quick(&old).unwrap();
        let g2 = sr2.sr2_snapshot(glam::Vec3::new(1.0, 2.0, 3.0), 0.5, "preset male_white".into(), 14.0);
        assert_eq!(game_of(&g2), Game::Sr2);
        assert!(sr1.save_quick(&g2).is_err(), "SR1 store must refuse an SR2 save");
        sr2.save_quick(&g2).unwrap();
        sr2.save_slot(1, &g2).unwrap();
        assert_eq!(sr1.load_quick().unwrap().player.cash, 7);
        assert!(sr2.load_quick().unwrap().player_look.contains("male_white"));
        // an SR2 file dropped into the SR1 folder is refused, and the other way round
        std::fs::copy(sr2.quick_path(), sr1.quick_path()).unwrap();
        let e = sr1.load_quick().unwrap_err().to_string();
        println!("gamesel56: SR1 loading an SR2 save -> {e}");
        assert!(e.contains("SAINTS ROW 2"));
        let mut t1 = old.clone();
        set_game(&mut t1, Game::Sr1);
        std::fs::write(sr2.quick_path(), encode(&t1).unwrap()).unwrap();
        assert!(sr2.load_quick().is_err());
        let l1 = crate::frontend::list_saves(&sr1);
        let l2 = crate::frontend::list_saves(&sr2);
        println!("gamesel56: sr1 list {:?} sr2 list {:?}", l1.iter().map(|e| (&e.name, e.game)).collect::<Vec<_>>(), l2.iter().map(|e| (&e.name, e.game)).collect::<Vec<_>>());
        assert!(l1.is_empty() && l2.len() == 1 && l2[0].game == Game::Sr2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn look_and_weapons_round_trip() {
        let mut g = SaveGame::default();
        g.player.cash = 1234;
        g.player.weapons.push(WeaponState { id: "ak47".into(), owned: true, equipped: true, magazine: 12, reserve: 90 });
        g.player_look = "skin 3\nhair 7\n".into();
        g.missions.push(MissionRecord {
            id: "lc01".into(),
            completed: true,
            unlocked: true,
            attempts: 1,
            completion_time_ms: 0,
            cash_rewarded: 0,
            respect_rewarded: 0,
            props_rewarded: 0,
        });
        let b = encode(&g).unwrap();
        let back = decode(&b).unwrap();
        assert_eq!(back.player.cash, 1234);
        assert_eq!(back.player.weapons, g.player.weapons);
        assert_eq!(back.player_look, g.player_look);
        assert_eq!(back.missions.len(), 1);
    }
}

/// `--save-demo` (screenshot mode, after `--walk`): give weapons and cash,
/// quicksave to `out\\saves`, scramble the state, quickload, compare.
/// Logs `save-demo: round trip OK` or the differences.
#[allow(clippy::too_many_arguments)]
pub fn screenshot_demo(
    combat: &mut Combat,
    shops: &mut Shops,
    player: &mut Player,
    entities: &mut crate::entities::Entities,
    peds: &mut crate::peds::Peds,
    camera: &mut FlyCamera,
    world: &crate::world::World,
    renderer: &mut sr_render::Renderer,
) -> bool {
    let dt = 1.0 / 30.0;
    let keys = std::collections::HashSet::new();
    let step = |combat: &mut Combat, shops: &mut Shops, player: &mut Player, entities: &mut crate::entities::Entities, peds: &mut crate::peds::Peds, camera: &mut FlyCamera, renderer: &mut sr_render::Renderer| {
        player.frame(&keys, dt, camera, world, renderer);
        entities.update(dt, player, renderer);
        peds.update(dt, player, camera, world, renderer);
        combat.update(dt, Default::default(), player, camera, entities, peds, renderer);
        shops.update(dt, player, camera, combat);
    };
    let t0 = std::time::Instant::now();
    while (!combat.loaded() || !shops.loaded()) && t0.elapsed().as_secs() < 120 {
        step(combat, shops, player, entities, peds, camera, renderer);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut saves = Saves::with_root("out/saves");
    saves.player_look = "# look text from the creator\nskin_tone 3\nhair 12".into();
    saves.missions_done.push("lc01".into());
    combat.give_weapon("ak47", 120, true);
    combat.give_weapon("grenade", 6, true);
    combat.give_weapon("baseball_bat", 0, true);
    combat.ctl.wallet.add(4321);
    combat.ctl.health.health.damage(40.0, sr_gameplay::DeathCause::Damage);
    combat.ctl.inventory.select(5);
    combat.ctl.notoriety.add_points(sr_gameplay::Faction::Police, 500.0, combat.ctl.now);
    let before = saves.snapshot(player, combat, shops, 14.5, crate::savefile::SaveSource::PauseMenu);
    let path = match saves.save_quick(&before) {
        Ok(p) => p,
        Err(e) => {
            log::error!("save-demo: {e:#}");
            return false;
        }
    };
    // Scramble, then load.
    combat.ctl.wallet.cash = 0;
    combat.ctl.inventory = Default::default();
    combat.ctl.health.health.revive_full();
    let start = player.position();
    crate::mission::Mission::teleport(player, camera, start + Vec3::new(5.0, 0.0, 5.0), 0.0);
    saves.player_look.clear();
    let loaded = match saves.load_quick() {
        Ok(g) => g,
        Err(e) => {
            log::error!("save-demo: {e:#}");
            return false;
        }
    };
    saves.apply(&loaded, player, camera, combat, shops);
    for _ in 0..30 {
        step(combat, shops, player, entities, peds, camera, renderer);
    }
    let after = saves.snapshot(player, combat, shops, 14.5, crate::savefile::SaveSource::PauseMenu);
    let mut bad = Vec::new();
    if after.player.cash != before.player.cash {
        bad.push(format!("cash {} != {}", after.player.cash, before.player.cash));
    }
    if after.player.weapons != before.player.weapons {
        bad.push(format!("weapons {:?} != {:?}", after.player.weapons, before.player.weapons));
    }
    if (after.player.health - before.player.health).abs() > 1.0 {
        bad.push(format!("health {} != {}", after.player.health, before.player.health));
    }
    let d = Vec3::from(after.player.position) - Vec3::from(before.player.position);
    if Vec3::new(d.x, 0.0, d.z).length() > 0.5 {
        bad.push(format!("position {:?} != {:?}", after.player.position, before.player.position));
    }
    if after.player_look != before.player_look || after.missions.len() != 1 {
        bad.push("look / missions".into());
    }
    if combat.ctl.notoriety.get_level(sr_gameplay::Faction::Police) != 0 {
        bad.push("notoriety not cleared".into());
    }
    if bad.is_empty() {
        log::info!("save-demo: round trip OK ({}; {} bytes)", path.display(), std::fs::metadata(&path).map_or(0, |m| m.len()));
        shops.say("Quickloaded: round trip OK");
    } else {
        log::error!("save-demo: round trip FAILED: {}", bad.join("; "));
        shops.say("Quickload mismatch");
    }
    combat.ctl.inventory.listing().iter().for_each(|w| log::info!("save-demo: weapon {w:?}"));
    bad.is_empty()
}
