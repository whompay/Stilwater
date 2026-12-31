// SPDX-License-Identifier: Apache-2.0
//! hoop173 (USER s173 #310 "animations for dribbling and all that"): motion-captured basketball bodies (child module of hoop171.rs).
//!
//! SOURCE (VERIFIED): CMU Graphics Lab Motion Capture Database, mocap.cs.cmu.edu (funded by NSF EIA-0196217; "This data is free for
//! use in research projects ... free for all uses"), BVH conversion by Bruce Hahne / cgspeed ("CMU places no restrictions on the use
//! of the original dataset, and I place no additional restrictions on the use of this particular BVH conversion"). Clips used:
//!   stand   06_12 5.17-7.46 s  standing right-hand dribble, 3 bounces (loop)      walk    06_02 2.37-5.02 s  forward dribble, 3 bounces (loop, upper body)
//!   cross   06_14 0.27-0.72 s  right -> left crossover                            spin    102_11 0.15-1.25 s offensive spin (posture, heading removed)
//!   jump    124_05 2.95-4.15 s jump shot (events takeoff / release / land)        layup   124_06 2.55-4.20 s lay up (events takeoff / release / land)
//!   defense 102_27 0.45-1.40 s defensive stance side to side (loop)
//! Retargeted OFFLINE onto the retail SR1 gml1 rig (preload.vpp_xbox2 gml1.rig_xbox2, bind = translations only) by
//! _engine_scratch/s173/hoopanim/tools/build_clips.py (direction-matched rest fix per limb, BVH +X left -> rig -X left mirror,
//! heading + travel removed, loops closed) -> hoop173_clips.bin (local rotations of the 41 main bones + root offset, 30 fps).
//!
//! USE: the body comes from these clips, the arms still get the hoop171/172 IK on top (hand on the ball, set point, contest), so
//! the ball contact stays exact. Dribble clips are time-warped onto the ball phase (hand-top event = ball top), left-hand dribbles =
//! the clip mirrored. Standing = whole body, moving = upper body only (legs keep the retail locomotion, no foot sliding). Shots map
//! clip takeoff / land onto the game's j0 / air. CPU player uses the same clips (dribble / guard stance / shots).
//! Switch: STILWATER_HOOP173=0 = the s172 bodies exactly. GUESSED: blend times, speed thresholds, which clip per move, spin side.
use super::*;
use crate::entities::blend_global;

pub(in crate::app) fn on173() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_HOOP173").map_or(true, |v| v.trim() != "0")) && bank().is_some()
}

const LOOP: u32 = 1;
/// gml1 rig hip (Pelvis) bind height the clips were made for
const HIP0: f32 = 0.912;

pub(super) struct Clip {
    pub(super) name: String,
    fps: f32,
    flags: u32,
    pub(super) events: Vec<f32>,
    root: Vec<Vec3>,
    /// frames x bones
    rot: Vec<Vec<Quat>>,
}
impl Clip {
    pub(super) fn dur(&self) -> f32 {
        (self.rot.len().max(1) - 1) as f32 / self.fps
    }
    fn looped(&self) -> bool {
        self.flags & LOOP != 0
    }
    /// root offset + local rotations at t (loops wrap, others clamp)
    fn sample(&self, t: f32) -> (Vec3, Vec<Quat>) {
        let n = self.rot.len();
        let d = self.dur().max(1e-3);
        let t = if self.looped() { t.rem_euclid(d) } else { t.clamp(0.0, d) };
        let x = t * self.fps;
        let i = (x.floor() as usize).min(n - 1);
        let j = (i + 1).min(n - 1);
        let k = (x - i as f32).clamp(0.0, 1.0);
        let r = self.root[i].lerp(self.root[j], k);
        let q = self.rot[i].iter().zip(&self.rot[j]).map(|(a, b)| a.slerp(*b, k)).collect();
        (r, q)
    }
}

pub(super) struct Bank {
    names: Vec<String>,
    /// mirror partner (L- <-> R-) per bank bone
    mirror: Vec<usize>,
    pub(super) clips: Vec<Clip>,
}
impl Bank {
    pub(super) fn get(&self, name: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.name == name)
    }
}

