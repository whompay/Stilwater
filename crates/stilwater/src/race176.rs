// SPDX-License-Identifier: Apache-2.0
//! act176 (#254): SR1 Racing - tables, route and racer maths. The running part is race176_app.rs.
//! VERIFIED (retail <id>.xtbl + the #Racing section of <id>.cts): races, opponents, cars, skills, cash, respect, start / finish
//! line, checkpoints (+Invisible = only for the drivers), widths, barrels, laps, pole positions, IncludeRace order (mission50).
//! GUESSED: what a skill is worth in speed, rows behind the two pole positions, the AI driving itself.
use crate::activity145::Place;
use glam::Vec3;

/// STILWATER_RACE176: Racing on / off (default ON, =0 off).
pub fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::activity145::on() && std::env::var("STILWATER_RACE176").map_or(true, |v| v.trim() != "0"))
}
/// The barrels of the gates that are up now (retail item race_barrel = racechekb.smesh), drawn by combat.rs.
static BARRELS: std::sync::Mutex<Vec<Vec3>> = std::sync::Mutex::new(Vec::new());
pub fn barrels() -> Vec<Vec3> { BARRELS.lock().unwrap_or_else(|e| e.into_inner()).clone() }
/// Mesh bounds -> the lift that puts the barrel's bottom on the ground.
static LIFT: std::sync::Mutex<Vec3> = std::sync::Mutex::new(Vec3::ZERO);
pub fn set_barrel_size(min: Vec3, max: Vec3) { log::info!("race176: barrel mesh {min:.2?} .. {max:.2?}"); *LIFT.lock().unwrap_or_else(|e| e.into_inner()) = Vec3::new(0.0, -min.y, 0.0); }
pub fn barrel_lift() -> Vec3 { *LIFT.lock().unwrap_or_else(|e| e.into_inner()) }
pub fn set_barrels(v: Vec<Vec3>) { *BARRELS.lock().unwrap_or_else(|e| e.into_inner()) = v; }
pub const IDS: [&str; 3] = ["lc_racing01", "vk_racing01", "wr_racing01"];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line { pub at: Place, pub half: f32, pub visible: bool, pub barrels: [Vec3; 2] }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Opponent { pub ty: String, pub name: String, pub car: String, pub skill: f32 }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Race { pub start: Line, pub laps: u32, pub poles: Vec<Place>, pub lines: Vec<Line>, pub foes: Vec<Opponent> }

fn quoted(l: &str) -> &str { l.split('"').nth(1).unwrap_or("") }
fn block<'a>(cts: &'a str, race: &str) -> Option<&'a str> {
    cts.split("$Race:").skip(1).find(|b| quoted(b).eq_ignore_ascii_case(race)).map(|b| b.split("$End Race").next().unwrap_or(b))
}

/// (name, half width, visible, left nav, right nav)
type Raw = (String, f32, bool, String, String);
/// One race block: start line, own checkpoints with the included races in file order, finish line, laps, poles.
fn parse_block(cts: &str, race: &str, depth: u32) -> Option<(Raw, Vec<Raw>, Raw, u32, Vec<String>)> {
    let b = block(cts, race)?;
    let new = |l: &str| -> Raw { (quoted(l).to_owned(), 5.0, true, String::new(), String::new()) };
    let (mut start, mut fin) = (None, None);
    let mut cps: Vec<Raw> = Vec::new();
    let mut poles = Vec::new();
    let mut laps = 1;
    let mut cur = 0; // 1 = start, 2 = finish, 3 = checkpoint
    for l in b.lines().map(str::trim) {
        if l.starts_with("$Laps:") { laps = l[6..].trim().parse().unwrap_or(1); }
        else if l.starts_with("$Startline:") { start = Some(new(l)); cur = 1; }
        else if l.starts_with("$Finishline:") { fin = Some(new(l)); cur = 2; }
        else if l.starts_with("$Checkpoint:") { cps.push(new(l)); cur = 3; }
        else if l.starts_with("$Pole Position:") { poles.push(quoted(l).to_owned()); }
        else if l.starts_with("$IncludeRace:") {
            cur = 0;
            if depth < 4 && let Some((_, c, f, ..)) = parse_block(cts, quoted(l), depth + 1) { cps.extend(c); cps.push(f); }
        } else {
            let r = match cur { 1 => start.as_mut(), 2 => fin.as_mut(), 3 => cps.last_mut(), _ => None };
            let Some(r) = r else { continue };
            if l.starts_with("$Maximum:") { if let Some(x) = l.split(['<', ' ']).filter_map(|t| t.parse::<f32>().ok()).next() { r.1 = x.abs().max(3.0); } }
            else if l.starts_with("+Invisible") { r.2 = false; }
            else if l.starts_with("$Left Nav:") { r.3 = quoted(l).to_owned(); }
            else if l.starts_with("$Right Nav:") { r.4 = quoted(l).to_owned(); }
        }
    }
    Some((start?, cps, fin?, laps, poles))
}

