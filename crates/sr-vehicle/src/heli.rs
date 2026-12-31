// SPDX-License-Identifier: Apache-2.0
//! heli47: SR2 helicopters - retail flight parameters + a simple arcade flight model.
//!
//! VERIFIED (retail bytes, `<name>_veh.xtbl` `<Vehicle_Type><Helicopter>`, 7 helis in the
//! `Helicopter` vehicle group: heli_standard_01/02/03, heli_4dr_police01/02, heli_fighter_01,
//! sp_ufo01; dump `_engine_scratch/s47/sr2/heli47/`): the field NAMES and VALUES below.
//! GUESSED: what each value MEANS / its units, and the whole flight model ([`HeliSim`]).
//! The retail heli code is not decoded; the model only has to feel like a helicopter.

use glam::{Quat, Vec3};

use crate::sim::Ground;

/// `<Vehicle_Type><Helicopter>` of a `_veh.xtbl` (+ mass / drag / max speed of the record).
#[derive(Debug, Clone, PartialEq)]
pub struct HeliParams {
    pub name: String,
    pub mass: f32,
    /// SR2 car space (x right, y up, z forward).
    pub rotor_center: Vec3,
    pub rotor_radius: f32,
    pub tail_rotor_center: Vec3,
    pub steering_accel: f32,
    pub elevation_speed: f32,
    pub elevation_accel: f32,
    pub elevation_damp: f32,
    pub autolevel_accel: f32,
    pub pitch_bias: f32,
    pub tail_accel: f32,
    pub rotor_tilt: f32,
    pub extra_speed_accel: f32,
    pub tilt_lift_loss: f32,
    pub drag: f32,
    /// `Maximum_Speed` (only heli_standard_02 = 90, _03 = 80; mph GUESSED like cars).
    pub max_speed: Option<f32>,
    /// heli47 phase 5: <Max_Hitpoints> (VERIFIED: standard_01 8000, police 7000, fighter 10000).
    pub max_hitpoints: f32,
}

impl Default for HeliParams {
    /// heli_standard_01 'Horizon' (retail values).
    fn default() -> Self {
        HeliParams {
            name: "heli_standard_01".into(),
            mass: 3855.0,
            rotor_center: Vec3::new(0.0, 1.45, -0.2),
            rotor_radius: 6.0,
            tail_rotor_center: Vec3::new(0.0, 0.15, -7.75),
            steering_accel: 0.0125,
            elevation_speed: 22.0,
            elevation_accel: 4.5,
            elevation_damp: 1.25,
            autolevel_accel: 130.0,
            pitch_bias: 25.0,
            tail_accel: 1.85,
            rotor_tilt: 0.0,
            extra_speed_accel: 14.0,
            tilt_lift_loss: 11.0,
            drag: 0.2,
            max_speed: None,
            max_hitpoints: 8000.0,
        }
    }
}

