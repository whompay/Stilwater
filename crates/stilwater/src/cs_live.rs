// SPDX-License-Identifier: Apache-2.0
//! scene21: `STILWATER_CS_LIVE=<every s>` live cutscene check in the NORMAL game loop (with `--cutscene <name>`).
//! The cutscene plays on its real-time clock (any fps, `--fps 30` too). Every `<every>` seconds of cutscene
//! time a screenshot `out/<tag>_<t*10>.png` (`STILWATER_CS_LIVE_TAG`, default cs21) and one log line: cutscene t,
//! shot, subtitle on screen, actor root positions. These are compared with offline seek shots
//! (`--cs-times`, same t) = actors on their marks independent of frame rate. `STILWATER_CS_LIVE_FROM=<t>` seeks
//! there first (long scenes in < 2 min runs). `STILWATER_CS_LIVE_SKIP=<t>` presses skip at cutscene t. After the
//! cutscene ends, 3 s of gameplay (hand-back) with shots at +0.5 / +2.5 s, then exit with fps stats.

use crate::cutscene::Cutscene;

#[derive(Default)]
pub struct CsLive {
    init: bool,
    on: bool,
    every: f32,
    tag: String,
    from: Option<f32>,
    skip_at: Option<f32>,
    seeked: bool,
    last_t: f32,
    after: Option<f32>,
    dts: Vec<f32>,
    shots_after: u32,
    subs_seen: Vec<String>,
}

pub fn running() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(running_raw146); } running_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn running_raw146() -> bool {
    std::env::var("STILWATER_CS_LIVE").is_ok()
}

impl CsLive {
    /// Per frame. Returns (run over, screenshot label, press skip).
    pub fn frame(&mut self, dt: f32, cs: Option<&mut Cutscene>) -> (bool, Option<String>, bool) {
        if !self.init {
            self.init = true;
            self.on = running();
            let env = |k: &str| std::env::var(k).ok().and_then(|v| v.trim().parse::<f32>().ok());
            self.every = env("STILWATER_CS_LIVE").unwrap_or(2.0).max(0.1);
            self.from = env("STILWATER_CS_LIVE_FROM");
            self.skip_at = env("STILWATER_CS_LIVE_SKIP");
            self.tag = std::env::var("STILWATER_CS_LIVE_TAG").unwrap_or_else(|_| "cs21".into());
            if self.on {
                std::thread::spawn(|| {
                    std::thread::sleep(std::time::Duration::from_secs(150));
                    log::error!("scene21 cslive: watchdog exit");
                    crate::exit147(4);
                });
            }
        }
        if !self.on {
            return (false, None, false);
        }
        let Some(c) = cs else { return (false, None, false) };
        if let Some(a) = &mut self.after {
            *a += dt;
            let t = *a;
            let mut label = None;
            if (t >= 0.5 && self.shots_after == 0) || (t >= 2.5 && self.shots_after == 1) {
                self.shots_after += 1;
                label = Some(format!("{}_after{}", self.tag, self.shots_after));
                log::info!("scene21 cslive: after-cutscene t {t:.2} shot {:?}", label);
            }
            if t >= 3.0 {
                let mut v = self.dts.clone();
                v.sort_by(|a, b| a.total_cmp(b));
                if !v.is_empty() {
                    let avg = v.iter().sum::<f32>() / v.len() as f32;
                    log::info!("scene21 cslive: FPS avg {:.1} p99 {:.1} ms worst {:.1} ms frames {} | subtitles seen {}", 1.0 / avg, v[(v.len() * 99 / 100).min(v.len() - 1)] * 1000.0, v[v.len() - 1] * 1000.0, v.len(), self.subs_seen.len());
                }
                log::info!("scene21 cslive: done");
                return (true, label, false);
            }
            return (false, label, false);
        }
        if c.loading() {
            return (false, None, false);
        }
        if c.finished() {
            log::info!("scene21 cslive: cutscene {} finished at t {:.2} -> hand-back", c.name, c.t);
            self.after = Some(0.0);
            return (false, None, false);
        }
        if !self.seeked {
            self.seeked = true;
            if let Some(f) = self.from {
                c.seek(f);
                log::info!("scene21 cslive: seek {f:.2}");
            }
            self.last_t = c.t;
            return (false, None, false);
        }
        if dt > 0.0 && c.t > 0.05 { self.dts.push(dt); }
        let cin = c.cinema();
        if let Some(s) = &cin.subtitle && self.subs_seen.last() != Some(s) {
            log::info!("scene21 cslive: t {:.2} subtitle {:?}", c.t, s);
            self.subs_seen.push(s.clone());
        }
        let skip = self.skip_at.is_some_and(|s| c.t >= s);
        if skip { self.skip_at = None; log::info!("scene21 cslive: skip pressed at t {:.2}", c.t); }
        let (a, b) = (self.last_t, c.t);
        self.last_t = b;
        let mut label = None;
        if (b / self.every).floor() > (a / self.every).floor() {
            let ts = (b / self.every).floor() * self.every;
            label = Some(format!("{}_{:04}", self.tag, (ts * 10.0).round() as i32));
            let actors: Vec<String> = c.actor_positions().iter().map(|(n, p)| format!("{n}({:.2},{:.2},{:.2})", p.x, p.y, p.z)).collect();
            log::info!("scene21 cslive: t {b:.3} cap {:?} dt {:.1} ms fade {:.2} sub {:?} actors [{}]", label, dt * 1000.0, cin.fade, cin.subtitle, actors.join(" "));
            if let Some((p, f, fov)) = c.camera() { log::info!("cine122 cslive cam: t {b:.3} cap {:?} pos {:.2} {:.2} {:.2} fwd {:.2} {:.2} {:.2} fov {fov:.1}", label, p.x, p.y, p.z, f.x, f.y, f.z); } // cine122: #90 find the USER's shot-01 camera
        }
        (false, label, skip)
    }
}
