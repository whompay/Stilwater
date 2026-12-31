// SPDX-License-Identifier: Apache-2.0
//! move7: the retail SR1 gait selector, traced from the human locomotion
//! update `sub_8245FC08` (generated `saintsrow_recomp.107.cpp`, constants
//! decoded from the retail data image `saintsrow_loaded_image.bin`).
//!
//! What the retail function does each frame (VERIFIED by the asm trace):
//! * the stick magnitude squared `s = x*x + y*y` is smoothed (human +4432)
//!   with a rate (+4436) that accelerates by `STICK_SQ_ACCEL` = 24 /s^2
//!   (`[827ACE84]`, times the frame time `[827AA61C]` = 1/30) toward the raw
//!   value; the rate is zeroed when the smoothed value reaches the target.
//!   From rest to a full stick takes 0.289 s.
//! * gait: sprint (mode 3) while the sprint request is set; otherwise run
//!   (mode 2) when the smoothed `s` > `WALK_MAX_STICK_SQ` = 0.81
//!   (`[827ACE74]`, a stick of 0.9), else walk (mode 1).
//! * the gait only changes while the smoothed `s` is steady: when it moved
//!   more than `STEADY_DELTA` = 0.01 (`[827ACE70]`) since the previous frame
//!   (or is 0) the old mode is kept (not for sprint).
//! * no stick: mode 0 at once and the smoothing is reset; leaving SPRINT this
//!   way plays action 334 "run stop" (`bs_skid`). Walk/run just blend out.
//! * action 335 "run 180" (`bs_skid_trn`) plays only in SPRINT, when the
//!   stick direction turned so that dot(new dir, previous dir) <
//!   `RUN_180_DOT` = 0.5 (`[827ACE80]`, more than 60 degrees between two
//!   frames) and the 750 ms cooldown (+4448) has run out. The cooldown is
//!   restarted when run/sprint starts and after each run 180.
//! * stopping an action blends out over `ACTION_BLEND` = 0.2 s (`[8201ECBC]`).
//!
//! INFERRED (not traced end to end): the stop path flag passed in `r7` is
//! "no stick input"; the frame time is 1/30 (scaled here to any dt).

use glam::Vec3;

/// VERIFIED `[827ACE84]`: acceleration of the smoothed stick^2 (1/s^2).
pub const STICK_SQ_ACCEL: f32 = 24.0;
/// VERIFIED `[827ACE74]`: smoothed stick^2 at or below this walks.
pub const WALK_MAX_STICK_SQ: f32 = 0.81;
/// VERIFIED `[827ACE70]`: per-frame (30 Hz) change of the smoothed stick^2
/// above which the gait is held.
pub const STEADY_DELTA: f32 = 0.01;
/// VERIFIED `[827ACE80]`: run 180 when dot(dir, last dir) is below this.
pub const RUN_180_DOT: f32 = 0.5;
/// VERIFIED (`addi r11,r7,750` on human +4448): run-180 cooldown (s).
pub const RUN_180_COOLDOWN: f32 = 0.75;
/// VERIFIED `[8201ECBC]`: action stop blend (s).
pub const ACTION_BLEND: f32 = 0.2;
/// VERIFIED `sub_82469780` `[82089D20]`: in posture 1 (INFERRED: crouch, the
/// only posture whose moves are just 0/2) a stopped body does not start moving
/// while the heading point is more than this angle (rad) off its facing.
pub const CROUCH_START_MAX_ANGLE: f32 = 0.39;
/// VERIFIED `[82089D24]`: the same test's angle when called with r4 set.
pub const CROUCH_MOVING_MAX_ANGLE: f32 = 1.57;
/// VERIFIED `[827AA61C]`: the retail frame time the per-frame constants use.
pub const RETAIL_FRAME: f32 = 1.0 / 30.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Gait {
    #[default]
    Stand,
    Walk,
    Run,
    Sprint,
}

/// What happened this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GaitFrame {
    pub gait: Gait,
    /// The stick was released while sprinting: play the run stop.
    pub run_stop: bool,
    /// Sprint reversal: play the run 180.
    pub run_180: bool,
    /// Smoothed stick magnitude (sqrt of the smoothed square).
    pub smoothed: f32,
}

#[derive(Clone, Debug, Default)]
pub struct RetailGait {
    pub stick_sq: f32,
    stick_sq_rate: f32,
    prev_sq: f32,
    pub gait: Gait,
    cooldown: f32,
    last_dir: Option<Vec3>,
}