impl HeliParams {
    /// From a `<Vehicle>` record of `<name>_veh.xtbl`; None when it has no `<Helicopter>` block.
    pub fn from_record(e: &sr_formats::sr2_tables::XElem) -> Option<HeliParams> {
        let h = e.at("Vehicle_Type/Helicopter")?;
        let d = HeliParams::default();
        let v3 = |p: &str, dv: Vec3| -> Vec3 {
            h.at(p).map_or(dv, |x| Vec3::new(x.f32("X").unwrap_or(dv.x), x.f32("Y").unwrap_or(dv.y), x.f32("Z").unwrap_or(dv.z)))
        };
        Some(HeliParams {
            name: e.get("Name").unwrap_or("").to_string(),
            mass: e.f32("Mass").unwrap_or(d.mass),
            rotor_center: v3("Rotor_Center", d.rotor_center),
            rotor_radius: h.f32("Rotor_Radius").unwrap_or(d.rotor_radius),
            tail_rotor_center: v3("Tail_Rotor_Center", d.tail_rotor_center),
            steering_accel: h.f32("Steering_Accel").unwrap_or(d.steering_accel),
            elevation_speed: h.f32("Elevation_Speed").unwrap_or(d.elevation_speed),
            elevation_accel: h.f32("Elevation_Accel").unwrap_or(d.elevation_accel),
            elevation_damp: h.f32("Elevation_Damp").unwrap_or(d.elevation_damp),
            autolevel_accel: h.f32("Autolevel_Accel").unwrap_or(d.autolevel_accel),
            pitch_bias: h.f32("Pitch_Bias").unwrap_or(d.pitch_bias),
            tail_accel: h.f32("Tail_Accel").unwrap_or(d.tail_accel),
            rotor_tilt: h.f32("Rotor_Tilt").unwrap_or(d.rotor_tilt),
            extra_speed_accel: h.f32("Extra_Speed_Accel").unwrap_or(d.extra_speed_accel),
            tilt_lift_loss: h.f32("Tilt_Lift_Loss").unwrap_or(d.tilt_lift_loss),
            drag: e.f32("Aerodynamics/Drag_Coefficient").unwrap_or(d.drag),
            max_speed: e.f32("Maximum_Speed"),
            max_hitpoints: e.f32("Max_Hitpoints").unwrap_or(d.max_hitpoints),
        })
    }

    /// Top horizontal speed in m/s. GUESSED: Maximum_Speed is mph like the cars; helis without
    /// one get 40 m/s (~90 mph, the Thompson's value).
    pub fn top_speed(&self) -> f32 {
        self.max_speed.map_or(40.0, |m| m * 0.447)
    }
}

/// Pilot input, all -1..1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HeliControls {
    /// + = nose down / fly forward.
    pub pitch: f32,
    /// + = bank right (strafe).
    pub roll: f32,
    /// + = turn right.
    pub yaw: f32,
    /// + = climb.
    pub lift: f32,
    /// Engine on (rotor spools up) - the pilot is in the seat.
    pub engine: bool,
}

/// One helicopter in flight. World space: y up; `yaw` 0 = facing +z (SR2 car forward).
#[derive(Debug, Clone)]
pub struct HeliSim {
    pub p: HeliParams,
    pub pos: Vec3,
    pub vel: Vec3,
    pub yaw: f32,
    pub yaw_rate: f32,
    /// Visual body tilt (rad): + pitch = nose down, + roll = right side down.
    pub pitch: f32,
    pub roll: f32,
    /// 0..1 rotor speed (spool).
    pub rotor: f32,
    /// Accumulated rotor angles (rad), main / tail.
    pub rotor_angle: f32,
    pub tail_angle: f32,
    pub grounded: bool,
    /// heli48: largest impact speed (m/s, into a wall or the ground) since the last take_impact().
    pub impact: f32,
    /// heli48: ground slope under the skids (pitch, roll rad) while landed (tilt-to-ground).
    pub slope: (f32, f32),
}

/// GUESSED constants (retail code not decoded).
const SPOOL_UP_S: f32 = 3.0;
const SPOOL_DOWN_S: f32 = 6.0;
const ROTOR_RPS: f32 = 6.0; // main rotor revolutions / s at full speed (visual)
const TAIL_RPS: f32 = 18.0;
const GRAVITY: f32 = 9.81;
// heli48: body collision probe (GUESSED: retail uses the car_pc collision hull, not decoded)
const BODY_UP: f32 = 1.5; // body centre above the skids
const BODY_REACH: f32 = 3.0; // nose / side reach from the centre
const SKID_HALF: (f32, f32) = (2.0, 1.2); // half skid length / half track for the tilt-to-ground samples

impl HeliSim {
    pub fn new(p: HeliParams, pos: Vec3, yaw: f32) -> Self {
        HeliSim { p, pos, vel: Vec3::ZERO, yaw, yaw_rate: 0.0, pitch: 0.0, roll: 0.0, rotor: 0.0, rotor_angle: 0.0, tail_angle: 0.0, grounded: true, impact: 0.0, slope: (0.0, 0.0) }
    }

