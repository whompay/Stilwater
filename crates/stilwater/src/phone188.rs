// SPDX-License-Identifier: Apache-2.0
//! phone188 (STILWATER_PHONE188, default ON, =0 = old): the player's body during a phone call on foot, and who owns the
//! action button while the phone rings.
//!
//! Retail (VERIFIED, GML1.xtbl): gml1_bs_phone_ans = answer, gml1_bs_cell_sd / _walk / _run / _ch / _ch_walk = talking,
//! gml1_bs_phone_hang = hang up; the `cellphone` item (items_3d.xtbl) sits in the right hand, in the hang-up clip for
//! frames 0-25. ug_lib.lua audio_play_for_cellphone_force starts / stops it with cell_phone_animate_start_do / _stop_do.
//! GUESSED: the clips run on the upper body over the current walk; aiming, a punch or a car takes the phone away at once.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub(crate) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PHONE188").map_or(true, |v| v.trim() != "0"))
}

pub(crate) const ANSWER: &str = "gml1_bs_phone_ans";
pub(crate) const HANG: &str = "gml1_bs_phone_hang";
pub(crate) const CLIPS: [&str; 7] = [ANSWER, HANG, "gml1_bs_cell_sd", "gml1_bs_cell_walk", "gml1_bs_cell_run", "gml1_bs_cell_ch", "gml1_bs_cell_ch_walk"];
/// Combat::models key and mesh of the phone.
pub(crate) const PROP: (&str, &str) = ("item:cellphone", "cellphone.smesh_xbox2");
/// The phone leaves the hand at this frame of the hang-up clip (30 fps, VERIFIED).
const HANG_PROP_END: f32 = 25.0 / 30.0;

static RINGING: AtomicBool = AtomicBool::new(false);
static ANSWERED: AtomicBool = AtomicBool::new(false);
static STORY: AtomicBool = AtomicBool::new(false);
static SCRIPT: AtomicBool = AtomicBool::new(false);

