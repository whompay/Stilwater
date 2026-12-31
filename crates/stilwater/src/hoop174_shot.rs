// SPDX-License-Identifier: Apache-2.0
//! shot175 (USER s174 / s175 #310 "the frickin ugly ass animations"): BALL SKILLS bodies for the basketball mode (child module of
//! hoop171.rs): jump shot (dip / rise / release / follow-through held to the landing), layup, dunk (one + two hand, hang on the rim),
//! pass with a wind-up (chest / bounce / overhead), catch (reach + absorb), triple threat hold, shot fake, palms on the ball.
//!
//! SOURCE (VERIFIED): CMU Graphics Lab Motion Capture Database, mocap.cs.cmu.edu (NSF EIA-0196217), BVH conversion by Bruce Hahne
//! (cgspeed, "no restrictions"), mirror github.com/sfd158/cmu-mocap. Clips (hoop174_shot_clips.bin, built by
//! _engine_scratch/s175/shot175/tools/build_shot.py with the hoop173 retarget onto the retail SR1 gml1 rig):
//!   sh_jump 124_05 jump shot (shooting arm held at the release until after the landing), sh_layup 124_06, sh_pass 15_12 chest pass,
//!   sh_pass_over 15_12 overhead pass, sh_catch 15_12 reversed push = reach + absorb, sh_fake + sh_triple 102_20.
//!   shot176: sh_legs 06_13 8.72-9.36 = dribble through the legs, right -> left (ball path baked: palm, floor between the feet, palm).
//! Each clip also carries a per-frame track (baked offline on the gml1 rig): right wrist, left wrist and the ball between the palms.
//! The ball during a move is where the mocap hands really are; after the pose the palms are put ON the ball surface (`finish`).
//! Events layout: [K, e1..eK, frames x 9 floats].
//! GUESSED: timing maps, dunk arms (no dunk in CMU: layup body + arm IK to the ball / rim + rim hang), bounce pass (chest clip + lower
//! push), wind-up times, fake odds. Switch STILWATER_SHOT175 default ON (LOOKED s176), =0 = the c174_1 ball handling.
//! shot176 (STILWATER_SHOT176, default ON, =0 off): through the legs (Q while slow), low dribble stance, knee drive on the layup, tuck + swing on the dunk, step-back legs + gather, wider guide hand (all GUESSED).
use super::hoop173::{Layer, bank};
use super::*;

/// shot175 bodies on (switch + the clips are in the bank).
pub(in crate::app) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let sw = std::env::var("STILWATER_SHOT175").map_or(true, |v| v.trim() != "0"); // shot176: LOOKED (18103 / 18104 frames) = default ON
        let ok = sw && hoop173::on173() && hoop173::blend174_on() && ["sh_jump", "sh_layup", "sh_pass", "sh_pass_over", "sh_catch", "sh_fake", "sh_triple", "sh_legs"].iter().all(|n| track(n).is_some());
        log::info!("shot175: {}", if ok { "ON (mocap shot / pass / catch bodies)" } else if sw { "OFF (clips missing)" } else { "OFF (STILWATER_SHOT175=0)" });
        ok
    })
}

/// shot176: leg work + step-back body.
pub(super) fn on176() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| on() && std::env::var("STILWATER_SHOT176").map_or(true, |v| v.trim() != "0")) // LOOKED (18300 / 18301 frames) = default ON
}

/// Single s176 parts off for old-vs-new: STILWATER_SHOT176_OFF=stance
pub(super) fn part176(name: &str) -> bool {
    static OFF: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    on176() && !OFF.get_or_init(|| std::env::var("STILWATER_SHOT176_OFF").unwrap_or_default().to_lowercase()).split(',').any(|w| w.trim() == name)
}

// ---------------------------------------------------------------- clip tracks
pub(super) struct Track {
    /// timing events of the clip (s from the clip start)
    pub(super) ev: Vec<f32>,
    fps: f32,
    /// per frame: right wrist, left wrist, ball centre (rig model space, root included, no game lift)
    fr: Vec<[Vec3; 3]>,
}
impl Track {
    fn dur(&self) -> f32 {
        (self.fr.len().max(1) - 1) as f32 / self.fps
    }
    fn at(&self, t: f32) -> [Vec3; 3] {
        let x = (t.clamp(0.0, self.dur()) * self.fps).max(0.0);
        let i = (x.floor() as usize).min(self.fr.len() - 1);
        let j = (i + 1).min(self.fr.len() - 1);
        let k = x - i as f32;
        [0, 1, 2].map(|n| self.fr[i][n].lerp(self.fr[j][n], k))
    }
    fn e(&self, i: usize) -> f32 {
        self.ev.get(i).copied().unwrap_or(0.0)
    }
}

pub(super) fn track(name: &str) -> Option<&'static Track> {
    static T: std::sync::OnceLock<Vec<(String, Track)>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let mut v = Vec::new();
        let Some(b) = bank() else { return v };
        for c in b.clips.iter().filter(|c| c.name.starts_with("sh_")) {
            let e = &c.events;
            let k = e.first().map_or(0, |k| *k as usize);
            if e.len() < 1 + k + 18 || (e.len() - 1 - k) % 9 != 0 {
                log::warn!("shot175: clip {} has no hand track", c.name);
                continue;
            }
            let nf = (e.len() - 1 - k) / 9;
            let fr = (0..nf)
                .map(|f| {
                    let o = 1 + k + f * 9;
                    [Vec3::new(e[o], e[o + 1], e[o + 2]), Vec3::new(e[o + 3], e[o + 4], e[o + 5]), Vec3::new(e[o + 6], e[o + 7], e[o + 8])]
                })
                .collect::<Vec<_>>();
            let fps = (nf - 1) as f32 / c.dur().max(1e-3);
            v.push((c.name.clone(), Track { ev: e[1..1 + k].to_vec(), fps, fr }));
        }
        log::info!("shot175: {} clip tracks ({})", v.len(), v.iter().map(|(n, t)| format!("{n} {:.2}s ev {:?}", t.dur(), t.ev)).collect::<Vec<_>>().join(", "));
        v
    })
    .iter()
    .find(|(n, _)| n == name)
    .map(|(_, t)| t)
}

/// Rig model-space point -> world for a body at `feet` (+ lift) facing `facing` (same as hoop172::hand_world's model * mirrorX).
pub(super) fn to_world(p: Vec3, feet: Vec3, facing: f32, lift: f32) -> Vec3 {
    Mat4::from_rotation_translation(Quat::from_rotation_y(facing + std::f32::consts::PI), feet + Vec3::Y * lift).transform_point3(Vec3::new(-p.x, p.y, p.z))
}

