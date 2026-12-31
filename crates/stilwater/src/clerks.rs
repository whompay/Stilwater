// SPDX-License-Identifier: Apache-2.0
//! shops27: retail store clerks (user s27 item 2: "make shopworkers appear in store and work
//! as the real game").
//!
//! - **Who / where** (VERIFIED data): `shops_sr_city.xtbl` `Shop.Clerk` names a `$Human` of
//!   `shops_sr_city.cts` (`Char type` + `+Variant` + `Start nav`), e.g. the Saint's Row
//!   Friendly Fire clerk = `PD_X_M_MiddleAge-03#SaintsRowGunStore` at `shops_sr_city_$nav009`.
//!   49 shops have one. Resolved in [`crate::shops::load_catalog`] ([`crate::shops::ClerkSpec`]).
//! - **Idle**: the anim set's stand loop (people14 idle variants), turning a little towards
//!   the player when he is close (GUESSED limit 70 deg).
//! - **Greeting**: the set's `idle Greet` clip (PML1/PFL1 tables, VERIFIED names) once when the
//!   player walks up (5 m) and again when the store menu opens.
//! - **Hold-up**: aiming a gun at the clerk (12 m) -> `trans Stand to Surrender` -> `surrender`
//!   loop (VERIFIED clip ids in PML1/PFL1/GML1); after 2.5 s the reward of the shop's
//!   `Hold_Up_Reward` (Safe / No_Safe `Min_Cash`..`Max_Cash`, Safe `Items`, VERIFIED) is paid
//!   and the police get a `Robbery` notoriety event (sr-gameplay retail event). The store is
//!   closed until the player has left (80 m). Timings GUESSED.
//! - **Shot**: the clerk is a combat target (id range [`ID_BASE`]); killed -> retail death
//!   fall clip, store closed until the player has left.
//! `STILWATER_CLERKS=0` = no clerks (old).

use crate::entities::{Anim, GpuChar, LoadedChar, advance_global, blend_global, load_char, palette_of, upload_char};
use crate::shops::ClerkSpec;
use glam::{Mat4, Quat, Vec3};
use sr_character::Locomotion;
use sr_render::{EntityInstance, FlyCamera, Renderer};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Combat target ids of clerks: `ID_BASE + spec index` (between the mission NPC ids
/// `1 << 48 ..` and the police ids `(1 << 48) + (1 << 40)`).
pub const ID_BASE: u64 = (1 << 48) + (1 << 36);
/// Clerks spawn within this distance of the player (m) and go away beyond `DESPAWN`.
const SPAWN: f32 = 60.0;
const DESPAWN: f32 = 90.0;
/// A held-up / dead store reopens once the player is this far away (GUESSED).
const REOPEN: f32 = 80.0;
/// Aim range for a hold-up (GUESSED) and the clerk's aim radius around the chest.
const HOLDUP_RANGE: f32 = 12.0;
const AIM_RADIUS: f32 = 0.7;
/// Seconds of surrender before the cash comes out (GUESSED).
const PAY_AFTER: f32 = 2.5;
/// Player within this distance -> the clerk greets once (GUESSED).
const GREET_DIST: f32 = 6.0;

pub fn enabled() -> bool { if crate::envc146::on() { static C146: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); return *C146.get_or_init(enabled_raw146); } enabled_raw146() } // cpu146 ENVCACHE146: env read once (was every call)
fn enabled_raw146() -> bool {
    std::env::var("STILWATER_CLERKS").as_deref() != Ok("0")
}

/// Extra clips of one anim set (retail `<set>.xtbl` State/Action ids).
#[derive(Default)]
pub(crate) struct ClerkClips {
    greet: Option<sr_anim::Anim>,
    to_surrender: Option<sr_anim::Anim>,
    surrender: Option<sr_anim::Anim>,
    cower: Option<sr_anim::Anim>,
    death: Option<sr_anim::Anim>,
}

struct Model {
    gpu: GpuChar,
    clips: ClerkClips,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Idle,
    Greet,
    ToSurrender,
    Surrender,
    Cower,
    Dead,
}

