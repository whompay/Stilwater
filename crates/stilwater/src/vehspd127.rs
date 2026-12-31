// SPDX-License-Identifier: Apache-2.0
//! drive127 (#122) QA only: STILWATER_VEHSPD127_QA="<car name> x,y,z x,z x,z ..." - the move-script `car` command
//! spawns that car at x,y,z heading to the first waypoint and gets in; while driving, the steering follows the
//! waypoints (analog pad path, retail wheel rates) and a line 'drive127 qa' is logged every 0.25 s
//! (t, km/h, gear, rpm, position, grade) plus the 60 / 100 km/h times. Throttle = the script's W key.
//! Bikes: STILWATER_BIKE42_AUTO=vehspd127 + STILWATER_VEHSPD127_QA="<bike name> x,y,z x,z ..." (bike.rs).
//! No effect without the env.
use glam::Vec3;

pub struct Qa127 {
    pub name: String,
    pub start: Vec3,
    pub pts: Vec<(f32, f32)>,
    pub wp: usize,
    pub t: f32,
    pub log_t: f32,
    pub t60: Option<f32>,
    pub t100: Option<f32>,
    pub last_y: Option<(f32, f32)>,
}

pub fn parse() -> Option<Qa127> {
    let v = std::env::var("STILWATER_VEHSPD127_QA").ok()?;
    let mut it = v.split_whitespace();
    let name = it.next()?.to_string();
    let p: Vec<f32> = it.next()?.split(',').filter_map(|s| s.trim().parse().ok()).collect();
    if p.len() < 3 { return None; }
    let pts: Vec<(f32, f32)> = it.filter_map(|w| { let q: Vec<f32> = w.split(',').filter_map(|s| s.trim().parse().ok()).collect(); (q.len() >= 2).then(|| (q[0], q[1])) }).collect();
    if pts.is_empty() { return None; }
    Some(Qa127 { name, start: Vec3::new(p[0], p[1], p[2]), pts, wp: 0, t: 0.0, log_t: 0.0, t60: None, t100: None, last_y: None })
}

pub fn qa_name() -> Option<String> {
    static N: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    N.get_or_init(|| parse().map(|q| q.name)).clone()
}

impl Qa127 {
    /// Heading (atan2(x, z)) from the spawn point to the first waypoint.
    pub fn yaw0(&self) -> f32 {
        let (x, z) = self.pts[0];
        (x - self.start.x).atan2(z - self.start.z)
    }
    /// Steering (+ = toward +heading angle, the sim's positive steer) to follow the waypoints; None past the last one.
    pub fn steer(&mut self, pos: Vec3, heading: f32) -> Option<f32> {
        while self.wp < self.pts.len() {
            let (x, z) = self.pts[self.wp];
            let d = ((x - pos.x).powi(2) + (z - pos.z).powi(2)).sqrt();
            if d < 8.0 { self.wp += 1; } else { break; }
        }
        let (x, z) = *self.pts.get(self.wp)?;
        let want = (x - pos.x).atan2(z - pos.z);
        let e = (want - heading + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
        Some((e * 2.5).clamp(-1.0, 1.0))
    }
    /// Per-frame log (speed m/s along the heading).
    pub fn tick(&mut self, dt: f32, what: &str, pos: Vec3, speed: f32, gear: usize, rpm: f32) {
        self.t += dt;
        let kmh = speed * 3.6;
        if self.t60.is_none() && kmh >= 60.0 { self.t60 = Some(self.t); log::info!("drive127 qa {what} {}: 0-60 km/h {:.2} s", self.name, self.t); }
        if self.t100.is_none() && kmh >= 100.0 { self.t100 = Some(self.t); log::info!("drive127 qa {what} {}: 0-100 km/h {:.2} s", self.name, self.t); }
        self.log_t += dt;
        if self.log_t >= 0.25 {
            self.log_t = 0.0;
            let grade = self.last_y.map_or(0.0, |(y0, d0)| { let d = (speed * 0.25).max(0.01); let _ = d0; (pos.y - y0) / d * 100.0 });
            self.last_y = Some((pos.y, 0.0));
            log::info!("drive127 qa {what} {}: t {:.2} {:.1} km/h gear {gear} rpm {rpm:.0} at ({:.1},{:.2},{:.1}) grade {grade:.1} % wp {}", self.name, self.t, kmh, pos.x, pos.y, pos.z, self.wp);
        }
    }
}
