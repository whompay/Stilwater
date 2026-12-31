// SPDX-License-Identifier: Apache-2.0
//! melee16: `STILWATER_MELEE_LIVE=<secs>` scripted live melee check.
//! Walk mode on, then: find the nearest living ped (or mission NPC) within
//! 25 m, face it, walk up to it (W) and press attack (LMB) every
//! `STILWATER_MELEE_EVERY` s (default 0.22 = combo mashing). Screenshots
//! `out/melee_<n>.png` mid-punch (`STILWATER_MELEE_SHOTS`, default 6).
//! Logs every stage (input, move start, hit, target hp) with `melee16`.

use glam::Vec3;
use std::collections::HashSet;
use winit::keyboard::KeyCode;

#[derive(Default)]
pub struct Live {
    secs: Option<f32>,
    init: bool,
    fly: f32,
    t: f32,
    since_press: f32,
    shots: u32,
    max_shots: u32,
    every: f32,
    last_swings: u32,
    last_landed122: u32, // play122: STILWATER_MELEE_HITSHOT=1 = shot on the frame after a hit lands (impact FX)
    shot_wait: f32,
    last_close: f32,
    /// melee17: screenshot prefix (STILWATER_MELEE_TAG, default melee) and a
    /// press budget (STILWATER_MELEE_PRESSES, default unlimited) so a fighter
    /// can be watched hitting back after the player stops.
    tag: String,
    presses: u32,
    max_presses: u32,
    target: Option<u64>,
    /// melee18: STILWATER_MELEE_MOVE=1 keeps W held while attacking;
    /// STILWATER_MELEE_SEQ=N saves N consecutive frames from the 2nd swing.
    hold_w: bool,
    seq_len: u32,
    seq_left: u32,
    seq_done: bool,
    seq_landed128: u32, // play128
    skip: HashSet<u64>,
    best: f32,
    best_t: f32,
    /// melee33: STILWATER_MELEE_STANDOFF=<m> QA: stop at <m> from the ped and
    /// attack (retail: no lock / no lunge past 1.4 m), then walk to ~1.1 m,
    /// turn side-on (STILWATER_MELEE_OFFSET deg, default 90) and attack
    /// (retail: body turns to the ped, hit lands).
    standoff: f32,
    offset: f32,
    phase: u8,
    phase_t: f32,
    phase_presses: u32,
    swing_from: Option<(Vec3, f32, u32)>,
}

impl Live {
    /// The harness is on (renders offscreen every frame).
    pub fn running(&self) -> bool {
        self.secs.is_some()
    }