// ---------------------------------------------------------------- shots
/// Gather time of a jump shot (s): the retail standing-jump clip gives 0.23 s = no visible dip. GUESSED 0.36.
pub(super) fn jump_j0(j0: f32) -> f32 {
    if on() { 0.36 } else { j0 }
}
/// Facing of a move this frame: turns from where the body looked to the rim over the gather instead of snapping.
pub(super) fn act_face(a: &Act) -> f32 {
    if !on() || a.turn == 0.0 { a.facing } else { a.facing + a.turn * (1.0 - smooth(a.t / (a.j0 * 0.75).clamp(0.12, 0.3))) }
}
/// shortest signed turn from `to` back to `from`
pub(super) fn turn(from: f32, to: f32) -> f32 {
    let mut d = (from - to).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    d
}
const GATHER: f32 = 0.16;
/// First frame of a move: remember where the ball was (relative to the feet) so the hands bring it in instead of a jump cut.
pub(super) fn note_start(a: &mut Act, ball: Vec3, feet: Vec3) {
    if a.b0.is_none() {
        a.b0 = Some(ball - feet);
        if on() && a.kind == Kind::Dunk && move_on(Kind::Dunk) {
            a.lift = a.lift.max(1.12); // the hands have to get over the 3 m rim (GUESSED; 0.85 left them 0.4 m short)
        }
    }
}

/// Single moves off for old-vs-new: STILWATER_SHOT175_OFF=jump,layup,dunk
fn move_on(k: Kind) -> bool {
    static OFF: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let off = OFF.get_or_init(|| std::env::var("STILWATER_SHOT175_OFF").unwrap_or_default().to_lowercase());
    !off.split(',').any(|w| w.trim() == match k { Kind::Jump => "jump", Kind::Layup => "layup", Kind::Dunk => "dunk", Kind::Contest => "contest" })
}

/// Clip + clip time of a shot move (None = contest / not ours).
fn shot_clip(a: &Act) -> Option<(&'static str, f32)> {
    if !move_on(a.kind) {
        return None;
    }
    let (name, lead) = match a.kind {
        Kind::Jump => ("sh_jump", 1.35),
        Kind::Layup | Kind::Dunk => ("sh_layup", 1.2),
        Kind::Contest => return None,
    };
    let tr = track(name)?;
    // events: jump [dip, takeoff, release, land], layup [gather, takeoff, release, land]
    let (to, land) = (tr.e(1), tr.e(3));
    let j0 = a.j0.max(1e-3);
    let start = (to - j0 * lead).max(0.0);
    let t = if a.t < j0 {
        start + (to - start) * a.t / j0
    } else if a.t < j0 + a.air {
        to + (land - to) * (a.t - j0) / a.air.max(1e-3)
    } else {
        land + (a.t - j0 - a.air) * 0.9
    };
    Some((name, t))
}

/// two-hand or one-hand dunk (stable per dunk: from the take-off spot, GUESSED 50/50)
fn two_hand(a: &Act) -> bool {
    (a.from.x * 7.31 + a.from.z * 3.17).sin() > 0.0
}

/// The body layer of a shot (from hoop173::layers in place of the s173 'jump' / 'layup' layer). None = keep the old one.
pub(super) fn act_layer(a: &Act) -> Option<Layer> {
    if !on() {
        return None;
    }
    let (clip, t) = shot_clip(a)?;
    // every owner of an Act drops it at j0 + air + 0.4 .. 0.45: the layer is out before that
    let end = a.j0 + a.air + 0.40;
    let w = smooth(a.t / 0.12) * (1.0 - smooth((a.t - (end - 0.28)) / 0.28));
    Some(Layer { clip, t, mirror: false, upper: false, w: w.max(0.001) })
}

/// Where the dunk ball is (world): mocap layup gather, then up past the rim front, cocked, slammed through (release at 0.62 air).
fn dunk_ball(a: &Act, feet: Vec3, tr: &Track, t_clip: f32) -> Vec3 {
    let gather = to_world(tr.at(t_clip)[2], feet, act_face(a), body_lift(a));
    let r = rim(a.hoop);
    let f = fwd_of(a.facing);
    let up = Vec3::Y;
    let u = (a.t - a.j0) / a.air.max(1e-3);
    let cock = r - f * 0.42 + up * if two_hand(a) { 0.32 } else { 0.40 };
    let slam = r - f * 0.04 + up * 0.06;
    if u <= 0.0 {
        gather
    } else if u < 0.45 {
        gather.lerp(cock, smooth(u / 0.45))
    } else {
        cock.lerp(slam, smooth((u - 0.45) / 0.17))
    }
}

/// Ball position during a shot before the release (world), from the mocap hands. None = old scripted path.
pub(super) fn ball_at(a: &Act, feet: Vec3) -> Option<Vec3> {
    if !on() {
        return None;
    }
    let (clip, t) = shot_clip(a)?;
    let tr = track(clip)?;
    let b = if a.kind == Kind::Dunk { dunk_ball(a, feet, tr, t) } else { to_world(tr.at(t)[2], feet, act_face(a), body_lift(a)) };
    Some(match a.b0 {
        Some(o) => (feet + o).lerp(b, smooth(a.t / GATHER)),
        None => b,
    })
}

/// What the arms do this frame.
#[derive(Default, Clone, Debug)]
pub(super) struct Hands {
    /// real arm IK: (right arm, wrist target, elbow pole, weight)
    pub(super) targets: Vec<(bool, Vec3, Vec3, f32)>,
    /// baked wrists (world) + how much that hand holds the ball
    refs: Vec<(bool, Vec3, f32)>,
    /// 0 = the ball is drawn where the game says, 1 = it rides in the hands
    pub(super) hold: f32,
    /// hands that only turn their palm to the ball (dunk); the ball follows them when they fall short
    palm: Vec<(bool, f32)>,
    /// shot176: how much the old dribble arm is switched off without a held ball
    mute: f32,
    /// wrist snap of the shooting hand after the release (rad)
    flex: f32,
    /// shot176: extra leg bend on top of the clip: [right, left] x [thigh forward, knee] (rad)
    legs: [[f32; 2]; 2],
    /// hoop176: [hips down m, hips forward m, chest forward rad, left foot forward m, left foot up m] of a standing pass / catch
    step: [f32; 5],
}

