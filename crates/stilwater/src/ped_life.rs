// SPDX-License-Identifier: Apache-2.0
//! npc19: ambient ped LIFE - what peds do besides walking, with the retail clips the
//! skeleton-set tables list (`<set>.xtbl`: `State` / `Action` -> `ID` + `Animation/Filename`,
//! own set first, then `Parent_Skeleton`, generic `GML1` as the last fallback):
//! - standing: the set's stand loop (locomotion Idle) + one-shot fidgets ("idle",
//!   "idle variant N", "idle Fix Hair", "idle tie Shoe", "sit Dust Off", ...)
//! - chatting in pairs: facing each other, alternating "talk submissive / confrontational /
//!   with respect / talk move A-C" (GML1 "talking long / yes / dunno") with short pauses
//! - phone: GML1 "cell stand" loop standing, "cell walk" while walking
//! - "warm hands" loop
//! - reactions: "react Avoid Car", "react Surprised", "react horrified", "react Wave"
//! - fleeing: "cower run" (+ variants) instead of the jog clip.
//! Clips whose entry lists `<Props>` (beer, magazine, blunt, phone handset) are skipped where a
//! prop-less one exists: no prop meshes are attached yet.
//! Verified on data: PML1/PFL1/PHL1/POL1/GML1 tables (_work/xtbl_all) and preload.vpp_xbox2 clips.
//! Guessed: odds, durations, pause lengths.

use glam::Mat4;
use std::sync::Arc;

pub(crate) type Clip = Arc<sr_anim::Anim>;

/// Seconds to blend an overlay in / out and to cross-fade between overlays.
const BLEND: f32 = 0.3;
const XFADE: f32 = 0.25;

/// The life clips of one anim set.
#[derive(Default)]
pub(crate) struct SetClips {
    pub fidget: Vec<Clip>,
    pub talk: Vec<Clip>,
    pub phone_stand: Option<Clip>,
    /// Clip + its root speed (m/s).
    pub phone_walk: Option<(Clip, f32)>,
    pub warm: Option<Clip>,
    /// gang176: 'forty drinking' / 'blunt smoking' states and their 'drink action' / 'smoke action' (GML1.xtbl).
    pub forty: [Option<Clip>; 2],
    pub blunt: [Option<Clip>; 2],
    pub avoid_car: Option<Clip>,
    pub surprised: Option<Clip>,
    /// peds35: retail "react Avoid Person" (PML1_BS_SD_Reac_AvP / gml1_bs_sd_reac_avp, PML1.xtbl / GML1.xtbl) - the bumped-into reaction.
    pub avoid_person: Option<Clip>,
    pub horrified: Option<Clip>,
    pub wave: Option<Clip>,
    pub cower_run: Vec<(Clip, f32)>,
}

impl SetClips {
    pub fn summary(&self) -> String {
        format!(
            "fidget {} talk {} phone {}/{} warm {} avoidcar {} surprised {} horrified {} wave {} cowerrun {}",
            self.fidget.len(),
            self.talk.len(),
            self.phone_stand.is_some(),
            self.phone_walk.is_some(),
            self.warm.is_some(),
            self.avoid_car.is_some(),
            self.surprised.is_some(),
            self.horrified.is_some(),
            self.wave.is_some(),
            self.cower_run.len()
        )
    }
}

