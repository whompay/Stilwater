// SPDX-License-Identifier: Apache-2.0
//! act176 (#254): SR1 Hijacking in the running game (child of act145_app.rs, tables in hijack176.rs). The generated mission spawns
//! the target car with its driver near its retail start point; this file drives it through the streets (the driver of race176_app.rs),
//! runs the timers, turns its damage into the damage meter, stops it, and judges the way back to the warehouse.
use super::Run;
use super::race176_app::{Racer, race176_drive};
use crate::race176::{self as race, Path};
use glam::Vec3;
use sr_vehicle::sim::Controls;

/// Seconds to get back into the hijacked car (GUESSED).
const LEFT_S: f32 = 30.0;
/// Driving speeds of the target (m/s): on his way / attacked (GUESSED).
const CRUISE: f32 = 13.0;
const FLEE: f32 = 25.0;

#[derive(Default)]
pub(super) struct HijackRun {
    path: Path,
    racer: Racer,
    id: Option<sr_physics::VehicleId>,
    /// 0 = look for it, 1 = close, 2 = stopped, 3 = in the car, 4 = over.
    phase: u8,
    t: f32,
    seek: f32,
    lost: f32,
    left: f32,
    /// damage meter 0..1.
    pub meter: f32,
    hp0: Option<f32>,
    leg: u32,
    warned: bool,
    log_t: f32,
    qa_t: f32,
    qa_car: Option<sr_physics::VehicleId>,
    qa_s: u8,
    /// play177: the driver was told to get out; QA: way along the target's path, meter / shots so far.
    told: bool,
    slow_t: f32,
    qa_p: f32,
    qa_m: f32,
}

/// HUD: the damage meter, the seek / lost timer, how long the player may stay out of the car.
pub(super) fn hud(h: &mut crate::mission::hud::MissionHud, mission: &crate::mission::Mission, r: &HijackRun, run: &Run) {
    let Some(hj) = run.lv().hijack.as_ref() else { return };
    match r.phase {
        0 => h.timer34 = Some(r.seek.max(0.0)),
        1 | 2 if r.lost < hj.lost => h.timer34 = Some(r.lost.max(0.0)),
        3 if r.left > 0.0 => h.timer34 = Some((LEFT_S - r.left).max(0.0)),
        _ => {}
    }
    if r.phase < 3 { h.bars35 = vec![(mission.string("ACT_HIJACKING_DAMAGE").unwrap_or_else(|| "DAMAGE".into()).trim().to_owned(), r.meter)]; }
}

impl super::super::Running {
    /// Adds a leg to the target's way: along the roads to a lane 350-900 m away (another one for every leg, the same in every try).
    fn hijack176_leg(&self, r: &mut HijackRun, from: Vec3, fwd: Vec3, seed: u32) {
        let g = &self.traffic.director.graph;
        let off = &self.traffic.director.offroad;
        for k in 0..12u32 {
            r.leg += 1;
            if g.edges.is_empty() { return; }
            let i = ((seed.wrapping_mul(7919).wrapping_add(r.leg.wrapping_mul(104_729))) as usize).wrapping_mul(2_654_435_761usize) % g.edges.len();
            let Some(to) = g.edges[i].polyline.first().copied() else { continue };
            let d = (to - from).with_y(0.0).length();
            if off.get(i).copied() == Some(2) || !(350.0..900.0).contains(&d) && k < 11 { r.leg += i as u32 % 5; continue; }
            let Some(pts) = crate::mission::vehicles33::road_route37(g, off, from, fwd, to) else { continue };
            if pts.len() < 3 { continue; }
            let a = r.path.len();
            for p in pts.iter().filter(|p| (**p - from).with_y(0.0).length() > 6.0) { r.path.push(*p); }
            log::info!("hijack176: leg {} to {to:.0?}: {:.0} m", r.leg, r.path.len() - a);
            if r.path.len() > a + 60.0 { return; }
        }
    }

