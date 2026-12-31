// SPDX-License-Identifier: Apache-2.0
//! alley163 (USER s163: "make it feel alive, so other people bowling, maybe just some people chilling in the bowling alley,
//! playing arcade machines or sitting at the tables. also employees at the counters"): the Gutter Ball Lanes crowd.
//! Child module of bowl161_app (uses its lane simulation, body clips and sounds).
//!
//! - Bowlers: three lanes have a bowler who plays real games (same simulation, walk-up + toss clips, ball in the hand,
//!   sidesteps, pins + ball drawn, sounds quieter). The player cannot start on their lanes ("taken").
//! - Everyone else plays retail SR1 clips in place, cycling 2-3 of them: booth watchers, table guests (eating / drinking /
//!   reading the paper), a woman on a snack bar stool, arcade + pinball players (retail 'stand at the bar' pose = hands on
//!   the control panel), two people talking by the pool tables, a smoker on the back bench, a man leaning on the wall,
//!   two employees (front desk, snack bar) with greet-ish talk clips.
//! - Spots, facings, seat lifts and presets are GUESSED from the furn.py / interior.py layout (local X width, -X = main road,
//!   Y depth, -Y = front); clip names VERIFIED present in preload.vpp.
//! - alley163b (USER: "they should all still be damageable"): combat targets like the store clerks (ids ID_BASE163 + spot,
//!   health from the preset's ped stats); killed = retail death fall clip, lies there until the player leaves; a hit or the
//!   player shooting in / near the alley = everybody else cowers (retail pml1/pfl1_bs_cw), bowlers stop.
//! - Solid to the player, spawned within 45 m of the alley, gone (and reset) beyond 70 m.
//! STILWATER_ALLEY163=0 = empty alley (s162).
use super::{CX, CZ, Calib, Game, Phase, WALK_T, Y0};
use crate::entities::{Anim, GpuChar, LoadedChar, advance_global, blend_global, load_char, palette_of, upload_char};
use glam::{Mat4, Quat, Vec3};
use sr_character::Locomotion;
use sr_render::{EntityInstance, Renderer};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

pub(in crate::app) fn on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_ALLEY163").map_or(true, |v| v.trim() != "0")) && crate::mods175::feature("bowling") // mods175
}

/// alley166 (#301 USER s165: seated people sit in the air / on the booth backrests): STILWATER_SEAT166=0 = old spawn height
/// (top-down probe, which lands on the furniture collision tops once that is loaded) + old pinball / stool numbers.
fn seat166() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_SEAT166").map_or(true, |v| v.trim() != "0"))
}

/// alley166 (#295 USER s165: fleeing people run through walls): STILWATER_FLEE166=0 = old flee routes (aisle guesses through the
/// booths / ball racks / tables) and the old outside first leg (any sidewalk point, straight line, also through walls).
fn flee166() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("STILWATER_FLEE166").map_or(true, |v| v.trim() != "0"))
}

/// Combat target ids: ID_BASE163 + spot index (between the clerks' and the police ids).
pub(in crate::app) const ID_BASE163: u64 = (1 << 48) + (1 << 37);
const SPAWN: f32 = 45.0;
const DESPAWN: f32 = 70.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// plays games on this lane (0-based)
    Bowler(usize),
    /// cycles its clips in place
    Pose,
}

struct Spec {
    preset: &'static str,
    kind: Kind,
    /// local (X, Y) of the feet
    at: (f32, f32),
    /// local facing direction (X, Y)
    face: (f32, f32),
    /// clips to cycle (first one that loads per entry; female presets try pfl1_ names first)
    clips: &'static [&'static str],
    /// raise the body (m): seats higher than the clip's own seat
    lift: f32,
    what: &'static str,
}

fn xc(i: usize) -> f32 {
    super::LXA + super::PITCH / 2.0 + i as f32 * super::PITCH
}
fn xpair(p: usize) -> f32 {
    (xc(2 * p) + xc(2 * p + 1)) / 2.0
}

const TALK_M: &[&str] = &["gml1_bs_sd_talk_cnf", "gml1_bs_sd", "gml1_bs_sd_talk_yes", "gml1_bs_sd_talk_lng", "gml1_bs_sd", "gml1_bs_sd_talk_dno"];
const TALK_F: &[&str] = &["pfl1_bs_sd_talk_cnf", "pfl1_bs_sd", "pfl1_bs_sd_talk_sub", "pfl1_bs_sd"];
const PANEL: &[&str] = &["pml1_br_sd", "pml1_br_talka", "pml1_br_sd"];
const COUNTER: &[&str] = &["pml1_br_sd", "pml1_br_talka", "pml1_br_sd", "pml1_br_drink"];

