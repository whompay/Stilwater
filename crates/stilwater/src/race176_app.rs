// SPDX-License-Identifier: Apache-2.0
//! act176 (#254): SR1 Racing in the running game (child of act145_app.rs, data in race176.rs). The generated mission brings the
//! player to the start line and spawns the opponents; this file starts the race when the player drives through the start line,
//! drives the opponents, counts checkpoints / laps / places and decides who won.
use super::Run;
use crate::race176::{self as race, Line, Path};
use glam::Vec3;
use sr_vehicle::sim::Controls;

/// Seconds to get back into the car (retail text 'You have %d seconds ...', number GUESSED).
const BACK_S: f32 = 15.0;
/// Opponents further away than this run along the route without physics (no ground is loaded there).
const GHOST_M: f32 = 170.0;

#[derive(Default)]
pub(super) struct Racer { id: Option<sr_physics::VehicleId>, pub top: f32, pub grip: Option<(f32, f32)>, pub s: f32, lane: f32, pub stuck: f32, ghost: bool, spd: f32, out: bool, log_t: f32, pos: Option<Vec3>, dbg: [f32; 4] }

#[derive(Default)]
pub(super) struct RaceRun {
    path: Path,
    lines: Vec<(f32, Line)>,
    cars: Vec<Racer>,
    /// 0 = to the start line, 1 = racing, 2 = over.
    phase: u8,
    t: f32,
    /// player: route position, next line, last car, seconds outside.
    s: f32,
    next: usize,
    car: Option<sr_physics::VehicleId>,
    out_t: f32,
    place: usize,
    msg: Option<(&'static str, f32)>,
    qa_car: Option<sr_physics::VehicleId>,
    qa_s: f32,
    qa_t: f32,
}

fn next_visible(l: &[(f32, Line)], from: usize) -> usize { (from..l.len()).find(|i| l[*i].1.visible).unwrap_or(l.len().saturating_sub(1)) }

/// HUD: '1st PLACE   LAP: 1/3   Checkpoint: 4/12' + route progress, retail texts; opponents as red icons on the radar.
pub(super) fn hud(h: &mut crate::mission::hud::MissionHud, mission: &crate::mission::Mission, r: &RaceRun, run: &Run) {
    let Some(rc) = run.lv().race.as_ref() else { return };
    for c in r.cars.iter().filter(|c| !c.out) { if let Some(p) = c.pos { h.kill_icons.push(p); } }
    if r.phase == 0 { return; }
    let s = |k: &str| mission.string(k).unwrap_or_default();
    let nth = match r.place { 1..=4 => s(&format!("RACING_PLACE_{}", r.place)), n => format!("{n}th") };
    let n = |k: &str, a: usize, b: usize| mission.string_args176(k, &[a.to_string(), b.to_string()]);
    let place = mission.string_args176("ACT_RACING_PLACE", &[nth]);
    let per = rc.lines.len();
    let vis = |a: usize, b: usize| r.lines[a.min(r.lines.len())..b.min(r.lines.len())].iter().filter(|l| l.1.visible).count();
    let lap = (r.next / per.max(1)).min(rc.laps as usize - 1);
    let mut t = place;
    if rc.laps > 1 { t += &format!("   {}", n("ACT_RACING_LAP_COUNT", lap + 1, rc.laps as usize)); }
    let all = vis(lap * per, (lap + 1) * per);
    if all > 1 { t += &format!("   {}", n("ACT_RACING_CHECKPOINT_COUNT", vis(lap * per, r.next), all)); }
    h.bars35 = vec![(t, (r.s / r.path.len().max(1.0)).clamp(0.0, 1.0))];
    let m = if r.out_t > 0.0 { Some(mission.string_args176("ACT_RACING_NOT_IN_VEHICLE_MSG", &[((BACK_S - r.out_t).max(0.0).ceil() as i32).to_string()])) } else { r.msg.map(|m| s(m.0)) };
    if let Some(m) = m { h.help = Some(m); h.help_rich = None; h.help_alpha = Some(1.0); }
}

impl super::super::Running {
    fn race176_build(&self, run: &Run) -> Option<(Path, Vec<(f32, Line)>)> {
        let rc = run.lv().race.as_ref()?;
        let g = &self.traffic.director.graph;
        let off = &self.traffic.director.offroad;
        let mut p = Path::default();
        let mut lines = Vec::new();
        p.push(rc.start.at.pos);
        let mut from = rc.start.at;
        for l in rc.unrolled() {
            let direct = (l.at.pos - from.pos).with_y(0.0).length();
            // checkpoints are close together and lie on the road; only long legs follow the lanes, if those are no detour
            if direct > 130.0 && let Some(r) = crate::mission::vehicles33::road_route37(g, off, from.pos, race::yaw_dir(from.yaw), l.at.pos) {
                let mut q = Path::default();
                q.push(from.pos);
                for x in r.iter().filter(|x| (**x - from.pos).with_y(0.0).length() > 12.0 && (**x - l.at.pos).with_y(0.0).length() > 12.0) { q.push(*x); }
                q.push(l.at.pos);
                log::info!("race176: leg {direct:.0} m -> road {:.0} m", q.len());
                if q.len() < direct * 1.35 { for x in &q.pts[1..q.pts.len() - 1] { p.push(*x); } }
            }
            p.push(l.at.pos);
            lines.push((p.len(), l));
            from = l.at;
        }
        Some((p, lines))
    }