/// `(id lower-case, clip lower-case without .animx, has props)` of a set and its parents, own set first.
fn table_ids(tables: &sr_tables::TableSet, set: &str) -> Vec<(String, String, bool)> {
    fn visit(e: &sr_tables::Element, out: &mut Vec<(String, String, bool)>) {
        if e.name.eq_ignore_ascii_case("State") || e.name.eq_ignore_ascii_case("Action") {
            if let (Some(id), Some(f)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
                let id = id.trim().to_ascii_lowercase();
                let f = f.trim().to_ascii_lowercase();
                let clip = f.trim_end_matches(".animx").to_string();
                let props = e.children.iter().any(|c| c.name.eq_ignore_ascii_case("Props") && !c.children.is_empty());
                if !out.iter().any(|(i, _, _)| *i == id) {
                    out.push((id, clip, props));
                }
            }
            return;
        }
        for c in &e.children {
            visit(c, out);
        }
    }
    let mut out = Vec::new();
    let mut set = set.trim().to_string();
    let mut seen: Vec<String> = Vec::new();
    while !set.is_empty() && seen.len() < 8 && !seen.iter().any(|s| s.eq_ignore_ascii_case(&set)) {
        seen.push(set.clone());
        let Ok(t) = tables.get(&set) else { break };
        let Some(rec) = t.records().first() else { break };
        visit(rec, &mut out);
        set = rec.text_at("Parent_Skeleton").unwrap_or("").trim().to_string();
    }
    out
}

fn root_speed(a: &sr_anim::Anim) -> f32 {
    a.root_motion_translation.length() / a.duration().max(1e-3)
}

/// Load the life clips of `set` (loader thread).
pub(crate) fn load(assets: &sr_character::Assets, set: &str) -> SetClips {
    let own = table_ids(&assets.tables, set);
    let generic = if set.trim().eq_ignore_ascii_case("GML1") { Vec::new() } else { table_ids(&assets.tables, "GML1") };
    let names = |ids: &[(String, String, bool)], want: &dyn Fn(&str) -> bool, props_ok: bool| -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for (i, c, p) in ids {
            if want(i) && (props_ok || !*p) && c.contains("_bs_") && !v.contains(c) {
                v.push(c.clone());
            }
        }
        v
    };
    let get = |n: &str| -> Option<Clip> { assets.anim(n).ok().filter(|a| a.duration() > 0.2).map(Arc::new) };
    let one = |want: &dyn Fn(&str) -> bool, props_ok: bool| -> Option<Clip> {
        names(&own, want, props_ok).into_iter().chain(names(&generic, want, props_ok)).find_map(|n| get(&n))
    };
    let many = |want: &dyn Fn(&str) -> bool, max: usize| -> Vec<Clip> {
        let mut n = names(&own, want, false);
        if n.is_empty() {
            n = names(&generic, want, false);
        }
        n.iter().take(max).filter_map(|n| get(n)).collect()
    };
    let fidget = many(
        &|i| {
            i == "idle"
                || i.starts_with("idle variant")
                || matches!(i, "idle fix hair" | "idle tie shoe" | "idle looknails" | "idle twirl hair" | "idle scratchass" | "idle greet") // npc20: no SIT clips on standing peds
        },
        12,
    );
    let mut talk = many(&|i| matches!(i, "talk submissive" | "talk confrontational" | "talk with respect" | "talk move a" | "talk move b" | "talk move c"), 8);
    // GML1 conversation loops (generic, used by every set in retail through the GML1 fallback).
    for n in names(&generic, &|i| matches!(i, "talking long" | "talking yes" | "talking dunno"), false) {
        if let Some(c) = get(&n) {
            talk.push(c);
        }
    }
    if set.trim().eq_ignore_ascii_case("GML1") {
        for n in names(&own, &|i| matches!(i, "talking long" | "talking yes" | "talking dunno"), false) {
            if let Some(c) = get(&n) {
                talk.push(c);
            }
        }
    }
    let phone_stand = one(&|i| i == "cell stand", true);
    let phone_walk = one(&|i| i == "cell walk", true).map(|c| {
        let s = root_speed(&c);
        (c, s)
    });
    let warm = one(&|i| i == "warm hands", false);
    let avoid_car = one(&|i| i == "react avoid car", false);
    let surprised = one(&|i| i == "react surprised", false);
    let avoid_person = one(&|i| i == "react avoid person", false); // peds35
    if let Some(c) = &avoid_person { log::info!("play121: set {set} 'react avoid person' dur {:.2}s root motion {:?}", c.duration(), c.root_motion_translation); } // play121 #74 research
    let horrified = one(&|i| i == "react horrified", false);
    let wave = one(&|i| i == "react wave", false);
    let mut cr = names(&own, &|i| i.starts_with("cower run") && !i.contains("fall"), false);
    if cr.is_empty() {
        cr = names(&generic, &|i| i.starts_with("cower run") && !i.contains("fall"), false);
    }
    let cower_run: Vec<(Clip, f32)> = cr
        .iter()
        .filter_map(|n| get(n))
        .map(|c| {
            let s = root_speed(&c);
            (c, s)
        })
        .filter(|(_, s)| *s > 1.0 && *s < 8.0)
        .collect();
    log::info!("pedanim53: life set {set} cower run root speeds {:?}", cower_run.iter().map(|(_, s)| (s * 100.0).round() / 100.0).collect::<Vec<f32>>()); // pedai53
    let forty = [one(&|i| i == "forty drinking", true), one(&|i| i == "drink action", true)]; // gang176
    let blunt = [one(&|i| i == "blunt smoking", true), one(&|i| i == "smoke action", true)];
    SetClips { forty, blunt, fidget, talk, phone_stand, phone_walk, warm, avoid_car, surprised, avoid_person, horrified, wave, cower_run } // peds35: avoid_person
}