/// The free-roam call rings and waits for the button.
pub(crate) fn set_ringing(v: bool) {
    if !RINGING.swap(v, Relaxed) || !v { ANSWERED.store(false, Relaxed); }
}
/// The action button was pressed: true = it answered the phone, so it must do nothing else (get out of the car, open a door).
pub(crate) fn try_answer() -> bool {
    if !on() || !RINGING.load(Relaxed) { return false; }
    ANSWERED.store(true, Relaxed);
    true
}
pub(crate) fn take_answer() -> bool { ANSWERED.swap(false, Relaxed) }
/// The player talks on the phone: a free-roam story call.
pub(crate) fn set_story(v: bool) { STORY.store(v, Relaxed); }
/// The player talks on the phone: cell_phone_animate_start_do / _stop_do of a mission script.
pub(crate) fn set_script(v: bool) { SCRIPT.store(v, Relaxed); }
pub(crate) fn talking() -> bool {
    on() && (STORY.load(Relaxed) || SCRIPT.load(Relaxed) || crate::mvoice119::call188())
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Step {
    #[default]
    Off,
    Answer,
    Talk,
    Hang,
}

/// What to lay over the upper body this frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Layer { pub clip: &'static str, pub t: f32, pub w: f32 }

#[derive(Default)]
pub(crate) struct Body {
    step: Step,
    w: f32,
    cur: Option<(&'static str, f32)>,
    prev: Option<(&'static str, f32)>,
    fade: f32,
}

pub(crate) fn talk_clip(speed: f32, crouched: bool) -> &'static str {
    match (crouched, speed) {
        (true, s) if s < 0.3 => "gml1_bs_cell_ch",
        (true, _) => "gml1_bs_cell_ch_walk",
        (_, s) if s < 0.3 => "gml1_bs_cell_sd",
        (_, s) if s < 2.6 => "gml1_bs_cell_walk",
        _ => "gml1_bs_cell_run",
    }
}

impl Body {
    /// `want` = on the phone, `free` = the hands are free (no aiming, fight, car), `clip` = the talking clip for this gait,
    /// `phase` = walk cycle 0..1 of the legs, `dur` = clip lengths. Returns the layers, bottom first.
    pub(crate) fn step(&mut self, dt: f32, want: bool, free: bool, clip: &'static str, phase: Option<f32>, dur: impl Fn(&str) -> Option<f32>) -> Vec<Layer> {
        if !free {
            self.w -= dt / 0.12;
            if self.w <= 0.0 { *self = Self::default(); return Vec::new(); }
        } else {
            self.step = match self.step {
                Step::Off if want => Step::Answer,
                Step::Answer | Step::Talk if !want => Step::Hang,
                Step::Hang if want => Step::Talk,
                s => s,
            };
            if self.step == Step::Off { return Vec::new(); }
            self.w = (self.w + dt / 0.2).min(1.0);
        }
        let mut name = match self.step { Step::Answer => ANSWER, Step::Hang => HANG, _ => clip };
        // one-shot clip over: on to the next step
        if let Some((c, t)) = self.cur && c == name && self.step != Step::Talk && t + dt >= dur(name).unwrap_or(0.0) {
            if self.step == Step::Hang {
                self.w -= dt / 0.2 * 2.0; // cancels this frame's fade in
                if self.w <= 0.0 { *self = Self::default(); return Vec::new(); }
            } else {
                self.step = Step::Talk;
                name = clip;
            }
        }
        if dur(name).is_none() { *self = Self::default(); return Vec::new(); }
        match &mut self.cur {
            Some((c, t)) if *c == name => *t += dt,
            _ => { self.prev = self.cur.take(); self.fade = if self.prev.is_some() { 0.0 } else { 1.0 }; self.cur = Some((name, 0.0)); }
        }
        self.fade = (self.fade + dt / 0.2).min(1.0);
        if self.fade >= 1.0 { self.prev = None; }
        let at = |c: &'static str, t: f32| {
            let d = dur(c).unwrap_or(1.0).max(1e-3);
            match (c == ANSWER || c == HANG, phase) { (true, _) => t.min(d), (_, Some(p)) => p.rem_euclid(1.0) * d, _ => t.rem_euclid(d) }
        };
        let ease = |x: f32| { let x = x.clamp(0.0, 1.0); x * x * (3.0 - 2.0 * x) };
        let mut out = Vec::new();
        if let Some((c, t)) = self.prev { out.push(Layer { clip: c, t: at(c, t), w: ease(self.w) }); }
        if let Some((c, t)) = self.cur { out.push(Layer { clip: c, t: at(c, t), w: ease(self.w) * if self.prev.is_some() { ease(self.fade) } else { 1.0 } }); }
        out
    }
    /// The phone is in the hand now.
    pub(crate) fn prop(&self) -> bool {
        match self.step { Step::Off => false, Step::Hang => self.cur.is_some_and(|c| c.1 < HANG_PROP_END), _ => self.w > 0.3 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dur(c: &str) -> Option<f32> { Some(match c { ANSWER => 1.0, HANG => 1.2, _ => 4.0 }) }
    #[test]
    fn phone188_answer_talk_hang() {
        let mut b = Body::default();
        assert!(b.step(0.05, false, true, "gml1_bs_cell_sd", None, dur).is_empty());
        let l = b.step(0.05, true, true, "gml1_bs_cell_sd", None, dur);
        assert_eq!(l.last().map(|l| l.clip), Some(ANSWER));
        for _ in 0..30 { b.step(0.05, true, true, "gml1_bs_cell_sd", None, dur); }
        let l = b.step(0.05, true, true, "gml1_bs_cell_walk", Some(0.5), dur);
        assert_eq!(l.last().map(|l| (l.clip, l.t)), Some(("gml1_bs_cell_walk", 2.0)));
        assert_eq!(l.len(), 2, "cross-fades from the stand clip");
        assert!(b.prop());
        assert_eq!(b.step(0.05, false, true, "gml1_bs_cell_sd", None, dur).last().map(|l| l.clip), Some(HANG));
        for _ in 0..40 { b.step(0.05, false, true, "gml1_bs_cell_sd", None, dur); }
        assert!(!b.prop() && b.step(0.05, false, true, "gml1_bs_cell_sd", None, dur).is_empty());
    }
    #[test]
    fn phone188_aiming_drops_the_phone() {
        let mut b = Body::default();
        for _ in 0..40 { b.step(0.05, true, true, "gml1_bs_cell_sd", None, dur); }
        for _ in 0..4 { b.step(0.05, true, false, "gml1_bs_cell_sd", None, dur); }
        assert!(!b.prop() && b.step(0.05, true, false, "gml1_bs_cell_sd", None, dur).is_empty());
    }
    #[test]
    fn phone188_button_only_while_ringing() {
        set_ringing(false);
        assert!(!try_answer());
        set_ringing(true);
        assert!(try_answer());
        set_ringing(true); // next frame: the press is still there
        assert!(take_answer() && !take_answer());
        set_ringing(false);
        assert!(!try_answer());
    }
}
