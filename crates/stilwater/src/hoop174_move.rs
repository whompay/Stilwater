// SPDX-License-Identifier: Apache-2.0
//! move174 (USER s174 "make it sexy" = "the frickin ugly ass animations"): DEFENCE + OFF-BALL + REACTIONS bodies for the hoop mode
//! (child module of hoop171.rs, called from hoop173::layers()).
//!
//! What it does (switch STILWATER_MOVE174, default ON; =0 = the s173 'defense' loop exactly):
//!  - on-ball defence: a real low stance when still (no more in-place shuffle loop), lateral SLIDE steps whose clip time advances with
//!    the lateral distance the body really travels (feet planted, no ice skating), left / right slide clips by direction, closeout /
//!    recover runs hand over to the retail run legs with the stance arms on top. Stance depth is softened over the upright base
//!    (CMU stance is ~26 cm hip drop + 50 deg torso pitch = 'squatting' in game).
//!  - help defence: the same, shallower.  Off-ball offence: standing weight-shift idle (CMU 77_02) with a light athletic crouch, every
//!    body on its own clip time / mirror (no two statues in sync).  Ready / watch (ball loose or in the air, 1v1 non-guard): half stance.
//!  - reactions: rebound jump (CMU 124_11 two-foot jump), bump / stagger absorb (landing part of 124_11), high five (CMU 20_11).
//! Clips (hoop174_move_clips.bin, loaded by hoop173::bank() MULTIBIN): move_stance 102_28 3.82-4.28, move_slide 102_28 3.03-3.45
//! (+X = toward the R- bones), move_slide2 102_28 4.62-5.04 (-X), move_close 102_22 1.15-1.75, move_idle 77_02 1.0-7.0,
//! move_jump2 124_11 3.62-5.0, move_hi5 20_11 0.55-1.65. Source: CMU Graphics Lab Motion Capture Database (mocap.cs.cmu.edu,
//! NSF EIA-0196217), cgspeed BVH ("no restrictions"), mirror github.com/sfd158/cmu-mocap; retarget = hoop173 pipeline
//! (_engine_scratch/s174/move174/tools/build_move.py). GUESSED: every weight, speed band and blend rate below.
//!
//! API for team174 (3v3): fill BodyIn.mv = MvIn { id, on: true, feet, facing, role, stumble, celebrate, rebound } per body:
//!   role 0 = not mine (holder / shooter: my layers fade out), 1 = on-ball defender, 2 = help defender, 3 = offence off the ball,
//!   4 = ready / watch the shot (half stance), 5 = dead ball rest (idle with life), 6 = box out (deep stance).
//!   stumble / celebrate / rebound = seconds left of that reaction (0 = none). 1v1 bodies: note(id, feet, facing) before the pose.
use super::*;
use super::hoop173::{BodyIn, Layer};

pub(in crate::app) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_MOVE174").map_or(true, |v| v.trim() != "0")) && super::hoop173::has_clip("move_stance")
}

/// lateral sign: +1 = the clip's +X travel is the body's right_of(facing) (QA override STILWATER_MOVE174_SIGN=-1)
fn sign() -> f32 {
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("STILWATER_MOVE174_SIGN").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(1.0).signum())
}

/// Per-body input (see the module doc).
#[derive(Default, Clone, Copy, Debug)]
pub(super) struct MvIn {
    pub(super) id: u8,
    pub(super) on: bool,
    pub(super) feet: Vec3,
    pub(super) facing: f32,
    pub(super) role: u8,
    pub(super) stumble: f32,
    pub(super) celebrate: f32,
    pub(super) rebound: f32,
}

fn clip_dur(name: &str) -> f32 {
    super::hoop173::bank().and_then(|b| b.get(name)).map_or(0.4, |c| c.dur())
}