/// npc19 -> vox19: life / reaction event edges for ped audio (one per occurrence).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PedEventKind {
    /// The player walked into the ped.
    Bump,
    /// Hit by the player (melee / bullet that did not kill).
    Pain,
    /// Started running away (gunfire, a car coming at it).
    Flee,
    /// Started a conversation with `other`.
    Talk,
    /// Jumped back from a car passing close ("react Avoid Car").
    Startle,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PedEvent {
    pub id: u64,
    pub pos: glam::Vec3,
    pub kind: PedEventKind,
    /// Talk partner id (Talk) or 0.
    pub other: u64,
}

/// What a ped is doing while it stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Act {
    /// Walking / plain standing with fidgets.
    #[default]
    None,
    Talk,
    Phone,
    Warm,
    /// gang176: street corner gang man with a 40oz bottle / a blunt (special_spawns.xtbl Gang Cluster: state + drink / smoke action).
    Forty,
    Blunt,
}

#[derive(Clone)]
struct Play {
    clip: Clip,
    t: f32,
    looping: bool,
    rate: f32,
    /// npc19: 0 fidget/talk/react one-shot, 1 phone/warm loop, 2 cower run, 3 phone walk.
    kind: u8,
}

/// Per-ped life state (overlay clip over the locomotion pose).
#[derive(Clone, Default)]
pub(crate) struct Life {
    pub act: Act,
    /// Point to face while standing (talk partner, the player), if any.
    pub face: Option<glam::Vec3>,
    /// Walks with the phone at the ear.
    pub phone_walk: bool,
    /// Seconds until a reaction may play again.
    pub react_cool: f32,
    /// One-shot reaction queued by the crowd logic (0 none, 1 avoid car, 2 surprised, 3 horrified, 4 wave).
    pub want_react: u8,
    /// Seconds a reaction clip still holds the ped in place.
    pub hold: f32,
    /// The current stand episode already chose its activity.
    pub decided: bool,
    /// Whether this ped looks at the player when it stands near (per-ped trait).
    pub curious: bool,
    /// npc22: seconds this ped has stood in a traffic lane in front of a car.
    pub block_t: f32,
    /// peds35: seconds this ped stays solid to the player after a shove failed (pinned against a wall / mesh edge).
    pub pin35: f32,
    /// play121b CFADE121: retail human_clip_fade amount (0 visible .. 1 hidden) while the camera sphere is inside the ped.
    pub cfade121: f32,
    /// play121b STEP121: 'react Avoid Person' playing (clip, elapsed s) -> its root motion moves the walker (side-step).
    step121: Option<(Clip, f32)>,
    /// play121b STEP121: clip-local root motion not yet applied to the walker (peds.rs consumes it).
    pub step121_d: glam::Vec3,
    cur: Option<Play>,
    w: f32,
    from: Vec<Mat4>,
    xf: f32,
    last: Vec<Mat4>,
    next: f32,
    pick: u32,
    pick_seed: u64, // npc20: for the ANIM log
}