struct Live {
    spec: usize,
    feet: Vec3,
    home_yaw: f32,
    yaw: f32,
    anim: Anim,
    mode: Mode,
    t: f32,
    greeted: bool,
    paid: bool,
    palette: Vec<Mat4>,
    age: f32,
}

/// What happened this frame (the caller shows messages / closes the menu).
#[derive(Default, Debug)]
pub struct ClerkEvents {
    pub messages: Vec<String>,
}

type LoadMsg = (String, Option<Box<(LoadedChar, ClerkClips)>>);

#[derive(Default)]
pub struct Clerks {
    packs_dir: Option<PathBuf>,
    tx: Option<Sender<String>>,
    rx: Option<Receiver<LoadMsg>>,
    models: HashMap<String, Model>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    live: Vec<Live>,
    /// Spec indices of held-up / killed clerks (store closed) until the player leaves.
    closed: HashSet<usize>,
    log_t: f32,
    on: bool,
    /// QA: `STILWATER_CLERK_QA_HOLDUP=<s>` = the nearest clerk counts as aimed at from <s> s
    /// after it spawned (hold-up screenshots without mouse input).
    qa_holdup: Option<f32>,
}

/// `(id lower-case, clip)` of a set's State/Action entries, own set first, then parents
/// (`Parent_Skeleton`), then GML1 (same walk as ped_life.rs).
fn set_ids(tables: &sr_tables::TableSet, set: &str) -> Vec<(String, String)> {
    fn visit(e: &sr_tables::Element, out: &mut Vec<(String, String)>) {
        if e.name.eq_ignore_ascii_case("State") || e.name.eq_ignore_ascii_case("Action") {
            if let (Some(id), Some(f)) = (e.text_at("ID"), e.text_at("Animation/Filename")) {
                let id = id.trim().to_ascii_lowercase();
                let clip = f.trim().to_ascii_lowercase().trim_end_matches(".animx").to_string();
                if !out.iter().any(|(i, _)| *i == id) {
                    out.push((id, clip));
                }
            }
            return;
        }
        for c in &e.children {
            visit(c, out);
        }
    }
    let mut out = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    let mut s = set.trim().to_string();
    while !s.is_empty() && seen.len() < 8 && !seen.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
        seen.push(s.clone());
        let Ok(t) = tables.get(&s) else { break };
        let Some(rec) = t.records().first() else { break };
        visit(rec, &mut out);
        s = rec.text_at("Parent_Skeleton").unwrap_or("").trim().to_string();
    }
    if !seen.iter().any(|x| x.eq_ignore_ascii_case("GML1"))
        && let Ok(t) = tables.get("GML1")
        && let Some(rec) = t.records().first()
    {
        visit(rec, &mut out);
    }
    out
}

fn load_clips(assets: &sr_character::Assets, set: &str) -> ClerkClips {
    let ids = set_ids(&assets.tables, set);
    let get = |want: &[&str]| -> Option<sr_anim::Anim> {
        want.iter().find_map(|w| ids.iter().find(|(i, _)| i == w).and_then(|(_, c)| assets.anim(c).ok()).filter(|a| a.duration() > 0.1))
    };
    ClerkClips {
        greet: get(&["idle greet", "react wave"]),
        to_surrender: get(&["trans stand to surrender"]),
        surrender: get(&["surrender"]),
        cower: get(&["cower stand", "cower talk"]),
        death: crate::combat::DEATH_CLIPS.iter().find_map(|n| assets.anim(n).ok()),
    }
}

fn loader(dir: PathBuf, rx: Receiver<String>, tx: Sender<LoadMsg>) {
    let packs = match sr_formats::vpp::PackSet::open_dir(&dir) {
        Ok(p) => std::sync::Arc::new(p),
        Err(e) => {
            log::error!("clerks: cannot open {}: {e}", dir.display());
            return;
        }
    };
    let assets = sr_character::Assets::from_packset(packs);
    while let Ok(preset) = rx.recv() {
        let msg = match load_char(&assets, &preset) {
            Ok(mut c) => {
                c.prebuild_textures();
                let clips = load_clips(&assets, &c.ch.anim_set);
                (preset, Some(Box::new((c, clips))))
            }
            Err(e) => {
                log::warn!("clerks: {preset}: {e}");
                (preset, None)
            }
        };
        if tx.send(msg).is_err() {
            return;
        }
    }
}