const N: usize = 16;
const W: usize = 7; // weights: idle, stance, slide R, slide L, stance upper (running), close, hi5
#[derive(Default, Clone, Copy)]
struct St {
    last: Option<Vec3>,
    vel: Vec3,
    t: f32,
    slide_t: f32,
    ws: [f32; W],
    note: Option<(Vec3, f32)>,
    react: f32,
    react_kind: u8,
    reb: f32,
    hi5: f32,
    seen: bool,
}
thread_local! { static ST: std::cell::RefCell<[St; N]> = std::cell::RefCell::new([St::default(); N]); }

/// 1v1 bodies: where the body is this frame (player id 10, CPU id 11)
pub(super) fn note(id: u8, feet: Vec3, facing: f32) {
    ST.with(|s| s.borrow_mut()[(id as usize).min(N - 1)].note = Some((feet, facing)));
}

/// Clip layers for a body that is not dribbling (appended after the hoop173 base layers; the act / spin layers come after them).
/// `moving` = hoop173's smoothed speed weight, `dt` = this body's frame time.
pub(super) fn layers(i: &BodyIn, dt: f32, out: &mut Vec<Layer>) {
    let id = (i.mv.id as usize).min(N - 1);
    ST.with(|s| {
        let mut all = s.borrow_mut();
        let st = &mut all[id];
        let (feet, facing) = if i.mv.on { (Some(i.mv.feet), i.mv.facing) } else { st.note.map_or((None, 0.0), |(f, y)| (Some(f), y)) };
        // velocity from the feet (smoothed; teleports / QA places ignored)
        if let (Some(f), Some(l)) = (feet, st.last)
            && dt > 1e-4
        {
            let raw = flat(f - l) / dt;
            let raw = if raw.length() > 11.0 { Vec3::ZERO } else { raw };
            st.vel += (raw - st.vel) * (1.0 - (-12.0 * dt).exp());
        }
        st.last = feet;
        st.t += dt;
        let first = !st.seen;
        st.seen = true;
        let sp = st.vel.length();
        let lat = st.vel.dot(right_of(facing)) * sign();
        let lat_share = lat.abs() / sp.max(0.05);
        // role: explicit (team174) or derived (1v1)
        let busy = i.dribble.is_some() || i.spin.is_some();
        let role = if busy {
            0
        } else if i.mv.role != 0 {
            i.mv.role
        } else if i.guard {
            1
        } else if i.act.is_none() {
            4
        } else {
            0
        };
        let legs = super::hoop174_loco::legs175_on(); // move175: feet are placed by steps -> the stance stays on while sliding
        let still = if legs { if super::hoop174_loco::stepping(i.mv.id) { 1.0 } else { 0.0 } } else { 1.0 - smooth((sp - 0.3) / 0.7) };
        let mut tg = [0.0f32; W];
        match role {
            1 | 2 | 6 => {
                let depth = match role {
                    1 => if legs { 0.50 } else { 0.62 }, // move176: legs175 bends the knees on top of this
                    2 => if legs { 0.34 } else { 0.45 },
                    _ if legs => 0.62,
                    _ => 0.8,
                };
                // sliding = lateral motion under ~4 m/s; anything faster / straight = run legs (base) + stance arms
                let slide = if legs { 0.0 } else { 1.0 } * smooth((lat.abs() - 0.2) / 0.5) * smooth((lat_share - 0.45) / 0.25) * (1.0 - smooth((sp - 4.0) / 0.8));
                let run = (1.0 - still) * (1.0 - slide);
                tg[1] = depth * (1.0 - slide) * (1.0 - run);
                let sw = 0.8 * slide;
                if lat >= 0.0 {
                    tg[2] = sw;
                } else {
                    tg[3] = sw;
                }
                tg[4] = 0.55 * run * if legs { 1.0 - 0.8 * smooth((sp - 3.6) / 1.4) } else { 1.0 }; // move176: a flat-out sprint is a run, not a crouch
            }
            3 => {
                tg[0] = still;
                tg[1] = 0.16 * still;
            }
            4 => {
                tg[0] = 0.8 * still;
                tg[1] = 0.33 * still;
            }
            5 => {
                tg[0] = still;
            }
            _ => {}
        }
        // slide phase follows the distance really travelled (clip speeds from the bin events, m/s)
        let v_clip = |name: &str| super::hoop173::bank().and_then(|b| b.get(name)).and_then(|c| c.events.first().copied()).map_or(2.4, |v| v.abs().max(0.5));
        let (vr, vl) = (v_clip("move_slide"), v_clip("move_slide2"));
        let vc = if lat >= 0.0 { vr } else { vl };
        st.slide_t += lat.abs() / vc * dt;
        // reactions
        if i.mv.stumble > 0.0 && st.react <= 0.0 {
            st.react = 0.55;
            st.react_kind = 1;
        }
        st.react = (st.react - dt).max(0.0);
        if i.mv.rebound > 0.0 && st.reb <= 0.0 {
            st.reb = 1.3;
        }
        st.reb = (st.reb - dt).max(0.0);
        if i.mv.celebrate > 0.0 && st.hi5 <= 0.0 && role != 0 {
            st.hi5 = 1.1;
        }
        st.hi5 = (st.hi5 - dt).max(0.0);
        tg[6] = if st.hi5 > 0.0 { 1.0 } else { 0.0 };
        let rates = [6.0f32, 7.0, 9.0, 9.0, 6.0, 8.0, 8.0];
        for k in 0..W {
            if first {
                st.ws[k] = tg[k];
            } else {
                st.ws[k] += (tg[k] - st.ws[k]) * (1.0 - (-rates[k] * dt).exp());
            }
            if st.ws[k] < 0.003 {
                st.ws[k] = 0.0;
            }
        }
        let odd = id % 2 == 1;
        let w = st.ws;
        if w[0] > 0.0 {
            // own clip time + mirror per body: two homies never sway in sync
            out.push(Layer { clip: "move_idle", t: st.t + id as f32 * 1.37, mirror: odd, upper: false, w: w[0] });
        }
        if w[1] > 0.0 {
            out.push(Layer { clip: "move_stance", t: st.t * 0.5 + id as f32 * 0.11, mirror: odd, upper: false, w: w[1] });
        }
        if w[2] > 0.0 {
            out.push(Layer { clip: "move_slide", t: st.slide_t * clip_dur("move_slide"), mirror: false, upper: false, w: w[2] });
        }
        if w[3] > 0.0 {
            out.push(Layer { clip: "move_slide2", t: st.slide_t * clip_dur("move_slide2"), mirror: false, upper: false, w: w[3] });
        }
        if w[4] > 0.0 {
            out.push(Layer { clip: "move_stance", t: st.t * 0.5, mirror: odd, upper: true, w: w[4] });
        }
        if st.hi5 > 0.0 || w[6] > 0.0 {
            out.push(Layer { clip: "move_hi5", t: 1.1 - st.hi5, mirror: odd, upper: true, w: w[6] * 0.9 });
        }
        if legs && i.mv.rebound > 0.0 {
            // move175: rebound jump driven by the game (rebound = seconds since the jump started): clip takeoff 0.35 / land 0.9
            let k = i.mv.rebound;
            let wr = smooth(k / 0.09) * (1.0 - smooth((k - 0.86) / 0.24));
            out.push(Layer { clip: "move_jump2", t: k + 0.17, mirror: odd, upper: false, w: wr });
        } else if st.reb > 0.0 && i.act.is_none() {
            let k = 1.3 - st.reb;
            let wr = smooth(k / 0.1) * (1.0 - smooth((k - 1.1) / 0.2));
            out.push(Layer { clip: "move_jump2", t: k, mirror: odd, upper: false, w: wr });
        }
        if st.react > 0.0 {
            // bump: the landing absorb of the two-foot jump (knees give, arms out), 0.55 s
            let k = 0.55 - st.react;
            let wr = 0.75 * smooth(k / 0.06) * (1.0 - smooth((k - 0.35) / 0.2));
            out.push(Layer { clip: "move_jump2", t: 0.88 + k * 0.8, mirror: odd, upper: false, w: wr });
        }
    });
}