    /// Returns (run over, screenshot label to capture this frame).
    pub fn frame(
        &mut self,
        dt: f32,
        blocked: bool,
        keys: &mut HashSet<KeyCode>,
        player: &mut crate::player::Player,
        camera: &mut sr_render::FlyCamera,
        combat: &mut crate::combat::Combat,
        peds: &crate::peds::Peds,
    ) -> (bool, Option<String>) {
        if !self.init {
            self.init = true;
            self.secs = std::env::var("STILWATER_MELEE_LIVE").ok().and_then(|v| v.trim().parse().ok());
            self.every = std::env::var("STILWATER_MELEE_EVERY").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.22);
            self.max_shots = std::env::var("STILWATER_MELEE_SHOTS").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(6);
            self.tag = std::env::var("STILWATER_MELEE_TAG").unwrap_or_else(|_| "melee".into());
            self.hold_w = std::env::var("STILWATER_MELEE_MOVE").is_ok_and(|v| v == "1"); // melee18
            self.seq_len = std::env::var("STILWATER_MELEE_SEQ").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            self.standoff = std::env::var("STILWATER_MELEE_STANDOFF").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0); // melee33
            self.offset = std::env::var("STILWATER_MELEE_OFFSET").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(90.0);
            self.max_presses = std::env::var("STILWATER_MELEE_PRESSES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(u32::MAX);
            if let Some(s) = self.secs {
                log::info!("melee16 live: {s} s");
                let hard = s as u64 + 90;
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(hard));
                    log::error!("melee16 live: watchdog exit");
                    crate::exit147(4);
                });
            }
        }
        let Some(end) = self.secs else { return (false, None) };
        if !blocked && !player.active {
            self.fly += dt;
            if self.fly > 2.0 {
                player.toggle(camera);
                self.fly = 0.0;
                log::info!("melee16 live: walk mode on");
            }
            return (false, None);
        }
        if blocked || !player.on_ground() || !combat.loaded() {
            return (false, None);
        }
        self.t += dt;
        keys.remove(&KeyCode::KeyW);
        if self.standoff > 0.0 {
            keys.remove(&KeyCode::KeyS); // melee33
        }
        let me = player.position();
        let mut views = peds.combat_view();
        views.extend(combat.extra_targets.iter().cloned());
        // melee17: stay on the first target (so its reaction / fight-back can be watched).
        let locked = self.target.and_then(|id| views.iter().find(|v| v.id == id && v.alive).map(|v| v.id));
        // melee17: STILWATER_MELEE_FIGHTER=1 picks a ped that fights back.
        let want_fighter = locked.is_none() && std::env::var("STILWATER_MELEE_FIGHTER").is_ok_and(|v| v == "1");
        let target = views
            .iter()
            .filter(|v| v.alive && locked.is_none_or(|id| id == v.id) && !self.skip.contains(&v.id))
            .filter(|v| !want_fighter || peds.would_fight(v.id) || combat.extra_targets.iter().any(|e| e.id == v.id))
            .filter(|v| !std::env::var("STILWATER_MELEE_GANG139").is_ok_and(|g| g == "1") || crate::peds::gang_tag(&v.preset).is_some()) // play139 #183 QA: street gang peds only
            .filter(|v| std::env::var("STILWATER_MELEE_PRESET").map_or(true, |p| v.preset.to_ascii_lowercase().starts_with(&p.to_ascii_lowercase()))) // play122 #107 QA
            .map(|v| (Vec3::new(v.feet.x - me.x, 0.0, v.feet.z - me.z), v))
            .filter(|(d, v)| d.length() < 25.0 && (v.feet.y - me.y).abs() < 3.0)
            .min_by(|a, b| a.0.length().total_cmp(&b.0.length()));
        if let Some((d, v)) = target
            && self.standoff > 0.0
        {
            // melee33: standoff QA (see field doc).
            self.target = Some(v.id);
            let dist = d.length();
            let yaw = (-d.x).atan2(-d.z).to_degrees();
            if dist > 0.6 {
                camera.yaw_deg = (yaw + 55.0).rem_euclid(360.0);
            }
            self.phase_t += dt;
            self.since_press += dt;
            let prev_phase = self.phase;
            match self.phase {
                0 => {
                    if dist > 0.6 {
                        player.set_facing(yaw.to_radians());
                    }
                    if dist > self.standoff && self.phase_t < 20.0 {
                        keys.insert(KeyCode::KeyW);
                    } else {
                        self.phase = 1;
                    }
                }
                1 if !combat.melee.busy() && dist < self.standoff - 0.6 && self.phase_presses < 3 => {
                    keys.insert(KeyCode::KeyS); // ped walked in: back off to the standoff
                    if dist > 0.6 {
                        player.set_facing(yaw.to_radians());
                    }
                }
                1 if !combat.melee.busy() && dist > self.standoff + 0.8 && self.phase_presses < 3 => {
                    keys.insert(KeyCode::KeyW);
                    if dist > 0.6 {
                        player.set_facing(yaw.to_radians());
                    }
                }
                1 | 3 => {
                    if self.phase_t > 0.05 && self.since_press >= 0.9 && self.phase_presses < 3 && !combat.melee.busy() {
                        self.swing_from = Some((me, dist, combat.melee.swings));
                        self.since_press = 0.0;
                        self.phase_presses += 1;
                        self.presses += 1;
                        log::info!("melee33 live: phase {} press {} dist {:.2} facing {:.0} yaw_to_ped {:.0}", self.phase, self.phase_presses, dist, player.facing().to_degrees(), yaw);
                        combat.live_press();
                    }
                    if self.phase_presses >= 3 && self.since_press > 1.5 {
                        self.phase += 1;
                    }
                }
                2 => {
                    if dist > 0.6 {
                        player.set_facing(yaw.to_radians());
                    }
                    if dist > 1.1 && self.phase_t < 15.0 {
                        keys.insert(KeyCode::KeyW);
                    } else {
                        player.set_facing((yaw + self.offset).to_radians());
                        self.phase = 3;
                    }
                }
                _ => {}
            }
            if !combat.melee.busy()
                && let Some((p0, d0, n0)) = self.swing_from
                && combat.melee.swings > n0
            {
                self.swing_from = None;
                log::info!("melee33 live: SWING phase {} travel {:.2} m (ped dist {:.2} -> {:.2}) landed {}", self.phase, Vec3::new(me.x - p0.x, 0.0, me.z - p0.z).length(), d0, dist, combat.melee.landed);
            }
            if self.phase != prev_phase {
                log::info!("melee33 live: phase {} -> {} at dist {:.2} swings {} landed {}", prev_phase, self.phase, dist, combat.melee.swings, combat.melee.landed);
                self.phase_t = 0.0;
                self.phase_presses = 0;
                self.since_press = 0.0;
            }
            if (self.t * 4.0) as i32 != ((self.t - dt) * 4.0) as i32 {
                log::info!("melee33 live: t {:.2} phase {} dist {:.2} facing {:.0} yaw_to_ped {:.0} swings {} landed {} busy {}", self.t, self.phase, dist, player.facing().to_degrees(), yaw, combat.melee.swings, combat.melee.landed, combat.melee.busy());
            }
        } else if let Some((d, v)) = target {
            // melee18: unreachable target (no progress for 3 s) -> try another
            if self.target != Some(v.id) {
                self.best = f32::MAX;
                self.best_t = self.t;
            }
            if d.length() < self.best - 0.3 {
                self.best = d.length();
                self.best_t = self.t;
            }
            if d.length() > 2.0 && self.t - self.best_t > 3.0 {
                log::info!("melee18 live: target {} unreachable at {:.1} m, next", v.id, d.length());
                self.skip.insert(v.id);
                self.target = None;
                return (false, None);
            }
            self.target = Some(v.id);
            let yaw = (-d.x).atan2(-d.z).to_degrees();
            // melee17: side-on view once the player stops punching (watch the ped fight back).
            let side = if let Some(a) = std::env::var("STILWATER_MELEE_SIDECAM139").ok().and_then(|v| v.trim().parse::<f32>().ok()) { a } /* play139 QA: side camera all the time */ else if self.presses >= self.max_presses { 75.0 } else { 0.0 };
            if d.length() > 0.6 {
                camera.yaw_deg = (yaw + side).rem_euclid(360.0); // melee18: no camera flips when on top of the ped
            }
            if d.length() > 0.6 {
                player.set_facing(yaw.to_radians()); // melee18: no facing flips when on top of the ped
            }
            // play129 #63 QA: STILWATER_MELEE_SIDE129=back|front = before the first press, walk to 1.0 m behind / in front of
            // the ped (around it, not through it), then the normal press logic runs (camera side-on via SEQ_CAM).
            let side129 = std::env::var("STILWATER_MELEE_SIDE129").ok().map(|v| v.trim() == "back");
            if let Some(back) = side129
                && self.presses == 0
                && self.t < 15.0
                && let Some(f) = peds.fwd129(v.id)
            {
                let goal = v.feet + f * if back { -1.0 } else { 1.0 };
                let rel = Vec3::new(me.x - v.feet.x, 0.0, me.z - v.feet.z);
                let gr = goal - v.feet;
                let right = Vec3::new(-f.z, 0.0, f.x);
                let wp = if rel.dot(gr) < 0.3 { v.feet + right * if rel.dot(right) >= 0.0 { 1.6 } else { -1.6 } } else { goal };
                let g = Vec3::new(wp.x - me.x, 0.0, wp.z - me.z);
                if g.length() > 0.3 || rel.dot(gr) < 0.3 {
                    player.set_facing((-g.x).atan2(-g.z));
                    keys.insert(KeyCode::KeyW);
                    if (self.t * 2.0) as i32 != ((self.t - dt) * 2.0) as i32 {
                        log::info!("play129 side: back {back} to goal {:.2} ped dist {:.2} behind128 {}", g.length(), d.length(), peds.behind128(v.id, me));
                    }
                    return (false, None);
                }
                log::info!("play129 side: at goal back {back} ped dist {:.2} behind128 {} t {:.1}", d.length(), peds.behind128(v.id, me), self.t);
            }
            if d.length() > 1.15 && !(d.length() < 1.5 && self.t - self.last_close < 0.5) {
                keys.insert(KeyCode::KeyW);
                // play122 #101 QA: STILWATER_MELEE_RUNPRESS=<m> = press while still running in, closer than <m> (moving gun whip)
                let rp = std::env::var("STILWATER_MELEE_RUNPRESS").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
                if rp > 0.0 { self.since_press += dt; }
                if rp > 0.0 && d.length() < rp && self.since_press >= self.every && self.presses < self.max_presses && !combat.melee.busy() {
                    self.since_press = 0.0;
                    self.presses += 1;
                    log::info!("play122 runpress: press at {:.2} m speed {:.2}", d.length(), player.horizontal_speed());
                    combat.live_press();
                }
            } else {
                if self.hold_w && d.length() > 0.9 {
                    keys.insert(KeyCode::KeyW); // melee18: attack while pushing forward
                }
                self.last_close = self.t;
                self.since_press += dt;
                if self.since_press >= self.every && self.presses < self.max_presses {
                    self.since_press = 0.0;
                    self.presses += 1;
                    combat.live_press();
                }
            }
            if (self.t * 2.0) as i32 != ((self.t - dt) * 2.0) as i32 {
                log::info!("melee16 live: t {:.1} target {} {} dist {:.2} swings {} landed {} hp {:.0} player hp {:.0} react {:?}", self.t, v.id, v.preset, d.length(), combat.melee.swings, combat.melee.landed, combat.target_hp(v.id), combat.hud().health, peds.react_state(v.id));
            }
        } else if (self.t * 2.0) as i32 != ((self.t - dt) * 2.0) as i32 {
            log::info!("melee16 live: t {:.1} no ped within 25 m of {:.1}; punching air", self.t, me);
            self.since_press += 0.5;
            if self.since_press >= self.every && self.presses < self.max_presses && std::env::var("STILWATER_MELEE_SIDE129").is_err() /* play129: wait for a ped */ {
                self.presses += 1;
                self.since_press = 0.0;
                combat.live_press();
            }
        }
        // Screenshot ~0.1 s into a move (fist out).
        let mut shot = None;
        // melee18: consecutive-frame sequence (pop check) from the 2nd swing on.
        let seq_swing = std::env::var("STILWATER_MELEE_SEQ_SWING").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(2); // play128: start swing
        let seq_step = std::env::var("STILWATER_MELEE_SEQ_STEP").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1).max(1); // play128: every Nth frame
        let seq_fin = std::env::var("STILWATER_MELEE_SEQ_FINISH").is_ok_and(|v| v == "1"); // play128: start at the first LANDED finisher
        let fin_now = combat.melee.landed > 0 && combat.melee.active.as_ref().is_some_and(|a| a.mv.starts_with("finish")) && combat.melee.landed != self.seq_landed128;
        self.seq_landed128 = combat.melee.landed;
        if self.seq_len > 0 && !self.seq_done && self.seq_left == 0 && if seq_fin { fin_now } else { combat.melee.swings >= seq_swing } {
            self.seq_left = self.seq_len * seq_step;
            self.seq_done = true;
            if let Some(a) = std::env::var("STILWATER_MELEE_SEQ_CAM").ok().and_then(|v| v.trim().parse::<f32>().ok()) { camera.yaw_deg = (camera.yaw_deg + a).rem_euclid(360.0); } // play128: side view for the seq
        }
        if self.seq_left > 0 {
            let k = self.seq_len * seq_step - self.seq_left + 1;
            self.seq_left -= 1;
            if (k - 1) % seq_step != 0 { return (false, None); } // play128
            log::info!("melee18 seq: frame {k} dt {dt:.4}");
            return (false, Some(format!("{}_seq{:03}", self.tag, k)));
        }
        // melee17: after the press budget, a shot every 1.5 s (ped fighting back / player flinch).
        // rag23: STILWATER_MELEE_STRIP=<s> = shot interval after the press budget (ragdoll fall strips; default 1.5).
        let iv = std::env::var("STILWATER_MELEE_STRIP").ok().and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v > 0.01).unwrap_or(1.5);
        let after = self.presses >= self.max_presses && ((self.t / iv) as i32 != ((self.t - dt) / iv) as i32);
        if after && self.shots < self.max_shots {
            self.shots += 1;
            shot = Some(format!("{}_{}", self.tag, self.shots));
        } else if combat.melee.landed != self.last_landed122 && std::env::var("STILWATER_MELEE_HITSHOT").is_ok_and(|v| v == "1") { // play122
            self.last_landed122 = combat.melee.landed;
            if self.shots < self.max_shots {
                self.shots += 1;
                shot = Some(format!("{}_hit{}", self.tag, self.shots));
            }
        } else if combat.melee.swings != self.last_swings {
            self.last_swings = combat.melee.swings;
            self.shot_wait = 0.25; // melee17: target mid-flinch
        } else if self.shot_wait > 0.0 {
            self.shot_wait -= dt;
            if self.shot_wait <= 0.0 && self.shots < self.max_shots && self.t > 1.0 {
                self.shots += 1;
                shot = Some(format!("{}_{}", self.tag, self.shots));
            }
        }
        if self.t >= end {
            keys.remove(&KeyCode::KeyW);
            log::info!("melee16 live: done swings {} landed {} kills {}", combat.melee.swings, combat.melee.landed, combat.kills);
            return (true, shot);
        }
        (false, shot)
    }
}