/// npc20: frames where a walking ped played a standing life clip (should stay 0).
pub(crate) static BAD_WALK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn anim_log() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_PED_ANIMLOG").is_ok_and(|v| v != "0"))
}

impl Life {
    pub fn new(seed: u64) -> Self {
        Self { next: 1.0 + (seed % 7) as f32, pick: (seed >> 7) as u32, xf: 1.0, curious: (seed >> 3) % 5 < 3, pick_seed: seed ^ 0xA5A5, ..Default::default() }
    }

    fn roll(&mut self) -> u32 {
        self.pick = self.pick.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.pick >> 8
    }

    fn start(&mut self, clip: Clip, looping: bool, rate: f32, kind: u8) {
        if self.w > 0.02 && !self.last.is_empty() {
            self.from = self.last.clone();
            self.xf = 0.0;
        } else {
            self.xf = 1.0;
        }
        self.cur = Some(Play { clip, t: 0.0, looping, rate, kind });
    }

    /// Whether an overlay one-shot (fidget / talk gesture / reaction) is playing.
    pub fn busy(&self) -> bool {
        self.cur.as_ref().is_some_and(|p| p.kind == 0)
    }

    /// Overlay pose for this frame: (model-space pose, weight over locomotion).
    /// `moving`: the walker walks; `fleeing`: running away; `speed`: m/s.
    pub fn pose(&mut self, set: &SetClips, moving: bool, fleeing: bool, speed: f32, dt: f32, sample: impl Fn(&sr_anim::Anim, f32) -> Vec<Mat4>) -> Option<(Vec<Mat4>, f32)> {
        self.pose_for(set, moving, fleeing, speed, f32::MAX, dt, sample)
    }