fn parse(d: &[u8]) -> Option<Bank> {
    let mut o = 0usize;
    let u32_ = |o: &mut usize| -> Option<u32> {
        let v = u32::from_le_bytes(d.get(*o..*o + 4)?.try_into().ok()?);
        *o += 4;
        Some(v)
    };
    let f32_ = |o: &mut usize| -> Option<f32> {
        let v = f32::from_le_bytes(d.get(*o..*o + 4)?.try_into().ok()?);
        *o += 4;
        Some(v)
    };
    let str_ = |o: &mut usize| -> Option<String> {
        let l = *d.get(*o)? as usize;
        let s = String::from_utf8(d.get(*o + 1..*o + 1 + l)?.to_vec()).ok()?;
        *o += 1 + l;
        Some(s)
    };
    if d.get(0..4)? != b"H173" {
        return None;
    }
    o += 4;
    let nb = u32_(&mut o)? as usize;
    let mut names = Vec::with_capacity(nb);
    for _ in 0..nb {
        names.push(str_(&mut o)?);
    }
    let nc = u32_(&mut o)? as usize;
    let mut clips = Vec::with_capacity(nc);
    for _ in 0..nc {
        let name = str_(&mut o)?;
        let fps = f32_(&mut o)?;
        let nf = u32_(&mut o)? as usize;
        let flags = u32_(&mut o)?;
        let ne = u32_(&mut o)? as usize;
        let mut events = Vec::with_capacity(ne);
        for _ in 0..ne {
            events.push(f32_(&mut o)?);
        }
        let mut root = Vec::with_capacity(nf);
        let mut rot = Vec::with_capacity(nf);
        for _ in 0..nf {
            root.push(Vec3::new(f32_(&mut o)?, f32_(&mut o)?, f32_(&mut o)?));
            let mut q = Vec::with_capacity(nb);
            for _ in 0..nb {
                let mut c = [0f32; 4];
                for v in &mut c {
                    *v = i16::from_le_bytes(d.get(o..o + 2)?.try_into().ok()?) as f32 / 32767.0;
                    o += 2;
                }
                q.push(Quat::from_xyzw(c[0], c[1], c[2], c[3]).normalize());
            }
            rot.push(q);
        }
        if nf < 2 || !(fps > 0.0) {
            return None;
        }
        clips.push(Clip { name, fps, flags, events, root, rot });
    }
    let mirror = names
        .iter()
        .enumerate()
        .map(|(i, n)| {
            let m = if let Some(s) = n.strip_prefix("L-") { format!("R-{s}") } else if let Some(s) = n.strip_prefix("R-") { format!("L-{s}") } else { return i };
            names.iter().position(|x| *x == m).unwrap_or(i)
        })
        .collect();
    Some(Bank { names, mirror, clips })
}

/// look174 MULTIBIN (s174): extra clip bins, same 'H173' format, merged after hoop173_clips.bin (bones remapped by name, a clip
/// name already in the bank is skipped). Each animation agent owns one bin (clip names prefixed per agent). Placeholder bins
/// (bones, 0 clips) keep the build working until an agent writes its own. STILWATER_HOOP174_CLIPDIR=<folder> = read the bins
/// from that folder at runtime instead (iterate without a rebuild; missing files fall back to the embedded copy).
const EXTRA_BINS: [(&str, &[u8]); 3] = [
    ("hoop174_loco_clips.bin", include_bytes!("hoop174_loco_clips.bin")),
    ("hoop174_shot_clips.bin", include_bytes!("hoop174_shot_clips.bin")),
    ("hoop174_move_clips.bin", include_bytes!("hoop174_move_clips.bin")),
];

