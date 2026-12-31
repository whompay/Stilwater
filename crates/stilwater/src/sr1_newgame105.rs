//! newgame105 (s105, USER SR1 playtest #4): NEW GAME must start a clean game.
//! Old: StartGame only re-armed tss01 when no mission was running (`!mission.active() && name == "lc01"`), so a
//! New Game picked from the main menu while a story mission ran (Quit Game -> New Game) kept that mission, its
//! follower (Troy / crew) and objective; completed missions, cash, weapons, notoriety and homies also carried over.
//! Retail: New Game = fresh profile state (no missions done, $0, no weapons) -> tss_intro -> tss01 armed.
//! Same reset for LOAD GAME while a mission runs (old: arm_after_load returned early, mission kept running).
//! STILWATER_NEWGAME105=0 = old behaviour.

use super::Running;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_NEWGAME105").as_deref() != Ok("0"))
}

impl Running {
    /// Drop the running/armed mission (its actors, vehicles and objective go with it), dismiss homies,
    /// leave any car. `next` = the mission to arm (idle, not started).
    fn newgame105_drop_mission(&mut self, next: &str, why: &str) {
        if self.drive.driving() {
            self.drive.exit(&mut self.player);
        }
        let was = self.mission.name().to_owned();
        let active = self.mission.active();
        self.mission = crate::mission::Mission::new(self.cs_packs.clone(), next, false);
        self.peds.homies30_dismiss_all();
        self.frontend.user_waypoint = None;
        log::info!("newgame105: {why}: mission {was} (active {active}) dropped -> {next} armed, homies dismissed");
    }

    /// NEW GAME: fresh player / progress state (as the first boot).
    pub(super) fn newgame105_new_game(&mut self) {
        self.newgame105_drop_mission("tss01", "new game");
        self.saves.missions_done.clear();
        crate::activity145::set_progress(Default::default()); // act145 (#254): respect + activity levels
        crate::music150::from_save(&Default::default()); // play150 #236: no bought songs
        self.saves.play_time = 0.0;
        self.saves.mission_id = "tss01".into();
        let c = &mut self.combat;
        c.ctl.health.health.revive_full();
        c.ctl.wallet.cash = 0;
        let now = c.ctl.now;
        for f in sr_gameplay::Faction::ALL {
            c.ctl.notoriety.reset(f, now);
        }
        c.ctl.projectiles.clear();
        c.pickups.clear();
        c.ctl.inventory = Default::default();
        if crate::save178::on() { // ui178 SAVE178: food / drinks / drugs and their effects, a waiting load, a death sequence
            c.inv168 = Default::default();
            sr_render::drug178::set_level(Default::default());
            self.saves.pending178 = None;
            self.saves.check178 = None;
            self.death33.reset178(&mut self.ragdolls);
        }
        self.shops.respawn = None;
        self.shops.respawn_crib = None;
        if crate::map55::save_on() {
            crate::map55::set_visited(Vec::new());
        }
        log::info!("newgame105: new game -> missions done cleared, cash 0, weapons cleared, notoriety reset");
    }

    /// QA (STILWATER_NEWGAME105_QA=<mission>): start that mission when NEW GAME opens the creator, i.e. a mission
    /// is running when the new game begins (USER #4 repro with --flow-test).
    pub(super) fn newgame105_qa(&mut self) {
        let Ok(m) = std::env::var("STILWATER_NEWGAME105_QA") else { return };
        if m.is_empty() || self.mission.active() { return; }
        self.mission = crate::mission::Mission::new(self.cs_packs.clone(), &m, false);
        self.mission.start();
        log::info!("newgame105 QA: mission {m} started before the new game (active {})", self.mission.active());
    }

    /// LOAD GAME while a mission runs: cancel it first so arm_after_load arms the save's next mission.
    pub(super) fn newgame105_before_load(&mut self) {
        if self.mission.active() {
            self.newgame105_drop_mission("lc01", "load game");
        } else {
            self.peds.homies30_dismiss_all();
        }
    }
}
