// SPDX-License-Identifier: Apache-2.0
//! act178 (#254): SR1 Drug Trafficking in the running game (child of act145_app.rs, tables in traffick178.rs). The player rides shotgun
//! and shoots; the dealer drives the retail path, gets out at every buyer, hands over, gets back in, and drives home at the end.
//! The driving is the racer of race176_app.rs. State order as in the exe (sub_821EDD48: seat, drive, deal, home).
use super::Run;
use super::race176_app::{Racer, race176_drive};
use crate::race176::Path;
use crate::traffick178::{self as tr, Drug, Node};
use glam::Vec3;
use sr_vehicle::sim::Controls;

/// VERIFIED (sub_821EE200 / sub_821EE3C8): top speed of the dealer's car: 10 m/s in the first 5 s, then 20 m/s.
const SLOW: (f32, f32) = (5.0, 10.0);
const CRUISE: f32 = 20.0;
/// VERIFIED (sub_821EE948): the dealer has 20 s to reach the buyer.
const WALK_S: f32 = 20.0;
/// 'The dealer was abandoned': this far away for this long (GUESSED; retail = he is no longer the player's follower).
const LOST_M: f32 = 70.0;
const LOST_S: f32 = 15.0;
const VAN: &str = "act145_car";
const DRV: &str = "act145_drv";

#[derive(Default, Clone, Copy)]
struct Foe { state: u8, t: f32, shot: f32, seen: bool }

#[derive(Default)]
pub(super) struct DrugRun {
    path: Path,
    racer: Racer,
    van: Option<sr_physics::VehicleId>,
    /// 0 seat everybody, 1 drive, 2 the dealer walks to the buyer, 3 hand-over, 4 back to the car, 5 gets in, 9 over.
    phase: u8,
    t: f32,
    pt: f32,
    /// deals done = index of the leg.
    pub done: usize,
    lost: f32,
    inside: bool,
    slow: f32,
    order_t: f32,
    clip_s: f32,
    boarding: bool,
    /// where he started to climb in, length of the door clip.
    from: Vec3,
    open_s: f32,
    gone: usize,
    hp: f32,
    hurt_t: f32,
    van_pos: Vec3,
    dealer: Vec3,
    foes: [Foe; tr::SLOTS],
    foe_t: f32,
    foe_pos: Vec<(Vec3, bool, u64)>,
    seed: u32,
    kills: usize,
    log_t: f32,
    qa_t: f32,
    qa_n: usize,
    qa_s: u8,
    qa_phase: u8,
}

/// Motion track of a clip (engine space, as police.rs motion40).
fn track(clip: &str, t: f32) -> (Vec3, f32) {
    let Some(tr) = crate::movement::clip_info().and_then(|i| i.tracks.get(clip)) else { return (Vec3::ZERO, 0.0) };
    let (p, yaw) = tr.sample(t);
    (Vec3::new(-p.x, p.y, p.z), -yaw)
}

impl DrugRun {
    fn rnd(&mut self) -> f32 { self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223); (self.seed >> 8) as f32 / 16_777_216.0 }
    fn go(&mut self, phase: u8) { log::info!("traffick178: phase {} -> {phase} at {:.0} s, deals {}", self.phase, self.t, self.done); self.phase = phase; self.pt = 0.0; self.order_t = 0.0; }
}

/// HUD: hit points of the car (retail DAMAGE bar), deals done, seconds left to get back to the dealer; gang men as red icons.
pub(super) fn hud(h: &mut crate::mission::hud::MissionHud, mission: &crate::mission::Mission, r: &DrugRun, run: &Run) {
    let Some(d) = run.lv().drug.as_ref() else { return };
    if r.phase == 0 { return; }
    for f in &r.foe_pos { h.kill_icons.push(f.0); }
    let n = d.deals.len();
    let deals = mission.string_args176("ACT_TRAFFICKING_DEAL_COUNT_UPDATED", &[r.done.to_string(), n.to_string()]);
    let hp = mission.string("ACT_TRAFFICKING_DAMAGE").unwrap_or_else(|| "DAMAGE".into());
    h.bars35 = vec![(hp.trim().to_owned(), r.hp), (deals.trim().to_owned(), r.done as f32 / n.max(1) as f32)];
    if r.lost > 0.5 { h.timer34 = Some((LOST_S - r.lost).max(0.0)); }
}