pub fn parse(cts: &str, race: &str, nav: &dyn Fn(&str) -> Option<Place>) -> Option<Race> {
    let (s, cps, f, laps, poles) = parse_block(cts, race, 0)?;
    let line = |r: &Raw, vis: bool| -> Option<Line> {
        let at = nav(&r.0)?;
        let b = |n: &str| nav(n).map_or(at.pos, |p| p.pos);
        Some(Line { at, half: r.1, visible: vis, barrels: [b(&r.3), b(&r.4)] })
    };
    let mut lines: Vec<Line> = cps.iter().filter_map(|c| line(c, c.2)).collect();
    lines.push(line(&f, true)?);
    Some(Race { start: line(&s, true)?, laps: laps.max(1), poles: poles.iter().filter_map(|p| nav(p)).collect(), lines, foes: Vec::new() })
}

pub fn yaw_dir(y: f32) -> Vec3 { Vec3::new(y.sin(), 0.0, y.cos()) }
fn flat(v: Vec3) -> Vec3 { Vec3::new(v.x, 0.0, v.z) }

impl Race {
    /// Every line of the race with its laps unrolled (the finish line closes each lap).
    pub fn unrolled(&self) -> Vec<Line> { (0..self.laps).flat_map(|_| self.lines.iter().copied()).collect() }
    /// Standing start of opponent `i`: the two retail pole positions, more cars in rows of two behind them (GUESSED 8 m).
    pub fn grid(&self, i: usize) -> Place {
        let side = i % 2;
        let p = self.poles.get(side).copied().unwrap_or(Place { pos: self.start.at.pos + Vec3::new(side as f32 * 4.0, 0.0, 0.0), yaw: self.start.at.yaw });
        Place { pos: p.pos - yaw_dir(p.yaw) * 8.0 * (i / 2) as f32, yaw: p.yaw }
    }
}

/// A route as a polyline with running length.
#[derive(Clone, Debug, Default)]
pub struct Path { pub pts: Vec<Vec3>, pub cum: Vec<f32> }
impl Path {
    pub fn push(&mut self, p: Vec3) {
        let d = self.pts.last().map_or(0.0, |q| flat(p - *q).length());
        if self.pts.is_empty() || d > 0.5 { self.cum.push(self.cum.last().copied().unwrap_or(0.0) + d); self.pts.push(p); }
    }
    pub fn len(&self) -> f32 { self.cum.last().copied().unwrap_or(0.0) }
    fn seg(&self, s: f32) -> usize { self.cum.partition_point(|c| *c <= s).clamp(1, self.pts.len().max(2) - 1) - 1 }
    pub fn at(&self, s: f32) -> Vec3 {
        if self.pts.len() < 2 { return self.pts.first().copied().unwrap_or(Vec3::ZERO); }
        let i = self.seg(s);
        let l = (self.cum[i + 1] - self.cum[i]).max(1e-3);
        self.pts[i].lerp(self.pts[i + 1], ((s - self.cum[i]) / l).clamp(0.0, 1.0))
    }
    pub fn dir(&self, s: f32) -> Vec3 {
        if self.pts.len() < 2 { return Vec3::Z; }
        let i = self.seg(s);
        flat(self.pts[i + 1] - self.pts[i]).normalize_or(Vec3::Z)
    }
    /// Nearest route position to `p` inside `lo..hi`: (s, distance).
    pub fn project(&self, p: Vec3, lo: f32, hi: f32) -> (f32, f32) {
        let mut best = (lo.max(0.0), f32::MAX);
        for i in 0..self.pts.len().saturating_sub(1) {
            if self.cum[i + 1] < lo || self.cum[i] > hi { continue; }
            let (a, b) = (flat(self.pts[i]), flat(self.pts[i + 1]));
            let l2 = (b - a).length_squared().max(1e-6);
            let t = ((flat(p) - a).dot(b - a) / l2).clamp(0.0, 1.0);
            let s = (self.cum[i] + (self.cum[i + 1] - self.cum[i]) * t).clamp(lo.max(0.0), hi.max(0.0));
            let d = flat(self.at(s) - p).length();
            if d < best.1 { best = (s, d); }
        }
        best
    }
}