/// shot176: legs of a layup / dunk in the air. Layup = right knee drives up, dunk = both knees tuck, then the legs swing on the rim.
fn air_legs(a: &Act) -> [[f32; 2]; 2] {
    if !on176() || !matches!(a.kind, Kind::Layup | Kind::Dunk) {
        return [[0.0; 2]; 2];
    }
    let u = (a.t - a.j0) / a.air.max(1e-3);
    if a.kind == Kind::Layup {
        let k = smooth((u + 0.14) / 0.30) * (1.0 - smooth((u - 0.50) / 0.38));
        return [[1.05 * k, 1.35 * k], [-0.10 * k, 0.12 * k]];
    }
    let k = smooth((u + 0.05) / 0.28) * (1.0 - smooth((u - 0.52) / 0.20));
    // hanging: the legs swing through under the rim and come back for the landing
    let s = smooth((u - 0.55) / 0.15) * (1.0 - smooth((u - 0.84) / 0.14));
    let sw = s * (0.55 - 0.5 * smooth((u - 0.68) / 0.16));
    [[0.95 * k + sw, 1.45 * k + 0.35 * s], [0.45 * k + sw * 0.8, 1.05 * k + 0.45 * s]]
}

impl Hands {
    /// Merge with the old arm targets: a shot replaces them, a held ball fades the dribble arm out.
    pub(super) fn mix(&self, act: bool, old: &mut Vec<(bool, Vec3, Vec3, f32)>, on_ball: &mut bool) {
        if act {
            *old = self.targets.clone();
            *on_ball = false;
            return;
        }
        for t in old.iter_mut() {
            t.3 *= 1.0 - self.hold.max(self.mute);
        }
        if self.hold.max(self.mute) > 0.6 {
            *on_ball = false;
        }
        old.extend(self.targets.iter().copied());
    }
}

/// Body travel of a layup / dunk, 0..1 (from the take-off spot to the rim).
pub(super) fn carry(a: &Act) -> f32 {
    smooth(a.t / (a.j0 + a.air * 0.55))
}

/// left (guide) hand share from the wrist distance: off the ball = 0
fn guide(rw: Vec3, lw: Vec3) -> f32 {
    1.0 - smooth(((rw - lw).length() - 0.44) / 0.16)
}

/// Arms of a shot. None = old targets.
pub(super) fn shot_hands(a: &Act, feet: Vec3) -> Option<Hands> {
    if !on() {
        return None;
    }
    let (clip, t) = shot_clip(a)?;
    let tr = track(clip)?;
    let mut h = Hands::default();
    let face = act_face(a);
    let f = fwd_of(face);
    let r = right_of(face);
    let up = Vec3::Y;
    let [rw, lw, _] = tr.at(t).map(|p| to_world(p, feet, face, body_lift(a)));
    let gather = smooth(a.t / GATHER);
    h.legs = air_legs(a);
    if a.kind == Kind::Dunk {
        let u = (a.t - a.j0) / a.air.max(1e-3);
        let two = two_hand(a);
        if !a.released {
            let b = dunk_ball(a, feet, tr, t);
            let k = smooth(u / 0.25); // arms take over from the layup gather after the take-off
            h.hold = gather * (1.0 - k);
            h.refs.push((true, rw, 1.0));
            h.refs.push((false, lw, guide(rw, lw)));
            if k > 0.0 {
                if two {
                    h.targets.push((true, b + r * 0.15 - f * 0.08 - up * 0.02, r * 0.7 - up * 0.2 - f * 0.2, k));
                    h.targets.push((false, b - r * 0.15 - f * 0.08 - up * 0.02, -r * 0.7 - up * 0.2 - f * 0.2, k));
                    h.palm.push((false, k));
                } else {
                    h.targets.push((true, b - f * 0.13 - up * 0.10 + r * 0.03, r * 0.7 - up * 0.3 - f * 0.2, k));
                }
                h.palm.push((true, k));
            }
            return Some(h);
        }
        // hang on the rim front, then let go before the landing
        let front = rim(a.hoop) - f * 0.25 + up * 0.03;
        let k = 1.0 - smooth((u - 0.82) / 0.16);
        if k > 0.0 {
            h.targets.push((true, front + r * if two { 0.17 } else { 0.05 }, r * 0.5 - f * 0.4, k));
            if two {
                h.targets.push((false, front - r * 0.17, -r * 0.5 - f * 0.4, k));
            }
        }
        return Some(h);
    }
    if !a.released {
        h.hold = gather;
        h.refs.push((true, rw, 1.0));
        h.refs.push((false, lw, guide(rw, lw)));
    }
    if a.released {
        // follow-through: the shooting arm is the clip (held), the wrist snaps over; the guide hand peels off to the side of the
        // head and stays bent instead of going straight up with the other one
        let dt = a.t - a.rel_t;
        let out = 1.0 - smooth((a.t - (a.j0 + a.air)) / 0.25);
        h.flex = 1.0 * smooth(dt / 0.14) * out;
        if a.kind == Kind::Jump {
            let (gy, gf, gs) = if on176() { (1.74 - 0.34 * smooth(dt / 0.40), 0.36, 0.30) } else { (1.62 - 0.18 * smooth(dt / 0.35), 0.30, 0.24) };
            let p = Vec3::new(feet.x, feet.y + body_lift(a) + gy, feet.z) + f * gf - r * gs;
            h.targets.push((false, p, -r * 0.6 - up * 0.7 - f * 0.1, 0.9 * smooth(dt / 0.16) * out));
        }
    }
    Some(h)
}

// ---------------------------------------------------------------- hands on the ball
const PALM_T: f32 = 0.018; // palm skin over the bone plane (GUESSED)

