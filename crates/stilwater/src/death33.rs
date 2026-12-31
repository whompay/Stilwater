// SPDX-License-Identifier: Apache-2.0
//! death33: retail SR1 player death ("smoked") flow.
//!
//! Health hits 0 -> the body drops as a physics ragdoll (rag24 ragdoll world, `Ragdolls::player_start`),
//! "YOU'RE SMOKED!" (US_Strings `GAMEPLAY_SMOKED`) on screen, fade to black, wake up at the nearest
//! retail hospital with the hospital bill paid (cash lost), full health, inventory kept.
//! In a mission the mission fails ("You died.", `MISSION_FAILURE_DIED_TEXT`) and the mission's own
//! failure screen replaces the smoked text; the respawn is still the hospital.
//!
//! VERIFIED (retail data):
//! - misc2.vpp gameplay_constants.xtbl `<Death_and_busted>`: Death_Cost 20 (% of cash), Busted_Cost 10,
//!   respawn_delay_ms 1500 (death -> fade starts), fadeout_time_ms 2000.
//! - US_Strings: GAMEPLAY_SMOKED "YOU'RE SMOKED!", HELP_TEXT_HEALTH: "respawn at the nearest Hospital ...
//!   you keep everything in your Inventory, but 20% of the Money you're carrying goes to paying your
//!   Hospital Bill", MISSION_FAILURE_DIED_TEXT "You died.".
//! - Hospitals: the district .cts `#Respawns` entries flagged `+Death` (barrio, downtown, saintsrow,
//!   wrsuburb; navpoint positions / orient below, raw game space).
//! GUESSED: fade read as "starts at 1.5 s, lasts 2.0 s"; black hold 0.5 s + 1.0 s fade in; text fade-in
//! 0.3 s; text style = the SG Failure cluster main text (user_interface.xtbl, 720p y 300); impulse.
//!
//! STILWATER_DEATH33=0 = old (shops.rs crib respawn after 3 s). STILWATER_DEATH33_QA=<s> kills the player
//! <s> seconds after the game starts (repeat every 20 s), for screenshots.

use glam::{Mat4, Vec3};
use std::sync::Mutex;

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_DEATH33").map_or(true, |v| v.trim() != "0"))
}

/// gameplay_constants.xtbl Death_and_busted (VERIFIED).
const DEATH_COST_PCT: f32 = 20.0;
const RESPAWN_DELAY: f32 = 1.5;
const FADEOUT: f32 = 2.0;
/// GUESSED.
const HOLD_BLACK: f32 = 0.5;
const FADE_IN: f32 = 1.0;
const TEXT_IN: f32 = 0.3;
/// US_Strings GAMEPLAY_SMOKED (VERIFIED).
pub(crate) const SMOKED: &str = "YOU'RE SMOKED!";
/// US_Strings MISSION_FAILURE_DIED_TEXT key (mission failure reason).
pub(crate) const DIED_KEY: &str = "MISSION_FAILURE_DIED_TEXT";

/// gameplay_constants.xtbl Busted_Cost (VERIFIED) and US_Strings GAMEPLAY_BUSTED.
const BUSTED_COST_PCT: f32 = 10.0;
pub(crate) const BUSTED: &str = "YOU'RE BUSTED!";

/// `.cts` `#Respawns` `+Busted` police stations (raw game space, orient). VERIFIED.
const POLICE: [(&str, [f32; 3], f32); 3] = [
    ("saintsrow_police_station", [-653.188965, -3.855001, 280.527649], -1.378811),
    ("barrio_$barrio_police_000", [121.180023, -4.000175, 964.161194], 0.013991),
    ("downtown_respawn001", [-963.375854, 14.898148, -987.905945], -0.314159),
];

/// `.cts` `#Respawns` `+Death` (respawn name, start navpoint pos raw game space, orient). VERIFIED.
const HOSPITALS: [(&str, [f32; 3], f32); 4] = [
    ("saintsrow_hospital", [-318.192535, -2.345672, 32.466404], 3.106694),
    ("barrio_$barrio_hospital_000", [200.659317, -3.999923, 736.700195], -0.023591),
    ("downtown_respawn000", [-657.567993, 25.143763, -1246.344482], 1.553345),
    ("wrsuburb_respawn000", [479.949799, 18.577061, -1657.088135], 0.070225),
];

/// Nearest retail hospital to an engine-space point: (name, engine pos, engine yaw).
/// Engine space mirrors X (`(-x, y, z)`), yaw = -orient (mission/defs.rs Nav rule).
pub(crate) fn nearest_hospital(p: Vec3) -> (&'static str, Vec3, f32) {
    nearest(&HOSPITALS, p)
}