fn ray_point_dist(o: Vec3, d: Vec3, p: Vec3) -> (f32, f32) {
    let along = (p - o).dot(d);
    (along, (o + d * along.max(0.0) - p).length())
}

fn wrap(a: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    (a + std::f32::consts::PI).rem_euclid(tau) - std::f32::consts::PI
}

impl Clerks {
    pub fn new(packs_dir: Option<PathBuf>) -> Self {
        Self { packs_dir, on: enabled(), qa_holdup: std::env::var("STILWATER_CLERK_QA_HOLDUP").ok().and_then(|v| v.trim().parse().ok()), ..Default::default() }
    }

    fn request(&mut self, preset: &str) {
        if self.models.contains_key(preset) || self.pending.contains(preset) || self.failed.contains(preset) {
            return;
        }
        if self.tx.is_none() {
            let Some(dir) = self.packs_dir.clone() else { return };
            let (tx, rx) = channel();
            let (btx, brx) = channel();
            std::thread::Builder::new().name("clerks".into()).spawn(move || loader(dir, rx, btx)).ok();
            self.tx = Some(tx);
            self.rx = Some(brx);
        }
        if let Some(tx) = &self.tx
            && tx.send(preset.to_string()).is_ok()
        {
            self.pending.insert(preset.to_string());
        }
    }

    /// Store of this spec closed (held up / clerk dead)?
    /// peds35: feet of the live (not dead) clerks: solid to the player.
    pub fn feet35(&self) -> Vec<Vec3> {
        self.live.iter().filter(|l| l.mode != Mode::Dead).map(|l| l.feet).collect()
    }

    pub fn closed(&self, spec: usize) -> bool {
        self.closed.contains(&spec)
    }

    /// The menu of this spec's store just opened: the clerk greets.
    pub fn greet(&mut self, spec: usize) {
        if let Some(l) = self.live.iter_mut().find(|l| l.spec == spec && l.mode == Mode::Idle) {
            l.mode = Mode::Greet;
            l.t = 0.0;
        }
    }