fn specs() -> Vec<Spec> {
    let p = |x: f32, y: f32| (x, y);
    vec![
        // ---- bowlers (male: the bowling clips are GML1)
        Spec { preset: "PD_X_M_GenericYoung-01", kind: Kind::Bowler(1), at: p(xc(1), 0.0), face: (0.0, 1.0), clips: &[], lift: 0.0, what: "bowler lane 2" },
        Spec { preset: "PD_X_M_MiddleAge-01", kind: Kind::Bowler(4), at: p(xc(4), 0.0), face: (0.0, 1.0), clips: &[], lift: 0.0, what: "bowler lane 5" },
        Spec { preset: "PD_X_M_Poor-01", kind: Kind::Bowler(6), at: p(xc(6), 0.0), face: (0.0, 1.0), clips: &[], lift: 0.0, what: "bowler lane 7" },
        // ---- their friends in the booths (booth per lane pair at Y -4.5, open toward the lanes)
        Spec { preset: "PD_X_F_GenericYoung-02", kind: Kind::Pose, at: p(xpair(0) + 0.25, -5.3), face: (0.0, 1.0), clips: &["pfl1_bs_st_eat", "gml1_bs_st"], lift: 0.0, what: "booth 1-2" },
        Spec { preset: "PD_X_M_PoorHeavy-01#DowntownRedLightTatooParlor", kind: Kind::Pose, at: p(xpair(2) - 0.3, -5.3), face: (0.0, 1.0), clips: &["gml1_bs_st_drink", "pml1_bs_st", "gml1_bs_st_drink"], lift: 0.0, what: "booth 5-6" },
        Spec { preset: "PD_X_F_MiddleAge-01", kind: Kind::Pose, at: p(xpair(3) + 0.3, -5.3), face: (0.0, 1.0), clips: &["gml1_bs_st", "pfl1_bs_st_eat"], lift: 0.0, what: "booth 7-8" },
        // ---- snack tables (front-left concourse, chairs 0.82 m from the table centre)
        Spec { preset: "PD_X_F_BusinessWoman-01", kind: Kind::Pose, at: chair(-10.7, -9.3, 200.0), face: chair_face(200.0), clips: &["pfl1_bs_st_eat"], lift: 0.0, what: "table 1 eating" },
        Spec { preset: "PD_X_M_MiddleAge-01#White", kind: Kind::Pose, at: chair(-10.7, -9.3, 330.0), face: chair_face(330.0), clips: &["gml1_bs_st_drink", "pml1_bs_st"], lift: 0.0, what: "table 1 drinking" },
        Spec { preset: "PD_X_M_BusinessMan-01#WRSuburbsPlasticSurgery", kind: Kind::Pose, at: chair(-8.9, -5.6, 105.0), face: chair_face(105.0), clips: &["pml1_bs_st_rdppr"], lift: 0.0, what: "table 3 paper" },
        // ---- snack bar: a woman on a stool, the employee behind the counter
        // alley166: stool collision top 0.79 m (bowling_furn.swcol), pfl1_bs_stool pelvis 0.14 m over the root -> lift 0.73 = pelvis 8 cm over the seat (was 0.6)
        Spec { preset: "pd_x_f_genericyoung-01#DowntownGunStore", kind: Kind::Pose, at: p(-9.15, 2.0), face: (-1.0, 0.0), clips: &["pfl1_bs_stool"], lift: if seat166() { 0.73 } else { 0.6 }, what: "snack bar stool" },
        Spec { preset: "PD_X_F_MiddleAge-01#SRBrownBaggersLiqourStore", kind: Kind::Pose, at: p(-11.1, 3.0), face: (1.0, 0.0), clips: COUNTER, lift: 0.0, what: "snack bar employee" },
        // ---- front desk employee (behind counter_large at X 9.8, facing the concourse = local -X)
        Spec { preset: "PD_X_M_MiddleAge-02#TruckyardChinatownCarMechanic", kind: Kind::Pose, at: p(10.75, -11.25), face: (-1.0, 0.0), clips: COUNTER, lift: 0.0, what: "front desk employee" },
        // ---- arcade cabinets on the lounge left wall (face local +X) + pinball right of the doors (face +Y)
        Spec { preset: "PD_X_M_GenericYoung-01", kind: Kind::Pose, at: p(-13.3, 9.9), face: (-1.0, 0.0), clips: PANEL, lift: 0.0, what: "arcade 1" },
        Spec { preset: "PD_X_F_GenericYoung-02", kind: Kind::Pose, at: p(-13.3, 12.2), face: (-1.0, 0.0), clips: PANEL, lift: 0.0, what: "arcade 3" },
        // alley166 (USER: pinball player stands inside the cabinet): cabinet collision Y -15.15..-13.14 -> feet 0.36 m in front of it (was -13.45)
        Spec { preset: "PD_X_M_Poor-01", kind: Kind::Pose, at: p(3.75, if seat166() { -12.78 } else { -13.45 }), face: (0.0, -1.0), clips: PANEL, lift: 0.0, what: "pinball" },
        // ---- chilling: two talking by the pool tables, a smoker on the back bench, a man leaning on the walkway wall
        Spec { preset: "PD_X_M_MiddleAge-01", kind: Kind::Pose, at: p(-6.2, 11.7), face: (0.25, 1.0), clips: TALK_M, lift: 0.0, what: "pool talk A" },
        Spec { preset: "PD_X_F_MiddleAge-01", kind: Kind::Pose, at: p(-5.9, 12.95), face: (-0.25, -1.0), clips: TALK_F, lift: 0.0, what: "pool talk B" },
        Spec { preset: "PD_X_M_PoorHeavy-01#DowntownRedLightTatooParlor", kind: Kind::Pose, at: p(-11.4, 17.95), face: (0.0, -1.0), clips: &["gml1_bs_st_smoke", "pml1_bs_st"], lift: 0.0, what: "back bench smoker" },
        Spec { preset: "PD_X_M_GenericYoung-01", kind: Kind::Pose, at: p(14.35, 4.6), face: (-1.0, 0.0), clips: &["gml1_bs_ln"], lift: 0.0, what: "wall leaner" },
    ]
}

/// alley166: seat cushion height over the floor (m) under a seated spot, measured in bowling_furn.swpm (upward faces):
/// booth_sc x0.85 0.385, ChairRestrntA108 0.43, airport bench 0.45, bar stool 0.79 (VERIFIED in the mesh).
fn seat_h166(what: &str) -> Option<f32> {
    if what.starts_with("booth") {
        Some(0.385)
    } else if what.starts_with("table") {
        Some(0.43)
    } else if what.contains("bench") {
        Some(0.45)
    } else if what.contains("stool") {
        Some(0.79)
    } else {
        None
    }
}
/// alley166: pelvis bone over the cushion when seated (GUESSED, SR1 rig hip joint ~ thigh thickness).
const PELVIS_OVER_SEAT166: f32 = 0.08;

fn chair(tx: f32, ty: f32, a: f32) -> (f32, f32) {
    let r = a.to_radians();
    (tx + r.cos() * 0.82, ty + r.sin() * 0.82)
}
fn chair_face(a: f32) -> (f32, f32) {
    let r = a.to_radians();
    (-r.cos(), -r.sin())
}
/// local (X, Y) -> engine (x, z)
fn eng2(p: (f32, f32)) -> (f32, f32) {
    (CX - p.0, CZ + p.1)
}
/// local facing -> engine yaw (model faces +z at yaw 0)
fn yaw_of(f: (f32, f32)) -> f32 {
    (-f.0).atan2(f.1)
}

type LoadMsg = (String, Option<Box<LoadedChar>>);

struct Bowler {
    game: Game,
    calib: Option<Calib>,
    wait: f32,
    target_u: f32,
    roll: Option<stilwater_audio::VoiceId>,
    hand: Option<Vec3>,
    ball_xf: Option<Mat4>,
    seed: u32,
    /// 0..1 how good (GUESSED spread)
    skill: f32,
}

struct Npc {
    spec: usize,
    feet: Vec3,
    yaw: f32,
    anim: Anim,
    /// (clip index in spec.clips, time in it, loops left)
    cur: (usize, f32, u32),
    from: Option<(Vec<Mat4>, f32)>,
    last: Vec<Mat4>,
    palette: Vec<Mat4>,
    bowler: Option<Bowler>,
    idle_t: f32,
    transform: Mat4,
    /// seated clips: the feet were moved so the hips sit on the seat spot
    centred: bool,
    /// per clip of the spot: (hips in rig space at t 0, faces -z, seated)
    seat: Vec<Option<(Vec3, bool, bool)>>,
    /// alley163b: the spot on the floor where the body is (seated: under the hips) = combat target / solid feet
    body_at: Vec3,
    mode: Mode,
    mt: f32,
    /// alley163c: flee waypoints (engine) and the next one
    route: Vec<Vec3>,
    wp: usize,
    /// alley163d: own running speed, sidewalk legs run so far, cower first then run at this mode time
    speed: f32,
    legs: u8,
    flee_at: Option<f32>,
    /// sidewalk route searches that came back empty (per-frame nav budget): keep running straight and retry
    tries: u16,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Mode {
    Live,
    /// counter staff: duck where they stand
    Cower,
    /// alley163c (USER: "not a single person tries to run away"): get up and run out of the front doors
    Flee,
    /// fled outside: not drawn any more (back when the player comes again after leaving)
    Gone,
    Dead,
}

/// alley163c: running speed (m/s, GUESSED SR1 civilian flee run).
const FLEE_V: f32 = 4.2;

/// alley163c: panic: counter staff duck (cower), everybody else gets up and runs out after `delay` s.
fn start_panic(n: &mut Npc, s: &Spec, delay: f32, hesitate: Option<f32>) {
    if s.what.contains("employee") {
        n.mode = Mode::Cower;
        n.mt = -delay;
        return;
    }
    if let Some(h) = hesitate {
        n.mode = Mode::Cower;
        n.mt = -delay;
        n.flee_at = Some(h);
        return;
    }
    n.legs = 0;
    n.mode = Mode::Flee;
    n.mt = -delay;
    n.wp = 0;
    let y = n.body_at.y;
    let mut r: Vec<(f32, f32)> = flee_route(s);
    let last = r.last().copied().unwrap_or(s.at);
    let ex = if last.0 < 0.0 { -1.1 } else { 1.1 }; // left / right door leaf
    r.extend([(ex, -9.0), (ex, -14.8), (ex, -19.5)]);
    n.route = r.into_iter().map(|p| Vec3::new(CX - p.0, y, CZ + p.1)).collect();
    // a seated / bowling body starts from where its hips are
    n.yaw = n.yaw.rem_euclid(std::f32::consts::TAU);
}

/// alley163c: flee route (local X, Y) from a spot to the concourse; the common tail (front doors, outside) is added.
/// Aisles GUESSED from the furniture layout: gaps between the booths (X -3.9, 0.3, 4.0, 7.7, 12.5), the lounge aisle X -5
/// (right of the snack tables / pool tables), the pool-table gap Y 12.55, the right walkway X 13.
fn flee_route(s: &Spec) -> Vec<(f32, f32)> {
    if flee166() {
        return flee_route166(s);
    }
    const GAPS: [f32; 5] = [-3.9, 0.3, 4.0, 7.7, 12.5];
    let gap = |x: f32| GAPS.iter().copied().min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())).unwrap_or(0.3);
    let (x, y) = s.at;
    let w = s.what;
    if w.starts_with("bowler") {
        vec![(x, -2.0), (gap(x), -2.8), (gap(x), -7.5)]
    } else if w.starts_with("booth") {
        vec![(x, -3.0), (gap(x), -3.0), (gap(x), -7.5)]
    } else if w.starts_with("table") {
        vec![(-5.0, y.min(-10.5))]
    } else if w.starts_with("arcade") || w.starts_with("pool") {
        vec![(-11.5, 12.55), (-5.0, 12.55), (-5.0, -7.5)]
    } else if w.contains("bench") {
        vec![(x, 16.6), (-5.0, 16.6), (-5.0, -7.5)]
    } else if w.contains("stool") {
        vec![(-5.0, y), (-5.0, -7.5)]
    } else if w.contains("leaner") {
        vec![(13.0, y), (13.0, -7.5)]
    } else {
        Vec::new() // pinball: straight to the doors
    }
}