impl super::super::Running {
    /// One leg: from where the car stands through the retail nodes, along the roads where the node says so.
    fn traffick178_path(&self, from: Vec3, fwd: Vec3, nodes: &[Node]) -> Path {
        let g = &self.traffic.director.graph;
        let off = &self.traffic.director.offroad;
        let flat = |v: Vec3| v.with_y(0.0).length();
        let mut p = Path::default();
        p.push(from);
        let (mut at, mut dir) = (from, fwd);
        for n in nodes {
            let to = n.at.pos;
            if flat(to - at) < 2.0 { continue; }
            if n.road && flat(to - at) > 30.0 && let Some(r) = crate::mission::vehicles33::road_route37(g, off, at, dir, to) {
                for q in r.iter().filter(|q| flat(**q - at) > 9.0 && flat(**q - to) > 9.0) { p.push(*q); }
            }
            p.push(to);
            dir = p.dir(p.len());
            at = to;
        }
        p
    }

    pub(super) fn act145_drug(&mut self, r: &mut DrugRun, run: &Run, dt: f32) {
        let Some(d) = run.lv().drug.clone() else { return };
        if r.t == 0.0 {
            r.seed = 7919 + run.level as u32 * 31 + run.act.id.as_bytes()[0] as u32;
            r.hp = 1.0;
            r.foe_t = 9.0; // GUESSED: the first gang car
            log::info!("traffick178: {} level {}: {} deals in a {} with {}, weapons {:?}, police {}, gang {:?}", run.act.id, run.level + 1, d.deals.len(), d.car, d.dealer, d.weapons, d.police, d.gang);
        }
        r.t += dt;
        r.pt += dt;
        if r.phase == 9 { return; }
        for n in std::iter::once(DRV.to_owned()).chain((0..d.deals.len()).map(|i| format!("act145_buyer{i}"))) { if let Some(a) = self.mission.actors.find_mut(&n) { a.friendly36 = true; } }
        let Some(id) = r.van.or_else(|| self.mission.veh_id47(VAN)) else {
            if r.t > 100.0 { log::error!("traffick178: the dealer's car did not spawn"); r.phase = 9; self.mission.act145_fail("ACTIVITY_FAILURE_CANCEL_TEXT"); }
            return;
        };
        r.van = Some(id);
        let Some((pos, yaw, spd, rot, half)) = self.player.physics().vehicle(id).map(|v| (v.sim.position, v.yaw(), v.sim.velocity.length(), v.sim.rotation, v.chassis.half)) else { return };
        r.van_pos = pos;
        let fwd = Vec3::new(yaw.sin(), 0.0, yaw.cos());
        tr::set(true, Some(id.0));
        let brake = Controls { throttle: 0.0, brake: if spd > 0.4 { 0.9 } else { 0.0 }, steer: 0.0, handbrake: spd < 2.0 };
        // the dealer, his car, the buyer of the running deal
        let dealer = self.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(DRV)).map(|a| (a.pos, a.alive, a.id, a.seat40.is_some() || a.in_car));
        let Some((mut dp, alive, did, seated)) = dealer else { return };
        if seated { dp = pos; }
        r.dealer = dp;
        if let Some((h, m)) = self.drive.hp76(id) { r.hp = (h / m.max(1.0)).clamp(0.0, 1.0); }
        if !alive || (seated && self.drive.wrecked_id(id)) { self.traffick178_end(r, "ACT_TRAFFIC_DRIVER_DEAD"); return; }
        if self.drive.wrecked_id(id) { self.traffick178_end(r, "ACT_ESCORT_FAIL_CAR_DESTROYED"); return; } // GUESSED: retail lets you find another car
        let buyer = format!("act145_buyer{}", r.done);
        let bp = self.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(&buyer)).map(|a| (a.pos, a.alive));
        if matches!(r.phase, 2 | 3) && bp.is_some_and(|b| !b.1) { self.traffick178_end(r, "ACT_TRAFFIC_BUYER_DEAD"); return; }
        // 'The dealer is under attack'
        r.hurt_t -= dt;
        let dh = self.combat.target_hp_frac(did);
        if !seated && (0.0..0.95).contains(&dh) && r.hurt_t <= 0.0 { r.hurt_t = 20.0; self.mission.act145_call("act145_hit"); }
        // the player next to him, or left behind
        let riding = self.drive.driving_id() == Some(id);
        let me = self.player.position();
        if r.phase > 0 {
            if (me - dp).length() > LOST_M { r.lost += dt; if r.lost > LOST_S { self.traffick178_end(r, "ACT_TRAFFIC_DRIVER_LOST"); return; } } else { r.lost = 0.0; }
        }
        if r.phase > 0 { self.traffick178_foes(r, &d, pos, spd, dt); }
        r.log_t -= dt;
        if r.log_t <= 0.0 { r.log_t = 4.0; log::info!("traffick178: phase {} car {pos:.0?} {spd:.0} m/s, {:.0} / {:.0} m, hp {:.2}, riding {riding}, dealer {dp:.0?} seated {seated}, gang {:?}", r.phase, r.racer.s, r.path.len(), r.hp, r.foes.iter().map(|f| f.state).collect::<Vec<_>>()); }
        match r.phase {
            0 => {
                self.player.physics_mut().set_controls(id, brake);
                if r.pt > 0.4 && r.order_t == 0.0 { r.order_t = 1.0; self.mission.act145_call("act145_ride"); }
                if riding && seated { r.inside = true; self.mission.act145_call("act145_heat"); self.traffick178_leg(r, &d, pos, fwd); }
                else if r.pt > 20.0 { log::error!("traffick178: riding {riding}, dealer seated {seated}"); r.pt = 0.0; r.order_t = 0.0; }
            }
            1 => {
                if riding != r.inside { r.inside = riding; self.mission.act145_call(if riding { "act145_drives" } else { "act145_back" }); }
                if !riding { self.player.physics_mut().set_controls(id, brake); return; } // VERIFIED: he does not drive without the player
                let left = r.path.len() - r.racer.s;
                let cap = if r.t < SLOW.0 + 1.0 { SLOW.1 } else { CRUISE };
                r.racer.top = cap.min((7.0 * (left - 2.0).max(0.0)).sqrt());
                let boxes = self.player.physics().car_boxes();
                let s = r.racer.s;
                race176_drive(self.player.physics_mut(), &r.path, &mut r.racer, id, s, pos, &boxes, dt);
                r.slow = if left < 16.0 && spd < 1.0 { r.slow + dt } else { 0.0 };
                if r.gone < r.done && r.racer.s > 70.0 { let g = r.gone; r.gone += 1; self.mission.act145_call(&format!("act145_gone{g}")); }
                if left < 4.0 && spd < 1.2 || r.slow > 2.5 {
                    self.player.physics_mut().set_controls(id, brake);
                    if r.done >= d.deals.len() {
                        log::info!("traffick178: home at {pos:.0?} after {:.0} s, car {:.2}, {} gang men down", r.t, r.hp, r.kills);
                        r.phase = 9;
                        tr::set(false, None);
                        self.drive.exit(&mut self.player);
                        self.mission.act145_call("act145_win");
                        return;
                    }
                    self.mission.act145_call("act145_out");
                    r.go(2);
                }
            }
            2 => {
                self.player.physics_mut().set_controls(id, brake);
                let Some((b, _)) = bp else { if r.pt > WALK_S { r.go(4); } return };
                let gap = (b - dp).with_y(0.0);
                if !seated && r.pt > 1.0 {
                    r.order_t -= dt;
                    if r.order_t <= 0.0 && gap.length() > 1.5 { r.order_t = 1.5; let to = b - gap.normalize_or(Vec3::Z) * 1.0; self.mission.actors.move_to(DRV, to, 1.0); }
                    if gap.length() < 1.6 || gap.length() < 3.0 && r.pt > 10.0 || r.pt > WALK_S {
                        let near = gap.length() < 3.0; // VERIFIED: 3 m
                        log::info!("traffick178: the dealer is {:.1} m from {buyer} after {:.1} s", gap.length(), r.pt);
                        self.mission.actors.move_to(DRV, dp, 1.0);
                        r.clip_s = 0.0;
                        if near {
                            let face = |v: Vec3| v.x.atan2(v.z);
                            // retail actions 'sit Deal Drugs' / 'sit React Drugs' (gml1.xtbl; that these are actions 319 / 320 is GUESSED)
                            let a = self.mission.actors.clip178(DRV, "gml1_bs_sd_situ_ssh", face(gap));
                            let c = self.mission.actors.clip178(&buyer, "gml1_bs_sd_situ_bsh", face(-gap));
                            r.clip_s = a.max(c);
                            crate::sfx::weapon("ANI_GML1_DRUGDEAL01_1", dp + Vec3::Y);
                        }
                        r.go(3);
                    }
                }
            }
            3 => {
                self.player.physics_mut().set_controls(id, brake);
                if r.pt >= r.clip_s {
                    self.mission.act145_call(&format!("act145_done{}", r.done));
                    r.done += 1;
                    r.boarding = false;
                    if let Some((b, _)) = bp { let away = (b - pos).with_y(0.0).normalize_or(Vec3::Z); self.mission.actors.move_to(&buyer, b + away * 25.0, 1.0); }
                    r.go(4);
                }
            }
            4 => {
                self.player.physics_mut().set_controls(id, brake);
                let side = (rot * Vec3::X).with_y(0.0).normalize_or(Vec3::X); // the driver's door = +X
                let door = pos + side * (half.x + 0.55) + fwd * 0.35;
                let gap = (door - dp).with_y(0.0);
                if !r.boarding {
                    // round the car: first a point off the nearer bumper when he stands on the other side
                    let via = if (dp - pos).dot(side) < half.x * 0.5 { let k = if (dp - pos).dot(fwd) > 0.0 { 1.0 } else { -1.0 }; pos + fwd * k * (half.z + 1.2) + side * (half.x + 0.8) } else { door };
                    r.order_t -= dt;
                    if r.order_t <= 0.0 { r.order_t = 0.8; self.mission.actors.move_to(DRV, via, 2.0); }
                    if gap.length() < 0.9 || r.pt > 14.0 {
                        r.boarding = true;
                        r.pt = 0.0;
                        self.mission.actors.move_to(DRV, dp, 1.0);
                        if let Some(a) = self.mission.actors.find_mut(DRV) { a.yaw = yaw; r.from = a.pos; }
                        let l = self.mission.actors.enter40(DRV, "gml1_dr").unwrap_or((0.1, 0.2));
                        r.open_s = l.0;
                        r.clip_s = l.0 + l.1;
                    }
                } else if r.pt < r.clip_s {
                    // the clip's own motion track carries him from the door onto the seat (as police.rs police40)
                    let c = "gml1_dr_getin_med";
                    let ((m0, y0), (m, y)) = (track(c, 0.0), track(c, (r.pt - r.open_s).max(0.0)));
                    if let Some(a) = self.mission.actors.find_mut(DRV) { a.yaw = yaw + if r.pt < r.open_s { y0 } else { y }; a.pos = r.from + rot * (m - m0); }
                } else { self.mission.act145_call("act145_seat"); r.go(5); }
            }
            _ => {
                self.player.physics_mut().set_controls(id, brake);
                if seated && r.pt > 0.6 {
                    if riding != r.inside { r.inside = riding; }
                    if !riding && r.order_t == 0.0 { r.order_t = 1.0; self.mission.act145_call("act145_back"); }
                    if riding { self.mission.act145_call("act145_heat"); self.traffick178_leg(r, &d, pos, fwd); }
                }
            }
        }
    }

    fn traffick178_leg(&mut self, r: &mut DrugRun, d: &Drug, pos: Vec3, fwd: Vec3) {
        let nodes = d.deals.get(r.done).map_or(&d.home, |x| &x.path);
        r.path = self.traffick178_path(pos, fwd, nodes);
        r.racer = Racer::default();
        r.slow = 0.0;
        log::info!("traffick178: leg {} of {}: {} nodes, {:.0} m", r.done + 1, d.deals.len() + 1, nodes.len(), r.path.len());
        self.mission.act145_call(&format!("act145_to{}", r.done));
        r.go(1);
    }

    fn traffick178_end(&mut self, r: &mut DrugRun, why: &str) {
        log::info!("traffick178: over after {:.0} s: {why} (car {:.2}, deals {})", r.t, r.hp, r.done);
        r.phase = 9;
        tr::set(false, None);
        self.mission.act145_fail(why);
    }

    /// The gang cars: one comes every retail min..max seconds while a slot and the npc cap allow it, follows the car, its men shoot out of
    /// the windows, and get out when the dealer's car stands (GUESSED: rate of fire, hit chance; damage = police bullets on a car).
    fn traffick178_foes(&mut self, r: &mut DrugRun, d: &Drug, van: Vec3, van_spd: f32, dt: f32) {
        r.foe_pos.clear();
        let Some(g) = d.gang.as_ref() else { return };
        for a in self.mission.actors.list.iter().filter(|a| a.alive && a.name.to_ascii_lowercase().starts_with("act145_g") && a.name.contains('m')) {
            let seat = crate::mission::actors::car128::seated158(a.id);
            r.foe_pos.push((seat.unwrap_or(a.pos + Vec3::Y * 0.9), seat.is_some(), a.id));
        }
        r.foe_t -= dt;
        let going = r.done < d.deals.len() || r.path.len() - r.racer.s > 120.0;
        if r.foe_t <= 0.0 && going {
            if let Some(k) = (0..g.cars).find(|k| r.foes[*k].state == 0) && r.foe_pos.len() + g.men <= g.cap.max(g.men) {
                r.foes[k] = Foe { state: 1, shot: 1.5, ..Default::default() };
                let x = r.rnd();
                r.foe_t = g.every.0 + (g.every.1 - g.every.0) * x;
                log::info!("traffick178: gang car {k} comes ({} with {} x {}), next in {:.0} s", g.car, g.men, g.man, r.foe_t);
                self.mission.act145_call(&format!("act145_foe{k}"));
            } else { r.foe_t = 2.0; }
        }
        for k in 0..g.cars {
            let mut f = r.foes[k];
            if f.state == 0 { continue; }
            f.t += dt;
            let pre = format!("act145_g{k}m");
            let men: Vec<(usize, u64, bool, Vec3)> = self.mission.actors.list.iter().filter(|a| a.name.to_ascii_lowercase().starts_with(&pre)).map(|a| (a.name[pre.len()..].parse().unwrap_or(0), a.id, a.alive, a.pos)).collect();
            let car = self.mission.veh_id47(&format!("act145_g{k}")).and_then(|i| self.player.physics().vehicle(i).map(|v| (i, v.sim.position, v.sim.velocity.length())));
            f.seen |= !men.is_empty() && car.is_some();
            let far = car.map_or(999.0, |c| c.1.distance(van));
            let up = men.iter().filter(|m| m.2).count();
            if f.seen && up == 0 && f.state < 3 { log::info!("traffick178: gang car {k}: everybody is down after {:.0} s", f.t); r.kills += men.len(); f.state = 3; f.t = 0.0; }
            match f.state {
                1 if f.seen => {
                    let spd = car.map_or(0.0, |c| c.2);
                    if van_spd < 2.0 && far < 28.0 && spd < 6.0 {
                        f.state = 2;
                        self.mission.act145_call(&format!("act145_stop{k}"));
                        for m in men.iter().filter(|m| m.2) { self.mission.act145_call(&format!("act145_out{k}_{}", m.0)); }
                        log::info!("traffick178: gang car {k} stops {far:.0} m away, {up} get out");
                    } else if far > 260.0 && f.t > 15.0 || f.t > 120.0 && far > 90.0 { f.state = 4; }
                    f.shot -= dt;
                    if f.shot <= 0.0 && far < 45.0 {
                        let x = r.rnd();
                        f.shot = 0.45 + 0.9 * x;
                        let (y, z) = (r.rnd(), r.rnd());
                        let shooter = men.iter().filter(|m| m.2).nth((y * up as f32) as usize).and_then(|m| crate::mission::actors::car128::seated158(m.1));
                        if let Some(p) = shooter {
                            let from = p + Vec3::Y * 0.45 + (van - p).with_y(0.0).normalize_or(Vec3::Z) * 1.1;
                            let to = van + Vec3::Y * (0.3 + 0.7 * z);
                            let v = to - from;
                            let clear = self.player.physics().raycast_static(from, v.normalize_or(Vec3::Z), v.length()).is_none();
                            if clear {
                                let dir = v.normalize_or(Vec3::Z);
                                self.combat.fx.muzzle_flash(from, dir);
                                crate::sfx::weapon("GLOCK_FIRE_NPC", from);
                                let hit = z < 0.65 - far * 0.008;
                                if hit {
                                    crate::police::push_car_hit37(to, crate::police::CAR_SHOT_DAMAGE37 * (1.0 - crate::mission::actors::SMALL_ARMS_RESIST52));
                                    self.combat.fx.impact(to - dir * 0.9, -dir, dir);
                                    self.combat.fx.tracer(from, to);
                                } else { self.combat.fx.tracer(from, to + Vec3::new(-dir.z, 0.3, dir.x) * (1.2 + y) + dir * 8.0); }
                            }
                        }
                    }
                }
                2 => { if far > 75.0 || f.t > 200.0 { f.state = 4; } }
                3 => { if f.t > 8.0 && (far > 60.0 || f.t > 60.0) { f.state = 4; } }
                _ => {}
            }
            if f.state == 4 { self.mission.act145_call(&format!("act145_away{k}")); f = Foe::default(); r.foe_t = r.foe_t.max(3.0); }
            r.foes[k] = f;
        }
    }

    /// QA modes: win = rides, really shoots at the gang men; walk = win + gets out (F) at the first deal and back in (F); idle = never shoots;
    /// lost = gets out at the first deal and stays away; dead = the car is destroyed on the way; buyer = the buyer is killed.
    pub(super) fn traffick178_qa(&mut self, r: &mut DrugRun, mode: &str, dt: f32) -> Option<&'static str> {
        r.qa_t += dt;
        let every = |s: f32| (r.qa_t / s) as i32 != ((r.qa_t - dt) / s) as i32;
        let (tick, tick6) = (every(12.0), every(5.0));
        if r.phase == 0 { return None; }
        let id = r.van?;
        if mode != "dead" && mode != "idle" { self.drive.bot_repair75(0.35); }
        let new = r.phase != r.qa_phase;
        if new { r.qa_phase = r.phase; r.qa_n = 0; }
        // aim and fire at the nearest gang man (real shots out of the car)
        let eye = self.camera.pos;
        let target = r.foe_pos.iter().filter(|f| f.0.distance(eye) < 60.0).min_by(|a, b| a.0.distance(eye).total_cmp(&b.0.distance(eye))).copied();
        let shoot = matches!(mode, "win" | "walk") && target.is_some();
        if let Some(t) = target.filter(|_| shoot) {
            let aim = t.0 - eye;
            self.camera.yaw_deg = (-aim.x).atan2(-aim.z).to_degrees();
            self.camera.pitch_deg = (aim.y / aim.length().max(0.1)).asin().to_degrees() - 3.47;
            self.keys.insert(winit::keyboard::KeyCode::KeyZ);
            let k = (r.qa_t * 4.0) as i32 % 3 != 0;
            if k && !self.lmb { self.combat_in.fire_pressed = true; }
            self.lmb = k;
        } else { self.lmb = false; self.keys.remove(&winit::keyboard::KeyCode::KeyZ); }
        if matches!(mode, "walk" | "lost") && r.done == 0 && r.phase == 2 && r.qa_s == 0 && r.pt > 1.5 {
            r.qa_s = 1;
            crate::veh_enter::toggle_nearest53(&mut self.drive, &mut self.bikes, &mut self.helis, &self.player);
            log::info!("traffick178 qa: F = the player gets out");
            return Some("player_out");
        }
        if mode == "lost" && r.qa_s == 1 && r.pt > 5.0 { r.qa_s = 2; let p = r.van_pos + Vec3::new(110.0, 1.0, 0.0); crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p, 0.0); return Some("away"); }
        if mode == "walk" && r.qa_s == 1 && r.phase == 5 && r.pt > 2.5 && let Some(v) = self.player.physics().vehicle(id) {
            r.qa_s = 2;
            let s = v.sim.rotation * Vec3::X;
            let p = v.sim.position - s.with_y(0.0).normalize_or(Vec3::X) * (v.chassis.half.x + 1.6);
            crate::mission::Mission::teleport(&mut self.player, &mut self.camera, p + Vec3::Y * 0.3, s.x.atan2(s.z));
            return Some("beside");
        }
        if mode == "walk" && r.qa_s == 2 && r.pt > 4.0 { r.qa_s = 3; crate::veh_enter::toggle_nearest53(&mut self.drive, &mut self.bikes, &mut self.helis, &self.player); log::info!("traffick178 qa: F = back in"); return Some("get_in"); }
        if mode == "walk" && r.qa_s == 3 && r.pt > 6.0 { r.qa_s = 4; return Some("getting_in"); }
        if mode == "dead" && r.phase == 1 && r.racer.s > 60.0 && r.qa_s == 0 { r.qa_s = 1; log::info!("traffick178 qa: the car is destroyed"); crate::drive::QA_PARK132.store(id.0 + 1, std::sync::atomic::Ordering::Relaxed); crate::drive::QA_KILL132.store(true, std::sync::atomic::Ordering::Relaxed); return Some("boom"); }
        if mode == "buyer" && r.phase == 2 && r.pt > 2.0 && r.qa_s == 0 {
            r.qa_s = 1;
            let me = self.player.position();
            let n = format!("act145_buyer{}", r.done);
            if let Some(b) = self.mission.actors.list.iter().find(|a| a.name.eq_ignore_ascii_case(&n)).map(|a| a.id) { self.mission.actors.on_hit(b, true, me); }
            return Some("buyer_hit");
        }
        // look at the dealer while he is out
        if !shoot && matches!(r.phase, 2..=4) { let to = r.dealer + Vec3::Y * 1.2 - eye; self.camera.yaw_deg = (-to.x).atan2(-to.z).to_degrees(); self.camera.pitch_deg = (to.y / to.length().max(0.1)).asin().to_degrees(); }
        match r.phase {
            1 if new && r.done == 0 => Some("riding"),
            1 if shoot && tick6 => Some("shooting"),
            1 if tick => Some("driving"),
            2 if r.qa_n == 0 && r.pt > 1.4 => { r.qa_n = 1; Some("dealer_out") }
            2 if r.qa_n == 1 && r.pt > 4.0 => { r.qa_n = 2; Some("dealer_walks") }
            3 if r.qa_n == 0 && r.pt > 0.6 => { r.qa_n = 1; Some("deal") }
            3 if r.qa_n == 1 && r.pt > 1.4 => { r.qa_n = 2; Some("deal") }
            4 if r.boarding && r.qa_n == 0 && r.pt > 1.0 => { r.qa_n = 1; Some("boards") }
            5 if new => Some("back"),
            _ => None,
        }
    }
}