fn mirror_x() -> Mat4 {
    Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0))
}
fn under(rig: &sr_anim::Rig, k: usize, j: usize) -> bool {
    let mut i = Some(k);
    for _ in 0..64 {
        match i {
            Some(x) if x == j => return true,
            Some(x) => i = rig.bones.get(x).and_then(|b| b.parent),
            None => return false,
        }
    }
    false
}
/// palm centre + palm normal of a hand (rig model space). gml1 bind: fingers along (0.73, -0.68, 0), index on the +Z side, so the
/// palm looks along (-0.68, -0.73, 0) on the right hand (VERIFIED from the bone offsets), mirrored on the left.
fn palm(g: &Mat4, right: bool) -> (Vec3, Vec3) {
    let s = if right { 1.0 } else { -1.0 };
    let n = g.transform_vector3(Vec3::new(-0.68 * s, -0.73, 0.0)).normalize_or(Vec3::NEG_Y);
    (g.transform_point3(Vec3::new(0.058 * s, -0.054, 0.010)) + n * PALM_T, n)
}
/// Turn the hand about the wrist so the palm looks at `ball` (rig space), at most `max` rad.
fn palm_turn(rig: &sr_anim::Rig, g: &mut [Mat4], right: bool, ball: Vec3, w: f32, max: f32) {
    let Some(h) = rig.find(if right { "R-Hand" } else { "L-Hand" }) else { return };
    if h >= g.len() || w <= 0.001 {
        return;
    }
    let (c, n) = palm(&g[h], right);
    let q = Quat::from_rotation_arc(n, (ball - c).normalize_or(n));
    let (ax, an) = q.to_axis_angle();
    let an = if an > std::f32::consts::PI { an - std::f32::consts::TAU } else { an };
    let q = Quat::from_axis_angle(ax, an.clamp(-max, max) * w);
    let p = g[h].w_axis.truncate();
    let m = Mat4::from_translation(p) * Mat4::from_quat(q) * Mat4::from_translation(-p);
    for k in 0..g.len() {
        if under(rig, k, h) {
            g[k] = m * g[k];
        }
    }
}
/// Put one palm on the ball surface where it already is around the ball (`w`): palm turn + wrist IK with the elbow kept.
/// `side` 0..1 = pull the contact point to this hand's side of the ball (both palms would sit in the same place otherwise).
fn grip(rig: &sr_anim::Rig, g: &mut [Mat4], model: Mat4, right: bool, ball_w: Vec3, w: f32, side: f32) {
    let p = if right { "R-" } else { "L-" };
    let (Some(a), Some(b), Some(h)) = (rig.find(&format!("{p}UpperArmTwist1")), rig.find(&format!("{p}ForeTwist")), rig.find(&format!("{p}Hand"))) else { return };
    let to_w = model * mirror_x();
    let ball = to_w.inverse().transform_point3(ball_w);
    for _ in 0..3 {
        palm_turn(rig, g, right, ball, w, 0.9);
        let (pa, pb, ph) = (g[a].w_axis.truncate(), g[b].w_axis.truncate(), g[h].w_axis.truncate());
        let (c, _) = palm(&g[h], right);
        let sx = Vec3::new(if right { 1.0 } else { -1.0 }, -0.15, -0.25).normalize();
        let d = (c - ball).normalize_or(sx).lerp(sx, side).normalize_or(sx);
        let target = ph + (ball + d * BALL_R - c);
        let pole = to_w.transform_vector3(pb - pa.lerp(ph, 0.5));
        arm_ik(rig, g, model, right, to_w.transform_point3(target), pole, w);
    }
}

/// shot176: bend a leg on top of the pose (rig faces +Z: -X turns a hanging thigh forward, +X folds the shin back).
fn bend_legs(rig: &sr_anim::Rig, g: &mut [Mat4], legs: &[[f32; 2]; 2]) {
    for (side, [th, kn]) in ["R", "L"].iter().zip(legs) {
        for (bone, ang) in [("Thigh", -*th), ("Calf", *kn)] {
            if ang.abs() < 0.005 {
                continue;
            }
            let Some(i) = rig.find(&format!("{side}-{bone}")) else { return };
            let p = g[i].w_axis.truncate();
            let m = Mat4::from_translation(p) * Mat4::from_rotation_x(ang) * Mat4::from_translation(-p);
            for k in 0..g.len() {
                if under(rig, k, i) {
                    g[k] = m * g[k];
                }
            }
        }
    }
}

/// hoop176: hips down + forward over planted feet, the left foot steps out, the chest leans (rig faces +Z).
fn step_in(rig: &sr_anim::Rig, g: &mut [Mat4], s: &[f32; 5]) {
    if s[0].abs() + s[1].abs() + s[2].abs() < 0.004 || g.len() != rig.bones.len() {
        return;
    }
    let leg = |k: &str| Some([rig.find(&format!("{k}-Thigh"))?, rig.find(&format!("{k}-Calf"))?, rig.find(&format!("{k}-Foot"))?]);
    let (Some(l), Some(r), Some(sp)) = (leg("L"), leg("R"), rig.find("Spine")) else { return };
    let (fl, fr) = (g[l[2]].w_axis.truncate(), g[r[2]].w_axis.truncate());
    let m = Mat4::from_translation(Vec3::new(0.0, -s[0], s[1]));
    for b in g.iter_mut() {
        *b = m * *b;
    }
    let p = g[sp].w_axis.truncate();
    let m = Mat4::from_translation(p) * Mat4::from_rotation_x(s[2]) * Mat4::from_translation(-p);
    for k in 0..g.len() {
        if under(rig, k, sp) {
            g[k] = m * g[k];
        }
    }
    super::hoop174_loco::leg_ik(rig, g, l, fl + Vec3::new(0.0, s[4], s[3]), Vec3::Z);
    super::hoop174_loco::leg_ik(rig, g, r, fr, Vec3::Z);
}

/// After the pose (+ `targets` IK): the ball rides in the real hands and the palms sit on it. Returns where to draw the ball.
pub(super) fn finish(rig: &sr_anim::Rig, g: &mut [Mat4], model: Mat4, b: Vec3, h: &Hands) -> Option<Vec3> {
    let mut ball = b;
    bend_legs(rig, g, &h.legs); // shot176
    step_in(rig, g, &h.step); // hoop176
    if h.hold > 0.01 {
        let (mut s, mut n) = (Vec3::ZERO, 0.0);
        for (right, p, w) in &h.refs {
            if let Some(q) = hoop172::hand_world(rig, g, model, *right) {
                s += (q - *p) * *w;
                n += *w;
            }
        }
        if n > 0.01 {
            ball += (s / n).clamp_length_max(0.45) * h.hold;
        }
        // two hands close together (triple threat, waist holds): spread them to the sides of the ball
        let rb = (model * mirror_x()).inverse().transform_point3(ball);
        let dir = |right: bool| rig.find(if right { "R-Hand" } else { "L-Hand" }).map_or(Vec3::ZERO, |i| (palm(&g[i], right).0 - rb).normalize_or_zero());
        let two = h.refs.iter().map(|x| x.2).fold(1.0f32, f32::min);
        let side = if h.refs.len() > 1 { smooth((dir(true).dot(dir(false)) + 0.5) / 0.8) * 0.85 * two } else { 0.0 };
        for (right, _, w) in &h.refs {
            grip(rig, g, model, *right, ball, *w * h.hold, side);
        }
    }
    if let Some(k) = h.palm.iter().map(|p| p.1).reduce(f32::max) {
        let (mut s, mut n) = (Vec3::ZERO, 0.0);
        for (right, p, _, w) in &h.targets {
            if let Some(q) = hoop172::hand_world(rig, g, model, *right) {
                s += (q - *p) * *w;
                n += *w;
            }
        }
        if n > 0.01 {
            ball += (s / n).clamp_length_max(0.6) * k;
        }
    }
    let rb = (model * mirror_x()).inverse().transform_point3(ball);
    for (right, w) in &h.palm {
        palm_turn(rig, g, *right, rb, *w, 1.2);
    }
    if h.flex > 0.01
        && let Some(i) = rig.find("R-Hand")
    {
        // fingers over the front and down: about the body's side axis (rig faces +Z, so +X turns up -> forward)
        let p = g[i].w_axis.truncate();
        let m = Mat4::from_translation(p) * Mat4::from_rotation_x(h.flex) * Mat4::from_translation(-p);
        for k in 0..g.len() {
            if under(rig, k, i) {
                g[k] = m * g[k];
            }
        }
    }
    (h.hold > 0.01 || !h.palm.is_empty()).then_some(ball)
}