/// alley166 #295: flee routes checked against every collision box of bowling_furn / bowling_int / bowling .swcol (body radius
/// 0.3 m, offline census _agents/people12/alley166/route2.py: no leg crosses a wall or furniture except the person's own seat /
/// table / cabinet on getting up). The booth row (X -3.2 .. 11.2, Y -5.7 .. -4.1) has only 0.4 m gaps and the ball racks stand
/// behind them -> everybody from the lanes / booths takes the corridor between the ball returns (Y -3.0) and the booth fronts
/// (Y -4.07) to the lounge aisle (left, X -4.2) or the right walkway (X 12.5), then under the racks (Y -7.45) to the doors.
fn flee_route166(s: &Spec) -> Vec<(f32, f32)> {
    const CY: f32 = -3.55;
    let via = |x: f32| -> Vec<(f32, f32)> {
        if (x + 3.9).abs() <= (x - 12.5).abs() { vec![(-4.2, CY), (-4.6, -7.45)] } else { vec![(12.5, CY), (12.5, -7.45), (2.2, -7.45)] }
    };
    let (x, y) = s.at;
    let w = s.what;
    if w.starts_with("bowler") {
        let mut r = vec![(x, CY)];
        r.extend(via(x));
        r
    } else if w.starts_with("booth") {
        // out through the booth's open side (its centre), then the corridor
        let c = (0..4).map(xpair).min_by(|a, b| (a - x).abs().total_cmp(&(b - x).abs())).unwrap_or(x);
        let mut r = vec![(c, -4.75), (c, CY)];
        r.extend(via(c));
        r
    } else if w.starts_with("table 1") {
        vec![(x, -10.6), (-8.0, -10.75), (-3.0, -10.6)] // below the other two tables
    } else if w.starts_with("table") {
        vec![(x, -4.0), (-5.0, -4.0), (-4.6, -7.45)]
    } else if w.starts_with("arcade") {
        vec![(-12.3, y), (-11.5, 12.55), (-5.0, 12.55), (-5.0, -4.0), (-4.6, -7.45)]
    } else if w.starts_with("pool") {
        vec![(-5.0, y), (-5.0, -4.0), (-4.6, -7.45)]
    } else if w.contains("bench") {
        vec![(x, 16.6), (-5.0, 16.6), (-5.0, -4.0), (-4.6, -7.45)]
    } else if w.contains("stool") {
        vec![(-5.0, y), (-5.0, -4.0), (-4.6, -7.45)]
    } else if w.contains("leaner") {
        vec![(12.9, y), (12.5, -7.45), (2.2, -7.45)]
    } else {
        Vec::new() // pinball: straight to the doors (clear)
    }
}

/// alley166: nothing solid on the straight line a -> b at chest height (static collision: walls, fences, cars parked as statics).
fn clear166(player: &crate::player::Player, a: Vec3, b: Vec3) -> bool {
    let (a, b) = (a + Vec3::Y * 1.0, b + Vec3::Y * 1.0);
    let d = b - a;
    let l = d.length();
    l < 0.05 || player.physics().raycast(a, d, l).is_none_or(|h| h.distance > l - 0.3)
}

#[derive(Default)]
pub(in crate::app) struct Alley163 {
    tx: Option<Sender<String>>,
    rx: Option<Receiver<LoadMsg>>,
    models: HashMap<String, GpuChar>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    clips: Option<std::sync::Arc<HashMap<String, sr_anim::Anim>>>,
    clips_rx: Option<Receiver<HashMap<String, sr_anim::Anim>>>,
    npcs: Vec<Npc>,
    specs: Vec<Spec>,
    log_t: f32,
    /// alley163b: shots / hits in the alley: everybody cowers until the player leaves
    panic: bool,
    /// alley163d: where it started (hit person / shot) - the nearest react first
    incident: Vec3,
    seed: u32,
    qa_t: f32,
    /// alley166 QA: time near the alley (STILWATER_ALLEY166_QA_LATE spawn delay) + runner track log timer
    qa_late166: f32,
    qa_track166: f32,
}

fn rnd(s: &mut u32) -> f32 {
    *s ^= *s << 13;
    *s ^= *s >> 17;
    *s ^= *s << 5;
    *s as f32 / u32::MAX as f32
}

impl Alley163 {
    fn request(&mut self, preset: &str, packs: &Option<std::path::PathBuf>) {
        if self.models.contains_key(preset) || self.pending.contains(preset) || self.failed.contains(preset) {
            return;
        }
        if self.tx.is_none() {
            let Some(dir) = packs.clone().or_else(|| std::env::var_os("SR1_PACKFILES").map(Into::into)) else { return };
            let (tx, rx) = channel::<String>();
            let (btx, brx) = channel::<LoadMsg>();
            let (ctx, crx) = channel();
            std::thread::Builder::new()
                .name("alley163".into())
                .spawn(move || {
                    let Ok(packs) = sr_formats::vpp::PackSet::open_dir(&dir) else { log::error!("alley163: packs {dir:?}"); return };
                    let assets = sr_character::Assets::from_packset(std::sync::Arc::new(packs));
                    // the clip library (every name any spot uses)
                    let mut lib = HashMap::new();
                    for s in specs() {
                        for n in s.clips {
                            for cand in [n.to_string(), n.replacen("gml1_", "pfl1_", 1), n.replacen("pml1_", "pfl1_", 1), n.replacen("pfl1_", "gml1_", 1)] {
                                if lib.contains_key(&cand) {
                                    continue;
                                }
                                if let Ok(a) = assets.anim(&cand) {
                                    lib.insert(cand, a);
                                }
                            }
                        }
                    }
                    for n in ["pml1_bs_cw", "pfl1_bs_cw", "gml1_bs_cw"] {
                        if let Ok(a) = assets.anim(n) {
                            lib.insert(n.to_string(), a);
                        }
                    }
                    if let Some(a) = crate::combat::DEATH_CLIPS.iter().find_map(|n| assets.anim(n).ok()) {
                        lib.insert("death".to_string(), a);
                    }
                    log::info!("alley163: {} clips: {:?}", lib.len(), { let mut k: Vec<&String> = lib.keys().collect(); k.sort(); k });
                    let _ = ctx.send(lib);
                    while let Ok(preset) = rx.recv() {
                        let msg = match load_char(&assets, &preset) {
                            Ok(mut c) => {
                                c.prebuild_textures();
                                (preset, Some(Box::new(c)))
                            }
                            Err(e) => {
                                log::warn!("alley163: {preset}: {e}");
                                (preset, None)
                            }
                        };
                        if btx.send(msg).is_err() {
                            return;
                        }
                    }
                })
                .ok();
            self.tx = Some(tx);
            self.rx = Some(brx);
            self.clips_rx = Some(crx);
        }
        if let Some(tx) = &self.tx
            && tx.send(preset.to_string()).is_ok()
        {
            self.pending.insert(preset.to_string());
        }
    }

