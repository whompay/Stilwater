// SPDX-License-Identifier: Apache-2.0
//! `--mission-shot <stage>` (with `--screenshot`): drive the mission in the
//! offscreen renderer to a stage, then the caller renders the frame.
//!
//! Stages: `cutscene` (placeholder card), `start` (after the cutscene at the
//! church: objective, help, waypoint), `lab2` (at lab two's entry: interior
//! spawned, NPCs attacking), `lab3` (lab two wrecked, at lab three), `end`
//! (both labs wrecked: mission complete screen). Every step is logged with
//! `Mission::status`.

use super::Mission;
use crate::combat::{Combat, CombatInput};
use crate::entities::Entities;
use crate::peds::Peds;
use crate::player::Player;
use crate::world::World;
use glam::Vec3;
use sr_render::{FlyCamera, Renderer};
use std::collections::HashSet;
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

const DT: f32 = 1.0 / 30.0;

pub struct Ctx<'a> {
    pub mission: &'a mut Mission,
    pub combat: &'a mut Combat,
    pub player: &'a mut Player,
    pub ents: &'a mut Entities,
    pub peds: &'a mut Peds,
    pub cam: &'a mut FlyCamera,
    pub world: &'a mut World,
    pub renderer: &'a mut Renderer,
}

impl Ctx<'_> {
    fn frame(&mut self, keys: &HashSet<KeyCode>) {
        self.player.frame(keys, DT, self.cam, self.world, self.renderer);
        self.mission.update(DT, keys, self.player, self.cam, self.combat, Some(self.renderer));
        self.world.set_variants(self.mission.wanted_variants());
        self.world.update(self.cam.pos, self.renderer, Duration::from_millis(40));
        self.ents.update(DT, self.player, self.renderer);
        self.peds.update(DT, self.player, self.cam, self.world, self.renderer);
        self.combat.update(DT, CombatInput::default(), self.player, self.cam, self.ents, self.peds, self.renderer);
        // No frame is rendered here: flush uploads / free unloaded chunks ourselves.
        self.renderer.wait_idle();
    }

    fn frames(&mut self, n: usize) {
        let keys = HashSet::new();
        for _ in 0..n {
            self.frame(&keys);
        }
    }

    /// Run frames until `done` (real-time timeout, loaders are threads).
    fn until(&mut self, what: &str, secs: u64, done: impl Fn(&Ctx) -> bool) -> bool {
        let t = Instant::now();
        let keys = HashSet::new();
        while t.elapsed() < Duration::from_secs(secs) {
            if done(self) {
                log::info!("mission-shot: {what} after {:.1}s | {}", t.elapsed().as_secs_f32(), self.mission.status());
                return true;
            }
            self.frame(&keys);
            std::thread::sleep(Duration::from_millis(10));
        }
        log::warn!("mission-shot: {what}: timed out after {secs}s | {}", self.mission.status());
        false
    }

    fn on_ground_near(&self, p: Vec3) -> bool {
        self.player.on_ground() && Vec3::new(self.player.position().x - p.x, 0.0, self.player.position().z - p.z).length() < 6.0
    }

    /// Teleport to a navpoint, wait for collision and the world around it.
    fn go(&mut self, nav: &str, offset: Vec3) {
        let Some(p) = self.mission.defs().nav(nav).map(|n| n.pos) else {
            log::warn!("mission-shot: no navpoint {nav}");
            return;
        };
        let target = p + offset;
        Mission::teleport(self.player, self.cam, target, 0.0);
        let pos = self.cam.pos;
        self.world.load_all_near(|_| pos, Some(self.renderer), Duration::from_secs(300));
        // A few frames first: right after the teleport `on_ground` is still last frame's.
        self.frames(5);
        self.until(&format!("on the ground at {nav}"), 120, |c| c.on_ground_near(target));
        log::info!("mission-shot: at {nav}: player {:?} (target {target:?})", self.player.position());
    }

    /// Wreck the equipment of the current lab (E next to it).
    fn wreck(&mut self, drug_nav: &str) {
        self.go(drug_nav, Vec3::new(0.0, 0.0, -1.5));
        let mut keys = HashSet::new();
        keys.insert(KeyCode::KeyE);
        self.frame(&keys);
        self.frames(2);
    }

    /// Point the camera from behind the player at `p`.
    fn look_at(&mut self, p: Vec3) {
        let me = self.player.position() + Vec3::Y * 1.6;
        let d = (p - me).normalize_or(Vec3::NEG_Z);
        self.cam.pos = me - d * 4.5 + Vec3::Y * 1.2;
        self.cam.look_at(p);
    }
}