/// shot176: eyes. Turns neck + head to the world point `to` (rim for the ball handler, the ball for everybody else), at most ~70 deg off
/// the chest, eased per body `id` (every clip had its own fixed head: chins on the chest while dribbling). GUESSED limits / speed.
pub(super) fn eyes(rig: &sr_anim::Rig, g: &mut [Mat4], model: Mat4, id: usize, to: Vec3, w: f32, dt: f32) {
    thread_local! { static E: std::cell::RefCell<[(Vec3, f32); 16]> = const { std::cell::RefCell::new([(Vec3::ZERO, 0.0); 16]) }; }
    if !part176("eyes") {
        return;
    }
    let (Some(neck), Some(hd), Some(chest)) = (rig.find("Neck"), rig.find("Head"), rig.find("Spine2").or(rig.find("Spine1"))) else { return };
    if neck.max(hd).max(chest) >= g.len() {
        return;
    }
    let t = (model * mirror_x()).inverse().transform_point3(to) - g[hd].w_axis.truncate();
    // the bind pose has no rotations (gml1), so +Z of a bone = where it looks
    let mut c = g[chest].transform_vector3(Vec3::Z);
    c.y = 0.0;
    let c = c.normalize_or(Vec3::Z);
    let mut yaw = (t.x * c.z - t.z * c.x).atan2(t.x * c.x + t.z * c.z);
    let far = smooth((yaw.abs() - 1.9) / 0.7); // behind him: do not wring the neck, look ahead
    yaw = yaw.clamp(-1.2, 1.2) * (1.0 - far);
    let flat_d = (t.x * t.x + t.z * t.z).sqrt();
    let pitch = t.y.atan2(flat_d.max(0.3)).clamp(-0.45, 0.6);
    let (s, k) = yaw.sin_cos();
    let h = Vec3::new(c.x * k + c.z * s, 0.0, c.z * k - c.x * s);
    let want = h * pitch.cos() + Vec3::Y * pitch.sin();
    let (dir, w) = E.with(|e| {
        let mut e = e.borrow_mut();
        let e = &mut e[id.min(15)];
        let r = 1.0 - (-9.0 * dt.clamp(0.0, 0.1)).exp();
        e.0 = if e.0 == Vec3::ZERO { want } else { (e.0 + (want - e.0) * r).normalize_or(want) };
        e.1 += (w - e.1) * r;
        *e
    });
    if w < 0.01 {
        return;
    }
    for (b, share) in [(neck, 0.45), (hd, 1.0)] {
        let f = g[hd].transform_vector3(Vec3::Z).normalize_or(dir);
        let q = Quat::IDENTITY.slerp(Quat::from_rotation_arc(f, dir), share * w);
        let p = g[b].w_axis.truncate();
        let m = Mat4::from_translation(p) * Mat4::from_quat(q) * Mat4::from_translation(-p);
        for i in 0..g.len() {
            if under(rig, i, b) {
                g[i] = m * g[i];
            }
        }
    }
}

/// Dribble hand: palm down on the ball while it is near the hand (after the wrist IK).
pub(super) fn dribble_palm(rig: &sr_anim::Rig, g: &mut [Mat4], model: Mat4, right: bool, ball_w: Vec3, w: f32) {
    if !on() {
        return;
    }
    let Some(h) = rig.find(if right { "R-Hand" } else { "L-Hand" }) else { return };
    let rb = (model * mirror_x()).inverse().transform_point3(ball_w);
    let d = (palm(&g[h], right).0 - rb).length();
    palm_turn(rig, g, right, rb, w * (1.0 - 0.6 * smooth((d - 0.2) / 0.4)), 1.0);
}

// ---------------------------------------------------------------- pass / catch / fake / triple threat
/// Pass kinds: 0 chest, 1 bounce, 2 overhead.
pub(super) const PASS_CHEST: u8 = 0;
pub(super) const PASS_BOUNCE: u8 = 1;
pub(super) const PASS_OVER: u8 = 2;
/// Wind-up before the ball leaves the hands (s, GUESSED: a snap chest pass loads ~0.2 s, an overhead ~0.34 s).
pub(super) fn pass_windup(kind: u8) -> f32 {
    if kind == PASS_OVER { 0.34 } else { 0.22 }
}
/// Body time after the release until the pass body is gone.
const PASS_AFTER: f32 = 0.46;
/// The catch body (reach -> absorb to the chest) lasts this long after the ball arrives.
pub(super) const CATCH_DUR: f32 = 0.38;
/// hands go up this long before the ball arrives
pub(super) const REACH: f32 = 0.30;
/// Shot fake duration (rise + back down).
pub(super) const FAKE_DUR: f32 = 0.80;

/// QA: STILWATER_SHOT175_PASS=cycle|0|1|2 forces the pass kind
pub(super) fn qa_kind(kind: u8) -> u8 {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    match std::env::var("STILWATER_SHOT175_PASS").ok().as_deref().map(str::trim) {
        Some("cycle") => (N.fetch_add(1, Ordering::Relaxed) % 3) as u8,
        Some(k) => k.parse().unwrap_or(kind).min(2),
        None => kind,
    }
}