    /// A bowler plays on this lane (the player cannot start there).
    pub(in crate::app) fn taken(&self, lane: usize) -> bool {
        self.npcs.iter().any(|n| n.mode == Mode::Live && matches!(self.specs.get(n.spec).map(|s| s.kind), Some(Kind::Bowler(l)) if l == lane))
    }

    /// The bowler's game on this lane (pins + rolling ball are drawn by bowl161_inner).
    pub(super) fn game_on(&self, lane: usize) -> Option<&Game> {
        self.npcs.iter().filter(|n| n.mode == Mode::Live).filter_map(|n| n.bowler.as_ref()).map(|b| &b.game).find(|g| g.lane == lane)
    }

    /// alley166 (#296 USER s165: runners pass through the closed entrance doors): the people running out push the swing doors
    /// (doors.rs pushers, like street peds). STILWATER_ALLEYDOOR166=0 = old (nobody of the crowd opens a door).
    pub(in crate::app) fn door_pushers166(&self) -> Vec<Vec3> {
        if !on() || std::env::var("STILWATER_ALLEYDOOR166").is_ok_and(|v| v.trim() == "0") {
            return Vec::new();
        }
        self.npcs.iter().filter(|n| n.mode == Mode::Flee && n.mt > 0.0).map(|n| n.body_at).collect()
    }

    /// peds35: feet of the crowd (solid to the player).
    pub(in crate::app) fn feet(&self) -> Vec<Vec3> {
        // alley163b (USER: punching the snack bar employee shoved the player into the counter): people behind counters and
        // seated people are inside furniture collision already -> not solid (the push-out squeezed the player into the furniture)
        self.npcs
            .iter()
            .filter(|n| matches!(n.mode, Mode::Live | Mode::Cower | Mode::Flee))
            .filter(|n| !self.specs[n.spec].what.contains("employee") && !n.seat.iter().flatten().any(|x| x.2))
            .map(|n| n.body_at)
            .collect()
    }