fn bin_bytes(name: &str, embedded: &'static [u8]) -> std::borrow::Cow<'static, [u8]> {
    if let Some(dir) = std::env::var_os("STILWATER_HOOP174_CLIPDIR") {
        let p = std::path::Path::new(&dir).join(name);
        if let Ok(b) = std::fs::read(&p) {
            log::info!("hoop173: {name} read from {} ({} bytes)", p.display(), b.len());
            return std::borrow::Cow::Owned(b);
        }
    }
    std::borrow::Cow::Borrowed(embedded)
}

/// Merge `x` into `b` (bones remapped by name; identity where the extra bank lacks a bone).
fn merge(b: &mut Bank, x: Bank, src: &str) {
    let map: Vec<Option<usize>> = b.names.iter().map(|n| x.names.iter().position(|m| m == n)).collect();
    let mut added = Vec::new();
    for c in x.clips {
        if b.get(&c.name).is_some() {
            log::warn!("hoop173: {src}: clip '{}' already in the bank - skipped", c.name);
            continue;
        }
        let rot = c.rot.iter().map(|f| map.iter().map(|m| m.and_then(|i| f.get(i).copied()).unwrap_or(Quat::IDENTITY)).collect()).collect();
        added.push(format!("{} {:.2}s", c.name, c.dur()));
        b.clips.push(Clip { rot, ..c });
    }
    log::info!("hoop173: {src}: +{} clips ({})", added.len(), added.join(", "));
}

pub(super) fn bank() -> Option<&'static Bank> {
    static B: std::sync::OnceLock<Option<Bank>> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let mut b = parse(&bin_bytes("hoop173_clips.bin", include_bytes!("hoop173_clips.bin")));
        match b.as_ref() {
            Some(b) => log::info!("hoop173: {} mocap clips ({})", b.clips.len(), b.clips.iter().map(|c| format!("{} {:.2}s", c.name, c.dur())).collect::<Vec<_>>().join(", ")),
            None => log::warn!("hoop173: clip bank unreadable"),
        }
        if let Some(bk) = b.as_mut() {
            for (name, bytes) in EXTRA_BINS {
                match parse(&bin_bytes(name, bytes)) {
                    Some(x) => merge(bk, x, name),
                    None => log::warn!("hoop173: {name} unreadable - skipped"),
                }
            }
        }
        b
    })
    .as_ref()
}

/// Clip names in the bank (other agents: check what is loaded).
#[allow(dead_code)]
pub(super) fn has_clip(name: &str) -> bool {
    bank().is_some_and(|b| b.get(name).is_some())
}

/// One clip layer on top of a pose.
#[derive(Clone, Copy, Debug)]
pub(super) struct Layer {
    pub(super) clip: &'static str,
    pub(super) t: f32,
    /// play the clip left / right mirrored
    pub(super) mirror: bool,
    /// Spine and everything under it only (legs + root keep the base pose)
    pub(super) upper: bool,
    pub(super) w: f32,
}

fn under(rig: &sr_anim::Rig, k: usize, j: usize) -> bool {
    let mut i = Some(k);
    let mut n = 0;
    while let Some(x) = i {
        if x == j {
            return true;
        }
        n += 1;
        if n > 64 {
            break;
        }
        i = rig.bones.get(x).and_then(|b| b.parent);
    }
    false
}