    /// npc20: [`Life::pose`] knowing how long the ped will still stand (`stand_left` s): a
    /// one-shot fidget / talk gesture only starts when it ends before the ped walks off, and every
    /// standing clip stops the moment the ped walks (user s20: "plays an animation that
    /// shouldn't be used while they're walking" = a 6 s 'tie shoe' gliding down the sidewalk).
    #[allow(clippy::too_many_arguments)]
    pub fn pose_for(&mut self, set: &SetClips, moving: bool, fleeing: bool, speed: f32, stand_left: f32, dt: f32, sample: impl Fn(&sr_anim::Anim, f32) -> Vec<Mat4>) -> Option<(Vec<Mat4>, f32)> {
        let dt = dt.clamp(0.0, 0.1);
        let kind0 = self.cur.as_ref().map(|p| (p.kind, p.looping));
        self.react_cool = (self.react_cool - dt).max(0.0);
        self.hold = (self.hold - dt).max(0.0);
        let kind = self.cur.as_ref().map(|p| p.kind);
        // play121b STEP121: advance the avoid-person root motion (VERIFIED clip motion track / header total, as melee18).
        if let Some((c, t)) = &mut self.step121 {
            let end = c.duration().max(1e-3);
            let at = |t: f32| -> glam::Vec3 {
                let t = t.clamp(0.0, end);
                c.motion.as_ref().filter(|m| m.pos_times.len() >= 2).and_then(|m| m.position_at(t * sr_anim::TICKS_PER_SECOND)).unwrap_or_else(|| c.root_motion_translation * (t / end))
            };
            let t0 = *t;
            *t += dt;
            let d = at(*t) - at(t0);
            if d.is_finite() && d.length() < 0.5 { self.step121_d += glam::Vec3::new(d.x, 0.0, d.z); }
            if *t >= end || fleeing { self.step121 = None; }
        }
        // Reactions first (any state but fleeing).
        if self.want_react != 0 && !fleeing {
            let r = std::mem::take(&mut self.want_react);
            let c = match r {
                1 => set.avoid_car.clone(),
                2 => set.surprised.clone(),
                3 => set.horrified.clone(),
                5 => set.avoid_person.clone().or_else(|| set.surprised.clone()), // peds35: bumped by the player
                _ => set.wave.clone(),
            };
            if let Some(c) = c {
                self.hold = c.duration().min(3.0);
                if r == 5 && crate::peds::step121_on() { self.step121 = Some((c.clone(), 0.0)); } // play121b STEP121
                self.start(c, false, 1.0, 0);
            }
        } else if fleeing && moving {
            if kind != Some(2) && !set.cower_run.is_empty() {
                let k = self.roll() as usize % set.cower_run.len();
                let (c, s) = set.cower_run[k].clone();
                self.start(c, true, (speed / s.max(0.5)).clamp(0.6, 1.6), 2);
            }
            if let Some(p) = &mut self.cur
                && p.kind == 2
                && let Some((_, s)) = set.cower_run.iter().find(|(c, _)| Arc::ptr_eq(c, &p.clip))
            {
                p.rate = (speed / s.max(0.5)).clamp(0.6, 1.6);
            }
        } else if moving {
            if self.phone_walk && !fleeing && let Some((c, s)) = set.phone_walk.clone() {
                if kind != Some(3) {
                    self.start(c, true, 1.0, 3);
                }
                if let Some(p) = &mut self.cur {
                    p.rate = (speed / s.max(0.4)).clamp(0.6, 1.5);
                }
            } else if matches!(kind, Some(0) | Some(1) | Some(2) | Some(3)) && self.hold <= 0.0 {
                self.cur = None; // fade out (holds the last pose) // npc20: + kind 0 (fidget/talk)
            }
        } else {
            // Standing.
            if matches!(kind, Some(2) | Some(3)) {
                self.cur = None;
            }
            let lp = match self.act {
                Act::Phone => set.phone_stand.clone(),
                Act::Warm => set.warm.clone(),
                Act::Forty => set.forty[0].clone(), // gang176
                Act::Blunt => set.blunt[0].clone(),
                _ => None,
            };
            // gang176: a sip / a puff now and then (special_spawns.xtbl Min / Max_anim_delay 15-30 s), only if he stays long enough
            if matches!(self.act, Act::Forty | Act::Blunt) && kind == Some(1) {
                self.next -= dt;
                let a = if self.act == Act::Forty { &set.forty[1] } else { &set.blunt[1] };
                if self.next <= 0.0 && let Some(a) = a.clone().filter(|a| a.duration() <= stand_left - 0.15) {
                    self.start(a, false, 1.0, 0);
                    self.next = 15.0 + (self.roll() % 1000) as f32 * 0.015;
                    if crate::gang175::item_qa176() != 0 { self.next = 3.0; }
                }
            }
            let kind = self.cur.as_ref().map(|p| p.kind);
            match lp {
                Some(c) => {
                    if !self.cur.as_ref().is_some_and(|p| p.kind == 1 && Arc::ptr_eq(&p.clip, &c)) && kind != Some(0) {
                        self.start(c, true, 1.0, 1);
                    }
                }
                None => {
                    if kind == Some(1) {
                        self.cur = None;
                    }
                    self.next -= dt;
                    if self.cur.is_none() && self.next <= 0.0 {
                        let talk = self.act == Act::Talk && !set.talk.is_empty();
                        let pool = if talk { &set.talk } else { &set.fidget };
                        // npc20: only clips that end before the ped walks off.
                        let fit: Vec<&Clip> = pool.iter().filter(|c| c.duration() <= stand_left - 0.15).collect();
                        if !fit.is_empty() {
                            let c = fit[self.roll() as usize % fit.len()].clone();
                            self.start(c, false, 1.0, 0);
                        }
                        // Talkers gesture with short pauses, standers fidget every few seconds.
                        let r = (self.roll() % 1000) as f32 / 1000.0;
                        self.next = if talk { 0.4 + r * 2.0 } else { 3.0 + r * 7.0 };
                    }
                }
            }
        }
        // npc20: STILWATER_PED_ANIMLOG=1 logs every life-clip transition ('npc20 ANIM').
        let kind1 = self.cur.as_ref().map(|p| (p.kind, p.looping));
        if kind1 != kind0 {
            if anim_log() {
                let d = self.cur.as_ref().map_or(0.0, |p| p.clip.duration());
                log::info!("npc20 ANIM ped {:x} {:?} -> {:?} (kind 0 fidget/talk/react, 1 stand loop, 2 cower run, 3 phone walk) dur {d:.1} moving {moving} speed {speed:.2} stand_left {:.1}", self.pick_seed, kind0, kind1, stand_left.min(99.0));
            }
        }
        if moving && !fleeing && self.cur.as_ref().is_some_and(|p| p.kind == 0 || p.kind == 1) {
            BAD_WALK.fetch_add(1, std::sync::atomic::Ordering::Relaxed); // npc20 metric: standing clip on a walker
        }
        // Advance.
        if let Some(p) = &mut self.cur {
            p.t += dt * p.rate;
            let d = p.clip.duration().max(1e-3);
            if p.looping {
                p.t = p.t.rem_euclid(d);
            } else if p.t >= d {
                self.cur = None;
            }
        }
        let want = if self.cur.is_some() { 1.0 } else { 0.0 };
        self.w = if want > self.w { (self.w + dt / BLEND).min(1.0) } else { (self.w - dt / BLEND).max(0.0) };
        if self.w <= 0.001 {
            self.last.clear();
            self.from.clear();
            return None;
        }
        let mut g = match &self.cur {
            Some(p) => sample(&p.clip, p.t.min(p.clip.duration())),
            None if !self.last.is_empty() => self.last.clone(),
            None => return None,
        };
        if self.xf < 1.0 {
            self.xf = (self.xf + dt / XFADE).min(1.0);
            if self.from.len() == g.len() {
                let s = self.xf * self.xf * (3.0 - 2.0 * self.xf);
                g = crate::entities::blend_global(&self.from, &g, s);
            }
        }
        self.last = g.clone();
        let w = self.w * self.w * (3.0 - 2.0 * self.w);
        Some((g, w))
    }
}