    /// One frame.
    pub(in crate::app) fn update(&mut self, dt: f32, packs: &Option<std::path::PathBuf>, player: &crate::player::Player, cam: Vec3, combat: &mut crate::combat::Combat, nav: Option<&crate::ped_nav::PedNav>, renderer: &mut Renderer) {
        if !on() || !super::on() {
            return;
        }
        if self.specs.is_empty() {
            self.specs = specs();
        }
        let dt = dt.clamp(0.0, 0.1);
        if let Some(rx) = &self.clips_rx
            && let Ok(lib) = rx.try_recv()
        {
            self.clips = Some(std::sync::Arc::new(lib));
        }
        if let Some(rx) = &self.rx {
            while let Ok((preset, m)) = rx.try_recv() {
                self.pending.remove(&preset);
                match m.and_then(|c| upload_char(renderer, *c)) {
                    Some(gpu) => {
                        log::info!("alley163: {preset} ready ({} bones)", gpu.ch.rig.bones.len());
                        self.models.insert(preset, gpu);
                    }
                    None => {
                        self.failed.insert(preset);
                    }
                }
            }
        }
        // the nearer of the player and the camera (free-fly QA / cutscene cameras)
        let flat = |p: Vec3| (Vec3::new(p.x, 0.0, p.z) - Vec3::new(CX, 0.0, CZ)).length();
        let d = flat(player.position()).min(flat(cam));
        if d > DESPAWN {
            self.panic = false;
            combat.extra_targets.retain(|t| !(ID_BASE163..ID_BASE163 + 4096).contains(&t.id));
            for n in self.npcs.drain(..) {
                if let Some(v) = n.bowler.and_then(|b| b.roll) {
                    crate::sfx::heli47_stop(v);
                }
            }
            return;
        }
        // alley166 QA: STILWATER_ALLEY166_QA_LATE=<s>: nobody spawns before <s> s near the alley (the furniture collision is loaded
        // by then, like when the player walks in from the street: reproduces #301 with STILWATER_SEAT166=0)
        let late = std::env::var("STILWATER_ALLEY166_QA_LATE").ok().and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(0.0);
        if d < SPAWN {
            self.qa_late166 += dt;
        }
        if d < SPAWN && self.qa_late166 >= late {
            for i in 0..self.specs.len() {
                if self.npcs.iter().any(|n| n.spec == i) {
                    continue;
                }
                let preset = self.specs[i].preset;
                if !self.models.contains_key(preset) {
                    self.request(preset, packs);
                    continue;
                }
                if self.clips.is_none() {
                    continue;
                }
                let s = &self.specs[i];
                let (x, z) = eng2(s.at);
                let guess = Y0 + super::ZL;
                // alley166: ground_at casts from 4 m up and returns the TOP of a booth / chair / bench / stool when the furniture
                // collision is already loaded (USER s165: everybody seated on the backrests): only the floor counts (flat slab)
                let tol = if seat166() { 0.3 } else { 1.2 };
                let y = player.ground_at(Vec3::new(x, guess + 1.0, z)).filter(|y| (y - guess).abs() < tol).unwrap_or(guess);
                let bowler = match s.kind {
                    Kind::Bowler(lane) => {
                        let mut seed = 0x9e37_79b9u32 ^ (lane as u32 * 7919 + 1);
                        let skill = 0.35 + 0.6 * rnd(&mut seed);
                        Some(Bowler { game: Game::new(lane, sr_render::FlyCamera::default()), calib: None, wait: 2.0 + 3.0 * rnd(&mut seed), target_u: 0.12, roll: None, hand: None, ball_xf: None, seed, skill })
                    }
                    Kind::Pose => None,
                };
                log::info!("alley163: spawn {} ({}) at ({x:.1}, {y:.2}, {z:.1}) yaw {:.0}", s.what, s.preset, yaw_of(s.face).to_degrees());
                let ph = i as f32 * 1.37;
                self.npcs.push(Npc { spec: i, feet: Vec3::new(x, y + s.lift, z), yaw: yaw_of(s.face), anim: Anim::new(Locomotion::Idle, ph), cur: (0, ph, 2), from: None, last: Vec::new(), palette: Vec::new(), bowler, idle_t: ph, transform: Mat4::IDENTITY, centred: false, seat: Vec::new(), body_at: Vec3::new(x, y, z), mode: Mode::Live, mt: 0.0, route: Vec::new(), wp: 0, speed: FLEE_V, legs: 0, flee_at: None, tries: 0 });
            }
        }
        let Some(lib) = self.clips.clone() else { return };
        let bowl = super::CLIPS162.get();
        // QA: STILWATER_ALLEY163_QA_KILL=<s> = spot 4 (booth 5-6) counts as shot dead <s> s after the clips loaded
        if let Some(at) = std::env::var("STILWATER_ALLEY163_QA_KILL").ok().and_then(|v| v.trim().parse::<f32>().ok()) {
            self.qa_t += dt;
            if self.qa_t >= at && self.qa_t - dt < at {
                log::info!("alley163 QA: spot 4 shot dead");
                combat.extra_hits.push((ID_BASE163 + 4, true));
            }
        }
        // alley163b: hits on the crowd from this frame's combat
        let hits = std::mem::take(&mut combat.extra_hits);
        let (mine, rest): (Vec<_>, Vec<_>) = hits.into_iter().partition(|(id, _)| (ID_BASE163..ID_BASE163 + 4096).contains(id));
        combat.extra_hits = rest;
        for (id, killed) in mine {
            let spot = (id - ID_BASE163) as usize;
            if let Some(n) = self.npcs.iter_mut().find(|n| n.spec == spot) {
                if !self.panic {
                    self.incident = n.body_at;
                }
                if killed && n.mode != Mode::Dead {
                    n.mode = Mode::Dead;
                    n.mt = 0.0;
                    log::info!("alley163: {} killed", self.specs[spot].what);
                } else if !killed && n.mode == Mode::Live {
                    start_panic(n, &self.specs[spot], 0.0, None);
                }
            }
            self.panic = true;
        }
        // the player shooting in / near the alley
        let near = |p: Vec3| (Vec3::new(p.x, 0.0, p.z) - Vec3::new(CX, 0.0, CZ)).length() < 30.0;
        if !self.panic && combat.shots.iter().any(|(a, b, _)| near(*a) || near(*b)) {
            self.panic = true;
            self.incident = player.position();
            log::info!("alley163: shots in the alley -> everybody cowers");
        }
        if self.panic {
            let inc = self.incident;
            for n in &mut self.npcs {
                if n.mode == Mode::Live {
                    // alley163d (USER: "they did all run at the same time"): the nearest react first (sound / sight, ~6 m/s
                    // GUESSED) + 0..1.6 s each; a third freeze and cower 1-2.5 s before they run (not the seated ones)
                    self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223 ^ n.spec as u32);
                    let mut sd = self.seed | 1;
                    let d = Vec3::new(n.body_at.x - inc.x, 0.0, n.body_at.z - inc.z).length();
                    let delay = 0.2 + d / 6.0 + 1.6 * rnd(&mut sd);
                    let seated = n.seat.iter().flatten().any(|x| x.2);
                    let hesitate = (!seated && rnd(&mut sd) < 0.35).then(|| 1.0 + 1.5 * rnd(&mut sd));
                    n.speed = FLEE_V * (0.85 + 0.35 * rnd(&mut sd));
                    start_panic(n, &self.specs[n.spec], delay, hesitate);
                }
            }
        }
        for n in &mut self.npcs {
            let s = &self.specs[n.spec];
            let Some(c) = self.models.get(s.preset) else { continue };
            n.idle_t += dt;
            let running = n.mode == Mode::Flee && n.mt > 0.0;
            let stand = if n.mode == Mode::Gone { Vec::new() } else { advance_global(c, &mut n.anim, if running { Locomotion::Run } else { Locomotion::Idle }, if running { n.speed } else { 0.0 }, dt) };
            let female = s.preset.to_ascii_lowercase().contains("_f_");
            let nb = stand.len();
            let fits = move |g: &Vec<Mat4>| g.len() == nb;
            if n.mode == Mode::Gone {
                n.palette.clear();
                continue;
            }
            if n.mode == Mode::Flee {
                if let Some(b) = n.bowler.as_mut() {
                    b.ball_xf = None;
                    if let Some(v) = b.roll.take() {
                        crate::sfx::heli47_stop(v);
                    }
                }
                n.mt += dt;
                if n.mt > 0.0 {
                    // run along the route, turning toward the next waypoint
                    match n.route.get(n.wp).copied() {
                        Some(w) => {
                            let d = Vec3::new(w.x - n.body_at.x, 0.0, w.z - n.body_at.z);
                            let l = d.length();
                            let step = n.speed * dt;
                            n.body_at.y += (w.y - n.body_at.y) * (1.0 - (-8.0 * dt).exp()); // steps / curbs / the slab edge
                            if l <= step.max(0.05) {
                                n.body_at = Vec3::new(w.x, n.body_at.y, w.z);
                                n.wp += 1;
                            } else {
                                n.body_at += d / l * step;
                                let want = (d.x).atan2(d.z);
                                let dy = (want - n.yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                                n.yaw += dy.clamp(-8.0 * dt, 8.0 * dt);
                            }
                        }
                        None => {
                            // alley163d (USER: "run out and just onto the normal sidewalks ... in different directions"):
                            // outside, the game's pedestrian navmesh: nearest sidewalk point, then 2 random sidewalk legs
                            let next = nav.filter(|nv| nv.ready() && n.legs < 2).and_then(|nv| {
                                let mut rng = crate::peds::Rng::new((n.spec as u64 + 1) * 0x9E37_79B9 + n.legs as u64 * 7919 + (n.idle_t * 1000.0) as u64);
                                let from = if n.legs == 0 && flee166() {
                                    // alley166: a sidewalk point he can run to in a straight line (was: any, also behind a wall)
                                    let at = n.body_at;
                                    (0..10).find_map(|_| nv.spawn_point(at, &mut rng, (3.0, 25.0), None, &[]).filter(|p| clear166(player, at, *p)))?
                                } else if n.legs == 0 {
                                    // onto the mesh: the building and its lot are cut out of it
                                    nv.spawn_point(n.body_at, &mut rng, (3.0, 25.0), None, &[])?
                                } else {
                                    n.body_at
                                };
                                let mut r = nv.route(from, &mut rng, (25.0, 60.0))?;
                                if n.legs == 0 {
                                    r.insert(0, from);
                                }
                                Some(r)
                            });
                            match next {
                                Some(r) => {
                                    log::info!("alley163: {} sidewalk leg {} ({} points, to {:.0?})", s.what, n.legs + 1, r.len(), r.last().map(|p| p.to_array()));
                                    n.legs += 1;
                                    n.route = r;
                                    n.wp = 0;
                                }
                                None if n.tries < 40 && nav.is_some_and(|nv| nv.ready()) && n.legs < 2 => {
                                    // the search found nothing this frame (shared nav time budget): 1.5 m further on, try again
                                    n.tries += 1;
                                    let mut f = Vec3::new(n.yaw.sin(), 0.0, n.yaw.cos());
                                    if flee166() {
                                        // alley166: not into a wall: turn in 45 deg steps until the 1.5 m are clear
                                        for k in 0..8 {
                                            let a = n.yaw + [0.0f32, 0.8, -0.8, 1.6, -1.6, 2.4, -2.4, 3.14][k];
                                            let g = Vec3::new(a.sin(), 0.0, a.cos());
                                            if clear166(player, n.body_at, n.body_at + g * 1.8) {
                                                f = g;
                                                break;
                                            }
                                        }
                                    }
                                    n.route = vec![n.body_at + f * 1.5];
                                    n.wp = 0;
                                }
                                None => {
                                    log::info!("alley163: {} ran off ({} sidewalk legs, {} retries)", s.what, n.legs, n.tries);
                                    n.mode = Mode::Gone;
                                    n.palette.clear();
                                    continue;
                                }
                            }
                        }
                    }
                }
                // before the first step (reaction delay) the body keeps its last pose where it is
                if n.mt <= 0.0 && !n.last.is_empty() {
                    continue;
                }
                n.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(n.yaw), n.body_at);
                n.palette = palette_of(c, &stand);
                n.last = stand;
                continue;
            }
            if n.mode == Mode::Cower && let Some(fa) = n.flee_at && n.mt >= fa {
                n.flee_at = None;
                start_panic(n, s, 0.0, None);
            }
            if n.mode != Mode::Live {
                n.mt += dt;
                if let Some(b) = n.bowler.as_mut() {
                    b.ball_xf = None;
                    if let Some(v) = b.roll.take() {
                        crate::sfx::heli47_stop(v);
                    }
                }
                let clip = if n.mode == Mode::Dead {
                    lib.get("death")
                } else if female {
                    lib.get("pfl1_bs_cw").or_else(|| lib.get("pml1_bs_cw"))
                } else {
                    lib.get("pml1_bs_cw").or_else(|| lib.get("pfl1_bs_cw"))
                };
                let clip = clip.filter(|_| n.mode == Mode::Dead || n.mt >= 0.0); // reaction delay: still standing
                let g = clip.map(|a| a.sample(&c.ch.rig, if n.mode == Mode::Dead { n.mt.min(a.duration()) } else { n.mt.rem_euclid(a.duration().max(0.1)) })).filter(fits).unwrap_or(stand);
                n.transform = Mat4::from_rotation_translation(Quat::from_rotation_y(n.yaw), n.body_at);
                n.palette = palette_of(c, &g);
                n.last = g;
                continue;
            }
            let (global, transform) = match (n.bowler.as_mut(), bowl) {
                (Some(b), Some(cl)) => {
                    if b.calib.is_none() {
                        b.calib = Some(super::calibrate(&c.ch, cl));
                    }
                    let k = b.calib.unwrap();
                    tick_bowler(b, &k, dt);
                    let g = &b.game;
                    let (u, v) = super::body_uv(cl, &k, g.u0, g.anim_t);
                    let p = super::eng(g.lane, u, v, 0.0);
                    let model = Mat4::from_translation(Vec3::new(p.x, n.feet.y, p.z));
                    n.body_at = model.w_axis.truncate();
                    let pose = super::pose162(&c.ch.rig, cl, &k, g.anim_t, n.idle_t, (g.side_w, g.side_t));
                    if fits(&pose) {
                        b.hand = super::ball_at(&c.ch, &pose, model);
                        b.ball_xf = if matches!(g.phase, Phase::Aim | Phase::Approach) { b.hand.map(Mat4::from_translation) } else { None };
                        (pose, model)
                    } else {
                        b.ball_xf = None;
                        (stand, model)
                    }
                }
                (Some(b), None) => {
                    b.ball_xf = None;
                    (stand, Mat4::from_rotation_translation(Quat::from_rotation_y(n.yaw), n.feet))
                }
                (None, _) => {
                    // cycle the spot's clips: each plays 1-3 loops, 0.4 s cross-fade
                    let pick = |i: usize| -> Option<&sr_anim::Anim> {
                        let name: &str = s.clips.get(i % s.clips.len().max(1))?;
                        let alt = if female { name.replacen("gml1_", "pfl1_", 1).replacen("pml1_", "pfl1_", 1) } else { name.replacen("pfl1_", "gml1_", 1) };
                        [alt.as_str(), name].into_iter().find_map(|x| lib.get(x))
                    };
                    let (ci, t, loops) = n.cur;
                    let mut t = t + dt;
                    let mut ci = ci;
                    let mut loops = loops;
                    let dur = pick(ci).map_or(3.0, |a| a.duration().max(0.3));
                    if t >= dur {
                        t -= dur;
                        if loops <= 1 && s.clips.len() > 1 {
                            n.from = Some((n.last.clone(), 0.0));
                            ci = (ci + 1) % s.clips.len();
                            t = 0.0;
                            loops = 1 + (n.idle_t * 7.3) as u32 % 3;
                        } else {
                            loops = loops.saturating_sub(1).max(1);
                        }
                    }
                    n.cur = (ci, t, loops);
                    // alley163b: per clip: seated SR1 clips have the hips 1.42 m behind the clip origin, and some (pfl1_bs_st_eat)
                    // face -z: the root is placed so the hips land on the spot (body_at) and the body faces the spot's facing
                    while n.seat.len() < s.clips.len().max(1) {
                        n.seat.push(None);
                    }
                    if n.seat[ci].is_none() {
                        let pel = c.ch.rig.find("Pelvis").or_else(|| c.ch.rig.find("pelvis"));
                        let mut info = (Vec3::ZERO, false, false);
                        if let (Some(a), Some(pi)) = (pick(ci), pel) {
                            let g0 = a.sample(&c.ch.rig, 0.0);
                            if let Some(m) = g0.get(pi) {
                                let p = m.w_axis.truncate();
                                let foot = |nm: &str| c.ch.rig.find(nm).and_then(|i| g0.get(i)).map(|m| m.w_axis.truncate());
                                let flip = p.y < 0.8 && matches!((foot("L-Foot"), foot("R-Foot")), (Some(lf), Some(rf)) if (lf.z + rf.z) * 0.5 - p.z < -0.1);
                                info = (p, flip, p.y < 0.8);
                                log::info!("alley163: {} clip {} hips {:.2?} seated {} faces backwards {}", s.what, ci, p.to_array(), p.y < 0.8, flip);
                            }
                        }
                        n.seat[ci] = Some(info);
                    }
                    let mut g = pick(ci).map(|a| a.sample(&c.ch.rig, t.min(a.duration()))).filter(fits).unwrap_or(stand);
                    if let Some((from, w)) = n.from.as_mut() {
                        *w += dt / 0.4;
                        let flips = |k: usize| n.seat.get(k).copied().flatten().map(|x| x.1);
                        if *w >= 1.0 || from.len() != g.len() || flips(ci) != flips((ci + s.clips.len() - 1) % s.clips.len().max(1)) {
                            n.from = None;
                        } else {
                            g = blend_global(from, &g, super::smooth(*w));
                        }
                    }
                    let (hips, flip, seated) = n.seat.get(ci).copied().flatten().unwrap_or((Vec3::ZERO, false, false));
                    let yaw = n.yaw + if flip { std::f32::consts::PI } else { 0.0 };
                    let q = Quat::from_rotation_y(yaw);
                    let mut root = if seated { n.feet - q * Vec3::new(-hips.x, 0.0, hips.z) } else { n.feet }; // rig x is mirrored
                    // alley166: per clip, the pelvis on the spot's real cushion (body_at.y = the floor); feet at most 5 cm into the floor
                    if seated && seat166() && let Some(sh) = seat_h166(s.what) {
                        root.y = n.body_at.y + (sh + PELVIS_OVER_SEAT166 - hips.y).max(-0.05);
                    }
                    (g, Mat4::from_rotation_translation(q, root))
                }
            };
            n.palette = palette_of(c, &global);
            n.last = global;
            n.transform = transform;
        }
        combat.extra_targets.retain(|t| !(ID_BASE163..ID_BASE163 + 4096).contains(&t.id));
        for n in &self.npcs {
            if matches!(n.mode, Mode::Live | Mode::Cower | Mode::Flee) {
                combat.extra_targets.push(crate::peds::PedView { id: ID_BASE163 + n.spec as u64, feet: n.body_at, alive: true, preset: self.specs[n.spec].preset.to_string() });
            }
        }
        self.qa_tour166(dt, player);
        self.log_t += dt;
        if self.log_t > 6.0 && !self.npcs.is_empty() {
            self.log_t = 0.0;
            let b: Vec<String> = self.npcs.iter().filter_map(|n| n.bowler.as_ref()).map(|b| format!("lane {} {:?} f{} {}", b.game.lane + 1, b.game.phase, b.game.frame_no(), b.game.total())).collect();
            log::info!("alley163: {} people, bowlers [{}], models {} pending {} failed {:?}", self.npcs.len(), b.join(", "), self.models.len(), self.pending.len(), self.failed);
        }
    }

    /// alley166 QA: STILWATER_ALLEY166_QA_TOUR=<s per spot>: once everybody is drawn, the render camera visits every spot
    /// (front 3/4 first half, side second half) and logs the pelvis height over the surface under it.
    fn qa_tour166(&mut self, dt: f32, player: &crate::player::Player) {
        thread_local!(static T: std::cell::Cell<(f32, i32)> = const { std::cell::Cell::new((-1.0, -1)) });
        // STILWATER_ALLEY166_QA_CAM="x,y,z,yaw,pitch": fixed render camera; STILWATER_ALLEY166_QA_TRACK=1: runner positions every 0.25 s
        if let Ok(v) = std::env::var("STILWATER_ALLEY166_QA_CAM") {
            let q: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            if q.len() == 5 && let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() {
                *c = Some((Vec3::new(q[0], q[1], q[2]), q[3], q[4]));
            }
        }
        if std::env::var("STILWATER_ALLEY166_QA_TRACK").is_ok_and(|v| v.trim() == "1") {
            self.qa_track166 += dt;
            if self.qa_track166 >= 0.25 {
                self.qa_track166 = 0.0;
                for n in self.npcs.iter().filter(|n| n.mode == Mode::Flee && n.mt > 0.0) {
                    log::info!("alley166 track: {} {:.2} {:.2} {:.2} local {:.2} {:.2} wp {}/{} legs {}", self.specs[n.spec].what, n.body_at.x, n.body_at.y, n.body_at.z, CX - n.body_at.x, n.body_at.z - CZ, n.wp, n.route.len(), n.legs);
                }
            }
        }
        let Some(dwell) = std::env::var("STILWATER_ALLEY166_QA_TOUR").ok().and_then(|v| v.trim().parse::<f32>().ok()) else { return };
        let (mut t, last) = T.with(|c| c.get());
        if t < 0.0 {
            if self.npcs.len() < self.specs.len() || self.npcs.iter().any(|n| n.palette.is_empty()) {
                return;
            }
            t = 0.0;
            log::info!("alley166 tour: start ({} people)", self.npcs.len());
        }
        t += dt;
        let k = (t / dwell) as i32;
        let mut order: Vec<usize> = (0..self.npcs.len()).collect();
        order.sort_by_key(|&i| self.npcs[i].spec);
        let Some(&i) = order.get(k as usize) else {
            if last != -2 {
                log::info!("alley166 tour: done");
                if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() { *c = None; }
            }
            T.with(|c| c.set((t, -2)));
            return;
        };
        let n = &self.npcs[i];
        let s = &self.specs[n.spec];
        let fw = Vec3::new(n.yaw.sin(), 0.0, n.yaw.cos());
        let rt = Vec3::new(fw.z, 0.0, -fw.x);
        let side = t - k as f32 * dwell > dwell * 0.5;
        let cam = n.body_at + if side { rt * 2.6 + fw * 0.4 + Vec3::Y * 1.9 } else { fw * 2.2 + rt * 1.2 + Vec3::Y * 1.6 };
        let tgt = n.body_at + Vec3::Y * 0.7;
        let l = tgt - cam;
        if let Ok(mut c) = crate::mission::actors::VQA_CAM124.lock() {
            *c = Some((cam, (-l.x).atan2(-l.z).to_degrees(), (l.y / l.length().max(1e-3)).asin().to_degrees()));
        }
        if k != last {
            let m = self.models.get(s.preset);
            let pel = m.and_then(|c| c.ch.rig.find("Pelvis").or_else(|| c.ch.rig.find("pelvis")));
            let hips = pel.and_then(|pi| n.last.get(pi)).map(|g| (n.transform * Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)) * *g).w_axis.truncate());
            let under = hips.and_then(|h| player.ground_at(h - Vec3::Y * 2.95));
            log::info!("alley166 tour: {} spot {} ({}) feet {:.2?} pelvis {:.2?} surface under pelvis {:?} -> pelvis over it {:?}",
                k, n.spec, s.what, n.feet.to_array(), hips.map(|h| h.to_array()), under, hips.zip(under).map(|(h, u)| h.y - u));
        }
        T.with(|c| c.set((t, k)));
    }

    /// Bodies + the balls in the bowlers' hands.
    pub(in crate::app) fn instances<'a>(&'a self, blds: &'a crate::bldmod::Blds) -> Vec<EntityInstance<'a>> {
        let mut out = Vec::new();
        if !on() || !super::on() {
            return out;
        }
        let ball = blds.dyn161("ball");
        for n in &self.npcs {
            let Some(m) = self.specs.get(n.spec).and_then(|s| self.models.get(s.preset)) else { continue };
            if n.palette.is_empty() {
                continue;
            }
            for model in &m.models {
                out.push(EntityInstance { model, transform: n.transform, palette: Some(&n.palette), paint: [1.0; 3] });
            }
            if let (Some(b), Some((bm, bp))) = (n.bowler.as_ref().and_then(|b| b.ball_xf), ball) {
                out.push(EntityInstance { model: bm, transform: b, palette: None, paint: bp });
            }
        }
        out
    }
}