fn pass_clip(kind: u8) -> &'static str {
    if kind == PASS_OVER { "sh_pass_over" } else { "sh_pass" }
}
/// clip time for a pass at `t` = seconds relative to the release (negative = wind-up)
fn pass_t(kind: u8, t: f32) -> Option<(&'static Track, f32)> {
    let tr = track(pass_clip(kind))?;
    let (load, rel) = (tr.e(0), tr.e(1));
    Some((tr, if t < 0.0 { rel + (rel - load) * (t / pass_windup(kind)).max(-1.0) } else { rel + t }))
}
fn catch_ct(t: f32) -> f32 {
    track("sh_catch").map_or(0.0, |tr| tr.e(0) + (tr.e(1) - tr.e(0)) * smooth(t / CATCH_DUR))
}

/// Ball skill state of one body (player, CPU, every 3v3 body).
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Skill {
    /// (kind, seconds relative to the release: negative = wind-up)
    pub(super) pass: Option<(u8, f32)>,
    /// receiver of the pass in the wind-up; `launch` = the owner is throwing it this frame
    pub(super) to: usize,
    pub(super) launch: bool,
    /// seconds since the ball arrived, negative = hands up, waiting for it
    pub(super) catch_t: Option<f32>,
    from: Option<Vec3>,
    cw: f32,
    cct: f32,
    pub(super) fake_t: Option<f32>,
    /// holding the ball in triple threat (no dribble yet) + its smoothed weight
    pub(super) tt: bool,
    ttw: f32,
    clock: f32,
    /// shot176: seconds since the step-back started (body + gather), None = none
    sb: Option<f32>,
    /// shot176: through the legs: (seconds, side it started on)
    leg: Option<(f32, f32)>,
    leg_snd: f32,
    /// hoop176: smoothed ground speed (the step into a pass is for a standing man)
    spd: f32,
}
/// the crossover time of the owners (`cross` runs 0.42 s) covers this part of sh_legs
const LEG_CLIP: (f32, f32) = (0.04, 0.60);
const LEG_T: f32 = 0.42;
impl Skill {
    /// ball in hand, nothing started (check ball)
    pub(super) fn check() -> Self {
        Skill { tt: on(), ttw: if on() { 1.0 } else { 0.0 }, ..Default::default() }
    }
    /// The ball got here (`from` = ball - feet; None = taken from the ball next frame).
    pub(super) fn recv(&mut self, from: Option<Vec3>) {
        if on() {
            *self = Skill { catch_t: Some(0.0), from, tt: true, cw: self.cw, cct: self.cct, clock: self.clock, spd: self.spd, ..Default::default() };
        }
    }
    /// A pass is on its way, `t` seconds out.
    pub(super) fn reach(&mut self, t: f32) {
        if on() && t < REACH && !matches!(self.catch_t, Some(c) if c >= 0.0) {
            self.catch_t = Some(-t.max(0.001));
        }
    }
    pub(super) fn start_pass(&mut self, kind: u8, to: usize) {
        self.pass = Some((kind, -pass_windup(kind)));
        self.to = to;
        self.launch = false;
        self.fake_t = None;
    }
    pub(super) fn winding(&self) -> bool {
        self.pass.is_some_and(|p| p.1 < 0.0)
    }
    /// Shot fake; false = not possible now.
    pub(super) fn start_fake(&mut self) -> bool {
        if !on() || self.fake_t.is_some() || self.winding() || self.catch_t.is_some_and(|t| t < 0.2) {
            return false;
        }
        self.fake_t = Some(0.0);
        self.tt = true;
        true
    }
    pub(super) fn faking(&self) -> bool {
        self.fake_t.is_some()
    }
    /// The ball is held in two hands (the dribble waits).
    pub(super) fn holding(&self) -> bool {
        self.tt || self.fake_t.is_some() || self.winding() || self.catch_t.is_some_and(|t| t >= 0.0)
    }
    /// shot176: the crossover that starts now goes through the legs (standing / slow only). `side` = the ball hand.
    pub(super) fn start_legs(&mut self, side: f32, speed: f32) {
        if on176() && speed < 1.6 {
            self.leg = Some((0.0, side));
            self.tt = false;
        }
    }
    pub(super) fn legging(&self) -> bool {
        self.leg.is_some()
    }
    /// (clip time, mirrored, weight, [ball hand wrist = right, other wrist, ball] mirrored back into this body)
    fn legs_now(&self) -> Option<(f32, bool, f32, [Vec3; 3])> {
        let (t, side) = self.leg?;
        let tr = track("sh_legs")?;
        let ct = LEG_CLIP.0 + (LEG_CLIP.1 - LEG_CLIP.0) * (t / LEG_T).clamp(0.0, 1.0);
        let w = smooth(t / 0.08) * (1.0 - smooth((t - 0.33) / 0.15));
        let m = side < 0.0;
        Some((ct, m, w, tr.at(ct).map(|p| if m { Vec3::new(-p.x, p.y, p.z) } else { p })))
    }
    /// shot176: a step-back runs (`t` = its time): push off the front foot, reach back with the other, gather the ball for the shot.
    pub(super) fn step_back(&mut self, t: f32) {
        if on176() {
            self.sb = Some(t.max(self.sb.unwrap_or(0.0)));
        }
    }
    /// Step-back legs: [right, left] x [thigh forward, knee].
    fn sb_legs(&self) -> [[f32; 2]; 2] {
        let Some(t) = self.sb else { return [[0.0; 2]; 2] };
        let u = t / hoop172::mv_dur(1);
        // left foot pushes and stays out in front, right leg reaches back and lands first; both sink in on the landing
        let k = smooth(u / 0.35) * (1.0 - smooth((u - 0.75) / 0.45));
        let l = smooth((u - 0.7) / 0.35) * (1.0 - smooth((u - 1.25) / 0.6));
        [[-0.42 * k + 0.22 * l, 0.40 * k + 0.45 * l], [0.62 * k + 0.22 * l, 0.18 * k + 0.45 * l]]
    }
    /// Once per frame. `busy` = a shot / spin / crossover runs.
    pub(super) fn tick(&mut self, dt: f32, speed: f32, holder: bool, busy: bool) {
        if !on() {
            return;
        }
        self.clock += dt;
        self.spd += (speed - self.spd) * (1.0 - (-14.0 * dt).exp());
        if let Some(t) = self.catch_t {
            let n = t + dt;
            self.catch_t = if (t < 0.0 && n >= 0.0) || n > CATCH_DUR { None } else { Some(n) };
            self.cct = catch_ct(n);
        }
        if let Some((k, t)) = self.pass {
            // the owner launches at t >= 0: hold the release frame until it did (`launch` = gone)
            let n = if t < 0.0 && holder { (t + dt).min(-1e-4) } else { t.max(0.0) + dt };
            self.pass = (n < PASS_AFTER && !(t < 0.0 && !holder)).then_some((k, n));
        }
        if let Some(t) = self.fake_t {
            self.fake_t = (t + dt < FAKE_DUR && holder).then_some(t + dt);
        }
        if let Some((t, s)) = self.leg {
            self.leg = (holder && t + dt < LEG_T + 0.07).then_some((t + dt, s));
        }
        if let Some(t) = self.sb {
            let n = t + dt;
            self.sb = (holder && n < hoop172::mv_dur(1) * 1.85).then_some(n);
        }
        if !holder || busy || (speed > 0.8 && self.fake_t.is_none()) {
            self.tt = false;
        }
        if self.sb.is_some_and(|t| t > 0.10 && (t < hoop172::mv_dur(1) + 0.06 || speed < 0.8)) {
            self.tt = true; // shot176: the step-back ends with the ball in two hands, ready to shoot
        }
        let ease = |x: &mut f32, to: f32, r: f32| *x += (to - *x) * (1.0 - (-r * dt).exp());
        ease(&mut self.ttw, if self.tt { 1.0 } else { 0.0 }, 13.0);
        let c = self.catch_t.is_some_and(|t| t < CATCH_DUR - 0.12);
        ease(&mut self.cw, if c { 1.0 } else { 0.0 }, 13.0);
    }
    /// the wind-up is over: the owner throws now
    pub(super) fn due(&self) -> bool {
        self.pass.is_some_and(|p| p.1 < 0.0 && p.1 > -2e-4)
    }
    pub(super) fn thrown(&mut self) {
        if let Some((k, _)) = self.pass {
            self.pass = Some((k, 0.0));
        }
        self.tt = false;
        self.ttw = 0.0;
        self.launch = false;
    }
    /// (clip, clip time, weight, baked wrists + ball), bottom to top.
    fn stack(&self) -> Vec<(&'static str, f32, f32, [Vec3; 3])> {
        let mut v = Vec::new();
        let mut add = |clip: &'static str, t: f32, w: f32| {
            if w > 0.004
                && let Some(tr) = track(clip)
            {
                v.push((clip, t, w.min(1.0), tr.at(t)));
            }
        };
        let d = track("sh_triple").map_or(1.0, |t| t.dur());
        add("sh_triple", self.clock.rem_euclid(d), self.ttw);
        add("sh_catch", self.cct, self.cw);
        if let Some(t) = self.fake_t {
            // up to the face quickly, a beat, back down the same way (the clip itself goes on into a drive)
            let k = smooth(t / 0.34) * (1.0 - smooth((t - 0.44) / 0.30));
            add("sh_fake", 0.10 + 0.62 * k, smooth(t / 0.10) * (1.0 - smooth((t - (FAKE_DUR - 0.18)) / 0.18)));
        }
        if let Some((k, t)) = self.pass
            && let Some((_, ct)) = pass_t(k, t)
        {
            add(pass_clip(k), ct, smooth((t + pass_windup(k)) / 0.10) * (1.0 - smooth((t - (PASS_AFTER - 0.24)) / 0.24)));
        }
        v
    }
    /// Body layers (whole body standing, upper body on the move).
    pub(super) fn layers(&self, speed: f32, v: &mut Vec<Layer>) {
        if !on() {
            return;
        }
        let m = smooth((speed - 0.35) / 0.9);
        for (clip, t, w, _) in self.stack() {
            if m < 0.99 {
                v.push(Layer { clip, t, mirror: false, upper: false, w: w * (1.0 - m) });
            }
            if m > 0.01 {
                v.push(Layer { clip, t, mirror: false, upper: true, w });
            }
        }
        if let Some((t, mirror, w, _)) = self.legs_now() {
            v.push(Layer { clip: "sh_legs", t, mirror, upper: false, w });
        }
    }
    /// hoop176: step into the pass (knees give, left foot out, chest over it) + the knees soak up a catch. GUESSED sizes.
    fn step_now(&self) -> [f32; 5] {
        if !part176("step") {
            return [0.0; 5];
        }
        let still = 1.0 - smooth((self.spd - 0.35) / 0.9);
        let mut s = [0.0f32; 5];
        if let Some((kind, t)) = self.pass {
            let wu = pass_windup(kind);
            let down = smooth((t + wu) / (wu + 0.03)) * (1.0 - smooth((t - 0.16) / 0.28));
            let out = ((t + wu) / (wu + 0.03)).clamp(0.0, 1.0);
            let back = ((t - 0.16) / 0.28).clamp(0.0, 1.0);
            let lift = (out * (1.0 - out) + back * (1.0 - back)) * 4.0 * 0.05;
            let (d, f, lean, st) = match kind {
                PASS_BOUNCE => (0.13, 0.10, 0.30, 0.30),
                PASS_OVER => (0.05, 0.08, 0.10, 0.24),
                _ => (0.08, 0.10, 0.14, 0.30),
            };
            s = [d * down, f * down, lean * down, st * down, lift];
        }
        if let Some(t) = self.catch_t
            && t >= 0.0
        {
            let k = smooth(t / 0.12) * (1.0 - smooth((t - 0.14) / (CATCH_DUR - 0.14)));
            s[0] += 0.07 * k;
            s[2] += 0.07 * k;
        }
        s.map(|x| x * still)
    }
    fn dip(&self) -> f32 {
        match self.pass {
            Some((PASS_BOUNCE, t)) => smooth((t + pass_windup(1)) / pass_windup(1)) * (1.0 - smooth((t - 0.12) / 0.2)),
            _ => 0.0,
        }
    }
    /// Ball of the holder (world): `dribble` = where the dribble has it.
    pub(super) fn ball(&mut self, feet: Vec3, facing: f32, dribble: Vec3, now: Vec3) -> Vec3 {
        let mut b = dribble;
        for (_, _, w, tr) in self.stack() {
            b = b.lerp(to_world(tr[2], feet, facing, 0.0), w);
        }
        b += (fwd_of(facing) * 0.06 - Vec3::Y * 0.30) * self.dip();
        if let (Some((ct, _, w, tr)), Some(clip)) = (self.legs_now(), track("sh_legs")) {
            b = b.lerp(to_world(tr[2], feet, facing, 0.0), w);
            let (f, d) = (clip.e(1), (LEG_CLIP.1 - LEG_CLIP.0) / LEG_T * 0.02);
            if (ct - f).abs() <= d && self.clock - self.leg_snd > 0.2 {
                self.leg_snd = self.clock;
                play(Snd::Bounce, Vec3::new(b.x, feet.y, b.z), 0.55);
            }
        }
        if let Some(t) = self.catch_t
            && t >= 0.0
        {
            let o = *self.from.get_or_insert(now - feet);
            b = (feet + o).lerp(b, smooth(t / 0.11));
        }
        b
    }
    /// Where a pass should arrive (world): the reaching hands.
    pub(super) fn catch_point(feet: Vec3, facing: f32) -> Vec3 {
        track("sh_catch").map_or(feet + Vec3::Y * 1.2, |tr| to_world(tr.at(tr.e(0))[2], feet, facing, 0.0))
    }
    /// Arms this frame (`holder` = he has the ball). None = nothing of ours runs.
    pub(super) fn hands(&self, feet: Vec3, facing: f32, holder: bool) -> Option<Hands> {
        if !on() {
            return None;
        }
        if let (Some((ct, m, w, tr)), Some(clip)) = (self.legs_now(), track("sh_legs")) {
            // the pushing hand has the ball until the push, the other one takes it at the catch
            let p = tr.map(|p| to_world(p, feet, facing, 0.0));
            let mut h = Hands { mute: w, ..Default::default() };
            let push = 1.0 - smooth((ct - clip.e(0)) / 0.05);
            let take = smooth((ct - clip.e(2) + 0.03) / 0.05);
            let (right, wr, k) = if push > 0.0 { (!m, p[0], push) } else { (m, p[1], take) };
            h.hold = k * w;
            h.refs = vec![(right, wr, 1.0)];
            return Some(h);
        }
        let st = self.stack();
        if st.is_empty() {
            return self.sb.is_some().then(|| Hands { legs: self.sb_legs(), ..Default::default() });
        }
        let mut h = Hands { legs: self.sb_legs(), step: self.step_now(), ..Default::default() };
        let (mut rw, mut lw) = (st[0].3[0], st[0].3[1]);
        let mut free = 1.0;
        for (_, _, w, tr) in &st {
            rw = rw.lerp(tr[0], *w);
            lw = lw.lerp(tr[1], *w);
            free *= 1.0 - w;
        }
        let (rw, lw) = (to_world(rw, feet, facing, 0.0), to_world(lw, feet, facing, 0.0));
        let r = right_of(facing);
        let d = (fwd_of(facing) * 0.06 - Vec3::Y * 0.30) * self.dip();
        if self.dip() > 0.0 {
            h.targets.push((true, rw + d, r * 0.7 - Vec3::Y * 0.5, self.dip()));
            h.targets.push((false, lw + d, -r * 0.7 - Vec3::Y * 0.5, self.dip()));
        }
        if holder && !matches!(self.pass, Some((_, t)) if t >= 0.0) {
            h.hold = 1.0 - free;
            if matches!(self.catch_t, Some(t) if t >= 0.0) {
                h.hold *= smooth(self.catch_t.unwrap_or(0.0) / 0.11);
            }
            h.refs = vec![(true, rw + d, 1.0), (false, lw + d, 1.0)];
        }
        Some(h)
    }
}