/// Apply clip layers (in order) to model-space globals `base` (rig convention, like entities::player_global).
pub(super) fn apply(rig: &sr_anim::Rig, base: &[Mat4], layers: &[Layer]) -> Vec<Mat4> {
    let Some(b) = bank() else { return base.to_vec() };
    let n = rig.bones.len();
    if base.len() != n {
        return base.to_vec();
    }
    // bank bone -> rig bone
    let map: Vec<Option<usize>> = b.names.iter().map(|x| rig.find(x)).collect();
    let spine = rig.find("Spine");
    let hip_scale = rig.find("Pelvis").map_or(1.0, |p| {
        let mut y = 0.0;
        let mut i = Some(p);
        while let Some(x) = i {
            y += rig.bones[x].local_offset.y;
            i = rig.bones[x].parent;
        }
        if y > 0.3 { y / HIP0 } else { 1.0 }
    });
    let mut pose = base.to_vec();
    for l in layers {
        if l.w <= 0.001 {
            continue;
        }
        let Some(c) = b.get(l.clip) else { continue };
        let (root, q) = c.sample(l.t);
        // current locals
        let mut local: Vec<Mat4> = (0..n).map(|i| match rig.bones[i].parent { Some(p) => pose[p].inverse() * pose[i], None => pose[i] }).collect();
        for (bi, ri) in map.iter().enumerate() {
            let Some(ri) = *ri else { continue };
            if l.upper && !spine.is_some_and(|s| under(rig, ri, s)) {
                continue;
            }
            let src = if l.mirror { b.mirror[bi] } else { bi };
            let mut r = q[src];
            if l.mirror {
                r = Quat::from_xyzw(r.x, -r.y, -r.z, r.w);
            }
            let (_, _, tr) = local[ri].to_scale_rotation_translation();
            let tr = if rig.bones[ri].parent.is_none() {
                if l.upper {
                    tr
                } else {
                    let ro = if l.mirror { Vec3::new(-root.x, root.y, root.z) } else { root };
                    rig.bones[ri].local_offset + ro * hip_scale
                }
            } else {
                tr
            };
            local[ri] = Mat4::from_rotation_translation(r, tr);
        }
        let mut g = vec![Mat4::IDENTITY; n];
        for i in 0..n {
            g[i] = match rig.bones[i].parent {
                Some(p) if p < i => g[p] * local[i],
                Some(p) => pose[p] * local[i],
                None => local[i],
            };
        }
        pose = blend_global(&pose, &g, l.w.clamp(0.0, 1.0));
    }
    pose
}

/// Clip time of a K-bounce dribble loop for ball phase `phase` (0 = ball at the hand top) and bounce counter `bounce`.
pub(super) fn dribble_t(clip: &str, bounce: u32, phase: f32) -> f32 {
    let Some(c) = bank().and_then(|b| b.get(clip)) else { return 0.0 };
    let k = c.events.len().max(1);
    let i = bounce as usize % k;
    let e0 = c.events.get(i).copied().unwrap_or(0.0);
    let e1 = c.events.get(i + 1).copied().unwrap_or(c.dur());
    e0 + phase.clamp(0.0, 1.0) * (e1 - e0)
}

/// Clip time of a jump clip (events takeoff, release, land) for a move at `t` with takeoff `j0`, airtime `air`.
pub(super) fn jump_t(clip: &str, t: f32, j0: f32, air: f32) -> f32 {
    let Some(c) = bank().and_then(|b| b.get(clip)) else { return 0.0 };
    let (to, land) = (c.events.first().copied().unwrap_or(0.3), c.events.get(2).copied().unwrap_or(0.8));
    if t < j0 {
        to * (t / j0.max(1e-3)).clamp(0.0, 1.0)
    } else if t < j0 + air {
        to + (land - to) * ((t - j0) / air.max(1e-3))
    } else {
        (land + (t - j0 - air)).min(c.dur())
    }
}

/// Per-body dribble / guard clocks (player + CPU).
#[derive(Default, Clone, Copy)]
pub(super) struct Clock {
    prev_phase: f32,
    bounce: u32,
    pub(super) guard_t: f32,
    pub(super) speed: f32,
    /// look174 BLEND174: smoothed layer weights [stand, walk, defence full, defence upper] + the guard_t of the last call (dt)
    ws: [f32; 4],
    last_gt: f32,
    /// last dribble clip times (stand, walk) + mirror, kept while a layer fades out
    lt: [f32; 2],
    lmirror: bool,
    /// smoothed 'moving' (speed) weight
    mv: f32,
}
impl Clock {
    /// feed the ball phase each frame -> bounce counter
    pub(super) fn phase(&mut self, phase: f32) -> u32 {
        if phase + 0.5 < self.prev_phase {
            self.bounce = self.bounce.wrapping_add(1);
        }
        self.prev_phase = phase;
        self.bounce
    }
}

thread_local! {
    pub(super) static PLAYER: std::cell::Cell<Clock> = std::cell::Cell::new(Clock::default());
    pub(super) static CPU: std::cell::Cell<Clock> = std::cell::Cell::new(Clock::default());
}