/// Bring the mission to `stage`. Returns false for an unknown stage.
pub fn run(stage: &str, c: &mut Ctx) -> bool {
    let stage = stage.to_ascii_lowercase();
    if !["cutscene", "start", "lab2", "npc", "lab3", "end"].contains(&stage.as_str()) {
        log::error!("mission-shot: unknown stage {stage} (cutscene, start, lab2, npc, lab3, end)");
        return false;
    }
    c.until("combat loaded", 120, |c| c.combat.loaded());
    c.combat.ctl.inventory.select(1);
    // NPCs shoot while the loaders run in real time: keep the player alive.
    c.combat.ctl.health.health.invulnerable = true;
    c.mission.start();
    if stage == "cutscene" {
        c.frames(60);
        log::info!("mission-shot: {}", c.mission.status());
        return true;
    }
    c.frames(5);
    c.mission.skip_cutscene();
    c.until("teleported after the cutscene", 60, |c| c.mission.script().is_some_and(|s| s.view().cutscene.is_none()) && c.player.active);
    let start = c.mission.marker().map(|m| m.0).unwrap_or_default();
    let pos = c.cam.pos;
    c.world.load_all_near(|_| pos, Some(c.renderer), Duration::from_secs(300));
    c.until("on the ground at the start", 120, |c| c.on_ground_near(start));
    c.frames(60);
    if stage == "start" {
        let wp = c.mission.script().and_then(|s| s.view().waypoint.map(|w| w.1));
        if let Some(wp) = wp {
            let me = c.player.position();
            c.look_at(me + (wp - me).normalize_or(Vec3::NEG_Z) * 20.0);
        }
        return true;
    }
    // Lab two: walk in through the 200 m / 100 m triggers to the entry box.
    c.go("lc01_l2_gps", Vec3::ZERO);
    c.frames(30);
    c.go("lc01_$execute lua script001", Vec3::ZERO);
    c.until("lab two npcs loaded", 120, |c| !c.mission.actors.loading());
    c.frames(90);
    if stage == "npc" {
        // Close-up of the nearest living NPC (checks bodies and guns in hand).
        let me = c.player.position();
        let near = c.mission.actors.list.iter().filter(|a| a.alive).min_by(|a, b| (a.pos - me).length().total_cmp(&(b.pos - me).length()));
        if let Some(a) = near {
            let (p, yaw) = (a.pos, a.yaw);
            let front = Vec3::new(yaw.sin(), 0.0, yaw.cos());
            let side = Vec3::new(front.z, 0.0, -front.x);
            c.cam.pos = p + front * 2.6 + side * 1.0 + Vec3::Y * 1.5;
            c.cam.look_at(p + Vec3::Y * 1.0);
            log::info!("mission-shot: npc close-up of {} at {p:?}", a.name);
        }
        c.combat.ctl.health.health.revive_full();
        return true;
    }
    if stage == "lab2" {
        if let Some(p) = c.mission.defs().nav("lc01_l2_drug").map(|n| n.pos) {
            c.look_at(p);
        }
        c.combat.ctl.health.health.revive_full();
        return true;
    }
    c.wreck("lc01_l2_drug");
    c.combat.ctl.health.health.revive_full();
    c.frames(30);
    c.go("lc01_l3_gps", Vec3::ZERO);
    c.frames(30);
    c.go("lc01_$execute lua script002", Vec3::ZERO);
    c.until("lab three npcs loaded", 120, |c| !c.mission.actors.loading());
    c.frames(60);
    c.combat.ctl.health.health.revive_full();
    if stage == "lab3" {
        if let Some(p) = c.mission.defs().nav("lc01_l3_drug").map(|n| n.pos) {
            c.look_at(p);
        }
        return true;
    }
    c.wreck("lc01_l3_drug");
    c.combat.ctl.health.health.revive_full();
    c.until("mission complete", 30, |c| c.mission.outcome().is_some());
    c.frames(20);
    true
}