impl RetailGait {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `stick`: world-space stick (length = magnitude, may exceed 1 on a
    /// keyboard diagonal as in retail). `allow_180`: not crouched etc.
    pub fn update(&mut self, stick: Vec3, sprint: bool, dt: f32) -> GaitFrame {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.cooldown = (self.cooldown - dt).max(0.0);
        let flat = Vec3::new(stick.x, 0.0, stick.z);
        let raw = flat.length_squared();
        let mut out = GaitFrame::default();
        if !raw.is_finite() || raw <= 1e-6 {
            // Stop path: mode 0, run stop only out of sprint, smoothing reset.
            out.run_stop = self.gait == Gait::Sprint;
            self.gait = Gait::Stand;
            self.stick_sq = 0.0;
            self.stick_sq_rate = 0.0;
            self.prev_sq = 0.0;
            out.gait = Gait::Stand;
            return out;
        }
        // Smoothing (both directions accelerate at 24 /s^2).
        if raw > self.stick_sq {
            self.stick_sq_rate += STICK_SQ_ACCEL * dt;
            let n = self.stick_sq + self.stick_sq_rate * dt;
            if n > raw {
                self.stick_sq_rate = 0.0;
                self.stick_sq = raw;
            } else {
                self.stick_sq = n;
            }
        } else {
            self.stick_sq_rate -= STICK_SQ_ACCEL * dt;
            let n = self.stick_sq + self.stick_sq_rate * dt;
            if n < raw {
                self.stick_sq_rate = 0.0;
                self.stick_sq = raw;
            } else {
                self.stick_sq = n;
            }
        }
        let s = self.stick_sq;
        // Turn dot vs the previous input direction (kept across no-input frames).
        let dir = flat / raw.sqrt();
        let dot = self.last_dir.map_or(1.0, |l| l.dot(dir));
        self.last_dir = Some(dir);

        let old = self.gait;
        let wanted = if sprint {
            Gait::Sprint
        } else if s > WALK_MAX_STICK_SQ {
            Gait::Run
        } else {
            Gait::Walk
        };
        let steady_limit = STEADY_DELTA * (dt / RETAIL_FRAME).max(0.05);
        let mut new = wanted;
        if !sprint && old != Gait::Sprint && (s == 0.0 || (s - self.prev_sq).abs() > steady_limit) {
            new = old;
        }
        self.prev_sq = s;
        // Retail keeps mode 0 while the stick ramps; it never stands still
        // with a held stick, so a held stick at least walks (INFERRED: the
        // stand state's locomotion blend starts the walk).
        if new == Gait::Stand {
            new = Gait::Walk;
        }
        if matches!(new, Gait::Run | Gait::Sprint) && !matches!(old, Gait::Run | Gait::Sprint) {
            self.cooldown = RUN_180_COOLDOWN;
        }
        if old == Gait::Sprint && new == Gait::Sprint && dot < RUN_180_DOT && self.cooldown <= 0.0 {
            out.run_180 = true;
            self.cooldown = RUN_180_COOLDOWN;
        }
        self.gait = new;
        out.gait = new;
        out.smoothed = s.sqrt();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_for(g: &mut RetailGait, stick: Vec3, sprint: bool, secs: f32) -> GaitFrame {
        let mut f = GaitFrame::default();
        let n = (secs * 60.0).round() as usize;
        for _ in 0..n {
            f = g.update(stick, sprint, 1.0 / 60.0);
        }
        f
    }

    #[test]
    fn full_stick_ramp_then_run() {
        let mut g = RetailGait::default();
        let f = run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), false, 0.15);
        assert_eq!(f.gait, Gait::Walk);
        let f = run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), false, 0.3);
        assert_eq!(f.gait, Gait::Run);
        assert!((g.stick_sq - 1.0).abs() < 1e-6);
    }

    #[test]
    fn half_stick_walks() {
        let mut g = RetailGait::default();
        let f = run_for(&mut g, Vec3::new(0.5, 0.0, 0.0), false, 1.0);
        assert_eq!(f.gait, Gait::Walk);
    }

    #[test]
    fn run_stop_only_from_sprint() {
        let mut g = RetailGait::default();
        run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), false, 1.0);
        assert!(!g.update(Vec3::ZERO, false, 1.0 / 60.0).run_stop);
        run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), true, 1.0);
        assert!(g.update(Vec3::ZERO, false, 1.0 / 60.0).run_stop);
    }

    #[test]
    fn run_180_needs_sprint_and_cooldown() {
        let mut g = RetailGait::default();
        run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), true, 0.3);
        // within 750 ms of starting to sprint: no 180
        assert!(!g.update(Vec3::new(0.0, 0.0, 1.0), true, 1.0 / 60.0).run_180);
        run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), true, 1.0);
        assert!(g.update(Vec3::new(0.0, 0.0, 1.0), true, 1.0 / 60.0).run_180);
        // run (not sprint) never plays it
        let mut g = RetailGait::default();
        run_for(&mut g, Vec3::new(0.0, 0.0, -1.0), false, 2.0);
        assert!(!g.update(Vec3::new(0.0, 0.0, 1.0), false, 1.0 / 60.0).run_180);
    }
}