#[cfg(test)]
mod pedai53_tests {
    /// pedai53: U4 - SR2 ambient locomotion clips: duration + root-motion speed (m/s) per state,
    /// into _engine_scratch/s53/pedai53/sr2_loco.txt. Needs the SR2 install.
    #[test]
    #[ignore]
    fn pedai53_dump_sr2_loco() {
        use sr_anim::sr2_pose::{Sr2PedClips, Sr2PedState};
        let Some(dir) = sr_formats::sr2_vpp::find_sr2_install() else { eprintln!("no SR2 install"); return };
        let vpp = sr_formats::sr2_vpp::Sr2Vpp::open(dir.join("anims.vpp_pc")).expect("anims.vpp_pc");
        let rig = crate::sr2_peds::load_rig2().expect("rig");
        let mut get = |n: &str| vpp.find(&format!("{n}.anim_pc")).and_then(|e| vpp.read(e).ok());
        let mut out = String::new();
        for female in [false, true] {
            let set = Sr2PedClips::load(&rig, female, &mut get);
            for s in Sr2PedState::ALL {
                for c in set.clips.get(&s).map(|v| v.as_slice()).unwrap_or(&[]) {
                    out += &format!("female {female} {s:?} {} dur {:.3} root_speed {:.3} rm {:?}\n", c.name, c.duration(), c.root_speed, c.anim.root_motion_translation);
                }
            }
            for v in [0.5f32, 1.0, 1.4, 2.0, 3.0, 3.6, 4.5, 6.0] {
                out += &format!("female {female} state_for_speed({v}, flee=false) {:?} flee=true {:?}\n", set.state_for_speed(v, false), set.state_for_speed(v, true));
            }
        }
        // SR1 GML1/GFL1 locomotion (anims vpp of SR1 is not here; runtime log pedanim53 covers SR1)
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../_engine_scratch/s53/pedai53/sr2_loco.txt");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        std::fs::write(&p, out).expect("write");
        eprintln!("wrote {p:?}");
    }
}