    /// One frame, after combat (hits of this frame are taken here).
    #[allow(clippy::too_many_arguments)]
    pub fn update(&mut self, dt: f32, specs: &[ClerkSpec], player: &crate::player::Player, camera: &FlyCamera, combat: &mut crate::combat::Combat, renderer: &mut Renderer) -> ClerkEvents {
        let mut ev = ClerkEvents::default();
        if !self.on || specs.is_empty() {
            return ev;
        }
        // Uploads.
        if let Some(rx) = &self.rx {
            while let Ok((preset, m)) = rx.try_recv() {
                self.pending.remove(&preset);
                match m {
                    Some(b) => {
                        let (c, clips) = *b;
                        if let Some(gpu) = upload_char(renderer, c) {
                            log::info!("clerks: {preset} ready");
                            self.models.insert(preset, Model { gpu, clips });
                        } else {
                            self.failed.insert(preset);
                        }
                    }
                    None => {
                        self.failed.insert(preset);
                    }
                }
            }
        }
        let ppos = player.position();
        // Reopen stores the player left.
        self.closed.retain(|&i| specs.get(i).is_some_and(|s| (s.pos - ppos).length() < REOPEN));
        // Spawn / despawn.
        self.live.retain(|l| specs.get(l.spec).is_some_and(|s| (s.pos - ppos).length() < DESPAWN));
        for (i, s) in specs.iter().enumerate() {
            if (s.pos - ppos).length() > SPAWN || self.live.iter().any(|l| l.spec == i) {
                continue;
            }
            if !self.models.contains_key(&s.preset) {
                self.request(&s.preset);
                continue;
            }
            let feet = player.ground_at(s.pos + Vec3::Y * 0.5).filter(|y| (y - s.pos.y).abs() < 1.5).map_or(s.pos, |y| Vec3::new(s.pos.x, y, s.pos.z));
            let dead = self.closed.contains(&i);
            log::info!("clerks: spawn {} ({}) at {feet:.1} yaw {:.0}", s.shop, s.preset, s.yaw.to_degrees());
            self.live.push(Live {
                spec: i,
                feet,
                home_yaw: s.yaw,
                yaw: s.yaw,
                anim: Anim::new(Locomotion::Idle, i as f32 * 0.31),
                mode: if dead { Mode::Cower } else { Mode::Idle },
                t: 0.0,
                greeted: false,
                paid: dead,
                palette: Vec::new(),
                age: 0.0,
            });
        }
        // Hits from this frame's shooting.
        let hits = std::mem::take(&mut combat.extra_hits);
        let (mine, rest): (Vec<_>, Vec<_>) = hits.into_iter().partition(|(id, _)| (ID_BASE..ID_BASE + 4096).contains(id));
        combat.extra_hits = rest;
        for (id, killed) in mine {
            let spec = (id - ID_BASE) as usize;
            if let Some(l) = self.live.iter_mut().find(|l| l.spec == spec) {
                if killed && l.mode != Mode::Dead {
                    l.mode = Mode::Dead;
                    l.t = 0.0;
                    self.closed.insert(spec);
                    log::info!("clerks: {} clerk killed", specs[spec].shop);
                } else if !killed && !matches!(l.mode, Mode::Dead | Mode::Surrender | Mode::ToSurrender) {
                    l.mode = Mode::Cower;
                    l.t = 0.0;
                    self.closed.insert(spec);
                }
            }
        }
        // Hold-up aim: a gun up and pointed at the clerk.
        let gun_up = combat.ctl.aiming && combat.ctl.inventory.current().is_some_and(|s| !s.state.weapon.is_melee());
        let (co, cd) = (camera.pos, camera.forward());
        let walking = player.active && !player.in_vehicle();
        let now = combat.ctl.now;
        let qa_target = self.qa_holdup.and_then(|_| self.live.iter().min_by(|a, b| (a.feet - ppos).length().total_cmp(&(b.feet - ppos).length())).map(|l| l.spec));
        let qa_after = self.qa_holdup.unwrap_or(f32::MAX);
        for l in &mut self.live {
            let s = &specs[l.spec];
            let Some(m) = self.models.get(&s.preset) else { continue };
            l.t += dt;
            let to_p = ppos - l.feet;
            let dist = Vec3::new(to_p.x, 0.0, to_p.z).length();
            let chest = l.feet + Vec3::Y * 1.3;
            let aimed = walking && gun_up && dist < HOLDUP_RANGE && {
                let (along, off) = ray_point_dist(co, cd, chest);
                along > 0.0 && off < AIM_RADIUS
            } || (qa_target == Some(l.spec) && l.age > qa_after);
            l.age += dt;
            match l.mode {
                Mode::Idle | Mode::Greet if aimed => {
                    l.mode = if m.clips.to_surrender.is_some() { Mode::ToSurrender } else { Mode::Surrender };
                    l.t = 0.0;
                    self.closed.insert(l.spec);
                    log::info!("clerks: hold-up at {}", s.shop);
                }
                Mode::Idle if walking && !l.greeted && dist < GREET_DIST => {
                    l.greeted = true;
                    l.mode = Mode::Greet;
                    l.t = 0.0;
                }
                Mode::Greet if l.t > m.clips.greet.as_ref().map_or(0.0, |a| a.duration()) => {
                    l.mode = Mode::Idle;
                    l.t = 0.0;
                }
                Mode::ToSurrender if l.t > m.clips.to_surrender.as_ref().map_or(0.0, |a| a.duration()) => {
                    l.mode = Mode::Surrender;
                    l.t = 0.0;
                }
                Mode::Surrender => {
                    if !l.paid && l.t > PAY_AFTER {
                        l.paid = true;
                        let span = (s.max_cash - s.min_cash).max(0) as u64;
                        let seed = (now.to_bits() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 33;
                        let cash = s.min_cash + if span > 0 { (seed % (span + 1)) as i64 } else { 0 };
                        combat.ctl.wallet.add(cash);
                        let mut msg = format!("{} robbed: +${cash}", s.shop);
                        for item in &s.items {
                            if combat.give_weapon(item, 30, false).is_some() {
                                msg.push_str(&format!(" + {}", item.replace('_', " ")));
                            }
                        }
                        combat.ctl.notoriety.add_event(sr_gameplay::Faction::Police, sr_gameplay::NotorietyEvent::Robbery, now);
                        log::info!("clerks: {msg}");
                        ev.messages.push(msg);
                    }
                    // Stays with the hands up while the gun is on him, then cowers.
                    if l.paid && !aimed && l.t > PAY_AFTER + 2.0 {
                        l.mode = Mode::Cower;
                        l.t = 0.0;
                    }
                }
                _ => {}
            }
            // Facing: towards the player when close (limited around the counter facing).
            if l.mode != Mode::Dead {
                let want = if dist < 9.0 && dist > 0.3 { l.home_yaw + wrap(to_p.x.atan2(to_p.z) - l.home_yaw).clamp(-1.2, 1.2) } else { l.home_yaw };
                let d = wrap(want - l.yaw);
                l.yaw += d.clamp(-2.5 * dt, 2.5 * dt);
            }
            // Pose.
            let c = &m.gpu;
            let one_shot = |a: &Option<sr_anim::Anim>, t: f32, looped: bool| -> Option<Vec<Mat4>> {
                let a = a.as_ref()?;
                let d = a.duration().max(0.05);
                Some(a.sample(&c.ch.rig, if looped { t.rem_euclid(d) } else { t.min(d) }))
            };
            let stand = advance_global(c, &mut l.anim, Locomotion::Idle, 0.0, dt);
            let global = match l.mode {
                Mode::Idle => stand,
                Mode::Greet => match one_shot(&m.clips.greet, l.t, false) {
                    Some(p) if p.len() == stand.len() => {
                        let d = m.clips.greet.as_ref().map_or(1.0, |a| a.duration());
                        let w = (l.t / 0.25).min((d - l.t) / 0.25).clamp(0.0, 1.0);
                        blend_global(&stand, &p, w)
                    }
                    _ => stand,
                },
                Mode::ToSurrender => one_shot(&m.clips.to_surrender, l.t, false).filter(|p| p.len() == stand.len()).unwrap_or(stand),
                Mode::Surrender => one_shot(&m.clips.surrender, l.t, true).filter(|p| p.len() == stand.len()).unwrap_or(stand),
                Mode::Cower => one_shot(&m.clips.cower, l.t, true).or_else(|| one_shot(&m.clips.surrender, l.t, true)).filter(|p| p.len() == stand.len()).unwrap_or(stand),
                Mode::Dead => one_shot(&m.clips.death, l.t, false).filter(|p| p.len() == stand.len()).unwrap_or(stand),
            };
            l.palette = palette_of(c, &global);
        }
        // Combat targets (living clerks).
        combat.extra_targets.retain(|t| !(ID_BASE..ID_BASE + 4096).contains(&t.id));
        for l in &self.live {
            if l.mode != Mode::Dead {
                combat.extra_targets.push(crate::peds::PedView { id: ID_BASE + l.spec as u64, feet: l.feet, alive: true, preset: specs[l.spec].preset.clone() });
            }
        }
        self.log_t += dt;
        if self.log_t > 5.0 && !self.live.is_empty() {
            self.log_t = 0.0;
            let v: Vec<String> = self.live.iter().map(|l| format!("{} {:?} {:.0}m", specs[l.spec].shop, l.mode, (l.feet - ppos).length())).collect();
            log::info!("clerks: live {}", v.join(", "));
        }
        ev
    }

    pub fn instances(&self, specs: &[ClerkSpec]) -> Vec<EntityInstance<'_>> {
        let mut out = Vec::new();
        for l in &self.live {
            let Some(s) = specs.get(l.spec) else { continue };
            let Some(m) = self.models.get(&s.preset) else { continue };
            if l.palette.is_empty() {
                continue;
            }
            let t = Mat4::from_rotation_translation(Quat::from_rotation_y(l.yaw), l.feet);
            for model in &m.gpu.models {
                out.push(EntityInstance { model, transform: t, palette: Some(&l.palette), paint: [1.0; 3] });
            }
        }
        out
    }
}