/// called from hoop171 update with the player's flat speed
pub(super) fn note_player(speed: f32, dt: f32) {
    PLAYER.with(|c| {
        let mut k = c.get();
        k.speed = speed;
        k.guard_t += dt;
        c.set(k);
    });
}

/// What a body does this frame (shared player / CPU).
#[derive(Default)] // move174
pub(super) struct BodyIn {
    pub(super) act: Option<Act>,
    /// dribbling: (ball phase, hand side +1 right / -1 left, crossover time if crossing)
    pub(super) dribble: Option<(f32, f32, Option<f32>)>,
    /// spin move progress 0..1 (+ side when it started)
    pub(super) spin: Option<(f32, f32)>,
    /// guarding the ball handler
    pub(super) guard: bool,
    /// move174: body id / feet / facing / role / reactions for the defence + off-ball bodies (hoop174_move.rs)
    pub(super) mv: hoop174_move::MvIn,
    /// shot175: pass / catch / fake / triple threat (hoop174_shot.rs)
    pub(super) sk: hoop174_shot::Skill,
}

pub(in crate::app) fn blend174_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_BLEND174").map_or(true, |v| v.trim() != "0")) // default ON (=0 = s173 layers; MOVE174 needs this path)
}

/// Clip layers for a body.
pub(super) fn layers(clock: &mut Clock, i: &BodyIn) -> Vec<Layer> {
    if !blend174_on() {
        return layers173(clock, i);
    }
    // look174 BLEND174 (USER s174 'ugly ass animations'): no pops. Every base layer (stand dribble, walk dribble, defence) keeps a
    // smoothed weight that eases to its target (~0.12 s), the last clip time is held while a layer fades out, and shots / spins /
    // crossovers fade in OVER the base instead of replacing it in one frame. Speed -> 'moving' is smoothed too (no stance snap on a stop).
    let dt = (clock.guard_t - clock.last_gt).clamp(0.0, 0.1);
    clock.last_gt = clock.guard_t;
    let first = clock.ws == [0.0; 4] && dt == 0.0;
    let sp = clock.speed;
    let mv_t = smooth((sp - 0.35) / 0.9);
    clock.mv += (mv_t - clock.mv) * (1.0 - (-9.0 * dt).exp());
    if first {
        clock.mv = mv_t;
    }
    let moving = clock.mv;
    let mut target = [0.0f32; 4];
    if let Some((phase, side, _)) = i.dribble {
        let b = clock.phase(phase);
        clock.lt = [dribble_t("stand", b, phase), dribble_t("walk", b, phase)];
        clock.lmirror = side < 0.0;
        target[0] = 1.0 - moving;
        target[1] = moving;
    } else if i.guard && !hoop174_move::on() {
        // move174: with MOVE174 the defence body comes from hoop174_move::layers below
        target[2] = 1.0 - moving;
        target[3] = moving * 0.8;
    }
    // a shot / contest takes the whole body: the base layers hand over to it (faded below by the act weight anyway)
    let rates = [10.0f32, 10.0, 7.0, 7.0];
    for k in 0..4 {
        if first {
            clock.ws[k] = target[k];
        } else {
            clock.ws[k] += (target[k] - clock.ws[k]) * (1.0 - (-rates[k] * dt).exp());
        }
        if clock.ws[k] < 0.002 {
            clock.ws[k] = 0.0;
        }
    }
    let mut v = Vec::new();
    let m = clock.lmirror;
    if clock.ws[0] > 0.0 {
        v.push(Layer { clip: "stand", t: clock.lt[0], mirror: m, upper: false, w: clock.ws[0] });
        if hoop174_shot::part176("stance") && hoop174_move::on() {
            // shot176: the CMU standing dribble is bolt upright: part of the low stance = knees bent, chest over the ball, off arm out
            v.push(Layer { clip: "move_stance", t: clock.guard_t * 0.4, mirror: m, upper: false, w: 0.40 * clock.ws[0] });
        }
    }
    if clock.ws[1] > 0.0 {
        v.push(Layer { clip: "walk", t: clock.lt[1], mirror: m, upper: true, w: clock.ws[1] });
        if hoop174_shot::part176("lean") && hoop174_move::on() {
            // shot176: driving with the ball = chest down over it, off arm out as a guard (was a stiff upright jog)
            let k = 0.24 + 0.16 * smooth((sp - 2.0) / 3.0);
            v.push(Layer { clip: "move_stance", t: clock.guard_t * 0.4, mirror: m, upper: true, w: k * clock.ws[1] });
        }
    }
    if clock.ws[2] > 0.0 {
        v.push(Layer { clip: "defense", t: clock.guard_t, mirror: false, upper: false, w: clock.ws[2] });
    }
    if clock.ws[3] > 0.0 {
        v.push(Layer { clip: "defense", t: clock.guard_t, mirror: false, upper: true, w: clock.ws[3] });
    }
    if hoop174_move::on() {
        hoop174_move::layers(i, dt, &mut v); // move174: defence stance / slides, off-ball idles, reactions
    }
    if let Some((k, side)) = i.spin {
        let c = bank().and_then(|b| b.get("spin"));
        let d = c.map_or(1.0, |c| c.dur());
        let w = smooth(k / 0.15) * (1.0 - smooth((k - 0.85) / 0.15));
        v.push(Layer { clip: "spin", t: k * d, mirror: side < 0.0, upper: false, w });
    }
    if let Some((_, side, Some(c))) = i.dribble.filter(|_| !i.sk.legging()) { // shot176: through the legs has its own clip
        let d = bank().and_then(|b| b.get("cross")).map_or(0.43, |c| c.dur());
        let k = (c / 0.42).clamp(0.0, 1.0);
        let w = smooth(k / 0.2) * (1.0 - smooth((k - 0.8) / 0.2));
        v.push(Layer { clip: "cross", t: k * d, mirror: side < 0.0, upper: sp > 1.0, w });
    }
    if i.act.is_none() {
        i.sk.layers(sp, &mut v); // shot175
    }
    if let Some(l) = i.act.as_ref().and_then(hoop174_shot::act_layer) {
        v.push(l); // shot175
    } else if let Some(a) = i.act {
        let (clip, rise) = match a.kind {
            Kind::Jump | Kind::Contest => ("jump", 0.10),
            Kind::Layup | Kind::Dunk => ("layup", 0.12),
        };
        let end = a.j0 + a.air + 0.45;
        let w = smooth(a.t / rise) * (1.0 - smooth((a.t - end) / 0.25));
        v.push(Layer { clip, t: jump_t(clip, a.t, a.j0, a.air), mirror: false, upper: false, w });
    }
    v
}