/// play177: STILWATER_RACESPD177=1 = quicker rivals (skill = top speed + how late they brake + how fast they corner).
pub fn fast177() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_RACESPD177").is_ok_and(|v| v.trim() == "1"))
}
/// Top speed (m/s) of an opponent of retail Skill 1..8. GUESSED: 23 (83 km/h) .. 35 (126 km/h); play177: 27.5 (99 km/h) .. 38 (137 km/h).
pub fn top_speed(skill: f32) -> f32 { let k = skill.clamp(1.0, 8.0); if fast177() { 26.0 + 1.5 * k } else { 21.5 + 1.7 * k } }
/// play177: cornering grip and brakes (m/s2) of a retail Skill (GUESSED; the old values are 8.5 and 6).
pub fn grip177(skill: f32) -> (f32, f32) { let k = skill.clamp(1.0, 8.0); if fast177() { (11.5 + 0.7 * k, 7.0 + 0.3 * k) } else { GRIP } }
pub const GRIP: (f32, f32) = (8.5, 6.0);

/// The speed a car may have at `s` so that it can still brake for the corners ahead (`g` = grip, brakes).
pub fn corner_speed(path: &Path, s: f32, top: f32, g: (f32, f32)) -> f32 {
    let mut want = top;
    for k in 0..12 {
        let d = k as f32 * 9.0;
        let (a, b) = (path.dir(s + d - 9.0), path.dir(s + d + 9.0));
        let ang = a.dot(b).clamp(-1.0, 1.0).acos();
        if ang < 0.06 { continue; }
        let v = (g.0 * 20.0 / ang).sqrt().max(7.5);
        want = want.min((v * v + 2.0 * g.1 * d).sqrt());
    }
    want
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn race176_path_and_speed() {
        let mut p = Path::default();
        for q in [Vec3::ZERO, Vec3::new(0.0, 0.0, 100.0), Vec3::new(100.0, 0.0, 100.0)] { p.push(q); }
        assert!((p.len() - 200.0).abs() < 1e-3);
        assert_eq!(p.at(150.0), Vec3::new(50.0, 0.0, 100.0));
        let (s, d) = p.project(Vec3::new(3.0, 0.0, 40.0), 0.0, 200.0);
        assert!((s - 40.0).abs() < 1e-3 && (d - 3.0).abs() < 1e-3);
        assert!(corner_speed(&p, 95.0, 30.0, GRIP) < 15.0 && corner_speed(&p, 130.0, 30.0, GRIP) > 29.0);
        assert!(top_speed(8.0) > top_speed(1.0));
    }
    #[test]
    fn race176_include_order() {
        let cts = "$Race: \"a\"\n$Laps: 2\n$Startline: \"s\"\n$Maximum: <6 3 0.2>\n$Finishline: \"f\"\n$IncludeRace: \"b\"\n$Checkpoint: \"c1\"\n+Invisible\n$End Race\n$Race: \"b\"\n$Startline: \"bs\"\n$Finishline: \"bf\"\n$Checkpoint: \"b1\"\n$End Race\n";
        let nav = |n: &str| Some(Place { pos: Vec3::new(n.len() as f32, 0.0, n.bytes().map(f32::from).sum()), yaw: 0.0 });
        let r = parse(cts, "a", &nav).unwrap();
        let want: Vec<Vec3> = ["b1", "bf", "c1", "f"].iter().map(|n| nav(n).unwrap().pos).collect();
        assert_eq!(r.lines.iter().map(|l| l.at.pos).collect::<Vec<_>>(), want);
        assert_eq!((r.laps, r.start.half, r.lines[2].visible, r.unrolled().len()), (2, 6.0, false, 8));
    }
}