    pub(super) fn act145_hijack(&mut self, r: &mut HijackRun, run: &Run, dt: f32) {
        let Some(hj) = run.lv().hijack.clone() else { return };
        if r.t == 0.0 { r.seek = hj.seek; r.lost = hj.lost; log::info!("hijack176: {} level {}: {hj:?}", run.act.id, run.level + 1); }
        r.t += dt;
        if r.phase == 4 { return; }
        if r.phase == 0 {
            r.seek -= dt;
            if r.seek <= 0.0 { r.phase = 4; self.mission.act145_fail("ACT_HIJACK_FAIL_TIME_MSG"); return; }
        }
        let id = match r.id { Some(i) => i, None => { let Some(i) = self.mission.veh_id47("act145_car") else { return }; r.id = Some(i); log::info!("hijack176: the target is on the street at {:.0} s", r.t); i } };
        let me = self.player.position();
        let Some((pos, spd)) = self.player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.velocity.length())) else { return };
        if self.drive.wrecked_id(id) { r.phase = 4; self.mission.act145_fail("ACT_HIJACK_FAIL_DESTROYED"); return; }
        // hit points: the level's health multiplier once, then the loss since then = the meter
        if r.hp0.is_none() && let Some((_, m)) = self.drive.hp76(id) { r.hp0 = self.drive.set_hp77(id, Some(m * hj.hp), None).map(|h| h.0); log::info!("hijack176: target hit points {:?}", r.hp0); }
        if r.phase < 2 && let (Some(h0), Some((h, _))) = (r.hp0, self.drive.hp76(id)) { let m = ((h0 - h).max(0.0) / (h0 * hj.stop)).min(1.0); if m > r.meter + 0.02 { log::info!("hijack177: target hit, {h:.0} of {h0:.0} hit points left, meter {:.2} -> {m:.2}", r.meter); } r.meter = m; }
        let mine = self.drive.driving_id() == Some(id);
        let dist = pos.distance(me);
        if r.phase < 2 {
            if mine { r.phase = 2; } // pulled out of the moving car: fine too
            else if r.phase == 0 && dist < hj.tail { r.phase = 1; log::info!("hijack176: target reached with {:.0} s left", r.seek); self.mission.act145_call("act145_seen"); }
            else if r.phase == 1 {
                if dist > hj.tail {
                    if !r.warned { r.warned = true; self.mission.act145_call("act145_losing"); }
                    r.lost -= dt;
                    if r.lost <= 0.0 { r.phase = 4; self.mission.act145_fail("ACT_HIJACK_FAIL_LOST_MSG"); return; }
                } else if r.warned && dist < hj.tail * 0.8 { r.warned = false; r.lost = hj.lost; }
            }
            let dead = self.mission.actors.list.iter().any(|a| a.name.eq_ignore_ascii_case("act145_drv") && !a.alive);
            if r.phase < 2 && (r.meter >= 1.0 || dead) {
                r.phase = 2;
                r.meter = 1.0;
                r.lost = hj.lost;
                log::info!("hijack176: target stops at {pos:.0?} (driver dead {dead}), {spd:.0} m/s");
            }
        }
        if r.phase < 2 {
            if r.path.pts.is_empty() {
                let f = race::yaw_dir(run.lv().at.yaw);
                r.path.push(pos);
                r.path.push(pos + f * 5.0);
                self.hijack176_leg(r, pos + f * 5.0, f, run.level as u32 + run.act.id.len() as u32 + run.act.id.as_bytes()[0] as u32);
            } else if r.racer.s > r.path.len() - 160.0 && r.leg < 400 {
                let (e, d) = (r.path.at(r.path.len()), r.path.dir(r.path.len()));
                self.hijack176_leg(r, e, d, run.level as u32 + run.act.id.as_bytes()[0] as u32);
            }
            r.racer.top = if super::qa_on() && std::env::var("STILWATER_ACT145_QA").is_ok_and(|v| v.ends_with(":shoot")) { 0.0 } else if hj.evade && r.meter > 0.02 { FLEE } else { CRUISE };
            let boxes = self.player.physics().car_boxes();
            let s = r.racer.s;
            race176_drive(self.player.physics_mut(), &r.path, &mut r.racer, id, s, me, &boxes, dt);
            r.log_t -= dt;
            if r.log_t <= 0.0 { r.log_t = 4.0; log::info!("hijack176: target at {pos:.0?} {spd:.0} m/s, {:.0} / {:.0} m, player {dist:.0} m away, meter {:.2}", r.racer.s, r.path.len(), r.meter); }
            return;
        }
        if r.phase == 2 {
            if !mine {
                // play177: he brakes on his own lane, gets out once the car stands, and is lost when the player stays away
                r.slow_t += dt;
                if spd > 4.0 && !r.told && r.slow_t < 8.0 && !r.path.pts.is_empty() {
                    let boxes = self.player.physics().car_boxes();
                    let s = r.racer.s;
                    r.racer.top = 0.0;
                    r.racer.stuck = 0.0;
                    race176_drive(self.player.physics_mut(), &r.path, &mut r.racer, id, s, me, &boxes, dt);
                } else { self.player.physics_mut().set_controls(id, Controls { throttle: 0.0, brake: if spd > 0.4 { 0.9 } else { 0.0 }, steer: 0.0, handbrake: spd < 3.0 }); }
                if !r.told && (spd < 1.5 || r.slow_t > 8.0) {
                    r.told = true;
                    log::info!("hijack177: target stands at {pos:.0?} after {:.1} s, the driver gets out", r.slow_t);
                    self.mission.act145_call("act145_stopped");
                }
                if dist > hj.tail { r.lost -= dt; if r.lost <= 0.0 { r.phase = 4; self.mission.act145_fail("ACT_HIJACK_FAIL_LOST_MSG"); } } else { r.lost = hj.lost; }
                return;
            }
            r.phase = 3;
            log::info!("hijack176: the player has the car");
            if !r.told { r.told = true; self.mission.act145_call("act145_stopped"); } // play177: jacked while it was still rolling
            self.mission.act145_call("act145_have");
            self.mission.act145_call("act145_chased");
        }
        // 3 = bring it back
        if mine {
            if r.left > 0.0 { r.left = 0.0; self.mission.act145_call("act145_have"); }
            if (pos - run.act.delivery).with_y(0.0).length() < super::DELIVER_M && (pos.y - run.act.delivery.y).abs() < 4.0 && spd < 2.5 {
                r.phase = 4;
                log::info!("hijack176: delivered at {pos:.1?}");
                self.drive.exit(&mut self.player);
                self.mission.act145_call("act145_deliver");
            }
        } else {
            if r.left == 0.0 { self.mission.act145_call("act145_left"); }
            r.left += dt;
            if r.left > LEFT_S { r.phase = 4; self.mission.act145_fail("ACT_ESCORT_FAIL_LEFT_CAR"); }
        }
    }

    /// QA: the player stands at `at` and the camera looks at `to`.
    fn hijack177_look(&mut self, at: Vec3, to: Vec3) {
        let d = to - at;
        crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at, d.x.atan2(d.z));
        self.camera.yaw_deg = (-d.x).atan2(-d.z).to_degrees();
    }

    /// QA modes: win = a car follows the target along its way and really rams it, the player takes the target the normal way (F) and is put
    /// near the warehouse; shoot = the target waits and the player fires at it for real; fail = nobody follows (seek time); lost = reached,
    /// then left alone; wreck = the car is destroyed on the way back; left = the player walks away from it.
    pub(super) fn hijack176_qa(&mut self, r: &mut HijackRun, run: &Run, mode: &str, dt: f32) -> Option<&'static str> {
        r.qa_t += dt;
        let at = run.lv().at;
        if mode == "fail" { r.seek = r.seek.min(9.0); return if r.qa_t >= 3.0 && r.qa_t - dt < 3.0 { Some("seek") } else { None }; }
        let f = race::yaw_dir(at.yaw);
        let Some(id) = r.id else {
            if r.qa_t >= 1.0 && r.qa_t - dt < 1.0 { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, at.pos - f * 18.0 + Vec3::Y * 0.4, at.yaw); }
            if r.qa_t > 60.0 { log::error!("hijack176 qa: the target did not spawn"); }
            return None;
        };
        let (tp, tv, ty) = self.player.physics().vehicle(id).map(|v| (v.sim.position, v.sim.velocity, v.yaw()))?;
        let now = r.qa_t;
        let every = |s: f32| (now / s) as i32 != ((now - dt) / s) as i32;
        let hit = r.meter > r.qa_m + 0.12;
        if hit { r.qa_m = r.meter; }
        match r.phase {
            0 | 1 if mode == "lost" => { r.lost = r.lost.min(12.0); if every(6.0) { Some("lost") } else { None } }
            0 | 1 if mode == "shoot" => {
                r.racer.top = 0.0; // he waits (QA only, see act145_hijack)
                let side = -race::yaw_dir(ty); // act178: from behind, the driver was hit through the side window
                if r.qa_s == 0 && r.hp0.is_some() {
                    r.qa_s = 1;
                    r.qa_t = 100.0;
                    let got = self.combat.give_weapon("ak47", 300, false).or_else(|| self.combat.give_weapon("m16", 300, false));
                    if got.is_some() { self.combat.ctl.inventory.selected = got; }
                    log::info!("hijack177 qa: weapon slot {got:?}");
                    self.hijack177_look(tp + side * 9.0 + Vec3::Y * 0.4, tp);
                    return None;
                }
                if r.qa_t < 102.0 { return None; }
                let me = self.player.position();
                if (tp - me).length() > 16.0 && every(2.0) { self.hijack177_look(tp + side * 9.0 + Vec3::Y * 0.4, tp); return None; }
                let aim = tp - race::yaw_dir(ty) * 1.8 + Vec3::Y * 0.1 - self.camera.pos;
                self.camera.yaw_deg = (-aim.x).atan2(-aim.z).to_degrees();
                self.camera.pitch_deg = (aim.y / aim.length().max(0.1)).asin().to_degrees() - 3.8; // the crosshair sits that far above the middle of the picture
                self.keys.insert(winit::keyboard::KeyCode::KeyZ);
                let k = (r.qa_t * 3.0) as i32 % 4 != 0;
                if k && !self.lmb { self.combat_in.fire_pressed = true; }
                self.lmb = k;
                if r.qa_t > 130.0 && every(2.0) { log::error!("hijack177 qa: bullets do not stop it (meter {:.2})", r.meter); }
                if hit || every(4.0) { Some("shot") } else { None }
            }
            0 | 1 => {
                let Some(car) = r.qa_car else {
                    // a retail car as chase car (the SR2 ones have 1000 hit points only)
                    let pick = |sr2: bool| self.drive.cars149(self.player.physics()).filter(|c| !c.3 && c.0 != id.0 as u32 && (sr2 || !c.1.starts_with("sr2_"))).min_by(|a, b| a.2.distance(tp).total_cmp(&b.2.distance(tp))).map(|c| c.0);
                    let near = pick(false).or_else(|| if r.qa_t > 20.0 { pick(true) } else { None })?; // act178: no retail car in vk
                    let car = sr_physics::VehicleId(near as usize);
                    let d = race::yaw_dir(ty);
                    self.player.physics_mut().place_vehicle(car, tp - d * 14.0 + Vec3::Y * 0.5, ty);
                    let ok = self.drive.enter_id47(&mut self.player, car);
                    log::info!("hijack176 qa: chase car {car:?} entered {ok}");
                    r.qa_car = Some(car);
                    r.qa_t = 100.0;
                    return Some("found");
                };
                self.drive.bot_repair75(0.6);
                if r.qa_t < 104.0 { return None; }
                let p = self.player.physics().vehicle(car)?.sim.position;
                let to = (tp - p).with_y(0.0);
                if to.length() > 60.0 || (tp.y - p.y).abs() > 6.0 {
                    let s = (r.racer.s - 14.0).max(0.0);
                    let (q, d) = (r.path.at(s), r.path.dir(s));
                    self.player.physics_mut().place_vehicle(car, Vec3::new(q.x, tp.y + 0.5, q.z), d.x.atan2(d.z));
                    r.qa_p = s;
                    return None;
                }
                // follow his way; straight at him only when he is close in front
                r.qa_p = r.path.project(p, r.qa_p - 5.0, r.racer.s.max(r.qa_p) + 5.0).0;
                let dir = if to.length() < 11.0 { to } else { (r.path.at((r.qa_p + 9.0).min(r.racer.s)) - p).with_y(0.0) }.normalize_or(f);
                let corner = race::corner_speed(&r.path, r.qa_p, 34.0, (14.0, 9.0));
                if let Some(v) = self.player.physics_mut().vehicle_mut(car) {
                    v.asleep = false;
                    // back off after a hit, then ram again
                    let sp = if (r.qa_t % 4.0) < 1.2 { tv.length() * 0.6 } else { (tv.length() + 9.0).min(corner.max(tv.length() + 3.0)).min(33.0) }; // a car can not push the target faster than it drives
                    let y = v.sim.velocity.y;
                    v.sim.velocity = dir * sp + Vec3::Y * y;
                    let turn = { let d = dir.x.atan2(dir.z) - v.yaw(); d.sin().atan2(d.cos()) };
                    v.sim.angular_velocity.y = (turn * 6.0).clamp(-4.0, 4.0);
                }
                if r.qa_t > 190.0 && every(2.0) && let Some((h, _)) = self.drive.hp76(id) { log::warn!("hijack176 qa: rams were not enough (meter {:.2}) -> damage forced", r.meter); self.drive.set_hp77(id, None, Some(h * 0.9)); }
                if hit { Some("rammed") } else if every(8.0) { Some("chase") } else { None }
            }
            2 => {
                self.lmb = false;
                self.keys.remove(&winit::keyboard::KeyCode::KeyZ);
                if r.qa_s < 10 { r.qa_s = 10; r.qa_t = 200.0; } // act178: also when he got out in the same frame
                if !r.told { r.qa_t = 200.0; return None; }
                if r.qa_s == 10 && r.qa_t > 200.8 { r.qa_s = 11; return Some("stopped"); }
                if r.qa_s == 11 && r.qa_t > 203.0 { r.qa_s = 12; if self.drive.driving_id().is_some() { self.drive.exit(&mut self.player); } return Some("driver_out"); }
                let s = Vec3::new(ty.cos(), 0.0, -ty.sin());
                if r.qa_s == 12 && r.qa_t > 206.0 { r.qa_s = 13;
                    // act178: the chase car goes away, F took it instead of the target in the wr run
                    if let Some(c) = r.qa_car { let b = (r.path.at((r.racer.s - 45.0).max(0.0)), r.path.dir((r.racer.s - 45.0).max(0.0))); self.player.physics_mut().place_vehicle(c, b.0 + Vec3::Y * 0.6, b.1.x.atan2(b.1.z)); }
                    self.hijack177_look(tp + s * 3.0 + Vec3::Y * 0.4, tp); return None; }
                if r.qa_s == 13 && r.qa_t > 208.0 { r.qa_s = 14; return Some("beside"); }
                if r.qa_s == 14 && r.qa_t > 208.6 && !self.player.in_vehicle() { r.qa_s = 15; crate::veh_enter::toggle_nearest53(&mut self.drive, &mut self.bikes, &mut self.helis, &self.player); log::info!("hijack177 qa: F pressed next to the target"); }
                if r.qa_s == 15 && r.qa_t > 220.0 { r.qa_s = 16; let ok = self.drive.enter_id47(&mut self.player, id); log::warn!("hijack177 qa: F did not get him in -> put into the target {ok}"); }
                None
            }
            3 => {
                if r.qa_s < 20 { r.qa_s = 20; r.qa_t = 300.0; }
                let to = run.act.delivery;
                if r.qa_s == 20 && r.qa_t > 303.0 { r.qa_s = 21; return Some("have"); }
                if mode == "wreck" { if r.qa_s == 21 && r.qa_t > 304.0 { r.qa_s = 22; self.drive.exit(&mut self.player); } if r.qa_s == 22 && r.qa_t > 307.0 { r.qa_s = 23; self.hijack177_look(tp + Vec3::new(22.0, 0.4, 0.0), tp); return Some("walked_away"); } if r.qa_s == 23 && r.qa_t > 308.0 { r.qa_s = 24; crate::drive::QA_PARK132.store(id.0 + 1, std::sync::atomic::Ordering::Relaxed); crate::drive::QA_KILL132.store(true, std::sync::atomic::Ordering::Relaxed); return Some("boom"); } return None; }
                if mode == "left" {
                    if r.qa_s == 21 && r.qa_t > 304.0 { r.qa_s = 22; self.drive.exit(&mut self.player); }
                    if r.qa_s == 22 && r.qa_t > 309.0 { r.qa_s = 23; r.left = r.left.max(LEFT_S - 8.0); return Some("left"); }
                    return None;
                }
                if r.qa_s == 21 && r.qa_t > 304.0 { r.qa_s = 22; self.player.physics_mut().place_vehicle(id, to + Vec3::new(0.0, 0.7, 14.0), 0.0); return None; }
                if r.qa_s == 22 && r.qa_t > 314.0 { r.qa_s = 23; return Some("warehouse"); }
                if r.qa_s == 23 && r.qa_t > 315.0 { r.qa_s = 24; self.player.physics_mut().place_vehicle(id, to + Vec3::Y * 0.6, 0.0); }
                None
            }
            _ => None,
        }
    }
}