    pub(super) fn act145_race(&mut self, r: &mut RaceRun, run: &Run, dt: f32) {
        let Some(rc) = run.lv().race.clone() else { return };
        r.t += dt;
        if let Some(m) = &mut r.msg { m.1 -= dt; if m.1 <= 0.0 { r.msg = None; } }
        if r.lines.is_empty() {
            let Some((p, l)) = self.race176_build(run) else { return };
            log::info!("race176: {} level {} '{}': {:.0} m, {} lines ({} visible), {} lap(s), {} opponents", run.act.id, run.level + 1, run.lv().name, p.len(), l.len(), l.iter().filter(|x| x.1.visible).count(), rc.laps, rc.foes.len());
            r.path = p; r.lines = l; r.place = 1;
            r.cars = rc.foes.iter().enumerate().map(|(i, f)| Racer { top: race::top_speed(f.skill), grip: Some(race::grip177(f.skill)), lane: [1.4, -1.4, 0.0][i % 3], ..Default::default() }).collect();
        }
        for (i, c) in r.cars.iter_mut().enumerate() { if c.id.is_none() { c.id = self.mission.veh_id47(&format!("act145_op{i}")); if c.id.is_some() { log::info!("race176: opponent {i} is on the grid"); } } }
        // the flaming barrels of the start line, then of the next line ("Drive between the flaming barrels")
        let me = self.player.position();
        let gate = if r.phase == 0 { Some(rc.start) } else { r.lines.get(r.next).map(|l| l.1) };
        if let Some(g) = gate && g.at.pos.distance(me) < 180.0 && (r.t * 20.0) as i32 != ((r.t - dt) * 20.0) as i32 { for b in g.barrels { self.combat.fx.flame(b + Vec3::Y * 0.9); } }
        // the barrels themselves: this gate and the next one, on the ground
        if r.phase == 2 { race::set_barrels(Vec::new()); return; }
        let mut up: Vec<Vec3> = gate.iter().flat_map(|g| g.barrels).collect();
        if r.phase == 1 && let Some(l) = r.lines[(r.next + 1).min(r.lines.len())..].iter().find(|l| l.1.visible) { up.extend(l.1.barrels); }
        up.retain(|b| b.distance(me) < 250.0);
        race::set_barrels(up);
        let id = self.drive.driving_id();
        let riding = id.is_some() || self.bikes.riding();
        let at = id.and_then(|i| self.player.physics().vehicle(i)).map_or(me, |v| v.sim.position);
        if id.is_some() { r.car = id; }
        if r.phase == 0 {
            let f = race::yaw_dir(rc.start.at.yaw);
            let d = at - rc.start.at.pos;
            let (along, side) = (d.dot(f), d.with_y(0.0).dot(Vec3::new(f.z, 0.0, -f.x)));
            if riding && along.abs() < 4.0 && side.abs() < rc.start.half + 2.0 && d.y.abs() < 5.0 && r.cars.iter().all(|c| c.id.is_some()) {
                r.phase = 1;
                r.next = next_visible(&r.lines, 0);
                for c in &mut r.cars { if let Some(v) = c.id.and_then(|i| self.player.physics().vehicle(i)) { c.s = 0.0f32.max((v.sim.position - rc.start.at.pos).dot(f)); } }
                log::info!("race176: GO (player at {at:.0?})");
                self.mission.act145_call("act145_go");
                self.mission.act145_call(&format!("act145_cp{}", r.next));
            }
            return;
        }
        // player
        if riding {
            r.out_t = 0.0;
            let lim = r.lines[r.next].0;
            r.s = r.path.project(at, r.s - 40.0, lim).0;
            let l = r.lines[r.next].1;
            let d = at - l.at.pos;
            if d.with_y(0.0).length() < l.half + 4.0 && d.y.abs() < 8.0 {
                log::info!("race176: line {}/{} at {:.1} s, place {}", r.next + 1, r.lines.len(), r.t, r.place);
                r.s = lim;
                if r.next + 1 >= r.lines.len() {
                    r.phase = 2;
                    r.next += 1;
                    log::info!("race176: player finished in place {}", r.place);
                    self.mission.act145_call("act145_win");
                    return;
                }
                r.next = next_visible(&r.lines, r.next + 1);
                self.mission.act145_call(&format!("act145_cp{}", r.next));
            }
        } else {
            r.out_t += dt;
            if r.out_t > BACK_S { r.phase = 2; self.mission.act145_fail("ACT_RACING_TIME_EXPIRED_MSG"); return; }
        }
        if r.car.is_some_and(|c| self.drive.wrecked_id(c)) { r.phase = 2; self.mission.act145_fail("ACT_RACING_VEHICLE_DEAD_MSG"); return; }
        // opponents
        let boxes = self.player.physics().car_boxes();
        let me = at;
        for (i, c) in r.cars.iter_mut().enumerate() {
            let Some(id) = c.id else { continue };
            if c.out { continue; }
            if self.drive.wrecked_id(id) || self.drive.driving_id() == Some(id) { c.out = true; log::info!("race176: opponent {i} is out"); continue; }
            race176_drive(self.player.physics_mut(), &r.path, c, id, r.s, me, &boxes, dt);
            c.pos = self.player.physics().vehicle(id).map(|v| v.sim.position);
            c.log_t -= dt;
            if c.log_t <= 0.0 { c.log_t = 5.0; log::info!("race176: opponent {i} at {:.0} / {:.0} m, {:.0} m/s{} (player {:.0}) top/corner/want/ahead {:.0?}", c.s, r.path.len(), c.spd, if c.ghost { " far" } else { "" }, r.s, c.dbg); }
            if c.s >= r.path.len() - 3.0 {
                r.phase = 2;
                log::info!("race176: opponent {i} won after {:.1} s, player at {:.0} / {:.0} m", r.t, r.s, r.path.len());
                self.mission.act145_fail("ACT_RACING_BEATEN");
                return;
            }
        }
        let place = 1 + r.cars.iter().filter(|c| !c.out && c.s > r.s).count();
        if place != r.place {
            if place == 1 { r.msg = Some(("ACT_RACING_LEAD_CHANGED_YOU", 3.0)); } else if r.place == 1 { r.msg = Some(("ACT_RACING_LEAD_CHANGED_OTHER", 3.0)); }
            r.place = place;
        }
    }