    pub fn rotation(&self) -> Quat {
        // yaw about +y, then pitch about local +x (nose down = +), roll about local +z.
        Quat::from_rotation_y(self.yaw) * Quat::from_rotation_x(self.pitch) * Quat::from_rotation_z(-self.roll)
    }

    pub fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin(), 0.0, self.yaw.cos())
    }

    /// heli48: impact speed since the last call (then reset).
    pub fn take_impact(&mut self) -> f32 {
        std::mem::take(&mut self.impact)
    }

    pub fn speed(&self) -> f32 {
        self.vel.length()
    }

    /// Advance `dt` seconds. Frame-rate independent: sub-steps of <= 1/120 s.
    /// `ground` answers rays in world space (city + terrain); `clear` = distance from the model
    /// origin down to the skids (origin height above ground when landed).
    pub fn step(&mut self, c: HeliControls, dt: f32, ground: &dyn Ground, clear: f32) {
        let mut left = dt.clamp(0.0, 0.25);
        while left > 1e-6 {
            let h = left.min(1.0 / 120.0);
            self.sub(c, h, ground, clear);
            left -= h;
        }
    }

    fn sub(&mut self, c: HeliControls, dt: f32, ground: &dyn Ground, clear: f32) {
        let p = &self.p;
        // rotor spool
        let target = if c.engine { 1.0 } else { 0.0 };
        let rate = if target > self.rotor { 1.0 / SPOOL_UP_S } else { 1.0 / SPOOL_DOWN_S };
        self.rotor = (self.rotor + (target - self.rotor).signum() * rate * dt).clamp(0.0, 1.0);
        self.rotor_angle = (self.rotor_angle + self.rotor * ROTOR_RPS * std::f32::consts::TAU * dt) % std::f32::consts::TAU;
        self.tail_angle = (self.tail_angle + self.rotor * TAIL_RPS * std::f32::consts::TAU * dt) % std::f32::consts::TAU;
        let auth = ((self.rotor - 0.6) / 0.4).clamp(0.0, 1.0); // control authority once spooled
        let (pc, rc, yc, lc) = (c.pitch.clamp(-1.0, 1.0) * auth, c.roll.clamp(-1.0, 1.0) * auth, c.yaw.clamp(-1.0, 1.0) * auth, c.lift.clamp(-1.0, 1.0) * auth);

        // body tilt: Pitch_Bias = max pitch in degrees (GUESSED), roll max same; Autolevel_Accel
        // (deg/s^2 GUESSED) pulls the tilt to the stick target.
        let max_tilt = p.pitch_bias.clamp(5.0, 45.0).to_radians();
        let lvl = (p.autolevel_accel.to_radians() * 0.05).max(1.0); // 1/s
        let k = 1.0 - (-lvl * dt).exp();
        let in_air = !self.grounded;
        let (tp, tr) = if in_air { (pc * max_tilt, (rc + yc * 0.5) * max_tilt * 0.8) } else { self.slope }; // heli48: landed = sit on the slope
        self.pitch += (tp - self.pitch) * k;
        self.roll += (tr - self.roll) * k;

        // yaw: Tail_Accel = yaw accel rad/s^2 (GUESSED), damped (Normal_Spin_Damping 3).
        let max_yaw = 1.4; // rad/s GUESSED
        self.yaw_rate += (yc * p.tail_accel * 2.0 - self.yaw_rate * 3.0 * 0.5) * dt;
        self.yaw_rate = self.yaw_rate.clamp(-max_yaw, max_yaw);
        if !in_air {
            self.yaw_rate *= (1.0 - 6.0 * dt).max(0.0);
        }
        self.yaw = (self.yaw + self.yaw_rate * dt).rem_euclid(std::f32::consts::TAU);

        // vertical: Elevation_Speed m/s max climb, Elevation_Accel m/s^2 toward it,
        // Elevation_Damp = how fast it settles (GUESSED). Lift holds altitude while spooled; tilt costs
        // lift (Tilt_Lift_Loss GUESSED %/rad scale).
        let tilt = (self.pitch.abs() + self.roll.abs()).min(1.0);
        let hold = self.rotor.powi(2); // fraction of gravity the rotor cancels
        let want_vy = lc * p.elevation_speed;
        let damp = if lc.abs() < 0.1 { p.elevation_damp * 2.0 } else { p.elevation_damp }; // stick centred: hold altitude harder (GUESSED)
        let mut ay = (want_vy - self.vel.y) * damp * hold - GRAVITY * (1.0 - hold);
        ay = ay.clamp(-p.elevation_accel * 3.0 - GRAVITY, p.elevation_accel * 2.0);
        ay -= tilt * p.tilt_lift_loss * 0.05 * hold;

        // horizontal: tilt the thrust; Extra_Speed_Accel = forward accel at full tilt (GUESSED),
        // drag holds the top speed.
        let fwd = self.forward();
        let right = Vec3::new(fwd.z, 0.0, -fwd.x);
        let tilt_f = self.pitch / max_tilt;
        let tilt_r = self.roll / max_tilt;
        let acc_h = (fwd * tilt_f + right * tilt_r * 0.6) * p.extra_speed_accel * hold;
        let vh = Vec3::new(self.vel.x, 0.0, self.vel.z);
        let top = p.top_speed();
        let drag_k = p.extra_speed_accel / (top * top).max(1.0);
        let drag = -vh * vh.length() * drag_k - vh * 0.15; // quadratic + small linear (hover drift dies)
        let mut a = acc_h + drag;
        a.y = ay;
        if self.grounded {
            // on the ground: no sliding
            self.vel.x *= (1.0 - 8.0 * dt).max(0.0);
            self.vel.z *= (1.0 - 8.0 * dt).max(0.0);
        }
        self.vel += a * dt;
        // heli48: wall collision - a ray from the body centre along the horizontal move; the velocity
        // into the wall is removed (slide along it) and its speed kept as an impact.
        let hstep = Vec3::new(self.vel.x, 0.0, self.vel.z) * dt;
        let hl = hstep.length();
        if hl > 1e-5 {
            let d = hstep / hl;
            let c = Vec3::new(self.pos.x, self.pos.y - clear + BODY_UP, self.pos.z);
            if let Some(h) = ground.raycast(c, d, hl + BODY_REACH) {
                let n = h.normal;
                let into = self.vel.dot(n);
                if into < 0.0 {
                    self.impact = self.impact.max(-into);
                    self.vel -= n * into;
                }
            }
        }
        let next = self.pos + self.vel * dt;

        // ground: ray from above the skids straight down
        let probe = 50.0;
        let from = Vec3::new(next.x, next.y - clear + 1.0, next.z);
        let floor = ground.raycast(from, Vec3::NEG_Y, probe).map(|h| from.y - h.distance + clear);
        self.pos = next;
        match floor {
            Some(f) if self.pos.y <= f + 0.02 => {
                self.pos.y = f;
                if self.vel.y < 0.0 {
                    // heli48: a powered descent (<= Elevation_Speed) is a landing, not a crash: only the speed
                    // beyond it counts (job 5428: autopilot set down at 21.3 m/s on the church roof = 5334 dmg before)
                    let fall = -self.vel.y - self.p.elevation_speed * self.rotor;
                    if fall > 0.0 { self.impact = self.impact.max(fall); }
                    self.vel.y = 0.0;
                }
                self.grounded = true;
                // heli48: tilt-to-ground - skid corner rays give the slope (missing hit = same height)
                let fw = self.forward();
                let rt = Vec3::new(fw.z, 0.0, -fw.x);
                let h = |o: Vec3| {
                    let s = Vec3::new(self.pos.x, f - clear + 1.5, self.pos.z) + o;
                    ground.raycast(s, Vec3::NEG_Y, 4.0).map_or(f - clear, |r| s.y - r.distance)
                };
                let (fr, bk, lf, rg) = (h(fw * SKID_HALF.0), h(-fw * SKID_HALF.0), h(-rt * SKID_HALF.1), h(rt * SKID_HALF.1));
                self.slope = (((bk - fr) / (2.0 * SKID_HALF.0)).atan().clamp(-0.35, 0.35), ((lf - rg) / (2.0 * SKID_HALF.1)).atan().clamp(-0.35, 0.35));
            }
            _ => {
                self.grounded = false;
            }
        }
        if self.grounded && self.vel.y > 0.05 {
            self.grounded = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::FlatGround;

    fn fly(sim: &mut HeliSim, c: HeliControls, secs: f32, dt: f32) {
        let g = FlatGround { height: 0.0 };
        let n = (secs / dt) as usize;
        for _ in 0..n {
            sim.step(c, dt, &g, 1.0);
        }
    }

    #[test]
    fn heli47_spool_climb_hover_forward() {
        let mut s = HeliSim::new(HeliParams::default(), Vec3::new(0.0, 1.0, 0.0), 0.0);
        // engine off: stays on the ground
        fly(&mut s, HeliControls::default(), 1.0, 1.0 / 60.0);
        assert!(s.grounded && (s.pos.y - 1.0).abs() < 0.05, "{:?}", s.pos);
        // spool + climb
        fly(&mut s, HeliControls { engine: true, lift: 1.0, ..Default::default() }, 8.0, 1.0 / 60.0);
        assert!(s.pos.y > 20.0, "climb {:?}", s.pos);
        assert!(s.vel.y <= s.p.elevation_speed + 0.5);
        // hover: altitude roughly held
        let y0 = s.pos.y;
        fly(&mut s, HeliControls { engine: true, ..Default::default() }, 4.0, 1.0 / 60.0);
        assert!((s.pos.y - y0).abs() < 15.0, "hover drift {} -> {}", y0, s.pos.y);
        // forward: moves along +z, below top speed
        fly(&mut s, HeliControls { engine: true, pitch: 1.0, ..Default::default() }, 10.0, 1.0 / 60.0);
        assert!(s.vel.z > 10.0 && s.speed() <= s.p.top_speed() + 2.0, "fwd {:?}", s.vel);
        assert!(s.rotor > 0.99);
    }

    #[test]
    fn heli47_fps_independent() {
        let c = HeliControls { engine: true, lift: 0.6, pitch: 0.7, yaw: 0.4, ..Default::default() };
        let mut a = HeliSim::new(HeliParams::default(), Vec3::new(0.0, 1.0, 0.0), 0.0);
        let mut b = a.clone();
        fly(&mut a, c, 6.0, 1.0 / 30.0);
        fly(&mut b, c, 6.0, 1.0 / 240.0);
        assert!((a.pos - b.pos).length() < 1.5, "{:?} vs {:?}", a.pos, b.pos);
        assert!((a.yaw - b.yaw).abs() < 0.1);
    }

    #[test]
    fn heli47_lands() {
        let mut s = HeliSim::new(HeliParams::default(), Vec3::new(0.0, 1.0, 0.0), 0.0);
        fly(&mut s, HeliControls { engine: true, lift: 1.0, ..Default::default() }, 6.0, 1.0 / 60.0);
        fly(&mut s, HeliControls { engine: true, lift: -1.0, ..Default::default() }, 12.0, 1.0 / 60.0);
        assert!(s.grounded && (s.pos.y - 1.0).abs() < 0.1, "{:?}", s.pos);
    }

    /// heli47: dump every SR2 heli (Helicopter group) - flight params + car_pc parts/points -
    /// into _engine_scratch/s47/sr2/heli47/ (run: test -p sr-vehicle heli47_dump -- --ignored).
    #[test]
    #[ignore]
    fn heli47_dump() {
        use sr_formats::sr2_tables::Sr2Install;
        use std::fmt::Write;
        let Some(inst) = Sr2Install::find_default() else { eprintln!("heli47: no SR2 install"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s47/sr2/heli47");
        std::fs::create_dir_all(&out).unwrap();
        let mut s = String::new();
        let list = inst.xtbl("vehicles").unwrap();
        let mut n_heli = 0;
        for r in list.records() {
            let Some(name) = r.str("Name") else { continue };
            let Ok(veh) = inst.xtbl(&format!("{name}_veh")) else { continue };
            let Some(rec) = veh.records().first() else { continue };
            let Some(hp) = HeliParams::from_record(rec) else { continue };
            n_heli += 1;
            writeln!(s, "== {name} group={} display={} params={hp:?}", rec.get("Group").unwrap_or(""), rec.get("Display_Name").unwrap_or("")).unwrap();
            match sr_formats::sr2_vehicle::load_sr2_vehicle_from(&inst, name) {
                Ok(v) => {
                    let lod0 = v.assemble(0, &|_| true);
                    writeln!(s, "  car_pc OK parts={} blocks={} points={} tris={} bbox={:?} default_vids={:?}", v.parts.len(), v.blocks.len(), v.points.len(), lod0.triangle_count(), lod0.bbox(), v.default_vids).unwrap();
                    for (i, p) in v.parts.iter().enumerate() {
                        let (_, w) = v.part_world(i);
                        let tris = p.block.and_then(|b| v.blocks.get(b)).and_then(|b| b.lods.first()).map_or(0, |l| l.triangle_count());
                        let bb = p.block.and_then(|b| v.blocks.get(b)).and_then(|b| b.lods.first()).and_then(|l| l.bbox());
                        let par = if p.parent >= 0 { v.parts.get(p.parent as usize).map_or("?".to_string(), |x| x.name.clone()) } else { "-".into() };
                        writeln!(s, "  part #{i} {} kind {} flags {:#x} parent {par} world ({:.3},{:.3},{:.3}) rot_id {} block {:?} tris {tris} bbox {:?} vids {:?}", p.name, p.kind, p.flags, w[0], w[1], w[2], p.rot == [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0], p.block, bb, p.vids).unwrap();
                    }
                    for pt in &v.points {
                        writeln!(s, "  point {} ({:.3},{:.3},{:.3}) q {:?}", pt.name, pt.pos[0], pt.pos[1], pt.pos[2], pt.quat).unwrap();
                    }
                }
                Err(e) => writeln!(s, "  car_pc ERR {e}").unwrap(),
            }
            for ext in ["rig_pc", "cvtf"] {
                if let Some(b) = inst.read(&format!("{name}.{ext}")) {
                    writeln!(s, "  {name}.{ext} {} bytes", b.len()).unwrap();
                    std::fs::write(out.join(format!("{name}.{ext}")), &b).unwrap();
                }
            }
        }
        // extra raw tables for the notes
        for m in ["heli_land_sr2_city.cts", "heli_br.cts", "heli_tp.cts", "heli_test.anim_pc"] {
            if let Some(b) = inst.read(m) {
                writeln!(s, "raw {m}: {} bytes", b.len()).unwrap();
                std::fs::write(out.join(m), &b).unwrap();
            }
        }
        // heli47 phase 3: audio bank heads (SR2 PC XACT) + engine foley + rotor effects
        for m in ["HELI_STANDARD01.xsb", "HELI_STANDARD01.engine_foley", "HELI_POLICE01.engine_foley", "heli_standard_01_m_rotor.effect_pc", "heli_standard_01_m_rotor.g_effect_pc", "heli_rotor_main.effect_pc", "heli_4dr_police01_m_rotor.effect_pc", "heli_4dr_police02_t_rotor.effect_pc", "heli_4dr_police02_t_rotor.peg_pc", "heli_spotlight.effect_pc", "heli_spotlight.g_effect_pc", "heli_spotlight_dth.effect_pc", "heli_spotlight.peg_pc", "effects.xtbl"] {
            if let Some(b) = inst.read(m) {
                writeln!(s, "raw {m}: {} bytes", b.len()).unwrap();
                std::fs::write(out.join(m), &b).unwrap();
            }
        }
        if let Some(b) = inst.read("HELI_STANDARD01.xwb") {
            writeln!(s, "raw HELI_STANDARD01.xwb: {} bytes (head 8 KB kept)", b.len()).unwrap();
            std::fs::write(out.join("HELI_STANDARD01.xwb.head"), &b[..b.len().min(8192)]).unwrap();
        }
        writeln!(s, "helis: {n_heli}").unwrap();
        std::fs::write(out.join("heli_dump.txt"), &s).unwrap();
        eprintln!("heli47 dump: {n_heli} helis, {} bytes", s.len());
        assert!(n_heli >= 7, "expected 7 retail helis, got {n_heli}");
    }

    /// heli48: raw retail placement tables for helipads / heli landing spots -> _engine_scratch/s48/sr2/heli48/
    /// (run: test -p sr-vehicle --lib heli48_dump -- --ignored).
    #[test]
    #[ignore]
    fn heli48_dump() {
        use sr_formats::sr2_tables::Sr2Install;
        let Some(inst) = Sr2Install::find_default() else { eprintln!("heli48: no SR2 install"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s48/sr2/heli48");
        std::fs::create_dir_all(&out).unwrap();
        let mut n = 0;
        for m in ["garage_sr2_city.cts", "cribs_sr2_city.cts", "sr2_city.cts", "mission_start_sr2_city.cts", "activity_start_sr2_city.cts", "shops_sr2_city.cts", "heli_spotlight.g_effect_pc"] {
            if let Some(b) = inst.read(m) {
                eprintln!("heli48 raw {m}: {} bytes", b.len());
                std::fs::write(out.join(m), &b).unwrap();
                n += 1;
            } else {
                eprintln!("heli48 raw {m}: MISSING");
            }
        }
        assert!(n >= 1);
    }

    /// heli49: retail rotor wash effects -> _engine_scratch/s49/sr2/heli49/ (run: test -p sr-vehicle --lib heli49_dump -- --ignored).
    #[test]
    #[ignore]
    fn heli49_dump() {
        use sr_formats::sr2_tables::Sr2Install;
        let Some(inst) = Sr2Install::find_default() else { eprintln!("heli49: no SR2 install"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s49/sr2/heli49");
        std::fs::create_dir_all(&out).unwrap();
        let mut n = 0;
        for m in ["heli_rotor_wash.effect_pc", "heli_rotor_wash.g_effect_pc", "heli_rotor_wash.peg_pc", "heli_rotor_wash.g_peg_pc", "heli_rotor_wash_wtr.effect_pc", "heli_rotor_wash_wtr.g_effect_pc", "heli_rotor_wash_wtr.peg_pc", "heli_rotor_wash_wtr.g_peg_pc", "dust_lg.effect_pc", "car_jump_dust.effect_pc"] {
            if let Some(b) = inst.read(m) {
                eprintln!("heli49 raw {m}: {} bytes", b.len());
                std::fs::write(out.join(m), &b).unwrap();
                n += 1;
            } else {
                eprintln!("heli49 raw {m}: MISSING");
            }
        }
        assert!(n >= 1);
    }

    /// heli50: retail rotor blur / spotlight / water splash effects -> _engine_scratch/s50/sr2/heli50/
    /// (run: test -p sr-vehicle --lib heli50_dump -- --ignored).
    #[test]
    #[ignore]
    fn heli50_dump() {
        use sr_formats::sr2_tables::Sr2Install;
        let Some(inst) = Sr2Install::find_default() else { eprintln!("heli50: no SR2 install"); return };
        let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s50/sr2/heli50");
        std::fs::create_dir_all(&out).unwrap();
        let mut n = 0;
        for m in ["heli_rotor_main.effect_pc", "heli_rotor_tail.effect_pc", "heli_standard_01_m_rotor.effect_pc", "heli_standard_01_t_rotor.effect_pc", "heli_4dr_police01_m_rotor.effect_pc",
                  "heli_spotlight.effect_pc", "heli_spotlight.g_effect_pc", "wtr_splash_sm.effect_pc", "wtr_splash_lg.effect_pc", "wtr_splash_direction.effect_pc", "wtr_splash01.effect_pc",
                  "mission_heli_land.effect_pc", "heli_exhaust.effect_pc", "effects.xtbl"] {
            if let Some(b) = inst.read(m) {
                eprintln!("heli50 raw {m}: {} bytes", b.len());
                std::fs::write(out.join(m), &b).unwrap();
                n += 1;
            } else {
                eprintln!("heli50 raw {m}: MISSING");
            }
        }
        assert!(n >= 1);
    }

    /// heli48: a wall at x = 10 (normal -x) on flat ground y = 0.
    struct WallGround;
    impl crate::sim::Ground for WallGround {
        fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<crate::sim::RayHit> {
            let mut best: Option<crate::sim::RayHit> = None;
            if d.y < -1e-6 {
                let t = -o.y / d.y;
                if t >= 0.0 && t <= max { best = Some(crate::sim::RayHit { distance: t, normal: Vec3::Y }); }
            }
            if d.x > 1e-6 {
                let t = (10.0 - o.x) / d.x;
                if t >= 0.0 && t <= max && best.as_ref().is_none_or(|b| t < b.distance) { best = Some(crate::sim::RayHit { distance: t, normal: Vec3::NEG_X }); }
            }
            best
        }
    }

    #[test]
    fn heli48_wall_stops_and_reports_impact() {
        let mut s = HeliSim::new(HeliParams::default(), Vec3::new(0.0, 20.0, 0.0), 0.0);
        s.grounded = false;
        s.rotor = 1.0;
        s.vel = Vec3::new(25.0, 0.0, 0.0);
        let c = HeliControls { engine: true, ..Default::default() };
        for _ in 0..120 { s.step(c, 1.0 / 60.0, &WallGround, 0.0); }
        assert!(s.pos.x < 10.0 - 2.0, "went through the wall: {:?}", s.pos);
        assert!(s.take_impact() > 5.0);
        assert_eq!(s.take_impact(), 0.0);
    }

    #[test]
    fn heli48_landed_on_slope_tilts() {
        struct Slope;
        impl crate::sim::Ground for Slope {
            fn raycast(&self, o: Vec3, d: Vec3, max: f32) -> Option<crate::sim::RayHit> {
                if d.y >= -1e-6 { return None; }
                let gy = -0.2 * o.z; // ground falls towards +z (heli forward at yaw 0)
                let t = (o.y - gy) / -d.y;
                (t >= 0.0 && t <= max).then_some(crate::sim::RayHit { distance: t, normal: Vec3::Y })
            }
        }
        let mut s = HeliSim::new(HeliParams::default(), Vec3::new(0.0, 0.5, 0.0), 0.0);
        for _ in 0..240 { s.step(HeliControls::default(), 1.0 / 60.0, &Slope, 0.0); }
        assert!(s.grounded);
        assert!(s.pitch > 0.1 && s.pitch < 0.3, "nose should point down the slope: pitch {}", s.pitch);
        assert!(s.roll.abs() < 0.02);
    }
}