/// The s173 layer choice (STILWATER_BLEND174=0).
fn layers173(clock: &mut Clock, i: &BodyIn) -> Vec<Layer> {
    let mut v = Vec::new();
    let sp = clock.speed;
    let moving = smooth((sp - 0.35) / 0.9);
    if let Some(a) = i.act {
        let (clip, rise) = match a.kind {
            Kind::Jump | Kind::Contest => ("jump", 0.08),
            Kind::Layup | Kind::Dunk => ("layup", 0.12),
        };
        let end = a.j0 + a.air + 0.45;
        let w = smooth(a.t / rise) * (1.0 - smooth((a.t - end) / 0.25));
        v.push(Layer { clip, t: jump_t(clip, a.t, a.j0, a.air), mirror: false, upper: false, w });
        return v;
    }
    if let Some((k, side)) = i.spin {
        let c = bank().and_then(|b| b.get("spin"));
        let d = c.map_or(1.0, |c| c.dur());
        let w = smooth(k / 0.15) * (1.0 - smooth((k - 0.85) / 0.15));
        v.push(Layer { clip: "spin", t: k * d, mirror: side < 0.0, upper: false, w });
    }
    if let Some((phase, side, cross)) = i.dribble {
        let b = clock.phase(phase);
        v.push(Layer { clip: "stand", t: dribble_t("stand", b, phase), mirror: side < 0.0, upper: false, w: 1.0 - moving });
        v.push(Layer { clip: "walk", t: dribble_t("walk", b, phase), mirror: side < 0.0, upper: true, w: moving });
        if let Some(c) = cross {
            let d = bank().and_then(|b| b.get("cross")).map_or(0.43, |c| c.dur());
            let k = (c / 0.42).clamp(0.0, 1.0);
            let w = smooth(k / 0.2) * (1.0 - smooth((k - 0.8) / 0.2));
            v.push(Layer { clip: "cross", t: k * d, mirror: side < 0.0, upper: sp > 1.0, w });
        }
    } else if i.guard {
        v.push(Layer { clip: "defense", t: clock.guard_t, mirror: false, upper: false, w: 1.0 - moving });
        v.push(Layer { clip: "defense", t: clock.guard_t, mirror: false, upper: true, w: moving * 0.8 });
    }
    v
}