    /// QA (STILWATER_ACT145_QA "<id>:<level>:win|fail"): a car is put behind the start line and driven along the route (win fast, fail slow).
    pub(super) fn race176_qa(&mut self, r: &mut RaceRun, run: &Run, mode: &str, dt: f32) -> Option<&'static str> {
        let rc = run.lv().race.clone()?;
        let f = race::yaw_dir(rc.start.at.yaw);
        r.qa_t += dt;
        if r.lines.is_empty() { return None; }
        let Some(id) = r.qa_car else {
            if r.qa_t - dt < 1.0 && r.qa_t >= 1.0 { crate::mission::Mission::teleport(&mut self.player, &mut self.camera, rc.start.at.pos - f * 24.0 + Vec3::Y * 0.4, rc.start.at.yaw); }
            if r.cars.iter().any(|c| c.id.is_none()) { if r.qa_t > 100.0 { log::error!("race176 qa: opponents did not spawn"); } return None; }
            let ops: Vec<u32> = r.cars.iter().filter_map(|c| c.id.map(|i| i.0 as u32)).collect();
            let near = self.drive.cars149(self.player.physics()).filter(|c| !c.3 && !ops.contains(&c.0) && !c.1.starts_with("sr2_")).min_by(|a, b| a.2.distance(rc.start.at.pos).total_cmp(&b.2.distance(rc.start.at.pos))).map(|c| c.0);
            let id = match near { Some(n) => sr_physics::VehicleId(n as usize), None => { let c = r.cars.last_mut()?; c.out = true; log::warn!("race176 qa: no other car, the last opponent's car is used"); c.id? } };
            self.player.physics_mut().place_vehicle(id, rc.start.at.pos - f * 16.0 + Vec3::Y * 0.6, rc.start.at.yaw);
            let ok = self.drive.enter_id47(&mut self.player, id);
            log::info!("race176 qa: player car {id:?}, entered {ok}");
            r.qa_car = Some(id);
            r.qa_t = 200.0;
            return None;
        };
        if r.qa_t < 206.0 { return if r.qa_t >= 203.0 && r.qa_t - dt < 203.0 { Some("grid") } else { None }; }
        self.drive.bot_repair75(0.5); // play177: the QA car goes straight through the traffic
        let v = self.player.physics().vehicle(id)?;
        let at = v.sim.position;
        let y = v.sim.velocity.y;
        let dir = if r.phase == 0 { f } else {
            r.qa_s = r.path.project(at, r.qa_s, r.qa_s + 40.0).0;
            (r.path.at(r.qa_s + 9.0) - at).with_y(0.0).normalize_or(f)
        };
        let top = if mode == "fail" { 5.0 } else if mode == "even" { 24.0 } else { 34.0 }; // play177: even = an ordinary driver
        let spd = if r.phase == 0 { 8.0 } else { race::corner_speed(&r.path, r.qa_s, top, race::GRIP) };
        if let Some(v) = self.player.physics_mut().vehicle_mut(id) {
            v.asleep = false;
            v.sim.velocity = dir * spd + Vec3::Y * y;
            let have = v.yaw();
            let turn = { let d = dir.x.atan2(dir.z) - have; d.sin().atan2(d.cos()) };
            v.sim.angular_velocity.y = (turn * 6.0).clamp(-4.0, 4.0);
        }
        let k = 5.0;
        if (r.qa_t / k) as i32 != ((r.qa_t - dt) / k) as i32 { return Some("race"); }
        None
    }
}