fn nearest(list: &[(&'static str, [f32; 3], f32)], p: Vec3) -> (&'static str, Vec3, f32) {
    list
        .iter()
        .map(|(n, g, o)| (*n, Vec3::new(-g[0], g[1], g[2]), -*o))
        .min_by(|a, b| a.1.distance_squared(p).total_cmp(&b.1.distance_squared(p)))
        .unwrap_or(("saintsrow_hospital", Vec3::new(318.192535, -2.345672, 32.466404), -3.106694))
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DeathView {
    pub text: Option<String>,
    pub text_alpha: f32,
    pub black: f32,
}

static VIEW: Mutex<Option<DeathView>> = Mutex::new(None);

#[derive(Default)]
pub(crate) struct Death33 {
    /// Seconds since the player died (None = alive).
    t: Option<f32>,
    respawned: bool,
    in_mission: bool,
    ragdoll: bool,
    model: Mat4,
    pose: Vec<Mat4>,
    qa_clock: f32,
    qa_next: Option<f32>,
    /// Death camera position (eased) and the body point it looks at.
    cam: Option<Vec3>,
    focus: Vec3,
    /// Busted (police) instead of smoked: no ragdoll, police station, 10% cost.
    busted: bool,
    busted_pending: bool,
    /// Died in a car: ragdoll once out.
    rag_pending: bool,
    qa_car: f32,
    qa_car_done: bool,
}

/// GUESSED death camera: pull back / up over the body, eased (frame-rate independent).
const CAM_DIST: f32 = 3.4;
const CAM_UP: f32 = 1.9;
const CAM_RATE: f32 = 2.5;

impl Death33 {
    /// The police busted the player (police.rs): same retail Death_and_busted timing.
    pub(crate) fn start_busted(&mut self) {
        if self.t.is_none() {
            self.busted_pending = true;
        }
    }

    fn start_ragdoll(&mut self, player: &mut crate::player::Player, entities: &crate::entities::Entities, ragdolls: &mut crate::ragdoll::Ragdolls) {
        let (Some(body), Some(g)) = (entities.player_body(), entities.player_global()) else { return };
        let model = entities.player_model();
        let f = player.facing();
        let fwd = Vec3::new(-f.sin(), 0.0, -f.cos());
        let v = player.velocity();
        // GUESSED: keep the run momentum, fall back a little.
        let imp = Vec3::new(v.x, 0.0, v.z) * 0.8 - fwd * 1.6 + Vec3::Y * 0.4;
        self.model = model;
        self.pose = g.to_vec();
        self.ragdoll = ragdolls.player_start(&body.ch.rig, player.physics_mut(), model, g, imp);
    }

    /// ui178 SAVE178: a save was loaded: the running death / busted sequence ends here (no hospital, no bill).
    pub(crate) fn reset178(&mut self, ragdolls: &mut crate::ragdoll::Ragdolls) {
        if self.t.is_none() && !self.busted_pending { return; }
        log::info!("save178: load ends the death sequence at {:.1} s", self.t.unwrap_or(0.0));
        if self.ragdoll { ragdolls.player_stop(); }
        *self = Self { qa_clock: self.qa_clock, qa_next: self.qa_next, qa_car: self.qa_car, qa_car_done: self.qa_car_done, ..Default::default() };
        set_view(None);
    }

    /// The death sequence owns the player (no input, no shots).
    pub(crate) fn busy(&self) -> bool {
        self.t.is_some_and(|_| !self.respawned)
    }

    fn qa(&mut self, dt: f32, player: &crate::player::Player, combat: &mut crate::combat::Combat) {
        // STILWATER_DEATH33_QA=car:<s> = kill after <s> seconds in a car (once).
        if let Some(d) = std::env::var("STILWATER_DEATH33_QA").ok().and_then(|v| v.trim().strip_prefix("car:").and_then(|x| x.parse::<f32>().ok())) {
            self.qa_car = if player.active && player.in_vehicle() && combat.loaded() { self.qa_car + dt } else { 0.0 };
            if self.qa_car >= d && !self.qa_car_done && self.t.is_none() {
                self.qa_car_done = true;
                log::info!("death33 QA: kill the player in a car after {d} s, pos {:.1?}", player.position());
                combat.ctl.health.health.set_current(0.0);
            }
            return;
        }
        // STILWATER_DEATH33_QA=busted:<s> = police bust <s> seconds after the game starts (once).
        if let Some(d) = std::env::var("STILWATER_DEATH33_QA").ok().and_then(|v| v.trim().strip_prefix("busted:").and_then(|x| x.parse::<f32>().ok())) {
            if player.active && combat.loaded() {
                self.qa_clock += dt;
            }
            if self.qa_clock >= d && !self.qa_car_done {
                self.qa_car_done = true;
                if combat.ctl.wallet.cash < 1000 {
                    combat.ctl.wallet.add(1000 - combat.ctl.wallet.cash);
                }
                log::info!("death33 QA: BUSTED at {:.1} s (cash ${}) pos {:.1?}", self.qa_clock, combat.ctl.wallet.cash, player.position());
                self.start_busted();
            }
            return;
        }
        if self.qa_next.is_none() {
            let Some(s) = std::env::var("STILWATER_DEATH33_QA").ok().and_then(|v| v.trim().parse::<f32>().ok()) else { return };
            self.qa_next = Some(s);
        }
        if !(player.active && combat.loaded()) {
            return;
        }
        self.qa_clock += dt;
        if let Some(at) = self.qa_next.filter(|at| self.qa_clock >= *at && self.t.is_none()) {
            if combat.ctl.wallet.cash < 1000 {
                combat.ctl.wallet.add(1000 - combat.ctl.wallet.cash);
            }
            log::info!("death33 QA: kill the player at {:.1} s (cash ${}) pos {:.1?}", self.qa_clock, combat.ctl.wallet.cash, player.position());
            combat.ctl.health.health.set_current(0.0);
            self.qa_next = Some(at + 20.0);
        }
    }

    /// One frame, after combat (body pose) and the ragdoll step.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn frame(
        &mut self,
        dt: f32,
        player: &mut crate::player::Player,
        camera: &mut sr_render::FlyCamera,
        combat: &mut crate::combat::Combat,
        entities: &mut crate::entities::Entities,
        ragdolls: &mut crate::ragdoll::Ragdolls,
        drive: &mut crate::drive::Drive,
        in_mission: bool,
    ) {
        if !on() {
            return;
        }
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        self.qa(dt, player, combat);
        let dead = combat.loaded() && combat.ctl.health.health.is_dead() && player.active;
        if self.t.is_none() && self.busted_pending && player.active {
            self.busted_pending = false;
            self.busted = true;
            self.t = Some(0.0);
            self.respawned = false;
            self.in_mission = in_mission;
            self.ragdoll = false;
            self.pose.clear();
            self.cam = None;
            log::info!("death33: player BUSTED at {:.1?} (mission {in_mission})", player.position());
        }
        if self.t.is_none() {
            self.busted = false;
            if !dead {
                set_view(None);
                return;
            }
            self.t = Some(0.0);
            self.respawned = false;
            self.in_mission = in_mission;
            self.ragdoll = false;
            self.rag_pending = false;
            self.pose.clear();
            self.cam = Some(camera.pos);
            self.focus = player.position() + Vec3::Y * 0.9;
            let in_car = player.in_vehicle();
            if in_car {
                // GUESSED: killed in a car -> out beside it (instant) and the body drops there next frame.
                drive.cancel_seq33(player);
                drive.exit(player);
                self.rag_pending = true;
            } else {
                self.start_ragdoll(player, entities, ragdolls);
            }
            log::info!("death33: player SMOKED at {:.1?} (mission {in_mission}, ragdoll {}, in car {in_car})", player.position(), self.ragdoll);
        } else if self.rag_pending && !self.respawned && player.in_vehicle() {
            drive.cancel_seq33(player);
            drive.exit(player);
        } else if self.rag_pending && !self.respawned && !player.in_vehicle() && entities.player_global().is_some() {
            self.rag_pending = false;
            self.cam = Some(camera.pos);
            self.focus = player.position() + Vec3::Y * 0.9;
            self.start_ragdoll(player, entities, ragdolls);
            log::info!("death33: out of the car at {:.1?}, ragdoll {}", player.position(), self.ragdoll);
        }
        let t = self.t.unwrap_or(0.0) + dt;
        self.t = Some(t);
        if !self.respawned && !player.in_vehicle() && !self.busted {
            if self.ragdoll {
                match ragdolls.player_pose(dt) {
                    Some(w) => {
                        if let Some(p) = w.get(1).map(|m| m.w_axis.truncate()).filter(|p| p.is_finite()) {
                            self.focus = p; // pelvis (pc.rig bone 1)
                        }
                        self.pose = crate::peds::rag_global(self.model, &w);
                    }
                    None => self.ragdoll = false,
                }
            }
            if !self.pose.is_empty() {
                entities.override_player_pose(&self.pose, self.model);
            }
            // death33: the camera pulls back and up and looks down at the body (GUESSED).
            if let Some(c) = self.cam {
                let away = Vec3::new(c.x - self.focus.x, 0.0, c.z - self.focus.z).normalize_or(Vec3::Z);
                let want = self.focus + away * CAM_DIST + Vec3::Y * CAM_UP;
                let k = 1.0 - (-CAM_RATE * dt).exp();
                let c = c + (want - c) * k;
                self.cam = Some(c);
                camera.pos = c;
                camera.look_at(self.focus);
            }
        }
        let black_at = RESPAWN_DELAY + FADEOUT;
        if !self.respawned && t >= black_at {
            self.respawned = true;
            self.cam = None;
            self.rag_pending = false;
            if player.in_vehicle() {
                drive.cancel_seq33(player);
                drive.exit(player); // busted in a car
            }
            ragdolls.player_stop();
            let (name, pos, yaw) = if self.busted { nearest(&POLICE, player.position()) } else { nearest_hospital(player.position()) };
            let pct = if self.busted { BUSTED_COST_PCT } else { DEATH_COST_PCT };
            let cash = combat.ctl.wallet.cash;
            let bill = ((cash.max(0) as f64) * pct as f64 / 100.0).round() as i64;
            combat.ctl.wallet.remove(bill);
            crate::mission::Mission::teleport(player, camera, pos, yaw);
            combat.ctl.health.health.revive_full();
            let now = combat.ctl.now;
            for f in sr_gameplay::Faction::ALL {
                combat.ctl.notoriety.reset(f, now);
            }
            combat.ctl.projectiles.clear();
            log::info!("death33: respawn at {} {name} {pos:.1?} yaw {yaw:.2}, bill ${bill} ({pct}% of ${cash})", if self.busted { "police station" } else { "hospital" });
        }
        let black = if t < RESPAWN_DELAY {
            0.0
        } else if t < black_at {
            (t - RESPAWN_DELAY) / FADEOUT
        } else if t < black_at + HOLD_BLACK {
            1.0
        } else {
            1.0 - (t - black_at - HOLD_BLACK) / FADE_IN
        };
        let text = ((!self.in_mission || self.busted) && t < black_at).then(|| if self.busted { BUSTED } else { SMOKED }.to_owned());
        let text_alpha = (t / TEXT_IN).clamp(0.0, 1.0);
        if t >= black_at + HOLD_BLACK + FADE_IN {
            self.t = None;
            set_view(None);
            return;
        }
        set_view(Some(DeathView { text, text_alpha, black: black.clamp(0.0, 1.0) }));
    }
}

fn set_view(v: Option<DeathView>) {
    if let Ok(mut g) = VIEW.lock() {
        *g = v;
    }
}

fn view() -> Option<DeathView> {
    VIEW.lock().ok().and_then(|g| g.clone())
}

/// HUD: the fade (drawn under mission texts so "MISSION FAILED" stays readable).
pub(crate) fn quads_under(w: u32, h: u32, out: &mut Vec<sr_ui::UiQuad>) {
    if let Some(v) = view().filter(|v| v.black > 0.0) {
        out.push(sr_ui::UiQuad::solid(0.0, 0.0, w as f32, h as f32, [0.0, 0.0, 0.0, v.black]));
    }
}

/// HUD: "YOU'RE SMOKED!" (SG Failure cluster main text position, 720p centre (640, 300); GUESSED style:
/// big font with its outline font, the mission failure red).
pub(crate) fn quads_over(hud: &sr_ui::Hud, w: u32, h: u32, out: &mut Vec<sr_ui::UiQuad>) {
    let Some(v) = view() else { return };
    let Some(text) = v.text.as_deref() else { return };
    let Some(f) = hud.font_big.as_ref().or(hud.font_debug.as_ref()) else { return };
    let (w, h) = (w as f32, h as f32);
    let s = (h / sr_ui::REFERENCE_HEIGHT).max(0.25);
    let a = v.text_alpha.clamp(0.0, 1.0);
    let px = 52.0 * s;
    let tw = f.font.measure(text) * px / f.font.height().max(1) as f32;
    let x = w * 0.5 - tw * 0.5;
    let y = 300.0 * s - px * 0.5;
    match hud.font_big_outline.as_ref() {
        Some(o) => sr_ui::text(out, o, text, x, y, px, [0.0, 0.0, 0.0, 0.9 * a], sr_ui::Align::Left),
        None => sr_ui::text(out, f, text, x + px * 0.06, y + px * 0.06, px, [0.0, 0.0, 0.0, 0.8 * a], sr_ui::Align::Left),
    }
    sr_ui::text(out, f, text, x, y, px, [1.0, 0.3, 0.25, a], sr_ui::Align::Left);
}