/// The bowler's game: wait, maybe sidestep to a spot, bowl with his skill's spread, watch, next ball; new game after 10 frames.
fn tick_bowler(b: &mut Bowler, k: &Calib, dt: f32) {
    let g = &mut b.game;
    g.t += dt;
    match g.phase {
        Phase::Aim => {
            let du = b.target_u - g.u0;
            let mv = du.clamp(-super::SIDE_V * dt, super::SIDE_V * dt);
            g.u0 += mv;
            let want = if mv.abs() > 1e-4 { mv.signum() } else { 0.0 };
            g.side_w += (want - g.side_w) * (1.0 - (-10.0 * dt).exp());
            if g.side_w.abs() > 0.01 { g.side_t += dt; } else { g.side_t = 0.0; }
            b.wait -= dt;
            if b.wait <= 0.0 && du.abs() < 0.01 && g.side_w.abs() < 0.05 {
                let sk = b.skill;
                let e = |s: &mut u32| (rnd(s) * 2.0 - 1.0) * (1.0 - sk);
                g.aim = (-0.012 + 0.03 * e(&mut b.seed)).clamp(-0.06, 0.06);
                g.spin = (-0.35 + 0.5 * e(&mut b.seed)).clamp(-1.0, 1.0);
                g.power = (0.85 + 0.12 * e(&mut b.seed)).clamp(0.3, 1.0);
                super::start_bowl(g, true);
            }
        }
        Phase::Approach => {
            let t = g.anim_t.unwrap_or(0.0) + dt;
            g.anim_t = Some(t);
            if t >= WALK_T + k.release_t {
                let at = b.hand.map(|p| (CX - p.x - super::xc(g.lane), p.z - CZ, (p.y - (Y0 + super::ZL + super::BALL_R)).max(0.0)));
                g.throw_from(at);
                g.anim_t = Some(t);
            }
        }
        Phase::Roll => {
            if let Some(t) = g.anim_t.as_mut() {
                *t += dt;
            }
            let n = ((dt / (1.0 / 240.0)).ceil() as usize).clamp(1, 40);
            let h = dt / n as f32;
            for _ in 0..n {
                g.step(h);
            }
            if (!g.moving() && g.t > 1.0) || g.t > 9.0 {
                g.msg = g.finish_ball();
                super::play162(super::Snd162::Sweep, super::eng(g.lane, 0.0, super::HEAD_Y + 0.5, 0.6), 0.45);
                if g.phase != Phase::Over {
                    g.phase = Phase::Result;
                }
                g.t = 0.0;
            }
        }
        Phase::Result => {
            if let Some(t) = g.anim_t.as_mut() {
                *t += dt;
            }
            if g.t > 1.8 {
                g.phase = Phase::Aim;
                g.power = 0.0;
                g.ball.live = false;
                g.anim_t = None;
                b.wait = 2.5 + 4.5 * rnd(&mut b.seed);
                // sometimes a new spot on the approach
                if rnd(&mut b.seed) < 0.4 {
                    b.target_u = (0.04 + 0.2 * rnd(&mut b.seed)).clamp(-0.4, 0.4);
                }
            }
        }
        Phase::Over => {
            if g.t > 5.0 {
                log::info!("alley163: lane {} game over, score {}", g.lane + 1, g.total());
                let lane = g.lane;
                *g = Game::new(lane, sr_render::FlyCamera::default());
                b.wait = 4.0 + 4.0 * rnd(&mut b.seed);
            }
        }
    }
    // sounds (quieter than the player's lane)
    super::sounds163(&mut b.roll, g, 0.6);
}

