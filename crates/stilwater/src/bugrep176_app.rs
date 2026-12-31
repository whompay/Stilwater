// SPDX-License-Identifier: Apache-2.0
//! fix176 BUGREP176 (#149): what the F11 bug report says about the running game (child of app.rs; writing = bugrep176.rs).

impl super::Running {
    pub(super) fn bug_report176(&mut self) {
        let c = &self.camera;
        let h = self.look.hour;
        let mut t = format!(
            "Game: {}\nCamera: pos {:.1} {:.1} {:.1} yaw {:.0} pitch {:.0}\n",
            if self.sr2.is_some() { "Saints Row 2" } else { "Saints Row" }, c.pos.x, c.pos.y, c.pos.z, c.yaw_deg, c.pitch_deg
        );
        if self.player.active {
            let p = self.player.position();
            t += &format!("Player: pos {:.1} {:.1} {:.1}\nSame spot again: --pos {:.0} {:.0} {:.0} --look {:.0} {:.0}\n", p.x, p.y, p.z, p.x, p.y, p.z, c.yaw_deg, c.pitch_deg);
        }
        if let Some(car) = self.drive.driving_name145() { t += &format!("Driving: {car}\n"); }
        t += &format!("Time of day: {:02}:{:02}\nFPS: {:.0}\n", h as u32, (h.fract() * 60.0) as u32, self.fps);
        if self.sr2.is_none() { t += &format!("Mission: {}\nScreen: {:?}\n", self.mission.status(), self.frontend.screen); }
        if let Some(cs) = self.cutscene.as_ref().filter(|c| !c.finished()) { t += &format!("Cutscene: {} at {:.1} s\n", cs.name, cs.t); }
        let (n, bytes) = self.renderer.texture_stats();
        t += &format!("World: {} of {} chunks loaded, {} waiting; {n} textures, {} MB\n", self.world.loaded_count(), self.world.slots.len(), self.world.loader.pending(), bytes >> 20);
        crate::bugrep176::request(t);
    }
}