#[cfg(test)]
mod tests173 {
    use super::*;
    #[test]
    fn hoop173_bank_parses() {
        let b = bank().expect("bank");
        assert_eq!(b.names.len(), 41);
        for n in ["stand", "walk", "cross", "spin", "jump", "layup", "defense"] {
            let c = b.get(n).expect(n);
            assert!(c.dur() > 0.3, "{n}");
            assert!(c.rot.iter().all(|f| f.len() == 41));
        }
        assert_eq!(b.get("stand").unwrap().events.len(), 3);
        assert_eq!(b.get("jump").unwrap().events.len(), 3);
        // mirror pairs
        let li = b.names.iter().position(|x| x == "L-Hand").unwrap();
        let ri = b.names.iter().position(|x| x == "R-Hand").unwrap();
        assert_eq!(b.mirror[li], ri);
        // loops close (last frame ~ first frame)
        let s = b.get("stand").unwrap();
        for (a, z) in s.rot[0].iter().zip(s.rot.last().unwrap()) {
            assert!(a.dot(*z).abs() > 0.995);
        }
        // jump time map is monotonic
        let mut last = -1.0;
        for k in 0..60 {
            let t = jump_t("jump", k as f32 * 0.03, 0.23, 0.62);
            assert!(t >= last);
            last = t;
        }
    }
}

/// The player's body this frame (before the hoop171 arm IK).
pub(super) fn player_pose(rig: &sr_anim::Rig, base: &[Mat4], g: &Game) -> Vec<Mat4> {
    let input = BodyIn {
        act: g.act,
        dribble: (g.has_ball && g.act.is_none()).then_some((g.phase, g.side, g.cross)),
        spin: g.mv.as_ref().filter(|m| m.kind == 2).map(|m| ((m.t / hoop172::mv_dur(2)).clamp(0.0, 1.0), g.side)),
        guard: !g.has_ball && g.act.is_none() && g.v1.as_ref().is_some_and(|v| v.cpu_ball),
        mv: hoop174_move::MvIn { id: 10, ..Default::default() }, // move174
        sk: g.sk, // shot175
    };
    let mut k = PLAYER.with(|c| c.get());
    let l = layers(&mut k, &input);
    PLAYER.with(|c| c.set(k));
    apply(rig, base, &l)
}

/// The CPU player's body this frame (before the hoop172 arm IK).
pub(super) fn cpu_pose(rig: &sr_anim::Rig, base: &[Mat4], act: Option<Act>, dribble: Option<(f32, f32, Option<f32>)>, guard: bool, speed: f32, dt: f32, sk: hoop174_shot::Skill, reb: f32) -> Vec<Mat4> { // move176: reb
    let mut k = CPU.with(|c| c.get());
    k.speed = speed;
    k.guard_t += dt;
    let l = layers(&mut k, &BodyIn { act, dribble, spin: None, guard, mv: hoop174_move::MvIn { id: 11, rebound: reb, ..Default::default() }, sk });
    CPU.with(|c| c.set(k));
    apply(rig, base, &l)
}