#[cfg(test)]
mod tests166 {
    /// alley166 #298 (QA only): every triangle group of a chunk near a point, after the door cut (what stays drawn in a doorway).
    /// ALLEY166_NEAR="chunk,x,y,z,r" (default the Brown Baggers liq_FDoor of sr_chunk08).
    #[test]
    #[ignore]
    fn alley166_near() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let v = std::env::var("ALLEY166_NEAR").unwrap_or("sr_chunk08,-310.0,-2.5,-12.3,2.5".into());
        let q: Vec<&str> = v.split(',').collect();
        let (c, p, r) = (q[0], [q[1].parse::<f32>().unwrap(), q[2].parse::<f32>().unwrap(), q[3].parse::<f32>().unwrap()], q[4].parse::<f32>().unwrap());
        let name = format!("{c}.bbchunk_xbox2");
        let d = packs.read(&name).unwrap();
        let mut chunk = sr_chunk::parse(&d).unwrap();
        crate::bldmod::cut(&mut chunk, &name);
        crate::doors::extract(&mut chunk, &name);
        crate::props_dyn::extract(&mut chunk, &name);
        crate::int54::extract(&mut chunk, &name);
        for o in chunk.objects.iter().filter(|o| (0..3).all(|k| o.bounds_min[k] - r <= p[k] && p[k] <= o.bounds_max[k] + r)) {
            println!("A166OBJ {} flags {:#x} inst {:?} lo {:.2?} hi {:.2?} type {:?}", o.name, o.flags, o.instance, o.bounds_min, o.bounds_max, o.lo_type);
        }
        for m in &chunk.meshes {
            for sm in &m.submeshes {
                let (mut n, mut nsum, mut lo, mut hi) = (0, [0.0f32; 3], [f32::MAX; 3], [f32::MIN; 3]);
                for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks(3) {
                    if t.len() < 3 { continue; }
                    let (a, b, cc) = (m.positions[t[0] as usize], m.positions[t[1] as usize], m.positions[t[2] as usize]);
                    let ce = [(a[0] + b[0] + cc[0]) / 3.0, (a[1] + b[1] + cc[1]) / 3.0, (a[2] + b[2] + cc[2]) / 3.0];
                    if (0..3).any(|k| (ce[k] - p[k]).abs() > r) { continue; }
                    n += 1;
                    let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                    let e2 = [cc[0] - a[0], cc[1] - a[1], cc[2] - a[2]];
                    let nn = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                    for k in 0..3 { nsum[k] += nn[k]; lo[k] = lo[k].min(ce[k]); hi[k] = hi[k].max(ce[k]); }
                }
                if n == 0 { continue; }
                let o = chunk.objects.iter().find(|o| Some(m.instance) == o.instance).map_or("-", |o| o.name.as_str());
                let mat = chunk.materials.get(sm.material);
                println!("A166TRI inst {} obj {o} tex {:?} sh {:08X} fl {:X} tris {n} centroids {:.2?}..{:.2?} normal-sum {:.2?}", m.instance, sm.texture.and_then(|i| chunk.texture_name(i)), mat.map_or(0, |m| m.shader), sm.flags, lo, hi, nsum);
            }
        }
    }

    /// fix168a #298: every triangle near the Brown Baggers door plane (point -310.92,-13.69, normal 0.848,0,-0.53) in sr_chunk08 and
    /// sr_chunk08_ls after the cuts: object, texture, shader, flags, signed plane distance, facing (+ = toward the store), vertices, uv.
    #[test]
    #[ignore]
    fn door168_plane() {
        let packs = sr_formats::vpp::PackSet::open_dir(std::env::var("SR1_PACKFILES").unwrap()).unwrap();
        let (p0, nrm) = ([-310.92f32, -13.69f32], [0.848f32, -0.530f32]);
        let c0 = [-310.39f32, -12.97f32];
        for c in ["sr_chunk08", "sr_chunk08_ls"] {
            let name = format!("{c}.bbchunk_xbox2");
            let d = packs.read(&name).unwrap();
            let mut chunk = sr_chunk::parse(&d).unwrap();
            crate::bldmod::cut(&mut chunk, &name);
            crate::doors::extract(&mut chunk, &name);
            crate::props_dyn::extract(&mut chunk, &name);
            crate::int54::extract(&mut chunk, &name);
            for m in &chunk.meshes {
                for sm in &m.submeshes {
                    for t in m.indices[sm.first_index as usize..(sm.first_index + sm.index_count) as usize].chunks(3) {
                        if t.len() < 3 { continue; }
                        let v: Vec<[f32; 3]> = t.iter().map(|i| m.positions[*i as usize]).collect();
                        let ce = [(v[0][0] + v[1][0] + v[2][0]) / 3.0, (v[0][1] + v[1][1] + v[2][1]) / 3.0, (v[0][2] + v[1][2] + v[2][2]) / 3.0];
                        // any vertex within 1.5 m (along the plane) of the door centre, centroid within 0.5 m of the plane, y in door range
                        let lat = |q: [f32; 3]| ((q[0] - c0[0]) * nrm[1] - (q[2] - c0[1]) * nrm[0]).abs();
                        let dist = (ce[0] - p0[0]) * nrm[0] + (ce[2] - p0[1]) * nrm[1];
                        if dist.abs() > 0.5 || ce[1] < -4.2 || ce[1] > 0.5 || !v.iter().any(|q| lat(*q) < 1.2) { continue; }
                        let e1 = [v[1][0] - v[0][0], v[1][1] - v[0][1], v[1][2] - v[0][2]];
                        let e2 = [v[2][0] - v[0][0], v[2][1] - v[0][1], v[2][2] - v[0][2]];
                        let nn = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                        let face = nn[0] * nrm[0] + nn[2] * nrm[1];
                        let area = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt() * 0.5;
                        let o = chunk.objects.iter().find(|o| Some(m.instance) == o.instance).map_or("-", |o| o.name.as_str());
                        let mat = chunk.materials.get(sm.material);
                        let uv: Vec<[f32; 2]> = t.iter().map(|i| m.uvs.get(*i as usize).copied().unwrap_or_default()).collect();
                        println!("D168 {c} inst {} obj {o} tex {:?} sh {:08X} fl {:X} dist {dist:.2} face {face:.3} area {area:.2} v {:.2?} uv {:.2?}", m.instance, sm.texture.and_then(|i| chunk.texture_name(i)), mat.map_or(0, |m| m.shader), sm.flags, v, uv);
                    }
                }
            }
        }
    }
}