#[cfg(test)]
mod tests175shot {
    use super::*;
    fn act(kind: Kind, t: f32) -> Act {
        let (j0, air, lift) = match kind {
            Kind::Jump => (0.36, 0.62, 0.42),
            Kind::Layup => (0.56, 0.72, 0.55),
            _ => (0.32, 0.95, 0.85),
        };
        Act { kind, t, hoop: 0, from: Vec3::new(-255.0, FLOOR, 5.7), qa_meter: None, released: false, rel_t: 0.0, facing: 0.0, j0, air, lift, hop: if kind == Kind::Layup { 0.26 } else { 0.0 }, b0: None, turn: 0.0 }
    }
    #[test]
    fn shot175_tracks_and_release_point() {
        if !on() {
            return; // run with STILWATER_SHOT175=1
        }
        let feet = Vec3::new(-255.0, FLOOR, 5.7);
        // jump shot: the release point is above the head, in front of the face
        let a = act(Kind::Jump, 0.36 + 0.31);
        let p = ball_at(&a, feet).unwrap();
        let h = p.y - feet.y - body_lift(&a);
        assert!(h > 1.75 && h < 2.35, "release height {h}");
        let fwd = (p - feet).dot(fwd_of(0.0));
        assert!(fwd > -0.1 && fwd < 0.6, "release forward {fwd}");
        assert!(ball_at(&act(Kind::Jump, 0.0), feet).unwrap().y < p.y - 0.5);
        // clip time is monotonic, no jump of the ball between two frames
        for kind in [Kind::Jump, Kind::Layup, Kind::Dunk] {
            let (mut last, mut lb) = (-1.0, None::<Vec3>);
            for k in 0..60 {
                let a = act(kind, k as f32 / 60.0);
                let (_, t) = shot_clip(&a).unwrap();
                assert!(t >= last);
                last = t;
                let b = ball_at(&a, feet).unwrap();
                if a.t < a.j0 && let Some(l) = lb {
                    assert!((b - l).length() < 0.35, "{kind:?} ball jump at {:.2}", a.t);
                }
                lb = Some(b);
            }
        }
    }
    #[test]
    fn shot175_pass_timeline() {
        if !on() {
            return;
        }
        let feet = Vec3::new(-255.0, FLOOR, 5.7);
        let mut s = Skill::check();
        assert!(s.holding());
        s.start_pass(PASS_CHEST, 1);
        let mut n = 0;
        while !s.due() {
            s.tick(1.0 / 60.0, 0.0, true, false);
            n += 1;
            assert!(n < 60);
        }
        assert!((n as f32 / 60.0 - pass_windup(0)).abs() < 0.04);
        let b = s.ball(feet, 0.0, feet, feet);
        assert!(b.y - feet.y > 0.9 && b.y - feet.y < 1.7, "pass y {}", b.y - feet.y);
        assert!((b - feet).dot(fwd_of(0.0)) > 0.3);
        s.thrown();
        for _ in 0..60 {
            s.tick(1.0 / 60.0, 0.0, false, false);
        }
        assert!(s.pass.is_none() && !s.holding() && s.hands(feet, 0.0, false).is_none());
        // losing the ball in the wind-up cancels the pass
        s.start_pass(PASS_OVER, 1);
        s.tick(0.016, 0.0, false, false);
        assert!(s.pass.is_none());
        // catch: ends in the triple threat, a run starts the dribble
        s.recv(Some(Vec3::Y));
        for _ in 0..40 {
            s.tick(1.0 / 60.0, 0.0, true, false);
        }
        assert!(s.tt && s.catch_t.is_none());
        s.tick(0.016, 2.0, true, false);
        assert!(!s.holding());
    }
}