/// One frame of one opponent: steer along the route, brake for corners, pass slower cars, hop back on the road when stuck.
pub(super) fn race176_drive(ph: &mut sr_physics::PhysicsWorld, path: &Path, c: &mut Racer, id: sr_physics::VehicleId, player_s: f32, player: Vec3, boxes: &[(Vec3, glam::Quat, Vec3)], dt: f32) {
    let Some(v) = ph.vehicle(id) else { return };
    let (pos, vel, yaw) = (v.sim.position, v.sim.velocity, v.yaw());
    // keep the race together (GUESSED): a car far ahead eases off a little, one far behind pushes
    let gap = c.s - player_s;
    let top = c.top * (1.0 - (gap / 500.0).clamp(-0.18, 0.18));
    let want = race::corner_speed(path, c.s, top, c.grip.unwrap_or(race::GRIP));
    let floor = |ph: &sr_physics::PhysicsWorld, p: Vec3| ph.raycast_static(p + Vec3::Y * 4.0, Vec3::NEG_Y, 12.0).map(|h| h.point.y);
    let far = pos.distance(player);
    if c.ghost || far > GHOST_M {
        if !c.ghost { c.ghost = true; c.spd = vel.with_y(0.0).length(); }
        c.spd += (want - c.spd).clamp(-9.0 * dt, 5.0 * dt);
        c.s += c.spd * dt;
        let (p, d) = (path.at(c.s) + { let d = path.dir(c.s); Vec3::new(d.z, 0.0, -d.x) * c.lane }, path.dir(c.s + 3.0));
        let ground = if p.distance(player) < GHOST_M - 15.0 { floor(ph, p) } else { None };
        ph.place_vehicle(id, Vec3::new(p.x, ground.unwrap_or(p.y) + 0.6, p.z), d.x.atan2(d.z));
        if let Some(v) = ph.vehicle_mut(id) { v.asleep = ground.is_none(); if ground.is_some() { v.sim.velocity = d * c.spd; c.ghost = false; } }
        return;
    }
    let spd = vel.with_y(0.0).length();
    c.spd = spd;
    let (s, off) = path.project(pos, c.s, c.s + 45.0);
    c.s = s;
    let f = race::yaw_dir(yaw);
    let look = 6.0 + 0.45 * spd;
    let side = |d: Vec3| Vec3::new(d.z, 0.0, -d.x);
    let mut aim = path.at(c.s + look) + side(path.dir(c.s + look)) * c.lane;
    let mut want = want;
    // traffic, the player and the others: pass on the free side, else slow down behind them
    let to = (aim - pos).with_y(0.0).normalize_or(f);
    let r = side(to);
    let reach = 8.0 + spd * 1.1;
    let lane = |o: f32| boxes.iter().filter_map(|b| { let d = (b.0 - pos).with_y(0.0); let (a, l) = (d.dot(to), d.dot(r)); (d.length() > 2.5 && (b.0.y - pos.y).abs() < 3.0 && a > 1.5 && a < reach && (l - o).abs() < 2.3).then_some(a) }).fold(f32::MAX, f32::min);
    let ahead = lane(0.0);
    if ahead < f32::MAX {
        let wall = |o: f32| { let q = to * (ahead + 5.0) + r * o; let l = q.length(); ph.raycast_static(pos + Vec3::Y * 0.7, q / l, l).is_some() };
        let free = |o: f32| if wall(o) { 0.0 } else { lane(o) };
        let (a, b) = (free(-3.4), free(3.4));
        // play177: a quick rival also goes round on the far lane, and keeps his speed while he passes
        let wide = if race::fast177() && c.grip.is_some() && a.max(b) <= ahead + 4.0 { [-6.6f32, 6.6].into_iter().map(|o| (free(o), o)).filter(|q| q.0 > ahead + 8.0).max_by(|x, y| x.0.total_cmp(&y.0)) } else { None };
        if let Some((_, o)) = wide { aim = pos + to * (ahead + 4.0).max(8.0) + r * o; want = want.min(18.0); }
        else if a.max(b) > ahead + 4.0 { aim = pos + to * (ahead + 4.0).max(8.0) + r * if a >= b { -3.4 } else { 3.4 }; want = want.min(if race::fast177() && c.grip.is_some() { 27.0 } else { 20.0 }); }
        else { want = want.min(4.0 + ((ahead - 6.0) * 1.2).max(0.0)); }
    }
    c.dbg = [top, race::corner_speed(path, c.s, top, c.grip.unwrap_or(race::GRIP)), want, ahead.min(999.0)]; // play177 log only
    let d = (aim - pos).with_y(0.0).normalize_or(f);
    let (cross, dot) = (f.x * d.z - f.z * d.x, f.dot(d));
    let mut steer = (-cross * 2.5).clamp(-1.0, 1.0);
    if dot < 0.0 { steer = if cross <= 0.0 { 1.0 } else { -1.0 }; want = want.min(8.0); }
    let ctl = Controls { throttle: if spd < want { 1.0 } else { 0.0 }, brake: if spd > want + 2.0 { 0.8 } else { 0.0 }, steer, handbrake: false };
    let upside = ph.vehicle(id).is_some_and(|v| (v.sim.rotation * Vec3::Y).y < 0.3);
    c.stuck = if c.top <= 0.0 { 0.0 } else if spd < 1.5 || off > 22.0 || upside { c.stuck + dt } else { (c.stuck - dt * 2.0).max(0.0) };
    if c.stuck > 2.5 || pos.y < path.at(c.s).y - 15.0 {
        let p = path.at(c.s + 6.0);
        let d = path.dir(c.s + 8.0);
        let y = floor(ph, p).unwrap_or(p.y);
        log::info!("race176: opponent stuck at {pos:.0?} ({off:.0} m off) -> back on the road at {:.0} m", c.s + 6.0);
        ph.place_vehicle(id, Vec3::new(p.x, y + 0.5, p.z), d.x.atan2(d.z));
        c.stuck = 0.0;
        return;
    }
    ph.set_controls(id, ctl);
}
